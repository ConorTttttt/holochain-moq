//! `GET /api/watch/audio`: authenticated, generation-fenced browser Opus audio WebSocket.
//!
//! Implements `docs/sprint25/AUDIO-CONTRACT.md` (§1–§11, §20):
//! - Pre-upgrade Host/Origin guard + `Sec-WebSocket-Protocol: moq-watch.v1, moq-watch-token.<64-hex>`
//!   (negotiates only `moq-watch.v1`, never echoes token).
//! - Independent single-consumer audio socket generation (`Liveness::register_audio_socket`),
//!   superseding an old audio socket ONLY after the new owner passes admission.
//! - Audio admission, traffic, and disconnect NEVER refresh `WatchRegistry.last_owner_contact`
//!   and NEVER prevent `spawn_abandoned_watch_watchdog` from ending an abandoned watch.
//! - Bounded `250 ms` per-send write deadline (`AUDIO_SEND_DEADLINE`), fencing stalled
//!   generations and closing with `4012` (`audio_temporarily_unavailable`).

use crate::audio_queue::{AudioBridgeState, AudioDiscardReason, AudioQueueEvent};
use crate::audio_wire::{encode_audio_packet, AudioConfigFrame};
use crate::routes::AppHandle;
use axum::{
    extract::{
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
        State,
    },
    http::StatusCode,
    response::IntoResponse,
};
use holochain_moq_node::SessionDirectory;
use std::time::Duration;

/// Poll interval for draining the bounded `EncodedAudioQueue` (responsive for 10–20 ms Opus).
const AUDIO_DRAIN_INTERVAL: Duration = Duration::from_millis(10);

/// Per-send write deadline (§11): a stalled browser tab is fenced and closed with `4012`
/// instead of draining stale audio or blocking teardown.
pub const AUDIO_SEND_DEADLINE: Duration = Duration::from_millis(250);

/// Bounded close frame timeout on supersession or error teardown.
const CLOSE_FRAME_LIMIT: Duration = Duration::from_millis(250);

pub const CLOSE_NORMAL: u16 = 1000;
pub const CLOSE_WATCH_ENDED: u16 = 4001;
pub const CLOSE_NO_ACTIVE_WATCH: u16 = 4004;
pub const CLOSE_SUPERSEDED: u16 = 4009;
pub const CLOSE_NO_AUDIO_TRACK: u16 = 4010;
pub const CLOSE_MISSING_METADATA: u16 = 4011;
pub const CLOSE_TEMPORARILY_UNAVAILABLE: u16 = 4012;

async fn send_within<F, E>(limit: Duration, send: F) -> Result<(), &'static str>
where
    F: std::future::Future<Output = Result<(), E>>,
{
    match tokio::time::timeout(limit, send).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) => Err("send_failed"),
        Err(_) => Err("send_stalled"),
    }
}

async fn send_audio_frame<F, E>(
    cancelled: &mut tokio::sync::oneshot::Receiver<()>,
    send: F,
) -> Result<(), &'static str>
where
    F: std::future::Future<Output = Result<(), E>>,
{
    tokio::select! {
        biased;
        _ = cancelled => Err("superseded"),
        result = send_within(AUDIO_SEND_DEADLINE, send) => result,
    }
}

async fn close_with(socket: &mut WebSocket, code: u16, reason: &'static str) {
    let _ = send_within(
        CLOSE_FRAME_LIMIT,
        socket.send(Message::Close(Some(CloseFrame {
            code,
            reason: reason.into(),
        }))),
    )
    .await;
}

/// Pre-upgrade admission for `GET /api/watch/audio`.
///
/// Requires both `moq-watch.v1` and a well-formed `moq-watch-token.<64-hex>` matching the
/// currently active watch. Uses `WatchRegistry::verify_owner` (read-only: does NOT refresh
/// `last_owner_contact`, so audio contact alone can never keep an abandoned watch alive).
pub async fn get_watch_audio<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    headers: axum::http::HeaderMap,
    ws: WebSocketUpgrade,
) -> axum::response::Response {
    let offered = headers
        .get(axum::http::header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok());
    if !crate::ownership::ws_has_protocol(offered, crate::ownership::WS_PROTOCOL) {
        tracing::debug!(target: "lifecycle", "audio_ws.rejected: missing moq-watch.v1 protocol");
        return (StatusCode::UNAUTHORIZED, "moq-watch.v1 protocol required").into_response();
    }
    let Some(token) =
        crate::ownership::ws_token(offered).filter(|t| crate::ownership::is_well_formed(t))
    else {
        tracing::debug!(target: "lifecycle", "audio_ws.rejected: missing or malformed watch token");
        return (StatusCode::UNAUTHORIZED, "watch token required").into_response();
    };
    let Some(watch_id) = handle.registry().verify_owner(token) else {
        tracing::debug!(target: "lifecycle", "audio_ws.rejected: token does not own the active watch");
        return (StatusCode::FORBIDDEN, "not the owner of the active watch").into_response();
    };
    ws.protocols([crate::ownership::WS_PROTOCOL])
        .on_upgrade(move |socket| forward_audio(socket, handle, watch_id))
        .into_response()
}

