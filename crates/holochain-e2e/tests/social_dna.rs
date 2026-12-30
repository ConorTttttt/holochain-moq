//! Real-conductor Sweettest acceptance suite for the standalone `moq_social` DNA.
//!
//! Covers:
//! 1. Baseline `moq_directory` DNA hash preservation and production bundle hygiene.
//! 2. Honest path across independent conductors (profiles, latest resolution, follows/unfollows,
//!    idempotence, categories, moderators, bans).
//! 3. Adversarial validation tests via the test-only `moq_social_adversarial_coordinator`
//!    (forged links, invalid profile data, update/delete rejection, append-only `AgentToProfile`
//!    deletion rejection, reverse-only follower exclusion, invalid/forged category links,
//!    unauthorized moderation/ban links, unauthorized link deletion, unrestricted cap grant).
//! 4. Persistence across conductor restart.

#[allow(dead_code)]
#[path = "common/conductors.rs"]
mod conductors;

use conductors::standard_conductors;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use holo_hash::{ActionHash, AgentPubKey, AnyLinkableHash, ExternalHash};
use holochain::prelude::*;
use holochain::sweettest::*;
use sha2::{Digest, Sha256};

/// Exact baseline DNA hash captured from `dna/workdir/moq_directory.dna` at commit
/// `fba4ccf0e11b9840d1f0fa6636d5450fe56fb1e5`.
const BASELINE_DIRECTORY_DNA_HASH: &str = "uhC0kGcz8Qkz4EG5iWZAHimDo1GBpSZm6F5KTJ2oSPCNkOKPCOKs1";

const COORD_ZOME: &str = "moq_social_coordinator";
const ADV_ZOME: &str = "moq_social_adversarial_coordinator";

#[derive(Serialize, Deserialize, SerializedBytes, Debug, Clone, PartialEq, Eq)]
struct ChannelProfile {
    display_name: String,
    #[serde(default)]
    bio: String,
    #[serde(default)]
    avatar_url: Option<String>,
}

#[derive(Serialize, Deserialize, Debug)]
struct RawCreateLinkInput {
    base: AnyLinkableHash,
    target: AnyLinkableHash,
    link_type: String,
    tag: Vec<u8>,
}

#[derive(Serialize, Deserialize, Debug)]
struct RawUpdateProfileInput {
    original_action_hash: ActionHash,
    profile: ChannelProfile,
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn social_dna_path() -> PathBuf {
    repo_root().join("dnas/moq_social/workdir/moq_social.dna")
}

fn directory_dna_path() -> PathBuf {
    repo_root().join("dna/workdir/moq_directory.dna")
}

fn category_base_hash(slug: &str) -> ExternalHash {
    let mut hasher = Sha256::new();
    hasher.update(b"moq_social:category:");
    hasher.update(slug.as_bytes());
    let digest: [u8; 32] = hasher.finalize().into();
    ExternalHash::from_raw_32(digest.to_vec())
}

/// Build the zomes of a DNA workspace, including test-only ones. Returns the wasm directory.
fn build_zomes(workspace: &str) -> PathBuf {
    let dir = repo_root().join(workspace);
    let status = Command::new(env!("CARGO"))
        .args([
            "build",
            "--locked",
            "--release",
            "--target",
            "wasm32-unknown-unknown",
        ])
        .current_dir(&dir)
        .env_remove("RUSTFLAGS")
        .status()
        .expect("run cargo build for a DNA workspace");
    assert!(status.success(), "building the zomes of {workspace} failed");
    dir.join("target/wasm32-unknown-unknown/release")
        .canonicalize()
        .expect("canonicalize release target dir")
}

/// Pack a temporary test DNA from an integrity zome and its coordinators, each given as its name
/// and wasm path. The bundle lives strictly in the returned temp directory and is never placed in
/// a `workdir/`.
fn pack_test_dna(
    name: &str,
    integrity: (&str, PathBuf),
    coordinators: &[(&str, PathBuf)],
) -> (PathBuf, PathBuf) {
    let tmp_dir = std::env::temp_dir().join(format!(
        "{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&tmp_dir).expect("create temp dir for the test DNA");

    let mut manifest = format!(
        r#"---
manifest_version: "0"
name: {name}
integrity:
  network_seed: ~
  properties: ~
  zomes:
    - name: {}
      path: {}
coordinator:
  zomes:
"#,
        integrity.0,
        integrity.1.display(),
    );
    for (coordinator, wasm) in coordinators {
        manifest.push_str(&format!(
            r#"    - name: {coordinator}
      path: {}
      dependencies:
        - name: {}
"#,
            wasm.display(),
            integrity.0,
        ));
    }
    std::fs::write(tmp_dir.join("dna.yaml"), manifest).expect("write the test dna.yaml");

    let status = Command::new("hc")
        .args(["dna", "pack", "."])
        .current_dir(&tmp_dir)
        .status()
        .expect("run hc dna pack for the test DNA");
    assert!(status.success(), "packing the test DNA failed");

    let dna_path = tmp_dir.join(format!("{name}.dna"));
    assert!(dna_path.exists(), "test DNA file missing");
    (tmp_dir, dna_path)
}

/// `moq_social_integrity` + `moq_social_coordinator` + the test-only
/// `moq_social_adversarial_coordinator`.
fn build_adversarial_test_dna() -> (PathBuf, PathBuf) {
    let wasm = build_zomes("dnas/moq_social");
    pack_test_dna(
        "moq_social_adversarial_test",
        (
            "moq_social_integrity",
            wasm.join("moq_social_integrity.wasm"),
        ),
        &[
            (COORD_ZOME, wasm.join("moq_social_coordinator.wasm")),
            (
                ADV_ZOME,
                wasm.join("moq_social_adversarial_coordinator.wasm"),
            ),
        ],
    )
}

/// The directory zomes + the adversarial coordinator, whose `raw_delete_entry` works in any DNA.
fn build_adversarial_directory_dna() -> (PathBuf, PathBuf) {
    let wasm = build_zomes("dna");
    let social_wasm = build_zomes("dnas/moq_social");
    pack_test_dna(
        "moq_directory_adversarial_test",
        (
            "moq_directory_integrity",
            wasm.join("moq_directory_integrity.wasm"),
        ),
        &[
            ("moq_directory", wasm.join("moq_directory.wasm")),
            (
                ADV_ZOME,
                social_wasm.join("moq_social_adversarial_coordinator.wasm"),
            ),
        ],
    )
}

fn assert_validation_rejected<T: std::fmt::Debug, E: std::fmt::Debug>(
    res: Result<T, E>,
    expected_substring: &str,
) {
    let err = res.expect_err(&format!(
        "expected validation rejection containing {expected_substring:?}, but call succeeded"
    ));
    let msg = format!("{err:?}");
    assert!(
        msg.contains(expected_substring),
        "expected error containing {expected_substring:?}, got: {msg}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn directory_dna_hash_is_preserved_and_production_social_bundle_is_clean() {
    let dir_dna = SweetDnaFile::from_bundle(&directory_dna_path())
        .await
        .expect("moq_directory.dna should exist");
    let social_dna = SweetDnaFile::from_bundle(&social_dna_path())
        .await
        .expect("pack dnas/moq_social/workdir/moq_social.dna first");

    // Verify exact baseline directory DNA hash preservation (not merely inequality).
    assert_eq!(
        dir_dna.dna_hash().to_string(),
        BASELINE_DIRECTORY_DNA_HASH,
        "moq_directory DNA hash must remain identical to the captured baseline"
    );
    assert_ne!(
        dir_dna.dna_hash(),
        social_dna.dna_hash(),
        "moq_social must be an independent DNA"
    );

    // Verify production social bundle contains ONLY integrity + production coordinator
    // (no adversarial coordinator, no chat/remote-signal zome).
    let integrity_names: Vec<String> = social_dna
        .dna_def()
        .integrity_zomes
        .iter()
        .map(|(n, _)| n.to_string())
        .collect();
    let coord_names: Vec<String> = social_dna
        .dna_def()
        .coordinator_zomes
        .iter()
        .map(|(n, _)| n.to_string())
        .collect();
    assert_eq!(integrity_names, vec!["moq_social_integrity".to_string()]);
    assert_eq!(coord_names, vec!["moq_social_coordinator".to_string()]);
}

#[tokio::test(flavor = "multi_thread")]
async fn social_dna_honest_profiles_follows_categories_moderation_and_idempotence() {
    let social_dna = SweetDnaFile::from_bundle(&social_dna_path())
        .await
        .expect("pack dnas/moq_social/workdir/moq_social.dna first");
    let mut conductors = standard_conductors(2).await;
    let apps = conductors
        .setup_app("moq-social-test", &[social_dna])
        .await
        .unwrap();
    let cells: Vec<SweetCell> = apps
        .into_inner()
        .into_iter()
        .map(|app| app.into_cells().into_iter().next().unwrap())
        .collect();
    conductors.exchange_peer_info().await;

    let alice_key = cells[0].agent_pubkey().clone();
    let bob_key = cells[1].agent_pubkey().clone();

    // 1. Append-only profile publication & deterministic latest resolution
    let _: ActionHash = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "publish_profile",
            ChannelProfile {
                display_name: "Alice v1".into(),
                bio: "First bio".into(),
                avatar_url: Some("https://example.com/v1.png".into()),
            },
        )
        .await;
    let _: ActionHash = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "publish_profile",
            ChannelProfile {
                display_name: "Alice v2".into(),
                bio: "Updated bio".into(),
                avatar_url: Some("https://example.com/v2.png".into()),
            },
        )
        .await;
    await_consistency_s(60, cells.iter()).await.unwrap();

    let latest: Option<Record> = conductors[1]
        .call(
            &cells[1].zome(COORD_ZOME),
            "get_latest_profile",
            alice_key.clone(),
        )
        .await;
    let decoded: ChannelProfile = latest
        .expect("profile should exist")
        .entry()
        .to_app_option()
        .unwrap()
        .unwrap();
    assert_eq!(decoded.display_name, "Alice v2");
    assert_eq!(decoded.bio, "Updated bio");

    // 2. Follow / repeated follow idempotence / unfollow / repeated unfollow
    let _: () = conductors[1]
        .call(
            &cells[1].zome(COORD_ZOME),
            "follow_channel",
            alice_key.clone(),
        )
        .await;
    let _: () = conductors[1]
        .call(
            &cells[1].zome(COORD_ZOME),
            "follow_channel",
            alice_key.clone(),
        )
        .await;
    await_consistency_s(60, cells.iter()).await.unwrap();

    let following: Vec<AgentPubKey> = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "get_following",
            bob_key.clone(),
        )
        .await;
    let followers: Vec<AgentPubKey> = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "get_followers",
            alice_key.clone(),
        )
        .await;
    assert_eq!(following, vec![alice_key.clone()]);
    assert_eq!(followers, vec![bob_key.clone()]);

