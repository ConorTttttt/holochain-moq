# Admission v2 Specification

## REVISION 2 (AUTHORITATIVE; 2026-12-05, after owner decisions OD-1..OD-7)
Where this revision conflicts with the original text further below (§1-§14, retained for history), **Revision 2 governs**. Labels: **[SV]** source-verified; **[UV]** unverified; **[P]** proposed; **[DEF]** engineering default pending benchmark (not a measurement). Paths are relative to the implementation worktree (Sprint 2.5 convergence base `e169df2`) unless prefixed `REG/` (cargo registry).

### R0 Owner decisions applied
OD-1 owned QUIC endpoint wrapper approved (same quinn/rustls/web-transport/moq-transport stack, no new transport). OD-2 **no legacy v1 anywhere in production**: no flag, no rollback path, no migration window, no silent downgrade; mixed-version private connections fail closed with an actionable error. OD-3 deferred: **original §11 (relay issuer certificates) is withdrawn from this scope**; no relay issuer signing through the admission-labelled function; no coordinator/DNA change. OD-4/OD-5: no relay revocation or capability refresh implementation. OD-6: standards-first for any later token format (CAT evaluation), no permanent custom relay capability format. OD-7: dependency upgrades are investigation only.

### R1 Scope and invariants
Direct viewer→publisher admission only. `crates/protocol`, the DNA, the zome `sign_admission_proof` and `HolochainPeerDirectory::sign_admission_proof` are unchanged: the zome signs `ADMISSION_CONTEXT_v1 ‖ session_id(16) ‖ challenge(32) ‖ agent_raw(32)` [SV `dna/coordinator/src/lib.rs:334-350`, `crates/protocol/src/admission.rs:43,176-187`]; v2 changes only what the 32-byte challenge contains. All v2 code lives in `crates/realtime` (no Holochain dependency, rule 13). The owned wrapper **replaces** every use of `moq_native_ietf::{quic,tls}` in `crates/realtime/src/{live,subscribe,publish}.rs` in the same change, so there is exactly one realtime transport (rule 17). Public sessions behave exactly as today.

### R2 One QUIC connection, exactly one WebTransport session
Pinned web-transport-quinn accepts one CONNECT per connection (`connect.rs:42-56`); `SessionAccept::decode_bi` ignores a bidirectional stream whose first frame is not WEBTRANSPORT and rejects other session ids with `UnknownSession` (`session.rs:697-704,765-784`) [SV, REG/web-transport-quinn-0.11.12]. **Decision:** enforce one session per connection in the wrapper and bind the exporter to the connection plus transport mode. The wrapper (a) runs at most one `accept`/`respond` per connection; (b) builds `ChannelBinding` from the same `quinn::Connection` it wraps into the session, returning both together so no API can pair an exporter with another session; (c) uses `Session::raw` for raw-QUIC mode; (d) bounds extra streams by R10. Exporter context = one mode byte (`0x01` WebTransport/ALPN h3, `0x02` raw QUIC/ALPN moqt-16); a mode mismatch yields different exporters and fails closed.

### R3 TLS requirements
- TLS 1.3 only; every connection performs a fresh authenticated handshake against the pinned certificate; the exporter is read only after the handshake completed and an error means refuse. Never `into_0rtt`. Proofs travel on 1-RTT streams.
- quinn's own defaults enable early data (`REG/quinn-proto-0.11.14/src/crypto/rustls.rs:306,351,487` [SV]); the wrapper therefore builds its own rustls configs and converts with `TryFrom`.
- Server: `max_early_data_size = 0`, `send_tls13_tickets = 0`, `session_storage = NoServerSessionStorage`, ticketer `NeverProducesTickets`, default no-op key logger. Client: `enable_early_data = false`, resumption disabled (exact constructor name [UV]), default no-op key logger, existing `PinnedFingerprintVerifier`.
- Resumption is forbidden: a resumed handshake presents no certificate, so the pinned verifier might not run [UV rustls behaviour]; v2 requires fresh pin verification per connection (matches `crates/node/src/reconnect.rs:4-7` [SV]).
- No client authentication; viewer identity comes only from the proof.

### R4 Constants, versions, byte layout
`BINDING_LABEL_V2 = "holochain-moq/admission-binding/v2"` (34 bytes); `EXPORTER_LABEL_V2 = "EXPORTER-holochain-moq-admission-v2"` with context `[mode]`, 32 bytes; `ROLE_DIRECT = 0x01` (0x02, 0x03 reserved, refused now); `FRESHNESS_EXPORTER = 0x01` (all other values refused; the nonce design is dropped); `WIRE_VERSION_V2 = 2`; `KIND_ADMISSION_PROOF_V2 = 3` (kind 1 stays keyframe request [SV `crates/realtime/src/admission.rs:70`]; kind 2 retired and refused).
```
binding = SHA-256( BINDING_LABEL_V2 ‖ 0x00 ‖ role(1) ‖ freshness_mode(1) ‖ verifier_fp(32) ‖ exporter(32) ‖ session_id(16) ‖ agent_raw(32) )
challenge := binding          signed bytes (unchanged zome) = ADMISSION_CONTEXT_v1 ‖ session_id ‖ binding ‖ agent_raw
wire (153 bytes, group 0, first object on the reverse control track):
  0 version=2 | 1 kind=3 | 2 role=0x01 | 3 freshness_mode=0x01 | 4..57 agent (ASCII AgentPubKeyB64, 53) | 57..89 verifier_fp (32) | 89..153 signature (64)
```
Decoder: byte 0 == 1 → `UnsupportedVersion{legacy_v1:true}`; byte 0 ∉ {1,2} → `UnsupportedVersion{legacy_v1:false}`; version 2 with wrong length/kind → `Malformed`. No fallback, no negotiation. v1/v2 challenge disjointness: v1 hashes a connection-id string, v2's hash input starts with the 34-byte label [P; hex-ness of the v1 string UV].

