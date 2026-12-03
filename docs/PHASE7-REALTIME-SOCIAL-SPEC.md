# Phase 7 Specification — Authenticated Realtime Live Chat & Viewer Presence

**Status:** Specification only (deferred until existing integration, P0 security, and transport reliability gates are satisfied).

## 1. Core Architectural Invariants

1. **Zero DHT writes for ephemeral data:** Chat messages, chat deletions, typing indicators, temporary timeouts, and viewer presence heartbeats MUST NEVER be written to `moq_directory`, `moq_social`, or any Holochain DHT.
2. **No unrestricted capability grants or open remote-signal receivers:** All realtime social traffic is session-scoped and authenticated over the broadcaster's authorized realtime service (MoQ control/chat track over the existing pinned-TLS QUIC session).
3. **Broadcaster authority:** The broadcaster's live service is the single realtime enforcement point for a live session. Durable `moq_social` moderator/ban lists seed initial policy, but live moderation decisions are enforced immediately by the broadcaster without waiting for DHT gossip convergence.

## 2. Session Admission & Authenticated Sender Identity

- **Transport binding:** Chat and presence ride on dedicated session-scoped MoQ tracks (`chat/out`, `chat/in`, `presence`) inside the **same** QUIC/TLS session that already completed Stage 14F Ed25519 admission (`SignAdmissionProofInput` bound to `(session_id, connection_challenge)`).
- **Authenticated sender identity:** Because the QUIC connection is cryptographically bound to the viewer's verified `AgentPubKey` during admission, the broadcaster stamps `sender: AgentPubKey` from the connection's verified identity — **never** from a client-supplied field in the message payload!
- **Invite-only enforcement:** Private sessions (`Session.allowed = Some(...)`) deny both media AND chat/presence at the QUIC admission boundary before any track subscription is accepted.

## 3. Message Schema & Identity

Each chat message published by the broadcaster on `chat/out` carries:
- `session_id: Uuid` — prevents cross-session replay.
- `message_id: u64` — broadcaster-assigned monotonic sequence number (authoritative ordering & delete target).
- `client_nonce: [u8; 16]` — client-generated idempotency/replay token.
- `sender: AgentPubKeyB64` — broadcaster-stamped from authenticated QUIC connection.
- `sender_role: Broadcaster | Moderator | Viewer` — resolved from broadcaster's live policy table.
- `sent_at_ms: i64` — broadcaster monotonic/UTC timestamp.
- `body: String` — UTF-8, trimmed non-empty, `<= 500` bytes, no control characters (except `\n` if permitted, max 3 lines).

## 4. Replay Protection, Rate Limiting & Bounded Queues

- **Replay protection:** Broadcaster maintains a per-connection bounded LRU set (e.g., last 128 `client_nonce` values) and rejects duplicate `(connection_id, client_nonce)` submissions.
- **Per-sender rate limiting:** Token bucket per authenticated `AgentPubKey` (default: burst 3 messages, refill 1 message / 1.5 s; tightened when slow-mode is active, e.g. 1 message / `slow_mode_secs`). Excess messages return an explicit `RateLimited { retry_after_ms }` control frame without disconnecting; persistent flooding (`> 20` rejected frames / 10 s) closes the QUIC session.
- **Bounded queues & history:**
  - Broadcaster outbound chat fanout ring buffer: bounded to last `200` messages (drop-oldest; no durable persistence).
  - Per-subscriber outbound chat queue: bounded to `64` frames (drop-oldest on slow reader; never blocks publisher or media tracks).
  - Hard frame size cap: `2 KiB` per inbound chat/control frame before allocation/deserialization.

## 5. Moderation Authority, Live Bans, Timeouts & Revocation

- **Policy initialization:** On broadcast start, the broadcaster reads `get_moderators(me)` and `get_banned_users(me)` from `moq_social` to seed its in-memory `LiveModerationPolicy`.
- **Banned moderator precedence:** If an agent is in BOTH `moderators` and `banned`, **ban strictly takes precedence** and moderator privileges are denied.
- **Live enforcement actions (broadcaster-signed control events on `chat/out`):**
  - `DeleteMessage { message_id, actor }` — allowed by Broadcaster or active non-banned Moderator; removes message from fanout ring and emits tombstone event.
  - `TimeoutUser { target, duration_secs (1..=3600), actor }` — allowed by Broadcaster or active Moderator (cannot target Broadcaster or another Moderator); blocks `target` from sending chat until expiry.
  - `LiveBan { target, actor }` — Broadcaster-only (optionally also commits durable `ban_user` to `moq_social` asynchronously); **immediately** disconnects `target`'s active QUIC session (revoking both media and chat) and blocks reconnect admission!
  - `RevokeModerator { target }` — Broadcaster-only; **immediately** strips moderator privileges in `LiveModerationPolicy` (no waiting for DHT convergence) and updates `moq_social` asynchronously.

## 6. Viewer Presence & Counts

- Presence is derived **strictly** from active authenticated QUIC sessions on the broadcaster (`MoqLivePublication::stats().session_count()` deduplicated by verified `AgentPubKey`), NOT from client-claimed presence beacons or DHT heartbeats.
- Broadcaster emits a coalesced `PresenceSummary { viewer_count, updated_at_ms }` event at most once every `2 s` (bounded, O(1) payload).

## 7. Browser Bridge (`crates/app-web`)

- Dedicated authenticated WebSocket `GET /api/watch/chat` (same `guard.rs` + `moq-watch-token.<token>` admission as `/api/watch/video`).
- Never trusts caller-supplied `sender` in browser JSON; `app-web` forwards only `{ client_nonce, body }` over the authenticated QUIC session.
