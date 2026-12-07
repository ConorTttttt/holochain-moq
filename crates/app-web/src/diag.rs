//! Stage 15.4: diagnostics views over the lifecycle recorder (`holochain_moq_app::lifecycle`).
//!
//! Non-sensitive by construction: operation ids, event names with times, session ids (an
//! application identity, already shown in the UI), phase and phase age, classification kinds.
//! No keys, signatures, certificates, media, request bodies or raw error text ever enter the
//! recorder, so nothing here can leak them. `/api/state` carries only a compact [`DiagView`];
//! the full recent history is `GET /api/diagnostics`, a loopback-only development endpoint.

use crate::routes::AppHandle;
use holochain_moq_app::lifecycle::{OpKind, OpSnapshot};
use holochain_moq_node::SessionDirectory;
use serde::Serialize;

#[derive(Debug, Serialize, PartialEq)]
pub struct EventView {
    pub name: &'static str,
    pub at_ms: u64,
    pub detail: Option<String>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct OpView {
    pub id: String,
    pub kind: &'static str,
    pub session_id: Option<String>,
    pub elapsed_ms: u64,
    pub phase: &'static str,
    pub phase_age_ms: u64,
    pub terminal: Option<&'static str>,
    pub failure_kind: Option<&'static str>,
    pub finalisation_started_ms: Option<u64>,
    pub finalisation_completed_ms: Option<u64>,
    pub finalisation_duration_ms: Option<u64>,
    pub finalisation_attempts: u32,
    pub duplicate_finalisation: bool,
    pub events: Vec<EventView>,
}

impl From<&OpSnapshot> for OpView {
    fn from(s: &OpSnapshot) -> Self {
        Self {
            id: s.id.to_string(),
            kind: s.kind.as_str(),
            session_id: s.session_id.clone(),
            elapsed_ms: s.elapsed.as_millis() as u64,
            phase: s.phase,
            phase_age_ms: s.phase_age.as_millis() as u64,
            terminal: s.terminal,
            failure_kind: s.failure_kind,
            finalisation_started_ms: s.finalisation_started.map(|d| d.as_millis() as u64),
            finalisation_completed_ms: s.finalisation_completed.map(|d| d.as_millis() as u64),
            finalisation_duration_ms: s.finalisation_duration.map(|d| d.as_millis() as u64),
            finalisation_attempts: s.finalisation_attempts,
            duplicate_finalisation: s.duplicate_finalisation,
            events: s
                .events
                .iter()
                .rev()
                .take(40)
                .rev()
                .map(|e| EventView {
                    name: e.name,
                    at_ms: e.at.as_millis() as u64,
                    detail: e.detail.clone(),
                })
                .collect(),
        }
    }
}

/// The compact section of `/api/state`: enough to see *where* an active operation is.
#[derive(Debug, Serialize, PartialEq)]
pub struct DiagView {
    pub op: String,
    pub phase: &'static str,
    pub phase_age_ms: u64,
    pub video_socket: &'static str,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct LivenessView {
    pub last_page_contact_age_ms: u64,
    pub last_owner_contact_age_ms: Option<u64>,
    pub video_sockets_open: usize,
    pub video_socket_generation: u64,
    pub audio_sockets_open: usize,
    pub audio_socket_generation: u64,
    pub stale_telemetry_rejected: u64,
}

/// Stage 15.5: what this process currently holds, so tests (and a person debugging) can see
/// that everything returns to baseline once an operation ends. Every field is read from an
/// existing owner - nothing here is a second source of truth or a metrics system.
#[derive(Debug, Serialize, PartialEq)]
pub struct ResourceView {
    pub active_shares: usize,
    pub active_watches: usize,
    pub video_sockets_open: usize,
    pub audio_sockets_open: usize,
    pub encoded_queue_depth: usize,
    pub encoded_queue_capacity: usize,
    pub encoded_queue_dropped: u64,
    /// Lifecycle operations that have not reached a terminal event.
    pub operations_in_flight: usize,
    /// Tokio tasks alive in this runtime (all of them, the server's own included).
    pub runtime_tasks: usize,
}

/// Stage 17A: media-quality measurement, additive to the diagnostics above. `publisher` is the
/// running encoder (only while this process shares), `viewer` the active watch's server-side view
/// (only while it watches); `process` is this process's CPU and memory. Payload bytes only - no
/// JSON, WebSocket, QUIC or TLS framing is counted as media.
#[derive(Debug, Serialize, PartialEq)]
pub struct MediaView {
    pub process: Option<ProcessView>,
    pub capture_subprocess: Option<SubprocessView>,
    pub publisher: Option<PublisherMediaView>,
    pub viewer: Option<ViewerMediaView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_viewer: Option<AudioViewerMediaView>,
    pub browser: Option<crate::telemetry::BrowserTelemetryView>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct AudioViewerDiscardView {
    pub detached_socket: u64,
    pub queue_overflow: u64,
    pub age_expired: u64,
    pub out_of_order: u64,
    pub invalid_media: u64,
    pub stale_generation: u64,
    pub reattach_clear: u64,
    pub detach_clear: u64,
    pub epoch_clear: u64,
    pub send_aborted: u64,
    pub total: u64,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct AudioViewerMediaView {
    pub objects_received: u64,
    pub bytes_received: u64,
    pub objects_forwarded: u64,
    pub bytes_forwarded: u64,
    pub queue_dropped: u64,
    pub queue_depth: usize,
    pub queue_bytes: usize,
    pub queue_duration_us: u64,
    pub epoch: u32,
    pub sample_rate: u32,
    pub channels: u8,
    pub discards: AudioViewerDiscardView,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct ProcessView {
    /// Cumulative user+system CPU seconds of every thread.
    pub cpu_seconds: f64,
    /// CPU since the previous sampling window, as a percentage of ONE logical core
    /// (`100.0` = 1 core fully busy; multi-threaded encoding can exceed 100%).
    pub cpu_percent_since_last: f64,
    /// CPU normalized to total logical CPU capacity (`0.0..=100.0`); `null` on the first sample.
    pub cpu_percent_total: Option<f64>,
    pub cpu_percent_semantics: &'static str,
    pub cpu_cores: usize,
    /// Resident memory (Linux VmRSS) or Working Set (Windows WorkingSetSize), MiB.
    pub rss_mb: f64,
    pub threads: u32,
    pub uptime_seconds: f64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct SubprocessView {
    pub pid: u32,
    pub cpu_seconds: f64,
    pub cpu_percent_since_last: Option<f64>,
    pub cpu_percent_total: Option<f64>,
    pub rss_mb: f64,
    pub threads: u32,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct PublisherMediaView {
    pub frames_captured: u64,
    pub frames_encoded: u64,
    pub objects_published: u64,
    pub capture_fps: f64,
    pub encode_fps: f64,
    pub output_fps: f64,
    pub encode_avg_ms: f64,
    pub encode_p50_ms: f64,
    pub encode_p95_ms: f64,
    pub encode_max_ms: f64,
    pub queue_wait_avg_ms: f64,
    pub raw_queue_depth: usize,
    pub raw_queue_capacity: usize,
    pub source_dropped: u64,
    pub encoder_queue_dropped: u64,
    pub skipped_frames: u64,
    pub encoded_bytes: u64,
    pub bitrate_bps: f64,
    pub rolling_bitrate_bps: f64,
    pub bytes_per_frame: f64,
    pub keyframes: u64,
    pub keyframe_interval_ms: f64,
    pub avg_keyframe_bytes: f64,
    pub avg_interframe_bytes: f64,
    pub first_object_ms: Option<f64>,
    pub first_keyframe_ms: Option<f64>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct ViewerDiscardView {
    pub detached_socket: u64,
    pub initial_buffer_overflow: u64,
    pub waiting_for_keyframe: u64,
    pub stale_generation: u64,
    pub reattach_clear: u64,
    pub detach_clear: u64,
    pub queue_overflow: u64,
    pub send_aborted: u64,
    pub duplicate_objects: u64,
    pub invalid_media: u64,
    pub explicit_cancel: u64,
    pub total: u64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct ViewerMediaView {
    pub objects_received: u64,
    pub bytes_received: u64,
    pub keyframes_received: u64,
    pub objects_forwarded: u64,
    pub bytes_forwarded: u64,
    pub queue_dropped: u64,
    pub queue_depth: usize,
    pub queue_capacity: usize,
    pub discards: ViewerDiscardView,
    pub bitrate_bps: f64,
    pub media_time_ms: u64,
}

/// Minimum interval between CPU% baseline updates so rapid concurrent polls stay stable.
const MIN_CPU_WINDOW_US: u64 = 250_000;

struct CpuWindow {
    last_sample: holochain_moq_codec_av1::ProcSample,
    last_single_core_pct: Option<f64>,
    last_total_pct: Option<f64>,
}

/// The previous process reading, for `cpu_percent_since_last` / `cpu_percent_total`.
static LAST_PROCESS: std::sync::Mutex<Option<CpuWindow>> = std::sync::Mutex::new(None);
/// Previous capture subprocess reading, keyed by PID.
static LAST_SUBPROCESS: std::sync::Mutex<Option<(u32, CpuWindow)>> = std::sync::Mutex::new(None);

fn advance_cpu_window(
    slot: &mut Option<CpuWindow>,
    now: holochain_moq_codec_av1::ProcSample,
    cores: usize,
) -> (Option<f64>, Option<f64>) {
    match slot {
        None => {
            *slot = Some(CpuWindow {
                last_sample: now,
                last_single_core_pct: None,
                last_total_pct: None,
            });
            (None, None)
        }
        Some(win) => {
            let elapsed = now
                .at_monotonic_us
                .saturating_sub(win.last_sample.at_monotonic_us);
            if elapsed >= MIN_CPU_WINDOW_US {
                let single = holochain_moq_codec_av1::cpu_percent_checked(&win.last_sample, &now);
                let total =
                    holochain_moq_codec_av1::cpu_percent_total(&win.last_sample, &now, cores);
                win.last_sample = now;
                win.last_single_core_pct = single;
                win.last_total_pct = total;
            }
            (win.last_single_core_pct, win.last_total_pct)
        }
    }
}

fn process_view() -> Option<ProcessView> {
    let now = holochain_moq_codec_av1::process_sample()?;
    let cores = holochain_moq_codec_av1::cpu_count();
    let mut guard = LAST_PROCESS.lock().unwrap_or_else(|e| e.into_inner());
    let (single_pct, total_pct) = advance_cpu_window(&mut guard, now, cores);
    Some(ProcessView {
        cpu_seconds: now.cpu_us as f64 / 1e6,
        cpu_percent_since_last: single_pct.unwrap_or(0.0),
        cpu_percent_total: total_pct,
        cpu_percent_semantics: "cpu_percent_since_last is % of 1 logical core (can exceed 100%); cpu_percent_total is normalized 0..100% across all cpu_cores (null on first sample)",
        cpu_cores: cores,
        rss_mb: now.rss_bytes as f64 / 1_048_576.0,
        threads: now.threads,
        uptime_seconds: holochain_moq_codec_av1::process_uptime_seconds(),
    })
}

fn subprocess_view(pid: Option<u32>) -> Option<SubprocessView> {
    let pid = pid?;
    let now = holochain_moq_codec_av1::process_sample_pid(pid)?;
    let cores = holochain_moq_codec_av1::cpu_count();
    let mut guard = LAST_SUBPROCESS.lock().unwrap_or_else(|e| e.into_inner());
    let (single_pct, total_pct) = match guard.as_mut() {
        Some((prev_pid, win)) if *prev_pid == pid => {
            let mut opt = Some(CpuWindow {
                last_sample: win.last_sample,
                last_single_core_pct: win.last_single_core_pct,
                last_total_pct: win.last_total_pct,
            });
            let res = advance_cpu_window(&mut opt, now, cores);
            if let Some(updated) = opt {
                *win = updated;
            }
            res
        }
        _ => {
            *guard = Some((
                pid,
                CpuWindow {
                    last_sample: now,
                    last_single_core_pct: None,
                    last_total_pct: None,
                },
            ));
            (None, None)
        }
    };
    Some(SubprocessView {
        pid,
        cpu_seconds: now.cpu_us as f64 / 1e6,
        cpu_percent_since_last: single_pct,
        cpu_percent_total: total_pct,
        rss_mb: now.rss_bytes as f64 / 1_048_576.0,
        threads: now.threads,
    })
}

fn ms(d: std::time::Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn media_view<D: SessionDirectory + Send + Sync + 'static>(
    handle: &AppHandle<D>,
    app: &holochain_moq_app::App<D>,
) -> MediaView {
    let publisher = app.share_media().map(|s| PublisherMediaView {
        frames_captured: s.captured_frames,
        frames_encoded: s.encoded_frames,
        objects_published: s.published_objects,
        capture_fps: s.capture_fps,
        encode_fps: s.encode_fps,
        output_fps: s.output_fps,
        encode_avg_ms: ms(s.avg_encode),
        encode_p50_ms: ms(s.p50_encode),
        encode_p95_ms: ms(s.p95_encode),
        encode_max_ms: ms(s.max_encode),
        queue_wait_avg_ms: ms(s.avg_capture_to_encode),
        raw_queue_depth: s.raw_queue_depth,
        raw_queue_capacity: s.raw_queue_capacity,
        source_dropped: s.source_dropped_frames,
        encoder_queue_dropped: s.dropped_raw_frames,
        skipped_frames: s.skipped_frames,
        encoded_bytes: s.encoded_bytes,
        bitrate_bps: s.bitrate_bps,
        rolling_bitrate_bps: s.rolling_bitrate_bps,
        bytes_per_frame: if s.encoded_frames > 0 {
            s.encoded_bytes as f64 / s.encoded_frames as f64
        } else {
            0.0
        },
        keyframes: s.encoder_keyframes,
        keyframe_interval_ms: s.keyframe_interval_ms,
        avg_keyframe_bytes: s.avg_key_bytes,
        avg_interframe_bytes: s.avg_inter_bytes,
        first_object_ms: s.first_object.map(ms),
        first_keyframe_ms: s.first_keyframe.map(ms),
    });
    let viewer = app.encoded_video_queue().map(|q| {
        let v = q.media_snapshot();
        ViewerMediaView {
            objects_received: v.objects_received,
            bytes_received: v.bytes_received,
            keyframes_received: v.keyframes_received,
            objects_forwarded: v.objects_forwarded,
            bytes_forwarded: v.bytes_forwarded,
            queue_dropped: v.queue_dropped,
            queue_depth: v.queue_depth,
            queue_capacity: v.queue_capacity,
            discards: ViewerDiscardView {
                detached_socket: v.discards.detached_socket,
                initial_buffer_overflow: v.discards.initial_buffer_overflow,
                waiting_for_keyframe: v.discards.waiting_for_keyframe,
                stale_generation: v.discards.stale_generation,
                reattach_clear: v.discards.reattach_clear,
                detach_clear: v.discards.detach_clear,
                queue_overflow: v.discards.queue_overflow,
                send_aborted: v.discards.send_aborted,
                duplicate_objects: v.discards.duplicate_objects,
                invalid_media: v.discards.invalid_media,
                explicit_cancel: v.discards.explicit_cancel,
                total: v.discards.total(),
            },
            bitrate_bps: v.bitrate_bps,
            media_time_ms: v.media_time_ms,
        }
    });
    let audio_viewer = handle.active_audio_queue().map(|q| {
        let s = q.snapshot();
        AudioViewerMediaView {
            objects_received: s.objects_received,
            bytes_received: s.bytes_received,
            objects_forwarded: s.objects_forwarded,
            bytes_forwarded: s.bytes_forwarded,
            queue_dropped: s.queue_dropped,
            queue_depth: s.queue_depth,
            queue_bytes: s.queue_bytes,
            queue_duration_us: s.queue_duration_us,
            epoch: s.epoch,
            sample_rate: s.sample_rate,
            channels: s.channels,
            discards: AudioViewerDiscardView {
                detached_socket: s.discards.detached_socket,
                queue_overflow: s.discards.queue_overflow,
                age_expired: s.discards.age_expired,
                out_of_order: s.discards.out_of_order,
                invalid_media: s.discards.invalid_media,
                stale_generation: s.discards.stale_generation,
                reattach_clear: s.discards.reattach_clear,
                detach_clear: s.discards.detach_clear,
                epoch_clear: s.discards.epoch_clear,
                send_aborted: s.discards.send_aborted,
                total: s.discards.total(),
            },
        }
    });
    let browser = {
        let watch_id = handle.registry().current_watch_id().map(str::to_owned);
        watch_id.and_then(|id| handle.telemetry().snapshot_for(&id))
    };
    MediaView {
        process: process_view(),
        capture_subprocess: subprocess_view(app.share_capture_pid()),
        publisher,
        viewer,
        audio_viewer,
        browser,
    }
}

/// The per-object stage timestamps both ends keep (bounded rings, `unix_us` microseconds),
/// joinable on each object's own media timestamp - served on its own so `/api/diagnostics` stays small.
#[derive(Debug, Serialize, PartialEq)]
pub struct MediaTimings {
    pub publisher: Vec<PublisherTimingView>,
    pub viewer: Vec<ViewerTimingView>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct PublisherTimingView {
    pub media_ts_ms: u64,
    pub key: bool,
    pub bytes: usize,
    pub captured_unix_us: u64,
    pub encode_start_unix_us: u64,
    pub encode_done_unix_us: u64,
    pub handoff_unix_us: Option<u64>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct ViewerTimingView {
    pub media_ts_ms: u64,
    pub key: bool,
    pub bytes: usize,
    pub arrived_unix_us: u64,
    pub forwarded_unix_us: Option<u64>,
}

pub fn media_timings<D: SessionDirectory + Send + Sync + 'static>(
    app: &holochain_moq_app::App<D>,
) -> MediaTimings {
    MediaTimings {
        publisher: app
            .share_media_timings()
            .into_iter()
            .map(|t| PublisherTimingView {
                media_ts_ms: t.media_ts_ms,
                key: t.key,
                bytes: t.bytes,
                captured_unix_us: t.captured_unix_us,
                encode_start_unix_us: t.encode_start_unix_us,
                encode_done_unix_us: t.encode_done_unix_us,
                handoff_unix_us: t.handoff_unix_us,
            })
            .collect(),
        viewer: app
            .encoded_video_queue()
            .map(|q| {
                q.media_timings()
                    .into_iter()
                    .map(|t| ViewerTimingView {
                        media_ts_ms: t.media_ts_ms,
                        key: t.key,
                        bytes: t.bytes,
                        arrived_unix_us: t.arrived_unix_us,
                        forwarded_unix_us: t.forwarded_unix_us,
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

#[derive(Debug, Serialize, PartialEq)]
pub struct LeaseStatusView {
    pub state: &'static str,
    pub session_id: String,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
    pub remaining_ms: i64,
    pub last_renewed_at_ms: Option<i64>,
    pub renewal_count: u64,
    pub consecutive_failures: u32,
    pub last_error: Option<String>,
}

fn lease_status_view<D: SessionDirectory + Send + Sync + 'static>(
    app: &holochain_moq_app::App<D>,
) -> Option<LeaseStatusView> {
    let status = app.share_lease_status()?;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let state = match status.state {
        holochain_moq_screenshare::LeaseState::Active => "active",
        holochain_moq_screenshare::LeaseState::Renewing => "renewing",
        holochain_moq_screenshare::LeaseState::Retrying => "retrying",
        holochain_moq_screenshare::LeaseState::Failed => "failed",
        holochain_moq_screenshare::LeaseState::Cancelled => "cancelled",
        holochain_moq_screenshare::LeaseState::Expired => "expired",
    };
    Some(LeaseStatusView {
        state,
        session_id: status.session_id.to_string(),
        created_at_ms: status.created_at_ms,
        expires_at_ms: status.expires_at_ms,
        remaining_ms: status.remaining_ms(now_ms),
        last_renewed_at_ms: status.last_renewed_at_ms,
        renewal_count: status.renewal_count,
        consecutive_failures: status.consecutive_failures,
        last_error: status.last_error,
    })
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Diagnostics {
    pub build: crate::build_info::BuildInfoView,
    /// Active session lease renewal status (Agent 2), if sharing.
    pub lease: Option<LeaseStatusView>,
    /// Effective streaming quality & encoder configuration of the active share (Agent 4), if any.
    pub effective_config: Option<crate::stream_config::EffectiveStreamConfigView>,
    pub media: MediaView,
    pub resources: ResourceView,
    pub app_state: &'static str,
    pub liveness: LivenessView,
    pub current_share: Option<OpView>,
    pub current_watch: Option<OpView>,
    pub recent: Vec<OpView>,
}

pub fn diag_view<D: SessionDirectory + Send + Sync + 'static>(
    handle: &AppHandle<D>,
    app: &holochain_moq_app::App<D>,
) -> Option<DiagView> {
    let lc = handle.lifecycle.clone();
    let snap = app
        .watch_op()
        .or_else(|| app.share_op())
        .and_then(|op| lc.snapshot(&op))?;
    Some(DiagView {
        op: snap.id.to_string(),
        phase: snap.phase,
        phase_age_ms: snap.phase_age.as_millis() as u64,
        video_socket: if handle.liveness.video_sockets_open() > 0 {
            "open"
        } else {
            "none"
        },
    })
}

pub fn diagnostics<D: SessionDirectory + Send + Sync + 'static>(
    handle: &AppHandle<D>,
    app: &holochain_moq_app::App<D>,
) -> Diagnostics {
    let lc = &handle.lifecycle;
    let queue = app.encoded_video_queue();
    Diagnostics {
        build: crate::build_info::build_info(),
        lease: lease_status_view(app),
        effective_config: if app.share_op().is_some() {
            handle.effective_stream_config()
        } else {
            None
        },
        media: media_view(handle, app),
        resources: ResourceView {
            active_shares: usize::from(app.share_op().is_some()),
            active_watches: usize::from(app.watch_op().is_some()),
            video_sockets_open: handle.liveness.video_sockets_open(),
            audio_sockets_open: handle.liveness.audio_sockets_open(),
            encoded_queue_depth: queue.as_ref().map_or(0, |q| q.len()),
            encoded_queue_capacity: queue.as_ref().map_or(0, |q| q.capacity()),
            encoded_queue_dropped: queue.as_ref().map_or(0, |q| q.dropped()),
            operations_in_flight: lc.in_flight(),
            runtime_tasks: tokio::runtime::Handle::current()
                .metrics()
                .num_alive_tasks(),
        },
        app_state: crate::view::AppStateView::from_app(app).state,
        liveness: LivenessView {
            last_page_contact_age_ms: handle.liveness.since_seen().as_millis() as u64,
            last_owner_contact_age_ms: handle
                .registry()
                .owner_idle_for()
                .map(|age| age.as_millis() as u64),
            video_sockets_open: handle.liveness.video_sockets_open(),
            video_socket_generation: handle.liveness.current_video_socket_generation(),
            audio_sockets_open: handle.liveness.audio_sockets_open(),
            audio_socket_generation: handle.liveness.current_audio_socket_generation(),
            stale_telemetry_rejected: handle.telemetry().stale_rejected(),
        },
        current_share: lc.current(OpKind::Share).as_ref().map(OpView::from),
        current_watch: lc.current(OpKind::Watch).as_ref().map(OpView::from),
        recent: lc.recent(16).iter().map(OpView::from).collect(),
    }
}

/// One bounded WARN line for an unexpected failure: the operation (where it stopped, how long
/// it was there), plus what the web layer knows - the app state, whether any page is attending,
/// and whether a video socket is open. Never any payload or credential.
pub fn log_failure_snapshot<D: SessionDirectory + Send + Sync + 'static>(
    handle: &AppHandle<D>,
    app: &holochain_moq_app::App<D>,
    op: &holochain_moq_app::lifecycle::OpId,
    why: &str,
) {
    let Some(snap) = handle.lifecycle.snapshot(op) else {
        return;
    };
    tracing::warn!(
        target: "lifecycle",
        why,
        app_state = crate::view::AppStateView::from_app(app).state,
        connection = ?app.watch_connection_state(),
        last_page_contact_age_ms = handle.liveness.since_seen().as_millis() as u64,
        last_owner_contact_age_ms = ?handle.registry().owner_idle_for().map(|age| age.as_millis() as u64),
        video_sockets_open = handle.liveness.video_sockets_open(),
        snapshot = %snap.to_log_line(),
        "diagnostic snapshot"
    );
}
