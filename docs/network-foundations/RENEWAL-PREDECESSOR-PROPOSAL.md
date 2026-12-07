# Proposal (NOT IMPLEMENTED): naming the replaced connection during renewal

Status: proposal only. No wire, proof or crate change is made by this document. It needs separate owner approval.

## Why

Owner decision (Sprint 3.6): two independent tabs of one agent must never accidentally replace or terminate one another. The server therefore no longer evicts a "predecessor". `AccessControl` keeps `consumed_by` as accounting only (each old session grants at most one overlap or reserve exemption). Teardown of the replaced connection is the application's (`RenewingSubscription` drops it after the swap); the hard backstop is the natural `0x4145` expiry at the maximum admission age (default 15 min).

The cost: a renewing client cannot ask the server to release the old connection early, and the server cannot tell "tab B" from "tab A renewing". Worst case of accounting-only `consumed_by` with two tabs sharing a scope: tab B consumes tab A's renewal exemption, so A's renewal can be refused (`0x4146`-class overload, retryable) near the per-agent cap or the first-session reserve line. That degrades to break-before-make for A (A keeps serving until its own expiry or until the application drops it); it never closes anything. Proven in `access::scope_tests`.

## Proposed mechanism

Authenticated replacement naming. A renewal proof additionally binds the connection it replaces.

1. When session S1 is admitted the publisher returns nothing new. The viewer already knows S1's own TLS exporter value `E1` (same exporter API as the binding).
2. The renewal proof on S2 gains an optional field `replaces = SHA-256("hm-admission/replaces/v1" || 0x00 || E1)` (32 bytes), and the binding hash input gains `replaces` (zero bytes when absent):
   `binding = SHA-256(label || 0x00 || role || mode || verifier_fp || exporter || session_id || agent_raw || replaces)`.
3. The publisher keeps, per admitted session, `H1 = SHA-256("hm-admission/replaces/v1" || 0x00 || E1)` computed from ITS OWN exporter for S1. On S2 admission, if `replaces` equals the `H1` of a session of the SAME agent, SAME scope, in its renewal phase and not yet consumed, S2 consumes exactly that session (instead of the oldest). Only then may the server close S1 early, after the same bounded grace, and only on that authenticated link.

Proof object: version 2 stays valid with no `replaces` (153 bytes). A version 3 object (185 bytes, `replaces` appended) carries it. Alternative: a separate authenticated "replace" control message on S2 signed over `(E2 || H1)`; costs a second signature (a second zome call) so it is NOT preferred.

## Security consequences

- Replay: `E1` and `E2` are per-connection TLS exporters; a captured proof is useless on another connection. `replaces` is inside the signed binding, so it cannot be altered or added by a relay.
- Forged replace: to name S1 the client must know `E1`, which only S1's two endpoints know. Another tab (a different connection of the same agent) does not know `E1`. An attacker without the agent key cannot produce a proof at all. A compromised same-agent tab could still name its own sibling only if it learned `E1`; it cannot.
- DoS on another tab: eliminated by construction, since eviction requires knowledge of the victim connection's secret exporter. This is the property the owner wants.
- Signing-oracle impact: unchanged. The signer signs the same 32-byte challenge shape; no new zome call per renewal; the new input only enlarges what is hashed. The signer budget (8 per 60 s, 60 per hour per publisher+session) still bounds calls.

## v2 compatibility

Fail closed. A version 3 proof presented to a v2-only publisher is refused `0x4144` (unknown version); a v2 proof to a v3 publisher simply has no `replaces` and behaves exactly as today (accounting only, no eviction). The client chooses v3 only after the publisher advertises it (ALPN or a draft-14 setup parameter); an old publisher never sees v3. No downgrade can cause a close of a third party.

## Crates that would change

- `crates/protocol`: proof layout and binding input (version 3, `replaces`). Needs the protocol owner.
- `crates/realtime`: `admission.rs` (encode/verify, store `H1` per session), `access.rs` (consume by `H1`; optional early close), `renewal.rs` (send `replaces`), `quic_transport.rs` (expose the exporter value for `H1`).
- `crates/node`: none beyond version plumbing.
- `dna`, `dnas`, Holochain coordinator: none. Media layers: none.

## Open questions

Whether early close is wanted at all (the application already drops the old connection); the value would mostly be bounding overlap against a client that never drops it, which the 2x cap and natural expiry already bound.
