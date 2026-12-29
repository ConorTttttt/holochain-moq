//! Application-facing durable social-plane trait (`SocialDirectory`) and
//! fast in-memory test implementation (`InMemorySocialDirectory`).
//!
//! Mirrors `PeerDirectory` / `InMemoryPeerDirectory`: knows nothing about
//! Holochain conductors, `holo_hash`, MoQ, or media payloads.

use async_trait::async_trait;
use holochain_moq_protocol::{
    normalize_category_slug, AgentPubKeyB64, ChannelProfile, ChannelProfileRecord,
    SocialFollowLists, SocialModerationLists,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, RwLock};

use crate::DirectoryError;

/// Durable social-plane operations backed either by `HolochainSocialDirectory`
/// (`moq_social` DNA) or `InMemorySocialDirectory` (tests).
///
/// Write methods NEVER accept a caller-chosen author identity; they always
/// act on behalf of this instance's authenticated local agent.
#[async_trait]
pub trait SocialDirectory: Send + Sync {
    async fn local_identity(&self) -> Result<AgentPubKeyB64, DirectoryError>;

    async fn publish_profile(
        &self,
        profile: ChannelProfile,
    ) -> Result<ChannelProfileRecord, DirectoryError>;
    async fn get_latest_profile(
        &self,
        agent: &AgentPubKeyB64,
    ) -> Result<Option<ChannelProfileRecord>, DirectoryError>;

    async fn follow_channel(&self, broadcaster: &AgentPubKeyB64) -> Result<(), DirectoryError>;
    async fn unfollow_channel(&self, broadcaster: &AgentPubKeyB64) -> Result<(), DirectoryError>;
    async fn get_following(
        &self,
        agent: &AgentPubKeyB64,
    ) -> Result<Vec<AgentPubKeyB64>, DirectoryError>;
    async fn get_followers(
        &self,
        broadcaster: &AgentPubKeyB64,
    ) -> Result<Vec<AgentPubKeyB64>, DirectoryError>;

    async fn get_follow_lists(
        &self,
        agent: &AgentPubKeyB64,
    ) -> Result<SocialFollowLists, DirectoryError> {
        let following = self.get_following(agent).await?;
        let followers = self.get_followers(agent).await?;
        Ok(SocialFollowLists {
            following,
            followers,
        })
    }

    async fn set_channel_category(&self, slug: &str) -> Result<(), DirectoryError>;
    async fn remove_channel_category(&self, slug: &str) -> Result<(), DirectoryError>;
    async fn get_channels_by_category(
        &self,
        slug: &str,
    ) -> Result<Vec<AgentPubKeyB64>, DirectoryError>;

    async fn assign_moderator(&self, target: &AgentPubKeyB64) -> Result<(), DirectoryError>;
    async fn revoke_moderator(&self, target: &AgentPubKeyB64) -> Result<(), DirectoryError>;
    async fn get_moderators(
        &self,
        broadcaster: &AgentPubKeyB64,
    ) -> Result<Vec<AgentPubKeyB64>, DirectoryError>;

    async fn ban_user(&self, target: &AgentPubKeyB64) -> Result<(), DirectoryError>;
    async fn unban_user(&self, target: &AgentPubKeyB64) -> Result<(), DirectoryError>;
    async fn get_banned_users(
        &self,
        broadcaster: &AgentPubKeyB64,
    ) -> Result<Vec<AgentPubKeyB64>, DirectoryError>;

    async fn get_moderation_lists(
        &self,
        broadcaster: &AgentPubKeyB64,
    ) -> Result<SocialModerationLists, DirectoryError> {
        let moderators = self.get_moderators(broadcaster).await?;
        let banned = self.get_banned_users(broadcaster).await?;
        Ok(SocialModerationLists { moderators, banned })
    }
}

#[derive(Default)]
struct SharedSocialState {
    profiles: BTreeMap<AgentPubKeyB64, ChannelProfileRecord>,
    following: BTreeMap<AgentPubKeyB64, BTreeSet<AgentPubKeyB64>>,
    categories: BTreeMap<String, BTreeSet<AgentPubKeyB64>>,
    moderators: BTreeMap<AgentPubKeyB64, BTreeSet<AgentPubKeyB64>>,
    bans: BTreeMap<AgentPubKeyB64, BTreeSet<AgentPubKeyB64>>,
    seq: u64,
}

/// Shared in-memory `SocialDirectory` for unit and HTTP route tests.
#[derive(Clone)]
pub struct InMemorySocialDirectory {
    local: AgentPubKeyB64,
    state: Arc<RwLock<SharedSocialState>>,
}

impl InMemorySocialDirectory {
    pub fn new(local_agent: impl Into<AgentPubKeyB64>) -> Self {
        Self {
            local: local_agent.into(),
            state: Arc::new(RwLock::new(SharedSocialState::default())),
        }
    }

    pub fn for_agent(&self, agent: impl Into<AgentPubKeyB64>) -> Self {
        Self {
            local: agent.into(),
            state: self.state.clone(),
        }
    }
}

fn invalid_input(call: &'static str, msg: impl Into<String>) -> DirectoryError {
    DirectoryError::ZomeCallFailed {
        call,
        source: msg.into().into(),
    }
}

#[async_trait]
impl SocialDirectory for InMemorySocialDirectory {
    async fn local_identity(&self) -> Result<AgentPubKeyB64, DirectoryError> {
        Ok(self.local.clone())
    }

