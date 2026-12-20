# NF-H verification (Sprint 3.5B, independent)

Verifier did not implement the code under test. No production code (`crates/*/src`) was modified.
Files added (uncommitted): `crates/realtime/tests/nf_h6_measure.rs` (ignored harness),
`crates/realtime/examples/nfh7_keylog_guard.rs` (release harness),
`docs/network-foundations/nf-h6-measure.sh`, this file.

Labels: **EXECUTED TEST** = run by me in this session, output captured. **MEASURED** = numbers from the
harness. **CODE-READING** = not executed. **ESTIMATED** = extrapolation. **OUTSTANDING** = not done.

Environment: commit `09e902c06736c92e154ec537ceed70bc05d12781` (branch `fix/network-admission-v2`; parent
`e169df2`; previous checkpoint `97bb839`), Intel i5-12500T (12 threads), 31 GiB RAM total (about 3.2 GiB
available, swap full, shared with other sessions), Ubuntu 26.04.1, kernel 7.0.0-44-generic, rustc 1.99.0.
All cargo: `-j2 --locked`, `CARGO_TARGET_DIR=/mnt/holochain/build-cache/moq-nf/target`,
`TMPDIR=/mnt/holochain/tmp`, wrapped in `flock /mnt/holochain/build-cache/shared-build.lock`. Debug (dev)
profile unless stated. Loopback only.

## A. Independent re-run (EXECUTED TEST)

| Command | Result |
|---|---|
| `cargo test -p holochain-moq-realtime` (first run) | **FAIL**: `admission_v2_impaired` failed (`admission_v2_impaired.rs:90`, `public attempt 0: 4.069s` vs 4 s assertion; join itself 2.149 s). Cargo stopped there. |
| `cargo test --no-fail-fast -p holochain-moq-realtime` (immediate rerun) | **PASS, 182 tests, 0 failed**: lib 73, admission 10, admission_v2 28, admission_v2_dos 1, admission_v2_impaired 1, admission_v2_redaction 1, generated_stream 4, grouped_media 6, hello_stream 1, identity_verification 2, keyframe_requests 4, live_fanout 15, namespace_ack 1, network_impairment 8, nf0_transport_evidence 4, nf1_quic_transport 4, nf_h1_setup 7, retention 1, session_lifecycle 3, session_limit 2, transport_stats 5, doctest 1. **passed-on-rerun** for impaired. |
| `admission_v2_impaired` binary run 10x isolated (`--nocapture`, one process each) | **10/10 pass**; worst time to first media 1.377-1.409 s each; wall 11.0-11.9 s; free RAM 3.3-3.4 GiB. |
| `cargo test --no-fail-fast -p holochain-moq-screenshare` | **PASS, 46 tests**: lib 5, av1_cpu_bench 6, discovery_and_admission 7, file_source 2, lease_renewal 10, screenshare 16. |
| `cargo test -p holochain-moq-node --lib` | **FAIL TO COMPILE** (see B). Not a test failure; pre-existing. |
| `cargo test -p holochain-moq-node -p holochain-moq-realtime --lib` (control) | PASS: node 25, realtime 73. |
| `cargo check --workspace --all-targets` | **PASS** (run twice, second after my added files). Warnings only (unused import in screenshare test, unused `router` in app-web). |

Flake summary: `admission_v2_impaired` failed 1 of 12 executions (the first, run right after the cold
compile/link while the host was loaded; later full-suite run passed in 10.8 s; 10 isolated runs passed). Its
4 s bound (`admission_v2_impaired.rs:90`, assertion `took < 4000 ms`) is load dependent; this reproduces the
G1 "known flake". Not a clean CI gate yet.

## B. NF-H5 `holochain-moq-node` standalone compile failure: PRE-EXISTING (EXECUTED TEST)

Command (identical everywhere): `cargo test -j2 --locked -p holochain-moq-node --lib`.
Throwaway detached worktree `/mnt/holochain/tmp/verify-parent` (removed afterwards; `git worktree list` confirms).

| Commit | Result |
|---|---|
| `e169df2` (exact parent) | exit 101, 4x `E0599: no method named start_paused found for tokio::runtime::Builder` at `crates/node/src/discovery_retry.rs:172,193,224,257` |
| `97bb839` | identical |
| `09e902c` | identical |

