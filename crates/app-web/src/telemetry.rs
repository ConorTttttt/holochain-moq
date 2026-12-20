//! Authenticated, watch-scoped, generation-fenced browser rendering telemetry.
//!
//! Browsers decode and render AV1 locally via WebCodecs (`VideoDecoder` + Canvas2D
//! `requestAnimationFrame`), so the Rust backend cannot directly observe decoded frames or
//! effective video dimensions on decode-free watches. The owning browser tab reports
//! aggregated telemetry to `POST /api/watch/{watch_id}/telemetry` using its `WatchToken`
//! bearer credential.
//!
//! Security & staleness guarantees:
//! * Requires `Authorization: Bearer <watch_token>` matching the **currently active** watch
//!   (missing -> 401, wrong token -> 403, ended/unknown watch -> 404).
//! * Scoped to `(watch_id, ws_generation)` and a monotonic client `seq`: a report from a
//!   previous watch, a superseded WebSocket generation, or an out-of-order/replayed timer
//!   callback is rejected/ignored and can never overwrite active watch state.
//! * Bounded plain numeric counters only — never carries tokens, keys, media bytes, or raw
//!   browser error strings.

use crate::ownership::{bearer, StopCheck};
use crate::routes::{ApiError, AppHandle};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::Json;
use holochain_moq_node::SessionDirectory;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Minimum interval between accepted telemetry updates for the same `(watch_id, generation)`
/// unless the report advances `frames_decoded` from 0 or marks a state change.
const MIN_TELEMETRY_INTERVAL: Duration = Duration::from_millis(200);

/// Bounded, non-sensitive browser audio playback telemetry (Deliverable B, AUDIO-CONTRACT §19).
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
pub struct BrowserAudioTelemetry {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub audio_generation: u64,
    #[serde(default)]
    pub epoch: u32,
    #[serde(default)]
    pub sample_rate: u32,
    #[serde(default)]
    pub channels: u8,
    #[serde(default)]
    pub output_sample_rate: u32,
    #[serde(default)]
    pub clock_source: String,
    #[serde(default)]
    pub sync_mode: String,
    #[serde(default)]
    pub packets_received: u64,
    #[serde(default)]
    pub packets_decoded: u64,
    #[serde(default)]
    pub packets_dropped_invalid: u64,
    #[serde(default)]
    pub packets_dropped_old_epoch: u64,
    #[serde(default)]
    pub packets_dropped_out_of_order: u64,
    #[serde(default)]
    pub packets_dropped_overflow: u64,
    #[serde(default)]
    pub decoder_errors: u64,
    #[serde(default)]
    pub decoder_resets: u64,
    #[serde(default)]
    pub underrun_count: u64,
    #[serde(default)]
    pub rebuffer_count: u64,
    #[serde(default)]
    pub silence_ms: f64,
    #[serde(default)]
    pub buffer_fill_ms: f64,
    #[serde(default)]
    pub resampler_ratio: f64,
    #[serde(default)]
    pub av_skew_ms: Option<f64>,
    #[serde(default)]
    pub av_video_held: u64,
    #[serde(default)]
    pub av_video_dropped_late: u64,
}

/// Telemetry payload submitted by the owning browser tab.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct BrowserTelemetryReport {
    /// Monotonic per-tab sequence number (strictly increasing per connection generation).
    #[serde(default)]
    pub seq: u64,
    /// Optional server-side WebSocket connection generation observed by the client.
    #[serde(default)]
    pub ws_generation: Option<u64>,
    #[serde(default)]
    pub epoch: u32,
    #[serde(default)]
    pub chunks_received: u64,
    #[serde(default)]
    pub decoder_inputs: u64,
    #[serde(default)]
    pub frames_decoded: u64,
    /// Frames drawn via `requestAnimationFrame` canvas `drawImage` submissions.
    /// Note: WebCodecs/Canvas2D cannot directly observe OS display compositor vsync presentation.
    #[serde(default)]
    pub frames_rendered: u64,
    #[serde(default)]
    pub dropped_before_render: u64,
    #[serde(default)]
    pub decoder_errors: u64,
    #[serde(default)]
    pub waiting_for_keyframe: bool,
    #[serde(default)]
    pub discarded_waiting_for_keyframe: u64,
    #[serde(default)]
    pub discarded_old_epoch: u64,
    /// Pending decoded frames waiting for `requestAnimationFrame` draw (0 or 1 for LatestFrameSlot).
    #[serde(default)]
    pub render_backlog: u32,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub decode_fps: Option<f64>,
    #[serde(default)]
    pub render_fps: Option<f64>,
    #[serde(default)]
    pub first_decoded_ms: Option<f64>,
    #[serde(default)]
    pub first_rendered_ms: Option<f64>,
    #[serde(default)]
    pub refresh_recovery_ms: Option<f64>,
    #[serde(default)]
    pub avg_decode_ms: Option<f64>,
    #[serde(default)]
    pub avg_render_delay_ms: Option<f64>,
    #[serde(default)]
    pub js_heap_used_mb: Option<f64>,
    #[serde(default)]
    pub js_heap_limit_mb: Option<f64>,
    #[serde(default)]
    pub hardware_concurrency: Option<u32>,
    /// Optional browser audio playback telemetry (Deliverable B, AUDIO-CONTRACT §19).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<BrowserAudioTelemetry>,
}

