//! [`HolochainSocialDirectory`]: a [`SocialDirectory`] backed by the standalone
//! `moq_social` DNA (`dnas/moq_social/`) over `holochain_client::AppWebsocket`.
//!
//! Authorizes signing credentials explicitly for the `moq_social` cell and exposes
//! only typed social coordinator calls (profiles, follows, categories, moderation).
//! Never exposes a generic arbitrary zome-call interface.

use std::sync::Arc;

use async_trait::async_trait;
use holo_hash::{ActionHash, AgentPubKey};
use holochain_client::{
    AdminWebsocket, AllowedOrigins, AppWebsocket, AuthorizeSigningCredentialsPayload, CellInfo,
    ClientAgentSigner, ConductorApiError, DynAgentSigner, ExternIO, ZomeCallTarget,
};
use holochain_moq_node::{DirectoryError, SocialDirectory};
use holochain_moq_protocol::{
    normalize_category_slug, AgentPubKeyB64, ChannelProfile, ChannelProfileRecord,
};
use holochain_serialized_bytes::prelude::*;
use holochain_zome_types::prelude::Record;
use serde::{de::DeserializeOwned, Serialize};

use crate::{translate_client_error, ConductorConfig, HolochainPeerDirectory, ZomeCaller};

/// Name of the production coordinator zome in `dnas/moq_social/workdir/dna.yaml`.
pub const SOCIAL_ZOME_NAME: &str = "moq_social_coordinator";
/// Default role name for `moq_social` in a combined or standalone hApp manifest.
pub const DEFAULT_SOCIAL_ROLE_NAME: &str = "moq_social";

struct SocialAppWebsocketCaller {
    app_ws: AppWebsocket,
    role_name: String,
}

#[async_trait]
impl ZomeCaller for SocialAppWebsocketCaller {
    fn local_agent(&self) -> AgentPubKey {
        self.app_ws.my_pub_key.clone()
    }

    async fn call(&self, fn_name: &str, payload: ExternIO) -> Result<ExternIO, ConductorApiError> {
        self.app_ws
            .call_zome(
                ZomeCallTarget::RoleName(self.role_name.clone()),
                SOCIAL_ZOME_NAME.into(),
                fn_name.into(),
                payload,
            )
            .await
    }
}

/// Wire-compatible mirror of `moq_social_integrity::ChannelProfile` with `SerializedBytes`
/// so `Record::entry().to_app_option()` decodes it directly.
#[derive(Debug, Clone, Serialize, Deserialize, SerializedBytes)]
struct WireChannelProfile {
    display_name: String,
    #[serde(default)]
    bio: String,
    #[serde(default)]
    avatar_url: Option<String>,
}

fn connection_error(e: impl std::error::Error + Send + Sync + 'static) -> DirectoryError {
    DirectoryError::BackendConnectionFailed(Box::new(e))
}

fn parse_agent_key(raw: &str) -> Result<AgentPubKey, DirectoryError> {
    crate::parse_agent(raw)
}

/// `SocialDirectory` backed by the real `moq_social` DNA on a Holochain conductor.
#[derive(Clone)]
pub struct HolochainSocialDirectory {
    caller: Arc<dyn ZomeCaller>,
}

impl std::fmt::Debug for HolochainSocialDirectory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HolochainSocialDirectory")
            .field("local_agent", &self.caller.local_agent().to_string())
            .finish()
    }
}

impl HolochainSocialDirectory {
    pub fn with_caller(caller: Arc<dyn ZomeCaller>) -> Self {
        Self { caller }
    }

