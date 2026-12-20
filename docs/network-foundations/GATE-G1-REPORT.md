# Network Foundations Sprint Stage A: Gate G1 report

Branch `fix/network-admission-v2`, parent `integration/sprint25-alpha2-convergence` (`e169df2`). Scope: NF-0, NF-1, NF-2 only. Not implemented (deferred by decision): NF-3..NF-7, relay forwarding, NAT traversal, relay discovery DNA, private relay encryption, dependency upgrades, relay capability/revocation/refresh.

## Commits
| Commit | Content |
|---|---|
| 55d9866 | NF-0 runtime evidence test, `NF0-VERIFICATION.md`, doc/comment corrections |
| d8fef51 | NF-1 owned QUIC endpoint wrapper and TLS hardening |
| 35e6db8 | NF-2 Admission v2 |
| 2368c38 | G1 fixes: transport (receive windows, source limits, hard close, example pinning, key-log guards) |
| 79de6d8 | G1 fixes: admission (bounded proof read, cancellation, canonical keys, tests) |

## Evidence labels
Test results below were produced by running the suites locally (`cargo test --locked`, `CARGO_BUILD_JOBS=4`). Review conclusions are by code reading by independent reviewers who did not implement it. Nothing here is a production load or internet measurement.

## Verified by test (local loopback, pinned dependencies, real QUIC)
- `holochain-moq-realtime`: 70 library tests; integration suites incl. `admission` 10, `admission_v2` 26, `admission_v2_dos` 1, `admission_v2_redaction` 1, `nf0_transport_evidence` 4, `nf1_quic_transport` 4, plus unchanged generated_stream, grouped_media, keyframe_requests, live_fanout (15), namespace_ack, network_impairment (8), retention, session_lifecycle, session_limit, transport_stats, identity_verification, hello_stream: all passed in the final lead run.
- `holochain-moq-screenshare`: all passed (incl. discovery_and_admission 7, lease_renewal 10, screenshare 16).
- Implementer-run (not re-run by the lead): `hdk-bridge` 23, `app` 51+4, `av-reconnect`, `app-web` 145 (`--test-threads=1`), workspace `cargo check --all-targets` clean.
- **Known flake:** `admission_v2_impaired` (public/private viewers on a 120 ms ±30 ms delay, 4% loss link) passes alone (worst time to first media about 2.2 s against a 5 s admission deadline, 3/3) but failed once under host load at its 4 s assertion. The assertion was not loosened. It should be made load-independent before it is a CI gate.
- Not runnable here: `holochain-e2e` (needs a conductor; compiles), `holochain-moq-node` tests standalone (tokio `test-util` feature-unification quirk; they build when unified with realtime; not confirmed on base).

## NF-0 findings (runtime-verified)
`https://` dial = ALPN `h3` + WebTransport CONNECT protocol `moqt-16`; raw dial = ALPN `moqt-16`; unsupported ALPNs rejected; SETUP carries no version list; draft-14 cannot be negotiated. TLS exporter agrees on both ends of one connection and differs across connections. **The previous client skipped the pin verifier on resumed connections (F-11)**: closed by disabling resumption (tested on every dial). Full draft compliance is not established by ALPN. Upgrade candidates (moq-transport 0.17.1, moq-native-ietf 0.11.1, web-transport-quinn 0.14.0, quinn 0.11.12, rustls 0.23.48) are recorded in `NF0-VERIFICATION.md` and are NOT applied.

## What changed in behaviour
- Owned endpoint wrapper (`crates/realtime/src/quic_transport.rs`) on the same quinn/rustls/web-transport-quinn/moq-transport stack; one WebTransport session per connection; TLS 1.3 only; no 0-RTT, no tickets, no resumption; rustls NoKeyLog in every build (dev key logging only with the `dev-tls-keylog` feature in debug builds plus `HM_DEV_TLS_KEYLOG_FILE`); release binaries refuse to start with `SSLKEYLOGFILE` set; pinned client by construction (unpinned constructor test-only; examples now pin by fingerprint).
- Admission v2: TLS-exporter + verifier-fingerprint binding in the existing 32-byte challenge, signed by the unchanged Holochain function; 153-byte proof; fail-closed publisher; first object read with a 153-byte cap before buffering; nothing reachable before private admission; access registry with epoch (no admitted-but-revoked survivors), active-viewer revocation (0x4144) and public-to-private closure (0x4147); pre-admission pool, per-source buckets (IPv4, /64, /48), handshake and admission deadlines (0x4146); v1 removed from production with tests ported (not deleted).
- Explicit receive windows: 64 KiB per stream and 256 KiB per connection before admission, 1 MiB connection window after (client side unchanged so media is not throttled). Numeric limits are engineering defaults, **not** benchmarked.

