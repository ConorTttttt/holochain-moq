# `moq_social` — Standalone Durable Social DNA

## 1. Architecture & Plane Separation

`holochain-moq` maintains three strictly separate planes:

1. **Directory Control Plane (`dna/`, `moq_directory`)** — peer discovery, TLS transport identity binding, stream/session lifecycle, admission proof signing. Unchanged in this milestone; its baseline DNA hash (`uhC0kGcz8Qkz4EG5iWZAHimDo1GBpSZm6F5KTJ2oSPCNkOKPCOKs1`) changed twice: with the rebuild for Holochain 0.7.3, and when agents were allowed to revoke their own capability grants.
2. **Durable Social Plane (`dnas/moq_social/`, `moq_social`)** — standalone Holochain 0.7 DNA storing durable, low-frequency public social metadata (channel profiles, follow relationships, category indexes, broadcaster-owned moderator and ban lists).
3. **Realtime Media & Future Chat Plane (`crates/realtime`, MoQ over QUIC)** — ephemeral AV1 video, Opus audio, and future authenticated live chat/presence.

**Hard invariant:** Media frames, audio samples, ephemeral chat messages, typing indicators, and realtime presence heartbeats never enter `moq_social` or the Holochain DHT.

## 2. Entry & Link Model

### Entries (`moq_social_integrity`)

| Entry | Policy | Validation Constraints |
|---|---|---|
| `ChannelProfile` | Append-only (updates and deletes rejected) | `display_name`: trimmed non-empty, `<= 64` bytes, no control chars. `bio`: `<= 512` bytes. `avatar_url`: optional, `<= 2048` bytes, `http://` or `https://` scheme, no whitespace/control chars. |

### Links (`moq_social_integrity`)

| LinkType | Base -> Target | Author Rule | Delete Rule |
|---|---|---|---|
| `AgentToProfile` | `author` -> `ActionHash(ChannelProfile)` | Base must be author; target must be a valid `ChannelProfile` authored by author. | **Append-only** (deletion rejected). |
| `AgentToFollowing` | `author` -> `broadcaster` | Base must be author; target != author. Authoritative follow edge. | Original link author only. |
| `ChannelToFollower` | `broadcaster` -> `author` | Target must be author; base != author. Reverse discovery index. | Original link author only. |
| `ChannelToModerator` | `author` -> `moderator` | Base must be author (broadcaster); target != author. | Original link author only. |
| `ChannelToBan` | `author` -> `banned_agent` | Base must be author (broadcaster); target != author. | Original link author only. |
| `CategoryToChannel` | `ExternalHash(SHA256("moq_social:category:" + slug))` -> `author` | Target must be author; tag is valid UTF-8 canonical slug (`[a-z0-9-]`, 1..=32 bytes, no leading/trailing `-`); base matches deterministic hash. | Original link author only. |

### Capability Grants

`moq_social_integrity` explicitly rejects `GrantConstraint::Unrestricted` on both `CreateCapGrant` and `UpdateCapGrant`. An agent can delete (revoke) its own grants, and nothing else. No remote-signal receiver exists in this milestone.

## 3. Deterministic Resolution & Read Semantics

- **Latest profile (`get_latest_profile`)**: Queries `AgentToProfile` links, verifies author and `ChannelProfile` decoding as reader-side defence in depth, and selects the maximum by `(action.timestamp(), action_address)`.
- **Deduplication**: `get_following`, `get_followers`, `get_channels_by_category`, `get_moderators`, and `get_banned_users` deduplicate via `BTreeSet<AgentPubKey>` for deterministic output even if concurrent writes or retries created duplicate links.
- **Authoritative follower verification (`get_followers`)**: Candidates from `ChannelToFollower` are confirmed against the follower's authoritative `AgentToFollowing` link before being returned. A forged or orphaned reverse-only `ChannelToFollower` link is excluded from follower lists and counts.

## 4. Privacy, Eventual Consistency & Scalability Limitations

- **Public durable metadata**: Profile history, follow edges, category memberships, moderator assignments, and bans are public Holochain DHT data. Because Holochain entries and `AgentToProfile` links are append-only, historical profiles cannot be guaranteed erased from peers' DHT shards.
- **Avatar URLs are untrusted**: Scheme validation (`http://` / `https://`) prevents `javascript:` / `data:` injection, but does not prevent third-party tracking or SSRF. Backend services must never fetch avatar URLs server-side without an explicit security design.
- **Eventual consistency**: Local existence checks before `create_link` reduce duplicate links in ordinary operation, but concurrent writes or partitioned DHT views can still produce duplicate valid links (handled by read-side deduplication) or temporary asymmetry between `AgentToFollowing` and `ChannelToFollower`.
- **Follower verification scalability**: `get_followers` currently performs a network `get_links` check on `AgentToFollowing` per candidate follower. This is O(N) network queries per channel read and is acceptable for small-to-medium channels, not high-fanout production scale without future indexing/caching.

## 5. Moderation Semantics & Deferred Realtime Chat

- Only the channel broadcaster (`base == author`) may assign/revoke moderators (`ChannelToModerator`) or issue/lift durable bans (`ChannelToBan`).
- **Banned moderator precedence**: If an agent appears in both `ChannelToModerator` and `ChannelToBan`, any future realtime enforcement service MUST treat the ban as taking precedence and deny moderator privileges.
- **Realtime security boundary**: Durable DHT ban/moderator lists are eventually consistent and MUST NOT be used as the sole real-time authorization source. Phase 7 live chat, viewer presence, timeouts, rate limiting, replay protection, and bounded queues are intentionally deferred to a broadcaster-authorized realtime service over MoQ.

## 6. Installation & Upgrade Compatibility

- `moq_social` is an independent DNA with its own hash, leaving `moq_directory`'s DNA hash untouched (`uhC0kGcz8Qkz4EG5iWZAHimDo1GBpSZm6F5KTJ2oSPCNkOKPCOKs1`).
- Existing users keep their `AgentPubKey` and `moq_directory` `CellId` and source chain intact.
- **Fresh installations:** Install the combined two-role manifest `dnas/moq_social/workdir/happ-combined.yaml` (roles `moq_directory` + `moq_social`) under one installed app ID (e.g. `holochain_moq`) and launch `holochain-moq-app-web --app-id holochain_moq`.
- **Existing `moq_directory` installations (verified on a disposable conductor in `social_dna::existing_directory_install_adds_social_app_preserving_identity_and_data`):**
  1. Do **not** uninstall or modify the existing `moq_directory` app.
  2. Read the user's existing `AgentPubKey` from `moq_directory`.
  3. Install `dnas/moq_social/workdir/moq_social.dna` as a separate installed app (`--app-id moq_social`) specifying the **same `AgentPubKey`**.
  4. Enable the `moq_social` app.
  5. Launch `holochain-moq-app-web --app-id moq_directory --social-app-id moq_social --social-role <role>`.
  6. `crates/hdk-bridge` authorizes signing credentials per cell for both `moq_directory` and `moq_social`; both cells share the same `AgentPubKey` and survive conductor restarts.

## 7. Build & Test Commands

```bash
./scripts/build-social-dna.sh
cargo test -p holochain-moq-e2e --test social_dna -- --test-threads=1
cargo test -p holochain-moq-e2e --test dna_sweettest -- --test-threads=1
cargo test -p holochain-moq-e2e --test boundaries
```
