//! Durable social-plane types shared between native Rust crates (`node`, `hdk-bridge`, `app-web`).
//!
//! Mirrors `dnas/moq_social/integrity` without introducing any Holochain or networking
//! dependencies into `crates/protocol`. Contains no media, chat, or presence payloads.

use serde::{Deserialize, Serialize};
use std::fmt;

use crate::AgentPubKeyB64;

pub const MAX_DISPLAY_NAME_BYTES: usize = 64;
pub const MAX_BIO_BYTES: usize = 512;
pub const MAX_URL_BYTES: usize = 2048;
pub const MAX_CATEGORY_SLUG_BYTES: usize = 32;

/// Public durable channel profile stored in `moq_social`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelProfile {
    pub display_name: String,
    #[serde(default)]
    pub bio: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

/// Resolved channel profile with author identity and optional Holochain action metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelProfileRecord {
    pub agent: AgentPubKeyB64,
    pub display_name: String,
    pub bio: String,
    pub avatar_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp_us: Option<i64>,
}

/// Deduplicated follow relationships for an agent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SocialFollowLists {
    pub following: Vec<AgentPubKeyB64>,
    pub followers: Vec<AgentPubKeyB64>,
}

/// Deduplicated broadcaster-owned moderation lists.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SocialModerationLists {
    pub moderators: Vec<AgentPubKeyB64>,
    pub banned: Vec<AgentPubKeyB64>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SocialValidationError {
    InvalidDisplayName,
    DisplayNameControlChars,
    BioTooLong,
    AvatarUrlTooLong,
    AvatarUrlInvalidChars,
    AvatarUrlInvalidScheme,
    InvalidCategorySlug,
    SelfTargetNotAllowed,
}

impl fmt::Display for SocialValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDisplayName => write!(
                f,
                "display_name must be non-empty and at most {MAX_DISPLAY_NAME_BYTES} bytes"
            ),
            Self::DisplayNameControlChars => {
                write!(f, "display_name must not contain control characters")
            }
            Self::BioTooLong => write!(f, "bio exceeds {MAX_BIO_BYTES} bytes"),
            Self::AvatarUrlTooLong => write!(f, "avatar_url exceeds {MAX_URL_BYTES} bytes"),
            Self::AvatarUrlInvalidChars => write!(
                f,
                "avatar_url must not contain whitespace or control characters"
            ),
            Self::AvatarUrlInvalidScheme => {
                write!(f, "avatar_url must use http:// or https:// scheme")
            }
            Self::InvalidCategorySlug => write!(f, "invalid canonical category slug"),
            Self::SelfTargetNotAllowed => write!(f, "agents cannot target themselves"),
        }
    }
}

impl std::error::Error for SocialValidationError {}

impl ChannelProfile {
    pub fn validate(&self) -> Result<(), SocialValidationError> {
        if self.display_name.trim().is_empty() || self.display_name.len() > MAX_DISPLAY_NAME_BYTES {
            return Err(SocialValidationError::InvalidDisplayName);
        }
        if self.display_name.chars().any(char::is_control) {
            return Err(SocialValidationError::DisplayNameControlChars);
        }
        if self.bio.len() > MAX_BIO_BYTES {
            return Err(SocialValidationError::BioTooLong);
        }
        if let Some(url) = &self.avatar_url {
            if url.len() > MAX_URL_BYTES {
                return Err(SocialValidationError::AvatarUrlTooLong);
            }
            if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
                return Err(SocialValidationError::AvatarUrlInvalidChars);
            }
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return Err(SocialValidationError::AvatarUrlInvalidScheme);
            }
        }
        Ok(())
    }
}

pub fn is_valid_category_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= MAX_CATEGORY_SLUG_BYTES
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn normalize_category_slug(raw: &str) -> Result<String, SocialValidationError> {
    let clean = raw.trim().to_lowercase();
    if !is_valid_category_slug(&clean) {
        return Err(SocialValidationError::InvalidCategorySlug);
    }
    Ok(clean)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_validation_matches_dna_rules() {
        let ok = ChannelProfile {
            display_name: "Alice".into(),
            bio: "Rust streamer".into(),
            avatar_url: Some("https://example.com/a.png".into()),
        };
        assert_eq!(ok.validate(), Ok(()));

        let bad_scheme = ChannelProfile {
            display_name: "Alice".into(),
            bio: "".into(),
            avatar_url: Some("javascript:alert(1)".into()),
        };
        assert_eq!(
            bad_scheme.validate(),
            Err(SocialValidationError::AvatarUrlInvalidScheme)
        );

        let empty_name = ChannelProfile {
            display_name: "   ".into(),
            bio: "".into(),
            avatar_url: None,
        };
        assert_eq!(
            empty_name.validate(),
            Err(SocialValidationError::InvalidDisplayName)
        );
    }

    #[test]
    fn category_slug_normalization() {
        assert_eq!(normalize_category_slug("  Rust-Dev "), Ok("rust-dev".into()));
        assert_eq!(
            normalize_category_slug("-bad"),
            Err(SocialValidationError::InvalidCategorySlug)
        );
        assert_eq!(
            normalize_category_slug("has space"),
            Err(SocialValidationError::InvalidCategorySlug)
        );
    }
}