## Compatibility
- `crates/protocol`, `dna/`, `dnas/`, root dependency versions: no diff. `Cargo.lock` changes: `web-transport-quinn` and the self dev-dependency added to the realtime package only.
- `scripts/ci/verify-dna-artifacts.sh` with `REQUIRE_HC=1`: committed `moq_directory.dna`, `moq_directory.happ`, `moq_social.dna` match their SHA-256 values and DnaHashes (`uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY`, `uhC0kvGzdqQD0-sn5KkbXuUa38ZQ7FxnHEgvLzts9xM98AlW9V4YQ`). **The wasm was not rebuilt from source** (toolchain not exercised); the DNA is a separate Cargo workspace and none of its inputs changed.
- Agent identities, source chains, AV1/Opus wire contracts: unchanged by construction; AV1/Opus delivery, recovery and reconnect regressions pass in the existing suites.
- Intended breaking change: private peers must run Admission v2 on both sides. A v1 viewer is refused with `hm-admission/v1-unsupported`; a v2 viewer against a v1 publisher sees an "older version" hint. No fallback exists.
- API changes: `MoqSubscribeNode::new` test-only; `with_admission_proof(session_id, AdmissionIdentity)`; `MoqLivePublication::bind_with_access_control`; `SessionAccess` removed; `App::with_admission_identity`; `HolochainPeerDirectory::local_agent()` (host-side); `WatchError::IdentityRequired`; `Sharer::{allowed, access_control}`.

## Independent review (two fresh reviewers; neither implemented the wrapper or admission)
Initial: 1 High (unbounded pre-admission buffering; receive windows not applied) found independently by both, plus Mediums (revocation delay for non-cooperative viewers; spoofable per-source charging; `test-insecure` feature unification into workspace builds; registry key collisions) and Lows. After fixes, both reviewers re-verified by code reading: **no Critical or High remains** (Part A: G1A-01..06, 10, 11 fixed; Part B: G1B-01..03, 05..07, 13 fixed). **Gate G1: PASSED with the residual risks below.**

## Residual risks and follow-ups (not blockers)
1. Pre-admission memory is bounded by receive window and close latency, not a hard byte cap, because moq-transport copies in-flight object bytes before our check. The DoS test's RSS bound is weak. Add a real publisher-only RSS measurement.
2. G1A-09: pre-admission SUBSCRIBE/announce queueing in moq-transport is unbounded except by request ids, window and deadline.
3. Pool exhaustion remains possible with many distinct sources for up to the deadline (pool 128, per-source 8, /48 32 are defaults pending benchmark).
4. No client-side deadline on MoQ SETUP (`Session::connect`) after the 10 s transport connect timeout (G1B-09 partial).
5. G1A-07 partial: reconnect logs the viewer-side error at warn; weak/small-order key rejection applies only in `admit_v2` (G1A-08 partial); on cancel a refusal error message can be dropped from logs (not security).
6. No jitter in `RetryPolicy` (synchronised reconnect waves); a viewer without identity connecting to a private session by bypassing `watch_with_proof` retries until policy exhaustion.
7. `PinnedConnection`/`ChannelBinding` fields still public (G1A-12); `MoqPublishNode` has no accept deadline (G1B-11); limiter decision is safe only because the accept loop is single-threaded (document or lock once).
8. Close-reason strings can be lost on links above about 50 ms RTT (force-close grace); the code survives in CONNECTION_CLOSE. WebTransport force-close path is unit-tested only.
9. The unchanged zome signs any 32-byte challenge for anyone with app-interface credentials (local API exposure, inherent).
10. Unverified: IPv6 end to end beyond a loopback test that skips when absent; `dev-tls-keylog` release `compile_error!` not exercised in a release build; raw-QUIC edge cases beyond tests.

## Coordination
Parent unchanged at `e169df2`. Newer Sprint 3 branches (PRs #10, #13, #15) touch only `crates/app-web/src/main.rs` (5 added lines) and CI in these paths; expect a small textual conflict in `app-web/src/main.rs` (this branch adds the key-log guard call and `local_agent()` wiring). Sprint 3 browser audio (`516fafa`) has no changes in transport crates. Rebase after those merge; do not modify their worktrees.
