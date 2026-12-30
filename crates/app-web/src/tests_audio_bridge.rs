//! Sprint 2.5 Deliverable B: comprehensive tests for the authenticated browser audio bridge
//! (`GET /api/watch/audio`, `audio_wire`, `audio_queue`, `audio_ws`, `ownership`, `telemetry`).

use crate::audio_queue::{AudioBridgeState, EncodedAudioQueue};
use crate::audio_wire::{
    decode_audio_packet, timestamp_us_for, AudioConfigFrame, AudioStreamConfig, AvAlignment,
    NATIVE_AUDIO_HEADER_LEN, NATIVE_AUDIO_HEADER_VERSION,
};
use crate::audio_ws::{
    CLOSE_MISSING_METADATA, CLOSE_NO_AUDIO_TRACK, CLOSE_SUPERSEDED, CLOSE_WATCH_ENDED,
};
use crate::routes::{router, spawn_abandoned_watch_watchdog, AppHandle};
use bytes::{BufMut, BytesMut};
use futures::StreamExt;
use holochain_moq_app::{AccessConfig, App, ShareSource};
use holochain_moq_audio::SyntheticAudioFrameSource;
use holochain_moq_node::{InMemoryPeerDirectory, RealtimeNode, RetryPolicy};
use holochain_moq_realtime::MediaObject;
use holochain_moq_screenshare::{ShareConfig, ShareSound};
use holochain_moq_video::{SyntheticVideoFrameSource, VideoFrameSource};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{
        client::IntoClientRequest,
        http::{header, HeaderValue},
        Message,
    },
};

fn loopback() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

fn ephemeral_share_cfg(label: &str) -> ShareConfig {
    ShareConfig {
        bind: loopback(),
        cert_dir: std::env::temp_dir().join(format!(
            "moq-audio-bridge-{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        )),
        av1: holochain_moq_codec_av1::Av1Config {
            fps: 15,
            keyframe_interval: 5,
            ..Default::default()
        },
        title: Some("audio bridge test".into()),
        session_ttl: Duration::from_secs(3600),
    }
}

fn synthetic_video() -> Box<dyn VideoFrameSource> {
    Box::new(SyntheticVideoFrameSource::new(16, 16, 15, u64::MAX).paced())
}

fn native_audio_object(seq: u64, spc: u32, rate: u32, opus: &[u8]) -> MediaObject {
    let start_sample = seq * spc as u64;
    let ts = timestamp_us_for(start_sample, rate);
    let mut payload = BytesMut::with_capacity(NATIVE_AUDIO_HEADER_LEN + opus.len());
    payload.put_u8(NATIVE_AUDIO_HEADER_VERSION);
    payload.put_u64(start_sample);
    payload.put_u64(ts);
    payload.put_u32(spc);
    payload.put_slice(opus);
    MediaObject {
        group: seq,
        sequence: seq,
        timestamp_ms: ts / 1000,
        random_access: true,
        payload: payload.freeze(),
    }
}

/// Start a live publisher + decode-free browser watch on a real loopback axum server,
/// returning `(addr, handle, publisher_app, watch_id, watch_token)`.
async fn start_live_watch_server(
    label: &str,
) -> (
    SocketAddr,
    AppHandle<InMemoryPeerDirectory>,
    App<InMemoryPeerDirectory>,
    String,
    String,
) {
    let pub_dir = InMemoryPeerDirectory::new("alice");
    let watch_dir = pub_dir.as_agent("bob");

    let mut publisher = App::starting(RealtimeNode::new(pub_dir));
    publisher.connect().await.unwrap();
    assert!(publisher.choose_share());
    publisher
        .start_share(
            ephemeral_share_cfg(label),
            None,
            ShareSource::Synthetic,
            synthetic_video(),
            AccessConfig::Public,
        )
        .await
        .unwrap();
    let session_id = publisher.share_session().unwrap().session_id;

    let mut viewer = App::starting(RealtimeNode::new(watch_dir));
    viewer.connect().await.unwrap();
    assert!(viewer.choose_watch());
    assert!(viewer.enter_selecting());
    let queue = viewer
        .start_watch_encoded(session_id, RetryPolicy::live_recovery(), 64)
        .await
        .unwrap();
    queue.prepare_browser();

    let handle = AppHandle::new(viewer);
    let (watch_id, token) = handle.registry().issue(&session_id.to_string());
    let token_str = token.as_str().to_string();
    handle.bind_audio_bridge(watch_id.clone(), AudioBridgeState::NoAudioTrack);

    let listener = TcpListener::bind(loopback()).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app_router = router(handle.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app_router).await;
    });

    (addr, handle, publisher, watch_id, token_str)
}

