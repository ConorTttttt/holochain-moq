# Realtime social protocol

The publisher is the live chat and presence authority for one broadcast session. The standalone Rust prototype implements that authority in memory. The proposed MoQ framing and browser bridge require a separate integration review. [Phase 7 starting specification](../PHASE7-REALTIME-SOCIAL-SPEC.md)

## Identity and policy

- Bind every social reader and writer to an already verified `AgentPubKey`, the publication session and the current access policy revision. The server stamps sender identity and live role. The adapter obtains identity from the reviewed Admission v2 connection registry.
- A private admission refusal denies media and social access. The published Admission v2 design permits anonymous public media. Public social operations require verified identities and remain disabled until the networking owner approves a compatible handoff. The viewer count describes authenticated social viewers and excludes the broadcaster.
- The publisher control plane reads the social DNA's existing `get_moderators` and `get_banned_users` functions before enabling social. Live bans and moderator revocations override later snapshots for the session. A ban outranks all viewer and moderator permissions. The owner cannot ban or time out their owner identity. Existing `ban_user` and `revoke_moderator` are available only through explicit durable control-plane actions.
- Connect once per verified transport context. Assign an opaque session-scoped connection handle in the social server and bind it to the transport context. Duplicate connections for the same verified identity share replay protection, quotas and timeouts. They contribute one viewer while any are active. A stale close or write uses a stale handle and cannot affect a replacement.
- Emit only a coalesced count at most once every two seconds. Count transitions on attach, detach, and revocation. A writer may include the latest count in the initial snapshot. On session end release handles, queues, history, presence, and policy state. The adapter cancels associated tasks. A new publication has a new session ID.

[Published Admission v2, revision 2](https://github.com/ConorTttttt/holochain-moq/blob/f043bd8439638bd711f452dc83fb2237462a5fdc/docs/networking/ADMISSION-V2-SPEC.md) · [Social coordinator](../../dnas/moq_social/coordinator/src/lib.rs)

## Proposed encoding

Use `chat/in`, `chat/out` and `presence` on the same direct admitted MoQ session. Transport mapping must preserve one ordered server stream per recipient for history changes. Every binary frame starts with an unsigned version byte (`1`), opcode byte, unsigned 16-bit payload length, and 16-byte publication session ID. All integers are big-endian. The declared payload must match the remaining bytes exactly. Cap every frame at 2,048 bytes including its header. Reject unknown opcodes, incorrect lengths and invalid UTF-8. Control frames use fixed-width operands. Validate bounds before allocation beyond the frame limit. The following assignments describe the proposed wire contract.

| Opcode | Direction | Payload |
| --- | --- | --- |
| `0x01` Submit | Viewer → publisher | Submission sequence `u64`, UTF-8 body as all remaining bytes |
| `0x02` Delete | Viewer → publisher | Publisher message ID `u64` |
| `0x03` Timeout | Viewer → publisher | Target 39-byte canonical agent key, duration seconds `u16` |
| `0x04` LiveBan | Broadcaster → publisher | Target 39-byte canonical agent key |
| `0x05` RevokeModerator | Broadcaster → publisher | Target 39-byte canonical agent key |
| `0x06` Resync | Viewer → publisher | Empty |
| `0x81` Chat | Publisher → viewer | ID `u64`, 39-byte sender key, role `u8` (owner 1, moderator 2, viewer 3), monotonic milliseconds since session start `u64`, UTF-8 body |
| `0x82` Deleted | Publisher → viewer | ID `u64`, 39-byte moderator or broadcaster key |
| `0x83` Presence | Publisher → viewer | Viewer count `u16`, monotonic milliseconds since session start `u64` |
| `0x84` SnapshotBegin | Publisher → viewer | Current count `u16`, number of Chat frames in the snapshot `u16`, next submission sequence `u64` (0 for exhausted) |
| `0x85` SnapshotEnd | Publisher → viewer | Empty |
| `0x86` Result | Publisher → viewer | Request opcode `u8`, status `u8`, detail `u64` |
| `0x87` ResyncRequired | Publisher → viewer | Empty. Discard incremental view and resync. |

A connection allows one outstanding social request. `Result` statuses are 0 success, 1 invalid input, 2 forbidden, 3 invalid submission, 4 rate-limited, 5 timed out, 6 message unavailable, 7 capacity, and 8 temporary service failure. Detail is the assigned message ID on successful submission, next expected sequence on invalid submission (0 for exhausted), retry delay in milliseconds on rate limit, or deadline in session-relative milliseconds on timeout. All other details are zero. Admission and terminal transport failure handling belongs to Admission v2. The state machine uses typed events and errors without a serializer. The adapter must define result/stream ordering and reject unknown control fields from the browser.

A server-assigned ID starts at 1 and increases across senders. A client submission sequence starts at 1 and belongs to the verified identity across all its connections. The server accepts exactly the next number. The welcome and stale-sequence response let clients coordinate after reconnect; the browser must ask the user to inspect current chat when an acknowledgement was lost, since it cannot safely infer whether a concurrent tab used the same sequence. Rate-limit, malformed-body and timeout rejections do not consume a sequence. The monotonic high-water mark replaces the Phase 7 random-nonce replay window and retains replay protection throughout the session with one integer. Direct pinned transport authenticates server events. A signed portable moderation event and any relay support would require separate design.

## State and retention

| State | Limit and transition |
| --- | --- |
| Text | At most 500 UTF-8 bytes before trim, at most three LF-separated lines, no other control characters, and non-empty after trim. |
| Submission rate | Burst 3 per verified identity. Refill 1 per 1,500 ms. Failed submissions do not reset earned credit. Transport applies independent ingress quotas for all frames. |
| Identity state | 1,024 identities for the session including the owner. Keep accepted sequence, rate and timeout across disconnect. Fail closed for a new identity if the table is full. |
| Subscriber state | 256 handles including one reserved owner slot with the owner offline, max 4 per identity. On reconnect replay the current authoritative snapshot and then subsequent live events. |
| History and queues | 200 retained chat messages and 64 queued events per recipient. An overflow clears that recipient's queue and fences incremental delivery until the recipient obtains a fresh snapshot. Other recipients continue. |
| Moderation | 1,024 entries each for durable moderators, durable bans, live bans and local moderator revocations. The publisher issues a tombstone when a retained message is deleted and removes all copies still in its history and recipient queues. Older messages expire out of the retained history. |
| Timeouts | 1–3,600 seconds. A timeout disables posting and moderation while active. A moderator may time out a viewer. The broadcaster may also time out a moderator. A shorter timeout cannot shorten an active one. |
| Persistence | Chat content, deletion, presence, and timeouts exist only in the active session. The publisher keeps durable ban and moderator changes in the existing social DNA only through authorized control-plane calls. |

A client stages a complete bounded snapshot and replaces the display atomically on SnapshotEnd. An incomplete snapshot is discarded. Apply a tombstone to any currently rendered matching message. A client should render at most 200 current messages and avoid durable chat caches. Deletion cannot retract a screenshot or other content previously copied by a viewer. [Realtime social threat model](REALTIME-SOCIAL-THREAT-MODEL.md)