    let _: () = conductors[1]
        .call(
            &cells[1].zome(COORD_ZOME),
            "unfollow_channel",
            alice_key.clone(),
        )
        .await;
    let _: () = conductors[1]
        .call(
            &cells[1].zome(COORD_ZOME),
            "unfollow_channel",
            alice_key.clone(),
        )
        .await;
    await_consistency_s(60, cells.iter()).await.unwrap();

    let followers_after: Vec<AgentPubKey> = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "get_followers",
            alice_key.clone(),
        )
        .await;
    let following_after: Vec<AgentPubKey> = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "get_following",
            bob_key.clone(),
        )
        .await;
    assert!(followers_after.is_empty());
    assert!(following_after.is_empty());

    // 3. Category set / repeat / read / remove
    let _: () = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "set_channel_category",
            "rust-dev".to_string(),
        )
        .await;
    let _: () = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "set_channel_category",
            "RUST-DEV".to_string(),
        )
        .await;
    await_consistency_s(60, cells.iter()).await.unwrap();

    let channels: Vec<AgentPubKey> = conductors[1]
        .call(
            &cells[1].zome(COORD_ZOME),
            "get_channels_by_category",
            "rust-dev".to_string(),
        )
        .await;
    assert_eq!(channels, vec![alice_key.clone()]);

    let _: () = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "remove_channel_category",
            "rust-dev".to_string(),
        )
        .await;
    await_consistency_s(60, cells.iter()).await.unwrap();

    let channels_after: Vec<AgentPubKey> = conductors[1]
        .call(
            &cells[1].zome(COORD_ZOME),
            "get_channels_by_category",
            "rust-dev".to_string(),
        )
        .await;
    assert!(channels_after.is_empty());

    // 4. Moderator assign/revoke & durable ban/unban (including repeats)
    let _: () = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "assign_moderator",
            bob_key.clone(),
        )
        .await;
    let _: () = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "assign_moderator",
            bob_key.clone(),
        )
        .await;
    let _: () = conductors[0]
        .call(&cells[0].zome(COORD_ZOME), "ban_user", bob_key.clone())
        .await;
    let _: () = conductors[0]
        .call(&cells[0].zome(COORD_ZOME), "ban_user", bob_key.clone())
        .await;
    await_consistency_s(60, cells.iter()).await.unwrap();

    let mods: Vec<AgentPubKey> = conductors[1]
        .call(
            &cells[1].zome(COORD_ZOME),
            "get_moderators",
            alice_key.clone(),
        )
        .await;
    let bans: Vec<AgentPubKey> = conductors[1]
        .call(
            &cells[1].zome(COORD_ZOME),
            "get_banned_users",
            alice_key.clone(),
        )
        .await;
    assert_eq!(mods, vec![bob_key.clone()]);
    assert_eq!(bans, vec![bob_key.clone()]);

    let _: () = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "revoke_moderator",
            bob_key.clone(),
        )
        .await;
    let _: () = conductors[0]
        .call(&cells[0].zome(COORD_ZOME), "unban_user", bob_key.clone())
        .await;
    await_consistency_s(60, cells.iter()).await.unwrap();

    let mods_after: Vec<AgentPubKey> = conductors[1]
        .call(
            &cells[1].zome(COORD_ZOME),
            "get_moderators",
            alice_key.clone(),
        )
        .await;
    let bans_after: Vec<AgentPubKey> = conductors[1]
        .call(
            &cells[1].zome(COORD_ZOME),
            "get_banned_users",
            alice_key.clone(),
        )
        .await;
    assert!(mods_after.is_empty());
    assert!(bans_after.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn social_dna_adversarial_validation_rejects_forged_and_invalid_operations() {
    let (tmp_dir, adv_dna_path) = build_adversarial_test_dna();
    let adv_dna = SweetDnaFile::from_bundle(&adv_dna_path).await.unwrap();

    let mut conductors = standard_conductors(2).await;
    let apps = conductors
        .setup_app("moq-social-adv", &[adv_dna])
        .await
        .unwrap();
    let cells: Vec<SweetCell> = apps
        .into_inner()
        .into_iter()
        .map(|app| app.into_cells().into_iter().next().unwrap())
        .collect();
    conductors.exchange_peer_info().await;

    let alice_key = cells[0].agent_pubkey().clone();
    let bob_key = cells[1].agent_pubkey().clone();

    // --- Invalid profile data rejected ---
    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(
            &cells[0].zome(ADV_ZOME),
            "raw_create_profile",
            ChannelProfile {
                display_name: "   ".into(),
                bio: "".into(),
                avatar_url: None,
            },
        )
        .await;
    assert_validation_rejected(res, "display_name must be non-empty");

    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(
            &cells[0].zome(ADV_ZOME),
            "raw_create_profile",
            ChannelProfile {
                display_name: "A".repeat(65),
                bio: "".into(),
                avatar_url: None,
            },
        )
        .await;
    assert_validation_rejected(res, "display_name must be non-empty");

    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(
            &cells[0].zome(ADV_ZOME),
            "raw_create_profile",
            ChannelProfile {
                display_name: "Alice".into(),
                bio: "x".repeat(513),
                avatar_url: None,
            },
        )
        .await;
    assert_validation_rejected(res, "bio exceeds");

    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(
            &cells[0].zome(ADV_ZOME),
            "raw_create_profile",
            ChannelProfile {
                display_name: "Alice".into(),
                bio: "ok".into(),
                avatar_url: Some("javascript:alert(1)".into()),
            },
        )
        .await;
    assert_validation_rejected(res, "avatar_url must use http:// or https:// scheme");

    // --- Valid profile committed by Alice; update and delete rejected ---
    let alice_profile_hash: ActionHash = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "publish_profile",
            ChannelProfile {
                display_name: "Alice".into(),
                bio: "Valid bio".into(),
                avatar_url: Some("https://example.com/a.png".into()),
            },
        )
        .await;
    await_consistency_s(60, cells.iter()).await.unwrap();

    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(
            &cells[0].zome(ADV_ZOME),
            "raw_update_profile",
            RawUpdateProfileInput {
                original_action_hash: alice_profile_hash.clone(),
                profile: ChannelProfile {
                    display_name: "Alice Edited".into(),
                    bio: "Nope".into(),
                    avatar_url: None,
                },
            },
        )
        .await;
    assert_validation_rejected(res, "append-only");

    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(
            &cells[0].zome(ADV_ZOME),
            "raw_delete_entry",
            alice_profile_hash.clone(),
        )
        .await;
    assert_validation_rejected(res, "cannot be deleted");

    // --- Forged AgentToProfile links rejected (wrong base, foreign target, non-ActionHash) ---
    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(
            &cells[0].zome(ADV_ZOME),
            "raw_create_link",
            RawCreateLinkInput {
                base: bob_key.clone().into(),
                target: alice_profile_hash.clone().into(),
                link_type: "AgentToProfile".into(),
                tag: vec![],
            },
        )
        .await;
    assert_validation_rejected(res, "AgentToProfile base must be the link author");

    let res: Result<ActionHash, _> = conductors[1]
        .call_fallible(
            &cells[1].zome(ADV_ZOME),
            "raw_create_link",
            RawCreateLinkInput {
                base: bob_key.clone().into(),
                target: alice_profile_hash.clone().into(),
                link_type: "AgentToProfile".into(),
                tag: vec![],
            },
        )
        .await;
    assert_validation_rejected(res, "AgentToProfile target must be authored by the link author");

    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(
            &cells[0].zome(ADV_ZOME),
            "raw_create_link",
            RawCreateLinkInput {
                base: alice_key.clone().into(),
                target: bob_key.clone().into(),
                link_type: "AgentToProfile".into(),
                tag: vec![],
            },
        )
        .await;
    assert_validation_rejected(res, "AgentToProfile target must be an ActionHash");

    // --- Append-only AgentToProfile link cannot be deleted ---
    let profile_links: Vec<Link> = conductors[0]
        .call(
            &cells[0].zome(ADV_ZOME),
            "raw_get_links",
            (AnyLinkableHash::from(alice_key.clone()), "AgentToProfile".to_string()),
        )
        .await;
    assert!(!profile_links.is_empty());
    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(
            &cells[0].zome(ADV_ZOME),
            "raw_delete_link",
            profile_links[0].create_link_hash.clone(),
        )
        .await;
    assert_validation_rejected(res, "AgentToProfile links are append-only and cannot be deleted");

    // --- Forged follow & self-follow rejected ---
    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(
            &cells[0].zome(ADV_ZOME),
            "raw_create_link",
            RawCreateLinkInput {
                base: alice_key.clone().into(),
                target: alice_key.clone().into(),
                link_type: "AgentToFollowing".into(),
                tag: vec![],
            },
        )
        .await;
    assert_validation_rejected(res, "Agents cannot follow themselves");

    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(
            &cells[0].zome(ADV_ZOME),
            "raw_create_link",
            RawCreateLinkInput {
                base: bob_key.clone().into(),
                target: alice_key.clone().into(),
                link_type: "AgentToFollowing".into(),
                tag: vec![],
            },
        )
        .await;
    assert_validation_rejected(res, "Cannot create AgentToFollowing links for another agent");

    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(
            &cells[0].zome(ADV_ZOME),
            "raw_create_link",
            RawCreateLinkInput {
                base: alice_key.clone().into(),
                target: bob_key.clone().into(),
                link_type: "ChannelToFollower".into(),
                tag: vec![],
            },
        )
        .await;
    assert_validation_rejected(res, "ChannelToFollower target must be the link author");

    // --- Reverse-only ChannelToFollower (without authoritative AgentToFollowing) excluded from get_followers ---
    let reverse_only_hash: ActionHash = conductors[1]
        .call(
            &cells[1].zome(ADV_ZOME),
            "raw_create_link",
            RawCreateLinkInput {
                base: alice_key.clone().into(),
                target: bob_key.clone().into(),
                link_type: "ChannelToFollower".into(),
                tag: vec![],
            },
        )
        .await;
    await_consistency_s(60, cells.iter()).await.unwrap();
    let followers: Vec<AgentPubKey> = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "get_followers",
            alice_key.clone(),
        )
        .await;
    assert!(
        followers.is_empty(),
        "reverse-only ChannelToFollower without authoritative AgentToFollowing must be excluded"
    );

    // --- Unauthorized link deletion rejected (Alice cannot delete Bob's reverse link) ---
    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(
            &cells[0].zome(ADV_ZOME),
            "raw_delete_link",
            reverse_only_hash.clone(),
        )
        .await;
    assert_validation_rejected(res, "Only the original link author may delete this link");

    // --- Intentionally duplicated valid follow links are deduplicated on read ---
    let _: ActionHash = conductors[1]
        .call(
            &cells[1].zome(ADV_ZOME),
            "raw_create_link",
            RawCreateLinkInput {
                base: bob_key.clone().into(),
                target: alice_key.clone().into(),
                link_type: "AgentToFollowing".into(),
                tag: vec![],
            },
        )
        .await;
    let _: ActionHash = conductors[1]
        .call(
            &cells[1].zome(ADV_ZOME),
            "raw_create_link",
            RawCreateLinkInput {
                base: bob_key.clone().into(),
                target: alice_key.clone().into(),
                link_type: "AgentToFollowing".into(),
                tag: vec![],
            },
        )
        .await;
    await_consistency_s(60, cells.iter()).await.unwrap();
    let deduped_following: Vec<AgentPubKey> = conductors[0]
        .call(&cells[0].zome(COORD_ZOME), "get_following", bob_key.clone())
        .await;
    let deduped_followers: Vec<AgentPubKey> = conductors[0]
        .call(&cells[0].zome(COORD_ZOME), "get_followers", alice_key.clone())
        .await;
    assert_eq!(deduped_following, vec![alice_key.clone()]);
    assert_eq!(deduped_followers, vec![bob_key.clone()]);

    // --- Invalid and forged CategoryToChannel links rejected ---
    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(
            &cells[0].zome(ADV_ZOME),
            "raw_create_link",
            RawCreateLinkInput {
                base: category_base_hash("rust-dev").into(),
                target: alice_key.clone().into(),
                link_type: "CategoryToChannel".into(),
                tag: b"Bad Slug!".to_vec(),
            },
        )
        .await;
    assert_validation_rejected(res, "Invalid canonical category slug");

    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(
            &cells[0].zome(ADV_ZOME),
            "raw_create_link",
            RawCreateLinkInput {
                base: category_base_hash("other-cat").into(),
                target: alice_key.clone().into(),
                link_type: "CategoryToChannel".into(),
                tag: b"rust-dev".to_vec(),
            },
        )
        .await;
    assert_validation_rejected(res, "CategoryToChannel base hash does not match category slug");

    let res: Result<ActionHash, _> = conductors[1]
        .call_fallible(
            &cells[1].zome(ADV_ZOME),
            "raw_create_link",
            RawCreateLinkInput {
                base: category_base_hash("rust-dev").into(),
                target: alice_key.clone().into(),
                link_type: "CategoryToChannel".into(),
                tag: b"rust-dev".to_vec(),
            },
        )
        .await;
    assert_validation_rejected(res, "CategoryToChannel target must be the link author");

    // --- Unauthorized moderator & ban links + self-targeting rejected ---
    let res: Result<ActionHash, _> = conductors[1]
        .call_fallible(
            &cells[1].zome(ADV_ZOME),
            "raw_create_link",
            RawCreateLinkInput {
                base: alice_key.clone().into(),
                target: bob_key.clone().into(),
                link_type: "ChannelToModerator".into(),
                tag: vec![],
            },
        )
        .await;
    assert_validation_rejected(res, "Only the channel broadcaster may manage moderators or bans");

    let res: Result<ActionHash, _> = conductors[1]
        .call_fallible(
            &cells[1].zome(ADV_ZOME),
            "raw_create_link",
            RawCreateLinkInput {
                base: alice_key.clone().into(),
                target: bob_key.clone().into(),
                link_type: "ChannelToBan".into(),
                tag: vec![],
            },
        )
        .await;
    assert_validation_rejected(res, "Only the channel broadcaster may manage moderators or bans");

    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(
            &cells[0].zome(ADV_ZOME),
            "raw_create_link",
            RawCreateLinkInput {
                base: alice_key.clone().into(),
                target: alice_key.clone().into(),
                link_type: "ChannelToBan".into(),
                tag: vec![],
            },
        )
        .await;
    assert_validation_rejected(res, "Broadcasters cannot moderate or ban themselves");

    // --- Unrestricted capability grant rejected ---
    let res: Result<ActionHash, _> = conductors[0]
        .call_fallible(&cells[0].zome(ADV_ZOME), "raw_create_unrestricted_cap_grant", ())
        .await;
    assert_validation_rejected(res, "Unrestricted capability grants are not permitted");

    let _ = std::fs::remove_dir_all(tmp_dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn social_dna_persists_across_conductor_restart() {
    let social_dna = SweetDnaFile::from_bundle(&social_dna_path())
        .await
        .expect("pack dnas/moq_social/workdir/moq_social.dna first");

    let mut conductors = standard_conductors(2).await;
    let apps = conductors
        .setup_app("moq-social-restart", &[social_dna])
        .await
        .unwrap();
    let cells: Vec<SweetCell> = apps
        .into_inner()
        .into_iter()
        .map(|app| app.into_cells().into_iter().next().unwrap())
        .collect();
    conductors.exchange_peer_info().await;

    let alice_key = cells[0].agent_pubkey().clone();
    let bob_key = cells[1].agent_pubkey().clone();

    let _: ActionHash = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "publish_profile",
            ChannelProfile {
                display_name: "Persistent Alice".into(),
                bio: "Survives restarts".into(),
                avatar_url: Some("https://example.com/persist.png".into()),
            },
        )
        .await;
    let _: () = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "set_channel_category",
            "systems-rust".to_string(),
        )
        .await;
    let _: () = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "assign_moderator",
            bob_key.clone(),
        )
        .await;
    let _: () = conductors[1]
        .call(
            &cells[1].zome(COORD_ZOME),
            "follow_channel",
            alice_key.clone(),
        )
        .await;
    await_consistency_s(60, cells.iter()).await.unwrap();

    // Shutdown and restart conductor 0, then verify all durable social data is still readable.
    conductors[0].shutdown().await;
    conductors[0].startup().await;

    // The conductor accepts calls before Iroh advertises the restarted agent.
    // Exchange its fresh peer record before querying persisted links over the DHT.
    let space = conductors[0]
        .holochain_p2p()
        .test_kitsune()
        .space(cells[0].dna_hash().to_k2_space(), None)
        .await
        .expect("social DNA networking space after restart");
    let restarted = tokio::time::timeout(Duration::from_secs(30), async {
        let agent = alice_key.to_k2_agent();
        loop {
            if let Some(url) = space.current_url() {
                let info = space.peer_store().get(agent.clone()).await.unwrap();
                if let Some(info) = info.filter(|info| info.url.as_ref() == Some(&url)) {
                    break info;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("restarted social conductor did not publish its current relay URL");
    // Hand over the current records only. `exchange_peer_info` would also insert the record from
    // before the restart, in random order, and kitsune2 0.5 indexes known peers by the record
    // written last, not the newest: with the old one last, conductor 1 treats the restarted agent
    // as blocked, drops its requests, and the first DHT read below times out.
    let peer_space = conductors[1]
        .holochain_p2p()
        .test_kitsune()
        .space(cells[1].dna_hash().to_k2_space(), None)
        .await
        .expect("social DNA networking space of the running conductor");
    let running = peer_space
        .peer_store()
        .get(bob_key.to_k2_agent())
        .await
        .unwrap()
        .expect("the running conductor must know its own peer record");
    peer_space
        .peer_store()
        .insert(vec![restarted])
        .await
        .unwrap();
    space.peer_store().insert(vec![running]).await.unwrap();
    conductors[0]
        .require_initial_gossip_activity_for_cell(&cells[0], 1, Duration::from_secs(60))
        .await
        .expect("restarted social conductor did not reestablish gossip");

    let latest: Option<Record> = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "get_latest_profile",
            alice_key.clone(),
        )
        .await;
    let decoded: ChannelProfile = latest
        .expect("profile must persist across restart")
        .entry()
        .to_app_option()
        .unwrap()
        .unwrap();
    assert_eq!(decoded.display_name, "Persistent Alice");

    let channels: Vec<AgentPubKey> = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "get_channels_by_category",
            "systems-rust".to_string(),
        )
        .await;
    assert_eq!(channels, vec![alice_key.clone()]);

    let mods: Vec<AgentPubKey> = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "get_moderators",
            alice_key.clone(),
        )
        .await;
    assert_eq!(mods, vec![bob_key.clone()]);

    let followers: Vec<AgentPubKey> = conductors[0]
        .call(
            &cells[0].zome(COORD_ZOME),
            "get_followers",
            alice_key.clone(),
        )
        .await;
    assert_eq!(followers, vec![bob_key.clone()]);
}

#[tokio::test(flavor = "multi_thread")]
async fn dual_role_bridge_connects_directory_and_social_cells_with_preserved_identity() {
    use holochain_moq_hdk_bridge::{ConductorConfig, HolochainSocialDirectory};
    use holochain_moq_node::{PeerDirectory, SocialDirectory};
    use holochain_moq_protocol::ChannelProfile as ProtocolProfile;
    use std::net::SocketAddr;

    let dir_dna = SweetDnaFile::from_bundle(&directory_dna_path())
        .await
        .expect("moq_directory.dna should exist");
    let social_dna = SweetDnaFile::from_bundle(&social_dna_path())
        .await
        .expect("moq_social.dna should exist");
    assert_eq!(dir_dna.dna_hash().to_string(), BASELINE_DIRECTORY_DNA_HASH);

    let dir_role = dir_dna.dna_hash().to_string();
    let social_role = social_dna.dna_hash().to_string();

    let mut conductors = standard_conductors(2).await;
    let apps = conductors
        .setup_app("moq-dual-role-test", &[dir_dna, social_dna])
        .await
        .unwrap();
    let apps_vec = apps.into_inner();
    let alice_cells = apps_vec[0].cells();
    let bob_cells = apps_vec[1].cells();
    // Both roles share the exact same AgentPubKey and preserve the moq_directory CellId.
    assert_eq!(alice_cells[0].agent_pubkey(), alice_cells[1].agent_pubkey());
    assert_eq!(
        alice_cells[0].cell_id().dna_hash().to_string(),
        BASELINE_DIRECTORY_DNA_HASH
    );
    conductors.exchange_peer_info().await;

    let admin0 = conductors[0]
        .get_arbitrary_admin_websocket_port()
        .expect("admin port 0");
    let admin1 = conductors[1]
        .get_arbitrary_admin_websocket_port()
        .expect("admin port 1");

    let mut cfg0 = ConductorConfig::new(
        SocketAddr::from(([127, 0, 0, 1], admin0)),
        "moq-dual-role-test",
    );
    cfg0.role_name = dir_role.clone();
    let (alice_dir, alice_social) =
        HolochainSocialDirectory::connect_dual_role(cfg0, social_role.clone())
            .await
            .expect("connect Alice dual-role bridge");

    let mut cfg1 = ConductorConfig::new(
        SocketAddr::from(([127, 0, 0, 1], admin1)),
        "moq-dual-role-test",
    );
    cfg1.role_name = dir_role;
    let (bob_dir, bob_social) =
        HolochainSocialDirectory::connect_dual_role(cfg1, social_role)
            .await
            .expect("connect Bob dual-role bridge");

    let alice_id = alice_dir.local_identity().await.unwrap();
    let bob_id = bob_dir.local_identity().await.unwrap();
    assert_eq!(alice_id, alice_social.local_identity().await.unwrap());
    assert_eq!(bob_id, bob_social.local_identity().await.unwrap());

    let published = alice_social
        .publish_profile(ProtocolProfile {
            display_name: "Alice Bridge".into(),
            bio: "Dual-role conductor bridge".into(),
            avatar_url: Some("https://example.com/bridge.png".into()),
        })
        .await
        .expect("publish profile over HDK bridge");
    assert_eq!(published.agent, alice_id);

    alice_social
        .set_channel_category("holochain-p2p")
        .await
        .expect("set category over HDK bridge");
    bob_social
        .follow_channel(&alice_id)
        .await
        .expect("follow over HDK bridge");
    alice_social
        .assign_moderator(&bob_id)
        .await
        .expect("assign moderator over HDK bridge");

    await_consistency_s(60, [&alice_cells[1], &bob_cells[1]])
        .await
        .unwrap();

    let fetched = bob_social
        .get_latest_profile(&alice_id)
        .await
        .expect("get_latest_profile")
        .expect("profile should be visible to Bob");
    assert_eq!(fetched.display_name, "Alice Bridge");

    let cat_channels = bob_social
        .get_channels_by_category("holochain-p2p")
        .await
        .expect("get_channels_by_category");
    assert_eq!(cat_channels, vec![alice_id.clone()]);

    let alice_follows = alice_social
        .get_follow_lists(&alice_id)
        .await
        .expect("get_follow_lists");
    assert_eq!(alice_follows.followers, vec![bob_id.clone()]);

    let mod_lists = bob_social
        .get_moderation_lists(&alice_id)
        .await
        .expect("get_moderation_lists");
    assert_eq!(mod_lists.moderators, vec![bob_id]);
}

/// Task 3: Verify migration compatibility for users with an existing `moq_directory`
/// installation. Installs `moq_directory` alone first, writes source-chain data, then
/// installs `moq_social` side-by-side reusing the exact same `AgentPubKey`, verifies
/// identity/CellId/data preservation, and verifies persistence across conductor restart.
#[tokio::test(flavor = "multi_thread")]
async fn existing_directory_install_adds_social_app_preserving_identity_and_data() {
    use holochain_moq_hdk_bridge::{ConductorConfig, HolochainPeerDirectory, HolochainSocialDirectory};
    use holochain_moq_node::{PeerDirectory, SocialDirectory};
    use holochain_moq_protocol::{
        ChannelProfile as ProtocolProfile, Endpoint, EndpointKind, PeerEndpoint,
        TransportIdentity,
    };
    use std::net::SocketAddr;

    let dir_dna = SweetDnaFile::from_bundle(&directory_dna_path())
        .await
        .expect("moq_directory.dna should exist");
    let social_dna = SweetDnaFile::from_bundle(&social_dna_path())
        .await
        .expect("moq_social.dna should exist");
    assert_eq!(dir_dna.dna_hash().to_string(), BASELINE_DIRECTORY_DNA_HASH);

    let dir_role = dir_dna.dna_hash().to_string();
    let social_role = social_dna.dna_hash().to_string();

    // 1. Existing user conductor with ONLY `moq_directory` installed.
    let mut conductors = standard_conductors(1).await;
    let conductor = &mut conductors[0];
    let existing_agent = SweetAgents::one(conductor.keystore()).await;
    let dir_app = conductor
        .setup_app_for_agent("moq_directory", existing_agent.clone(), &[dir_dna])
        .await
        .expect("install existing moq_directory");
    let original_cell_id = dir_app.cells()[0].cell_id().clone();
    assert_eq!(
        original_cell_id.dna_hash().to_string(),
        BASELINE_DIRECTORY_DNA_HASH
    );
    assert_eq!(original_cell_id.agent_pubkey(), &existing_agent);

    let admin_port = conductor
        .get_arbitrary_admin_websocket_port()
        .expect("admin port");
    let mut dir_cfg = ConductorConfig::new(
        SocketAddr::from(([127, 0, 0, 1], admin_port)),
        "moq_directory",
    );
    dir_cfg.role_name = dir_role.clone();

    // 2. Write existing source-chain data into `moq_directory` before adding `moq_social`.
    let peer_dir = HolochainPeerDirectory::connect(dir_cfg.clone())
        .await
        .expect("connect existing moq_directory");
    let agent_b64 = peer_dir.local_identity().await.unwrap();
    assert_eq!(agent_b64, existing_agent.to_string());
    peer_dir
        .publish_endpoint(PeerEndpoint {
            agent: agent_b64.clone(),
            endpoint: Endpoint {
                kind: EndpointKind::Direct,
                address: "127.0.0.1:4443".into(),
                transport_identity: TransportIdentity {
                    fingerprint: [0xAB; 32],
                },
            },
        })
        .await
        .expect("publish existing directory endpoint");

    // 3. Add `moq_social` as a separate installed app reusing the EXACT same AgentPubKey.
    let social_app = conductor
        .setup_app_for_agent("moq_social", existing_agent.clone(), &[social_dna])
        .await
        .expect("install moq_social alongside existing moq_directory");
    let social_cell_id = social_app.cells()[0].cell_id().clone();
    assert_eq!(social_cell_id.agent_pubkey(), &existing_agent);
    assert_ne!(social_cell_id.dna_hash(), original_cell_id.dna_hash());

    let mut social_cfg = ConductorConfig::new(
        SocketAddr::from(([127, 0, 0, 1], admin_port)),
        "moq_social",
    );
    social_cfg.role_name = social_role.clone();
    let social_dir = HolochainSocialDirectory::connect(social_cfg)
        .await
        .expect("connect side-by-side moq_social");
    assert_eq!(social_dir.local_identity().await.unwrap(), agent_b64);

    // 4. Write social data and verify existing directory data is untouched.
    social_dir
        .publish_profile(ProtocolProfile {
            display_name: "Migrated Broadcaster".into(),
            bio: "Existing moq_directory user upgraded with moq_social".into(),
            avatar_url: Some("https://example.com/migrated.png".into()),
        })
        .await
        .expect("publish social profile");
    social_dir
        .set_channel_category("rust-dev")
        .await
        .expect("set category");

    let existing_peer = peer_dir
        .find_peer(&agent_b64)
        .await
        .expect("find existing peer")
        .expect("existing peer endpoint must still exist");
    assert_eq!(existing_peer.endpoints[0].address, "127.0.0.1:4443");

    // 5. Restart conductor and verify both cells, identity, and data persist.
    conductor.shutdown().await;
    conductor.startup().await;

    let restarted_port = conductor
        .get_arbitrary_admin_websocket_port()
        .expect("restarted admin port");
    let mut dir_cfg2 = ConductorConfig::new(
        SocketAddr::from(([127, 0, 0, 1], restarted_port)),
        "moq_directory",
    );
    dir_cfg2.role_name = dir_role;
    let peer_dir2 = HolochainPeerDirectory::connect(dir_cfg2)
        .await
        .expect("reconnect moq_directory after restart");
    assert_eq!(peer_dir2.local_identity().await.unwrap(), agent_b64);
    let persisted_peer = peer_dir2
        .find_peer(&agent_b64)
        .await
        .unwrap()
        .expect("directory peer must persist across restart");
    assert_eq!(persisted_peer.endpoints[0].address, "127.0.0.1:4443");

    let mut social_cfg2 = ConductorConfig::new(
        SocketAddr::from(([127, 0, 0, 1], restarted_port)),
        "moq_social",
    );
    social_cfg2.role_name = social_role;
    let social_dir2 = HolochainSocialDirectory::connect(social_cfg2)
        .await
        .expect("reconnect moq_social after restart");
    assert_eq!(social_dir2.local_identity().await.unwrap(), agent_b64);
    let persisted_profile = social_dir2
        .get_latest_profile(&agent_b64)
        .await
        .unwrap()
        .expect("social profile must persist across restart");
    assert_eq!(persisted_profile.display_name, "Migrated Broadcaster");
    let persisted_cat = social_dir2
        .get_channels_by_category("rust-dev")
        .await
        .unwrap();
    assert_eq!(persisted_cat, vec![agent_b64]);
}

/// Each credential of the bridge can call its own functions and nothing else, and the bridge
/// creates one only when it is needed.
#[tokio::test(flavor = "multi_thread")]
async fn bridge_credentials_are_limited_to_their_own_functions() {
    use holochain_client::{
        AdminWebsocket, AllowedOrigins, AppWebsocket, ClientAgentSigner, ZomeCallTarget,
    };
    use holochain_moq_hdk_bridge::credentials::{issue, DIRECTORY, GRANT_TAG_PREFIX, SOCIAL};
    use holochain_moq_hdk_bridge::{ConductorConfig, HolochainSocialDirectory};
    use holochain_moq_node::{PeerDirectory, SocialDirectory};
    use holochain_moq_protocol::{
        Endpoint, EndpointKind, PeerEndpoint, SessionId, TransportIdentity,
    };
    use std::net::{Ipv4Addr, SocketAddr};

    const APP: &str = "moq-credentials-test";
    const ORIGIN: &str = "credentials-test";

    async fn valid_tags(admin: &AdminWebsocket) -> Vec<String> {
        let mut tags: Vec<String> = admin
            .list_capability_grants(APP.into(), false)
            .await
            .unwrap()
            .0
            .into_iter()
            .flat_map(|(_, grants)| grants)
            // Without the run id at the end.
            .map(|g| g.cap_grant.tag.rsplit_once('/').unwrap().0.to_string())
            .collect();
        tags.sort();
        tags
    }
    let tagged = |names: &[&str]| -> Vec<String> {
        names
            .iter()
            .map(|n| format!("{GRANT_TAG_PREFIX}{n}"))
            .collect()
    };

    let dir_dna = SweetDnaFile::from_bundle(&directory_dna_path())
        .await
        .unwrap();
    let social_dna = SweetDnaFile::from_bundle(&social_dna_path())
        .await
        .unwrap();
    let dir_role = dir_dna.dna_hash().to_string();
    let social_role = social_dna.dna_hash().to_string();
    let mut conductors = standard_conductors(1).await;
    let app = conductors[0]
        .setup_app(APP, &[dir_dna, social_dna])
        .await
        .unwrap();
    let port = conductors[0].get_arbitrary_admin_websocket_port().unwrap();
    let admin = AdminWebsocket::connect((Ipv4Addr::LOCALHOST, port), Some(ORIGIN.into()))
        .await
        .unwrap();

    // 1. The bridge starts with reading only, and adds the others on first use.
    let mut cfg = ConductorConfig::new(SocketAddr::from(([127, 0, 0, 1], port)), APP);
    cfg.role_name = dir_role;
    let (directory, social) =
        HolochainSocialDirectory::connect_dual_role(cfg.clone(), social_role.clone())
            .await
            .unwrap();
    assert_eq!(
        valid_tags(&admin).await,
        tagged(&["directory-read", "social-read"])
    );
    let me = directory.local_agent();
    directory.prepare_signing().await.unwrap();
    directory
        .sign_admission_proof(SessionId(uuid::Uuid::from_u128(1)), [7; 32])
        .await
        .unwrap();
    for port in [1, 2] {
        directory
            .publish_endpoint(PeerEndpoint {
                agent: me.clone(),
                endpoint: Endpoint {
                    kind: EndpointKind::Direct,
                    address: format!("127.0.0.1:{port}"),
                    transport_identity: TransportIdentity {
                        fingerprint: [1; 32],
                    },
                },
            })
            .await
            .unwrap();
    }
    social.set_channel_category("music").await.unwrap();
    assert_eq!(
        valid_tags(&admin).await,
        tagged(&[
            "directory-publish",
            "directory-read",
            "directory-sign",
            "social-read",
            "social-write",
        ])
    );

    // 2. Connecting again does not open another port.
    HolochainSocialDirectory::connect_dual_role(cfg.clone(), social_role)
        .await
        .unwrap();
    let ports = admin
        .list_app_interfaces()
        .await
        .unwrap()
        .into_iter()
        .filter(|i| i.allowed_origins == AllowedOrigins::from(cfg.origin.clone()))
        .count();
    assert_eq!(ports, 1);

    // 3. The conductor refuses every function outside a credential's scope. The payload is `()`,
    // so an allowed call may still fail to decode it, but it is not refused.
    let app_port = admin
        .attach_app_interface(0, None, AllowedOrigins::Any, Some(APP.into()))
        .await
        .unwrap();
    for (cell, sweet_cell) in [(&DIRECTORY, &app.cells()[0]), (&SOCIAL, &app.cells()[1])] {
        let cell_id = sweet_cell.cell_id();
        for scope in cell.scopes {
            let signer = ClientAgentSigner::default();
            let (credentials, _) = issue(&admin, cell_id, cell.zome, scope, "test")
                .await
                .unwrap();
            signer.add_credentials(cell_id.clone(), credentials);
            let token = admin.issue_app_auth_token(APP.to_string().into()).await.unwrap();
            let app_ws = AppWebsocket::connect(
                (Ipv4Addr::LOCALHOST, app_port),
                token.token,
                signer.into(),
                Some(ORIGIN.into()),
            )
            .await
            .unwrap();
            for function in cell.scopes.iter().flat_map(|s| s.functions) {
                let result = app_ws
                    .call_zome(
                        ZomeCallTarget::CellId(cell_id.clone()),
                        cell.zome.into(),
                        (*function).into(),
                        ExternIO::encode(()).unwrap(),
                    )
                    .await;
                let refused = matches!(
                    &result,
                    Err(e) if format!("{e:?}").contains("ZomeCallUnauthorized")
                );
                assert_eq!(
                    refused,
                    !scope.functions.contains(function),
                    "{} calling {function}",
                    scope.name
                );
            }
        }
    }
}

/// A bridge config for the directory role of app `app_id`, as if a separate run of the program.
fn directory_run(
    admin_port: u16,
    app_id: &str,
    role: &str,
    run_id: &str,
) -> holochain_moq_hdk_bridge::ConductorConfig {
    let mut cfg = holochain_moq_hdk_bridge::ConductorConfig::new(
        std::net::SocketAddr::from(([127, 0, 0, 1], admin_port)),
        app_id,
    );
    cfg.role_name = role.to_string();
    cfg.run_id = run_id.to_string();
    cfg
}

/// Tag and action hash of the app's valid grants, split into the bridge's and everyone else's.
async fn valid_grants(
    admin: &holochain_client::AdminWebsocket,
    app_id: &str,
) -> (Vec<(String, ActionHash)>, Vec<(String, ActionHash)>) {
    admin
        .list_capability_grants(app_id.into(), false)
        .await
        .unwrap()
        .0
        .into_iter()
        .flat_map(|(_, grants)| grants)
        .map(|g| (g.cap_grant.tag, g.action_hash))
        .partition(|(tag, _)| {
            tag.starts_with(holochain_moq_hdk_bridge::credentials::GRANT_TAG_PREFIX)
        })
}

/// The run ids in the tags of the bridge's valid grants, one per grant, sorted.
async fn valid_runs(admin: &holochain_client::AdminWebsocket, app_id: &str) -> Vec<String> {
    let (ours, _) = valid_grants(admin, app_id).await;
    let mut runs: Vec<String> = ours
        .into_iter()
        .map(|(tag, _)| tag.rsplit_once('/').unwrap().1.to_string())
        .collect();
    runs.sort();
    runs
}

/// The valid grants that are not the bridge's.
async fn foreign_grants(
    admin: &holochain_client::AdminWebsocket,
    app_id: &str,
) -> Vec<(String, ActionHash)> {
    valid_grants(admin, app_id).await.1
}

/// Credentials end with the run: on a clean exit at once, after a crash at the next start. A copy
/// that is still running when another one starts makes new credentials and carries on.
#[tokio::test(flavor = "multi_thread")]
async fn bridge_credentials_are_revoked_on_exit_and_after_a_crash() {
    use holochain_client::AdminWebsocket;
    use holochain_moq_hdk_bridge::HolochainPeerDirectory;
    use holochain_moq_node::PeerDirectory;
    use holochain_moq_protocol::{
        Endpoint, EndpointKind, PeerEndpoint, SessionId, TransportIdentity,
    };

    const APP: &str = "moq-revoke-test";
    let dna = SweetDnaFile::from_bundle(&directory_dna_path())
        .await
        .unwrap();
    let role = dna.dna_hash().to_string();
    let mut conductors = standard_conductors(1).await;
    let app = conductors[0].setup_app(APP, &[dna]).await.unwrap();
    let port = conductors[0].get_arbitrary_admin_websocket_port().unwrap();
    let admin = AdminWebsocket::connect(
        (std::net::Ipv4Addr::LOCALHOST, port),
        Some("revoke-test".into()),
    )
    .await
    .unwrap();
    // Another program's grant, which must survive all of this.
    admin
        .authorize_signing_credentials(holochain_client::AuthorizeSigningCredentialsPayload {
            cell_id: app.cells()[0].cell_id().clone(),
            functions: None,
        })
        .await
        .unwrap();
    let foreign = foreign_grants(&admin, APP).await;
    assert_eq!(foreign.len(), 1);

    // 1. A clean exit revokes everything the run created, and nothing can bring it back.
    let first = HolochainPeerDirectory::connect(directory_run(port, APP, &role, "first"))
        .await
        .unwrap();
    first.prepare_signing().await.unwrap();
    assert_eq!(valid_runs(&admin, APP).await, ["first", "first"]);
    first.close().await.unwrap();
    assert!(valid_runs(&admin, APP).await.is_empty());
    first.list_streams().await.unwrap_err();
    first.close().await.unwrap();
    assert!(valid_runs(&admin, APP).await.is_empty());

    // 2. A run that ends without `close` leaves its credentials to the next start.
    let crashed = HolochainPeerDirectory::connect(directory_run(port, APP, &role, "crashed"))
        .await
        .unwrap();
    crashed.prepare_signing().await.unwrap();
    drop(crashed);
    assert_eq!(valid_runs(&admin, APP).await, ["crashed", "crashed"]);
    let running = HolochainPeerDirectory::connect(directory_run(port, APP, &role, "running"))
        .await
        .unwrap();
    assert_eq!(valid_runs(&admin, APP).await, ["running"]);

    // 3. A second copy cuts off the running one, which recovers for reads, signing and writes.
    running.prepare_signing().await.unwrap();
    let endpoint = |port: u16| PeerEndpoint {
        agent: running.local_agent(),
        endpoint: Endpoint {
            kind: EndpointKind::Direct,
            address: format!("127.0.0.1:{port}"),
            transport_identity: TransportIdentity {
                fingerprint: [1; 32],
            },
        },
    };
    running.publish_endpoint(endpoint(1)).await.unwrap();
    let second = HolochainPeerDirectory::connect(directory_run(port, APP, &role, "second"))
        .await
        .unwrap();
    assert_eq!(valid_runs(&admin, APP).await, ["second"]);
    running.publish_endpoint(endpoint(2)).await.unwrap();
    running
        .sign_admission_proof(SessionId(uuid::Uuid::from_u128(1)), [7; 32])
        .await
        .unwrap();
    let me = running.local_agent();
    let peer = running.find_peer(&me).await.unwrap().unwrap();
    // The refused write was repeated, not doubled: both addresses, each once.
    assert_eq!(peer.endpoints.len(), 2);
    second.list_streams().await.unwrap();
    assert_eq!(
        valid_runs(&admin, APP).await,
        ["running", "running", "running", "second"]
    );

    // 4. Closing one copy leaves the other alone, and nobody touched the foreign grant.
    running.close().await.unwrap();
    second.list_streams().await.unwrap();
    second.close().await.unwrap();
    assert!(valid_runs(&admin, APP).await.is_empty());
    assert_eq!(foreign_grants(&admin, APP).await, foreign);
}

/// What revoking is for: a stolen credential works from another node of the network, without
/// access to the victim's machine, until it is revoked.
#[tokio::test(flavor = "multi_thread")]
async fn a_stolen_credential_works_from_another_node_until_it_is_revoked() {
    use holochain_client::{AdminWebsocket, AgentSigner, ClientAgentSigner};
    use holochain_moq_hdk_bridge::credentials::{issue, DIRECTORY};

    let dna = SweetDnaFile::from_bundle(&directory_dna_path())
        .await
        .unwrap();
    let mut conductors = standard_conductors(2).await;
    let apps = conductors
        .setup_app("moq-stolen-test", &[dna])
        .await
        .unwrap()
        .into_inner();
    conductors.exchange_peer_info().await;
    let victim = apps[0].cells()[0].cell_id().clone();
    let port = conductors[0].get_arbitrary_admin_websocket_port().unwrap();
    let admin = AdminWebsocket::connect(
        (std::net::Ipv4Addr::LOCALHOST, port),
        Some("stolen-test".into()),
    )
    .await
    .unwrap();

    let scope = &DIRECTORY.scopes[0];
    let (stolen, grant) = issue(&admin, &victim, DIRECTORY.zome, scope, "victim")
        .await
        .unwrap();
    let signer = ClientAgentSigner::default();
    signer.add_credentials(victim.clone(), stolen);

    // The thief's node sends the call over the network with the stolen secret and signature.
    let thief = &conductors[1];
    let call = |function: &'static str, nonce: u8| {
        let (signer, victim) = (&signer, &victim);
        async move {
            let expires_at = (Timestamp::now() + Duration::from_secs(60)).unwrap();
            let params = ZomeCallParams {
                provenance: signer.get_provenance(victim).unwrap(),
                cell_id: victim.clone(),
                zome_name: DIRECTORY.zome.into(),
                fn_name: function.into(),
                cap_secret: signer.get_cap_secret(victim),
                payload: ExternIO::encode(()).unwrap(),
                nonce: Nonce256Bits::from([nonce; 32]),
                expires_at,
            };
            let (bytes, hash) = params.serialize_and_hash().unwrap();
            let signature = signer
                .sign(victim, params.provenance.clone(), hash.into())
                .await
                .unwrap();
            let response = thief
                .holochain_p2p()
                .call_remote(
                    victim.dna_hash().clone(),
                    victim.agent_pubkey().clone(),
                    ExternIO(bytes),
                    signature,
                    None,
                )
                .await
                .expect("the call reaches the victim's node");
            ZomeCallResponse::try_from(response).unwrap()
        }
    };

    let response = call("list_streams", 1).await;
    assert!(matches!(response, ZomeCallResponse::Ok(_)), "{response:?}");
    let response = call("sign_admission_proof", 2).await;
    assert!(
        matches!(response, ZomeCallResponse::Unauthorized(..)),
        "outside its scope: {response:?}"
    );

    admin
        .revoke_zome_call_capability(victim.clone(), grant)
        .await
        .unwrap();
    let response = call("list_streams", 3).await;
    assert!(
        matches!(response, ZomeCallResponse::Unauthorized(..)),
        "after revoking: {response:?}"
    );
}

