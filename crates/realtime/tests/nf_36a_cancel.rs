//! Sprint 3.6A: cancellation and lifecycle over REAL loopback QUIC. `subscribe_with_cancel` /
//! `connect_with_cancel` must end promptly in EVERY phase (public or private), a cancelled or
//! dropped connection must never be registered, and two admitted publications (audio + video of
//! one browser watch) sharing one `AccessControl` behave as one watch under a shared cancel.

mod support;

use bytes::Bytes;
use futures::FutureExt;
use holochain_moq_protocol::SessionId;
use holochain_moq_realtime::{
    quic_transport::{PreAdmissionLimits, SetupError},
    refusal_reason, retryable_admission_code,
    transport::{Publication, Subscription},
    AccessControl, AccessPolicy, AdmissionIdentity, MoqLivePublication, MoqSubscribeNode,
    MoqSubscription, SubscribeTransport,
};
use std::time::{Duration, Instant};
use support::*;
use tokio::time::timeout;

fn sid() -> SessionId {
    SessionId(uuid::Uuid::new_v4())
}

fn is_cancelled(err: &anyhow::Error) -> bool {
    err.chain()
        .any(|c| c.downcast_ref::<SetupError>() == Some(&SetupError::Cancelled))
}

fn alive_tasks() -> usize {
    tokio::runtime::Handle::current()
        .metrics()
        .num_alive_tasks()
}

fn delayed(id: AdmissionIdentity, by: Duration) -> AdmissionIdentity {
    let inner = id.signer.clone();
    let s: holochain_moq_realtime::AdmissionSigner = std::sync::Arc::new(move |sid, ch| {
        let fut = inner(sid, ch);
        Box::pin(async move {
            tokio::time::sleep(by).await;
            fut.await
        })
    });
    AdmissionIdentity::new(id.agent, s)
}

fn sender(
    mut publication: MoqLivePublication,
) -> (
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<MoqLivePublication>,
) {
    let (stop, mut stopped) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let mut i = 0u64;
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        loop {
            tokio::select! {
                _ = &mut stopped => break,
                _ = tick.tick() => {
                    let _ = publication.send(Bytes::from(format!("media-{i}"))).await;
                    i += 1;
                }
            }
        }
        publication
    });
    (stop, task)
}

fn is_media(o: &Bytes) -> bool {
    o.starts_with(b"media-")
}

/// A cancel that fires after `d`.
fn after(d: Duration) -> impl std::future::Future<Output = ()> + Send + 'static {
    async move { tokio::time::sleep(d).await }
}

async fn viewer(
    url: &str,
    pin: holochain_moq_protocol::TransportIdentity,
    session: SessionId,
    id: Option<AdmissionIdentity>,
) -> MoqSubscribeNode {
    let mut node =
        MoqSubscribeNode::new_with_pinned_identity(url.parse().unwrap(), "alice", pin).unwrap();
    if let Some(id) = id {
        node = node.with_admission_proof(session, id);
    }
    node.connect().await.unwrap();
    node
}

