//! Capture defaults and the existing video sources, mirrored exactly from
//! `crates/app/src/main.rs` (the reference CLI shell) so the web control surface offers
//! the same Share behavior, not a second implementation of it.

use crate::routes::ApiError;
use crate::stream_config::ResolvedStreamConfig;
use holochain_moq_app::ShareSource;
use holochain_moq_camera_v4l::{CameraConfig, V4lCameraSource};
#[cfg(test)]
use holochain_moq_playback::MemoryVideoSink;
use holochain_moq_screen_linux::{ScreenConfig, ScreenSource};
#[cfg(test)]
use holochain_moq_screenshare::{Progress, ProgressSink};
use holochain_moq_screenshare::{ShareConfig, DEFAULT_SESSION_TTL};
use holochain_moq_video::{SyntheticVideoFrameSource, VideoFrameSource};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
#[cfg(test)]
use std::sync::{Arc, Mutex};
#[cfg(test)]
use std::time::Duration;

#[derive(Clone, Copy, Default, clap::ValueEnum)]
pub enum SyntheticProfile {
    #[default]
    Standard,
    Compact,
}

pub const DEFAULT_MEDIA_PORT: u16 = 4443;
pub const DEFAULT_MEDIA_BIND: SocketAddr = SocketAddr::new(
    std::net::IpAddr::V4(Ipv4Addr::LOCALHOST),
    DEFAULT_MEDIA_PORT,
);

/// Same cert-dir default as the CLI. The media socket is independent of the HTTP listener.
pub fn share_config(
    title: Option<String>,
    bind: SocketAddr,
    resolved: &ResolvedStreamConfig,
) -> ShareConfig {
    ShareConfig {
        bind,
        cert_dir: PathBuf::from("dev/certs"),
        av1: resolved.av1.clone(),
        title,
        session_ttl: DEFAULT_SESSION_TTL,
    }
}

/// `"screen"` / `"camera"` / `"synthetic"` -> the matching existing `VideoFrameSource`, configured with
/// the validated `ResolvedStreamConfig`.
pub async fn build_video_source(
    resolved: &ResolvedStreamConfig,
) -> Result<(ShareSource, Box<dyn VideoFrameSource>), ApiError> {
    match resolved.source {
        "synthetic" => Ok((
            ShareSource::Synthetic,
            Box::new(
                SyntheticVideoFrameSource::new(
                    resolved.width as usize,
                    resolved.height as usize,
                    resolved.fps,
                    u64::MAX,
                )
                .paced(),
            ),
        )),
        "screen" => {
            let capture = ScreenSource::open(ScreenConfig {
                width: resolved.width,
                height: resolved.height,
                fps: resolved.fps,
                display: None,
            })
            .await
            .map_err(|e| ApiError::bad_request(format!("opening the screen source: {e:#}")))?;
            Ok((ShareSource::Screen, Box::new(capture)))
        }
        "camera" => {
            let camera = V4lCameraSource::start(CameraConfig {
                device_index: None,
                width: resolved.width,
                height: resolved.height,
                fps: resolved.fps,
            })
            .await
            .map_err(|e| ApiError::bad_request(format!("opening the camera: {e:#}")))?;
            Ok((ShareSource::Camera, Box::new(camera)))
        }
        other => Err(ApiError::bad_request(format!(
            "unrecognized source {other:?} (expected \"screen\", \"camera\" or \"synthetic\")"
        ))),
    }
}

/// The decoded Watch sink used by 14H.1's original placeholder Watch path, kept only for
/// this crate's own tests (which still exercise `App::start_watch`, the decoded variant,
/// directly - e.g. to set up a `Watching` precondition for a mutual-exclusion or stop
/// test - the same already-existing, test-proven pair `crates/app`'s own tests use,
/// `watch_sink()` there). Stage 14H.5's `POST /api/watch` no longer calls
/// `App::start_watch` itself (see `routes::watch::post_watch`): the browser's own
/// `VideoDecoder` decodes now, via `App::start_watch_encoded` and the
/// `/api/watch/video` WebSocket carrier - so nothing in this crate's production path
/// constructs a decoded sink any more.
#[cfg(test)]
pub fn placeholder_watch_sink() -> (Arc<Mutex<Progress>>, ProgressSink<MemoryVideoSink>) {
    let progress = Arc::new(Mutex::new(Progress {
        pictures: 0,
        epoch: 0,
        width: 0,
        height: 0,
    }));
    let report_target = progress.clone();
    let sink = ProgressSink::new(
        MemoryVideoSink::default(),
        Duration::from_secs(1),
        move |p| {
            *report_target.lock().unwrap() = p;
        },
    );
    (progress, sink)
}
