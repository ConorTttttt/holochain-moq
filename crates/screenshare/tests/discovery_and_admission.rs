//! Discovery reliability & end-to-end admission security tests for `holochain-moq-screenshare`.

use async_trait::async_trait;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ed25519_dalek::{Signer, SigningKey};
use holochain_moq_av_reconnect::EncodedVideoSink;
use holochain_moq_codec_av1::Av1Config;
use holochain_moq_node::{
    DirectoryError, DiscoveryRetryPolicy, InMemoryPeerDirectory, NodeError, PeerDirectory,
    RealtimeNode, RetryPolicy, SessionDirectory,
};
use holochain_moq_protocol::{
    signing_payload, AgentPubKeyB64, Challenge, EndpointAdvertisement, Peer, PeerEndpoint, Session,
    SessionId, SessionState, Stream, StreamId,
};
use holochain_moq_realtime::{AdmissionIdentity, AdmissionSigner, MediaObject};
use holochain_moq_screenshare::{
    end_session, find_joinable_session_with_retry, joinable_sessions, no_probe, now_ms,
    system_clock, watch_encoded_probed, PlayEnd, ShareConfig, Sharer, WatchError,
};
use holochain_moq_video::SyntheticVideoFrameSource;
use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc, Mutex,
};
use std::time::Duration;

const AGENT_PREFIX: [u8; 3] = [0x84, 0x20, 0x24];

fn keypair(seed: u8) -> (SigningKey, AgentPubKeyB64) {
    let signing = SigningKey::from_bytes(&[seed; 32]);
    let mut raw = Vec::with_capacity(39);
    raw.extend_from_slice(&AGENT_PREFIX);
    raw.extend_from_slice(signing.verifying_key().as_bytes());
    raw.extend_from_slice(&[0; 4]);
    (signing, format!("u{}", URL_SAFE_NO_PAD.encode(raw)))
}

fn make_signer(signing: SigningKey, agent: AgentPubKeyB64) -> AdmissionIdentity {
    let claimed = agent.clone();
    let signer: AdmissionSigner = Arc::new(move |session_id: SessionId, challenge: Challenge| {
        let (signing, agent) = (signing.clone(), agent.clone());
        Box::pin(async move {
            let payload = signing_payload(session_id, &challenge, &signing.verifying_key());
            let sig = signing.sign(&payload).to_bytes();
            Ok((agent, sig))
        })
    });
    AdmissionIdentity::new(claimed, signer)
}

/// Wrapper directory that can inject transient `BackendConnectionFailed` or
/// DHT propagation lag (`Ok(None)` for the first N lookups).
struct FlakyDirectory {
    inner: InMemoryPeerDirectory,
    fail_find_session_times: Arc<Mutex<u32>>,
    miss_find_session_times: Arc<Mutex<u32>>,
    fail_endpoints_times: Arc<Mutex<u32>>,
    find_session_calls: Arc<AtomicU32>,
}

fn dec_nonzero(counter: &Mutex<u32>) -> bool {
    let mut g = counter.lock().unwrap();
    if *g > 0 {
        *g -= 1;
        true
    } else {
        false
    }
}

impl FlakyDirectory {
    fn wrap(inner: InMemoryPeerDirectory) -> Self {
        Self {
            inner,
            fail_find_session_times: Arc::new(Mutex::new(0)),
            miss_find_session_times: Arc::new(Mutex::new(0)),
            fail_endpoints_times: Arc::new(Mutex::new(0)),
            find_session_calls: Arc::new(AtomicU32::new(0)),
        }
    }
}

#[async_trait]
impl PeerDirectory for FlakyDirectory {
    async fn local_identity(&self) -> Result<AgentPubKeyB64, DirectoryError> {
        self.inner.local_identity().await
    }