### R5 Viewer algorithm (identity checked before signing)
`HolochainPeerDirectory::local()` returns `caller.local_agent()` [SV `crates/hdk-bridge/src/lib.rs:253-255`] and already verifies the signer-returned agent after signing (`:283-292`). Add a host-side accessor `local_agent()` (no zome or signing change) [P]. New type `AdmissionIdentity { agent, signer }` replaces the `(AppSessionId, AdmissionSigner)` pair of `with_admission_proof`. Steps: (1) require a `PinnedConnection`, else `AdmissionSetupError::Unpinned`, nothing sent; (2) parse own agent to raw key with the existing public `agent_verifying_key`; (3) verifier_fp = fingerprint of the certificate actually presented (`quinn::Connection::peer_identity()`), must equal the pin else `PinMismatch`; (4) take the exporter from the binding struct and compute the binding; (5) call the signer; (6) returned agent must equal `identity.agent` else `IdentityMismatch` (terminal, nothing sent); (7) self-verify with unchanged `verify_proof`, failure → `SelfVerifyFailed` (terminal, nothing sent); (8) write the 153-byte object as group 0 and announce the control namespace concurrently, preserving the existing deadlock-avoiding order (`subscribe.rs:217-258` in the pre-convergence base; re-read the converged file).

### R6 Pinning in the type system
Client built only with `ClientEndpoint::new_pinned(expected)`; the unpinned constructor (`disable_verify`, `subscribe.rs:75`) moves behind `#[cfg(any(test, feature = "test-insecure"))]`. `PinnedConnection { verified_peer: VerifiedPeer, … }` where `VerifiedPeer` has a private constructor used only by the wrapper after checking the presented certificate. Proof presentation takes `&PinnedConnection`: an unpinned connection cannot produce a proof by construction.

### R7 Publisher algorithm (fail closed)
States: `ACCEPTED(permit, deadline) → HANDSHAKE → MOQ_SETUP → (Public) register PublicViewer → SERVING | (Private) AWAIT_PROOF → VERIFY → REGISTER(Admitted) → SERVING`; any failure/deadline → `REFUSED → CLOSED`; `SERVING → REVOKED/POLICY_CHANGED → CLOSED`. VERIFY, in order and all before any `publish_namespace` or `serve_control`: exactly one control object within `ADMISSION_DEADLINE`, ≤153 bytes; decode; role and mode 0x01; `verifier_fp == own fingerprint` else `WrongVerifier` and a redacted `possible_forwarding` log; compute binding from the **server's** exporter and fingerprint; unchanged `verify_proof`; then REGISTER (R8). Existing v1 gating that nothing is reachable before admission is preserved (`live.rs:329-376`). After admission `serve_control` rejects any kind-2 or kind-3 object.

### R8 Registry, races, revocation, policy transitions
`SessionAccess` (pull closure read once per connection, `live.rs:68-73,331`) cannot revoke connected viewers and is replaced by `AccessControl` (`std::sync::Mutex<RegistryState>`, never held across `.await`): `epoch`, `policy: Public | Private(BTreeSet<AgentPubKeyB64>)`, `self_agent` always allowed, `sessions: HashMap<ConnSeq, Entry{kind: PublicViewer|Admitted{agent}, epoch, closer}>`. Discipline: cryptographic verification runs **outside** the lock; `register` takes the lock, re-checks membership against the **current** policy, inserts with the current epoch, releases, and only then does `publish_namespace` run; `set_policy` takes the lock, swaps policy, increments epoch, collects failing entries, releases, then closes each (synchronous `close`). **Guarantee:** for any concurrent `register`/`set_policy`, either registration saw the new policy or `set_policy` saw the entry and closes it; no session stays admitted from a stale snapshot.
| From → To | Effect on connected sessions | Close code |
|---|---|---|
| Public → Private | close every PublicViewer | 0x4147 `ACCESS_POLICY_CHANGED` (retryable; the viewer reconnects and runs v2 if it has an identity, otherwise gets 0x4144) |
| Private → Private, agent removed | close removed agents | 0x4144 `hm-admission/revoked` (terminal) |
| Private → Public | admitted sessions kept | none |
| Same set | no-op, epoch still increments | none |
Acceptance bound [DEF]: closes are issued before `set_policy` returns; the revoked viewer receives no objects after the revocation mark beyond those in flight (one loopback RTT) and none 1 s after return. `Sharer::set_allowed` (`crates/screenshare/src/lib.rs:244` [SV]) calls `set_policy`.

