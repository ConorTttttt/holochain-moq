# Network Foundations Sprint

Status: PROPOSED specification. **Implementation of production relay infrastructure is not authorised.** Rule 11 is relaxed for research and specification only. Nothing here changes application code, DNA or dependencies in the research branch.

Evidence labels used throughout: **[SV]** source-verified, **[F]** fetched from a primary source, **[UV]** unverified, **[P]** proposed, **[E]** estimate. No measured scalability or NAT-traversal figures exist.

## Status (Stage A, authorised scope NF-0, NF-1, NF-2 only)
| Package | Status |
|---|---|
| NF-0 | complete (impl branch `fix/network-admission-v2`, 55d9866) |
| NF-1 | complete (d8fef51, hardened in 2368c38) |
| NF-2 | complete (35e6db8, hardened in 79de6d8) |
| Gate G1 | **passed with residual risks** (two independent re-verified reviews; report in implementation PR #16: `docs/network-foundations/GATE-G1-REPORT.md`, head 97bb839) |
| NF-3..NF-7 | deferred, not authorised |
Owner decisions: OD-1 approved; OD-2 approved (no legacy v1); OD-3 deferred; OD-4/5 conditionally approved, not implemented; OD-6 standards-first; OD-7 investigation only.

## 0. Sequencing and gates
```
NF-0 ──┬─> NF-1 ──┐
       ├─> NF-2 ──┼─> [Gate G1: admission safe] ──┐
       └─> NF-3 ──┘                                ├─> NF-4 ─> [Gate G2: public-relay safe] ─> NF-5 ─> NF-6 ─> [Gate G3: internet-facing review]
                                                   │
NF-7 (separate design review; no implementation until G3 and a dedicated review)
```
- **G1 (before any network exposure):** NF-1 and NF-2 acceptance criteria pass; DNA hash unchanged; independent security re-review of Admission v2.
- **G2 (before any relay is reachable by third parties):** NF-4 acceptance and adversarial tests pass; resource limits chosen from measurements; no private stream can select a relay (hard gate).
- **G3 (before internet-facing deployment):** NF-5 and NF-6 results documented with measured data; independent re-review with no open Critical/High.
- Each package is independently revertible. Coordination: NF-1 to NF-3 touch only `crates/realtime`, `crates/node` and test code and must be rebased on the Sprint 2.5 convergence branch (which owners report carries the same F-01 defect) and sequenced with Sprint 3 browser audio so the same files are not edited concurrently [P].
- **Owner decisions required first:** OD-1 owned endpoint wrapper; OD-2 no v1 window; OD-3 issuer certificate signing; OD-4 revocation transport rule-3 ruling; OD-5 capability refresh rule-2 ruling; OD-6 capability format (custom compact vs CAT, see §NF-4/NF-5); OD-7 whether upgrading moq-transport (0.16.5/0.17.x) is in scope (NF-0 reports first).

## NF-0 Protocol version verification and dependency audit
- **Scope:** Convert the source-verified findings of this research into experimentally confirmed ones, without changing production code. (1) Record a handshake log between two current nodes showing ALPN `h3`, WebTransport CONNECT protocol `moqt-16`. (2) Check whether `moq-transport` 0.16.5 and 0.17.x/`moq-native-ietf` 0.11 declare which draft, whether they still serve `moqt-16`, and their changelogs. (3) Confirm `export_keying_material` runtime behaviour on quinn 0.11.9 in an isolated test crate outside the workspace default members. (4) Determine which crate pulls `aws-lc-*` and whether QUIC Retry is configured. (5) Correct stale wording ("draft-14") in `Cargo.toml`, `ARCHITECTURE.md`, `PROTOCOL.md`, the false comment in `crates/realtime/src/admission.rs:36-47`, and stale docs listed in CURRENT-NETWORKING-AUDIT.md.
- **Dependencies:** none. **Crates:** documentation, comments only; a throwaway test crate.
- **Acceptance:** OQ-1/2/10 closed with logged evidence; a written table of declared drafts per candidate version; the exporter test passes or fails with a recorded reason; no behaviour change (diff is comments and docs).
- **Security gate:** none (read-only).
- **Tests:** handshake-log capture script, exporter round-trip between two in-process endpoints.
- **Rollback:** revert docs/comments.

## NF-1 TLS key-logging hardening
- **Scope:** Ensure `SSLKEYLOGFILE` cannot cause session secrets to be written by release builds: interim guard (clear variable at start of `main` before threads; release refuses to start if set) in binaries; durable fix through the owned endpoint wrapper (OD-1), which installs rustls's no-op key logger. moq-native-ietf sets `KeyLogFile::new()` unconditionally at `quic.rs:315,621` [SV].
- **Dependencies:** NF-0. **Crates:** `crates/app`, `crates/app-web`, `crates/screenshare` (binaries, interim); `crates/realtime` (wrapper).
- **Acceptance:** with `SSLKEYLOGFILE=<path>` set, a release build writes no file for both client and server roles, or refuses to start with a clear error; debug builds unchanged.
- **Security gate:** part of G1.
- **Tests:** `keylog_disabled_release` (Admission spec test 18).
- **Rollback:** remove guard; wrapper behind a feature flag until proven.

## NF-2 Admission v2 implementation and adversarial verification
- **Scope:** Implement ADMISSION-V2-SPEC.md: owned endpoint wrapper exposing the TLS exporter, binding = SHA-256 over label, role, mode, verifier fingerprint, exporter, session id, agent key placed in the 32-byte challenge; 153-byte wire object; fail-closed publisher state machine; separate bounded pre-admission pool with deadline; per-connection single-use proof (global FIFO removed); live revocation and `MAX_ADMISSION_AGE`; new close codes 0x4145 and 0x4146. **No change to `crates/protocol`, the zome or the DNA** (rule to keep DNA hash identical).
- **Dependencies:** NF-0, OD-1, OD-2. If OD-1 is refused, fall back to the nonce design (spec §3) and re-review.
- **Crates:** `crates/realtime` (new code, wrapper); `crates/node` (viewer reconnect handling of new codes); `crates/screenshare` (revocation notification); `crates/hdk-bridge`/`crates/app-web` only if signer wiring requires (UV: viewer learns its own agent key before signing).
- **Acceptance:** all 30 tests in ADMISSION-V2-SPEC.md §12 that apply to NF-2 (1-19, 29-30) pass; a forwarded proof is refused (test 1); v1 proofs refused by default; unpinned subscriber never sends a proof; public sessions behave identically; exactly one signer call per connection attempt and zero Holochain calls during media and keyframe recovery; DNA hash identical before and after.
- **Security gate:** G1 requires independent re-review of the implementation against the spec.
- **Rollback:** feature flag selecting v1 for existing tests during rollout; because accepting v1 is a downgrade hole (spec §7), any v1 fallback is local development only and never enabled on an exposed endpoint.

## NF-3 Pure deterministic connection path selector
- **Scope:** New pure module (candidate types, `PathSelector::plan`, policy) implementing the S0-S6 staged plan (INTERNET-STREAMING-ARCHITECTURE.md §3). No clock or RNG; relay ordering uses an injected seed (a viewer-local secret in production). Path kinds Direct, MoqRelay, TurnLike. Private sessions never plan a relay path in this release (hard rule, now without any opt-in). Reconcile with existing `crates/node/src/select.rs` and `node.rs:238-337` before wiring.
- **Dependencies:** NF-0. **Crates:** `crates/node` (or a new `crates/netpath` with no Holochain, codec or device dependencies).
- **Acceptance:** identical inputs give identical plans; ordering stable across candidate permutations; unreachable direct candidate falls to the next stage within its budget (simulated clock in tests); a private session with only relay candidates fails with a named reason; no Holochain call after S0 (counting directory stub).
- **Security gate:** relay path rule for private sessions asserted by test.
- **Tests:** property tests over candidate sets; reuse the black-hole simulation pattern in `crates/node/tests/nat_relay_e2e.rs`; unit tests for each stage budget.
- **Rollback:** selector behind the existing node entry point; revert to the current direct-first logic.

## NF-4 Isolated public-stream relay forwarding prototype
- **Scope:** Smallest relay prototype for **public streams only**, in `prototypes/relay-poc` (not a default workspace member), per RELAY-PROTOTYPE-SPEC.md as amended below. Accepts WebTransport CONNECT with protocol `moqt-16` (ALPN `h3`), because the repo's clients dial `https://` [SV]. One upstream subscription per track, bounded per-viewer drop-oldest queues, bounded cache, pre-admission pool and deadlines, publisher authorisation by issuer certificate and derived namespace (ADMISSION-V2-SPEC.md §11; viewer capabilities are not needed for public streams). Streams shown "relayed – unverified" until NF-5. Reuse evaluation (MOQ-RELAY-ARCHITECTURE.md §5): build on pinned moq-transport 0.16.2 `serve::Tracks`/`session::{Publisher,Subscriber}` [SV types exist; forwarding feasibility UV, first spike]; do not depend on moq-relay-ietf or moq-dev relay.
- **Dependencies:** G1 (NF-1, NF-2), NF-0, NF-3 for path labelling. **Crates:** new relay prototype; `crates/realtime` (reuse only).
- **Acceptance:** RELAY-PROTOTYPE-SPEC functional tests F1-F6; adversarial tests A4, A5, A6-A8, A10, A12; relay resident memory bounded in flood tests (limits set from NF-0/benchmark data, none invented); unadmitted sessions receive zero objects including cached ones; publisher claims by non-owners refused; no Holochain crates in the dependency graph.
- **Security gate:** G2.
- **Rollback:** prototype is an isolated directory; delete it.

## NF-5 Publisher-authenticated relayed media
- **Scope:** Per-group signatures with an ephemeral session media key certified once by the AgentPubKey (via the issuer certificate path; no Holochain or lair call during delivery). Verification at the subscriber; unverified streams stay labelled. Carrier for the signature: an object extension header if the high-level publisher API can set them (pinned crate defines `extension_headers` in subgroup objects [SV `data/subgroup.rs:243-266`]; API exposure UV), else a small in-band signature object on the same track. Design decision needed for latency: per-group signature at group end versus hash chain/MACs.
- **Dependencies:** NF-4, NF-0, OD-6. **Crates:** `crates/realtime`, relay prototype, playback/subscriber side as needed.
- **Acceptance:** A9 (byte flip, track swap and replay of an earlier group detected); wrong-AgentPubKey certification rejected; zero Holochain calls during signed delivery; measured signing cost recorded (no assumed figure).
- **Security gate:** G3 input; independent review.
- **Rollback:** signing off by flag; streams revert to "unverified".

## NF-6 Internet and NAT traversal testing
- **Scope:** Operator-run tests across real networks: LAN, public IPv4/IPv6, consumer NAT, CGNAT, restrictive firewall; direct versus relayed. Measure and record handshake time, path chosen, reconnect after address change, failure reasons. Port mapping and hole punching only as gated experiments.
- **Dependencies:** NF-3, NF-4; physical test environment (operator). **Crates:** none new; test harness scripts.
- **Acceptance:** a documented matrix of **measured** outcomes per network type (no extrapolated success rates); every failure maps to a named selector reason; no Holochain call after S0 verified by counter.
- **Security gate:** G3.
- **Rollback:** tests only.

## NF-7 Private end-to-end encrypted relay architecture
- **Scope:** Separate design and review only. Private unencrypted relay delivery is not supported, including through a user-selected relay. Candidates to evaluate: SFrame RFC 9605 [F listing], MLS RFC 9420 [F listing], draft-ietf-moq-secure-objects-01 (July 2026, WG document, SFrame-based; dependence on newer-draft object properties UV; found via search, not read in full), moq-dev `moq-e2ee` (UV). Key distribution without Holochain on the media path, revocation by epoch, sender authentication (shared group keys do not authenticate senders, so NF-5 signatures are still required), metadata privacy.
- **Dependencies:** NF-5, G3, dedicated security review; may require moq-transport upgrade (OD-7). **Crates:** none until approved.
- **Acceptance (for the design phase):** an approved document answering the questions above; a threat-model update; no code.
- **Rollback:** not applicable.

## Cross-cutting
- **Open decisions:** OD-1..OD-7 above.
- **Not in the sprint:** moq-transport upgrade, relay discovery DNA, multi-relay, failover, TURN/MASQUE fallbacks, load testing (roadmap milestones after G3).
