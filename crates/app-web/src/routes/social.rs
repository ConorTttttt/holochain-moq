//! Authenticated durable social API routes backed by `SocialDirectory` (`moq_social` DNA).
//!
//! Security boundary:
//! - Never exposes a generic arbitrary zome-call endpoint.
//! - Write routes NEVER trust an agent identity supplied by the browser request body;
//!   all writes act strictly as the local conductor's own authenticated agent.
//! - When no `SocialDirectory` is attached, returns 503 Service Unavailable (no fake fallback).

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use holochain_moq_node::{DirectoryError, SessionDirectory, SocialDirectory};
use holochain_moq_protocol::{
    AgentPubKeyB64, ChannelProfile, ChannelProfileRecord, SocialFollowLists, SocialModerationLists,
};
use serde::Deserialize;
use std::sync::Arc;

use super::{ApiError, AppHandle};

#[derive(Debug, Deserialize)]
pub struct PublishProfileBody {
    pub display_name: String,
    #[serde(default)]
    pub bio: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

fn require_social<D: SessionDirectory + Send + Sync + 'static>(
    handle: &AppHandle<D>,
) -> Result<Arc<dyn SocialDirectory>, ApiError> {
    handle.social.clone().ok_or_else(|| {
        ApiError::service_unavailable(
            "durable social service (moq_social DNA) is not connected on this conductor",
        )
    })
}

fn map_social_error(err: DirectoryError) -> ApiError {
    match err {
        DirectoryError::BackendConnectionFailed(e) => {
            ApiError::service_unavailable(format!("social backend unavailable: {e}"))
        }
        DirectoryError::InvalidAgentIdentity { value, reason } => {
            ApiError::bad_request(format!("invalid agent identity {value:?}: {reason}"))
        }
        DirectoryError::ZomeCallFailed { source, .. } => ApiError::bad_request(format!("{source}")),
        other => ApiError::internal(format!("{other}")),
    }
}

pub async fn get_profile<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    Path(agent): Path<AgentPubKeyB64>,
) -> Result<Json<Option<ChannelProfileRecord>>, ApiError> {
    let social = require_social(&handle)?;
    let profile = social
        .get_latest_profile(&agent)
        .await
        .map_err(map_social_error)?;
    Ok(Json(profile))
}

pub async fn post_profile<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    Json(body): Json<PublishProfileBody>,
) -> Result<Json<ChannelProfileRecord>, ApiError> {
    let social = require_social(&handle)?;
    let profile = ChannelProfile {
        display_name: body.display_name,
        bio: body.bio,
        avatar_url: body.avatar_url,
    };
    profile
        .validate()
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let record = social
        .publish_profile(profile)
        .await
        .map_err(map_social_error)?;
    Ok(Json(record))
}

pub async fn get_follows<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    Path(agent): Path<AgentPubKeyB64>,
) -> Result<Json<SocialFollowLists>, ApiError> {
    let social = require_social(&handle)?;
    let lists = social
        .get_follow_lists(&agent)
        .await
        .map_err(map_social_error)?;
    Ok(Json(lists))
}