/// The conductor looks at every grant ever made, revoked ones too, on each call. Many starts must
/// not make calls slow. The timing goes past the test harness to the log.
#[tokio::test(flavor = "multi_thread")]
async fn calls_stay_fast_after_many_revoked_credentials() {
    use holochain_client::AdminWebsocket;
    use holochain_moq_hdk_bridge::credentials::{issue, DIRECTORY};
    use holochain_moq_hdk_bridge::HolochainPeerDirectory;
    use holochain_moq_node::PeerDirectory;
    use std::io::Write;
    use std::time::Instant;

    const APP: &str = "moq-many-grants-test";
    const GRANTS: u32 = 300;
    const CALLS: u32 = 20;

    async fn average(directory: &HolochainPeerDirectory) -> Duration {
        let start = Instant::now();
        for _ in 0..CALLS {
            directory.list_streams().await.unwrap();
        }
        start.elapsed() / CALLS
    }

    let dna = SweetDnaFile::from_bundle(&directory_dna_path())
        .await
        .unwrap();
    let role = dna.dna_hash().to_string();
    let mut conductors = standard_conductors(1).await;
    let app = conductors[0].setup_app(APP, &[dna]).await.unwrap();
    let cell_id = app.cells()[0].cell_id();
    let port = conductors[0].get_arbitrary_admin_websocket_port().unwrap();
    let admin = AdminWebsocket::connect(
        (std::net::Ipv4Addr::LOCALHOST, port),
        Some("many-grants-test".into()),
    )
    .await
    .unwrap();
    let directory = HolochainPeerDirectory::connect(directory_run(port, APP, &role, "timing"))
        .await
        .unwrap();

    let before = average(&directory).await;
    for _ in 0..GRANTS {
        let scope = &DIRECTORY.scopes[0];
        let (_, grant) = issue(&admin, cell_id, DIRECTORY.zome, scope, "timing")
            .await
            .unwrap();
        admin
            .revoke_zome_call_capability(cell_id.clone(), grant)
            .await
            .unwrap();
    }
    let after = average(&directory).await;
    writeln!(
        std::io::stderr(),
        "average call: {before:?} before, {after:?} after {GRANTS} revoked credentials"
    )
    .unwrap();
    assert!(after < Duration::from_secs(1), "{before:?} -> {after:?}");
}

