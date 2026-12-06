# Network Threat Model

Source: independent review by `moq-security-reviewer`; the lead re-verified F-01, F-03 and F-09 directly in source (see "Lead verification"). Items tagged [U] are unverified. Findings about the **current** implementation are F-xx; findings about the **proposed** relay design are R-xx. Nothing here was exploited or tested; evidence is by code reading.

## 1. Assets
Private media content; media integrity and authorship; the admission decision; AgentPubKeys and lair-held private keys; allowlists; viewing metadata (who watches whom, when, from which IP); publisher uplink and encoder; relay CPU, memory and bandwidth; the 1024 session slots; local conductor admin and app interfaces; the app-web control API.

## 2. Actors
Honest publisher and viewer; malicious allowlisted viewer; non-allowlisted remote peer; passive on-path observer; active on-path attacker; honest-but-curious relay operator; malicious or compromised relay; Sybil agent spamming the DHT; local process or user on the same host; malicious web page.

## 3. Trust boundaries
| ID | Boundary | Note |
|---|---|---|
| B1 | DHT ↔ client | authorship validated; content and freshness not trusted (`dna/integrity/src/lib.rs:34-36`) |
| B2 | viewer ↔ publisher over QUIC/TLS | pinned by fingerprint (`crates/realtime/src/identity.rs`) |
| B3 (new) | viewer ↔ relay ↔ publisher | two separate TLS sessions; the relay holds plaintext |
| B4 | process ↔ local conductor | admin on 127.0.0.1:4444 |
| B5 | browser/local process ↔ app-web | loopback HTTP, `guard.rs` |
| B6 | publisher in-memory allowlist ↔ durable DHT allowlist | |

## 4. STRIDE
| Category | Threat | Direct mode today | Proposed relay |
|---|---|---|---|
| Spoofing | viewer impersonation by forwarding a proof (F-01) | possible if a viewer can be induced to connect to a non-owner endpoint for the session [U] | possible by design: every relay receives proofs |
| Spoofing | publisher impersonation | prevented by fingerprint pin | not prevented: relay can forge objects (R-01) |
| Spoofing | namespace squatting | n/a | no design yet (R-04) |
| Tampering | inject, modify, splice, replay objects | TLS protects the single hop | relay can do all freely; objects unsigned (R-01, R-07) |
| Repudiation | media not tied to an author | no signatures | same |
| Info disclosure | private media | safe only because there is one hop | plaintext at the relay (R-02) |
| Info disclosure | allowlist, metadata, LAN addresses | allowlist public in DHT (F-05) | relay sees viewer IP, key, timing; namespace names publisher (R-09) |
| Info disclosure | TLS key logging | on when `SSLKEYLOGFILE` set (F-03) | same on relay |
| DoS | unauthenticated peers fill slots (F-06) | 1024 cap shared with unauthenticated peers | amplified: open relay, floods, storms (R-06) |
| DoS | relay drop/delay/reorder | n/a | undetectable without signed sequence (R-07) |
| EoP | local process mints proofs or drives sharing (F-07) | present | relay host must not repeat it (R-12) |

## 5. Findings: current implementation
| ID | Sev | Finding | Evidence | Blocks relay v1? |
|---|---|---|---|---|
| F-01 | High (Critical once relays carry private sessions) | Challenge = SHA-256 of the QUIC original destination connection ID, which the **client** chooses; signed payload has no verifier, relay or TLS-channel binding. A party that receives a viewer's proof can replay it to the real publisher with the same DCID. The code comment claiming the viewer cannot choose it is wrong. Answers OQ-7. | `crates/realtime/src/live.rs:317,661`; `crates/realtime/src/admission.rs:36-47,110-117`; moq-native-ietf `quic.rs:441-442` (server), `quic.rs:631-639` (client `initial_dst_cid_provider`); `crates/protocol/src/admission.rs:176-187` | **Yes, private sessions** |
| F-02 | Medium | Replay cache is a 4096-entry in-memory FIFO; challenge is claimed before proof verification, so junk connections can evict entries or pre-claim | `live.rs:76,91-101,662` | with F-01 |
| F-03 | Medium | `rustls::KeyLogFile::new()` set unconditionally; TLS secrets are written when `SSLKEYLOGFILE` is set | moq-native-ietf `quic.rs:315,621` (lead-verified) | **Yes** for any public relay |
| F-04 | Medium | Revocation does not affect connected viewers; no admission lifetime; DHT entries cannot be deleted | `live.rs:68-73,331`; `dna/integrity/src/lib.rs:241-244` | for private relay |
| F-05 | Medium | Private allowlist (`Session.allowed`) is published in clear, permanently | `crates/protocol/src/session.rs:97`; `dna/coordinator/src/lib.rs:266-285,319-325` | for private relay |
| F-06 | Medium (High on relays) | Slot taken after handshake, held during session accept with no app timeout; 5 s auth timeout starts later; no per-IP limit; pending handshakes uncapped | `live.rs:289-315,513`; `admission.rs:81` | **Yes** |
| F-07 | Medium shared hosts / Low single-user | app-web and conductor admin are loopback but unauthenticated; requests with neither Host nor Origin are allowed; `sign_admission_proof` signs any (session, challenge) | `crates/app-web/src/guard.rs:17-18,166-167`; `dna/coordinator/src/lib.rs:334-350` | no (document; fix before relays) |
| F-08 | Low | Unpinned subscriber constructor exists (tests only today) | `crates/realtime/src/subscribe.rs:74` | no |
| F-09 | Low | Doc inaccuracies (see §6) | | no |
| F-11 | High | **Pinned certificate verifier is skipped on resumed TLS connections**: the repo client keeps rustls's default resumption cache and the server issues tickets; the second connection resumed without invoking `PinnedFingerprintVerifier` (RUNTIME-VERIFIED in `nf0_transport_evidence`). A reconnect to the same server name with a different expected pin can resume without a pin check. | crates/realtime TLS configs (moq-native-ietf defaults); `crates/realtime/tests/nf0_transport_evidence.rs` (implementation worktree) | **closed** in implementation PR #16 (resumption disabled; verifier runs on every dial, tested) |
| F-10 | Info | Viewer calls Holochain to sign on every connect attempt, including reconnects; setup-time so compatible with rule 2, but multiplies conductor load in storms | `subscribe.rs:238-243` | no |

