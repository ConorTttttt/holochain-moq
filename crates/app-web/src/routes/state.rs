//! `GET /api/state`: the one endpoint the browser polls.

use super::AppHandle;
use crate::view::AppStateView;
use axum::extract::State;
use axum::http::{header, HeaderMap};
use axum::Json;
use holochain_moq_node::SessionDirectory;

pub async fn get_state<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    headers: HeaderMap,
) -> impl axum::response::IntoResponse {
    handle.liveness.touch();
    let authorization = headers.get(header::AUTHORIZATION);
    // Count authenticated attendance on arrival, even while the app lock is busy.
    let admitted_watch = authorization
        .and_then(|value| crate::ownership::bearer(value.to_str().ok()))
        .and_then(|token| handle.registry().admit(token));
    let mut app = handle.app.lock().await;
    // `App::refresh_watch` is what reflects the background watch's underlying
    // `ConnectionState` into `state()` (`Watching(Connecting)` -> `Watching(Live)` /
    // `Reconnecting`) - the interactive CLI shell calls it on every prompt refresh
    // (`crates/app/src/main.rs`), and this is this crate's own equivalent "each time the
    // caller asks what's going on" point. Without this, `watch.state` would report
    // `connecting` forever even once real media is flowing (discovered while manually
    // verifying Stage 14H.5's browser video path - a pre-existing gap since 14H.2/14H.3,
    // not something browser video introduced, but it means this endpoint's `state` field
    // has never actually reached `live` before now).
    app.refresh_watch();
    let diag = crate::diag::diag_view(&handle, &app);
    let registry = handle.registry();
    let watch_id = registry.current_watch_id();
    let browser_telemetry = watch_id.and_then(|id| handle.telemetry().snapshot_for(id));
    let mut view = AppStateView::from_app(&app)
        .with_watch_id(watch_id)
        .with_browser_telemetry(browser_telemetry.as_ref())
        .with_watch_sound(handle.watch_sound_live())
        .with_diag(diag)
        .with_effective_config(if app.share_op().is_some() {
            handle.effective_stream_config()
        } else {
            None
        });
    // The watch may have changed while this request waited for the app lock.
    view.watch_owned =
        authorization.map(|_| admitted_watch.is_some() && admitted_watch.as_deref() == watch_id);
    ([(header::CACHE_CONTROL, "no-store")], Json(view))
}

/// `GET /api/diagnostics`: where each recent Share/Watch operation is and how it got there
/// (Stage 15.4). Loopback development aid; contains no credentials or media.
pub async fn get_diagnostics<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
) -> Json<crate::diag::Diagnostics> {
    let app = handle.app.lock().await;
    Json(crate::diag::diagnostics(&handle, &app))
}

/// `GET /api/capabilities`: supported streaming profiles, runtime-probed encoders, and
/// validated configuration limits.
pub async fn get_capabilities<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
) -> Json<crate::stream_config::StreamCapabilitiesView> {
    Json(handle.capabilities.view())
}

/// `GET /api/media/timings`: the bounded per-object stage timestamps of the running share and/or
/// watch (Stage 17A measurement; loopback development aid, no media and no credentials).
pub async fn get_media_timings<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
) -> Json<crate::diag::MediaTimings> {
    let app = handle.app.lock().await;
    Json(crate::diag::media_timings(&app))
}