### R9 Errors, close codes, reconnect classification
| Code | Name | Class | Fixed reason tokens (never echo peer data) |
|---|---|---|---|
| 0x4144 | ADMISSION_REFUSED (existing, `admission.rs:92` [SV]) | terminal | `hm-admission/{not-allowed,invalid-proof,wrong-verifier,v1-unsupported,version-unsupported,revoked}` |
| 0x4145 | ADMISSION_EXPIRED | reserved, unused here | n/a |
| 0x4146 | PREADMISSION_OVERLOAD | retryable | `hm-admission/{overload,deadline}` |
| 0x4147 | ACCESS_POLICY_CHANGED | retryable | `hm-admission/policy-changed` |
Viewer classification: extend `is_refusal_close` (`subscribe.rs:574-583`) to read code and reason in both WebTransport and raw-QUIC modes (raw-QUIC surfacing of the code is UV; test both). 0x4144 → `AdmissionRefused{reason}` (keep `is_admission_refused()`); 0x4146/0x4147 → `TransportLost` with typed `RetryableAdmission{code}` (reconnect.rs reconnects only when `is_transport_lost`, `:362`); local `AdmissionSetupError` variants (Unpinned, PinMismatch, IdentityMismatch, SelfVerifyFailed, MalformedOwnAgent, ExporterUnavailable) are not `TransportLost` and are terminal (`ReconnectError::Subscription`, `:370-374`); signer/conductor failures stay retryable as today. No structural change to `reconnect.rs`; `RetryPolicy` has no jitter (`:85-95`), left as a follow-up.
User-facing text (v2 viewer): 0x4144 without an `hm-admission/` token (an old publisher sends "admission refused", `crates/realtime/src/admission.rs:93`) → "Admission refused. The publisher may be running an older version without secure admission (v2). Ask them to upgrade."; `not-allowed` → "You are not on this session's allowed list."; `revoked` → "Your access to this session was removed by the publisher."; `invalid-proof`/`wrong-verifier` → "Admission failed: secure identity check did not match this publisher." An old v1 viewer against a v2 publisher sees only its generic refusal text and stops retrying (code 0x4144).

### R10 Bounded pre-admission resources (all [DEF], engineering defaults, not measurements)
| Parameter | Default | Where |
|---|---|---|
| `MAX_PENDING_HANDSHAKES` | 256 | owned accept loop, counted when `Endpoint::accept()` yields `Incoming`, before `Incoming::accept()`; over limit → `Incoming::refuse()` |
| `RETRY_THRESHOLD` | 64 pending | when reached and the address is not validated → `Incoming::retry()` |
| quinn `max_incoming`, `incoming_buffer_size(_total)` | 256, 16 KiB / 4 MiB | `ServerConfig` |
| `HANDSHAKE_DEADLINE` | 3 s | QUIC + TLS + WebTransport CONNECT |
| `ADMISSION_DEADLINE` | 5 s from `Incoming` to REGISTER | replaces `AUTH_TIMEOUT` (`admission.rs:81`); also covers `Session::accept`, which has no timeout today (`live.rs:312-315`) |
| `MAX_PREADMISSION_SESSIONS` | 128 | separate pool; public viewers also pass through it until MoQ setup completes |
| per-source | 8 per IPv4, 8 per IPv6 /64 | from the `Incoming` remote address |
| `MAX_ADMITTED_SESSIONS` | 1024 (existing, `live.rs:513`) | exhaustion → 0x4146 |
| receive windows (publisher) | 256 KiB / 64 KiB per stream | quinn defaults [UV]; viewer→publisher traffic is control only |
| pre-admission stream limits | bidi 4, uni 8, raised after REGISTER | MoQ setup fit is [UV]; tune by test |
| `MAX_PROOF_OBJECT_BYTES` / control objects before admission | 153 / 1 | |
A RAII `PreAdmissionPermit` holds the aggregate and per-source slots, converts to `AdmittedPermit` at REGISTER, and releases on drop.

### R11 TLS key logging
moq-native-ietf sets `KeyLogFile::new()` unconditionally (`REG/moq-native-ietf-0.10.0/src/quic.rs:315,621` [SV]); rustls writes keys whenever `SSLKEYLOGFILE` is set (`REG/rustls-0.23.45/src/key_log_file.rs:80-96` [SV]). The owned wrapper builds its own configs and never installs `KeyLogFile` in any build. Development key logging may exist only as an explicit, documented opt-in (a Cargo feature that is off by default and absent from release profiles; never an environment variable alone). Release builds additionally refuse to start if `SSLKEYLOGFILE` is set. No reliance on process-wide `remove_var` as the permanent solution.

### R12 Replay
Delete `RECENT_CHALLENGES_CAP`, `seen_challenges`, `claim_challenge` (`live.rs:76,87,91-101,662`). Replay protection = exporter + verifier-fingerprint binding + per-connection `proof_consumed` flag. No global replay state.

### R13 Removing v1 from production
Delete `challenge_from_connection_id`, v1 `encode_proof`/`decode_proof` (and their re-exports, `lib.rs:21-22`), the `connection_id` plumbing in `subscribe.rs`, the v1 `admit`/`read_one_proof` paths in `live.rs:649-677`, and the `AUTH_TIMEOUT` export. Keep `AdmissionRefused`, `is_admission_refused`, `ADMISSION_REFUSED_CODE` and the protocol-crate `ADMISSION_CONTEXT`, `signing_payload`, `verify_proof`. A v1 encoder may exist only under `#[cfg(test)]`/`tests/support` to prove rejection. Existing tests in `crates/realtime/tests/admission.rs` are **ported** to v2, never deleted or weakened.