/// Server-held snapshot of the latest accepted browser telemetry for the active watch.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BrowserTelemetryView {
    pub watch_id: String,
    pub ws_generation: u64,
    pub seq: u64,
    pub age_ms: u64,
    pub epoch: u32,
    pub chunks_received: u64,
    pub decoder_inputs: u64,
    pub frames_decoded: u64,
    pub frames_rendered: u64,
    pub dropped_before_render: u64,
    pub decoder_errors: u64,
    pub waiting_for_keyframe: bool,
    pub discarded_waiting_for_keyframe: u64,
    pub discarded_old_epoch: u64,
    pub render_backlog: u32,
    pub width: u32,
    pub height: u32,
    pub decode_fps: Option<f64>,
    pub render_fps: Option<f64>,
    pub first_decoded_ms: Option<f64>,
    pub first_rendered_ms: Option<f64>,
    pub refresh_recovery_ms: Option<f64>,
    pub avg_decode_ms: Option<f64>,
    pub avg_render_delay_ms: Option<f64>,
    pub js_heap_used_mb: Option<f64>,
    pub js_heap_limit_mb: Option<f64>,
    pub hardware_concurrency: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<BrowserAudioTelemetry>,
    /// Explicit documentation of measurement boundary.
    pub rendering_measurement_note: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IngestOutcome {
    Accepted,
    StaleGeneration,
    StaleSequence,
    RateLimited,
}

struct StoredTelemetry {
    watch_id: String,
    ws_generation: u64,
    report: BrowserTelemetryReport,
    updated_at: Instant,
}

#[derive(Default)]
pub struct BrowserTelemetryStore {
    current: Option<StoredTelemetry>,
    stale_rejected: u64,
}

impl BrowserTelemetryStore {
    /// Record telemetry for `watch_id` under the server's `active_generation`.
    /// Rejects stale generations and non-increasing sequences; resets cleanly on a new watch or
    /// newer WebSocket generation.
    pub fn ingest(
        &mut self,
        watch_id: &str,
        active_generation: u64,
        report: BrowserTelemetryReport,
        now: Instant,
    ) -> IngestOutcome {
        // If the client specified a generation, it must match the current server generation.
        if let Some(client_gen) = report.ws_generation {
            if active_generation > 0 && client_gen < active_generation {
                self.stale_rejected = self.stale_rejected.saturating_add(1);
                return IngestOutcome::StaleGeneration;
            }
        }
        let effective_gen = report.ws_generation.unwrap_or(active_generation);

        if let Some(existing) = &self.current {
            if existing.watch_id == watch_id {
                if effective_gen < existing.ws_generation {
                    self.stale_rejected = self.stale_rejected.saturating_add(1);
                    return IngestOutcome::StaleGeneration;
                }
                if effective_gen == existing.ws_generation {
                    if report.seq > 0 && report.seq <= existing.report.seq {
                        self.stale_rejected = self.stale_rejected.saturating_add(1);
                        return IngestOutcome::StaleSequence;
                    }
                    let first_frame_transition = existing.report.frames_decoded == 0
                        && report.frames_decoded > 0;
                    if !first_frame_transition
                        && now.saturating_duration_since(existing.updated_at)
                            < MIN_TELEMETRY_INTERVAL
                    {
                        return IngestOutcome::RateLimited;
                    }
                }
            }
        }

        self.current = Some(StoredTelemetry {
            watch_id: watch_id.to_string(),
            ws_generation: effective_gen,
            report,
            updated_at: now,
        });
        IngestOutcome::Accepted
    }

    /// Clear any telemetry that does not belong to `watch_id` (or clear unconditionally on watch end).
    pub fn clear(&mut self) {
        self.current = None;
    }

