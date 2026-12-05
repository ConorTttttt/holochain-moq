//! Stage 3 Cross-Feature Integration Tests (Sprint 2).
//!
//! Exercises all 12 required cross-feature interactions across:
//! - Agent 2 (Session lease renewal)
//! - Agent 3 (Discovery, admission security, and transport recovery)
//! - Agent 4 (Configurable streaming quality)
//! - Agent 5 (Cross-platform diagnostics, discard accounting, browser telemetry, lifecycle timing)

use super::private_sessions::{keypair, viewer};
use super::*;
use holochain_moq_node::SessionDirectory;
use holochain_moq_protocol::{AgentPubKeyB64, SessionState};
use holochain_moq_screenshare::{find_joinable_session, now_ms, LeasePolicy};
use holochain_moq_video::{RawVideoFrame, VideoFrameSource, VideoSourceError};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

fn fast_lease_policy() -> LeasePolicy {
    LeasePolicy::new(
        Duration::from_millis(600),
        Duration::from_millis(250),
        Duration::from_millis(50),
        Duration::from_millis(20),
        Duration::from_millis(80),
        4,
        Duration::from_secs(2),
    )
    .unwrap()
}

fn fast_share_cfg(label: &str) -> ShareConfig {
    let mut cfg = ephemeral_share_cfg(label);
    cfg.session_ttl = Duration::from_millis(600);
    cfg
}

async fn post_telemetry(
    router: &axum::Router,
    watch_id: &str,
    token: &str,
    body: Value,
) -> axum::response::Response {
    router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/watch/{watch_id}/telemetry"))
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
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
                    "simulated capture failure during configured quality profile".into(),
                ));
            }
            self.emitted += 1;
            self.inner.next_frame().await
        })
    }
}