    async fn find_peer(&self, agent: &AgentPubKeyB64) -> Result<Option<Peer>, DirectoryError> {
        if dec_nonzero(&self.fail_endpoints_times) {
            return Err(DirectoryError::BackendConnectionFailed(
                "simulated conductor disconnect".into(),
            ));
        }
        self.inner.find_peer(agent).await
    }

    async fn find_advertisements(
        &self,
        agent: &AgentPubKeyB64,
    ) -> Result<Option<Vec<EndpointAdvertisement>>, DirectoryError> {
        if dec_nonzero(&self.fail_endpoints_times) {
            return Err(DirectoryError::BackendConnectionFailed(
                "simulated conductor disconnect".into(),
            ));
        }
        self.inner.find_advertisements(agent).await
    }

    async fn find_stream(&self, stream_id: &StreamId) -> Result<Option<Stream>, DirectoryError> {
        self.inner.find_stream(stream_id).await
    }

    async fn list_streams(&self) -> Result<Vec<Stream>, DirectoryError> {
        self.inner.list_streams().await
    }

    async fn publish_endpoint(&self, endpoint: PeerEndpoint) -> Result<(), DirectoryError> {
        self.inner.publish_endpoint(endpoint).await
    }

    async fn publish_stream(&self, stream: Stream) -> Result<(), DirectoryError> {
        self.inner.publish_stream(stream).await
    }
}

#[async_trait]
impl SessionDirectory for FlakyDirectory {
    async fn publish_session(&self, session: Session) -> Result<(), DirectoryError> {
        self.inner.publish_session(session).await
    }

    async fn find_session(&self, id: &SessionId) -> Result<Option<Session>, DirectoryError> {
        self.find_session_calls.fetch_add(1, Ordering::SeqCst);
        if dec_nonzero(&self.fail_find_session_times) {
            return Err(DirectoryError::BackendConnectionFailed(
                "transient dht error".into(),
            ));
        }
        if dec_nonzero(&self.miss_find_session_times) {
            return Ok(None);
        }
        self.inner.find_session(id).await
    }

    async fn list_live_sessions(&self) -> Result<Vec<Session>, DirectoryError> {
        self.inner.list_live_sessions().await
    }
}

fn share_cfg(label: &str) -> ShareConfig {
    let dir = std::env::temp_dir().join(format!(
        "moq-screenshare-sec-{label}-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    ShareConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        cert_dir: dir,
        av1: Av1Config {
            width: 64,
            height: 64,
            fps: 15,
            frames: 60,
            keyframe_interval: 5,
            pace: true,
            ..Default::default()
        },
        title: Some(label.to_string()),
        session_ttl: Duration::from_secs(600),
    }
}

#[derive(Default)]
struct CountingSink {
    objects: Arc<Mutex<Vec<MediaObject>>>,
    epochs: Arc<Mutex<Vec<u32>>>,
}

impl EncodedVideoSink for CountingSink {
    fn epoch_started(&mut self, epoch: u32) {
        self.epochs.lock().unwrap().push(epoch);
    }

    fn present(&mut self, object: MediaObject) {
        self.objects.lock().unwrap().push(object);
    }
}

#[tokio::test]
async fn discovery_retries_absorb_dht_propagation_lag_and_never_retry_terminal_states() {
    let (_, pub_agent) = keypair(1);
    let (_, viewer_agent) = keypair(2);
    let dir = InMemoryPeerDirectory::new(&pub_agent);
    let pub_node = RealtimeNode::new(dir.as_agent(&pub_agent));
    let sharer = Sharer::bind(&share_cfg("prop-lag")).unwrap();
    let session = sharer
        .announce(&pub_node, sharer.endpoint(), Some("lag".into()))
        .await
        .unwrap();

    // 1. Simulate 2 DHT propagation misses before session appears -> succeeds on attempt 3.
    let flaky = FlakyDirectory::wrap(dir.as_agent(&viewer_agent));
    *flaky.miss_find_session_times.lock().unwrap() = 2;
    let calls = flaky.find_session_calls.clone();
    let viewer_node = RealtimeNode::new(flaky);
    let fast_policy = DiscoveryRetryPolicy {
        max_attempts: 4,
        initial_delay: Duration::from_millis(5),
        max_delay: Duration::from_millis(20),
    };
    let found = find_joinable_session_with_retry(
        &viewer_node,
        &session.session_id,
        &system_clock(),
        fast_policy,
        &no_probe(),
        std::future::pending(),
    )
    .await
    .unwrap()
    .expect("session must be found after propagation lag");
    assert_eq!(found.session_id, session.session_id);
    assert_eq!(calls.load(Ordering::SeqCst), 3);

    // 2. Ended session is terminal: MUST fail on attempt 1 without retrying.
    end_session(&pub_node, session.clone()).await.unwrap();
    calls.store(0, Ordering::SeqCst);
    let err = find_joinable_session_with_retry(
        &viewer_node,
        &session.session_id,
        &system_clock(),
        fast_policy,
        &no_probe(),
        std::future::pending(),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        WatchError::SessionNotLive {
            state: SessionState::Ended,
            ..
        }
    ));
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "terminal Ended session must never be retried"
    );

    sharer.finish().await;
}

