//! `POST /api/share`, `POST /api/share/stop`.
//!
//! Every access-control decision here is the same `AccessConfig` choice
//! `crates/app/src/main.rs`'s own `run_share` already makes from its own prompt - no new
//! admission model, no duplicated 14F logic. `Public`/`Allowed` map 1:1 onto
//! `Sharer::bind`/`Sharer::bind_with_allowed`, unchanged.

use super::{detached, detached_op, ensure_ready, ApiError, AppHandle, PublisherControl};
use crate::config::{build_video_source, share_config};
use crate::stream_config::{resolve_stream_config, StreamConfigRequest};
use crate::view::{sound_input_name, AppStateView};
use axum::extract::State;
use axum::Json;
use holochain_moq_app::lifecycle::{OpId, OpKind};
use holochain_moq_app::{AccessConfig, App, ShareSource};
use holochain_moq_node::SessionDirectory;
use holochain_moq_screenshare::ShareSound;
use holochain_moq_video::VideoFrameSource;
use serde::Deserialize;
use std::sync::{Arc, Mutex};

#[derive(Debug, Deserialize)]
pub struct ShareRequest {
    /// `"screen"` or `"synthetic"`.
    pub source: String,
    /// `"public"` (default if omitted) or `"allowed"`.
    #[serde(default)]
    pub access: Option<String>,
    /// Only consulted when `access == "allowed"`. An empty list is a real, already
    /// supported 14F state (only the publisher may join - see
    /// `holochain_moq_app::AccessConfig`'s own docs), not "public".
    #[serde(default)]
    pub allowed_agents: Vec<String>,
    /// Optional human-readable title (Stage 15.3), stored in the session's existing `title`
    /// field. Blank = none.
    #[serde(default)]
    pub title: Option<String>,
    /// Optional validated streaming quality & encoder configuration (Sprint 2 Agent 4).
    /// Omitted = existing 720p15 rav1e default.
    #[serde(default)]
    pub stream_config: Option<StreamConfigRequest>,
    /// `"none"` (default if omitted), `"microphone"` (the first one of this computer),
    /// `"computer"` (everything it plays) or `"both"`.
    #[serde(default)]
    pub sound: Option<String>,
}

/// Trim, treat blank as "no title", and reject what the session model itself would reject
/// (`MAX_TITLE_BYTES`) plus control characters, *before* the app's state is touched - so a
/// bad title is a clean 400 naming the problem, not a failure half-way through announcing.
fn validate_title(raw: Option<String>) -> Result<Option<String>, ApiError> {
    let Some(raw) = raw else { return Ok(None) };
    let title = raw.trim();
    if title.is_empty() {
        return Ok(None);
    }
    if title.len() > holochain_moq_protocol::session::MAX_TITLE_BYTES {
        return Err(ApiError::bad_request(format!(
            "the title is too long ({} bytes; the limit is {})",
            title.len(),
            holochain_moq_protocol::session::MAX_TITLE_BYTES
        )));
    }
    if title.chars().any(char::is_control) {
        return Err(ApiError::bad_request(
            "the title must not contain control characters",
        ));
    }
    Ok(Some(title.to_string()))
}

pub async fn post_share<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    Json(req): Json<ShareRequest>,
) -> Result<Json<AppStateView>, ApiError> {
    // Validate streaming configuration and source BEFORE beginning/reserving any share
    // operation or acquiring the app lock: invalid settings fail cleanly with HTTP 400
    // without touching publisher state or launching the system screen picker.
    let resolved = resolve_stream_config(
        &req.source,
        req.stream_config.as_ref(),
        handle.synthetic_profile,
        &handle.capabilities,
    )
    .map_err(ApiError::bad_request)?;

    // The operation begins here, BEFORE the app lock is awaited, so a request stuck behind a long
    // operation is visible as `share.requested` with no `http.lock_acquired`.
    let lifecycle = handle.lifecycle.clone();
    let op = lifecycle.begin(OpKind::Share, "POST /api/share");
    let capture_cfg = resolved.clone();
    detached_op(
        lifecycle,
        op.clone(),
        "share.failed",
        share_inner(
            handle,
            req,
            op,
            async move { build_video_source(&capture_cfg).await },
            open_sound,
        ),
    )
    .await
}

/// A sound that a share can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SoundChoice {
    Microphone,
    Computer,
    Both,
}

async fn open_sound(choice: SoundChoice) -> anyhow::Result<ShareSound> {
    match choice {
        SoundChoice::Microphone => ShareSound::microphone(None).await,
        SoundChoice::Computer => ShareSound::computer().await,
        SoundChoice::Both => ShareSound::both(None).await,
    }
}

