//! TEST-ONLY adversarial coordinator for exercising `moq_social_integrity` validation.
//!
//! This zome is NEVER included in `dnas/moq_social/workdir/dna.yaml` or any production bundle.
//! Sweettest packs it alongside `moq_social_integrity` into a temporary test-only DNA bundle
//! to prove that forged links, invalid profiles, updates, deletes, reverse-only follows, and
//! unauthorized link deletions are rejected by the integrity validator itself.

use std::collections::HashSet;

use hdk::prelude::*;
use moq_social_integrity::*;

fn parse_link_type(name: &str) -> ExternResult<LinkTypes> {
    match name {
        "AgentToProfile" => Ok(LinkTypes::AgentToProfile),
        "AgentToFollowing" => Ok(LinkTypes::AgentToFollowing),
        "ChannelToFollower" => Ok(LinkTypes::ChannelToFollower),
        "ChannelToModerator" => Ok(LinkTypes::ChannelToModerator),
        "ChannelToBan" => Ok(LinkTypes::ChannelToBan),
        "CategoryToChannel" => Ok(LinkTypes::CategoryToChannel),
        other => Err(wasm_error!(WasmErrorInner::Guest(format!(
            "unknown link type: {other}"
        )))),
    }
}

#[derive(Serialize, Deserialize, Debug)]
pub struct RawCreateLinkInput {
    pub base: AnyLinkableHash,
    pub target: AnyLinkableHash,
    pub link_type: String,
    pub tag: Vec<u8>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct RawUpdateProfileInput {
    pub original_action_hash: ActionHash,
    pub profile: ChannelProfile,
}

#[hdk_extern]
pub fn raw_create_profile(profile: ChannelProfile) -> ExternResult<ActionHash> {
    create_entry(&EntryTypes::ChannelProfile(profile))
}

#[hdk_extern]
pub fn raw_update_profile(input: RawUpdateProfileInput) -> ExternResult<ActionHash> {
    update_entry(
        input.original_action_hash,
        &EntryTypes::ChannelProfile(input.profile),
    )
}

#[hdk_extern]
pub fn raw_delete_entry(action_hash: ActionHash) -> ExternResult<ActionHash> {
    delete_entry(action_hash)
}

#[hdk_extern]
pub fn raw_create_link(input: RawCreateLinkInput) -> ExternResult<ActionHash> {
    let lt = parse_link_type(&input.link_type)?;
    create_link(input.base, input.target, lt, input.tag)
}

#[hdk_extern]
pub fn raw_delete_link(create_link_hash: ActionHash) -> ExternResult<ActionHash> {
    delete_link(create_link_hash, GetOptions::default())
}

#[hdk_extern]
pub fn raw_get_links(input: (AnyLinkableHash, String)) -> ExternResult<Vec<Link>> {
    let lt = parse_link_type(&input.1)?;
    get_links(LinkQuery::try_new(input.0, lt)?, GetStrategy::Network)
}

#[hdk_extern]
pub fn raw_create_unrestricted_cap_grant(_: ()) -> ExternResult<ActionHash> {
    let mut functions = HashSet::new();
    functions.insert((
        ZomeName::from("moq_social_coordinator"),
        FunctionName::from("get_latest_profile"),
    ));
    let grant = ZomeCallCapGrant {
        tag: "adversarial-unrestricted".into(),
        access: CapAccess::Unrestricted,
        functions: GrantedFunctions::Listed(functions),
    };
    create_cap_grant(grant)
}