#[tokio::test]
async fn joinable_sessions_propagates_directory_backend_failure_instead_of_swallowing_it() {
    let (_, pub_agent) = keypair(3);
    let (_, viewer_agent) = keypair(4);
    let dir = InMemoryPeerDirectory::new(&pub_agent);
    let pub_node = RealtimeNode::new(dir.as_agent(&pub_agent));
    let sharer = Sharer::bind(&share_cfg("dir-fail")).unwrap();
    let _session = sharer
        .announce(&pub_node, sharer.endpoint(), None)
        .await
        .unwrap();

    let flaky = FlakyDirectory::wrap(dir.as_agent(&viewer_agent));
    *flaky.fail_endpoints_times.lock().unwrap() = 1;
    let viewer_node = RealtimeNode::new(flaky);
    let err = joinable_sessions(&viewer_node, now_ms()).await.unwrap_err();
    assert!(
        matches!(
            err,
            WatchError::Discovery(NodeError::Directory(
                DirectoryError::BackendConnectionFailed(_)
            ))
        ),
        "expected BackendConnectionFailed, got {err:?}"
    );

    sharer.finish().await;
}

/// The live list and a session's own record are separate DHT lookups: a viewer who picks a session
/// as soon as it is listed must not be turned away because its record is a few seconds behind.
#[tokio::test]
async fn watch_encoded_waits_for_a_session_record_that_lags_behind_the_live_list() {
    let (_, pub_agent) = keypair(9);
    let (_, viewer_agent) = keypair(10);
    let dir = InMemoryPeerDirectory::new(&pub_agent);
    let pub_node = RealtimeNode::new(dir.as_agent(&pub_agent));
    let sharer = Sharer::bind(&share_cfg("record-lag")).unwrap();
    let session = sharer
        .announce(&pub_node, sharer.endpoint(), None)
        .await
        .unwrap();

    // Five misses take about 3s of backoff, beyond the default policy's four attempts.
    let flaky = FlakyDirectory::wrap(dir.as_agent(&viewer_agent));
    *flaky.miss_find_session_times.lock().unwrap() = 5;
    let viewer_node = Arc::new(RealtimeNode::new(flaky));
    assert_eq!(
        joinable_sessions(&viewer_node, now_ms())
            .await
            .unwrap()
            .len(),
        1,
        "the session is already listed"
    );

    // Leave as soon as the record is found: this test is about discovery, not media.
    let found = Arc::new(tokio::sync::Notify::new());
    let on_found = found.clone();
    let mut sink = CountingSink::default();
    let end = tokio::time::timeout(
        Duration::from_secs(20),
        watch_encoded_probed(
            viewer_node,
            &session.session_id,
            &mut sink,
            RetryPolicy::default(),
            system_clock(),
            None,
            |_| {},
            async move { found.notified().await },
            Arc::new(move |name, _| {
                if name == "watch.session_found" {
                    on_found.notify_one();
                }
            }),
        ),
    )
    .await
    .expect("discovery never finished")
    .expect("a lagging session record must be waited for");
    assert_eq!(end, PlayEnd::Stopped);

    sharer.finish().await;
}