async fn forward_audio<D: SessionDirectory + Send + Sync + 'static>(
    mut socket: WebSocket,
    handle: AppHandle<D>,
    watch_id: String,
) {
    let lc = handle.lifecycle.clone();
    let (video_queue, op) = {
        let app = handle.app.lock().await;
        (app.encoded_video_queue(), app.watch_op())
    };
    let (Some(video_queue), Some(op)) = (video_queue, op) else {
        close_with(
            &mut socket,
            CLOSE_NO_ACTIVE_WATCH,
            "no active browser watch",
        )
        .await;
        return;
    };

    // Re-check active watch ownership and register audio socket generation atomically under
    // the registry lock so a socket admitted for watch A can never attach to watch B.
    let registered = {
        let registry = handle.registry();
        if !registry.is_current(&watch_id) {
            Err((CLOSE_WATCH_ENDED, "watch ended"))
        } else {
            match handle.audio_bridge_state(&watch_id) {
                AudioBridgeState::NoAudioTrack => Err((CLOSE_NO_AUDIO_TRACK, "no_audio_track")),
                AudioBridgeState::MissingMetadata => {
                    Err((CLOSE_MISSING_METADATA, "missing_audio_metadata"))
                }
                AudioBridgeState::Ready(audio_queue) => Ok((
                    audio_queue.clone(),
                    handle.liveness.register_audio_socket(audio_queue),
                )),
            }
        }
    };

    let (
        audio_queue,
        crate::routes::AudioSocketRegistration {
            generation,
            epoch: initial_epoch,
            config: initial_config,
            mut cancelled,
            superseded,
            guard,
        },
    ) = match registered {
        Ok(reg) => reg,
        Err((code, reason)) => {
            lc.event(&op, "audio_ws.rejected", Some(reason.to_string()));
            close_with(&mut socket, code, reason).await;
            return;
        }
    };

    lc.event(
        &op,
        "audio_ws.accepted",
        Some(format!("audio_generation={generation}")),
    );
    if superseded {
        lc.event(
            &op,
            "audio_ws.superseded",
            Some(format!("audio_generation={generation}")),
        );
    }

    // Send initial OP_AUDIO_CONFIG (0x02) strictly before any media packet (§4).
    let mut current_sample_rate = initial_config.sample_rate;
    let initial_frame = match (AudioConfigFrame {
        epoch: initial_epoch,
        audio_generation: generation,
        config: initial_config,
    })
    .encode()
    {
        Ok(frame) => frame,
        Err(_) => {
            drop(guard);
            close_with(
                &mut socket,
                CLOSE_MISSING_METADATA,
                "missing_audio_metadata",
            )
            .await;
            return;
        }
    };
    if let Err(why) =
        send_audio_frame(&mut cancelled, socket.send(Message::Binary(initial_frame))).await
    {
        drop(cancelled);
        drop(guard);
        match why {
            "superseded" => {
                if handle.registry().is_current(&watch_id) {
                    close_with(
                        &mut socket,
                        CLOSE_SUPERSEDED,
                        "superseded by a newer audio connection",
                    )
                    .await;
                } else {
                    close_with(&mut socket, CLOSE_WATCH_ENDED, "watch ended").await;
                }
            }
            "send_stalled" => {
                close_with(
                    &mut socket,
                    CLOSE_TEMPORARILY_UNAVAILABLE,
                    "audio_temporarily_unavailable",
                )
                .await;
            }
            _ => {}
        }
        lc.event(&op, "audio_ws.closed", Some(why.to_string()));
        return;
    }

    let mut interval = tokio::time::interval(AUDIO_DRAIN_INTERVAL);
    let mut reason: &'static str = 'serve: loop {
        tokio::select! {
            biased;
            _ = &mut cancelled => {
                let reason = if handle.registry().is_current(&watch_id) {
                    "superseded"
                } else {
                    "watch_ended"
                };
                break 'serve reason;
            },
            incoming = socket.recv() => {
                match incoming {
                    None | Some(Err(_)) => break 'serve "client_disconnected",
                    Some(Ok(Message::Close(_))) => break 'serve "client_closed",
                    Some(Ok(_)) => {} // server-to-browser media route; ignore client frames
                }
            }
            _ = interval.tick() => {
                if !handle.registry().is_current(&watch_id) {
                    close_with(&mut socket, CLOSE_WATCH_ENDED, "watch ended").await;
                    break 'serve "watch_not_current";
                }
                let mut events = audio_queue.drain_browser(generation).into_iter();
                while let Some(event) = events.next() {
                    let (frame, payload_len) = match event {
                        AudioQueueEvent::Config { epoch, config } => {
                            current_sample_rate = config.sample_rate;
                            match (AudioConfigFrame {
                                epoch,
                                audio_generation: generation,
                                config,
                            })
                            .encode()
                            {
                                Ok(bytes) => (bytes, None),
                                Err(_) => {
                                    audio_queue.note_discard(AudioDiscardReason::InvalidMedia, 1);
                                    continue;
                                }
                            }
                        }
                        AudioQueueEvent::Packet(pkt) => {
                            match encode_audio_packet(pkt.epoch, &pkt.object, current_sample_rate) {
                                Ok(bytes) => (bytes, Some(pkt.object.payload.len())),
                                Err(_) => {
                                    audio_queue.note_discard(AudioDiscardReason::InvalidMedia, 1);
                                    continue;
                                }
                            }
                        }
                    };

                    if let Err(why) =
                        send_audio_frame(&mut cancelled, socket.send(Message::Binary(frame))).await
                    {
                        let remaining_packets = u64::from(payload_len.is_some())
                            + events
                                .filter(|e| matches!(e, AudioQueueEvent::Packet(_)))
                                .count() as u64;
                        audio_queue.note_discard(AudioDiscardReason::SendAborted, remaining_packets);
                        break 'serve why;
                    }
                    if let Some(len) = payload_len {
                        audio_queue.note_forwarded(len);
                    }
                }

                // Check whether the underlying watch ended cleanly or was replaced.
                // As in `video_ws`: a stop or a newer socket is not made to wait for the app lock,
                // which another request may hold for as long as its own operation takes.
                let (finished, mine) = tokio::select! {
                    biased;
                    _ = &mut cancelled => {
                        break 'serve if handle.registry().is_current(&watch_id) {
                            "superseded"
                        } else {
                            "watch_ended"
                        };
                    }
                    app = handle.app.lock() => {
                        let mine = app
                            .encoded_video_queue()
                            .is_some_and(|active| std::sync::Arc::ptr_eq(&active, &video_queue));
                        (app.watch_finished(), mine)
                    }
                };
                if (finished || !mine) && audio_queue.snapshot().queue_depth == 0 {
                    let code = if !mine || !handle.registry().is_current(&watch_id) {
                        CLOSE_WATCH_ENDED
                    } else {
                        CLOSE_NORMAL
                    };
                    close_with(&mut socket, code, "watch ended").await;
                    break 'serve if finished { "watch_ended" } else { "queue_inactive" };
                }
            }
        }
    };

    if reason == "superseded" && !handle.registry().is_current(&watch_id) {
        reason = "watch_ended";
    }

    // Teardown: release ONLY this generation via `guard` drop.
    // Deliberately NEVER calls `registry.socket_disconnected` (audio does not extend watches).
    drop(cancelled);
    drop(guard);

    if reason == "superseded" {
        close_with(
            &mut socket,
            CLOSE_SUPERSEDED,
            "superseded by a newer audio connection",
        )
        .await;
    } else if reason == "watch_ended" {
        close_with(&mut socket, CLOSE_WATCH_ENDED, "watch ended").await;
    } else if reason == "send_stalled" {
        close_with(
            &mut socket,
            CLOSE_TEMPORARILY_UNAVAILABLE,
            "audio_temporarily_unavailable",
        )
        .await;
    }
    lc.event(&op, "audio_ws.closed", Some(reason.to_string()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn audio_send_stalls_at_250ms_deadline() {
        let never = std::future::pending::<Result<(), ()>>();
        let started = tokio::time::Instant::now();
        assert_eq!(
            send_within(AUDIO_SEND_DEADLINE, never).await,
            Err("send_stalled")
        );
        assert_eq!(started.elapsed(), AUDIO_SEND_DEADLINE);
    }

    #[tokio::test(start_paused = true)]
    async fn audio_supersession_cancels_blocked_send_immediately() {
        let (cancel, mut cancelled) = tokio::sync::oneshot::channel();
        let started = tokio::time::Instant::now();
        let send = std::future::pending::<Result<(), ()>>();
        let (result, ()) = tokio::join!(send_audio_frame(&mut cancelled, send), async {
            tokio::task::yield_now().await;
            cancel.send(()).unwrap();
        });
        assert_eq!(result, Err("superseded"));
        assert_eq!(started.elapsed(), Duration::ZERO);
    }
}
