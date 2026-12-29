# Architectural Decisions

Format: ID, decision, alternatives, rationale, status (proposed/accepted).

_(populated from Gate B onward)_

## Gate A findings (2026-12-05)
- Existing implementation: direct-first P2P, TLS fingerprint pinning, Holochain discovery, admission proofs, reconnect. No relay server, no NAT traversal.
- Independently verified by lead: pinned ALPN `moqt-16`; iroh is a Holochain transitive dependency only.
- Reported, not independently verified: upstream support tables (Cloudflare), multipath RFC number, draft dates beyond fetched pages.
- Not executed: all repo tests.
- Constraint carried forward: no ICE/STUN or libp2p without a concrete missing capability (CLAUDE.md rules 11, 12).

## Gate B (2026-12-05) — integrated architecture, PROPOSED
- AD-1 Relay v1 = own simple relay on pinned moq-transport (option A), after OQ-1 resolved. Alternatives B-E in INTERNET-STREAMING-ARCHITECTURE.md §5.
- AD-2 Deterministic staged fallback S0-S6 (LAN, direct, relay, optional punch, backoff). Hole punching optional, relay path must always work.
- AD-3 Holochain holds only durable relay/endpoint metadata; all path state ephemeral.
- AD-4 v1 relays serve public streams. Private streams via relays are NOT confidential (relay sees plaintext); stay direct or use a relay the publisher trusts.
- AD-5 No new DNA change for stage 1 (static-config relays); RelayAdvertisement entry is a later, separate DNA change.
- AD-6 No libp2p/PeerKit/iroh; no TCP/443 second transport without approval (rule 17).
- Scalability: direct fanout is bandwidth-bound (~6-62 viewers on 10-100 Mbps uplinks); 1024 session cap makes 10000 viewers infeasible without a relay tier (about 20 edges). All estimates, no measurements.
- Dependency/protocol constraints: draft ambiguity (OQ-1), newer moq-transport (OQ-2), quinn multipath/NAT (OQ-3), auth-token support (OQ-5).

## Gate C (2026-12-05) — decisions after security review, PROPOSED
- AD-7 Path kinds split: Direct keeps publisher pinning; MoqRelay terminates TLS at the relay and needs signed objects (R-01) and, for private sessions, object encryption (R-02).
- AD-8 (SUPERSEDED by AD-15) Private sessions never use MoQ relays without E2E encryption or an explicit per-session opt-in to a named relay fingerprint. DHT-discovered relays never used for private sessions.
- AD-9 Admission v2 required before any relay (final form in ADMISSION-V2-SPEC.md: exporter + verifier fingerprint binding). Current admission is replayable (F-01).
- AD-10 Relay v1 limited to public streams labelled "relayed – unverified" until R-01 lands.
- AD-11 Relay selection seeds from a viewer-local secret, not session_id (R-05).
- AD-12 Relay discovery stages 1-2 need no DNA change; any relay directory is a separate DNA. Existing DNA integrity is not modified.
- AD-13 Allowlist exposure in the DHT (F-05) is a known defect to fix in a separate DNA/protocol task, not in this round.
- Pending human decision: D-1 (allowlist/token delivery to relays vs rule 3).

## Owner direction (2026-12-05, after PR #9) — ADOPTED
- AD-14 (D-1) Holochain-aware application services decide permissions; the publisher issues short-lived scoped capabilities; relays verify transport-relevant authorisation only; zero Holochain calls on the realtime path; no Holochain dependencies in realtime, protocol or relay.
- AD-15 Initial relay: public streams only; unauthenticated relayed media labelled unverified; **no private unencrypted relay delivery, even through a user-selected relay**. This supersedes AD-8's per-session opt-in.
- AD-16 Before building a relay, existing implementations were evaluated (MOQ-RELAY-ARCHITECTURE.md §7); build on pinned crates for NF-4, treat third-party relays as interop targets.
- AD-17 F-01 is P0. Admission v2 uses the existing 32-byte challenge slot with a versioned binding hash, requires no zome or DNA change if `crates/protocol` is untouched, and (recommended) requires an owned endpoint wrapper to reach the TLS exporter (OD-1).
- AD-18 Work is organised as NF-0..NF-7 with gates G1-G3 (NETWORK-FOUNDATIONS-SPRINT.md).

## Stage A owner decisions (2026-12-05) — ADOPTED
- AD-19 OD-1 approved: owned QUIC endpoint wrapper on the existing quinn/rustls/web-transport-quinn/moq-transport stack; no new QUIC stack or second transport. Requires `web-transport-quinn` as a direct dependency of `crates/realtime` (already in Cargo.lock at 0.11.12).
- AD-20 OD-2: Admission v2 replaces v1. No production legacy acceptance, flag, rollback or silent downgrade; mixed-version private connections fail closed with an actionable error.
- AD-21 OD-3 deferred: no relay issuer certificate signing through the admission-labelled function; no coordinator/DNA change. ADMISSION-V2-SPEC original §11 withdrawn from scope.
- AD-22 OD-4/OD-5 conditionally approved in principle (opaque signed ephemeral transport authorisation/revocation over MoQ; background control-plane refresh through Holochain); nothing implemented in Stage A.
- AD-23 OD-6 standards-first (evaluate CAT draft-ietf-moq-c4m and other IETF authorisation work; keep token encoding independent of the authorisation interface; no permanent custom relay capability format).
- AD-24 OD-7 dependency upgrades are investigation only; upgrade table in the implementation worktree's NF0-VERIFICATION.md.
- AD-25 Admission v2 Revision 2 (ADMISSION-V2-SPEC.md) is authoritative: one WebTransport session per QUIC connection, exporter context = transport-mode byte, resumption and 0-RTT disabled, pinned verifier runs on every connection, access registry with epoch for races/revocation, typed close codes 0x4144/0x4146/0x4147, no global replay cache.
- AD-26 Parent branch for implementation: `integration/sprint25-alpha2-convergence` (e169df2), because it carries the converged `subscribe.rs`/admission tests and reports Gate C approval; CI results were not available at selection time.

## Stage A outcome (2026-12-06)
- AD-27 Gate G1 passed for NF-0..NF-2 with residual risks (implementation PR #16). Receive windows, per-source limits and pre-admission pool sizes are engineering defaults pending benchmark.
- AD-28 Implementation base: `integration/sprint25-alpha2-convergence` (e169df2); parents unchanged at time of PR.
- AD-29 Next gating item before any relay or internet-facing use: real publisher-only memory measurement for pre-admission buffering, deterministic version of the impaired-link test, and an owner decision on wrapper API privacy (PinnedConnection fields).