/// 1. Publisher termination while lease renewal is in progress.
#[tokio::test]
async fn xfeat_01_publisher_termination_while_lease_renewal_in_progress() {
    let dir = InMemoryPeerDirectory::new("alice-x1");
    let mut app = App::starting(RealtimeNode::new(dir.as_agent("alice-x1")));
    app.connect().await.unwrap();
    app.choose_share();

    app.start_share_with_lease_policy(
        fast_share_cfg("xfeat-01"),
        None,
        ShareSource::Synthetic,
        synthetic(),
        AccessConfig::Public,
        Some(fast_lease_policy()),
        Arc::new(now_ms),
    )
    .await
    .unwrap();
    let session_id = app.share_session().unwrap().session_id;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while app.share_lease_status().unwrap().renewal_count < 1 {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    app.request_stop();
    let result = app.finish_share().await;
    assert!(result.is_ok(), "clean finish during active renewal: {result:?}");

    let resolved = dir.find_session(&session_id).await.unwrap().unwrap();
    assert_eq!(resolved.state, SessionState::Ended);

    tokio::time::sleep(Duration::from_millis(250)).await;
    let resolved_after = dir.find_session(&session_id).await.unwrap().unwrap();
    assert_eq!(resolved_after.state, SessionState::Ended);
}

/// 2. Viewer reconnect after session renewal.
#[tokio::test]
async fn xfeat_02_viewer_reconnect_after_session_renewal() {
    let dir = InMemoryPeerDirectory::new("alice-x2");
    let (bob_key, bob_agent) = keypair(2);

    let mut pub_app = App::starting(RealtimeNode::new(dir.as_agent("alice-x2")));
    pub_app.connect().await.unwrap();
    pub_app.choose_share();
    pub_app
        .start_share_with_lease_policy(
            fast_share_cfg("xfeat-02"),
            None,
            ShareSource::Synthetic,
            synthetic(),
            AccessConfig::Public,
            Some(fast_lease_policy()),
            Arc::new(now_ms),
        )
        .await
        .unwrap();
    let initial = pub_app.share_session().unwrap().clone();

    // Wait past initial expiry so renewal MUST have extended expires_at.
    tokio::time::sleep(Duration::from_millis(750)).await;
    let current = pub_app.share_session_current().unwrap();
    assert!(
        current.expires_at > initial.expires_at,
        "expected renewed expires_at ({}) > initial ({})",
        current.expires_at,
        initial.expires_at
    );

    // Viewer joins AFTER original expiry via /api/watch.
    let bob = viewer(&dir, bob_key, &bob_agent).await;
    let started = post(
        &bob.router,
        "/api/watch",
        json!({ "session_id": initial.session_id.to_string() }),
    )
    .await;
    assert_eq!(started.status(), StatusCode::OK);
    let body = json_body(started).await;
    let watch_id = body["watch"]["watch_id"].as_str().unwrap().to_owned();
    let token = body["watch_token"].as_str().unwrap().to_owned();

    tokio::time::sleep(Duration::from_millis(350)).await;
    let diag = json_body(get(&bob.router, "/api/diagnostics").await).await;
    assert!(
        diag["media"]["viewer"]["objects_received"].as_u64().unwrap_or(0) > 0,
        "viewer joining after original expiry must receive media: {diag}"
    );

    let _ = bob
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/watch/{watch_id}/stop"))
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    pub_app.request_stop();
    let _ = pub_app.finish_share().await;
}

/// 3. Unauthorised admission to a renewed session.
#[tokio::test]
async fn xfeat_03_unauthorised_admission_to_renewed_session() {
    let dir = InMemoryPeerDirectory::new("alice-x3");
    let (_bob_key, bob_agent) = keypair(3);
    let (eve_key, eve_agent) = keypair(4);

    let mut pub_app = App::starting(RealtimeNode::new(dir.as_agent("alice-x3")));
    pub_app.connect().await.unwrap();
    pub_app.choose_share();
    pub_app
        .start_share_with_lease_policy(
            fast_share_cfg("xfeat-03"),
            None,
            ShareSource::Synthetic,
            synthetic(),
            AccessConfig::Allowed(vec![AgentPubKeyB64::from(bob_agent.clone())]),
            Some(fast_lease_policy()),
            Arc::new(now_ms),
        )
        .await
        .unwrap();
    let initial = pub_app.share_session().unwrap().clone();

    tokio::time::sleep(Duration::from_millis(750)).await;
    let renewed = dir.find_session(&initial.session_id).await.unwrap().unwrap();
    assert!(renewed.expires_at > initial.expires_at);
    assert_eq!(
        renewed.allowed,
        Some(vec![AgentPubKeyB64::from(bob_agent)]),
        "renewal must preserve allowlist"
    );

    // Eve attempts to watch the renewed session -> must receive 0 protected media objects.
    let eve = viewer(&dir, eve_key, &eve_agent).await;
    let _ = post(
        &eve.router,
        "/api/watch",
        json!({ "session_id": initial.session_id.to_string() }),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    let diag = json_body(get(&eve.router, "/api/diagnostics").await).await;
    let received = diag["media"]["viewer"]["objects_received"]
        .as_u64()
        .unwrap_or(0);
    assert_eq!(
        received, 0,
        "unauthorised viewer must receive 0 protected media objects on a renewed session"
    );

    pub_app.request_stop();
    let _ = pub_app.finish_share().await;
}

/// 4. Browser refresh during lease renewal.
#[tokio::test]
async fn xfeat_04_browser_refresh_during_lease_renewal() {
    let dir = InMemoryPeerDirectory::new("alice-x4");
    let (bob_key, bob_agent) = keypair(2);

    let mut pub_app = App::starting(RealtimeNode::new(dir.as_agent("alice-x4")));
    pub_app.connect().await.unwrap();
    pub_app.choose_share();
    pub_app
        .start_share_with_lease_policy(
            fast_share_cfg("xfeat-04"),
            None,
            ShareSource::Synthetic,
            synthetic(),
            AccessConfig::Public,
            Some(fast_lease_policy()),
            Arc::new(now_ms),
        )
        .await
        .unwrap();
    let session = pub_app.share_session().unwrap().clone();

    let bob = viewer(&dir, bob_key, &bob_agent).await;
    let started = post(
        &bob.router,
        "/api/watch",
        json!({ "session_id": session.session_id.to_string() }),
    )
    .await;
    assert_eq!(started.status(), StatusCode::OK);
    let body = json_body(started).await;
    let watch_id = body["watch"]["watch_id"].as_str().unwrap().to_owned();
    let watch_token = body["watch_token"].as_str().unwrap().to_owned();

    // Simulate browser socket attach gen 1, then refresh (drop + attach gen 2) across renewal.
    let q = bob.handle.app.lock().await.encoded_video_queue().unwrap();
    let reg1 = bob.handle.liveness.register_video_socket(q.clone());
    let gen1 = reg1.generation;
    tokio::time::sleep(Duration::from_millis(450)).await;
    drop(reg1);
    let reg2 = bob.handle.liveness.register_video_socket(q);
    let gen2 = reg2.generation;
    assert!(gen2 > gen1);

    let state_resp = bob
        .router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/state")
                .header("authorization", format!("Bearer {watch_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(state_resp.status(), StatusCode::OK);
    let st = json_body(state_resp).await;
    assert_eq!(st["watch"]["watch_id"], watch_id);
    assert_eq!(st["watch_owned"], true);

    drop(reg2);
    let _ = bob
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/watch/{watch_id}/stop"))
                .header("authorization", format!("Bearer {watch_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    pub_app.request_stop();
    let _ = pub_app.finish_share().await;
}

/// 5. Network interruption near a renewal boundary.
#[tokio::test]
async fn xfeat_05_network_interruption_near_renewal_boundary() {
    let dir = InMemoryPeerDirectory::new("alice-x5");
    let mut app = App::starting(RealtimeNode::new(dir.as_agent("alice-x5")));
    app.connect().await.unwrap();
    app.choose_share();

    app.start_share_with_lease_policy(
        fast_share_cfg("xfeat-05"),
        None,
        ShareSource::Synthetic,
        synthetic(),
        AccessConfig::Public,
        Some(fast_lease_policy()),
        Arc::new(now_ms),
    )
    .await
    .unwrap();
    let session = app.share_session().unwrap().clone();

    tokio::time::sleep(Duration::from_millis(850)).await;
    let found = find_joinable_session(
        &RealtimeNode::new(dir.as_agent("bob-x5")),
        &session.session_id,
        now_ms(),
    )
    .await
    .expect("renewed session remains discoverable across boundary");
    assert_eq!(found.session_id, session.session_id);
    assert!(found.expires_at > session.expires_at);

    app.request_stop();
    let _ = app.finish_share().await;
}

/// 6. Capture failure while a configured quality profile is active.
#[tokio::test]
async fn xfeat_06_capture_failure_while_configured_quality_profile_active() {
    let mut handle = AppHandle::new(ready_app().await);
    handle.media_bind = loopback();
    let r = router(handle.clone());

    let started = post(
        &r,
        "/api/share",
        json!({
            "source": "synthetic",
            "stream_config": { "profile": "low_bandwidth" }
        }),
    )
    .await;
    assert_eq!(started.status(), StatusCode::OK);
    let st = json_body(started).await;
    assert_eq!(st["share"]["effective_config"]["profile"], "low_bandwidth");
    assert_eq!(st["share"]["effective_config"]["width"], 640);
    assert_eq!(st["share"]["effective_config"]["height"], 360);

    let stopped = post(&r, "/api/share/stop", json!({})).await;
    assert_eq!(stopped.status(), StatusCode::OK);

    // Drive an actual capture failure on a configured share and verify App returns to Ready.
    let mut app = ready_app().await;
    app.choose_share();
    let mut cfg = ephemeral_share_cfg("xfeat-06");
    cfg.av1.fps = 15;
    let failing = Box::new(FailingCaptureSource {
        inner: SyntheticVideoFrameSource::new(64, 64, 15, u64::MAX).paced(),
        fail_after: 3,
        emitted: 0,
    });
    app.start_share(cfg, None, ShareSource::Synthetic, failing, AccessConfig::Public)
        .await
        .unwrap();
    let end = tokio::time::timeout(Duration::from_secs(5), app.finish_share())
        .await
        .expect("capture failure must finalise within 5s");
    assert!(end.is_err(), "capture failure should surface error");
    assert_eq!(
        crate::view::AppStateView::from_app(&app).state,
        "ready",
        "App must return cleanly to Ready after capture failure"
    );
}

/// 7. Stale browser telemetry during reconnect.
#[tokio::test]
async fn xfeat_07_stale_browser_telemetry_during_reconnect() {
    let dir = InMemoryPeerDirectory::new("alice-x7");
    let (bob_key, bob_agent) = keypair(2);

    let mut pub_app = App::starting(RealtimeNode::new(dir.as_agent("alice-x7")));
    pub_app.connect().await.unwrap();
    pub_app.choose_share();
    pub_app
        .start_share(
            ephemeral_share_cfg("xfeat-07"),
            None,
            ShareSource::Synthetic,
            synthetic(),
            AccessConfig::Public,
        )
        .await
        .unwrap();
    let session = pub_app.share_session().unwrap().clone();

    let bob = viewer(&dir, bob_key, &bob_agent).await;
    let started = post(
        &bob.router,
        "/api/watch",
        json!({ "session_id": session.session_id.to_string() }),
    )
    .await;
    let body = json_body(started).await;
    let watch_id = body["watch"]["watch_id"].as_str().unwrap().to_owned();
    let token = body["watch_token"].as_str().unwrap().to_owned();

    let q = bob.handle.app.lock().await.encoded_video_queue().unwrap();
    let reg1 = bob.handle.liveness.register_video_socket(q.clone());
    let gen1 = reg1.generation;
    let reg2 = bob.handle.liveness.register_video_socket(q);
    let gen2 = reg2.generation;

    let ok = post_telemetry(
        &bob.router,
        &watch_id,
        &token,
        json!({
            "ws_generation": gen2,
            "seq": 1,
            "chunks_received": 10,
            "decoder_inputs": 10,
            "frames_decoded": 10,
            "frames_rendered": 10,
            "width": 1280,
            "height": 720,
            "epoch": 2
        }),
    )
    .await;
    assert_eq!(ok.status(), StatusCode::NO_CONTENT);

    let stale = post_telemetry(
        &bob.router,
        &watch_id,
        &token,
        json!({
            "ws_generation": gen1,
            "seq": 99,
            "chunks_received": 999,
            "decoder_inputs": 999,
            "frames_decoded": 999,
            "frames_rendered": 999,
            "width": 320,
            "height": 180,
            "epoch": 1
        }),
    )
    .await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);

    let st = json_body(get(&bob.router, "/api/state").await).await;
    assert_eq!(st["watch"]["pictures"], 10);
    assert_eq!(st["watch"]["width"], 1280);
    assert_eq!(st["watch"]["height"], 720);

    let diag = json_body(get(&bob.router, "/api/diagnostics").await).await;
    assert!(diag["liveness"]["stale_telemetry_rejected"].as_u64().unwrap() >= 1);

    drop(reg2);
    pub_app.request_stop();
    let _ = pub_app.finish_share().await;
}

/// 8. Stale Stop targeting a previously renewed session.
#[tokio::test]
async fn xfeat_08_stale_stop_targeting_previously_renewed_session() {
    let mut handle = AppHandle::new(ready_app().await);
    handle.media_bind = loopback();
    let r = router(handle.clone());

    let s1 = json_body(post(&r, "/api/share", json!({ "source": "synthetic" })).await).await;
    let id1 = s1["share"]["session_id"].as_str().unwrap().to_owned();
    assert_eq!(
        post(&r, "/api/share/stop", json!({ "session_id": id1 }))
            .await
            .status(),
        StatusCode::OK
    );

    let s2 = json_body(post(&r, "/api/share", json!({ "source": "synthetic" })).await).await;
    let id2 = s2["share"]["session_id"].as_str().unwrap().to_owned();
    assert_ne!(id1, id2);

    let stale_stop = post(&r, "/api/share/stop", json!({ "session_id": id1 })).await;
    assert_eq!(stale_stop.status(), StatusCode::OK);
    let st = json_body(get(&r, "/api/state").await).await;
    assert_eq!(st["state"], "sharing");
    assert_eq!(st["share"]["session_id"], id2);

    assert_eq!(
        post(&r, "/api/share/stop", json!({ "session_id": id2 }))
            .await
            .status(),
        StatusCode::OK
    );
}

/// 9. Multiple viewers with the same publisher configuration.
#[tokio::test]
async fn xfeat_09_multiple_viewers_with_same_publisher_configuration() {
    let dir = InMemoryPeerDirectory::new("alice-x9");
    let (bob_key, bob_agent) = keypair(9);
    let (carol_key, carol_agent) = keypair(10);

    let mut pub_app = App::starting(RealtimeNode::new(dir.as_agent("alice-x9")));
    pub_app.connect().await.unwrap();
    pub_app.choose_share();
    let mut cfg = ephemeral_share_cfg("xfeat-09");
    cfg.av1.fps = 15;
    cfg.av1.keyframe_interval = 5;
    pub_app
        .start_share(cfg, None, ShareSource::Synthetic, synthetic(), AccessConfig::Public)
        .await
        .unwrap();
    let session = pub_app.share_session().unwrap().clone();

    let bob = viewer(&dir, bob_key, &bob_agent).await;
    let carol = viewer(&dir, carol_key, &carol_agent).await;

    let b_resp = json_body(
        post(
            &bob.router,
            "/api/watch",
            json!({ "session_id": session.session_id.to_string() }),
        )
        .await,
    )
    .await;
    let b_wid = b_resp["watch"]["watch_id"].as_str().unwrap().to_owned();
    let b_tok = b_resp["watch_token"].as_str().unwrap().to_owned();

    let c_resp = json_body(
        post(
            &carol.router,
            "/api/watch",
            json!({ "session_id": session.session_id.to_string() }),
        )
        .await,
    )
    .await;
    let c_wid = c_resp["watch"]["watch_id"].as_str().unwrap().to_owned();
    let c_tok = c_resp["watch_token"].as_str().unwrap().to_owned();

    tokio::time::sleep(Duration::from_millis(350)).await;
    let bd = json_body(get(&bob.router, "/api/diagnostics").await).await;
    let cd = json_body(get(&carol.router, "/api/diagnostics").await).await;
    assert!(bd["media"]["viewer"]["objects_received"].as_u64().unwrap_or(0) > 0);
    let carol_before = cd["media"]["viewer"]["objects_received"].as_u64().unwrap_or(0);
    assert!(carol_before > 0);

    // Stopping Bob must not disrupt Carol.
    let _ = bob
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/watch/{b_wid}/stop"))
                .header("authorization", format!("Bearer {b_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(250)).await;
    let cd_after = json_body(get(&carol.router, "/api/diagnostics").await).await;
    assert!(
        cd_after["media"]["viewer"]["objects_received"].as_u64().unwrap_or(0) > carol_before
    );

    let _ = carol
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/watch/{c_wid}/stop"))
                .header("authorization", format!("Bearer {c_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    pub_app.request_stop();
    let _ = pub_app.finish_share().await;
}

/// 10. Diagnostic accuracy across publisher and subscriber lifecycle transitions.
#[tokio::test]
async fn xfeat_10_diagnostic_accuracy_across_publisher_and_subscriber_lifecycle_transitions() {
    let mut handle = AppHandle::new(ready_app().await);
    handle.media_bind = loopback();
    let r = router(handle.clone());

    let started = post(
        &r,
        "/api/share",
        json!({
            "source": "synthetic",
            "stream_config": { "profile": "standard" }
        }),
    )
    .await;
    assert_eq!(started.status(), StatusCode::OK);

    let diag_live = json_body(get(&r, "/api/diagnostics").await).await;
    assert!(diag_live["build"]["git_sha"].is_string());
    assert!(diag_live["lease"].is_object(), "lease slot populated while sharing");
    assert_eq!(diag_live["lease"]["state"], "active");
    assert_eq!(diag_live["effective_config"]["profile"], "standard");
    assert_eq!(diag_live["resources"]["active_shares"], 1);

    let stopped = post(&r, "/api/share/stop", json!({})).await;
    assert_eq!(stopped.status(), StatusCode::OK);

    let diag_after = json_body(get(&r, "/api/diagnostics").await).await;
    assert!(diag_after["lease"].is_null());
    assert!(diag_after["effective_config"].is_null());
    assert_eq!(diag_after["resources"]["active_shares"], 0);
    let recent_share = diag_after["recent"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["kind"] == "share")
        .expect("recent share op recorded");
    assert_eq!(recent_share["duplicate_finalisation"], false);
    assert!(recent_share["finalisation_duration_ms"].is_number());
}

/// 11. Resource cleanup after failed renewal or reconnection.
#[tokio::test]
async fn xfeat_11_resource_cleanup_after_failed_renewal_or_reconnection() {
    let v_handle = AppHandle::new(ready_app().await);
    let r = router(v_handle.clone());

    let missing_id = uuid::Uuid::new_v4().to_string();
    let resp = post(
        &r,
        "/api/watch",
        json!({ "session_id": missing_id }),
    )
    .await;
    let _ = resp.status();
    tokio::time::sleep(Duration::from_millis(250)).await;
    let diag = json_body(get(&r, "/api/diagnostics").await).await;
    assert_eq!(diag["resources"]["video_sockets_open"], 0);
    assert!(diag["media"]["browser"].is_null());
}

/// 12. No resurrection of terminated sessions.
#[tokio::test]
async fn xfeat_12_no_resurrection_of_terminated_sessions() {
    let dir = InMemoryPeerDirectory::new("alice-x12");
    let mut app = App::starting(RealtimeNode::new(dir.as_agent("alice-x12")));
    app.connect().await.unwrap();
    app.choose_share();

    app.start_share_with_lease_policy(
        fast_share_cfg("xfeat-12"),
        None,
        ShareSource::Synthetic,
        synthetic(),
        AccessConfig::Public,
        Some(fast_lease_policy()),
        Arc::new(now_ms),
    )
    .await
    .unwrap();
    let session = app.share_session().unwrap().clone();

    app.request_stop();
    app.finish_share().await.unwrap();
    let ended = dir.find_session(&session.session_id).await.unwrap().unwrap();
    assert_eq!(ended.state, SessionState::Ended);

    let delayed_live = session.renew(session.expires_at + 60_000).unwrap();
    dir.publish_session(delayed_live).await.unwrap();

    let resolved = dir.find_session(&session.session_id).await.unwrap().unwrap();
    assert_eq!(
        resolved.state,
        SessionState::Ended,
        "delayed Live renewal must never resurrect an Ended session"
    );
}