async fn stop_publisher(mut publisher: App<InMemoryPeerDirectory>) {
    publisher.request_stop();
    let _ = publisher.finish_share().await;
}

fn ws_request(
    addr: SocketAddr,
    protocols: Option<&str>,
    origin: Option<&str>,
    host_override: Option<&str>,
) -> tokio_tungstenite::tungstenite::http::Request<()> {
    let mut req = format!("ws://{addr}/api/watch/audio")
        .into_client_request()
        .unwrap();
    if let Some(proto) = protocols {
        req.headers_mut().insert(
            header::SEC_WEBSOCKET_PROTOCOL,
            HeaderValue::from_str(proto).unwrap(),
        );
    }
    if let Some(o) = origin {
        req.headers_mut()
            .insert(header::ORIGIN, HeaderValue::from_str(o).unwrap());
    }
    if let Some(h) = host_override {
        req.headers_mut()
            .insert(header::HOST, HeaderValue::from_str(h).unwrap());
    }
    req
}

fn ws_video_request(
    addr: SocketAddr,
    protocols: &str,
) -> tokio_tungstenite::tungstenite::http::Request<()> {
    let mut req = format!("ws://{addr}/api/watch/video")
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        header::SEC_WEBSOCKET_PROTOCOL,
        HeaderValue::from_str(protocols).unwrap(),
    );
    req
}

fn expect_http_status(
    res: Result<
        (
            tokio_tungstenite::WebSocketStream<
                tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
            >,
            tokio_tungstenite::tungstenite::http::Response<Option<Vec<u8>>>,
        ),
        tokio_tungstenite::tungstenite::Error,
    >,
    expected: u16,
) {
    match res {
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
            assert_eq!(resp.status().as_u16(), expected);
        }
        other => panic!("expected HTTP {expected}, got {other:?}"),
    }
}

#[tokio::test]
async fn pre_upgrade_guard_and_auth_reject_unauthenticated_and_cross_origin_requests() {
    let (addr, handle, publisher, _watch_id, token) = start_live_watch_server("auth").await;
    let valid_proto = format!("moq-watch.v1, moq-watch-token.{token}");

    // 1. Cross-origin Origin -> 403 before upgrade.
    expect_http_status(
        connect_async(ws_request(
            addr,
            Some(&valid_proto),
            Some("http://evil.example"),
            None,
        ))
        .await,
        403,
    );
    // 2. Origin: null -> 403 before upgrade.
    expect_http_status(
        connect_async(ws_request(addr, Some(&valid_proto), Some("null"), None)).await,
        403,
    );
    // 3. Non-loopback Host -> 403 before upgrade.
    expect_http_status(
        connect_async(ws_request(
            addr,
            Some(&valid_proto),
            None,
            Some("evil.example:4480"),
        ))
        .await,
        403,
    );
    // 4. Missing Sec-WebSocket-Protocol -> 401.
    expect_http_status(connect_async(ws_request(addr, None, None, None)).await, 401);
    // 5. Missing moq-watch.v1 (only token) -> 401.
    expect_http_status(
        connect_async(ws_request(
            addr,
            Some(&format!("moq-watch-token.{token}")),
            None,
            None,
        ))
        .await,
        401,
    );
    // 6. Missing token (only moq-watch.v1) -> 401.
    expect_http_status(
        connect_async(ws_request(addr, Some("moq-watch.v1"), None, None)).await,
        401,
    );
    // 7. Malformed token (short / uppercase) -> 401.
    expect_http_status(
        connect_async(ws_request(
            addr,
            Some("moq-watch.v1, moq-watch-token.NOTHEX"),
            None,
            None,
        ))
        .await,
        401,
    );
    // 8. Wrong token (well-formed 64 hex) -> 403.
    let wrong = "0".repeat(64);
    expect_http_status(
        connect_async(ws_request(
            addr,
            Some(&format!("moq-watch.v1, moq-watch-token.{wrong}")),
            None,
            None,
        ))
        .await,
        403,
    );

    assert_eq!(handle.liveness.audio_sockets_open(), 0);
    stop_publisher(publisher).await;
}

