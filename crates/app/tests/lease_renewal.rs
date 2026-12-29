//! App-level publisher lifecycle & lease renewal cancellation tests (Sprint 2 — Agent 2).
//!
//! Covers:
//! - Scenario 10: Stop during renewal
//! - Scenario 11: Capture failure during renewal
//! - Scenario 12: Shutdown during renewal
//! - Replacement publisher operations & empty allowlist preservation across renewals

use holochain_moq_app::{AccessConfig, App, AppState, ShareSource};
use holochain_moq_codec_av1::Av1Config;
use holochain_moq_node::{InMemoryPeerDirectory, RealtimeNode, SessionDirectory};
use holochain_moq_protocol::SessionState;
use holochain_moq_screenshare::{now_ms, LeasePolicy, LeaseState, ShareConfig};
use holochain_moq_video::{
    RawVideoFrame, SyntheticVideoFrameSource, VideoFrameSource, VideoSourceError,
};
use std::{
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::Arc,
    time::Duration,
};

fn temp_cert_dir(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "holochain-moq-app-lease-{label}-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ))
}

fn share_cfg(label: &str, ttl: Duration) -> ShareConfig {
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
        title: Some(format!("app-lease-{label}")),
        session_ttl: ttl,
    }
}

fn fast_policy(ttl_ms: u64, margin_ms: u64) -> LeasePolicy {
    LeasePolicy::new(
        Duration::from_millis(ttl_ms),
        Duration::from_millis(margin_ms),
        Duration::from_millis(10),
        Duration::from_millis(20),
        Duration::from_millis(50),
        3,
        Duration::from_millis(200),
    )
    .unwrap()
}

struct FailingCaptureSource {
    inner: SyntheticVideoFrameSource,
    fail_after: u64,
    emitted: u64,
}

impl VideoFrameSource for FailingCaptureSource {
    fn next_frame<'life0, 'async_trait>(
        &'life0 mut self,
    ) -> Pin<Box<dyn Future<Output = Result<Option<RawVideoFrame>, VideoSourceError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            if self.emitted >= self.fail_after {
                return Err(VideoSourceError::DeviceDisconnected(
                    "simulated Wayland capture failure during lease renewal".into(),
                ));
            }
            self.emitted += 1;
            self.inner.next_frame().await
        })
    }
}

