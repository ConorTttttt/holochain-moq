# Sprint 3.5B report: networking hardening and acceptance evidence

Branch `fix/network-admission-v2` (PR #16, draft). Starting checkpoint `97bb839d8544e1c124fa745c8ec4c2cc2a298366`.
Code-reviewed commits: `1be6488fa209bc8ffbacba9bffc80082bc96ba99` plus the task-leak fix `faa19bc69d9ff442187a36d83b61d54efc441ec4` (reviewed separately). Later commits are documentation only.
Executed-test evidence: `NF-H-VERIFICATION.md` (at 09e902c) and `NF-H-VERIFICATION-2.md` (at 1be6488; see its addendum for the app-web regression).
Reviews were code reading only and are not test evidence. Completing this sprint does not
authorise internet-facing deployment.

## Work packages

| WP | Outcome | Evidence |
|---|---|---|
| NF-H1 deadlines, cancellation | Done: client connect/SETUP, server accept, queued-session deadline, `subscribe_with_cancel`, distinct `SetupError` classes, registration guard against late signers | `nf_h1_setup`, `nf_h35_fixes`, `admission_v2` cancel tests (executed) |
| NF-H2 pre-admission protection | Partly: 128 KiB rx watchdog, request-id budget 64, admitted per-source/per-agent caps. No hard memory cap is claimed or possible with the pinned moq-transport | `NF-H-TRANSPORT-NOTES.md` |
| NF-H3 interface hardening | Done: `PinnedConnection`/`ChannelBinding` private, registry `register_*` crate-private with compile_fail doctest. `AcceptedSession` fields still public (Low L6) | code review |
| NF-H4 reconnect/revocation | Done within realtime; maximum admission age NOT implemented (policy decision) | tests + review |
| NF-H5 reliability | `admission_v2_impaired` harness artifact fixed; residual flake remains (below). Node standalone compile failure PRE-EXISTS on e169df2; fixed by dev-dependency feature `test-util` | verification docs |
| NF-H6 measurement | Loopback debug-build measurements done; RSS growth is allocator retention (plateaus with `MALLOC_ARENA_MAX=1`, task and connection counts return to baseline). Distinct-source pool pressure OUTSTANDING | `NF-H-VERIFICATION.md` |
| NF-H7 release verification | Executed: release refuses `SSLKEYLOGFILE`/`HM_DEV_TLS_KEYLOG_FILE`, `dev-tls-keylog` fails in release. Shipped-binary call sites are code-read only | `NF-H-VERIFICATION*.md` |
| NF-H8 Holochain privacy | Analysis only; real-conductor verification OUTSTANDING (needs isolated or hosted runner) | `F05-AND-SIGNING-EXPOSURE.md` |
| NF-H9 handoff | Delivered | `AUDIOVISUAL-INTEGRATION-HANDOFF.md` |

## Independent review

Fresh reviewers A (transport) and B (admission) read commit a99facd, then re-read 1be6488.
Initial: two High (A: one host could fill the admitted pool; B: `connect_with_cancel` could not cancel a slow
signer and the handoff said it could) plus Mediums; all High and the Mediums marked fixed were fixed in 1be6488.
Re-review verdict: no Critical, no High remaining.

## Open findings and release gates

| ID | Sev | Finding | Gate |
|---|---|---|---|
| R1 | Medium | Many distinct sources can still fill the admitted pool of a public session (1024/64 = 16 IPv4 addresses; no /24 or /32 aggregate, no reserve for proven agents) | Before any public internet exposure |
| R2 | Medium | Viewer receive windows (2/8 MiB) do not cap viewer memory against a hostile pinned publisher; moq-transport buffering unchecked; client uni-stream count 100 | Before any relay or untrusted-publisher use |
| P1 | Medium | Distinct-source pre-admission pool exhaustion not measured (needs multi-address test) | Before public exposure |
| P2 | Medium | Maximum admission age not implemented | Product decision |
| F-05 / signing oracle | per `F05-AND-SIGNING-EXPOSURE.md` | Allowlist public in DHT; local signer reachable with admin access | Before shared-host or public use; real-conductor verification outstanding |
| L-a | Low | Agent keys can reach warn logs via `NodeError::ConnectionFailed`/`EndpointNotFound`/hdk-bridge text (`reconnect.rs:464`) | R14 release gate |
| L-b | Low | Locally generated TLS alerts reported as `PinMismatch` (forgeable Initial); diagnostics only | Document / follow-up |
| L-c | Low | `AcceptedSession` fields public (`binding` swappable in-process) | Follow-up, needs `into_parts()` |
| L-d | Low | `MoqPublishNode` (test-only) never calls `admit()`; unauthenticated | Never use for private media |
| L-e | Low | Key-log refusal text says "release build" in debug | Cosmetic |
| L-f | Low | Per-agent cap 8: 2 slots per device with shared `AccessControl`; stale sessions up to 10 s idle; signer-oracle holder can occupy all slots | Document (done in handoff) |
| L-g | Low | `subscribe_with_cancel` ignores `cancel` on public sessions; per-source cap shared behind one NAT | Document (done) |
| L-h | Low | `reconnect.rs` retries every error except `AdmissionRefused`, contradicting the handoff retry rules | Joint review with Codex |
| T-1 | Low | `admission_v2_impaired`: about 1 in 20 residual failure (tail-loss stall, not reproduced under logging); one 4.07 s cold-compile failure in verification | Do not hard-gate CI until resolved or bounded retry approved |
| F1 | Low | `accept()` can return a just-closed or just-expired session before the timer runs; consumers fail fast | Follow-up |
| T-2 | Info | holochain-e2e, IPv6 beyond loopback, release-profile RSS, 3 s half-open handshake measurement not run | Outstanding |

Remaining internet-exposure blockers: R1, R2, P1, F-05 and the signing-oracle exposure, absence of a
relay design review, no hosted multi-source or real-conductor evidence. All limits are engineering
defaults and have not been benchmarked.

## Regression found and fixed during acceptance (lead-detected)

At 1be6488 the verification run reported 3 failing `holochain-moq-app-web` tests. The lead reproduced them
single-threaded (`soak_private_authorization_rounds` every run; `repeated_watch_cycles_return_every_resource_to_baseline_without_accumulating`
intermittently), and ran the same two tests on parent `e169df2` in a throwaway worktree, where both PASS. So this
was a regression from this sprint, not pre-existing and not host load. Root cause: a per-connection accept-queue
deadline timer task that ended only at the 5 s deadline (leaking one tokio task per refused/short-lived viewer on a shared
runtime). Our earlier leak test missed it because its 5 s wait equalled the default deadline. Fix `faa19bc`: the timer now
ends when the session is taken, the connection closes, or the deadline fires; new test
`per_connection_tasks_end_on_close_without_waiting_for_deadlines` (fails with the fix disabled: 63 tasks vs baseline 3).
Executed after the fix: both app-web tests 3/3 by the implementer and passing again when re-run by the lead; full app-web
`--bins` single-threaded 145 passed, 0 failed (implementer-reported, 323 s); realtime and node suites and workspace check green (implementer-reported).
Lesson: the earlier app-web runs were first classified as "load flakiness" by the verifier; only the parent-commit comparison showed otherwise.

Reviewer A re-checked the fix (code reading): no Critical/High, no new leak; one Low F1: `accept()` can briefly return a session
whose peer already closed or whose deadline just passed (consumers fail fast). Open as Low.

## Test status summary (honest ledger)

- Executed by the verification specialist at 1be6488: realtime 194 passed/0 failed/1 ignored (by design); node 64 and 25 (`--lib`); hdk-bridge 24; screenshare 46;
  av-reconnect 56; holochain-moq-app 55; `admission_v2_impaired` 10/10 (+1 concurrent); release key-log checks; NF-H6 hold run; workspace check; clippy (no new warnings).
  app-web at 1be6488: FAILED (the regression above), fixed at faa19bc.
- Passed on rerun: `admission_v2_impaired` (one 4.07 s cold-compile failure at 09e902c, then pass).
- Not executed: holochain-e2e (needs conductors), real-conductor DNA/identity verification, distinct-source pool pressure, release-profile RSS, IPv6 beyond loopback,
  3 s half-open handshake measurement, browser/physical QA. The full realtime suite was NOT re-run by the verifier at faa19bc (the implementer reported it green).
- DNA hashes: no diff to `crates/protocol`, `dna/`, `dnas/`, `Cargo.toml`, `Cargo.lock` since 97bb839; wasm not rebuilt. sha256 of committed
  `dna/workdir/moq_directory.dna` = `531b5aa2ccdbaea64d384616e56fd37f3701fed0a0a4d70942d7730b07ac8f71`, `.happ` = `b0def8ef1f143d437d482fce97b14bd57148565a46bd9b900fb6bb229ba99197`.
