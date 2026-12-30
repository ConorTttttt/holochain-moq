//! Integrity zome for the standalone `moq_social` Durable Social DNA.
//!
//! Responsibilities:
//! - Append-only `ChannelProfile` entries and non-deletable `AgentToProfile` index links.
//! - Bidirectional follow relationships (`AgentToFollowing` authoritative, `ChannelToFollower` reverse index).
//! - Canonical category indexing (`CategoryToChannel` anchored on deterministic `ExternalHash`).
//! - Broadcaster-owned moderation policy (`ChannelToModerator`, `ChannelToBan`).
//!
//! Non-goals (enforced by omission):
//! - No media payloads, frames, or realtime transport state.
//! - No live chat messages, typing indicators, or presence heartbeats.
//! - No remote-signal receivers or unrestricted capability grants.

use hdi::prelude::*;
use sha2::{Digest, Sha256};

pub const MAX_DISPLAY_NAME_BYTES: usize = 64;
pub const MAX_BIO_BYTES: usize = 512;
pub const MAX_URL_BYTES: usize = 2048;
pub const MAX_CATEGORY_SLUG_BYTES: usize = 32;

/// Public durable channel profile. Entries are strictly append-only;
/// publishing a newer profile creates a new entry + `AgentToProfile` link.
#[hdk_entry_helper]
#[derive(Clone, PartialEq, Eq)]
pub struct ChannelProfile {
    pub display_name: String,
    #[serde(default)]
    pub bio: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

#[hdk_entry_types]
#[unit_enum(EntryTypesUnit)]
#[derive(Serialize, Deserialize, Clone)]
pub enum EntryTypes {
    ChannelProfile(ChannelProfile),
}

#[hdk_link_types]
pub enum LinkTypes {
    /// `AgentPubKey` (author) -> `ActionHash` (author's `ChannelProfile`). Append-only.
    AgentToProfile,
    /// `AgentPubKey` (follower/author) -> `AgentPubKey` (broadcaster). Authoritative follow edge.
    AgentToFollowing,
    /// `AgentPubKey` (broadcaster) -> `AgentPubKey` (follower/author). Reverse discovery index.
    ChannelToFollower,
    /// `AgentPubKey` (broadcaster/author) -> `AgentPubKey` (moderator).
    ChannelToModerator,
    /// `AgentPubKey` (broadcaster/author) -> `AgentPubKey` (banned agent).
    ChannelToBan,
    /// `ExternalHash(category_base_hash(slug))` -> `AgentPubKey` (broadcaster/author), tag = slug UTF-8 bytes.
    CategoryToChannel,
}

/// Canonical category slug: 1..=32 ASCII lowercase letters, digits, or internal hyphens.
pub fn is_valid_category_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= MAX_CATEGORY_SLUG_BYTES
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Deterministic `ExternalHash` anchor for a canonical category slug.
pub fn category_base_hash(slug: &str) -> ExternalHash {
    let mut hasher = Sha256::new();
    hasher.update(b"moq_social:category:");
    hasher.update(slug.as_bytes());
    let digest: [u8; 32] = hasher.finalize().into();
    ExternalHash::from_raw_32(digest.to_vec())
}

fn validate_profile(profile: &ChannelProfile) -> ValidateCallbackResult {
    let trimmed = profile.display_name.trim();
    if trimmed.is_empty() || profile.display_name.len() > MAX_DISPLAY_NAME_BYTES {
        return ValidateCallbackResult::Invalid(format!(
            "display_name must be non-empty and at most {MAX_DISPLAY_NAME_BYTES} bytes"
        ));
    }
    if profile.display_name.chars().any(char::is_control) {
        return ValidateCallbackResult::Invalid(
            "display_name must not contain control characters".into(),
        );
    }
    if profile.bio.len() > MAX_BIO_BYTES {
        return ValidateCallbackResult::Invalid(format!("bio exceeds {MAX_BIO_BYTES} bytes"));
    }
    if let Some(url) = &profile.avatar_url {
        if url.len() > MAX_URL_BYTES {
            return ValidateCallbackResult::Invalid(format!(
                "avatar_url exceeds {MAX_URL_BYTES} bytes"
            ));
        }
        if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return ValidateCallbackResult::Invalid(
                "avatar_url must not contain whitespace or control characters".into(),
            );
        }
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return ValidateCallbackResult::Invalid(
                "avatar_url must use http:// or https:// scheme".into(),
            );
        }
    }
    ValidateCallbackResult::Valid
}