    /// Connect directly to a `moq_social` role on a running conductor, authorizing
    /// signing credentials for that cell.
    pub async fn connect(config: ConductorConfig) -> Result<Self, DirectoryError> {
        let admin = AdminWebsocket::connect(config.admin_addr, Some(config.origin.clone()))
            .await
            .map_err(connection_error)?;

        let app_info = admin
            .list_apps(None)
            .await
            .map_err(connection_error)?
            .into_iter()
            .find(|a| a.installed_app_id == config.installed_app_id)
            .ok_or_else(|| {
                DirectoryError::BackendConnectionFailed(
                    format!("app {:?} is not installed", config.installed_app_id).into(),
                )
            })?;

        let cell_id = app_info
            .cell_info
            .get(&config.role_name)
            .and_then(|cells| {
                cells.iter().find_map(|c| match c {
                    CellInfo::Provisioned(p) => Some(p.cell_id.clone()),
                    _ => None,
                })
            })
            .ok_or_else(|| {
                DirectoryError::BackendConnectionFailed(
                    format!(
                        "app has no provisioned cell for social role {:?}",
                        config.role_name
                    )
                    .into(),
                )
            })?;

        let signer = ClientAgentSigner::default();
        let credentials = admin
            .authorize_signing_credentials(AuthorizeSigningCredentialsPayload {
                cell_id: cell_id.clone(),
                functions: None,
            })
            .await
            .map_err(connection_error)?;
        signer.add_credentials(cell_id, credentials);
        let dyn_signer: DynAgentSigner = signer.into();

        let app_port = admin
            .attach_app_interface(
                0,
                None,
                AllowedOrigins::from(config.origin.clone()),
                Some(config.installed_app_id.clone()),
            )
            .await
            .map_err(connection_error)?;
        let token = admin
            .issue_app_auth_token(config.installed_app_id.clone().into())
            .await
            .map_err(connection_error)?
            .token;

        let app_ws = AppWebsocket::connect(
            (std::net::Ipv4Addr::LOCALHOST, app_port),
            token,
            dyn_signer,
            Some(config.origin),
        )
        .await
        .map_err(connection_error)?;

        Ok(Self::with_caller(Arc::new(SocialAppWebsocketCaller {
            app_ws,
            role_name: config.role_name,
        })))
    }

    /// Connect to BOTH `moq_directory` and `moq_social` roles within the same installed hApp,
    /// authorizing signing credentials explicitly for each cell.
    pub async fn connect_dual_role(
        directory_config: ConductorConfig,
        social_role_name: impl Into<String>,
    ) -> Result<(HolochainPeerDirectory, HolochainSocialDirectory), DirectoryError> {
        let social_role = social_role_name.into();
        let dir = HolochainPeerDirectory::connect(directory_config.clone()).await?;
        let mut social_cfg = directory_config;
        social_cfg.role_name = social_role;
        let social = HolochainSocialDirectory::connect(social_cfg).await?;
        Ok((dir, social))
    }

    async fn call<I, O>(&self, fn_name: &'static str, input: &I) -> Result<O, DirectoryError>
    where
        I: Serialize + std::fmt::Debug,
        O: DeserializeOwned + std::fmt::Debug,
    {
        let payload = ExternIO::encode(input).map_err(|e| DirectoryError::ZomeCallFailed {
            call: fn_name,
            source: Box::new(e),
        })?;
        let response = self
            .caller
            .call(fn_name, payload)
            .await
            .map_err(|e| translate_client_error(fn_name, e))?;
        response
            .decode::<O>()
            .map_err(|e| DirectoryError::InvalidResponse {
                call: fn_name,
                reason: e.to_string(),
            })
    }
}

#[async_trait]
impl SocialDirectory for HolochainSocialDirectory {
    async fn local_identity(&self) -> Result<AgentPubKeyB64, DirectoryError> {
        Ok(self.caller.local_agent().to_string())
    }

    async fn publish_profile(
        &self,
        profile: ChannelProfile,
    ) -> Result<ChannelProfileRecord, DirectoryError> {
        profile
            .validate()
            .map_err(|e| DirectoryError::ZomeCallFailed {
                call: "publish_profile",
                source: e.to_string().into(),
            })?;
        let wire = WireChannelProfile {
            display_name: profile.display_name.clone(),
            bio: profile.bio.clone(),
            avatar_url: profile.avatar_url.clone(),
        };
        let hash: ActionHash = self.call("publish_profile", &wire).await?;
        Ok(ChannelProfileRecord {
            agent: self.caller.local_agent().to_string(),
            display_name: profile.display_name,
            bio: profile.bio,
            avatar_url: profile.avatar_url,
            action_hash: Some(hash.to_string()),
            timestamp_us: None,
        })
    }

    async fn get_latest_profile(
        &self,
        agent: &AgentPubKeyB64,
    ) -> Result<Option<ChannelProfileRecord>, DirectoryError> {
        let key = parse_agent_key(agent)?;
        let record: Option<Record> = self.call("get_latest_profile", &key).await?;
        let Some(rec) = record else {
            return Ok(None);
        };
        let decoded: Option<WireChannelProfile> = rec
            .entry()
            .to_app_option()
            .map_err(|e| DirectoryError::InvalidResponse {
                call: "get_latest_profile",
                reason: format!("failed to decode ChannelProfile: {e}"),
            })?;
        let Some(p) = decoded else {
            return Ok(None);
        };
        Ok(Some(ChannelProfileRecord {
            agent: rec.action().author().to_string(),
            display_name: p.display_name,
            bio: p.bio,
            avatar_url: p.avatar_url,
            action_hash: Some(rec.action_address().to_string()),
            timestamp_us: Some(rec.action().timestamp().as_micros()),
        }))
    }