### R14 Diagnostic redaction
`Exporter`, `Binding`, `ProofBytes`, `Signature` are newtypes whose `Debug` is `"<redacted>"`, with no `Display`/`Serialize`. Errors carry enums or fixed tokens, never bytes; no peer bytes in anyhow contexts. Logs may include `ConnSeq`, remote address, refusal token, first 8 hex chars of a fingerprint, and the agent key at `debug` only. Never log exporter, binding, signature, proof, key material, or the full allowlist at info or above. Close reasons use only fixed tokens. qlog/mlog stay disabled; the wrapper exposes no qlog directory.

### R15 Interface split (one transport owner, one admission owner)
Transport wrapper (only code touching quinn/rustls/web-transport-quinn): `crates/realtime/src/quic_transport.rs` exposing `TransportMode`, `Exporter`, `ChannelBinding`, `VerifiedPeer`, `PreAdmissionLimits`, `SessionCloser`, `PreAdmissionPermit/AdmittedPermit`, `AcceptedSession`, `ServerEndpoint::{bind,local_addr,identity,accept}`, `PinnedConnection`, `ClientEndpoint::{new_pinned,connect}` (full signatures in the sprint worktree interface notes). Admission owner (`admission.rs`, `live.rs`/`subscribe.rs` call sites; consumes only the wrapper API; never builds quinn/rustls objects): `AdmissionIdentity`, `binding_v2`, `encode_proof_v2`, `decode_proof_v2`, `present_proof`, `admit_v2`, `Refusal`, `RefusalReason`, `AccessControl`/`AccessPolicy`, `RegisteredSession`; downstream: `MoqLivePublication::bind_with_access_control`, `MoqSubscribeNode::with_admission_proof(session_id, AdmissionIdentity)`, `Sharer::set_allowed → set_policy`, host signer builders pass `local_agent()`.

### R16 Adversarial and regression tests (loopback, synthetic media, real pinned stack where possible)
`forwarded_proof_rejected`; `wrong_exporter_rejected`; `wrong_verifier_fp_rejected`; `v1_proof_refused_with_token`; `unknown_version_refused`; `v2_viewer_vs_v1_publisher_shows_upgrade_hint`; `unpinned_cannot_present` (compile-fail/doc test plus runtime); `identity_mismatch_terminal_no_send`; `self_verify_failure_terminal`; `single_proof_per_connection`; `keyframe_before_proof_refused`; `no_0rtt_no_resumption`; `keylog_refused` / `keylog_disabled_by_default`; `second_connect_ignored`; `mode_mismatch_fails_closed`; `preadmission_pool_isolated`; `per_ip_and_v6_64_caps`; `pending_handshake_cap_and_retry`; `deadline_covers_setup` (0x4146); `register_vs_set_policy_race` (1000 interleavings, no admitted-but-revoked survivor); `revoke_active_viewer_no_media_after_1s`; `public_to_private_closes_public_viewers_0x4147`; `private_to_public_keeps_admitted`; `close_code_classified_both_modes`; `public_session_zero_overhead`; AV1/Opus delivery, recovery and reconnect regressions; `zero_holochain_calls_after_admission`; `redaction_debug_and_logs`; `dna_hash_unchanged`. Unit tests are not described as transport verification.

### R17 Contradictions corrected in this revision
Original §3 "Design 2 nonce", §7 `LEGACY_V1_ACCEPT`, §9 `MAX_ADMISSION_AGE`/0x4145 (reserved), test 5 (`v1_accept_flag_logged`, deleted), §11 relay capabilities (deferred under OD-3/4/5/6; the format sketch is NOT a commitment and the relay will use a standards-first token evaluation), and the exporter context "empty" (now the mode byte) are superseded. Remaining unverified: raw-QUIC close-code surfacing; rustls disabled-resumption constructor name and whether resumption skips the verifier; whether rustls refuses export during the handshake; `local_agent` vs `agent_initial_pubkey` equality; hex-ness of the v1 connection-id string; MoQ setup within pre-admission stream limits; quinn default windows; exact moq-transport `Transport` type path; whether quinn abandons unsent data on close.

---
# ORIGINAL TEXT (superseded where it conflicts with Revision 2)

# Admission v2 Specification (original, and D-1 relay capabilities)

**Status: PROPOSED specification. Nothing is implemented in this branch. Nothing was built, run or exploited.**
Labels: **[SV]** source-verified (file:line read); **[UV]** unverified; **[P]** proposed design. Parameters marked **TBD-B** are to be set from benchmarks; no values are invented here.
Priority: F-01 (NETWORK-THREAT-MODEL.md) is treated as P0. The same defect exists in the Sprint 2.5 convergence branch (reported by the owner; not independently inspected here).

## 1. Problem restated
v1 challenge = SHA-256 of the hex string of the QUIC original destination connection ID [SV `crates/realtime/src/admission.rs:110-117`, moq-native-ietf `quic.rs:441-442`]. The client picks that value [SV `quic.rs:631-639`; RFC 9000 s7.2 "unpredictable value", FETCHED]. The signed payload is `ADMISSION_CONTEXT_v1 ‖ session_id(16) ‖ challenge(32) ‖ agent_raw(32)` [SV `crates/protocol/src/admission.rs:172-187`] and names no verifier. A party that receives a viewer's proof can replay it to the real publisher by reusing the DCID (analysis from code; **not demonstrated**). A client-chosen connection id must never be treated as a cryptographic challenge in v2.

