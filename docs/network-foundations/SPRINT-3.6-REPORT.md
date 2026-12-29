# Sprint 3.6 report: networking integration closure

PR #16 branch `fix/network-admission-v2`. Start `5139eb4bcbbf2565e156408d82f3bccb961d1d4f`.
Integration code SHA: `0e60714063e1fdf6e2b743b964e7066284c5be7a`. Later commits on the branch are documentation only
(check `git diff 0e60714..HEAD -- crates`). Accepted for isolated integration development only. NOT for release or internet exposure.
Reviews are code reading and are not test evidence. NF-3, NF-4, relays, DNA migration and merging were not started.

## Owner decisions
| Decision | Outcome |
|---|---|
| 1 renewal signer calls | Approved exception implemented with three sliding windows (per session id 8/60 s and 240/h; per (pin, session) 8/60 s and 120/h; process-wide 64/60 s and 960/h) checked before every signer call; bounded waits; cancel wins; fail-closed expiry. Verified on real conductors (RC-6, RC-7) and in `nf_36b`/`nf_36c`. The window protects the conductor from signer-call floods; it can REDUCE availability under attack (open M1/M2 below). Minimum supported age 5 minutes is documentation only. |
| 2 tab isolation | Automatic predecessor eviction REMOVED. The server never closes another connection on a renewal. Two tabs cannot terminate one another (`access::scope_tests` at the 15 minute age; two-tabs real-QUIC test). `consumed_by` stays as accounting only. Wire-protocol alternative documented, not implemented: `RENEWAL-PREDECESSOR-PROPOSAL.md`. |
| 3 hosted verification | Done: three hosted runs, RC-1..RC-11 on the committed DNA bundle, release-profile memory. See `REAL-CONDUCTOR-RESULTS.md`. |
| 4 F-05 | Investigated on disposable conductors (RC-3, RC-8, RC-9, RC-10). No invitation-privacy claim. No DNA change. |

## Tasks
| Task | Outcome |
|---|---|
| 5 joint reconnect classification | Codex has published NO change to `crates/node` or `crates/realtime` on any branch (checked 2026-12-07), so there was nothing to review. Claude's shared edits to `reconnect.rs` are listed in handoff section 12.4/13: jitter, backoff gate, receive-limit terminal, signer-budget waits. `AuthRejected` and `UnsupportedPeerVersion` are still retried by the loop: STILL OPEN, Codex remains the implementation owner. |
| 6 audio/video publication | Evaluation in `AUDIOVISUAL-PUBLICATION-ARCHITECTURE.md`. The directory returns one live endpoint per agent and a `Session` has one namespace and one track, so two endpoints are not discoverable. Recommended: one publication and endpoint carrying a second audio track under the same admission (Option B). NOT implemented; needs approval. |
| 7 independent review | Six fresh reviewers over the delta ranges up to `0e60714`; no Critical or High at the final code. Details below. |

## Commits
Local-then-pushed series on top of `5139eb4`: `562c279`, `cc0d04f` (amended to drop a generated test certificate), `0501c8d`, `0e60714`, plus docs. Earlier in the 3.6A series: `0f52571`, `0cac68e`, `e6e4fd6`, `ebb6a58`, `812489d`, `6aaa489`, `43b30eb`, `ad2eab6`, `e8d2a2a`.
Verification branch `verify/admission-v2-real-conductor` (retained): tested tip `b237c49` (merge of `0e60714`). Protected paths (`crates/protocol`, `dna/`, `dnas/`, root `Cargo.toml`, `Cargo.lock`): no diff since `97bb839`. Wasm not rebuilt. Cross-boundary edits: `crates/app-web/Cargo.toml` (test-only dev-dependency feature) and one call in `crates/app-web/src/tests.rs`, because the production signer budget made Codex's soak test fail; Codex must confirm. `cargo tree -e features --release` shows no `test-insecure` for app-web or realtime.

## Tests executed (lead)
- `0e60714`: realtime + node suites, `--test-threads=2`: 354 passed, 0 failed. Full app-web `--bins`, `--test-threads=1`: 145 passed, 0 failed. `cargo check --workspace --all-targets` clean.
- `0501c8d`: 497 passed, 0 failed (same scope).
- Hosted real conductors, final run `b237c49`: 11 passed, 0 failed (RC-3 and RC-8 are expected exposures).
- Implementer-reported, not repeated by the lead: screenshare 46, av-reconnect 56, hdk-bridge 24, app 55 (at `0501c8d`).
- Not executed: holochain-e2e's other suites, Windows, browser and physical QA, a wasm rebuild, clippy, real network paths, relays, an ed25519-based test of `ReconnectingSubscriber::next` (needs a node dev-dependency; declined this sprint).