Cause: those tests use `#[tokio::test(start_paused = true)]`, which needs tokio feature `test-util`. The
workspace tokio is `features = ["full"]` (root `Cargo.toml:54`), which does not include `test-util`;
`crates/node/Cargo.toml` does not enable it in its dev-dependencies. It works only when another package in the
same invocation enables it (realtime dev-dep `crates/realtime/Cargo.toml:41`, also app-web, audio). Control
`-p holochain-moq-node -p holochain-moq-realtime --lib` passes on `e169df2` (24+26) and `09e902c` (25+73).
`discovery_retry.rs` and `crates/node/Cargo.toml` have no commits on this branch. Verdict: not introduced
here. Fix (not applied, production/Cargo change out of scope): add `tokio = { workspace = true, features = ["test-util"] }` to node `[dev-dependencies]`.

## C. NF-H7 release verification

### C1. SSLKEYLOGFILE refusal in a release binary (EXECUTED TEST on a harness binary)
No example/binary existed that is cheap to build in release, so I added `crates/realtime/examples/nfh7_keylog_guard.rs`
(calls `refuse_if_sslkeylogfile_set()?` exactly as `main` does). Built with
`cargo build -j2 --locked --release -p holochain-moq-realtime --example nfh7_keylog_guard` (2m34s), run from
`$CARGO_TARGET_DIR/release/examples/`:

| Env | Output | Exit |
|---|---|---|
| none | `NFH7: started (profile debug_assertions=false)` | 0 |
| `SSLKEYLOGFILE=<path>` | `Error: SSLKEYLOGFILE is set; refusing to start a release build (TLS secrets would be written to disk)` | 1 |
| `HM_DEV_TLS_KEYLOG_FILE=<path>` | same message | 1 |
| `SSLKEYLOGFILE=` (empty) | same message | 1 |

No key log file was created. Debug build with `SSLKEYLOGFILE=/x` starts (exit 0), as documented.
Shipped binaries (`crates/app/src/main.rs:408`, `app-web/src/main.rs:127`, `screenshare/src/main.rs:109`,
`screenshare/src/bin/media_bench.rs:75`, `av1_cpu_bench.rs:1363`) all call the same function first in `main`:
**CODE-READING only** (I did not build those heavy binaries in release).
Note: the guard keys off `cfg!(debug_assertions)` (`quic_transport.rs:239-241`), so a custom profile with
`debug-assertions = true` in release would not refuse. Minor.

### C2. `--release --features dev-tls-keylog` (EXECUTED, compile error captured)
`cargo build -j2 --locked --release -p holochain-moq-realtime --features dev-tls-keylog --example nfh7_keylog_guard`, exit 101:
```
error: feature `dev-tls-keylog` writes TLS secrets to disk and is only allowed in debug builds
   --> crates/realtime/src/quic_transport.rs:140:1
140 | / compile_error!(
141 | |     "feature `dev-tls-keylog` writes TLS secrets to disk and is only allowed in debug builds"
142 | | );
error: could not compile `holochain-moq-realtime` (lib) due to 1 previous error
```
Control: the same feature in the debug profile builds (exit 0). This closes G1 residual item 10 for the
compile_error.

### C3. Executed-test evidence (all EXECUTED TEST, run by exact name against the built debug test binaries; 0 failed)

| Property | Test (all passed) |
|---|---|
| Legacy v1 proof rejected | `admission_v2::v1_proof_refused_with_token`, `admission_v2::unknown_version_refused`, lib `admission::tests::admit_refuses_v1_unknown_versions_roles_and_oversize`, `admission::tests::v2_binding_is_disjoint_from_a_v1_style_challenge` |
| Forwarded proof rejected | `admission_v2::forwarded_proof_rejected`, `wrong_exporter_rejected_and_matching_exporter_admitted`, `wrong_verifier_fp_rejected` |
| Resumption disabled | lib `quic_transport::tests::tls_configs_never_log_keys_and_disable_resumption` (server tickets 0, no session cache, no ticketer), `client_resumption_disabled_even_if_server_offers_tickets` (server offers 2 tickets; client still does full verify), `pin_verified_on_every_connection_no_resumption_no_0rtt` |
| 0-RTT disabled | same three: `max_early_data_size == 0`, client `enable_early_data == false`, `into_0rtt()` is never available. Baseline stack evidence (not the wrapper): `nf0_transport_evidence::resumption_and_zero_rtt` |
| Pinning on every dial | `pin_verified_on_every_connection_no_resumption_no_0rtt` (verifier called once per connection), `nf1_quic_transport::wrong_pin_is_refused_on_every_connection`, `admission_v2::wrong_pin_error_chain_carries_the_identity_mismatch_marker`, `admission_v2::unpinned_cannot_present` |
| Protected tracks unavailable before admission | `admission_v2::no_media_namespace_cache_or_recovery_before_admission_and_deadline_0x4146`, `keyframe_before_proof_refused`, `admission::forged_identity_and_revoked_allowlist_on_reconnect_deliver_zero_objects` |
| Revoked viewer loses access | `admission_v2::revoke_active_viewer_no_media_after_1s_and_reconnect_refused`, `revoke_noncooperative_viewer_webtransport`, `revoke_noncooperative_viewer_raw_quic`, `public_to_private_closes_public_viewers_0x4147_and_reconnect_runs_v2` |
| No secrets / key material in diagnostics | `admission_v2_redaction::redaction_debug_and_logs`, lib `admission::tests::debug_output_is_redacted`, `access::tests::debug_never_prints_the_allow_list`, `quic_transport::tests::debug_is_redacted`, `nf1_quic_transport::sslkeylogfile_is_ignored`, `quic_transport::tests::dev_keylog_env_is_ignored_without_the_feature` |