#[tokio::test]
async fn watch_encoded_is_cancellable_during_discovery_retry() {
    let (_, viewer_agent) = keypair(5);
    let dir = InMemoryPeerDirectory::new(&viewer_agent);
    let viewer_node = Arc::new(RealtimeNode::new(dir));
    let missing_id = SessionId(uuid::Uuid::new_v4());

    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let mut sink = CountingSink::default();
    let task = tokio::spawn(async move {
        watch_encoded_probed(
            viewer_node,
            &missing_id,
            &mut sink,
            RetryPolicy::default(),
            system_clock(),
            None,
            |_| {},
            async move {
                let _ = stop_rx.await;
            },
            no_probe(),
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    let _ = stop_tx.send(());
    let end = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .expect("discovery cancellation timed out")
        .unwrap()
        .unwrap();
    assert_eq!(end, PlayEnd::Stopped);
}

#[tokio::test]
async fn direct_backend_watch_on_private_and_empty_allowlist_sessions_enforces_zero_objects() {
    let (_, pub_agent) = keypair(6);
    let (allowed_key, allowed_agent) = keypair(7);
    let (unauth_key, unauth_agent) = keypair(8);
    let dir = InMemoryPeerDirectory::new(&pub_agent);
    let pub_node = RealtimeNode::new(dir.as_agent(&pub_agent));

    // Private session with only `allowed_agent` on the allowlist.
    let cfg = share_cfg("private-watch");
    let mut sharer =
        Sharer::bind_with_allowed(&cfg, pub_agent.clone(), vec![allowed_agent.clone()]).unwrap();
    let session = sharer
        .announce(&pub_node, sharer.endpoint(), Some("private".into()))
        .await
        .unwrap();

    let (pub_stop_tx, pub_stop_rx) = tokio::sync::oneshot::channel::<()>();
    let source = Box::new(SyntheticVideoFrameSource::new(64, 64, 15, 200));
    let pub_task = tokio::spawn(async move {
        let _ = sharer
            .run(source, async move {
                let _ = pub_stop_rx.await;
            })
            .await;
        sharer.finish().await;
    });

    // 1. Unauthorised viewer attempting direct watch (bypassing UI) receives Unauthorized and 0 objects.
    let unauth_node = Arc::new(RealtimeNode::new(dir.as_agent(&unauth_agent)));
    let mut unauth_sink = CountingSink::default();
    let unauth_objs = unauth_sink.objects.clone();
    let unauth_res = watch_encoded_probed(
        unauth_node,
        &session.session_id,
        &mut unauth_sink,
        RetryPolicy::default(),
        system_clock(),
        Some((session.session_id, make_signer(unauth_key, unauth_agent))),
        |_| {},
        std::future::pending(),
        no_probe(),
    )
    .await;
    assert!(
        matches!(unauth_res, Err(WatchError::Unauthorized)),
        "unauthorised viewer must get WatchError::Unauthorized, got {unauth_res:?}"
    );
    assert_eq!(
        unauth_objs.lock().unwrap().len(),
        0,
        "unauthorised viewer must receive ZERO media objects"
    );

    // 2. Authorised viewer joins and receives media objects.
    let allowed_node = Arc::new(RealtimeNode::new(dir.as_agent(&allowed_agent)));
    let mut allowed_sink = CountingSink::default();
    let allowed_objs = allowed_sink.objects.clone();
    let (v_stop_tx, v_stop_rx) = tokio::sync::oneshot::channel::<()>();
    let allowed_objs_poll = allowed_objs.clone();
    let stopper = tokio::spawn(async move {
        for _ in 0..200 {
            if allowed_objs_poll.lock().unwrap().len() >= 3 {
                let _ = v_stop_tx.send(());
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let _ = v_stop_tx.send(());
    });
    let allowed_res = watch_encoded_probed(
        allowed_node,
        &session.session_id,
        &mut allowed_sink,
        RetryPolicy::default(),
        system_clock(),
        Some((session.session_id, make_signer(allowed_key, allowed_agent))),
        |_| {},
        async move {
            let _ = v_stop_rx.await;
        },
        no_probe(),
    )
    .await
    .unwrap();
    let _ = stopper.await;
    assert_eq!(allowed_res, PlayEnd::Stopped);
    assert!(
        allowed_objs.lock().unwrap().len() >= 3,
        "authorised viewer must receive media objects"
    );

    let _ = pub_stop_tx.send(());
    let _ = pub_task.await;
}

#[tokio::test]
async fn transient_directory_error_during_reconnect_retries_instead_of_aborting_as_refusal() {
    let (_, pub_agent) = keypair(40);
    let (_, viewer_agent) = keypair(41);
    let dir = InMemoryPeerDirectory::new(&pub_agent);
    let pub_node = RealtimeNode::new(dir.as_agent(&pub_agent));

    let cfg = share_cfg("transient-dir-reconnect");
    let mut sharer = Sharer::bind(&cfg).unwrap();
    let session = sharer
        .announce(&pub_node, sharer.endpoint(), None)
        .await
        .unwrap();

    let (pub_stop_tx, pub_stop_rx) = tokio::sync::oneshot::channel::<()>();
    let source = Box::new(SyntheticVideoFrameSource::new(64, 64, 15, 200));
    let pub_task = tokio::spawn(async move {
        let _ = sharer
            .run(source, async move {
                let _ = pub_stop_rx.await;
            })
            .await;
        sharer.finish().await;
    });

    // Inject 1 transient directory error on the initial per-attempt admission check
    // (after initial discovery succeeds). Previously this aborted reconnect immediately
    // as NodeError::AdmissionRefused; now it retries and succeeds on attempt 2.
    let flaky = FlakyDirectory::wrap(dir.as_agent(&viewer_agent));
    let fail_find = flaky.fail_find_session_times.clone();
    let viewer_node = Arc::new(RealtimeNode::new(flaky));
    let mut sink = CountingSink::default();
    let objs = sink.objects.clone();
    let (v_stop_tx, v_stop_rx) = tokio::sync::oneshot::channel::<()>();

    // First find_session succeeds (initial discovery); second fails transiently (attempt 1
    // admission check); third succeeds (attempt 2 admission check).
    let probe = Arc::new(move |name: &'static str, _: Option<String>| {
        if name == "watch.session_selected" {
            *fail_find.lock().unwrap() = 1;
        }
    });

    let objs_poll = objs.clone();
    let stopper = tokio::spawn(async move {
        for _ in 0..200 {
            if objs_poll.lock().unwrap().len() >= 2 {
                let _ = v_stop_tx.send(());
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let _ = v_stop_tx.send(());
    });

    let policy = RetryPolicy {
        max_attempts: 4,
        initial_delay: Duration::from_millis(20),
        max_delay: Duration::from_millis(50),
    };
    let end = watch_encoded_probed(
        viewer_node,
        &session.session_id,
        &mut sink,
        policy,
        system_clock(),
        None,
        |_| {},
        async move {
            let _ = v_stop_rx.await;
        },
        probe,
    )
    .await
    .expect("transient directory error during connect must retry and succeed");
    let _ = stopper.await;
    assert_eq!(end, PlayEnd::Stopped);
    assert!(objs.lock().unwrap().len() >= 2);

    let _ = pub_stop_tx.send(());
    let _ = pub_task.await;
}

#[tokio::test]
async fn publisher_termination_during_reconnection_returns_completed_cleanly() {
    let (_, pub_agent) = keypair(42);
    let (_, viewer_agent) = keypair(43);
    let dir = InMemoryPeerDirectory::new(&pub_agent);
    let pub_node = RealtimeNode::new(dir.as_agent(&pub_agent));

    let cfg = share_cfg("term-during-reconnect");
    let mut sharer = Sharer::bind(&cfg).unwrap();
    let session = sharer
        .announce(&pub_node, sharer.endpoint(), None)
        .await
        .unwrap();

    // Start publisher, deliver a few frames, then abort transport and mark session Ended.
    let pub_node_bg = RealtimeNode::new(dir.as_agent(&pub_agent));
    let session_bg = session.clone();
    let pub_task = tokio::spawn(async move {
        let source = Box::new(SyntheticVideoFrameSource::new(64, 64, 15, 200));
        let _ = sharer
            .run(source, tokio::time::sleep(Duration::from_millis(400)))
            .await;
        // Mark session Ended while aborting transport so subscriber enters reconnect and sees Ended.
        let _ = end_session(&pub_node_bg, session_bg).await;
        sharer.abort().await;
    });

    let viewer_node = Arc::new(RealtimeNode::new(dir.as_agent(&viewer_agent)));
    let mut sink = CountingSink::default();
    let end = tokio::time::timeout(
        Duration::from_secs(10),
        watch_encoded_probed(
            viewer_node,
            &session.session_id,
            &mut sink,
            RetryPolicy::live_recovery(),
            system_clock(),
            None,
            |_| {},
            std::future::pending(),
            no_probe(),
        ),
    )
    .await
    .expect("viewer must not hang when publisher ends during reconnect")
    .expect("session ended during reconnect must normalize to PlayEnd::Completed");
    assert_eq!(end, PlayEnd::Completed);

    let _ = pub_task.await;
}

#[tokio::test]
async fn extended_outage_exceeding_retry_policy_exhausts_cleanly() {
    let (_, pub_agent) = keypair(44);
    let (_, viewer_agent) = keypair(45);
    let dir = InMemoryPeerDirectory::new(&pub_agent);
    let pub_node = RealtimeNode::new(dir.as_agent(&pub_agent));

    let cfg = share_cfg("extended-outage");
    let sharer = Sharer::bind(&cfg).unwrap();
    let session = sharer
        .announce(&pub_node, sharer.endpoint(), None)
        .await
        .unwrap();
    // Abort publisher immediately (simulating a >30s network outage where publisher never comes back
    // and session record stays Live until expiry).
    sharer.abort().await;

    let viewer_node = Arc::new(RealtimeNode::new(dir.as_agent(&viewer_agent)));
    let mut sink = CountingSink::default();
    let bounded_policy = RetryPolicy {
        max_attempts: 3,
        initial_delay: Duration::from_millis(20),
        max_delay: Duration::from_millis(50),
    };
    // Each QUIC handshake timeout against an unreachable UDP port is ~10s, so 3
    // attempts take ~30s; allow 40s to verify clean bounded exhaustion.
    let err = tokio::time::timeout(
        Duration::from_secs(40),
        watch_encoded_probed(
            viewer_node,
            &session.session_id,
            &mut sink,
            bounded_policy,
            system_clock(),
            None,
            |_| {},
            std::future::pending(),
            no_probe(),
        ),
    )
    .await
    .expect("bounded retry exhaustion must not hang")
    .unwrap_err();
    assert!(
        matches!(
            err,
            WatchError::Session(holochain_moq_av_reconnect::AvReconnectError::Session(
                holochain_moq_node::ReconnectError::Exhausted { attempts: 3, .. }
            ))
        ),
        "expected bounded Exhausted(3), got {err:?}"
    );
}