/// Scenario 10: Explicit Stop during active lease renewal cancels renewal, emits
/// `share.renewal_cancelled`, marks the session Ended, and prevents resurrection.
#[tokio::test]
async fn stop_during_renewal_cancels_task_and_ends_session() {
    let dir = InMemoryPeerDirectory::new("alice");
    let mut app = App::starting(RealtimeNode::new(dir.as_agent("alice")));
    app.connect().await.unwrap();
    app.choose_share();

    let cfg = share_cfg("stop", Duration::from_millis(300));
    app.start_share_with_lease_policy(
        cfg,
        None,
        ShareSource::Synthetic,
        Box::new(SyntheticVideoFrameSource::new(64, 64, 15, u64::MAX).paced()),
        AccessConfig::Allowed(vec![]), // empty allowlist preserved across renewals
        Some(fast_policy(300, 120)),
        Arc::new(now_ms),
    )
    .await
    .unwrap();

    let op = app.share_op().expect("share op");
    let session_id = app.share_session().unwrap().session_id;
    let initial_expiry = app.share_session().unwrap().expires_at;

    // Wait for at least one renewal so renewal loop is actively cycling.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while app.share_lease_status().unwrap().renewal_count < 1 {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let current = app.share_session_current().unwrap();
    assert!(current.expires_at > initial_expiry);
    assert_eq!(current.allowed, Some(vec![]), "empty allowlist must be preserved");
    assert_eq!(app.share_lease_status().unwrap().state, LeaseState::Active);

    // Explicit Stop while renewal is running.
    assert!(app.request_stop());
    app.finish_share().await.unwrap();
    assert!(matches!(app.state(), AppState::Ready { .. }));
    assert!(app.share_lease_status().is_none());

    // Wait past another renewal cycle to ensure no late renewal resurrects the session.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let recorded = dir
        .as_agent("bob")
        .find_session(&session_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(recorded.state, SessionState::Ended);
    assert!(dir.as_agent("bob").list_live_sessions().await.unwrap().is_empty());

    // Verify canonical lifecycle events.
    let snapshot = app.lifecycle().snapshot(&op).expect("op snapshot");
    let names: Vec<&str> = snapshot.events.iter().map(|e| e.name).collect();
    assert!(names.contains(&"share.lease_renewed"), "events: {names:?}");
    assert!(
        names.contains(&"share.renewal_cancelled"),
        "events: {names:?}"
    );
    let cancel_idx = names
        .iter()
        .position(|n| *n == "share.renewal_cancelled")
        .unwrap();
    let ended_idx = names.iter().position(|n| *n == "share.ended").unwrap();
    assert!(
        cancel_idx < ended_idx,
        "renewal must be cancelled before share.ended"
    );
}

/// Scenario 11: Capture failure during active renewal cancels renewal, marks session
/// Ended, and returns App to Ready with `capture_failed`.
#[tokio::test]
async fn capture_failure_during_renewal_cancels_task_and_finalises_cleanly() {
    let dir = InMemoryPeerDirectory::new("alice");
    let mut app = App::starting(RealtimeNode::new(dir.as_agent("alice")));
    app.connect().await.unwrap();
    app.choose_share();

    // At 15 FPS, 8 frames ≈ 533ms — enough for >=1 renewal on a 300ms TTL before capture fails.
    let failing_src = FailingCaptureSource {
        inner: SyntheticVideoFrameSource::new(64, 64, 15, u64::MAX).paced(),
        fail_after: 8,
        emitted: 0,
    };

    let cfg = share_cfg("capture-fail", Duration::from_millis(300));
    app.start_share_with_lease_policy(
        cfg,
        None,
        ShareSource::Synthetic,
        Box::new(failing_src),
        AccessConfig::Public,
        Some(fast_policy(300, 120)),
        Arc::new(now_ms),
    )
    .await
    .unwrap();

    let op = app.share_op().expect("share op");
    let session_id = app.share_session().unwrap().session_id;

    // Wait for capture failure to terminate the publisher task automatically.
    let mut completion = app.share_completion().unwrap();
    tokio::time::timeout(Duration::from_secs(5), completion.changed())
        .await
        .expect("publisher task finishes on capture failure")
        .ok();

    let err = app.finish_share().await.unwrap_err();
    assert!(
        format!("{err:#}").contains("capture failure"),
        "unexpected error: {err:#}"
    );
    assert!(matches!(app.state(), AppState::Ready { .. }));
    assert_eq!(
        app.last_share_failure().map(|f| f.kind),
        Some("capture_failed")
    );

    // Wait past another renewal cycle; session must remain Ended.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let recorded = dir
        .as_agent("bob")
        .find_session(&session_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(recorded.state, SessionState::Ended);

    let snapshot = app.lifecycle().snapshot(&op).unwrap();
    let names: Vec<&str> = snapshot.events.iter().map(|e| e.name).collect();
    assert!(
        names.contains(&"share.renewal_cancelled"),
        "events: {names:?}"
    );
}

/// Scenario 12: Backend shutdown (dropping App) during active renewal cancels renewal,
/// marks session Ended, and releases background tasks.
#[tokio::test]
async fn shutdown_during_renewal_cancels_task_and_ends_session() {
    let dir = InMemoryPeerDirectory::new("alice");
    let session_id = {
        let mut app = App::starting(RealtimeNode::new(dir.as_agent("alice")));
        app.connect().await.unwrap();
        app.choose_share();

        let cfg = share_cfg("shutdown", Duration::from_millis(300));
        app.start_share_with_lease_policy(
            cfg,
            None,
            ShareSource::Synthetic,
            Box::new(SyntheticVideoFrameSource::new(64, 64, 15, u64::MAX).paced()),
            AccessConfig::Public,
            Some(fast_policy(300, 120)),
            Arc::new(now_ms),
        )
        .await
        .unwrap();

        let id = app.share_session().unwrap().session_id;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while app.share_lease_status().unwrap().renewal_count < 1 {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // Drop `app` without explicit Stop — simulates backend shutdown.
        id
    };

    // Background publisher task observes dropped stop_tx, cancels renewal, and publishes Ended.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let s = dir
            .as_agent("bob")
            .find_session(&session_id)
            .await
            .unwrap()
            .unwrap();
        if s.state == SessionState::Ended {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "session should transition to Ended on shutdown"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // Confirm no late renewal resurrects it.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let s = dir
        .as_agent("bob")
        .find_session(&session_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(s.state, SessionState::Ended);
}

/// Replacement publisher operation: second broadcast gets a distinct SessionId and renews
/// cleanly while the first stays Ended.
#[tokio::test]
async fn replacement_publisher_has_isolated_lease_renewal() {
    let dir = InMemoryPeerDirectory::new("alice");
    let mut app = App::starting(RealtimeNode::new(dir.as_agent("alice")));
    app.connect().await.unwrap();

    // First share.
    app.choose_share();
    app.start_share_with_lease_policy(
        share_cfg("first", Duration::from_millis(300)),
        None,
        ShareSource::Synthetic,
        Box::new(SyntheticVideoFrameSource::new(64, 64, 15, u64::MAX).paced()),
        AccessConfig::Public,
        Some(fast_policy(300, 120)),
        Arc::new(now_ms),
    )
    .await
    .unwrap();
    let first_id = app.share_session().unwrap().session_id;
    app.request_stop();
    app.finish_share().await.unwrap();

    // Replacement share.
    app.choose_share();
    app.start_share_with_lease_policy(
        share_cfg("second", Duration::from_millis(300)),
        None,
        ShareSource::Synthetic,
        Box::new(SyntheticVideoFrameSource::new(64, 64, 15, u64::MAX).paced()),
        AccessConfig::Public,
        Some(fast_policy(300, 120)),
        Arc::new(now_ms),
    )
    .await
    .unwrap();
    let second_id = app.share_session().unwrap().session_id;
    assert_ne!(first_id, second_id);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while app.share_lease_status().unwrap().renewal_count < 1 {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let first_state = dir.as_agent("bob").find_session(&first_id).await.unwrap().unwrap();
    let second_state = dir.as_agent("bob").find_session(&second_id).await.unwrap().unwrap();
    assert_eq!(first_state.state, SessionState::Ended);
    assert_eq!(second_state.state, SessionState::Live);

    app.request_stop();
    app.finish_share().await.unwrap();
}
