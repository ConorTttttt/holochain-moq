# Admission v2 Specification (and D-1 relay capabilities)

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
