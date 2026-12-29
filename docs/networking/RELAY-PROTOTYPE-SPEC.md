# Relay Prototype Specification

Status: implementation-ready SPEC, **amended for owner decisions: public streams only; D-1 capability authorisation; clients connect over h3 + WebTransport (`moqt-16`).** Implementation is not authorised; see NETWORK-FOUNDATIONS-SPRINT.md NF-4. **Nothing was built, compiled or run.** Smallest meaningful isolated prototype to answer: can a relay built on the pinned MoQ stack fan out one publisher to many viewers with relay-bound admission, bounded memory and zero Holochain calls?

## 1. Reuse investigation (read-only)
- Local cargo registry contains moq-transport 0.16.2 (pinned) and 0.16.5, moq-native-ietf 0.10.0. **No `moq-relay`/`moq-relay-ietf` crate is present locally.** Evidence from a source listing only; suitability is unverified.
- moq-transport 0.16.2 exposes `serve::{Tracks, TracksWriter, TracksReader, TracksRequest}` and `session::{Publisher, Subscriber}` (`serve/tracks.rs:32-168`, `session/publisher.rs:90`, `session/subscriber.rs:35`). These are the candidate building blocks for forwarding.
- Spike question (first task): can one session `Subscriber` feed a `TracksWriter` re-served to many downstream `Publisher` sessions? Pinned crate cannot call `publish_namespace` twice (security review note), which affects nonce delivery (OQ-11).
- Upstream relays (cloudflare/moq-rs draft-18, moq-dev) target other drafts; use only as later interop references.

## 2. Structure
```
prototypes/relay-poc/            (excluded from default workspace members; no Holochain deps)
  Cargo.toml
  src/relay.rs        accept loop, admission gate, forwarder, bounded queues, caches
  src/admission.rs    relay-bound proof verify (v2 context), namespace claim, delegation
  src/limits.rs       budgets, unadmitted pool, per-IP caps
  tests/              integration + adversarial
  fixtures/           deterministic keys, certs, synthetic media
```
Depends on: existing `realtime`, `protocol` (admission types), `moq-transport` =0.16.2, `moq-native-ietf` =0.10.0, `quinn`, `rustls`, `ed25519-dalek` (already in tree for admission). No Holochain, codec or device crates (rules 13, 14). Dependencies required beyond the workspace: none expected. Adding any requires justification.

## 3. Interactions
1. Relay starts with a persistent test cert; fingerprint pinned by clients.
2. Publisher connects (h3 WebTransport, `moqt-16`), presents the issuer certificate and an Admission v2 proof (role 0x03); relay verifies and registers the derived namespace.
3. Publisher sends synthetic video and audio tracks plus control track (existing deterministic synthetic sources).
4. Viewer connects anonymously (public streams only; private sessions are refused a relay path) and subscribes; relay serves cached latest group then live objects.
5. Viewer keyframe request travels the reverse control track; relay coalesces upstream.

## 4. Test identities and fixtures
Deterministic seeded Ed25519 keys: publisher P, viewers V1..Vn (allowlisted), M (malicious allowlisted), X (non-allowlisted). Deterministic test certs; fixed fingerprints. Synthetic media only (existing deterministic synthetic video/audio). No Holochain conductor: admission inputs are injected through a trait. Hardware tests are out of scope.

## 5. Functional tests
F1 one viewer receives all objects in order. F2 N viewers (1, 10, 100) receive identical streams. F3 slow viewer drops oldest without stalling others or ingress. F4 late joiner starts at latest group boundary. F5 keyframe request reaches publisher once per interval for many viewers. F6 zero Holochain calls (the prototype has no Holochain dependency; assert via dependency graph test).

## 6. Direct versus relayed comparison (to be run by the operator later, not now)
Same synthetic stream, N viewers: record publisher egress, relay egress, added latency (group arrival timestamps from the media clock, not wall clock), CPU and RSS, handshake time. Report as **measured** only once run; never mix with the estimates in BANDWIDTH-AND-SCALABILITY.md.

## 7. Failure, reconnect and adversarial tests
| ID | Test | Expected |
|---|---|---|
| A1 | replay captured proof with reused DCID at another endpoint | refused (F-01) |
| A2 | issuer certificate or capability for relay A presented at relay B | refused |
| A3 | role-0x01 proof presented at relay and role-0x03 proof at publisher | refused both ways |
| A4 | non-owner namespace claim | refused |
| A5 | expired delegation / namespace claim | admission stops |
| A6 | 5000 junk handshakes then replay | replay refused (F-02) |
| A7 | 1024 stalled connections from few IPs, then allowlisted viewer | admitted within budget (F-06) |
| A8 | unadmitted session requests cached group or keyframe | zero objects, zero forwarded requests (R-10) |
| A9 | relay test double flips a byte, swaps tracks, replays group n-10 | detected by viewer (R-01), needs signing spike |
| A10 | `SSLKEYLOGFILE` set in release profile | refuses to start or writes nothing (F-03) |
| A11 | revoke connected viewer | media cut and re-admission refused within bound (F-04) |
| A12 | private session with only relay candidates | selector fails with named reason, no opt-in (R-02) |
| R1 | relay restart mid-stream | publisher and viewers recover within 22 s bound |
| R2 | 500-viewer reconnect storm (scaled to test host) | admitted within bound, memory under budget |
| R3 | publisher crash | registration expires; viewers get a clean end |

## 8. Milestone order
1. Spike: forwarding with pinned types, nonce delivery option, TLS exporter availability (OQ-10), key-log guard.
2. Public relay F1-F6.
3. Admission v2 and relay-bound proofs A1-A5.
4. Limits A6-A8, A10, then R1-R3.
5. Signing spike A9 (optional).
Stop at the end of the milestone; any conflict with CLAUDE.md rules is reported, not worked around.

## 9. Acceptance
All F and A tests pass in CI with deterministic fixtures; no unbounded queue found by test; relay RSS bounded in A6/A7; no Holochain crate in the prototype dependency graph.