#[tokio::test]
async fn video_only_and_missing_metadata_sessions_close_with_contract_codes() {
    let (addr, handle, publisher, watch_id, token) = start_live_watch_server("notrack").await;
    let valid_proto = format!("moq-watch.v1, moq-watch-token.{token}");

    // Default state is NoAudioTrack -> negotiates moq-watch.v1 only, closes with 4010.
    let (mut ws, resp) = connect_async(ws_request(addr, Some(&valid_proto), None, None))
        .await
        .unwrap();
    assert_eq!(
        resp.headers()
            .get(header::SEC_WEBSOCKET_PROTOCOL)
            .and_then(|v| v.to_str().ok()),
        Some("moq-watch.v1"),
        "must negotiate only moq-watch.v1 and never echo token"
    );
    let msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    match msg {
        Message::Close(Some(frame)) => {
            assert_eq!(u16::from(frame.code), CLOSE_NO_AUDIO_TRACK);
            assert_eq!(frame.reason, "no_audio_track");
        }
        other => panic!("expected Close(4010), got {other:?}"),
    }

    // MissingMetadata -> closes with 4011.
    handle.bind_audio_bridge(watch_id, AudioBridgeState::MissingMetadata);
    let (mut ws2, _) = connect_async(ws_request(addr, Some(&valid_proto), None, None))
        .await
        .unwrap();
    let msg2 = tokio::time::timeout(Duration::from_secs(2), ws2.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    match msg2 {
        Message::Close(Some(frame)) => {
            assert_eq!(u16::from(frame.code), CLOSE_MISSING_METADATA);
            assert_eq!(frame.reason, "missing_audio_metadata");
        }
        other => panic!("expected Close(4011), got {other:?}"),
    }

    stop_publisher(publisher).await;
}

#[tokio::test]
async fn streams_config_then_unchanged_native_opus_packets_and_supports_supersession() {
    let (addr, handle, publisher, watch_id, token) = start_live_watch_server("stream").await;
    let valid_proto = format!("moq-watch.v1, moq-watch-token.{token}");

    let config = AudioStreamConfig {
        sample_rate: 48_000,
        channels: 2,
        frame_duration_us: 20_000,
        alignment: Some(AvAlignment {
            audio_start_sample: 96_000,
            video_timestamp_ms: 1_500,
        }),
    };
    let audio_queue = Arc::new(EncodedAudioQueue::new(config).unwrap());
    handle.bind_audio_bridge(
        watch_id.clone(),
        AudioBridgeState::Ready(audio_queue.clone()),
    );

    // Connect audio consumer generation 1.
    let (mut ws1, _) = connect_async(ws_request(addr, Some(&valid_proto), None, None))
        .await
        .unwrap();

    // First message MUST be OP_AUDIO_CONFIG (0x02) with audio_generation = 1.
    let first = tokio::time::timeout(Duration::from_secs(2), ws1.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let Message::Binary(cfg_bytes) = first else {
        panic!("expected Binary AudioConfig, got {first:?}");
    };
    let decoded_cfg = AudioConfigFrame::decode(&cfg_bytes).unwrap();
    assert_eq!(decoded_cfg.epoch, 0);
    assert_eq!(decoded_cfg.audio_generation, 1);
    assert_eq!(decoded_cfg.config, config);

    // Push a native Opus packet and verify byte-for-byte preservation.
    let obj0 = native_audio_object(0, 960, 48_000, &[0xfc, 0x11, 0x22, 0x33]);
    audio_queue.push_packet(obj0.clone());

    let pkt_msg = tokio::time::timeout(Duration::from_secs(2), ws1.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let Message::Binary(pkt_bytes) = pkt_msg else {
        panic!("expected Binary AudioPacket, got {pkt_msg:?}");
    };
    let parsed = decode_audio_packet(&pkt_bytes, 48_000).unwrap();
    assert_eq!(parsed.epoch, 0);
    assert_eq!(parsed.sequence, 0);
    assert_eq!(parsed.native_payload, &obj0.payload[..]);
    assert_eq!(parsed.opus_packet, &[0xfc, 0x11, 0x22, 0x33]);

    // Unauthorized replacement attempt MUST NOT supersede generation 1.
    let wrong = "f".repeat(64);
    expect_http_status(
        connect_async(ws_request(
            addr,
            Some(&format!("moq-watch.v1, moq-watch-token.{wrong}")),
            None,
            None,
        ))
        .await,
        403,
    );
    assert_eq!(handle.liveness.current_audio_socket_generation(), 1);

    // Authorized replacement (generation 2) supersedes generation 1.
    let (mut ws2, _) = connect_async(ws_request(addr, Some(&valid_proto), None, None))
        .await
        .unwrap();

    // Generation 2 receives 0x02 with audio_generation = 2.
    let cfg2 = tokio::time::timeout(Duration::from_secs(2), ws2.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let Message::Binary(cfg2_bytes) = cfg2 else {
        panic!("expected Binary AudioConfig for gen 2, got {cfg2:?}");
    };
    assert_eq!(
        AudioConfigFrame::decode(&cfg2_bytes)
            .unwrap()
            .audio_generation,
        2
    );

    // Generation 1 receives Close(4009) superseded.
    let close1 = tokio::time::timeout(Duration::from_secs(2), ws1.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    match close1 {
        Message::Close(Some(frame)) => {
            assert_eq!(u16::from(frame.code), CLOSE_SUPERSEDED);
        }
        other => panic!("expected Close(4009) on superseded socket, got {other:?}"),
    }
    drop(ws1);

    // Generation 1 teardown MUST NOT detach generation 2; push epoch 1 config + packet.
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(handle.liveness.audio_sockets_open(), 1);

    audio_queue.push_config(1, config).unwrap();
    let obj1 = native_audio_object(1, 960, 48_000, &[0xfc, 0x44, 0x55]);
    audio_queue.push_packet(obj1.clone());

    let reconfig = tokio::time::timeout(Duration::from_secs(2), ws2.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let Message::Binary(reconfig_bytes) = reconfig else {
        panic!("expected epoch 1 AudioConfig, got {reconfig:?}");
    };
    let parsed_reconfig = AudioConfigFrame::decode(&reconfig_bytes).unwrap();
    assert_eq!(parsed_reconfig.epoch, 1);
    assert_eq!(parsed_reconfig.audio_generation, 2);

    let pkt2 = tokio::time::timeout(Duration::from_secs(2), ws2.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let Message::Binary(pkt2_bytes) = pkt2 else {
        panic!("expected epoch 1 AudioPacket, got {pkt2:?}");
    };
    let parsed2 = decode_audio_packet(&pkt2_bytes, 48_000).unwrap();
    assert_eq!(parsed2.epoch, 1);
    assert_eq!(parsed2.sequence, 1);
    assert_eq!(parsed2.native_payload, &obj1.payload[..]);

    // Verify conservation invariant on queue snapshot.
    let snap = audio_queue.snapshot();
    assert_eq!(
        snap.objects_received,
        snap.objects_forwarded + snap.discards.total() + snap.queue_depth as u64
    );

    drop(ws2);
    stop_publisher(publisher).await;
}

#[tokio::test]
async fn open_audio_socket_does_not_prevent_abandoned_watch_cleanup() {
    let (addr, handle, publisher, watch_id, token) = start_live_watch_server("abandon").await;
    let valid_proto = format!("moq-watch.v1, moq-watch-token.{token}");

    let config = AudioStreamConfig {
        sample_rate: 48_000,
        channels: 1,
        frame_duration_us: 20_000,
        alignment: None,
    };
    let audio_queue = Arc::new(EncodedAudioQueue::new(config).unwrap());
    handle.bind_audio_bridge(watch_id, AudioBridgeState::Ready(audio_queue));

    // Open ONLY /api/watch/audio (no video socket, no state polls).
    let (mut ws, _) = connect_async(ws_request(addr, Some(&valid_proto), None, None))
        .await
        .unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(handle.liveness.audio_sockets_open(), 1);
    assert_eq!(handle.liveness.video_sockets_open(), 0);

    // Spawn abandonment watchdog with short idle threshold.
    let watchdog = spawn_abandoned_watch_watchdog(
        handle.clone(),
        Duration::from_millis(80),
        Duration::from_millis(20),
    );

    // Watch must be abandoned and audio socket closed with 4001.
    let close_msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("abandoned watch watchdog must close audio socket")
        .unwrap()
        .unwrap();
    match close_msg {
        Message::Close(Some(frame)) => {
            assert_eq!(u16::from(frame.code), CLOSE_WATCH_ENDED);
        }
        other => panic!("expected Close(4001) on watch abandonment, got {other:?}"),
    }
    watchdog.abort();
    stop_publisher(publisher).await;
}

#[tokio::test]
async fn explicit_watch_stop_cancels_video_and_audio_browser_sockets() {
    let (addr, handle, publisher, watch_id, token) = start_live_watch_server("joint-stop").await;
    let valid_proto = format!("moq-watch.v1, moq-watch-token.{token}");
    let config = AudioStreamConfig {
        sample_rate: 48_000,
        channels: 1,
        frame_duration_us: 20_000,
        alignment: None,
    };
    let audio_queue = Arc::new(EncodedAudioQueue::new(config).unwrap());
    handle.bind_audio_bridge(watch_id.clone(), AudioBridgeState::Ready(audio_queue));

    let (mut audio, _) = connect_async(ws_request(addr, Some(&valid_proto), None, None))
        .await
        .unwrap();
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(2), audio.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        Message::Binary(_)
    ));
    let (mut video, _) = connect_async(ws_video_request(addr, &valid_proto))
        .await
        .unwrap();
    assert!(tokio::time::timeout(Duration::from_secs(2), video.next())
        .await
        .unwrap()
        .is_some());
    assert_eq!(handle.liveness.video_sockets_open(), 1);
    assert_eq!(handle.liveness.audio_sockets_open(), 1);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri(format!("/api/watch/{watch_id}/stop"))
        .header("authorization", format!("Bearer {token}"))
        .body(axum::body::Body::empty())
        .unwrap();
    let response = tower::ServiceExt::oneshot(router(handle.clone()), request)
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);

    // Frames already written before the stop response can still be buffered in the
    // client. Drain those until the server's close frame; do not treat a pre-stop frame
    // as a failure of socket cancellation.
    for (label, ws) in [("audio", &mut audio), ("video", &mut video)] {
        let close = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                match ws.next().await {
                    Some(Ok(Message::Binary(_))) => continue,
                    Some(Ok(Message::Close(frame))) => return frame,
                    other => panic!("expected {label} watch-ended close, got {other:?}"),
                }
            }
        })
        .await
        .unwrap();
        let frame = close.expect("server should send an explicit close code");
        assert_eq!(
            u16::from(frame.code),
            CLOSE_WATCH_ENDED,
            "{label} connection must close with the owning watch"
        );
    }

    stop_publisher(publisher).await;
}

#[tokio::test]
async fn audio_telemetry_sanitizes_unaligned_skew_and_invalid_labels() {
    let mut store = crate::telemetry::BrowserTelemetryStore::default();
    let mut report = crate::telemetry::BrowserTelemetryReport {
        seq: 1,
        ws_generation: Some(1),
        epoch: 0,
        chunks_received: 5,
        decoder_inputs: 5,
        frames_decoded: 5,
        frames_rendered: 5,
        dropped_before_render: 0,
        decoder_errors: 0,
        waiting_for_keyframe: false,
        discarded_waiting_for_keyframe: 0,
        discarded_old_epoch: 0,
        render_backlog: 0,
        width: 1280,
        height: 720,
        decode_fps: Some(15.0),
        render_fps: Some(15.0),
        first_decoded_ms: Some(100.0),
        first_rendered_ms: Some(110.0),
        refresh_recovery_ms: None,
        avg_decode_ms: Some(3.0),
        avg_render_delay_ms: Some(5.0),
        js_heap_used_mb: Some(20.0),
        js_heap_limit_mb: Some(2048.0),
        hardware_concurrency: Some(4),
        audio: Some(crate::telemetry::BrowserAudioTelemetry {
            state: "playing".into(),
            audio_generation: 2,
            epoch: 1,
            sample_rate: 48_000,
            channels: 2,
            output_sample_rate: 48_000,
            clock_source: "output_timestamp".into(),
            sync_mode: "unaligned".into(),
            packets_received: 10,
            packets_decoded: 10,
            silence_ms: 0.0,
            buffer_fill_ms: 50.0,
            resampler_ratio: 1.0,
            // Must be cleared when sync_mode != "audio_master"
            av_skew_ms: Some(12.5),
            ..Default::default()
        }),
    };

    // Exercise route-level sanitization via POST /api/watch/{id}/telemetry.
    let (_addr, handle, publisher, watch_id, token) = start_live_watch_server("telem").await;
    let app_router = router(handle.clone());
    let req = axum::http::Request::builder()
        .method("POST")
        .uri(format!("/api/watch/{watch_id}/telemetry"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            serde_json::to_string(&report).unwrap(),
        ))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app_router, req).await.unwrap();
    assert_eq!(resp.status(), axum::http::StatusCode::NO_CONTENT);

    let snap = handle.telemetry().snapshot_for(&watch_id).unwrap();
    let audio = snap.audio.unwrap();
    assert_eq!(audio.sync_mode, "unaligned");
    assert_eq!(
        audio.av_skew_ms, None,
        "unaligned mode must never report fabricated skew"
    );

    // In audio_master mode, finite av_skew_ms is preserved.
    report.seq = 2;
    report.audio.as_mut().unwrap().sync_mode = "audio_master".into();
    report.audio.as_mut().unwrap().av_skew_ms = Some(-4.2);
    let _ = store.ingest(&watch_id, 0, report, std::time::Instant::now());
    assert_eq!(
        store
            .snapshot_for(&watch_id)
            .unwrap()
            .audio
            .unwrap()
            .av_skew_ms,
        Some(-4.2)
    );

    stop_publisher(publisher).await;
}

