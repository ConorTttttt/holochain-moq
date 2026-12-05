//! Compile-time build revision metadata for the running `holochain-moq-app-web` binary.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BuildInfoView {
    pub git_sha: &'static str,
    pub git_short_sha: &'static str,
    pub version: &'static str,
    pub profile: &'static str,
    pub target: &'static str,
    pub os: &'static str,
    pub arch: &'static str,
    pub features: Vec<&'static str>,
    pub dirty: Option<bool>,
}

pub fn build_info() -> BuildInfoView {
    let raw_features = option_env!("MOQ_FEATURES").unwrap_or("");
    let features = raw_features
        .split(',')
        .filter(|s| !s.is_empty())
        .collect();
    let dirty = match option_env!("MOQ_GIT_DIRTY") {
        Some("true") => Some(true),
        Some("false") => Some(false),
        _ => None,
    };
    BuildInfoView {
        git_sha: option_env!("MOQ_GIT_SHA").unwrap_or("unknown"),
        git_short_sha: option_env!("MOQ_GIT_SHORT_SHA").unwrap_or("unknown"),
        version: env!("CARGO_PKG_VERSION"),
        profile: option_env!("MOQ_BUILD_PROFILE").unwrap_or("unknown"),
        target: option_env!("MOQ_TARGET_TRIPLE").unwrap_or("unknown"),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        features,
        dirty,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_info_exposes_version_profile_and_platform() {
        let info = build_info();
        assert!(!info.version.is_empty());
        assert!(!info.os.is_empty());
        assert!(!info.arch.is_empty());
        assert_ne!(info.profile, "unknown");
        assert_ne!(info.target, "unknown");
        assert_ne!(info.git_sha, "unknown");
    }
}