    async fn publish_profile(
        &self,
        profile: ChannelProfile,
    ) -> Result<ChannelProfileRecord, DirectoryError> {
        profile
            .validate()
            .map_err(|e| invalid_input("publish_profile", e.to_string()))?;
        let mut st = self.state.write().unwrap();
        st.seq += 1;
        let record = ChannelProfileRecord {
            agent: self.local.clone(),
            display_name: profile.display_name,
            bio: profile.bio,
            avatar_url: profile.avatar_url,
            action_hash: Some(format!("mem-profile-{}", st.seq)),
            timestamp_us: Some(st.seq as i64),
        };
        st.profiles.insert(self.local.clone(), record.clone());
        Ok(record)
    }

    async fn get_latest_profile(
        &self,
        agent: &AgentPubKeyB64,
    ) -> Result<Option<ChannelProfileRecord>, DirectoryError> {
        let st = self.state.read().unwrap();
        Ok(st.profiles.get(agent).cloned())
    }

    async fn follow_channel(&self, broadcaster: &AgentPubKeyB64) -> Result<(), DirectoryError> {
        if broadcaster == &self.local {
            return Err(invalid_input(
                "follow_channel",
                "Agents cannot follow themselves",
            ));
        }
        let mut st = self.state.write().unwrap();
        st.following
            .entry(self.local.clone())
            .or_default()
            .insert(broadcaster.clone());
        Ok(())
    }

    async fn unfollow_channel(&self, broadcaster: &AgentPubKeyB64) -> Result<(), DirectoryError> {
        let mut st = self.state.write().unwrap();
        if let Some(set) = st.following.get_mut(&self.local) {
            set.remove(broadcaster);
        }
        Ok(())
    }

    async fn get_following(
        &self,
        agent: &AgentPubKeyB64,
    ) -> Result<Vec<AgentPubKeyB64>, DirectoryError> {
        let st = self.state.read().unwrap();
        Ok(st
            .following
            .get(agent)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default())
    }

    async fn get_followers(
        &self,
        broadcaster: &AgentPubKeyB64,
    ) -> Result<Vec<AgentPubKeyB64>, DirectoryError> {
        let st = self.state.read().unwrap();
        let followers = st
            .following
            .iter()
            .filter_map(|(agent, set)| set.contains(broadcaster).then(|| agent.clone()))
            .collect();
        Ok(followers)
    }

    async fn set_channel_category(&self, slug: &str) -> Result<(), DirectoryError> {
        let clean = normalize_category_slug(slug)
            .map_err(|e| invalid_input("set_channel_category", e.to_string()))?;
        let mut st = self.state.write().unwrap();
        st.categories
            .entry(clean)
            .or_default()
            .insert(self.local.clone());
        Ok(())
    }

    async fn remove_channel_category(&self, slug: &str) -> Result<(), DirectoryError> {
        let clean = normalize_category_slug(slug)
            .map_err(|e| invalid_input("remove_channel_category", e.to_string()))?;
        let mut st = self.state.write().unwrap();
        if let Some(set) = st.categories.get_mut(&clean) {
            set.remove(&self.local);
        }
        Ok(())
    }

    async fn get_channels_by_category(
        &self,
        slug: &str,
    ) -> Result<Vec<AgentPubKeyB64>, DirectoryError> {
        let clean = normalize_category_slug(slug)
            .map_err(|e| invalid_input("get_channels_by_category", e.to_string()))?;
        let st = self.state.read().unwrap();
        Ok(st
            .categories
            .get(&clean)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default())
    }

    async fn assign_moderator(&self, target: &AgentPubKeyB64) -> Result<(), DirectoryError> {
        if target == &self.local {
            return Err(invalid_input(
                "assign_moderator",
                "Broadcasters cannot moderate themselves",
            ));
        }
        let mut st = self.state.write().unwrap();
        st.moderators
            .entry(self.local.clone())
            .or_default()
            .insert(target.clone());
        Ok(())
    }

    async fn revoke_moderator(&self, target: &AgentPubKeyB64) -> Result<(), DirectoryError> {
        let mut st = self.state.write().unwrap();
        if let Some(set) = st.moderators.get_mut(&self.local) {
            set.remove(target);
        }
        Ok(())
    }

    async fn get_moderators(
        &self,
        broadcaster: &AgentPubKeyB64,
    ) -> Result<Vec<AgentPubKeyB64>, DirectoryError> {
        let st = self.state.read().unwrap();
        Ok(st
            .moderators
            .get(broadcaster)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default())
    }

    async fn ban_user(&self, target: &AgentPubKeyB64) -> Result<(), DirectoryError> {
        if target == &self.local {
            return Err(invalid_input(
                "ban_user",
                "Broadcasters cannot ban themselves",
            ));
        }
        let mut st = self.state.write().unwrap();
        st.bans
            .entry(self.local.clone())
            .or_default()
            .insert(target.clone());
        Ok(())
    }

    async fn unban_user(&self, target: &AgentPubKeyB64) -> Result<(), DirectoryError> {
        let mut st = self.state.write().unwrap();
        if let Some(set) = st.bans.get_mut(&self.local) {
            set.remove(target);
        }
        Ok(())
    }

    async fn get_banned_users(
        &self,
        broadcaster: &AgentPubKeyB64,
    ) -> Result<Vec<AgentPubKeyB64>, DirectoryError> {
        let st = self.state.read().unwrap();
        Ok(st
            .bans
            .get(broadcaster)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default())
    }
}