## 2. What can and cannot change without touching the DNA
- The zome takes `{session_id, challenge: [u8;32]}`, builds the payload itself and calls `sign_raw` with the agent's own key [SV `dna/coordinator/src/lib.rs:334-349`, `crates/protocol/src/admission.rs:48,61-77`]. The caller controls only the 32 challenge bytes.
- The host signer type already accepts any 32 bytes [SV `crates/realtime/src/subscribe.rs:51,700`; `crates/hdk-bridge/src/lib.rs:269-290`; `crates/app-web/src/main.rs:155-166`].
- **v2 therefore carries a versioned binding hash in the existing 32-byte challenge. The zome, the outer signing context and the agent identities are unchanged.** [P]
- The integrity zome depends on `holochain-moq-protocol` (`dna/integrity/Cargo.toml:15`) [SV], so editing `crates/protocol` might change the compiled integrity wasm and thus the DNA hash (dead-code elimination effect [UV]). **Rule: all v2 code goes in `crates/realtime` and a future `crates/relay`; `crates/protocol` is not modified; `verify_proof` is reused unchanged.** A test compares DNA hashes before and after.
- Existing built artefact `dna/workdir/moq_directory.dna` exists; its hash was not computed.

## 3. Freshness: design choice
| | Design 1: TLS exporter | Design 2: publisher nonce |
|---|---|---|
| Mechanism | `E = Exporter(label, "", 32)` per RFC 8446 s7.5 / RFC 5705 (FETCHED) on both ends | publisher sends random nonce on a pre-MoQ uni stream |
| Availability | quinn 0.11.9 `connection.rs:605`, quinn-proto `crypto/rustls.rs:201`, rustls 0.23.45 `quic.rs:116` [SV]; not executed | works with today's crates |
| Blocker | `web_transport::Session` hides the quinn session (`web-transport-0.10.9/src/quinn.rs:109-110`) [SV]; **needs an owned endpoint wrapper** that builds `web_transport_quinn::Session` (derefs to `quinn::Connection`, `session.rs:532`) and converts with the public `From` impl (`quinn.rs:188`) [SV] | stream-ordering hazard: moq-transport `run_streams` takes every incoming uni stream once running (`session/mod.rs:1443-1452`) [SV]; WebTransport-mode behaviour [UV]; per-connection state; extra viewer wait |
| Binds to channel | yes | no |
| Side benefits | same wrapper fixes key logging, pending-handshake caps, Retry | none |

**Recommendation [P]: Design 1 (exporter + verifier fingerprint, mandatory), via an owned endpoint wrapper in `crates/realtime`.** Use Design 2 only if the owner rejects the wrapper. Do not combine them: negotiating a mode creates a downgrade surface. A `freshness_mode` byte is reserved (0x01 exporter, 0x02 nonce) so Design 2 can be added later without a new context label.
Owner decision needed: approval for the wrapper (quinn becomes a direct dependency of `crates/realtime`; it is already in Cargo.lock) (OD-1).

The verifier fingerprint is what stops forwarding: a forwarder X holds a different certificate from the publisher, the viewer pins X's, so the proof it signs names X's fingerprint and the real publisher refuses it. Exporter binding adds per-connection freshness and removes the need for a global replay cache.

## 4. Byte-exact definitions [P]
Constants: `BINDING_LABEL_V2 = "holochain-moq/admission-binding/v2"`; `EXPORTER_LABEL_V2 = "EXPORTER-holochain-moq-admission-v2"` (context empty, 32 bytes); roles `0x01` direct publisher, `0x02` relay, `0x03` publisher-to-relay; modes `0x01` exporter, `0x02` nonce (reserved). Outer signature context stays `ADMISSION_CONTEXT_v1`.
```
binding = SHA-256( BINDING_LABEL_V2 ‖ 0x00 ‖ role(1) ‖ freshness_mode(1)
                   ‖ verifier_fp(32) ‖ freshness(32) ‖ session_id(16) ‖ agent_raw(32) )
signed payload (made by the unchanged zome)
        = ADMISSION_CONTEXT_v1 ‖ session_id(16) ‖ binding(32) ‖ agent_raw(32)
```
Wire object (first and only pre-admission object on the existing reverse control track):
```
0   1  wire_version = 2
1   1  kind = 3 (ADMISSION_PROOF_V2)      (1 = keyframe request, 2 = v1 proof)
2   1  role
3   1  freshness_mode
4   53 agent (ASCII AgentPubKeyB64)
57  32 verifier_fp (the fingerprint the viewer pinned)
89  64 signature            total 153 bytes, exact length required
```
v1 (119 bytes) and keyframe (10 bytes) objects differ in length and kind, so decoders stay mutually exclusive [SV v1 sizes `crates/realtime/src/admission.rs:119-157`].
v1/v2 confusion: a v1 challenge hashes a connection-id hex string; a v2 binding hashes input starting with the 34-byte label plus 0x00; the input sets are disjoint barring a SHA-256 collision [P reasoning; that the id string is hex is UV].

