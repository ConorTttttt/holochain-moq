//! Several tracks on ONE connection (video plus optional sound), over real QUIC: one admission
//! covers them, they end together with the connection, and the optional one can be missing or end
//! without touching the primary one. Synthetic objects only.

#[path = "support/impaired_path.rs"]
mod impaired_path;
mod support;

use bytes::Bytes;
use holochain_moq_protocol::{SessionId, TransportIdentity};
use holochain_moq_realtime::{
    certs, is_track_absent, is_transport_lost,
    quic_transport::{PreAdmissionLimits, SetupError},
    refusal_reason, retryable_admission_code,
    transport::{Publication, Subscription},
    AccessControl, AccessPolicy, AdmissionIdentity, LiveStats, MoqLivePublication,
    MoqSubscribeNode, MoqSubscription, ReceiveLimitExceeded, ReceiveLimits, RefusalReason,
    SubscribeTransport, TrackHandle, TrackSpec, MAX_TRACKS,
};
use impaired_path::{ImpairedUdpProxy, ImpairmentConfig};
use moq_transport::{
    coding::TrackNamespace,
    serve::{self, TrackReaderMode},
};
use std::{net::SocketAddr, sync::atomic::Ordering, time::Duration};
use support::*;
use tokio::time::timeout;

const VIDEO: &str = "t";
const AUDIO: &str = "t.audio";
const BOTH: &[&str] = &[VIDEO, AUDIO];

fn sid() -> SessionId {
    SessionId(uuid::Uuid::new_v4())
}

fn audio_spec() -> TrackSpec {
    TrackSpec {
        name: AUDIO.to_string(),
        priority: 1,
    }
}

fn bind(
    label: &str,
    added: &[TrackSpec],
    access: Option<AccessControl>,
) -> anyhow::Result<(MoqLivePublication, Vec<TrackHandle>, TransportIdentity)> {
    let (cert, key, pin) = certs::generate_localhost_cert_with_identity(&temp_dir(label)).unwrap();
    let (publication, handles) = MoqLivePublication::bind_with_tracks(
        "127.0.0.1:0".parse().unwrap(),
        &cert,
        &key,
        "alice",
        VIDEO,
        added,
        Default::default(),
        access,
        PreAdmissionLimits::default(),
    )?;
    Ok((publication, handles, pin))
}

/// A share with sound that sends an object on each track every 20 ms until stopped.
struct Share {
    addr: SocketAddr,
    pin: TransportIdentity,
    session: SessionId,
    access: AccessControl,
    stats: LiveStats,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<(MoqLivePublication, TrackHandle)>,
}

fn share(label: &str, policy: AccessPolicy) -> Share {
    let (_, alice) = keypair(1);
    let session = sid();
    let access = AccessControl::new(session, alice, policy);
    let (mut publication, mut handles, pin) =
        bind(label, &[audio_spec()], Some(access.clone())).unwrap();
    let mut audio = handles.pop().unwrap();
    let (addr, stats) = (publication.local_addr(), publication.stats());
    let (stop, mut stopped) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        let mut i = 0u32;
        loop {
            tokio::select! {
                _ = &mut stopped => return (publication, audio),
                _ = tick.tick() => {
                    publication.send(Bytes::from(format!("video-{i}"))).await.unwrap();
                    audio.send(Bytes::from(format!("audio-{i}"))).await.unwrap();
                    i += 1;
                }
            }
        }
    });
    Share {
        addr,
        pin,
        session,
        access,
        stats,
        stop,
        task,
    }
}

impl Share {
    async fn node(&self, id: Option<AdmissionIdentity>) -> MoqSubscribeNode {
        connect(self.addr, self.pin, id.map(|id| (self.session, id))).await
    }

    /// Stop sending; the tracks stay open.
    async fn stop(self) -> (MoqLivePublication, TrackHandle) {
        let _ = self.stop.send(());
        self.task.await.unwrap()
    }
}