No tests were missing for these properties; none added. Limit: the redaction tests assert on the
Debug/log paths they exercise, not on every possible log line (CODE-READING of the rest was not done).

## D. NF-H6 measurements (MEASURED, loopback, debug build)

Harness: `crates/realtime/tests/nf_h6_measure.rs` (ignored; no-op without `NFH6_ROLE`) driven by
`docs/network-foundations/nf-h6-measure.sh`. The publisher (server role) and the attacker (client role) are
**separate OS processes**, so the RSS is the publisher alone (private session, default
`PreAdmissionLimits`: handshake 3 s, admission 5 s, pool 128, per-source 8, /48 32). The publisher also sends
a 7-byte media object every 50 ms. RSS is `VmRSS` sampled every 100 ms. Free RAM was >= 3.2 GiB before every run
(script aborts below 2.5 GiB).

Build once: `cargo test -j2 --locked -p holochain-moq-realtime --test nf_h6_measure --no-run` (prints the
binary path), then e.g.
`NFH6_MAX_PER_SOURCE=64 REPEAT=10 RECOVER=5 docs/network-foundations/nf-h6-measure.sh <BIN> label hold NFH6_N=50`.
Scenarios: `hold` (N pinned connections: QUIC+TLS+CONNECT complete, then silent; `NFH6_MODE=moqt` for raw
QUIC), `oversize` (`NFH6_SIZE`), `valid`/`denied` (N concurrent complete admission attempts).

### D1. Held unauthenticated connections (publisher RSS, KiB)

| Run | N, mode, per-source cap | Held / refused | Baseline | Peak | After 8 s | Close time (client clock from start; deadline 5000) |
|---|---|---|---|---|---|---|
| h0 | 0 | 0 / 0 | 15264 | 15268 | 15268 | n/a |
| h20 | 20, WebTransport, 8 (default) | 8 / 12 | 15280 | 17972 | 17972 | 5003-5015 ms, all `0x4146 hm-admission/deadline` |
| h50 | 50, WebTransport, 8 (default) | 8 / 42 | 15508 | 18396 | 18396 | 5002-5027 ms |
| h20r | 20, WT, 64 (raised for measurement) | 20 / 0 | 15248 | 19116 | 19116 | 5002-5027 ms |
| h50r | 50, WT, 64 | 50 / 0 | 15560 | 21024 | 21024 | 5003-5067 ms |
| h50raw | 50, raw QUIC (`moqt://`), 64 | 50 / 0 | 15304 | 20068 | 20068 | 5002-5067 ms |

Refused connections (above the per-source cap) fail in 11-16 ms with `QUIC connect failed` (Retry/refuse at
`Incoming`); they cost the publisher no pool slot. Held connections were closed by the publisher at
5.00-5.07 s, i.e. the admission deadline is enforced within 0-70 ms (27 ms at default load); none survived.
The 3 s handshake deadline path (half-open QUIC handshakes) was NOT exercised: the harness completes the
handshake. OUTSTANDING.

Marginal RSS about (21024-15560)/50 = 109 KiB per held connection at peak (debug build, MEASURED); raw QUIC
about 95 KiB.

### D2. RSS recovery: does NOT return to baseline; growth observed
RSS after rejected connections stays at the peak (final = peak in every run). To tell allocator retention
from a leak I ran 10 waves of 50 held connections against one publisher (`h50rep10`, RSS after each wave,
KiB): 20976, 22812, 23932, 24236, 25156, 25348, 26532, 27540, 28572, 28732 (baseline 15344). Control with N=0
for 10 waves stays flat (15284 -> 15288). So the growth is caused by connections, about 0.9 MiB per 50
connections (about 18 KiB per connection per wave, +13.4 MiB after 500 connections) and had not plateaued after
10 waves. MEASURED. Not attributed: could be glibc fragmentation in a debug build or a per-connection
retention (moq-transport/quinn/web-transport state, or this crate). Needs a heap profile or a longer soak to
decide. Treat as an open finding, not a confirmed leak. At 500 connections the cost is about 13 MiB; ESTIMATED
(linear extrapolation, unverified) about 27 MiB per 1000 rejected connections.

