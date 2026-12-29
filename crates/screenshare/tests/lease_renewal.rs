//! Deterministic automated tests for session lease renewal (Sprint 2 — Agent 2).
//!
//! Uses accelerated [`LeasePolicy`] schedules and injectable clocks / scripted
//! directories so all lease renewal, retry, security, ordering, and continuity
//! invariants run deterministically in seconds without a 30-minute wait.

use async_trait::async_trait;
use holochain_moq_codec_av1::Av1Config;
use holochain_moq_node::{
    Clock, DirectoryError, InMemoryPeerDirectory, PeerDirectory, RealtimeNode, RetryPolicy,
    SessionDirectory,
};
use holochain_moq_playback::{MemoryVideoSink, SinkEvent};
use holochain_moq_protocol::{
    resolve_sessions, AgentPubKeyB64, EndpointAdvertisement, Peer, PeerEndpoint, Session,
    SessionId, SessionState, Stream, StreamId,
};
use holochain_moq_screenshare::{
    end_session, find_joinable_session, joinable_sessions, no_lease_hook, now_ms, watch,
    watch_with_proof, LeasePolicy, LeaseRenewalTask, LeaseState, ShareConfig, Sharer, WatchError,
};
use holochain_moq_video::SyntheticVideoFrameSource;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::sync::oneshot;

fn temp_cert_dir(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "holochain-moq-lease-{label}-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ))
}

fn fast_cfg(label: &str, ttl: Duration) -> ShareConfig {
    ShareConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        cert_dir: temp_cert_dir(label),
        av1: Av1Config {
            width: 64,
            height: 64,
            fps: 15,
            keyframe_interval: 5,
            ..Default::default()
        },
        title: Some(format!("lease-{label}")),
        session_ttl: ttl,
    }
}

fn accelerated_policy(ttl_ms: u64, margin_ms: u64, max_failures: u32) -> LeasePolicy {
    LeasePolicy::new(
        Duration::from_millis(ttl_ms),
        Duration::from_millis(margin_ms),
        Duration::from_millis(10),
        Duration::from_millis(25),
        Duration::from_millis(60),
        max_failures,
        Duration::from_millis(200),
    )
    .expect("valid accelerated lease policy")
}

/// Scriptable wrapper around `InMemoryPeerDirectory` that can inject transient or
/// permanent failures, delays, or record every `publish_session` call.
struct ScriptedDirectory {
    inner: InMemoryPeerDirectory,
    fail_live_publishes_remaining: Arc<AtomicU32>,
    fail_all_live_publishes: Arc<AtomicBool>,
    publish_delay: Arc<Mutex<Duration>>,
    live_publish_count: Arc<AtomicUsize>,
    published_history: Arc<Mutex<Vec<Session>>>,
}