## 5. Algorithms [P]
**Viewer:** (1) connect with a pinned verifier; a subscriber built with `disable_verify` (`subscribe.rs:74`) must never present a proof; (2) read `E`; (3) build `binding` with the pinned fingerprint and its own agent key (how the viewer learns its agent key before signing: [UV]; hdk-bridge returns the agent with the signature); (4) `sign(session_id, binding)`; (5) write the 153-byte object as group 0 on the control track, then announce the control namespace as v1 does (`subscribe.rs:214-258`); (6) wait for the content namespace.
**Publisher (fail closed; any error → REFUSED):** (1) compute `E` at QUIC establishment, refuse on failure; (2) start `ADMISSION_DEADLINE` from QUIC accept; (3) complete MoQ setup inside it; (4) read the allowlist fresh (`live.rs:331`); public sessions are served as today with no v2 overhead; (5) read exactly one object within the deadline, exactly 153 bytes with version 2, kind 3; v1 proofs are refused (§7); (6) role == 0x01 and mode == 0x01; (7) `verifier_fp` equals own fingerprint, else refuse and log `possible_forwarding`; (8) agent is self or allowlisted (cheap check first); (9) recompute binding with own `E` and fingerprint; call `verify_proof` unchanged; (10) move from pre-admission pool to admitted pool and register `(agent, close handle, admitted_at)`; (11) only then `publish_namespace` and `serve_control`. No media, namespace, cached group or keyframe-hub access before ADMITTED (invariant preserved from `live.rs:329-376` [SV]).

State machine: `QUIC_ACCEPTED → MOQ_SETUP → (public) SERVING | (private) AWAIT_PROOF → ADMITTED → SERVING`; any state → `REFUSED → CLOSED` on deadline, invalid, wrong version, fingerprint mismatch or not allowed; `SERVING → REVOKED → CLOSED` on allowlist removal; `SERVING → EXPIRED → CLOSED` at `admitted_at + MAX_ADMISSION_AGE`.

## 6. Close codes
| Code | Name | Meaning |
|---|---|---|
| 0x4144 | ADMISSION_REFUSED (existing [SV `admission.rs:92`]) | terminal; invalid proof, not allowed, version unsupported, revoked; existing clients already stop retrying |
| 0x4145 | ADMISSION_EXPIRED (new) | re-authenticate; reconnect with jitter |
| 0x4146 | PREADMISSION_OVERLOAD (new) | deadline or pool exceeded; retryable with backoff, never terminal |

## 7. Downgrade, mixed versions, lifetime, replay
- v2 publishers refuse v1 proofs by default (0x4144, "admission v2 required"). **Accepting v1 is a downgrade hole**: any v1 viewer remains forwardable. A legacy flag, if ever used, must default off, be per-publisher, be logged on every use and be removed after a fixed release. Recommendation: no migration window (OD-2).
- A v2 viewer against a v1 publisher: the v1 decoder rejects 153 bytes and closes 0x4144; fail closed [P from decoder; test required].
- No version advertisement in the DHT (would touch `Session` in the protocol crate).
- Lifetime: one proof, one connection, before `ADMISSION_DEADLINE` (TBD-B, no more than the existing 5 s `AUTH_TIMEOUT`, `admission.rs:81`).
- Replace the global 4096-entry FIFO replay cache (`live.rs:75-101,662`) with a per-connection `proof_consumed` flag. Exporter binding makes cross-connection replay fail cryptographically, and there is no global state for attackers to flush (F-02).

## 8. Bounded pre-admission resources (values TBD-B)
`MAX_PENDING_HANDSHAKES` (today unbounded in moq-native-ietf `quic.rs:403-432` [SV]; enforceable only in the owned wrapper); `MAX_PREADMISSION_SESSIONS` (pool separate from the admitted pool, which keeps the 1024 cap `live.rs:513`); `MAX_PREADMISSION_PER_IP` and per-/64; `ADMISSION_DEADLINE` covering QUIC accept through MoQ setup and the proof (today `Session::accept` has no app timeout, `live.rs:312-315` [SV]); `MAX_CONTROL_OBJECTS_BEFORE_ADMISSION = 1`; `MAX_PROOF_BYTES = 153`; `RETRY_UNDER_LOAD_THRESHOLD` (QUIC Retry configuration today [UV]). Public sessions also occupy the pre-admission pool until MoQ setup completes.

## 9. Revocation of active sessions (F-04)
`Sharer::set_allowed` (`crates/screenshare/src/lib.rs:244` [SV]) must also notify the publication (change channel or `revoke_where(pred)` [P]); the publisher closes every no-longer-allowed agent with 0x4144 "admission revoked" within `REVOCATION_LATENCY` (TBD-B), and enforces `MAX_ADMISSION_AGE` (TBD-B) with 0x4145. Allowlist checks stay in memory with no Holochain call [SV `screenshare/src/lib.rs:136-138`].

## 10. TLS key logging (F-03)
moq-native-ietf sets `rustls::KeyLogFile::new()` unconditionally at server build (`quic.rs:315`) and on every client connect (`quic.rs:621`) with no configuration switch [SV]; `KeyLogFile::new()` reads `SSLKEYLOGFILE` when called (`rustls-0.23.45/src/key_log_file.rs:80-96` [SV]).
Options: (a) remove the variable at the start of `main` before threads start (fragile; `remove_var` is unsafe under edition 2024) and refuse to start in release if set; (b) owned endpoint wrapper installing rustls's no-op key logger (robust; shares work with §3); (c) vendored fork (maintenance cost). **Recommendation: (b), with (a) as an interim guard.** Test: with `SSLKEYLOGFILE` set, release builds write no file or refuse to start, client and server.