## Intermittent and failed results (all kept)
- Hosted run 1 and 2: RC-1 failed (test design error, then an unverified claimed fix). Fixed in `cfbbebc`.
- `public_session_zero_overhead`: failed once in a concurrent full run, cause not captured; 15 of 15 isolated passes.
- `a_failing_signer_fails_closed_after_expiry_not_before_with_bounded_attempts`: failed once on its exact signer count in a full run, cause not captured; passed later.
- `live_fanout` (3 failures under load) and `nf_r2_viewer_memory::moq_transport_publisher_cannot_pin_memory_with_many_stalled_subgroups` (1 failure under load): passed alone and in the final full runs.
- `hardening::shutdown_ends_a_live_share_cleanly_and_is_a_no_op_when_idle`: failed in the implementer's parallel app-web runs (also at `15132d4`), passes alone and in the single-threaded full run. Not compared against the exact parent in parallel mode.
- `admission_v2_impaired`: known flake about 1 in 20, did not appear. Do not hard-gate CI.
- Test-only: `proofs_seen == 8` could not be restored (2 of 5 runs failed); `<= 8` stays with the exact signer count `== 8` asserted.
- Removed tests: four old predecessor-grace unit tests asserted the eviction behaviour that decision 2 removed; each was replaced by tests of the new behaviour. `refused >= 1` in the chained-renewals integration test was dropped because natural expiry now releases marks; the K and block caps are proven by limiter unit tests.

## Reviews (code reading) and what they found
No Critical in six rounds. One High (signer budget bypass by rotating certificates) fixed and re-reviewed. Fixed Mediums included: replacement waits without a limit, attempt-budget exhaustion before expiry, unvalidated renewal policy, signer amplification, receive-limit breach never reaching the caller, 0x4146/0x4147 terminal after overload, unbounded subgroup feeds (introduced and fixed this sprint), cross-track close of the audio/video sibling, accounting race, reserve renewals draining the reserve, wrong sizing arithmetic, reserve marks held too long.
Status update: M1, M2, M3 and the terminal classification below were addressed after this report; see [PHASE1-STABILISATION.md](../sprint36/PHASE1-STABILISATION.md) for what remains.

Open at the final code (none blocks isolated development; each is a release gate):
- M1: the process-wide signer window can be consumed by hostile private sessions the viewer watches, so legitimate renewals and new private joins in that process are refused and streams can fail terminally.
- M2: per-session keying couples relay and direct paths; a hostile relay can exhaust the budget the honest direct path needs.
- M3 (final review): a stale per-loss deadline can carry into a later unrelated loss after a long idle session and fail a stream that should wait.
- Test gaps (final review): `the_loss_deadline_persists_across_a_dropped_next` does not reach the code it names; the F1 test would pass on the removed 30 s rule; both need an injectable clock or a deeper harness.
- Reconnect loop retries `AuthRejected`/`UnsupportedPeerVersion` (Codex-owned).
- A persistent same-/24 renewer can keep that block's reserve marks occupied until each connection's admission age ends.
- Second tab of the same publication near the reserve line can consume a renewal exemption (degrades to a refused renewal, never a close).
- F-05, signing oracle (RC-3, RC-8 confirmed), R14 agent keys in warn logs, `AcceptedSession` public fields, datagram tracks without receive limits, no real-QUIC memory test for repeated feed drops.

## Process note
A subagent's report that all RC tests used the committed bundle was false and was accepted without opening the file; hosted run 2 exposed it. All later "done" claims for test code were checked against the file. Earlier lesson stays: classify failures only after comparing with the exact parent.

## Recommended next approval gate
1. Decide M1/M2 (productive/unproductive budget split, per-path keys) before any relay or untrusted-publisher use.
2. Approve implementing the single-endpoint two-track publication (Option B) so Codex can deliver audio and video over one admitted connection.
3. Ask Codex to confirm the `crates/app-web` test-only manifest edit and to implement reconnect terminal classification.
4. F-05: decide whether to build local allowlist custody and an out-of-band invitation channel; otherwise keep documenting private sessions as "access controlled, not metadata private".