async fn connect(
    addr: SocketAddr,
    pin: TransportIdentity,
    proof: Option<(SessionId, AdmissionIdentity)>,
) -> MoqSubscribeNode {
    let url = format!("https://{addr}").parse().unwrap();
    let mut node = MoqSubscribeNode::new_with_pinned_identity(url, "alice", pin).unwrap();
    if let Some((session, id)) = proof {
        node = node.with_admission_proof(session, id);
    }
    node.connect().await.unwrap();
    node
}

/// Subscribe to video and audio, in that order.
async fn both(
    node: &mut MoqSubscribeNode,
    cancel: impl std::future::Future<Output = ()> + Send + 'static,
) -> (MoqSubscription, MoqSubscription) {
    let mut subs = node
        .subscribe_tracks_with_cancel(BOTH, cancel)
        .await
        .unwrap();
    assert_eq!(subs.len(), 2);
    let audio = subs.pop().unwrap();
    (subs.pop().unwrap(), audio)
}

/// The number in the next object, which must belong to the track `kind`.
async fn next(sub: &mut MoqSubscription, kind: &str) -> u32 {
    let object = timeout(T, sub.recv())
        .await
        .unwrap_or_else(|_| panic!("{kind}: nothing arrived"))
        .unwrap_or_else(|e| panic!("{kind}: {e:#}"))
        .unwrap_or_else(|| panic!("{kind}: ended"));
    let text = String::from_utf8(object.to_vec()).unwrap();
    text.strip_prefix(&format!("{kind}-"))
        .unwrap_or_else(|| panic!("{text} on the {kind} track"))
        .parse()
        .unwrap()
}