pub(crate) async fn share_inner<D: SessionDirectory + Send + Sync + 'static, S>(
    handle: AppHandle<D>,
    req: ShareRequest,
    op: OpId,
    capture: impl std::future::Future<
        Output = Result<(ShareSource, Box<dyn VideoFrameSource>), ApiError>,
    >,
    open_sound: impl FnOnce(SoundChoice) -> S,
) -> Result<Json<AppStateView>, ApiError>
where
    S: std::future::Future<Output = anyhow::Result<ShareSound>>,
{
    // Validate the access choice BEFORE touching the app's state: a malformed request
    // must not be able to leave the app anywhere but `Ready`, and an unrecognized `access`
    // value must never silently degrade to `public` (a typo like "private" would otherwise
    // publish the screen to everyone).
    let access = match req.access.as_deref() {
        None | Some("public") => AccessConfig::Public,
        Some("allowed") => AccessConfig::allowed(&req.allowed_agents)
            .map_err(|e| ApiError::bad_agent_list(format!("{e:#}")))?,
        Some(other) => {
            return Err(ApiError::bad_request(format!(
                "unrecognized access {other:?} (expected \"public\" or \"allowed\")"
            )))
        }
    };

    // Never guessed either: someone who asked for no sound must not be heard.
    let sound = match req.sound.as_deref() {
        None | Some("none") => None,
        Some("microphone") => Some(SoundChoice::Microphone),
        Some("computer") => Some(SoundChoice::Computer),
        Some("both") => Some(SoundChoice::Both),
        Some(other) => {
            return Err(ApiError::bad_request(format!(
                "unrecognized sound {other:?} (expected \"none\", \"microphone\", \"computer\" or \
                 \"both\")"
            )))
        }
    };

    let title = validate_title(req.title)?;
    let resolved = resolve_stream_config(
        &req.source,
        req.stream_config.as_ref(),
        handle.synthetic_profile,
        &handle.capabilities,
    )
    .map_err(ApiError::bad_request)?;

    let waited = std::time::Instant::now();
    let mut app = handle.app.lock().await;
    handle.lifecycle.event(
        &op,
        "http.lock_acquired",
        Some(format!("waited {}ms", waited.elapsed().as_millis())),
    );

    if app.share_finished() {
        if let Some(previous) = app.share_op() {
            let _ = finish_publisher(&handle.publisher_control, &mut app, &previous).await;
        }
    }

    let picker = (req.source == "screen").then(tokio::sync::oneshot::channel);
    let cancelled = {
        let mut control = handle.publisher_control.lock().unwrap();
        if control.shutting_down {
            return Err(ApiError::conflict("the app is shutting down"));
        }
        if !app.choose_share() {
            return Err(ApiError::conflict(
                "cannot start a share: the app is not at Ready (a share or watch is already active)",
            ));
        }
        control.op = Some(op.clone());
        picker.map(|(cancel, cancelled)| {
            control.cancel = Some(cancel);
            cancelled
        })
    };

    let result = if let Some(mut cancelled) = cancelled {
        handle
            .lifecycle
            .event(&op, "share.permission_requested", None);
        // Keep the app reservation while waiting for permission. Stop and shutdown
        // can cancel the picker before obtaining the app lock.
        let stopped = || ApiError::bad_request("screen capture setup stopped");
        let result = tokio::select! {
            biased;
            _ = &mut cancelled => Err(stopped()),
            result = capture => result,
        };
        if handle
            .publisher_control
            .lock()
            .unwrap()
            .cancel
            .take()
            .is_some()
        {
            if result.is_ok() {
                handle
                    .lifecycle
                    .event(&op, "share.permission_accepted", None);
            }
            result
        } else {
            Err(stopped())
        }
    } else {
        capture.await
    };

    // The sound opens last: no microphone is in use while the person is still choosing a screen.
    let result = match result {
        Ok((source, video)) => {
            handle
                .lifecycle
                .event(&op, "share.capture_established", None);
            match sound {
                Some(choice) => open_sound(choice)
                    .await
                    .map(|sound| (source, video, Some(sound)))
                    .map_err(ApiError::from),
                None => Ok((source, video, None)),
            }
        }
        Err(e) => Err(e),
    };

    let (source, video, sound) = match result {
        Ok(v) => v,
        Err(e) => {
            handle.publisher_control.lock().unwrap().release(&op);
            ensure_ready(&mut app).await;
            return Err(e);
        }
    };

    app.adopt_op(op.clone());
    let config = share_config(title, handle.media_bind, &resolved);
    let advertise = handle.media_advertise.map(|address| address.to_string());
    match app
        .start_share_with_sound(config, advertise, source, video, access, sound)
        .await
    {
        Ok(()) => {
            handle
                .publisher_control
                .lock()
                .unwrap()
                .set_effective_config(&op, resolved.effective.clone());
            let completed = app
                .share_completion()
                .expect("started publisher has a completion signal");
            let owner = Arc::downgrade(&handle.app);
            let control = handle.publisher_control.clone();
            tokio::spawn(async move {
                let mut completed = completed;
                let _ = completed.changed().await;
                if let Some(owner) = owner.upgrade() {
                    let mut app = owner.lock().await;
                    if app.share_op().as_ref() == Some(&op) {
                        let _ = finish_publisher(&control, &mut app, &op).await;
                    }
                }
            });
            Ok(Json(
                AppStateView::from_app(&app).with_effective_config(Some(resolved.effective)),
            ))
        }
        Err(e) => {
            handle.publisher_control.lock().unwrap().release(&op);
            // `start_share` already returns the app to `Ready` itself on every failure
            // path (bind/announce) - this is a safety net, not the primary mechanism.
            ensure_ready(&mut app).await;
            Err(ApiError::from(e))
        }
    }
}