## 11. D-1 relay capabilities (owner direction adopted, specification [P])
Direction: Holochain-aware application services decide permissions; the publisher issues short-lived, narrowly scoped, verifiable capabilities; the relay verifies transport-relevant authorisation without Holochain semantics; zero Holochain calls on the realtime path; no Holochain dependencies in `realtime`, `protocol` or `relay`.
- **Root:** the publisher's raw Ed25519 AgentPubKey (decodable without holo_hash `crates/protocol/src/admission.rs:147-170` [SV]).
- **Namespace:** `"hm2/" ‖ hex(SHA-256("holochain-moq/relay-ns/v1" ‖ 0x00 ‖ root_raw ‖ session_id))`; only the root can authorise it (anti-squatting) and the namespace does not reveal the AgentPubKey.
- **Session issuer key:** ephemeral in-memory Ed25519 key, certified once per session per relay by the root; per-viewer capabilities are then issued locally with no lair or Holochain call.
- **Issuer certificate** (publisher→relay, 202 bytes): `"HMISS" ‖ ver=1 ‖ root_raw(32) ‖ issuer_pub(32) ‖ session_id(16) ‖ audience_fp(32) ‖ not_before u64 ms ‖ expires_at u64 ms ‖ min_epoch u32 ‖ root_sig(64)`; `inner = SHA-256("holochain-moq/relay-issuer/v1" ‖ 0x00 ‖ fields before root_sig)`; `root_sig` is the zome signature with `inner` in the challenge slot (works with no DNA change; reuses an admission-labelled outer context for a different purpose, which is sound because inner labels are disjoint but semantically awkward; long-term option: new coordinator function `sign_relay_issuer`, DNA-hash effect [UV]) (OD-3).
- **Viewer capability** (252 bytes): `"HMCAP" ‖ ver=1 ‖ alg=1 ‖ issuer_pub(32) ‖ audience_fp(32) ‖ ns_hash(32) ‖ session_id(16) ‖ subject_raw(32) ‖ rights(1: 0x01 SUBSCRIBE, 0x02 KEYFRAME_REQ; PUBLISH forbidden) ‖ epoch u32 ‖ not_before u64 ‖ expires_at u64 ‖ cap_id(16) ‖ issuer_sig(64)`; `issuer_sig = Ed25519(issuer_key, "holochain-moq/relay-capability/v1" ‖ 0x00 ‖ preceding fields)`.
- **Proof of possession:** an Admission v2 proof with `role=0x02`, `verifier_fp = relay fingerprint`, `E` from the viewer–relay connection; sent with the capability as `kind=4` (153 + 252 = 405 bytes). A stolen capability is useless without the viewer key; a proof for one relay fails at any other relay or the publisher.
- **Relay verification (fail closed, cheap first):** length/magic; `audience_fp` equals own fingerprint; `ns_hash`/`session_id` match a held issuer certificate; `issuer_pub` matches; `not_before ≤ now < expires_at` within `CAP_SKEW` and `≤ MAX_CAP_LIFETIME` (TBD-B); `epoch ≥ min_epoch`; cap_id/subject not revoked; rights sufficient; `issuer_sig`; `subject_raw` equals the proof agent and the proof verifies with role 0x02, own `E` and fingerprint; admit and enforce `MAX_SESSIONS_PER_CAP` (TBD-B). Namespace claim: same checks on the issuer certificate, derivation of `ns` from `root_raw` and `session_id`, publisher proof of issuer-key possession (role 0x03), operator quota.
- **Revocation:** short lifetimes plus epochs; publisher-signed `HMREV` (`"HMREV" ‖ ver ‖ issuer_pub ‖ ns_hash ‖ seq u64 ‖ min_epoch u32 ‖ n u16 ‖ n × tagged cap_id/subject ‖ issuer_sig`) carried as opaque signed bytes on a dedicated track in the publisher's namespace over its existing upstream connection (multiple tracks per namespace in the wrapper [UV]; rule-3 judgement, OD-4). The relay accepts only increasing `seq`, rechecks all admitted sessions and closes failures with 0x4144.
- **Delivery to viewers without Holochain on the realtime path:** initial capability fetched during setup through a Holochain-aware application service (e.g. `call_remote` to the publisher cell; whether it authenticates the caller [UV], else require a viewer signature over a publisher nonce); refresh by a background control-plane task before `expires_at − REFRESH_MARGIN`, off the media path (rule-2 judgement, OD-5). Rejected: forwarding capability requests through the relay (confused deputy).
- **Relationship to IETF work:** draft-ietf-moq-transport-23 defines an AUTHORIZATION_TOKEN setup option/parameter (0x03) with an alias cache and names Privacy Pass and Common Access Tokens (draft-ietf-moq-c4m-02) as schemes; relays "must check" token scope for namespace publishing, replay protection is the token scheme's job (FETCHED in part, RESEARCH-SOURCES.md). Whether the pinned moq-transport 0.16.2 parses token parameters is **UV** (OQ-5; relay-architect check pending). The format above is a custom envelope; mapping it to CAT is future work.