pub async fn post_follow<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    Path(broadcaster): Path<AgentPubKeyB64>,
) -> Result<StatusCode, ApiError> {
    let social = require_social(&handle)?;
    social
        .follow_channel(&broadcaster)
        .await
        .map_err(map_social_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_follow<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    Path(broadcaster): Path<AgentPubKeyB64>,
) -> Result<StatusCode, ApiError> {
    let social = require_social(&handle)?;
    social
        .unfollow_channel(&broadcaster)
        .await
        .map_err(map_social_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn get_category_channels<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    Path(slug): Path<String>,
) -> Result<Json<Vec<AgentPubKeyB64>>, ApiError> {
    let social = require_social(&handle)?;
    let channels = social
        .get_channels_by_category(&slug)
        .await
        .map_err(map_social_error)?;
    Ok(Json(channels))
}

pub async fn post_category<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    Path(slug): Path<String>,
) -> Result<StatusCode, ApiError> {
    let social = require_social(&handle)?;
    social
        .set_channel_category(&slug)
        .await
        .map_err(map_social_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_category<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    Path(slug): Path<String>,
) -> Result<StatusCode, ApiError> {
    let social = require_social(&handle)?;
    social
        .remove_channel_category(&slug)
        .await
        .map_err(map_social_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn get_moderation<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    Path(broadcaster): Path<AgentPubKeyB64>,
) -> Result<Json<SocialModerationLists>, ApiError> {
    let social = require_social(&handle)?;
    let lists = social
        .get_moderation_lists(&broadcaster)
        .await
        .map_err(map_social_error)?;
    Ok(Json(lists))
}

pub async fn post_moderator<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    Path(target): Path<AgentPubKeyB64>,
) -> Result<StatusCode, ApiError> {
    let social = require_social(&handle)?;
    social
        .assign_moderator(&target)
        .await
        .map_err(map_social_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_moderator<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    Path(target): Path<AgentPubKeyB64>,
) -> Result<StatusCode, ApiError> {
    let social = require_social(&handle)?;
    social
        .revoke_moderator(&target)
        .await
        .map_err(map_social_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn post_ban<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    Path(target): Path<AgentPubKeyB64>,
) -> Result<StatusCode, ApiError> {
    let social = require_social(&handle)?;
    social.ban_user(&target).await.map_err(map_social_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_ban<D: SessionDirectory + Send + Sync + 'static>(
    State(handle): State<AppHandle<D>>,
    Path(target): Path<AgentPubKeyB64>,
) -> Result<StatusCode, ApiError> {
    let social = require_social(&handle)?;
    social.unban_user(&target).await.map_err(map_social_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use holochain_moq_app::App;
    use holochain_moq_node::{InMemoryPeerDirectory, InMemorySocialDirectory, RealtimeNode};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    async fn build_test_app(
        agent: &str,
        social: Option<Arc<dyn SocialDirectory>>,
    ) -> axum::Router {
        let dir = InMemoryPeerDirectory::new(agent);
        let mut app = App::starting(RealtimeNode::new(dir));
        app.connect().await.unwrap();
        let handle = match social {
            Some(s) => AppHandle::new(app).with_social(s),
            None => AppHandle::new(app),
        };
        crate::routes::router(handle)
    }

    fn req(method: &str, uri: &str, body: Option<serde_json::Value>) -> Request<Body> {
        let builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "127.0.0.1:4480")
            .header("origin", "http://127.0.0.1:4480");
        match body {
            Some(v) => builder
                .header("content-type", "application/json")
                .body(Body::from(v.to_string()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        }
    }

    #[tokio::test]
    async fn social_routes_return_503_when_social_dna_is_not_connected() {
        let router = build_test_app("uhCAkAlice", None).await;
        let res = router
            .oneshot(req("GET", "/api/social/profiles/uhCAkAlice", None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn social_routes_profile_follows_categories_and_moderation_roundtrip() {
        let social = Arc::new(InMemorySocialDirectory::new("uhCAkAlice"));
        let router = build_test_app("uhCAkAlice", Some(social)).await;

        // Publish profile (never trusts any author field in body)
        let res = router
            .clone()
            .oneshot(req(
                "POST",
                "/api/social/profile",
                Some(serde_json::json!({
                    "display_name": "Alice Live",
                    "bio": "Building holochain-moq",
                    "avatar_url": "https://example.com/alice.png"
                })),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let created: ChannelProfileRecord = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(created.agent, "uhCAkAlice");
        assert_eq!(created.display_name, "Alice Live");

        // Invalid avatar scheme is rejected with 400
        let res = router
            .clone()
            .oneshot(req(
                "POST",
                "/api/social/profile",
                Some(serde_json::json!({
                    "display_name": "Alice",
                    "bio": "",
                    "avatar_url": "javascript:alert(1)"
                })),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        // Read profile back
        let res = router
            .clone()
            .oneshot(req("GET", "/api/social/profiles/uhCAkAlice", None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let fetched: Option<ChannelProfileRecord> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(fetched.unwrap().display_name, "Alice Live");

        // Follow Bob, check follow lists, unfollow Bob
        let res = router
            .clone()
            .oneshot(req("POST", "/api/social/follow/uhCAkBob", None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = router
            .clone()
            .oneshot(req("GET", "/api/social/follows/uhCAkAlice", None))
            .await
            .unwrap();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let lists: SocialFollowLists = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(lists.following, vec!["uhCAkBob".to_string()]);

        let res = router
            .clone()
            .oneshot(req("DELETE", "/api/social/follow/uhCAkBob", None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        // Categories
        let res = router
            .clone()
            .oneshot(req("POST", "/api/social/categories/rust-dev", None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = router
            .clone()
            .oneshot(req("GET", "/api/social/categories/rust-dev", None))
            .await
            .unwrap();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let channels: Vec<String> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(channels, vec!["uhCAkAlice".to_string()]);

        // Moderation (moderator + ban)
        let res = router
            .clone()
            .oneshot(req("POST", "/api/social/moderators/uhCAkBob", None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = router
            .clone()
            .oneshot(req("POST", "/api/social/bans/uhCAkMallory", None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = router
            .clone()
            .oneshot(req("GET", "/api/social/moderation/uhCAkAlice", None))
            .await
            .unwrap();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let mod_lists: SocialModerationLists = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(mod_lists.moderators, vec!["uhCAkBob".to_string()]);
        assert_eq!(mod_lists.banned, vec!["uhCAkMallory".to_string()]);
    }
}