// ---- one test per phase ------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn phase_transport_establishment() {
    // A UDP socket that never answers: QUIC cannot even start.
    let hole = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let (_ak, _) = keypair(1);
    let pin = holochain_moq_protocol::TransportIdentity {
        fingerprint: [3; 32],
    };
    let mut node = MoqSubscribeNode::new_with_pinned_identity(
        format!("https://{}", hole.local_addr().unwrap())
            .parse()
            .unwrap(),
        "alice",
        pin,
    )
    .unwrap();
    let started = Instant::now();
    let err = node
        .connect_with_cancel(after(Duration::from_millis(250)))
        .await
        .expect_err("cancelled");
    assert!(is_cancelled(&err), "{err:#}");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn phase_namespace_discovery_on_a_public_session() {
    // A publisher that completes MoQ setup but never announces its namespace.
    let obs = Observer::spawn(Duration::from_secs(10), None);
    let mut node = viewer(&format!("https://{}", obs.addr), obs.identity, sid(), None).await;
    let mut sub = node
        .subscribe_with_cancel("t", after(Duration::from_millis(300)))
        .await
        .unwrap();
    let started = Instant::now();
    let err = timeout(Duration::from_secs(2), sub.recv())
        .await
        .expect("a public session's cancel must end namespace discovery")
        .expect_err("cancelled");
    assert!(is_cancelled(&err), "{err:#}");
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[tokio::test(flavor = "multi_thread")]
async fn phase_signing_never_admitted_afterwards() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = bind_private_with(
        "c36-sign",
        session,
        &alice,
        vec![bob.clone()],
        PreAdmissionLimits::default(),
    );
    let stats = p.publication.stats();
    let slow = delayed(identity(bk, bob), Duration::from_millis(1500));
    let mut node = viewer(
        &format!("https://{}", p.addr),
        p.identity,
        session,
        Some(slow),
    )
    .await;
    let mut sub = node
        .subscribe_with_cancel("t", after(Duration::from_millis(300)))
        .await
        .unwrap();
    let err = timeout(Duration::from_secs(2), sub.recv())
        .await
        .unwrap()
        .unwrap_err();
    assert!(is_cancelled(&err), "{err:#}");
    tokio::time::sleep(Duration::from_millis(1800)).await;
    assert_eq!(p.access.registered_count(), 0);
    assert_eq!(stats.session_count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn phase_admission_wait() {
    // The publisher receives the proof and never admits.
    let mut obs = Observer::spawn(Duration::from_secs(10), None);
    let (bk, bob) = keypair(2);
    let session = sid();
    let mut node = viewer(
        &format!("https://{}", obs.addr),
        obs.identity,
        session,
        Some(identity(bk, bob)),
    )
    .await;
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let mut sub = node
        .subscribe_with_cancel("t", async move {
            let _ = rx.await;
        })
        .await
        .unwrap();
    // Wait until the proof has really been delivered, so we are in the admission wait.
    let seen = timeout(Duration::from_secs(5), obs.first_object.take().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert!(seen.is_some(), "the proof reached the publisher");
    tx.send(()).unwrap();
    let err = timeout(Duration::from_secs(2), sub.recv())
        .await
        .unwrap()
        .unwrap_err();
    assert!(is_cancelled(&err), "{err:#}");
}

#[tokio::test(flavor = "multi_thread")]
async fn phase_media_reception_on_public_and_private_sessions() {
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    for (label, policy, id) in [
        ("public", AccessPolicy::Public, None),
        (
            "private",
            AccessPolicy::private([bob.clone()]),
            Some(identity(bk.clone(), bob.clone())),
        ),
    ] {
        let session = sid();
        let p = bind_with_policy(
            &format!("c36-media-{label}"),
            session,
            &alice,
            policy,
            Default::default(),
        );
        let (addr, pin, stats, access) =
            (p.addr, p.identity, p.publication.stats(), p.access.clone());
        let (stop, task) = sender(p.publication);
        let mut node = viewer(&format!("https://{addr}"), pin, session, id).await;
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let mut sub = node
            .subscribe_with_cancel("t", async move {
                let _ = rx.await;
            })
            .await
            .unwrap();
        for _ in 0..3 {
            assert!(
                is_media(&timeout(T, sub.recv()).await.unwrap().unwrap().unwrap()),
                "{label}"
            );
        }
        tx.send(()).unwrap();
        let started = Instant::now();
        let err = loop {
            match timeout(Duration::from_secs(2), sub.recv()).await {
                Ok(Ok(Some(_))) => {} // already queued objects drain first
                Ok(Ok(None)) => panic!("{label}: clean end after cancel"),
                Ok(Err(e)) => break e,
                Err(_) => panic!("{label}: recv ignored the cancel"),
            }
        };
        assert!(is_cancelled(&err), "{label}: {err:#}");
        assert!(started.elapsed() < Duration::from_secs(1), "{label}");
        wait_until("publisher released the session", || {
            stats.session_count() == 0
        })
        .await;
        assert_eq!(access.registered_count(), 0, "{label}");
        let _ = stop.send(());
        task.await.unwrap().finish(Duration::from_millis(20)).await;
    }
}

// ---- never registered later -------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn cancel_racing_admission_never_leaves_a_registration() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = bind_private_with(
        "c36-race",
        session,
        &alice,
        vec![bob.clone()],
        Default::default(),
    );
    let (addr, pin, access, stats) = (p.addr, p.identity, p.access.clone(), p.publication.stats());
    let (stop, task) = sender(p.publication);
    for i in 0..40u64 {
        let mut node = viewer(
            &format!("https://{addr}"),
            pin,
            session,
            Some(identity(bk.clone(), bob.clone())),
        )
        .await;
        // Cancel somewhere around the moment admission completes (0..78 ms).
        let mut sub = node
            .subscribe_with_cancel("t", after(Duration::from_millis(i * 2)))
            .await
            .unwrap();
        // The cancel always fires eventually, so the ONLY way this subscription can end is
        // `Cancelled` (never a clean end, a refusal or a transport loss), whoever won the race.
        let ended = timeout(Duration::from_secs(3), async {
            loop {
                match sub.recv().await {
                    Ok(Some(_)) => {}
                    other => break other,
                }
            }
        })
        .await
        .expect("cancel must end the subscription");
        let err = ended.expect_err("a cancelled viewer's recv() must error, not end cleanly");
        assert!(is_cancelled(&err), "iteration {i}: {err:#}");
        // Registry state BEFORE the node/subscription are dropped: the cancel itself closed the
        // connection, so the publisher drains without any help from drops.
        wait_until("cancel alone released the publisher session", || {
            stats.session_count() == 0 && access.registered_count() == 0
        })
        .await;
        drop(sub);
        drop(node);
        wait_until("no session left", || stats.session_count() == 0).await;
        assert_eq!(
            access.registered_count(),
            0,
            "iteration {i}: stale registration"
        );
        assert!(access.admitted_agents().is_empty(), "iteration {i}");
    }
    let _ = stop.send(());
    task.await.unwrap().finish(Duration::from_millis(20)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_signer_on_a_public_then_private_session_is_never_registered() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = bind_with_policy(
        "c36-pubpriv",
        session,
        &alice,
        AccessPolicy::Public,
        Default::default(),
    );
    let (addr, pin, access, stats) = (p.addr, p.identity, p.access.clone(), p.publication.stats());
    let mut publication = p.publication;
    publication
        .send(Bytes::from_static(b"media-x"))
        .await
        .unwrap();
    // Connected as a public viewer; its (slow) signer is still working.
    let slow = delayed(
        identity(bk.clone(), bob.clone()),
        Duration::from_millis(1200),
    );
    let mut node = viewer(&format!("https://{addr}"), pin, session, Some(slow)).await;
    let mut sub = node
        .subscribe_with_cancel("t", std::future::pending())
        .await
        .unwrap();
    wait_until("registered as a public viewer", || {
        access.registered_count() == 1
    })
    .await;
    access.set_policy(AccessPolicy::private([bob.clone()]));
    // The public viewer is closed (retryable) ...
    let err = loop {
        match timeout(Duration::from_secs(3), sub.recv()).await {
            Ok(Ok(Some(_))) => {}
            Ok(Ok(None)) => panic!("clean end"),
            Ok(Err(e)) => break e,
            Err(_) => panic!("not closed"),
        }
    };
    assert_eq!(retryable_admission_code(&err), Some(0x4147), "{err:#}");
    // ... and when its signer finally finishes, nothing is registered or admitted.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(access.registered_count(), 0);
    assert!(access.admitted_agents().is_empty());
    wait_until("session released", || stats.session_count() == 0).await;
    // A fresh attempt is admitted normally.
    let mut again = try_join(addr, pin, session, Some(identity(bk, bob.clone())))
        .await
        .unwrap();
    assert!(is_media(
        &timeout(T, again.recv()).await.unwrap().unwrap().unwrap()
    ));
    assert_eq!(access.admitted_agents(), vec![bob]);
}

// ---- audio + video of one watch, one shared AccessControl -------------------------------

struct Watch {
    video: (MoqSubscribeNode, MoqSubscription),
    audio: (MoqSubscribeNode, MoqSubscription),
}

struct Pair {
    video_addr: std::net::SocketAddr,
    audio_addr: std::net::SocketAddr,
    video_pin: holochain_moq_protocol::TransportIdentity,
    audio_pin: holochain_moq_protocol::TransportIdentity,
    video_stats: holochain_moq_realtime::LiveStats,
    audio_stats: holochain_moq_realtime::LiveStats,
    access: AccessControl,
    senders: Vec<(
        tokio::sync::oneshot::Sender<()>,
        tokio::task::JoinHandle<MoqLivePublication>,
    )>,
}

fn pair(session: SessionId, self_agent: &str, allowed: Vec<String>, cap: usize) -> Pair {
    let access = AccessControl::with_max_sessions_per_agent(
        session,
        self_agent.to_string(),
        AccessPolicy::private(allowed),
        cap,
    );
    let mut out = Vec::new();
    for label in ["video", "audio"] {
        let dir = temp_dir(label);
        let (cert, key, pin) =
            holochain_moq_realtime::certs::generate_localhost_cert_with_identity(&dir).unwrap();
        let publication = MoqLivePublication::bind_with_access_control(
            "127.0.0.1:0".parse().unwrap(),
            &cert,
            &key,
            "alice",
            "t",
            Default::default(),
            access.clone(),
        )
        .unwrap();
        out.push((
            publication.local_addr(),
            pin,
            publication.stats(),
            publication,
        ));
    }
    let (a, v) = (out.pop().unwrap(), out.pop().unwrap());
    let mut senders = Vec::new();
    let (video_addr, video_pin, video_stats, vp) = v;
    let (audio_addr, audio_pin, audio_stats, ap) = a;
    senders.push(sender(vp));
    senders.push(sender(ap));
    Pair {
        video_addr,
        audio_addr,
        video_pin,
        audio_pin,
        video_stats,
        audio_stats,
        access,
        senders,
    }
}

impl Pair {
    /// One browser watch: two connections sharing one cancel.
    async fn watch(
        &self,
        session: SessionId,
        id: AdmissionIdentity,
        cancel: impl std::future::Future<Output = ()> + Send + Clone + 'static,
    ) -> anyhow::Result<Watch> {
        let mut v = viewer(
            &format!("https://{}", self.video_addr),
            self.video_pin,
            session,
            Some(id.clone()),
        )
        .await;
        let mut a = viewer(
            &format!("https://{}", self.audio_addr),
            self.audio_pin,
            session,
            Some(id),
        )
        .await;
        let vs = v.subscribe_with_cancel("t", cancel.clone()).await?;
        let as_ = a.subscribe_with_cancel("t", cancel).await?;
        Ok(Watch {
            video: (v, vs),
            audio: (a, as_),
        })
    }

    async fn finish(self) {
        for (stop, task) in self.senders {
            let _ = stop.send(());
            task.await.unwrap().finish(Duration::from_millis(20)).await;
        }
    }
}

async fn first_media(w: &mut Watch) {
    for sub in [&mut w.video.1, &mut w.audio.1] {
        assert!(is_media(
            &timeout(T, sub.recv()).await.unwrap().unwrap().unwrap()
        ));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn one_cancel_tears_down_both_connections_without_leaks() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let pr = pair(session, &alice, vec![bob.clone()], 8);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let baseline = alive_tasks();
    for round in 0..5 {
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let cancel = async move {
            let _ = rx.await;
        }
        .shared();
        let mut w = pr
            .watch(session, identity(bk.clone(), bob.clone()), cancel)
            .await
            .unwrap();
        first_media(&mut w).await;
        assert_eq!(
            pr.access.admitted_agents().len(),
            2,
            "round {round}: one entry per publication"
        );
        tx.send(()).unwrap();
        for (name, sub) in [("video", &mut w.video.1), ("audio", &mut w.audio.1)] {
            let err = loop {
                match timeout(Duration::from_secs(2), sub.recv()).await {
                    Ok(Ok(Some(_))) => {}
                    Ok(Ok(None)) => panic!("{name}: clean end"),
                    Ok(Err(e)) => break e,
                    Err(_) => panic!("{name}: cancel not observed"),
                }
            };
            assert!(is_cancelled(&err), "{name}: {err:#}");
        }
        wait_until("both publisher sessions gone", || {
            pr.video_stats.session_count() == 0 && pr.audio_stats.session_count() == 0
        })
        .await;
        assert_eq!(pr.access.registered_count(), 0, "round {round}");
        drop(w);
    }
    // Round 6: plain DROP of both subscriptions instead of a cancel.
    let mut w = pr
        .watch(
            session,
            identity(bk.clone(), bob.clone()),
            std::future::pending::<()>().shared(),
        )
        .await
        .unwrap();
    first_media(&mut w).await;
    drop(w);
    wait_until("drop released both", || {
        pr.video_stats.session_count() == 0 && pr.audio_stats.session_count() == 0
    })
    .await;
    assert_eq!(pr.access.registered_count(), 0);
    // No task accumulated across 6 watches (tasks of the two publishers' senders are in baseline).
    let t0 = Instant::now();
    while alive_tasks() > baseline + 4 {
        assert!(
            t0.elapsed() < Duration::from_secs(3),
            "tasks leaked: {} alive vs baseline {baseline}",
            alive_tasks()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    pr.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_set_policy_revokes_both_connections_of_a_watch() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let pr = pair(session, &alice, vec![bob.clone()], 8);
    let mut w = pr
        .watch(
            session,
            identity(bk, bob),
            std::future::pending::<()>().shared(),
        )
        .await
        .unwrap();
    first_media(&mut w).await;
    pr.access.set_policy(AccessPolicy::private([]));
    assert!(pr.access.admitted_agents().is_empty());
    for (name, sub) in [("video", &mut w.video.1), ("audio", &mut w.audio.1)] {
        let err = loop {
            match timeout(Duration::from_secs(2), sub.recv()).await {
                Ok(Ok(Some(_))) => {}
                Ok(Ok(None)) => panic!("{name}: clean end"),
                Ok(Err(e)) => break e,
                Err(_) => panic!("{name}: not revoked"),
            }
        };
        assert_eq!(
            refusal_reason(&err),
            Some(holochain_moq_realtime::RefusalReason::Revoked),
            "{name}"
        );
    }
    pr.finish().await;
}

/// CONTRACT: each connection is independent. A watch tears both down only because the application
/// hands both the SAME cancel; cancelling one connection never disturbs the other.
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_one_connection_does_not_disturb_the_other() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let pr = pair(session, &alice, vec![bob.clone()], 8);
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let mut v = viewer(
        &format!("https://{}", pr.video_addr),
        pr.video_pin,
        session,
        Some(identity(bk.clone(), bob.clone())),
    )
    .await;
    let mut a = viewer(
        &format!("https://{}", pr.audio_addr),
        pr.audio_pin,
        session,
        Some(identity(bk, bob)),
    )
    .await;
    let mut vs = v
        .subscribe_with_cancel("t", async move {
            let _ = rx.await;
        })
        .await
        .unwrap();
    let mut as_ = a
        .subscribe_with_cancel("t", std::future::pending::<()>())
        .await
        .unwrap();
    for s in [&mut vs, &mut as_] {
        assert!(is_media(
            &timeout(T, s.recv()).await.unwrap().unwrap().unwrap()
        ));
    }
    tx.send(()).unwrap();
    let err = loop {
        match timeout(Duration::from_secs(2), vs.recv()).await {
            Ok(Ok(Some(_))) => {}
            Ok(Ok(None)) => panic!("clean end"),
            Ok(Err(e)) => break e,
            Err(_) => panic!("video cancel not observed"),
        }
    };
    assert!(is_cancelled(&err));
    wait_until("video session gone", || pr.video_stats.session_count() == 0).await;
    // Audio is untouched: still admitted, still receiving.
    assert_eq!(pr.audio_stats.session_count(), 1);
    assert_eq!(pr.access.registered_count(), 1);
    for _ in 0..5 {
        assert!(is_media(
            &timeout(T, as_.recv()).await.unwrap().unwrap().unwrap()
        ));
    }
    pr.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn per_agent_cap_of_8_fits_four_watches_and_refuses_the_fifth_deterministically() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let pr = pair(session, &alice, vec![bob.clone()], 8);
    let mut watches = Vec::new();
    for i in 0..4 {
        let mut w = pr
            .watch(
                session,
                identity(bk.clone(), bob.clone()),
                std::future::pending::<()>().shared(),
            )
            .await
            .unwrap_or_else(|e| panic!("watch {i}: {e:#}"));
        first_media(&mut w).await;
        watches.push(w);
    }
    assert_eq!(
        pr.access.admitted_agents().len(),
        8,
        "2 slots per watch x 4 watches"
    );
    // The fifth watch is refused on BOTH connections, retryably, and disturbs nobody.
    let mut fifth = pr
        .watch(
            session,
            identity(bk.clone(), bob.clone()),
            std::future::pending::<()>().shared(),
        )
        .await
        .unwrap();
    for (name, sub) in [("video", &mut fifth.video.1), ("audio", &mut fifth.audio.1)] {
        let err = timeout(Duration::from_secs(8), async {
            loop {
                match sub.recv().await {
                    Ok(Some(_)) => panic!("{name}: media for a capped agent"),
                    Ok(None) => panic!("{name}: clean end"),
                    Err(e) => break e,
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(
            retryable_admission_code(&err),
            Some(0x4146),
            "{name}: {err:#}"
        );
    }
    assert_eq!(pr.access.admitted_agents().len(), 8);
    for w in &mut watches {
        first_media(w).await; // the four admitted watches keep flowing
    }
    // Releasing one watch frees exactly its two slots: a new watch then fits.
    drop(watches.pop());
    wait_until("two slots free", || pr.access.admitted_agents().len() == 6).await;
    let mut again = pr
        .watch(
            session,
            identity(bk, bob),
            std::future::pending::<()>().shared(),
        )
        .await
        .unwrap();
    first_media(&mut again).await;
    assert_eq!(pr.access.admitted_agents().len(), 8);
    pr.finish().await;
}