## 6. Findings: proposed architecture
| ID | Sev | Finding | Required mitigation | Blocks relay v1? |
|---|---|---|---|---|
| R-01 | Critical | No end-to-end publisher authenticity: objects unsigned; with Option A the viewer pins the relay | Ephemeral session-scoped media signing key, certified once by AgentPubKey signature over (context, session_id, media_pubkey, expiry); sign per group or per object over namespace, track, group, object, timestamp, payload hash. Never sign per object through lair (rule 2) | **Yes** for attributable streams |
| R-02 | Critical | Relayed private broadcasts are not confidential: relay decrypts every object | Path selector refuses relay paths for all private sessions in the initial release (owner decision: no opt-in, no user-selected relay); revisit only after the NF-7 E2E design is reviewed | **Yes** for private sessions |
| R-03 | High | Architecture §1 wrongly said every path keeps the publisher-pinned session | Split path kinds (see revised architecture) | corrected in this round |
| R-04 | High | Relay-bound admission, namespace claim and delegation undesigned | Resolved by design in ADMISSION-V2-SPEC.md §11 (D-1): issuer certificate, derived namespace, audience-bound capabilities with proof of possession. Proof or capability for relay A must fail at relay B | **Yes** private |
| R-05 | High | Relay selection can be ground; relay advertisements can be Sybil-spammed | No DHT-discovered relays for private sessions; viewer-local secret seed; publisher-signed relay lists first; bounded fetch; mandatory expiry enforced by readers; local deny list | **Yes** |
| R-06 | High | Open relay, handshake floods, reconnect storms | Publishing requires namespace claim plus operator quota; global byte/count budgets; separate timed pool for unadmitted connections; per-IP, per-/64, per-agent limits; QUIC Retry under load; per-viewer reconnect jitter not derived from session_id alone; per-downstream keyframe request limits | **Yes** |
| R-07 | Medium | Malicious relay can drop, delay, reorder, replay, lie about namespace ends, forge keyframe requests | Signed group/object ids and timestamps, monotonic check, K=2 cross-check, publisher-signed liveness, per-upstream request limit | with R-01 |
| R-08 | Medium | Revocation and allowlist distribution through relays; pushing allowlists over MoQ conflicts with rule 3 | D-1 adopted: short-lived capabilities plus epoch revocation (HMREV); OD-4 rule-3 ruling pending | private |
| R-09 | Medium | Metadata: namespace exposes publisher; LAN addresses in permanent DHT; operator tied to IP | Opaque namespaces for private sessions; no private-range addresses in the DHT; minimal relay logging | private |
| R-10 | Medium | Cached group or control track served before admission | Relay admission gates cache and keyframe forwarding | yes |
| R-11 | Low | Stale registration after publisher crash | Registration expires with namespace claim | no |
| R-12 | Medium | Relay admin/metrics must not follow "loopback is trusted"; do not co-host conductor admin with a public relay | Authenticated management | yes |

## 7. Lead verification
- F-01: confirmed by reading `crates/realtime/src/admission.rs:36-47` (claims viewer cannot choose the id), moq-native-ietf `quic.rs:631-639` (client supplies the initial DCID generator) and `crates/protocol/src/admission.rs:176-187` (payload = context ‖ session_id ‖ challenge ‖ agent key; no verifier binding). The attack was **not executed**. Whether a viewer can be induced to connect to a non-owner endpoint in direct mode (session squatting through `resolve_sessions`, `session.rs:315-318`) is [U].
- F-03: confirmed at quic.rs:315 and :621.
- F-09: the audit doc wrongly stated Ed25519 is "over SHA-256(...)"; the raw payload is signed (`protocol/src/admission.rs:176-202`). Corrected in CURRENT-NETWORKING-AUDIT.md.

## 8. Unverified
Session squatting practicality; quinn 0.11 `export_keying_material` support; moq-transport internal SETUP timeout; QUIC Retry configuration; duplicate-DCID Initial routing in quinn; sign-closure path to the zome call; x25519 availability in lair/hdk; SFrame suitability; contents of draft-englishm-moq-relay-dos; whether any app-web route signs a caller-chosen challenge.

## 9. Decisions
D-1 (owner, adopted): Holochain-aware application services decide permissions; the publisher issues short-lived scoped capabilities; relays verify transport-relevant authorisation only. Remaining owner decisions OD-1..OD-7 are listed in NETWORK-FOUNDATIONS-SPRINT.md. Mitigation designs for F-01, F-02, F-03, F-04, F-06 are specified in ADMISSION-V2-SPEC.md.

## Stage A implementation status (2026-12-06)
F-01 (forwardable proof), F-02 (flushable replay cache), F-03 (key logging), F-06 (pre-admission slots), F-08 (unpinned constructor reachable), F-11 (resumption skips pin) are addressed in implementation PR #16 and passed independent review (Gate G1). F-04 (revocation) is addressed for direct sessions (active viewer closure); relay revocation is not implemented. F-05 (allowlist in clear in the DHT) and F-07 (unauthenticated local control APIs) are NOT addressed. Residual risks are listed in the implementation branch's GATE-G1-REPORT.md.