/// Ending the watch closes the audio socket at once even while another request holds the app lock
/// (the socket checks the app under that lock on every tick).
#[tokio::test]
async fn a_held_app_lock_does_not_delay_closing_the_audio_socket() {
    let (addr, handle, publisher, watch_id, token) = start_live_watch_server("audio-lock").await;
    let valid_proto = format!("moq-watch.v1, moq-watch-token.{token}");
    let config = AudioStreamConfig {
        sample_rate: 48_000,
        channels: 1,
        frame_duration_us: 20_000,
        alignment: None,
    };
    let audio_queue = Arc::new(EncodedAudioQueue::new(config).unwrap());
    handle.bind_audio_bridge(watch_id, AudioBridgeState::Ready(audio_queue));
    let (mut audio, _) = connect_async(ws_request(addr, Some(&valid_proto), None, None))
        .await
        .unwrap();
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(2), audio.next())
            .await
            .unwrap(),
        Some(Ok(Message::Binary(_)))
    ));

    let app = handle.app.lock().await;
    // Several drain ticks: the socket task is now waiting for the lock held here.
    tokio::time::sleep(Duration::from_millis(100)).await;
    {
        let mut registry = handle.registry();
        registry.end_current(serde_json::Value::Null);
        handle.liveness.cancel_watch_sockets();
    }
    match tokio::time::timeout(Duration::from_secs(2), audio.next()).await {
        Ok(Some(Ok(Message::Close(Some(frame))))) => {
            assert_eq!(u16::from(frame.code), CLOSE_WATCH_ENDED)
        }
        other => panic!("expected a watch-ended close while the lock is held, got {other:?}"),
    }
    drop(app);
    stop_publisher(publisher).await;
}