    /// Snapshot of accepted telemetry if and only if it belongs to `active_watch_id`.
    pub fn snapshot_for(&self, active_watch_id: &str) -> Option<BrowserTelemetryView> {
        let s = self.current.as_ref()?;
        if s.watch_id != active_watch_id {
            return None;
        }
        let r = &s.report;
        Some(BrowserTelemetryView {
            watch_id: s.watch_id.clone(),
            ws_generation: s.ws_generation,
            seq: r.seq,
            age_ms: s.updated_at.elapsed().as_millis() as u64,
            epoch: r.epoch,
            chunks_received: r.chunks_received,
            decoder_inputs: r.decoder_inputs,
            frames_decoded: r.frames_decoded,
            frames_rendered: r.frames_rendered,
            dropped_before_render: r.dropped_before_render,
            decoder_errors: r.decoder_errors,
            waiting_for_keyframe: r.waiting_for_keyframe,
            discarded_waiting_for_keyframe: r.discarded_waiting_for_keyframe,
            discarded_old_epoch: r.discarded_old_epoch,
            render_backlog: r.render_backlog,
            width: r.width,
            height: r.height,
            decode_fps: r.decode_fps,
            render_fps: r.render_fps,
            first_decoded_ms: r.first_decoded_ms,
            first_rendered_ms: r.first_rendered_ms,
            refresh_recovery_ms: r.refresh_recovery_ms,
            avg_decode_ms: r.avg_decode_ms,
            avg_render_delay_ms: r.avg_render_delay_ms,
            js_heap_used_mb: r.js_heap_used_mb,
            js_heap_limit_mb: r.js_heap_limit_mb,
            hardware_concurrency: r.hardware_concurrency,
            audio: r.audio.clone(),
            rendering_measurement_note: "frames_rendered counts requestAnimationFrame canvas drawImage submissions; OS compositor scan-out is not directly observable from WebCodecs",
        })
    }

    pub fn stale_rejected(&self) -> u64 {
        self.stale_rejected
    }
}

fn sanitize_finite(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite() && *x >= 0.0)
}

fn sanitize_enum_label(raw: &str, allowed: &[&str], fallback: &str) -> String {
    if allowed.contains(&raw) {
        raw.to_string()
    } else {
        fallback.to_string()
    }
}

fn sanitize_audio(mut a: BrowserAudioTelemetry) -> BrowserAudioTelemetry {
    const ALLOWED_STATES: &[&str] = &[
        "muted",
        "connecting",
        "buffering",
        "playing",
        "autoplay_suspended",
        "no_audio_track",
        "missing_metadata",
        "invalid_credentials",
        "superseded",
        "temporarily_unavailable",
        "codec_unsupported",
        "worklet_unavailable",
        "insecure_context",
        "decoder_error",
        "protocol_error",
        "watch_ended",
    ];
    const ALLOWED_CLOCKS: &[&str] = &["output_timestamp", "fallback_estimated", "unavailable"];
    const ALLOWED_SYNCS: &[&str] = &["audio_master", "unaligned", "video_only"];

    a.state = sanitize_enum_label(&a.state, ALLOWED_STATES, "muted");
    a.clock_source = sanitize_enum_label(&a.clock_source, ALLOWED_CLOCKS, "unavailable");
    a.sync_mode = sanitize_enum_label(&a.sync_mode, ALLOWED_SYNCS, "video_only");
    if !a.silence_ms.is_finite() || a.silence_ms < 0.0 {
        a.silence_ms = 0.0;
    }
    if !a.buffer_fill_ms.is_finite() || a.buffer_fill_ms < 0.0 {
        a.buffer_fill_ms = 0.0;
    }
    if !a.resampler_ratio.is_finite() || a.resampler_ratio <= 0.0 {
        a.resampler_ratio = 1.0;
    }
    a.av_skew_ms = if a.sync_mode == "audio_master" {
        a.av_skew_ms.filter(|x| x.is_finite())
    } else {
        None
    };
    a
}

fn sanitize_report(mut r: BrowserTelemetryReport) -> BrowserTelemetryReport {
    r.decode_fps = sanitize_finite(r.decode_fps);
    r.render_fps = sanitize_finite(r.render_fps);
    r.first_decoded_ms = sanitize_finite(r.first_decoded_ms);
    r.first_rendered_ms = sanitize_finite(r.first_rendered_ms);
    r.refresh_recovery_ms = sanitize_finite(r.refresh_recovery_ms);
    r.avg_decode_ms = sanitize_finite(r.avg_decode_ms);
    r.avg_render_delay_ms = sanitize_finite(r.avg_render_delay_ms);
    r.js_heap_used_mb = sanitize_finite(r.js_heap_used_mb);
    r.js_heap_limit_mb = sanitize_finite(r.js_heap_limit_mb);
    r.audio = r.audio.map(sanitize_audio);
    r
}