#[hdk_extern]
pub fn genesis_self_check(_data: GenesisSelfCheckData) -> ExternResult<ValidateCallbackResult> {
    Ok(ValidateCallbackResult::Valid)
}

/// Agents may delete their own capability grants, which is how Holochain revokes a credential.
/// Nothing else can be deleted.
fn deletes_own_cap_grant(action: &TypedAction<DeleteData>) -> ExternResult<bool> {
    let deleted = must_get_action(action.deletes_address.clone())?;
    let deleted = deleted.action();
    Ok(deleted.author() == action.author()
        && deleted.entry_data() == Some((&action.deletes_entry_address, &EntryType::CapGrant)))
}

#[hdk_extern]
pub fn validate(op: Op) -> ExternResult<ValidateCallbackResult> {
    match op.flattened::<EntryTypes, LinkTypes>()? {
        FlatOp::CreateEntry(op_entry) => match op_entry {
            OpEntry::CreateEntry { app_entry, .. } => match app_entry {
                EntryTypes::ChannelProfile(profile) => Ok(validate_profile(&profile)),
            },
            OpEntry::UpdateEntry { .. } => Ok(ValidateCallbackResult::Invalid(
                "moq_social entries are append-only; publish a new version instead".into(),
            )),
            OpEntry::CreateAgent { .. } | OpEntry::UpdateAgent { .. } => {
                Ok(ValidateCallbackResult::Valid)
            }
            OpEntry::CreateCapClaim { .. } | OpEntry::UpdateCapClaim { .. } => {
                Ok(ValidateCallbackResult::Valid)
            }
            OpEntry::CreateCapGrant { entry, .. } | OpEntry::UpdateCapGrant { entry, .. } => {
                if matches!(entry.constraint, GrantConstraint::Unrestricted) {
                    return Ok(ValidateCallbackResult::Invalid(
                        "Unrestricted capability grants are not permitted in moq_social".into(),
                    ));
                }
                Ok(ValidateCallbackResult::Valid)
            }
        },
        FlatOp::Update(_) => Ok(ValidateCallbackResult::Invalid(
            "moq_social entries are append-only; publish a new version instead".into(),
        )),
        FlatOp::Delete(OpDelete { action }) => {
            if deletes_own_cap_grant(&action)? {
                Ok(ValidateCallbackResult::Valid)
            } else {
                Ok(ValidateCallbackResult::Invalid(
                    "moq_social entries are append-only and cannot be deleted".into(),
                ))
            }
        }
        FlatOp::Link(OpLink::CreateLink { link_type, action }) => {
            let author = action.author().clone();
            let author_hash: AnyLinkableHash = author.clone().into();
            let base_address = action.base_address.clone();
            let target_address = action.target_address.clone();
            match link_type {
                LinkTypes::AgentToProfile => {
                    if base_address != author_hash {
                        return Ok(ValidateCallbackResult::Invalid(
                            "AgentToProfile base must be the link author".into(),
                        ));
                    }
                    let Some(target_action_hash) = target_address.into_action_hash() else {
                        return Ok(ValidateCallbackResult::Invalid(
                            "AgentToProfile target must be an ActionHash".into(),
                        ));
                    };
                    let record = must_get_valid_record(target_action_hash)?;
                    if record.action().author() != &author {
                        return Ok(ValidateCallbackResult::Invalid(
                            "AgentToProfile target must be authored by the link author".into(),
                        ));
                    }
                    let declared_type = record.action().entry_type().and_then(|et| match et {
                        EntryType::App(app_et) => EntryTypesUnit::try_from(ScopedEntryDefIndex {
                            zome_index: app_et.zome_index,
                            zome_type: app_et.entry_index,
                        })
                        .ok(),
                        _ => None,
                    });
                    if declared_type != Some(EntryTypesUnit::ChannelProfile) {
                        return Ok(ValidateCallbackResult::Invalid(
                            "AgentToProfile target must declare EntryType::ChannelProfile".into(),
                        ));
                    }
                    let decoded: Option<ChannelProfile> =
                        record.entry().to_app_option().map_err(|e| wasm_error!(e))?;
                    let Some(profile) = decoded else {
                        return Ok(ValidateCallbackResult::Invalid(
                            "AgentToProfile target failed to decode as ChannelProfile".into(),
                        ));
                    };
                    Ok(validate_profile(&profile))
                }
                LinkTypes::AgentToFollowing => {
                    if base_address != author_hash {
                        return Ok(ValidateCallbackResult::Invalid(
                            "Cannot create AgentToFollowing links for another agent".into(),
                        ));
                    }
                    let Some(target_agent) = target_address.into_agent_pub_key() else {
                        return Ok(ValidateCallbackResult::Invalid(
                            "AgentToFollowing target must be an AgentPubKey".into(),
                        ));
                    };
                    if target_agent == author {
                        return Ok(ValidateCallbackResult::Invalid(
                            "Agents cannot follow themselves".into(),
                        ));
                    }
                    Ok(ValidateCallbackResult::Valid)
                }
                LinkTypes::ChannelToFollower => {
                    if target_address != author_hash {
                        return Ok(ValidateCallbackResult::Invalid(
                            "ChannelToFollower target must be the link author".into(),
                        ));
                    }
                    let Some(base_agent) = base_address.into_agent_pub_key() else {
                        return Ok(ValidateCallbackResult::Invalid(
                            "ChannelToFollower base must be a broadcaster AgentPubKey".into(),
                        ));
                    };
                    if base_agent == author {
                        return Ok(ValidateCallbackResult::Invalid(
                            "Agents cannot follow themselves".into(),
                        ));
                    }
                    Ok(ValidateCallbackResult::Valid)
                }
                LinkTypes::ChannelToModerator | LinkTypes::ChannelToBan => {
                    if base_address != author_hash {
                        return Ok(ValidateCallbackResult::Invalid(
                            "Only the channel broadcaster may manage moderators or bans".into(),
                        ));
                    }
                    let Some(target_agent) = target_address.into_agent_pub_key() else {
                        return Ok(ValidateCallbackResult::Invalid(
                            "Moderation target must be an AgentPubKey".into(),
                        ));
                    };
                    if target_agent == author {
                        return Ok(ValidateCallbackResult::Invalid(
                            "Broadcasters cannot moderate or ban themselves".into(),
                        ));
                    }
                    Ok(ValidateCallbackResult::Valid)
                }
                LinkTypes::CategoryToChannel => {
                    if target_address != author_hash {
                        return Ok(ValidateCallbackResult::Invalid(
                            "CategoryToChannel target must be the link author".into(),
                        ));
                    }
                    let Ok(slug) = std::str::from_utf8(action.tag.as_ref()) else {
                        return Ok(ValidateCallbackResult::Invalid(
                            "CategoryToChannel tag must be valid UTF-8".into(),
                        ));
                    };
                    if !is_valid_category_slug(slug) {
                        return Ok(ValidateCallbackResult::Invalid(
                            "Invalid canonical category slug".into(),
                        ));
                    }
                    let expected_base: AnyLinkableHash = category_base_hash(slug).into();
                    if base_address != expected_base {
                        return Ok(ValidateCallbackResult::Invalid(
                            "CategoryToChannel base hash does not match category slug".into(),
                        ));
                    }
                    Ok(ValidateCallbackResult::Valid)
                }
            }
        }
        FlatOp::Link(OpLink::DeleteLink {
            link_type, action, ..
        }) => {
            if matches!(link_type, LinkTypes::AgentToProfile) {
                return Ok(ValidateCallbackResult::Invalid(
                    "AgentToProfile links are append-only and cannot be deleted".into(),
                ));
            }
            let original = must_get_action(action.link_add_address.clone())?;
            if original.action().author() != action.author() {
                return Ok(ValidateCallbackResult::Invalid(
                    "Only the original link author may delete this link".into(),
                ));
            }
            Ok(ValidateCallbackResult::Valid)
        }
        FlatOp::CreateRecord(_) | FlatOp::AgentActivity(_) => Ok(ValidateCallbackResult::Valid),
    }
}
