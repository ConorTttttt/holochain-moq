//! Production coordinator zome for `moq_social`.
//!
//! Exposes strictly durable social metadata operations:
//! - Profiles: `publish_profile`, `get_latest_profile`
//! - Follows: `follow_channel`, `unfollow_channel`, `get_following`, `get_followers`
//! - Categories: `set_channel_category`, `remove_channel_category`, `get_channels_by_category`
//! - Moderation policy: `assign_moderator`, `revoke_moderator`, `get_moderators`,
//!   `ban_user`, `unban_user`, `get_banned_users`

use std::collections::BTreeSet;

use hdk::prelude::*;
use moq_social_integrity::*;

fn dedup_agents(links: Vec<Link>) -> Vec<AgentPubKey> {
    links
        .into_iter()
        .filter_map(|l| l.target.into_agent_pub_key())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn link_exists(
    base: impl Into<AnyLinkableHash>,
    target: &AgentPubKey,
    link_type: LinkTypes,
    strategy: GetStrategy,
) -> ExternResult<bool> {
    let links = get_links(LinkQuery::try_new(base, link_type)?, strategy)?;
    Ok(links
        .iter()
        .any(|l| l.target.clone().into_agent_pub_key().as_ref() == Some(target)))
}

fn validate_slug_input(raw: &str) -> ExternResult<String> {
    let clean = raw.trim().to_lowercase();
    if !is_valid_category_slug(&clean) {
        return Err(wasm_error!(WasmErrorInner::Guest(
            "Invalid canonical category slug".into()
        )));
    }
    Ok(clean)
}

#[hdk_extern]
pub fn publish_profile(profile: ChannelProfile) -> ExternResult<ActionHash> {
    let me = agent_info()?.agent_initial_pubkey;
    let hash = create_entry(&EntryTypes::ChannelProfile(profile))?;
    create_link(me, hash.clone(), LinkTypes::AgentToProfile, ())?;
    Ok(hash)
}

/// Deterministic latest-profile resolution ordered by `(action.timestamp(), action_address)`.
/// Includes reader-side author and entry-type verification as defence in depth.
#[hdk_extern]
pub fn get_latest_profile(agent: AgentPubKey) -> ExternResult<Option<Record>> {
    let links = get_links(
        LinkQuery::try_new(agent.clone(), LinkTypes::AgentToProfile)?,
        GetStrategy::Network,
    )?;
    let mut best: Option<Record> = None;
    for link in links {
        let Some(target) = link.target.into_action_hash() else {
            continue;
        };
        let Some(record) = get(target, GetOptions::default())? else {
            continue;
        };
        if record.action().author() != &agent {
            continue;
        }
        let Ok(Some(_profile)) = record.entry().to_app_option::<ChannelProfile>() else {
            continue;
        };
        let is_newer = match &best {
            None => true,
            Some(current) => {
                (record.action().timestamp(), record.action_address())
                    > (current.action().timestamp(), current.action_address())
            }
        };
        if is_newer {
            best = Some(record);
        }
    }
    Ok(best)
}

#[hdk_extern]
pub fn follow_channel(broadcaster: AgentPubKey) -> ExternResult<()> {
    let me = agent_info()?.agent_initial_pubkey;
    if !link_exists(
        me.clone(),
        &broadcaster,
        LinkTypes::AgentToFollowing,
        GetStrategy::Local,
    )? {
        create_link(
            me.clone(),
            broadcaster.clone(),
            LinkTypes::AgentToFollowing,
            (),
        )?;
    }
    if !link_exists(
        broadcaster.clone(),
        &me,
        LinkTypes::ChannelToFollower,
        GetStrategy::Local,
    )? {
        create_link(broadcaster, me, LinkTypes::ChannelToFollower, ())?;
    }
    Ok(())
}

#[hdk_extern]
pub fn unfollow_channel(broadcaster: AgentPubKey) -> ExternResult<()> {
    let me = agent_info()?.agent_initial_pubkey;
    let following = get_links(
        LinkQuery::try_new(me.clone(), LinkTypes::AgentToFollowing)?,
        GetStrategy::Network,
    )?;
    for link in following {
        if link.target.clone().into_agent_pub_key().as_ref() == Some(&broadcaster) {
            delete_link(link.create_link_hash, GetOptions::default())?;
        }
    }
    let followers = get_links(
        LinkQuery::try_new(broadcaster, LinkTypes::ChannelToFollower)?,
        GetStrategy::Network,
    )?;
    for link in followers {
        if link.target.clone().into_agent_pub_key().as_ref() == Some(&me) {
            delete_link(link.create_link_hash, GetOptions::default())?;
        }
    }
    Ok(())
}

#[hdk_extern]
pub fn get_following(agent: AgentPubKey) -> ExternResult<Vec<AgentPubKey>> {
    let links = get_links(
        LinkQuery::try_new(agent, LinkTypes::AgentToFollowing)?,
        GetStrategy::Network,
    )?;
    Ok(dedup_agents(links))
}

/// Returns deduplicated followers whose reverse `ChannelToFollower` index is confirmed
/// by an authoritative forward `AgentToFollowing` link.
#[hdk_extern]
pub fn get_followers(broadcaster: AgentPubKey) -> ExternResult<Vec<AgentPubKey>> {
    let reverse_links = get_links(
        LinkQuery::try_new(broadcaster.clone(), LinkTypes::ChannelToFollower)?,
        GetStrategy::Network,
    )?;
    let candidates = dedup_agents(reverse_links);
    let mut verified = Vec::with_capacity(candidates.len());
    for follower in candidates {
        if link_exists(
            follower.clone(),
            &broadcaster,
            LinkTypes::AgentToFollowing,
            GetStrategy::Network,
        )? {
            verified.push(follower);
        }
    }
    Ok(verified)
}

#[hdk_extern]
pub fn set_channel_category(slug: String) -> ExternResult<()> {
    let clean = validate_slug_input(&slug)?;
    let me = agent_info()?.agent_initial_pubkey;
    let base = category_base_hash(&clean);
    if !link_exists(
        base.clone(),
        &me,
        LinkTypes::CategoryToChannel,
        GetStrategy::Local,
    )? {
        create_link(base, me, LinkTypes::CategoryToChannel, clean.into_bytes())?;
    }
    Ok(())
}

#[hdk_extern]
pub fn remove_channel_category(slug: String) -> ExternResult<()> {
    let clean = validate_slug_input(&slug)?;
    let me = agent_info()?.agent_initial_pubkey;
    let base = category_base_hash(&clean);
    let links = get_links(
        LinkQuery::try_new(base, LinkTypes::CategoryToChannel)?,
        GetStrategy::Network,
    )?;
    for link in links {
        if link.target.clone().into_agent_pub_key().as_ref() == Some(&me) {
            delete_link(link.create_link_hash, GetOptions::default())?;
        }
    }
    Ok(())
}

#[hdk_extern]
pub fn get_channels_by_category(slug: String) -> ExternResult<Vec<AgentPubKey>> {
    let clean = validate_slug_input(&slug)?;
    let base = category_base_hash(&clean);
    let links = get_links(
        LinkQuery::try_new(base, LinkTypes::CategoryToChannel)?,
        GetStrategy::Network,
    )?;
    Ok(dedup_agents(links))
}

#[hdk_extern]
pub fn assign_moderator(target: AgentPubKey) -> ExternResult<()> {
    let me = agent_info()?.agent_initial_pubkey;
    if !link_exists(
        me.clone(),
        &target,
        LinkTypes::ChannelToModerator,
        GetStrategy::Local,
    )? {
        create_link(me, target, LinkTypes::ChannelToModerator, ())?;
    }
    Ok(())
}

#[hdk_extern]
pub fn revoke_moderator(target: AgentPubKey) -> ExternResult<()> {
    let me = agent_info()?.agent_initial_pubkey;
    let links = get_links(
        LinkQuery::try_new(me, LinkTypes::ChannelToModerator)?,
        GetStrategy::Network,
    )?;
    for link in links {
        if link.target.clone().into_agent_pub_key().as_ref() == Some(&target) {
            delete_link(link.create_link_hash, GetOptions::default())?;
        }
    }
    Ok(())
}

#[hdk_extern]
pub fn get_moderators(broadcaster: AgentPubKey) -> ExternResult<Vec<AgentPubKey>> {
    let links = get_links(
        LinkQuery::try_new(broadcaster, LinkTypes::ChannelToModerator)?,
        GetStrategy::Network,
    )?;
    Ok(dedup_agents(links))
}

#[hdk_extern]
pub fn ban_user(target: AgentPubKey) -> ExternResult<()> {
    let me = agent_info()?.agent_initial_pubkey;
    if !link_exists(
        me.clone(),
        &target,
        LinkTypes::ChannelToBan,
        GetStrategy::Local,
    )? {
        create_link(me, target, LinkTypes::ChannelToBan, ())?;
    }
    Ok(())
}

#[hdk_extern]
pub fn unban_user(target: AgentPubKey) -> ExternResult<()> {
    let me = agent_info()?.agent_initial_pubkey;
    let links = get_links(
        LinkQuery::try_new(me, LinkTypes::ChannelToBan)?,
        GetStrategy::Network,
    )?;
    for link in links {
        if link.target.clone().into_agent_pub_key().as_ref() == Some(&target) {
            delete_link(link.create_link_hash, GetOptions::default())?;
        }
    }
    Ok(())
}

#[hdk_extern]
pub fn get_banned_users(broadcaster: AgentPubKey) -> ExternResult<Vec<AgentPubKey>> {
    let links = get_links(
        LinkQuery::try_new(broadcaster, LinkTypes::ChannelToBan)?,
        GetStrategy::Network,
    )?;
    Ok(dedup_agents(links))
}