/// `POST /api/watch/{watch_id}/telemetry` with `Authorization: Bearer <watch_token>`.
pub async fn post_watch_telemetry<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    Path(watch_id): Path<String>,
    headers: HeaderMap,
    Json(report): Json<BrowserTelemetryReport>,
) -> Result<StatusCode, ApiError> {
    let Some(token) = bearer(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
    ) else {
        return Err(ApiError::unauthorized(
            "watch telemetry requires `Authorization: Bearer <watch_token>`",
        ));
    };

    // Authenticate strictly against the CURRENT active watch (ended watches reject telemetry).
    {
        let mut registry = handle.registry();
        match registry.check_stop(&watch_id, token) {
            StopCheck::Current => {
                // Valid owner contact for the active watch.
                let _ = registry.admit(token);
            }
            StopCheck::BadToken => {
                return Err(ApiError::forbidden("that token does not own this watch"));
            }
            StopCheck::AlreadyEnded(_) | StopCheck::Unknown => {
                return Err(ApiError::not_found("watch is not active"));
            }
        }
    }

    let active_generation = handle.liveness.current_video_socket_generation();
    let outcome = handle.telemetry().ingest(
        &watch_id,
        active_generation,
        sanitize_report(report),
        Instant::now(),
    );
    match outcome {
        IngestOutcome::Accepted | IngestOutcome::RateLimited => Ok(StatusCode::NO_CONTENT),
        IngestOutcome::StaleGeneration | IngestOutcome::StaleSequence => {
            Err(ApiError::conflict("stale telemetry generation or sequence"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_report(seq: u64, gen: Option<u64>, decoded: u64, w: u32, h: u32) -> BrowserTelemetryReport {
        BrowserTelemetryReport {
            seq,
            ws_generation: gen,
            epoch: 1,
            chunks_received: decoded + 2,
            decoder_inputs: decoded,
            frames_decoded: decoded,
            frames_rendered: decoded.saturating_sub(1),
            dropped_before_render: 1,
            decoder_errors: 0,
            waiting_for_keyframe: false,
            discarded_waiting_for_keyframe: 2,
            discarded_old_epoch: 0,
            render_backlog: 0,
            width: w,
            height: h,
            decode_fps: Some(15.0),
            render_fps: Some(14.9),
            first_decoded_ms: Some(120.0),
            first_rendered_ms: Some(135.0),
            refresh_recovery_ms: None,
            avg_decode_ms: Some(4.2),
            avg_render_delay_ms: Some(8.1),
            js_heap_used_mb: Some(24.5),
            js_heap_limit_mb: Some(2048.0),
            hardware_concurrency: Some(8),
            audio: None,
        }
    }

    #[test]
    fn rejects_stale_generation_and_out_of_order_sequence() {
        let mut store = BrowserTelemetryStore::default();
        let t0 = Instant::now();
        assert_eq!(
            store.ingest("w1", 2, sample_report(1, Some(2), 10, 1280, 720), t0),
            IngestOutcome::Accepted
        );
        // Stale generation 1 is rejected and cannot overwrite generation 2.
        assert_eq!(
            store.ingest(
                "w1",
                2,
                sample_report(99, Some(1), 999, 640, 360),
                t0 + Duration::from_secs(1)
            ),
            IngestOutcome::StaleGeneration
        );
        // Same/lower sequence on same generation is rejected.
        assert_eq!(
            store.ingest(
                "w1",
                2,
                sample_report(1, Some(2), 12, 1280, 720),
                t0 + Duration::from_secs(1)
            ),
            IngestOutcome::StaleSequence
        );
        let snap = store.snapshot_for("w1").unwrap();
        assert_eq!(snap.frames_decoded, 10);
        assert_eq!(snap.width, 1280);
        assert_eq!(snap.height, 720);
        assert_eq!(store.stale_rejected(), 2);
        // Different watch id sees nothing.
        assert!(store.snapshot_for("w2").is_none());
    }

    #[test]
    fn rate_limits_bursts_but_allows_first_decoded_frame_immediately() {
        let mut store = BrowserTelemetryStore::default();
        let t0 = Instant::now();
        assert_eq!(
            store.ingest("w1", 1, sample_report(1, Some(1), 0, 0, 0), t0),
            IngestOutcome::Accepted
        );
        // Transition from 0 -> 1 decoded frames is accepted even within MIN_TELEMETRY_INTERVAL.
        assert_eq!(
            store.ingest(
                "w1",
                1,
                sample_report(2, Some(1), 1, 1280, 720),
                t0 + Duration::from_millis(10)
            ),
            IngestOutcome::Accepted
        );
        // Next burst within 200ms is rate-limited.
        assert_eq!(
            store.ingest(
                "w1",
                1,
                sample_report(3, Some(1), 2, 1280, 720),
                t0 + Duration::from_millis(50)
            ),
            IngestOutcome::RateLimited
        );
        // After 250ms, accepted.
        assert_eq!(
            store.ingest(
                "w1",
                1,
                sample_report(4, Some(1), 5, 1280, 720),
                t0 + Duration::from_millis(250)
            ),
            IngestOutcome::Accepted
        );
        assert_eq!(store.snapshot_for("w1").unwrap().frames_decoded, 5);
    }
}