    async fn follow_channel(&self, broadcaster: &AgentPubKeyB64) -> Result<(), DirectoryError> {
        let key = parse_agent_key(broadcaster)?;
        let _: () = self.call("follow_channel", &key).await?;
        Ok(())
    }

    async fn unfollow_channel(&self, broadcaster: &AgentPubKeyB64) -> Result<(), DirectoryError> {
        let key = parse_agent_key(broadcaster)?;
        let _: () = self.call("unfollow_channel", &key).await?;
        Ok(())
    }

    async fn get_following(
        &self,
        agent: &AgentPubKeyB64,
    ) -> Result<Vec<AgentPubKeyB64>, DirectoryError> {
        let key = parse_agent_key(agent)?;
        let keys: Vec<AgentPubKey> = self.call("get_following", &key).await?;
        Ok(keys.into_iter().map(|k| k.to_string()).collect())
    }

    async fn get_followers(
        &self,
        broadcaster: &AgentPubKeyB64,
    ) -> Result<Vec<AgentPubKeyB64>, DirectoryError> {
        let key = parse_agent_key(broadcaster)?;
        let keys: Vec<AgentPubKey> = self.call("get_followers", &key).await?;
        Ok(keys.into_iter().map(|k| k.to_string()).collect())
    }

    async fn set_channel_category(&self, slug: &str) -> Result<(), DirectoryError> {
        let clean = normalize_category_slug(slug).map_err(|e| DirectoryError::ZomeCallFailed {
            call: "set_channel_category",
            source: e.to_string().into(),
        })?;
        let _: () = self.call("set_channel_category", &clean).await?;
        Ok(())
    }

    async fn remove_channel_category(&self, slug: &str) -> Result<(), DirectoryError> {
        let clean =
            normalize_category_slug(slug).map_err(|e| DirectoryError::ZomeCallFailed {
                call: "remove_channel_category",
                source: e.to_string().into(),
            })?;
        let _: () = self.call("remove_channel_category", &clean).await?;
        Ok(())
    }

    async fn get_channels_by_category(
        &self,
        slug: &str,
    ) -> Result<Vec<AgentPubKeyB64>, DirectoryError> {
        let clean =
            normalize_category_slug(slug).map_err(|e| DirectoryError::ZomeCallFailed {
                call: "get_channels_by_category",
                source: e.to_string().into(),
            })?;
        let keys: Vec<AgentPubKey> = self.call("get_channels_by_category", &clean).await?;
        Ok(keys.into_iter().map(|k| k.to_string()).collect())
    }

    async fn assign_moderator(&self, target: &AgentPubKeyB64) -> Result<(), DirectoryError> {
        let key = parse_agent_key(target)?;
        let _: () = self.call("assign_moderator", &key).await?;
        Ok(())
    }

    async fn revoke_moderator(&self, target: &AgentPubKeyB64) -> Result<(), DirectoryError> {
        let key = parse_agent_key(target)?;
        let _: () = self.call("revoke_moderator", &key).await?;
        Ok(())
    }

    async fn get_moderators(
        &self,
        broadcaster: &AgentPubKeyB64,
    ) -> Result<Vec<AgentPubKeyB64>, DirectoryError> {
        let key = parse_agent_key(broadcaster)?;
        let keys: Vec<AgentPubKey> = self.call("get_moderators", &key).await?;
        Ok(keys.into_iter().map(|k| k.to_string()).collect())
    }

    async fn ban_user(&self, target: &AgentPubKeyB64) -> Result<(), DirectoryError> {
        let key = parse_agent_key(target)?;
        let _: () = self.call("ban_user", &key).await?;
        Ok(())
    }

    async fn unban_user(&self, target: &AgentPubKeyB64) -> Result<(), DirectoryError> {
        let key = parse_agent_key(target)?;
        let _: () = self.call("unban_user", &key).await?;
        Ok(())
    }

    async fn get_banned_users(
        &self,
        broadcaster: &AgentPubKeyB64,
    ) -> Result<Vec<AgentPubKeyB64>, DirectoryError> {
        let key = parse_agent_key(broadcaster)?;
        let keys: Vec<AgentPubKey> = self.call("get_banned_users", &key).await?;
        Ok(keys.into_iter().map(|k| k.to_string()).collect())
    }
}
