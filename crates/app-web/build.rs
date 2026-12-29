//! Compile-time build revision metadata for `holochain-moq-app-web`.
//!
//! Captures git SHA, short SHA, dirty status, build profile, target triple, and enabled
//! Cargo features at compile time so the running binary can always identify itself even
//! if the repository checkout later changes. Handles both standard `.git/` directories
//! and linked Git worktrees (where `.git` is a file containing `gitdir: ...`).

use std::path::{Path, PathBuf};
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?;
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn resolve_git_dir(repo_root: &Path) -> Option<PathBuf> {
    let dot_git = repo_root.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let rest = text.trim().strip_prefix("gitdir:")?.trim();
    let p = PathBuf::from(rest);
    Some(if p.is_absolute() {
        p
    } else {
        repo_root.join(p)
    })
}

fn emit_git_rerun_hints() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    // Workspace root is two levels up from `crates/app-web`.
    let Some(repo_root) = manifest_dir.parent().and_then(Path::parent) else {
        return;
    };
    let Some(git_dir) = resolve_git_dir(repo_root) else {
        return;
    };
    let head = git_dir.join("HEAD");
    if head.exists() {
        println!("cargo:rerun-if-changed={}", head.display());
        if let Ok(head_text) = std::fs::read_to_string(&head) {
            if let Some(ref_path) = head_text.trim().strip_prefix("ref:") {
                let ref_file = git_dir.join(ref_path.trim());
                if ref_file.exists() {
                    println!("cargo:rerun-if-changed={}", ref_file.display());
                }
            }
        }
    }
    let index = git_dir.join("index");
    if index.exists() {
        println!("cargo:rerun-if-changed={}", index.display());
    }
}

fn main() {
    emit_git_rerun_hints();

    let git_sha = git(&["rev-parse", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let git_short_sha = git(&["rev-parse", "--short=12", "HEAD"]).unwrap_or_else(|| {
        if git_sha.len() >= 12 {
            git_sha[..12].to_string()
        } else {
            git_sha.clone()
        }
    });
    let git_dirty = match Command::new("git").args(["status", "--porcelain"]).output() {
        Ok(out) if out.status.success() => {
            if out.stdout.is_empty() {
                "false"
            } else {
                "true"
            }
        }
        _ => "unknown",
    };

    let profile = std::env::var("PROFILE").unwrap_or_else(|_| "unknown".into());
    let target = std::env::var("TARGET").unwrap_or_else(|_| "unknown".into());

    let mut features: Vec<String> = std::env::vars()
        .filter_map(|(k, _)| {
            k.strip_prefix("CARGO_FEATURE_")
                .map(|f| f.to_ascii_lowercase().replace('_', "-"))
        })
        .collect();
    features.sort();

    println!("cargo:rustc-env=MOQ_GIT_SHA={git_sha}");
    println!("cargo:rustc-env=MOQ_GIT_SHORT_SHA={git_short_sha}");
    println!("cargo:rustc-env=MOQ_GIT_DIRTY={git_dirty}");
    println!("cargo:rustc-env=MOQ_BUILD_PROFILE={profile}");
    println!("cargo:rustc-env=MOQ_TARGET_TRIPLE={target}");
    println!("cargo:rustc-env=MOQ_FEATURES={}", features.join(","));
}