/// How the track ends, after whatever was still queued.
async fn end_of(sub: &mut MoqSubscription) -> anyhow::Result<()> {
    timeout(T, async {
        loop {
            match sub.recv().await {
                Ok(Some(_)) => {}
                Ok(None) => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    })
    .await
    .expect("the track never ended")
}

fn is_cancelled(err: &anyhow::Error) -> bool {
    err.chain()
        .any(|c| c.downcast_ref::<SetupError>() == Some(&SetupError::Cancelled))
}

// ---- admission -------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn one_proof_admits_both_tracks_on_one_connection() {
    let (bk, bob) = keypair(2);
    let share = share("tracks-admit", AccessPolicy::private([bob.clone()]));
    let (id, signatures) = counting_identity(bk, bob);
    let mut node = share.node(Some(id)).await;
    let (mut video, mut audio) = both(&mut node, std::future::pending()).await;
    for _ in 0..20 {
        next(&mut video, "video").await;
        next(&mut audio, "audio").await;
    }
    assert_eq!(signatures.load(Ordering::SeqCst), 1, "one signature");
    assert_eq!(share.access.registered_count(), 1, "one admission slot");
    assert_eq!(share.stats.session_count(), 1, "one connection");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_is_not_invited_gets_neither_track() {
    let (_, bob) = keypair(2);
    let (ck, carol) = keypair(3);
    let share = share("tracks-refuse", AccessPolicy::private([bob]));
    let mut node = share.node(Some(identity(ck, carol))).await;
    let (mut video, mut audio) = both(&mut node, std::future::pending()).await;
    for sub in [&mut video, &mut audio] {
        let err = timeout(T, sub.recv())
            .await
            .unwrap()
            .expect_err("nothing may be delivered");
        assert!(refusal_reason(&err).is_some(), "{err:#}");
    }
    assert_eq!(share.access.registered_count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn revoking_a_viewer_ends_both_tracks() {
    let (bk, bob) = keypair(2);
    let share = share("tracks-revoke", AccessPolicy::private([bob.clone()]));
    let mut node = share.node(Some(identity(bk, bob))).await;
    let (mut video, mut audio) = both(&mut node, std::future::pending()).await;
    next(&mut video, "video").await;
    next(&mut audio, "audio").await;
    share.access.set_policy(AccessPolicy::private([]));
    for sub in [&mut video, &mut audio] {
        let err = end_of(sub).await.expect_err("revoked");
        assert_eq!(
            refusal_reason(&err),
            Some(RefusalReason::Revoked),
            "{err:#}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn making_a_share_private_ends_both_tracks_of_a_public_viewer() {
    let (_, bob) = keypair(2);
    let share = share("tracks-policy", AccessPolicy::Public);
    let mut node = share.node(None).await;
    let (mut video, mut audio) = both(&mut node, std::future::pending()).await;
    next(&mut video, "video").await;
    next(&mut audio, "audio").await;
    share.access.set_policy(AccessPolicy::private([bob]));
    for sub in [&mut video, &mut audio] {
        let err = end_of(sub).await.expect_err("closed");
        assert_eq!(retryable_admission_code(&err), Some(0x4147), "{err:#}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_admission_ends_both_tracks() {
    let (bk, bob) = keypair(2);
    let share = share("tracks-expire", AccessPolicy::private([bob.clone()]));
    share.access.set_max_admission_age(Duration::from_secs(1));
    let mut node = share.node(Some(identity(bk, bob))).await;
    let (mut video, mut audio) = both(&mut node, std::future::pending()).await;
    next(&mut video, "video").await;
    next(&mut audio, "audio").await;
    for sub in [&mut video, &mut audio] {
        let err = end_of(sub).await.expect_err("expired");
        assert_eq!(retryable_admission_code(&err), Some(0x4145), "{err:#}");
    }
}

// ---- cancel ----------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn cancel_while_signing_ends_both_tracks_and_admits_nobody() {
    let (bk, bob) = keypair(2);
    let share = share("tracks-cancel-sign", AccessPolicy::private([bob.clone()]));
    let inner = signer(bk, bob.clone());
    let slow: holochain_moq_realtime::AdmissionSigner = std::sync::Arc::new(move |sid, ch| {
        let signature = inner(sid, ch);
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            signature.await
        })
    });
    let mut node = share.node(Some(AdmissionIdentity::new(bob, slow))).await;
    let cancel = tokio::time::sleep(Duration::from_millis(300));
    let (mut video, mut audio) = both(&mut node, cancel).await;
    for sub in [&mut video, &mut audio] {
        let err = end_of(sub).await.expect_err("cancelled");
        assert!(is_cancelled(&err), "{err:#}");
    }
    tokio::time::sleep(Duration::from_millis(1800)).await;
    assert_eq!(share.access.registered_count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_while_receiving_ends_both_tracks() {
    let share = share("tracks-cancel-media", AccessPolicy::Public);
    let mut node = share.node(None).await;
    let (cancel, cancelled) = tokio::sync::oneshot::channel::<()>();
    let (mut video, mut audio) = both(&mut node, async move {
        let _ = cancelled.await;
    })
    .await;
    next(&mut video, "video").await;
    next(&mut audio, "audio").await;
    cancel.send(()).unwrap();
    for sub in [&mut video, &mut audio] {
        let err = end_of(sub).await.expect_err("cancelled");
        assert!(is_cancelled(&err), "{err:#}");
    }
    wait_until("the publisher released the session", || {
        share.stats.session_count() == 0 && share.access.registered_count() == 0
    })
    .await;
}

// ---- each track on its own -------------------------------------------------------------------

/// Also what a viewer sees of a publisher from before there were several tracks.
#[tokio::test(flavor = "multi_thread")]
async fn a_share_without_sound_reports_it_absent_and_video_continues() {
    let (mut publication, handles, pin) = bind("tracks-absent", &[], None).unwrap();
    assert!(handles.is_empty());
    let addr = publication.local_addr();
    let sending = tokio::spawn(async move {
        for i in 0.. {
            let object = Bytes::from(format!("video-{i}"));
            publication.send(object).await.unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    let mut node = connect(addr, pin, None).await;
    let (mut video, mut audio) = both(&mut node, std::future::pending()).await;
    let err = timeout(Duration::from_secs(5), audio.recv())
        .await
        .expect("a missing track must be reported at once")
        .expect_err("there is no sound");
    assert!(is_track_absent(&err), "{err:#}");
    assert!(!is_transport_lost(&err), "{err:#}");
    for _ in 0..50 {
        next(&mut video, "video").await;
    }
    sending.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn ending_the_sound_leaves_video_running() {
    let share = share("tracks-end-audio", AccessPolicy::Public);
    let mut node = share.node(None).await;
    let (mut video, mut audio) = both(&mut node, std::future::pending()).await;
    next(&mut video, "video").await;
    next(&mut audio, "audio").await;
    let (mut publication, sound) = share.stop().await;
    drop(sound);
    end_of(&mut audio).await.expect("a clean end");
    let marker = 1_000_000;
    for i in 0..20 {
        let object = Bytes::from(format!("video-{}", marker + i));
        publication.send(object).await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    while next(&mut video, "video").await < marker + 10 {}
    publication.finish(Duration::from_millis(100)).await;
    end_of(&mut video).await.expect("a clean end");
}

#[tokio::test(flavor = "multi_thread")]
async fn finishing_the_publication_ends_both_tracks_cleanly() {
    let share = share("tracks-finish", AccessPolicy::Public);
    let mut node = share.node(None).await;
    let (mut video, mut audio) = both(&mut node, std::future::pending()).await;
    next(&mut video, "video").await;
    next(&mut audio, "audio").await;
    // The sound's handle is still held, as it would be by the task that records it.
    let (publication, mut sound) = share.stop().await;
    publication.finish(Duration::from_millis(100)).await;
    end_of(&mut video).await.expect("a clean end");
    end_of(&mut audio).await.expect("a clean end");
    assert!(sound.send(Bytes::from_static(b"late")).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn aborting_the_publication_is_a_lost_connection_for_both_tracks() {
    let share = share("tracks-abort", AccessPolicy::Public);
    let mut node = share.node(None).await;
    let (mut video, mut audio) = both(&mut node, std::future::pending()).await;
    next(&mut video, "video").await;
    next(&mut audio, "audio").await;
    let (publication, _sound) = share.stop().await;
    publication.abort().await;
    for sub in [&mut video, &mut audio] {
        let err = end_of(sub).await.expect_err("not a clean end");
        assert!(is_transport_lost(&err), "{err:#}");
    }
}

/// Either subscription can be dropped; the connection ends with the last one.
#[tokio::test(flavor = "multi_thread")]
async fn dropping_one_subscription_leaves_the_other_running() {
    let share = share("tracks-drop", AccessPolicy::Public);
    for keep_video in [true, false] {
        let mut node = share.node(None).await;
        let (mut video, mut audio) = both(&mut node, std::future::pending()).await;
        next(&mut video, "video").await;
        next(&mut audio, "audio").await;
        let (mut kept, kind) = if keep_video {
            drop(audio);
            (video, "video")
        } else {
            drop(video);
            (audio, "audio")
        };
        // 2 s: longer than `moq-transport` waits for the track of a late stream.
        for _ in 0..100 {
            next(&mut kept, kind).await;
        }
        assert_eq!(share.stats.session_count(), 1);
        drop(kept);
        wait_until("the connection ended with its last track", || {
            share.stats.session_count() == 0
        })
        .await;
    }
}

// ---- limits and names ------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn exceeding_the_receive_limits_on_one_track_ends_both() {
    let share = share("tracks-limit", AccessPolicy::Public);
    let limits = ReceiveLimits {
        max_object_bytes: 1000,
        ..Default::default()
    };
    let mut node = share.node(None).await.with_receive_limits(limits);
    let (mut video, mut audio) = both(&mut node, std::future::pending()).await;
    next(&mut video, "video").await;
    next(&mut audio, "audio").await;
    let (_publication, mut sound) = share.stop().await;
    sound.send(Bytes::from(vec![0; 2000])).await.unwrap();
    for sub in [&mut audio, &mut video] {
        let err = end_of(sub).await.expect_err("over the limit");
        assert!(
            err.chain().any(|e| e.is::<ReceiveLimitExceeded>()),
            "{err:#}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn track_names_must_differ_and_there_is_a_maximum() {
    let same = TrackSpec {
        name: VIDEO.to_string(),
        priority: 0,
    };
    assert!(bind("tracks-same", &[same], None).is_err());
    let many: Vec<_> = (0..MAX_TRACKS)
        .map(|i| TrackSpec {
            name: format!("extra-{i}"),
            priority: 0,
        })
        .collect();
    assert!(bind("tracks-many", &many, None).is_err());
    let (publication, handles, pin) = bind("tracks-max", &many[1..], None).unwrap();
    assert_eq!(handles.len(), MAX_TRACKS - 1);

    let mut node = connect(publication.local_addr(), pin, None).await;
    let none: &[&str] = &[];
    for tracks in [none, &[VIDEO, VIDEO], &["1", "2", "3", "4", "5"]] {
        let refused = node
            .subscribe_tracks_with_cancel(tracks, std::future::pending())
            .await;
        assert!(refused.is_err(), "{tracks:?}");
    }
}

// ---- on the wire -----------------------------------------------------------------------------

/// The priority of a track reaches the stream header; `moq-transport` gives the same value to the
/// QUIC stream.
#[tokio::test(flavor = "multi_thread")]
async fn added_tracks_are_sent_with_their_own_priority() {
    let share = share("tracks-priority", AccessPolicy::Public);
    let url = format!("https://{}", share.addr);
    let viewer = RawViewer::connect(&url, share.pin).await.unwrap();
    let mut announced = timeout(T, viewer.subscriber.clone().published_namespace())
        .await
        .unwrap()
        .unwrap();
    announced.ok().unwrap();
    for (name, priority) in [(VIDEO, 0), (AUDIO, 1)] {
        let (writer, reader) =
            serve::Track::new(TrackNamespace::from_utf8_path("alice"), name).produce();
        let mut subscriber = viewer.subscriber.clone();
        tokio::spawn(async move {
            let _ = subscriber.subscribe(writer).await;
        });
        let TrackReaderMode::Subgroups(mut groups) =
            timeout(T, reader.mode()).await.unwrap().unwrap()
        else {
            panic!("not subgroups");
        };
        let group = timeout(T, groups.next()).await.unwrap().unwrap().unwrap();
        assert_eq!(group.priority, priority, "{name}");
    }
}

/// 2 % loss and 50 ms of delay on the shared connection, one group per object on both tracks.
#[tokio::test(flavor = "multi_thread")]
async fn both_tracks_survive_packet_loss() {
    let share = share("tracks-loss", AccessPolicy::Public);
    let proxy = ImpairedUdpProxy::start(
        share.addr,
        ImpairmentConfig {
            latency: Duration::from_millis(50),
            loss_every: Some(50),
            ..Default::default()
        },
    )
    .await;
    let mut node = connect(proxy.addr, share.pin, None).await;
    let (video, audio) = both(&mut node, std::future::pending()).await;
    // At least 8 s of stream.
    let read = |mut sub: MoqSubscription, kind: &'static str| async move {
        let mut got = vec![next(&mut sub, kind).await];
        while got[got.len() - 1] - got[0] < 400 {
            got.push(next(&mut sub, kind).await);
        }
        got
    };
    let (video, audio) = tokio::join!(read(video, "video"), read(audio, "audio"));
    let stats = proxy.stats();
    assert!(stats.packets_dropped_loss >= 5, "too little loss: {stats:?}");
    for (kind, got) in [("video", video), ("audio", audio)] {
        assert!(got.windows(2).all(|w| w[0] < w[1]), "{kind}: out of order");
        let span = (got[got.len() - 1] - got[0] + 1) as usize;
        assert!(
            got.len() * 10 >= span * 8,
            "{kind}: only {} of {span} objects",
            got.len()
        );
    }
}