## 12. Isolated local adversarial regression tests [P]
Loopback only; synthetic sources; signer and directory test doubles.
| # | Name | Expected |
|---|---|---|
| 1 | `v2_forwarded_proof_rejected` (X with own cert relays V's proof to the real publisher reusing V's DCID) | 0x4144, `possible_forwarding`, no namespace announced |
| 2 | `v2_proof_wrong_exporter_rejected` | refused |
| 3 | `v2_proof_wrong_verifier_fp_rejected` | refused |
| 4 | `v1_proof_refused_by_default` | 0x4144 "admission v2 required"; reconnect layer stops |
| 5 | `v1_accept_flag_logged` (only if a flag exists) | admitted and logged each time |
| 6 | `v2_viewer_vs_v1_publisher_fails_closed` | 0x4144, no media |
| 7 | `binding_domain_disjoint_from_v1` (unit) | v1 and v2 challenges differ for same inputs |
| 8 | `unpinned_subscriber_never_presents_proof` | no proof sent; error |
| 9 | `single_proof_per_connection` | second proof never evaluated |
| 10 | `keyframe_before_admission_ignored` | refused |
| 11 | `preadmission_pool_isolated` (fill pool with stalled clients, then allowlisted viewer) | viewer admitted within budget; stalled closed 0x4146 |
| 12 | `per_ip_cap_enforced` | excess 0x4146 |
| 13 | `pending_handshake_cap` | memory under budget; Retry above threshold |
| 14 | `deadline_covers_moq_setup` (QUIC done, no CLIENT_SETUP) | closed at deadline |
| 15 | `revoke_active_viewer` | removed viewer closed, other keeps media, reconnect refused |
| 16 | `admission_max_age` | 0x4145; viewer re-proves and resumes |
| 17 | `public_session_zero_overhead` | behaviour identical to v1 public tests |
| 18 | `keylog_disabled_release` | no file or startup refusal, client and server |
| 19 | `zero_holochain_calls_after_admission` | exactly one sign call per attempt; none during media/recovery |
| 20-28 | capability tests: wrong audience, expired/not-yet-valid, stolen without key, role-0x01 proof with capability, forged issuer, wrong root for namespace, epoch revocation, `HMREV` replay/rollback/bad signature, per-capability session limit | all refused / closed as specified |
| 29 | `relay_no_holochain_dependency` (`cargo tree` on `realtime`, `protocol`, `relay`) | no hdk/holochain/holo_hash |
| 30 | `dna_hash_unchanged` (build DNA before/after) | identical hash |

## 13. Decisions for the owner
OD-1 approve the owned QUIC endpoint wrapper (quinn becomes a direct realtime dependency). OD-2 no legacy-v1 window (recommended). OD-3 reuse the v1-labelled zome signature for issuer certificates, or add a coordinator function (verify DNA hash). OD-4 rule-3 ruling on opaque `HMREV` bytes on a MoQ track. OD-5 rule-2 ruling on background capability refresh via Holochain.

## 14. Unverified items
CID string is hex; uni-stream ordering in WebTransport mode; multiple tracks per namespace; `call_remote` caller authentication; coordinator-only change leaves DNA hash unchanged; dead-code elimination of protocol admission code in integrity wasm; how the viewer obtains its own agent key before signing; QUIC Retry configured today; exporter runtime behaviour; whether Sprint 2.5 has the identical code (owner-reported).

---
## NF-0 runtime findings feeding Revision 2 (RUNTIME-VERIFIED in the implementation worktree, test `nf0_transport_evidence`)
- `https://` dial: ALPN h3 + WebTransport CONNECT protocol `moqt-16` on both ends; raw `moqt://` dial: raw QUIC ALPN `moqt-16`; unsupported ALPNs (`moqt-15`, `hq-29`, `moq-00`) rejected with TLS alert 120. The client-chosen initial DCID equals the server's `ConnInfo.id` (the old code comment was wrong).
- Exporter: both ends of one connection agree; independent connections differ; different label/context differ; unavailable before handshake completion. Unreachable through moq-native's public path (`web_transport::Session` hides the connection).
- **Resumption (new finding, F-11):** the repo's current client uses rustls's default in-memory resumption cache and the server issues 2 tickets; the second connection resumed and the `PinnedFingerprintVerifier` was NOT invoked on it. A reconnect to the same server name with a different expected pin can therefore resume without a pin check. 0-RTT never happens (server `max_early_data_size=0`). Revision 2 R3 (resumption disabled on client and server) closes this; a regression test must prove the verifier runs on every connection.
- One WebTransport session per QUIC connection: SOURCE-VERIFIED only (no runtime test; would need `web-transport-quinn` as a dev-dependency).
- No Retry, `max_incoming` default 1<<16, idle timeout 10 s, keep-alive 4 s, BBR, 100 bidi + 100 uni streams, no rate limiting, key log unconditional.
- Wrapper feasibility: own `quinn::Endpoint`, `web_transport_quinn::Request::accept`/`Session::raw`, convert with `web_transport::Session::from`, hand to `moq_transport::session::Session::{connect,accept}_with_session_id`. Requires `web-transport-quinn` as a direct dependency (already in Cargo.lock at 0.11.12, must match moq-native's version).