/// Deleting is allowed for one thing only: an agent's own capability grant, which is how Holochain
/// revokes a credential. In both DNAs.
#[tokio::test(flavor = "multi_thread")]
async fn only_an_agents_own_credentials_can_be_deleted() {
    use holochain_client::AdminWebsocket;
    use holochain_moq_hdk_bridge::credentials::{issue, DIRECTORY, SOCIAL};
    use holochain_moq_protocol::{Endpoint, EndpointKind, PeerEndpoint, TransportIdentity};

    const APP: &str = "moq-delete-test";
    let (dir_tmp, dir_path) = build_adversarial_directory_dna();
    let (social_tmp, social_path) = build_adversarial_test_dna();
    let dnas = [
        SweetDnaFile::from_bundle(&dir_path).await.unwrap(),
        SweetDnaFile::from_bundle(&social_path).await.unwrap(),
    ];
    let mut conductors = standard_conductors(2).await;
    let apps = conductors.setup_app(APP, &dnas).await.unwrap().into_inner();
    conductors.exchange_peer_info().await;
    let port = conductors[0].get_arbitrary_admin_websocket_port().unwrap();
    let admin = AdminWebsocket::connect(
        (std::net::Ipv4Addr::LOCALHOST, port),
        Some("delete-test".into()),
    )
    .await
    .unwrap();

    for (i, cell, refusal) in [
        (0, &DIRECTORY, "deleting entries is not supported"),
        (1, &SOCIAL, "cannot be deleted"),
    ] {
        let alice = &apps[0].cells()[i];
        let bob = &apps[1].cells()[i];
        let entry: ActionHash = if i == 0 {
            let endpoint = PeerEndpoint {
                agent: alice.agent_pubkey().to_string(),
                endpoint: Endpoint {
                    kind: EndpointKind::Direct,
                    address: "127.0.0.1:1".into(),
                    transport_identity: TransportIdentity {
                        fingerprint: [1; 32],
                    },
                },
            };
            conductors[0]
                .call(&alice.zome(cell.zome), "publish_endpoint", endpoint)
                .await
        } else {
            let profile = ChannelProfile {
                display_name: "Alice".into(),
                bio: String::new(),
                avatar_url: None,
            };
            conductors[0]
                .call(&alice.zome(cell.zome), "publish_profile", profile)
                .await
        };
        let (_, grant) = issue(&admin, alice.cell_id(), cell.zome, &cell.scopes[0], "test")
            .await
            .unwrap();
        await_consistency_s(60, [alice, bob]).await.unwrap();

        // Her own entry, and her grant by somebody else.
        let res: Result<ActionHash, _> = conductors[0]
            .call_fallible(&alice.zome(ADV_ZOME), "raw_delete_entry", entry)
            .await;
        assert_validation_rejected(res, refusal);
        let res: Result<ActionHash, _> = conductors[1]
            .call_fallible(&bob.zome(ADV_ZOME), "raw_delete_entry", grant.clone())
            .await;
        assert_validation_rejected(res, refusal);

        // Her own grant. The other node accepts it too.
        admin
            .revoke_zome_call_capability(alice.cell_id().clone(), grant)
            .await
            .unwrap();
        await_consistency_s(60, [alice, bob]).await.unwrap();
    }
    assert!(valid_runs(&admin, APP).await.is_empty());

    let _ = std::fs::remove_dir_all(dir_tmp);
    let _ = std::fs::remove_dir_all(social_tmp);
}