async fn json_request(
    router: &axum::Router,
    method: &str,
    path: &str,
    body: serde_json::Value,
) -> serde_json::Value {
    use http_body_util::BodyExt;
    let request = axum::http::Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap();
    let response = tower::ServiceExt::oneshot(router.clone(), request)
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK, "{path}");
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

/// The whole way: a share with sound, a watch started over HTTP, and the browser's audio socket.
#[tokio::test(flavor = "multi_thread")]
async fn the_sound_of_a_share_reaches_the_browser_with_its_sync_point() {
    let pub_dir = InMemoryPeerDirectory::new("alice");
    let watch_dir = pub_dir.as_agent("bob");
    let mut publisher = App::starting(RealtimeNode::new(pub_dir));
    publisher.connect().await.unwrap();
    assert!(publisher.choose_share());
    let tone = SyntheticAudioFrameSource::new(48_000, 1, 960, u64::MAX).paced();
    publisher
        .start_share_with_sound(
            ephemeral_share_cfg("share-sound"),
            None,
            ShareSource::Synthetic,
            synthetic_video(),
            AccessConfig::Public,
            Some(ShareSound::new(Box::new(tone), 48_000, 1, 960).unwrap()),
        )
        .await
        .unwrap();
    let session_id = publisher.share_session().unwrap().session_id.to_string();

    let mut viewer = App::starting(RealtimeNode::new(watch_dir));
    viewer.connect().await.unwrap();
    let handle = AppHandle::new(viewer);
    let r = router(handle.clone());
    let listener = TcpListener::bind(loopback()).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = r.clone();
    tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });

    let body = serde_json::json!({ "session_id": session_id });
    let watching = json_request(&r, "POST", "/api/watch", body).await;
    let token = watching["watch_token"].as_str().unwrap().to_string();
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let state = json_request(&r, "GET", "/api/state", serde_json::Value::Null).await;
            if state["watch"]["sound"] == true {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the page was never told that the share has sound");

    let proto = format!("moq-watch.v1, moq-watch-token.{token}");
    let (mut ws, _) = connect_async(ws_request(addr, Some(&proto), None, None))
        .await
        .unwrap();
    let (mut configs, mut packets, mut aligned) = (0, 0, false);
    let mut next_sample = None;
    tokio::time::timeout(Duration::from_secs(20), async {
        while !(aligned && packets >= 20) {
            let Some(Ok(Message::Binary(bytes))) = ws.next().await else {
                panic!("the audio socket ended early");
            };
            if let Ok(config) = AudioConfigFrame::decode(&bytes) {
                configs += 1;
                assert_eq!(config.epoch, 0);
                assert_eq!(config.config.sample_rate, 48_000);
                assert_eq!(config.config.channels, 1);
                assert_eq!(config.config.frame_duration_us, 20_000);
                aligned |= config.config.alignment.is_some();
            } else {
                assert!(configs > 0, "a packet before its format");
                let packet = decode_audio_packet(&bytes, 48_000).unwrap();
                assert_eq!(packet.epoch, 0);
                let start = packet.sequence * 960;
                assert!(next_sample.is_none_or(|next| start >= next));
                next_sample = Some(start + 960);
                packets += 1;
            }
        }
    })
    .await
    .expect("no sound with a sync point reached the browser");

    stop_publisher(publisher).await;
    let closed = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Binary(_))) => continue,
                other => return other,
            }
        }
    })
    .await
    .expect("the audio socket outlived the share");
    assert!(
        matches!(closed, Some(Ok(Message::Close(_))) | None),
        "{closed:?}"
    );
}