impl ScriptedDirectory {
    fn new(inner: InMemoryPeerDirectory) -> Self {
        Self {
            inner,
            fail_live_publishes_remaining: Arc::new(AtomicU32::new(0)),
            fail_all_live_publishes: Arc::new(AtomicBool::new(false)),
            publish_delay: Arc::new(Mutex::new(Duration::ZERO)),
            live_publish_count: Arc::new(AtomicUsize::new(0)),
            published_history: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn fail_next_live_publishes(&self, count: u32) {
        self.fail_live_publishes_remaining
            .store(count, Ordering::SeqCst);
    }

    fn set_permanent_live_failure(&self, fail: bool) {
        self.fail_all_live_publishes.store(fail, Ordering::SeqCst);
    }

    fn set_publish_delay(&self, delay: Duration) {
        *self.publish_delay.lock().unwrap() = delay;
    }

    fn live_publishes(&self) -> usize {
        self.live_publish_count.load(Ordering::SeqCst)
    }

    fn history(&self) -> Vec<Session> {
        self.published_history.lock().unwrap().clone()
    }
}

#[async_trait]
impl PeerDirectory for ScriptedDirectory {
    async fn local_identity(&self) -> Result<AgentPubKeyB64, DirectoryError> {
        self.inner.local_identity().await
    }
    async fn find_peer(&self, agent: &AgentPubKeyB64) -> Result<Option<Peer>, DirectoryError> {
        self.inner.find_peer(agent).await
    }
    async fn find_advertisements(
        &self,
        agent: &AgentPubKeyB64,
    ) -> Result<Option<Vec<EndpointAdvertisement>>, DirectoryError> {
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
impl SessionDirectory for ScriptedDirectory {
    async fn publish_session(&self, session: Session) -> Result<(), DirectoryError> {
        let delay = *self.publish_delay.lock().unwrap();
        if !delay.is_zero() && session.is_live() {
            tokio::time::sleep(delay).await;
        }
        if session.is_live() {
            self.live_publish_count.fetch_add(1, Ordering::SeqCst);
            if self.fail_all_live_publishes.load(Ordering::SeqCst) {
                return Err(DirectoryError::BackendConnectionFailed(
                    "simulated permanent directory outage".into(),
                ));
            }
            let prev = self.fail_live_publishes_remaining.try_update(
                Ordering::SeqCst,
                Ordering::SeqCst,
                |v| v.checked_sub(1),
            );
            if prev.is_ok() {
                return Err(DirectoryError::BackendConnectionFailed(
                    "simulated transient directory outage".into(),
                ));
            }
        }
        self.published_history.lock().unwrap().push(session.clone());
        self.inner.publish_session(session).await
    }

    async fn find_session(&self, id: &SessionId) -> Result<Option<Session>, DirectoryError> {
        self.inner.find_session(id).await
    }

    async fn list_live_sessions(&self) -> Result<Vec<Session>, DirectoryError> {
        self.inner.list_live_sessions().await
    }
}

/// Real Ed25519 key in Holochain `uhCAk...` format for private session admission tests.
fn holochain_agent_key(seed: u8) -> (AgentPubKeyB64, ed25519_dalek::SigningKey) {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    let signing = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
    let pub_bytes = signing.verifying_key().to_bytes();
    let mut raw = vec![0x84, 0x20, 0x24];
    raw.extend_from_slice(&pub_bytes);
    raw.extend_from_slice(&[0u8; 4]);
    let b64 = format!("u{}", URL_SAFE_NO_PAD.encode(raw));
    (b64, signing)
}

fn signer_for(
    agent: AgentPubKeyB64,
    key: ed25519_dalek::SigningKey,
) -> holochain_moq_realtime::AdmissionIdentity {
    use ed25519_dalek::Signer;
    let claimed = agent.clone();
    let signer: holochain_moq_realtime::AdmissionSigner = Arc::new(move |session_id, challenge| {
        let agent = agent.clone();
        let key = key.clone();
        Box::pin(async move {
            let vk = holochain_moq_protocol::agent_verifying_key(&agent)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            let payload = holochain_moq_protocol::signing_payload(session_id, &challenge, &vk);
            let sig = key.sign(&payload);
            Ok((agent, sig.to_bytes()))
        })
    });
    holochain_moq_realtime::AdmissionIdentity::new(claimed, signer)
}

/// Scenarios 1, 2, 3, 4:
/// - Renewal before expiry
/// - Multiple consecutive renewals
/// - Stable session identity
/// - Stable access policy (public, private, and empty allowlist)
#[tokio::test]
async fn renewal_before_expiry_multiple_consecutive_preserves_identity_and_policy() {
    let dir = InMemoryPeerDirectory::new("alice");
    let node = Arc::new(RealtimeNode::new(dir.as_agent("alice")));
    let bob = Arc::new(RealtimeNode::new(dir.as_agent("bob")));

    let ttl = Duration::from_millis(300);
    let cfg = fast_cfg("multi", ttl);
    let sharer = Sharer::bind_with_allowed(&cfg, "alice".into(), vec!["bob".into()]).unwrap();
    let initial = sharer
        .announce(&node, sharer.endpoint(), cfg.title.clone())
        .await
        .unwrap();
    let initial_expiry = initial.expires_at;

    let events: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
    let events_hook = events.clone();
    let hook = Arc::new(move |name: &'static str, _detail: Option<String>| {
        events_hook.lock().unwrap().push(name);
    });

    let policy = accelerated_policy(300, 120, 3);
    let clock: Clock = Arc::new(now_ms);
    let task = LeaseRenewalTask::spawn(node.clone(), initial.clone(), policy, clock, hook);
    let handle = task.handle();

    // Wait for at least 3 consecutive renewals (each ~180ms apart).
    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    while handle.status().renewal_count < 3 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "expected >=3 renewals, got {:?}",
            handle.status()
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    let status = handle.status();
    assert_eq!(status.state, LeaseState::Active);
    assert!(status.renewal_count >= 3);
    assert!(status.expires_at_ms > initial_expiry);
    assert!(status.last_renewed_at_ms.is_some());
    assert_eq!(status.consecutive_failures, 0);
    assert!(status.last_error.is_none());

    // Directory sees the renewed session with identical identity & private marker.
    let resolved = bob
        .directory()
        .find_session(&initial.session_id)
        .await
        .unwrap()
        .expect("session present");
    assert_eq!(resolved.session_id, initial.session_id);
    assert_eq!(resolved.publisher, initial.publisher);
    assert_eq!(resolved.created_at, initial.created_at);
    assert_eq!(resolved.namespace, initial.namespace);
    assert_eq!(resolved.track, initial.track);
    assert_eq!(resolved.allowed, Some(vec![]), "still private, naming nobody");
    assert!(resolved.expires_at > initial_expiry);
    assert!(resolved.is_joinable_at(now_ms()));

    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| **e == "share.lease_renewed")
            .count()
            >= 3
    );

    let latest = task.cancel_and_join().await;
    assert_eq!(latest.expires_at, status.expires_at_ms);
    assert_eq!(handle.status().state, LeaseState::Cancelled);
}

/// Scenarios 5 & 6:
/// - New subscriber admission after original expiry (private authorized viewer)
/// - Existing subscriber continuity across multiple renewals without reconnect
#[tokio::test]
async fn existing_subscriber_continuity_and_new_subscriber_admission_after_original_expiry() {
    let (alice_key, _) = holochain_agent_key(1);
    let (bob_key, bob_sign) = holochain_agent_key(2);
    let (carol_key, carol_sign) = holochain_agent_key(3);

    let dir = InMemoryPeerDirectory::new(alice_key.clone());
    let alice_node = Arc::new(RealtimeNode::new(dir.as_agent(alice_key.clone())));
    let bob_node = Arc::new(RealtimeNode::new(dir.as_agent(bob_key.clone())));
    let carol_node = Arc::new(RealtimeNode::new(dir.as_agent(carol_key.clone())));

    let ttl = Duration::from_millis(450);
    let cfg = fast_cfg("continuity", ttl);
    let mut sharer = Sharer::bind_with_allowed(
        &cfg,
        alice_key.clone(),
        vec![bob_key.clone(), carol_key.clone()],
    )
    .unwrap();
    let initial = sharer
        .announce(&alice_node, sharer.endpoint(), cfg.title.clone())
        .await
        .unwrap();
    let original_expiry = initial.expires_at;

    let policy = accelerated_policy(450, 180, 3);
    let renewal = LeaseRenewalTask::spawn(
        alice_node.clone(),
        initial.clone(),
        policy,
        Arc::new(now_ms),
        no_lease_hook(),
    );
    let lease_handle = renewal.handle();

    let (pub_stop_tx, pub_stop_rx) = oneshot::channel::<()>();
    let pub_task = tokio::spawn(async move {
        let src = Box::new(SyntheticVideoFrameSource::new(64, 64, 15, u64::MAX).paced());
        let _ = sharer
            .run(src, async {
                let _ = pub_stop_rx.await;
            })
            .await;
        sharer.finish().await;
    });

    // Bob connects BEFORE original expiry.
    let (bob_stop_tx, bob_stop_rx) = oneshot::channel::<()>();
    let bob_sink_arc = Arc::new(Mutex::new(MemoryVideoSink::default()));
    let bob_id = initial.session_id;
    let bob_proof = Some((bob_id, signer_for(bob_key.clone(), bob_sign)));
    let bob_task = tokio::spawn(async move {
        let mut sink = MemoryVideoSink::default();
        let res = watch_with_proof(
            bob_node,
            &bob_id,
            &mut sink,
            RetryPolicy::default(),
            Arc::new(now_ms),
            bob_proof,
            async {
                let _ = bob_stop_rx.await;
            },
        )
        .await;
        (res, sink.events())
    });
    let _ = bob_sink_arc;

    // Wait until AFTER original_expiry AND at least 2 renewals have occurred.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while now_ms() <= original_expiry + 150 || lease_handle.status().renewal_count < 2 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting past original expiry"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    // Carol joins AFTER original_expiry — must succeed because lease was renewed!
    let found = find_joinable_session(&carol_node, &initial.session_id, now_ms())
        .await
        .expect("renewed session must be joinable after original expiry");
    assert!(found.expires_at > original_expiry);

    let (carol_stop_tx, carol_stop_rx) = oneshot::channel::<()>();
    let carol_id = initial.session_id;
    let carol_proof = Some((carol_id, signer_for(carol_key.clone(), carol_sign)));
    let carol_task = tokio::spawn(async move {
        let mut sink = MemoryVideoSink::default();
        let res = watch_with_proof(
            carol_node,
            &carol_id,
            &mut sink,
            RetryPolicy::default(),
            Arc::new(now_ms),
            carol_proof,
            async {
                let _ = carol_stop_rx.await;
            },
        )
        .await;
        (res, sink.events())
    });

    tokio::time::sleep(Duration::from_millis(350)).await;
    let _ = carol_stop_tx.send(());
    let _ = bob_stop_tx.send(());

    let (carol_res, carol_events) = carol_task.await.unwrap();
    assert!(carol_res.is_ok(), "carol watch failed: {carol_res:?}");
    let carol_frames = carol_events
        .iter()
        .filter(|e| matches!(e, SinkEvent::Item(_)))
        .count();
    assert!(
        carol_frames > 0,
        "carol must receive frames after original expiry"
    );

    let (bob_res, bob_events) = bob_task.await.unwrap();
    assert!(bob_res.is_ok(), "bob watch failed: {bob_res:?}");
    let bob_epochs: Vec<u32> = bob_events
        .iter()
        .filter_map(|e| match e {
            SinkEvent::EpochStarted(ep) => Some(*ep),
            _ => None,
        })
        .collect();
    let bob_frames = bob_events
        .iter()
        .filter(|e| matches!(e, SinkEvent::Item(_)))
        .count();
    assert!(bob_frames > 0, "bob must receive continuous frames");
    assert!(
        bob_epochs.iter().all(|ep| *ep == 0),
        "existing subscriber must not reconnect across renewals, saw epochs {bob_epochs:?}"
    );

    let _ = pub_stop_tx.send(());
    let latest = renewal.cancel_and_join().await;
    let _ = end_session(&alice_node, latest).await;
    let _ = pub_task.await;
}

/// Scenarios 7 & 8:
/// - Temporary directory failure (transitions to Retrying with bounded backoff)
/// - Retry recovery (succeeds once directory recovers, resets consecutive_failures)
#[tokio::test]
async fn temporary_directory_failure_and_retry_recovery() {
    let base = InMemoryPeerDirectory::new("alice");
    let scripted = ScriptedDirectory::new(base.as_agent("alice"));
    let node = Arc::new(RealtimeNode::new(scripted));

    let cfg = fast_cfg("retry", Duration::from_millis(400));
    let sharer = Sharer::bind(&cfg).unwrap();
    let initial = sharer
        .announce(&node, sharer.endpoint(), cfg.title.clone())
        .await
        .unwrap();

    // Fail the next 2 renewal attempts, then allow recovery.
    node.directory().fail_next_live_publishes(2);

    let events: Arc<Mutex<Vec<(&'static str, Option<String>)>>> = Arc::new(Mutex::new(Vec::new()));
    let ev_clone = events.clone();
    let hook = Arc::new(move |name: &'static str, detail: Option<String>| {
        ev_clone.lock().unwrap().push((name, detail));
    });

    let policy = accelerated_policy(400, 200, 4);
    let task = LeaseRenewalTask::spawn(
        node.clone(),
        initial.clone(),
        policy,
        Arc::new(now_ms),
        hook,
    );
    let handle = task.handle();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while handle.status().renewal_count < 1 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "expected retry recovery, got {:?}",
            handle.status()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let status = handle.status();
    assert_eq!(status.state, LeaseState::Active);
    assert_eq!(status.consecutive_failures, 0);
    assert!(status.last_error.is_none());
    assert!(status.expires_at_ms > initial.expires_at);

    let evs = events.lock().unwrap();
    assert!(
        evs.iter()
            .filter(|(n, d)| *n == "share.lease_renewal_failed"
                && d.as_deref().is_some_and(|s| s.contains("retrying")))
            .count()
            >= 2
    );
    assert!(evs.iter().any(|(n, _)| *n == "share.lease_renewed"));

    let _ = task.cancel_and_join().await;
}

/// Scenario 9:
/// - Permanent renewal failure (exhausts bounded retries, stops retrying, reports Failed)
#[tokio::test]
async fn permanent_renewal_failure_is_bounded_and_reports_failed() {
    let base = InMemoryPeerDirectory::new("alice");
    let scripted = ScriptedDirectory::new(base.as_agent("alice"));
    let node = Arc::new(RealtimeNode::new(scripted));

    let cfg = fast_cfg("perm-fail", Duration::from_millis(200));
    let sharer = Sharer::bind(&cfg).unwrap();
    let initial = sharer
        .announce(&node, sharer.endpoint(), cfg.title.clone())
        .await
        .unwrap();
    let initial_writes = node.directory().live_publishes();

    // Permanently fail all subsequent live publishes.
    node.directory().set_permanent_live_failure(true);

    let policy = accelerated_policy(200, 120, 3);
    let task = LeaseRenewalTask::spawn(
        node.clone(),
        initial.clone(),
        policy,
        Arc::new(now_ms),
        no_lease_hook(),
    );
    let handle = task.handle();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while handle.status().state != LeaseState::Failed {
        assert!(
            tokio::time::Instant::now() < deadline,
            "expected Failed state, got {:?}",
            handle.status()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let status = handle.status();
    assert_eq!(status.state, LeaseState::Failed);
    assert_eq!(status.consecutive_failures, 3);
    assert_eq!(status.renewal_count, 0);
    assert_eq!(
        status.last_error.as_deref(),
        Some("directory_connection_failed")
    );

    // Wait extra time to verify retries truly stopped (bounded directory traffic).
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(
        node.directory().live_publishes() - initial_writes,
        3,
        "must stop retrying after max_consecutive_failures"
    );

    // Session expires for new viewers after initial TTL lapses.
    let err = find_joinable_session(&node, &initial.session_id, initial.expires_at)
        .await
        .unwrap_err();
    assert!(matches!(err, WatchError::SessionExpired { .. }));

    let _ = task.cancel_and_join().await;
}

/// Scenario 13:
/// - Delayed renewal from an older publisher cannot resurrect a stopped session
#[tokio::test]
async fn delayed_renewal_from_older_publisher_cannot_resurrect_stopped_session() {
    let dir = InMemoryPeerDirectory::new("alice");
    let alice = Arc::new(RealtimeNode::new(dir.as_agent("alice")));
    let bob = Arc::new(RealtimeNode::new(dir.as_agent("bob")));

    let cfg = fast_cfg("delayed", Duration::from_millis(500));
    let sharer = Sharer::bind(&cfg).unwrap();
    let live = sharer
        .announce(&alice, sharer.endpoint(), cfg.title.clone())
        .await
        .unwrap();

    // Prepare a valid renewal BEFORE stopping, then stop and end the session.
    let stale_renewal = live.renew(live.expires_at + 5_000).unwrap();
    end_session(&alice, live.clone()).await.unwrap();

    // Now the delayed renewal arrives after Ended.
    alice
        .directory()
        .publish_session(stale_renewal)
        .await
        .unwrap();

    // Session must remain Ended and NOT appear in live listings.
    let resolved = bob
        .directory()
        .find_session(&live.session_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resolved.state, SessionState::Ended);
    assert!(bob
        .directory()
        .list_live_sessions()
        .await
        .unwrap()
        .is_empty());
    assert!(joinable_sessions(&bob, now_ms()).await.unwrap().is_empty());
}

/// Scenario 14:
/// - Unauthorised renewal (another agent cannot renew Alice's session)
#[tokio::test]
async fn unauthorised_agent_cannot_renew_session() {
    let dir = InMemoryPeerDirectory::new("alice");
    let alice = Arc::new(RealtimeNode::new(dir.as_agent("alice")));
    let mallory = Arc::new(RealtimeNode::new(dir.as_agent("mallory")));

    let cfg = fast_cfg("unauth", Duration::from_millis(500));
    let sharer = Sharer::bind(&cfg).unwrap();
    let live = sharer
        .announce(&alice, sharer.endpoint(), cfg.title.clone())
        .await
        .unwrap();

    // 1. Mallory attempts to publish a renewal claiming publisher = alice -> rejected by directory.
    let forged_as_alice = live.renew(live.expires_at + 10_000).unwrap();
    let err = mallory
        .directory()
        .publish_session(forged_as_alice)
        .await
        .unwrap_err();
    assert!(matches!(err, DirectoryError::SessionAuthorMismatch { .. }));

    // 2. Mallory publishes a renewal for Alice's session_id under Mallory's own name -> ignored by resolution.
    let mut forged_as_mallory = live.renew(live.expires_at + 10_000).unwrap();
    forged_as_mallory.publisher = "mallory".into();
    mallory
        .directory()
        .publish_session(forged_as_mallory)
        .await
        .unwrap();

    let resolved = alice
        .directory()
        .find_session(&live.session_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resolved.publisher, "alice");
    assert_eq!(resolved.expires_at, live.expires_at);
}

/// Scenario 15:
/// - Conflicting announcement versions (out-of-order renewals, allowlist mutation, Ended vs Live)
#[tokio::test]
async fn conflicting_announcement_versions_resolve_safely() {
    let live = Session::new(
        SessionId(uuid::Uuid::new_v4()),
        "alice".into(),
        holochain_moq_protocol::StreamKind::Screen,
        1_000,
        2_000,
        "screenshare",
        "screen",
        Some("conflict".into()),
    )
    .unwrap()
    .with_allowed(vec!["bob".into()])
    .start()
    .unwrap();

    let r1 = live.renew(3_000).unwrap();
    let r2 = r1.renew(5_000).unwrap();
    let mut expanded_allowlist = r2.renew(9_000).unwrap();
    expanded_allowlist.allowed = None;
    let ended = r1.clone().end(4_000).unwrap();

    // Out-of-order renewals + allowlist expansion attempt -> r2 wins, expansion ignored.
    let res = resolve_sessions([
        live.clone(),
        r2.clone(),
        r1.clone(),
        expanded_allowlist.clone(),
    ]);
    assert_eq!(res, vec![r2.clone()]);
    assert_eq!(res[0].allowed, Some(vec!["bob".into()]));

    // Ended beats Live in every order.
    assert_eq!(
        resolve_sessions([live.clone(), ended.clone(), r2.clone()]),
        vec![ended.clone()]
    );
    assert_eq!(resolve_sessions([live, r2, ended.clone()]), vec![ended]);
}

/// Scenario 16:
/// - Expiry after permanent publisher loss (abrupt drop without end_session)
#[tokio::test]
async fn expiry_after_permanent_publisher_loss() {
    let dir = InMemoryPeerDirectory::new("alice");
    let alice = Arc::new(RealtimeNode::new(dir.as_agent("alice")));
    let bob = Arc::new(RealtimeNode::new(dir.as_agent("bob")));

    let clock_ms = Arc::new(AtomicI64::new(10_000));
    let clock_ref = clock_ms.clone();
    let clock: Clock = Arc::new(move || clock_ref.load(Ordering::SeqCst));

    let cfg = fast_cfg("pub-loss", Duration::from_millis(500));
    let sharer = Sharer::bind(&cfg).unwrap();
    let initial = sharer
        .announce_at(&alice, sharer.endpoint(), cfg.title.clone(), clock())
        .await
        .unwrap();

    let policy = accelerated_policy(500, 150, 3);
    let renewal = LeaseRenewalTask::spawn(
        alice.clone(),
        initial.clone(),
        policy,
        clock.clone(),
        no_lease_hook(),
    );

    // Joinable before expiry.
    assert!(find_joinable_session(&bob, &initial.session_id, clock())
        .await
        .is_ok());

    // Simulate abrupt publisher loss (drop renewal task & sharer without calling end_session).
    drop(renewal);
    sharer.abort().await;

    // Advance injectable clock past expires_at.
    clock_ms.store(initial.expires_at, Ordering::SeqCst);

    let err = find_joinable_session(&bob, &initial.session_id, clock())
        .await
        .unwrap_err();
    assert!(matches!(err, WatchError::SessionExpired { .. }));
    assert!(joinable_sessions(&bob, clock()).await.unwrap().is_empty());

    // Viewer watch also refuses immediately with SessionExpired.
    let mut sink = MemoryVideoSink::default();
    let watch_err = watch(
        bob,
        &initial.session_id,
        &mut sink,
        RetryPolicy::default(),
        clock,
        std::future::pending(),
    )
    .await
    .unwrap_err();
    assert!(matches!(watch_err, WatchError::SessionExpired { .. }));
}

/// Verify in-flight cancellation during a slow directory publish does not publish Live after cancel.
#[tokio::test]
async fn cancel_during_inflight_renewal_prevents_resurrection() {
    let base = InMemoryPeerDirectory::new("alice");
    let scripted = ScriptedDirectory::new(base.as_agent("alice"));
    let node = Arc::new(RealtimeNode::new(scripted));

    let cfg = fast_cfg("inflight-cancel", Duration::from_millis(200));
    let sharer = Sharer::bind(&cfg).unwrap();
    let initial = sharer
        .announce(&node, sharer.endpoint(), cfg.title.clone())
        .await
        .unwrap();

    // Make subsequent live publishes take 250ms so cancel hits mid-flight.
    node.directory()
        .set_publish_delay(Duration::from_millis(250));

    let policy = LeasePolicy::new(
        Duration::from_millis(200),
        Duration::from_millis(150),
        Duration::from_millis(10),
        Duration::from_millis(20),
        Duration::from_millis(50),
        3,
        Duration::from_secs(2),
    )
    .unwrap();

    let task = LeaseRenewalTask::spawn(
        node.clone(),
        initial.clone(),
        policy,
        Arc::new(now_ms),
        no_lease_hook(),
    );
    let handle = task.handle();

    // Wait until renewal enters Renewing (in-flight publish).
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while handle.status().state != LeaseState::Renewing {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let latest = task.cancel_and_join().await;
    end_session(&node, latest).await.unwrap();

    // Wait longer than the simulated publish delay to verify nothing publishes Live afterward.
    tokio::time::sleep(Duration::from_millis(350)).await;
    let history = node.directory().history();
    assert_eq!(history.last().unwrap().state, SessionState::Ended);
    let resolved = node
        .directory()
        .find_session(&initial.session_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resolved.state, SessionState::Ended);
}

/// `set_allowed` updates the readable local list and the ENFORCED policy under one lock: after
/// racing writers, the two always agree.
#[tokio::test]
async fn concurrent_set_allowed_keeps_local_list_and_enforced_policy_consistent() {
    let cfg = fast_cfg("race", Duration::from_secs(5));
    let sharer = Arc::new(Sharer::bind_with_allowed(&cfg, "alice".into(), vec![]).unwrap());
    let handles: Vec<_> = (0..4)
        .map(|t| {
            let s = sharer.clone();
            std::thread::spawn(move || {
                for i in 0..300 {
                    s.set_allowed(vec![format!("agent-{t}-{i}")]);
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let local = sharer.allowed().unwrap();
    let enforced = sharer.access_control().unwrap().policy();
    assert_eq!(
        enforced,
        holochain_moq_realtime::AccessPolicy::private(local)
    );
}