/// Complete the App transition and release the reservation while the app lock is held.
pub(super) async fn finish_publisher<D: SessionDirectory + Send + Sync + 'static>(
    control: &Mutex<PublisherControl>,
    app: &mut App<D>,
    op: &OpId,
) -> anyhow::Result<u64> {
    let result = app.finish_share().await;
    control.lock().unwrap().release(op);
    result
}

#[derive(Deserialize)]
pub struct ShareSoundRequest {
    session_id: holochain_moq_protocol::SessionId,
    /// `"microphone"` or `"computer"`. Omitted: everything this share sends.
    #[serde(default)]
    input: Option<String>,
    #[serde(default)]
    muted: Option<bool>,
    /// In percent, 0 to 100.
    #[serde(default)]
    volume: Option<u8>,
}

/// `POST /api/share/sound`: mute the sound of the running share, or change its volume. Names the
/// share it is for, so a late request cannot unmute the next one.
pub async fn post_share_sound<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    Json(request): Json<ShareSoundRequest>,
) -> Result<Json<AppStateView>, ApiError> {
    if request.volume.is_some_and(|volume| volume > 100) {
        return Err(ApiError::bad_request("the volume must be 0 to 100"));
    }
    let app = handle.app.lock().await;
    if app.share_session().map(|s| s.session_id) != Some(request.session_id) {
        return Err(ApiError::conflict("that share is not running"));
    }
    let Some(sound) = app.share_sound() else {
        return Err(ApiError::conflict("this share has no sound"));
    };
    let wanted = request.input.as_deref();
    let inputs: Vec<_> = sound
        .inputs()
        .iter()
        .filter(|input| wanted.is_none() || wanted == Some(sound_input_name(input.kind)))
        .collect();
    if inputs.is_empty() {
        return Err(ApiError::bad_request(format!(
            "this share has no sound input {:?}",
            wanted.unwrap_or_default()
        )));
    }
    for input in inputs {
        if let Some(muted) = request.muted {
            input.control.set_muted(muted);
        }
        if let Some(volume) = request.volume {
            input.control.set_volume(volume);
        }
    }
    Ok(Json(
        AppStateView::from_app(&app).with_effective_config(handle.effective_stream_config()),
    ))
}

#[derive(Default, Deserialize)]
pub struct ShareStopRequest {
    session_id: Option<holochain_moq_protocol::SessionId>,
}

pub async fn post_share_stop<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    request: Option<Json<ShareStopRequest>>,
) -> Result<Json<AppStateView>, ApiError> {
    let session_id = request.and_then(|Json(request)| request.session_id);
    // Scope this stop before detaching or waiting for the App lock. A request sent
    // during a picker or drain may otherwise reach the next broadcast.
    let (expected_op, cancelled_setup) = {
        let mut control = handle.publisher_control.lock().unwrap();
        let cancelled = session_id.is_none() && control.cancel();
        (control.op.clone(), cancelled)
    };
    detached(share_stop_inner(
        handle,
        expected_op,
        cancelled_setup,
        session_id,
    ))
    .await
}

async fn share_stop_inner<D: SessionDirectory + Send + Sync + 'static>(
    handle: AppHandle<D>,
    expected_op: Option<OpId>,
    cancelled_setup: bool,
    session_id: Option<holochain_moq_protocol::SessionId>,
) -> Result<Json<AppStateView>, ApiError> {
    let mut app = handle.app.lock().await;
    let active_op = app.share_op();
    let reservation = handle.publisher_control.lock().unwrap().op.clone();
    let wrong_session = session_id.is_some_and(|id| {
        app.share_session()
            .is_some_and(|active| active.session_id != id)
    });
    if cancelled_setup || expected_op != reservation || wrong_session {
        return Ok(Json(AppStateView::from_app(&app)));
    }
    let Some(op) = active_op else {
        if app.share_completed() || expected_op.is_some() || session_id.is_some() {
            return Ok(Json(AppStateView::from_app(&app)));
        }
        return Err(ApiError::bad_request("no active share to stop"));
    };

    let started = std::time::Instant::now();
    handle.lifecycle.event(&op, "http.stop_received", None);
    app.request_stop();
    let _ = finish_publisher(&handle.publisher_control, &mut app, &op).await;
    handle.lifecycle.event(
        &op,
        "http.stop_completed",
        Some(format!("{}ms", started.elapsed().as_millis())),
    );
    Ok(Json(AppStateView::from_app(&app)))
}