### D3. Oversized admission proof (>64 KiB), one hostile viewer after MoQ SETUP + control announce
| Size | Close | Latency (client send to close observed) | Peak RSS growth |
|---|---|---|---|
| 70 KiB | `0x4144 hm-admission/invalid-proof` | 2 ms | +2.1 MiB (baseline 15512, peak 17644) |
| 1 MiB | same | 2 ms | +2.1 MiB |
| 8 MiB | same | 5 ms | +2.0 MiB |
Peak growth does not scale with the object size (8 MiB object, 2 MiB growth). Caveat: loopback, client sends
into a fast local link; the G1 note that moq-transport copies in-flight bytes before our check is consistent
with the small constant growth but I did not test slow/lossy links or larger sizes.

### D4. Concurrent admission attempts (16, all from one source IP 127.0.0.1)
| Run | Per-source cap | Result |
|---|---|---|
| `valid` 16 (allow-listed) | 8 (default) | 8 admitted (first media 31-36 ms), 8 failed in 10 ms with `transport unavailable` (retryable refusal at the source cap) |
| `valid` 16 | 64 | 16/16 admitted, first media 34-57 ms, total 59 ms |
| `valid` 40 | 64 | 40/40 admitted, total 129 ms, RSS 15.4 -> 22.9 MiB |
| `denied` 16 (not allow-listed) | 8 | 0 admitted: 8 refused with "You are not on this session's allowed list" (29-34 ms), 8 `transport unavailable` |
| `denied` 16 | 64 | 0 admitted, 16 refused in 34-41 ms |
No unauthorised viewer was admitted in any run. After the client process exited without a clean close,
leftover registrations (1-2) were removed about 10.2 s later (QUIC idle timeout); not a defect. Design note:
the per-source cap of 8 refuses a legitimate burst of more than 8 viewers behind one NAT; the refusal is
retryable but `try_join` is single-shot and the harness did not exercise a retry policy.

### D5. Larger-scale distinct-source pool pressure: OUTSTANDING
Cannot be measured on loopback (all connections share one source, the per-source cap of 8 hides the pool of
128, and the /64 and /48 buckets are not distinct). Reproduction, to run on a lab network, not this host:
1. Build the `nf_h6_measure` binary (command above) on the publisher machine; run the server role
   (`NFH6_ROLE=server NFH6_DIR=<dir> <BIN> --ignored --exact nf_h6_role --nocapture`), copy `server.txt` (addr, pin, session) to the clients.
2. From at least 20 distinct source IPs (e.g. a /24 of containers or `ip addr add` aliases with `SO_BINDTODEVICE`/per-source
   routing; for IPv6 test distinct /64s inside one /48 to hit the /48 cap of 32), run the `hold` client with `NFH6_N=8` each so each stays under the per-source cap while the aggregate exceeds 128.
3. Record: connections held vs refused (expect 128 held), publisher RSS baseline/peak, and whether an allow-listed
   `valid` viewer from a 21st source is admitted while the pool is full (G1 residual risk 3 predicts it is refused until the 5 s deadline).
4. Repeat with the publisher on a release build and for 3 s handshake stalls (half-open handshakes).

## Defects and findings
1. **Open finding (Medium)**: publisher RSS does not recover after rejected connections and grows about 18 KiB per
   connection with no plateau after 500 (D2). Source not located; needs heap profile.
2. **Test flake (Low/CI)**: `crates/realtime/tests/admission_v2_impaired.rs:90` (`took < 4000 ms`) failed once under
   load (4.069 s). Should be load independent before gating.
3. **Pre-existing build defect (Low)**: `crates/node/src/discovery_retry.rs:172,193,224,257` need tokio `test-util`; add to `crates/node/Cargo.toml` dev-dependencies.
4. **Misleading message (Low)**: `crates/realtime/src/quic_transport.rs:185` says `SSLKEYLOGFILE is set` also when only `HM_DEV_TLS_KEYLOG_FILE` is set.
5. **Design note**: per-source pre-admission cap 8 (`PreAdmissionLimits::max_per_source`) refuses simultaneous legitimate viewers beyond 8 from one IP/NAT.
6. **Gap**: handshake-deadline (3 s) and distinct-source pool exhaustion not measured (D1, D5). Release-profile RSS not measured (debug build only).

Raw logs (not committed): `/mnt/holochain/tmp/nfv/` (`A-*.log`, `imp-*.log`, `B-*.log`, `C*.log`) and `/mnt/holochain/tmp/nfh6/<label>/`.
