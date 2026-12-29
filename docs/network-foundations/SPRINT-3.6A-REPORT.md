# Sprint 3.6A report: networking acceptance and audiovisual integration support

Branch `fix/network-admission-v2` (PR #16, draft, not merged). Start `0bd29d8ad0ae825db0aacbf523bd8406bb759126`.
Integration code SHA: `e8d2a2a0d72221c86c2a6dcc77705930fd6f32cc`. Later commits are docs only.
Accepted for isolated integration development only. NOT for release, NOT for internet exposure.
Reviews are code reading and are not test evidence.

## Task status
| Task | Outcome |
|---|---|
| 1 shared reconnect / namespace race | Race REPRODUCED in test-only `MoqPublishNode` (61/250 viewers hung) and fixed (`0f52571`). NOT reproducible in production `MoqLivePublication` (0/250). Codex's `not_found` is app-web's directory lookup, a different symptom. The Codex Sprint 3.5A report is not committed anywhere; its content was not available. |
| 2 transport lifecycle | Done. Cancel observed in every phase on public and private sessions; cancelled connections never register later; two publications of one watch share one `AccessControl` (tests `nf_36a_cancel`). |
| 3 admission lifetime | Done. Default 15 min, `0x4145`, make-before-break `RenewingSubscription`, bounded retries, server-side predecessor close. Needs owner acceptance of the Holochain-call exception. |
| 4 resource protection | R1 mitigated, R2 mitigated, P1 measured (loopback, debug). Release-profile run skipped (swap exhausted). |
| 5 real-conductor verification | NOT EXECUTED. Plan in `REAL-CONDUCTOR-VERIFICATION-PLAN.md`. Needs approval for a disposable hosted ref. |
| 6 F-05 | NOT EXECUTED. Questions and claims to avoid are in the plan. No DNA change proposed. |
| 7 audiovisual contract | Handoff section 12 written. No production audio pipeline implemented. |
| 8 regression and review | Five independent code-reading review rounds; no Critical or High at the final code. |

## Commits (local before push, then on PR #16)
`0f52571` namespace ordering; `0cac68e` cancel in all phases; `e6e4fd6` admission age; `ebb6a58` R1/R2/P1; `812489d`, `6aaa489`, `43b30eb`,
`ad2eab6`, `e8d2a2a` review fix passes. Protected paths (`crates/protocol`, `dna/`, `dnas/`, `Cargo.toml`, `Cargo.lock`): no diff since `97bb839`. Wasm not rebuilt.

## Tests executed
- Lead, `e8d2a2a`: app-web pair (`soak_private_authorization_rounds`, `repeated_watch_cycles_return_every_resource_to_baseline`) plus realtime and node suites, `--test-threads=2`: 331 passed, 0 failed (count includes the 2 app-web tests); `cargo check --workspace --all-targets` clean.
- Lead, `6aaa489`: `nf_36a_cancel` 11, `nf_36b_age` 13, `nf_h35_fixes` 3, `ns_readiness_race` 3 passed. Lead, `ad2eab6`: 328 passed, 0 failed, same scope.
- Lead, 15 isolated runs of `public_session_zero_overhead`: 15 passed.
- Implementer-reported (not repeated by lead): 5 repeated runs each of the timing-based new tests, 0 failures.
- Not executed: holochain-e2e, real conductors, release-profile memory, IPv6 beyond unit tests, browser and physical QA, full app-web suite at the final SHA (only the pair), clippy, screenshare, av-reconnect, hdk-bridge, wasm rebuild.

## Flaky or intermittent (all kept visible)
- `public_session_zero_overhead`: failed once in a concurrent full run, cause not captured; 15/15 isolated passes.
- `a_failing_signer_fails_closed_after_expiry_not_before_with_bounded_attempts`: failed once (exact signer-call count) in a full run, cause not captured; later passed 8/8 isolated, 5/5 file runs and the final full runs.
- `admission_v2_impaired`: known residual about 1 in 20; did not appear in these runs. Do not hard-gate CI.
- Fixed test artifacts: two timing margins and a child-process exit race (reported by the implementer).

## Measured (loopback, debug build) vs estimated
| Figure | Value | Label |
|---|---|---|
| Namespace race, `MoqPublishNode`, before/after fix | 61/250 failed, 0/250 | MEASURED |
| P1 pre-admission pool, 168 distinct sources, defaults | 128 held, 40 refused, fill about 1.0 s, legitimate viewer admitted about 4 s after | MEASURED |
| R2 viewer RSS, hostile 48 MiB declared object, default ceiling / unlimited | 15.8 to 16.2 MiB / 15.6 to 68.2 MiB (peak 117.4) | MEASURED |
| Heap per retained 128-byte object | about 2.2 KiB | derived |
| Admitted-pool attacker cost to drain | about 4 /24 blocks and about 142 addresses (v4); IPv6 gains little | ESTIMATED |
| Hostile publisher signer calls (redial gate alone) | 7 first minute then about 1/min; 5-6/min for a 10 s hold; mixed 14-16; with `establish` retries 25-30 | UNMEASURED ESTIMATE of the redial gate only, superseded |
| Hostile publisher signer calls with the signer budget (per session 8 per 60 s, 240 per hour; per pin 8 and 120; process 64 and 960), including a NEW certificate per connection | exactly 8 in 30 attempts under 60 s, for each close code, a dropped connection and 30 rotated certificates | MEASURED (nf_36c_signer_budget) |
| Release-profile RSS | not measured | skipped |

## Findings
Reviews found no Critical or High at the final code. Fixed during the sprint: renewal retry storm and unbounded waits (M1-M3), signer amplification, security-claim wording, keyframe after swap, R1 reserve blocking renewal, R2 breach not reaching the caller, 0x4146/0x4147 terminal after overload, unbounded subgroup feeds (introduced and fixed in this sprint), cross-track close of the A/V sibling (fixed by publication scope), budget accounting race.
Open Mediums and Lows:
- Reconnect loop still retries `AuthRejected`/`UnsupportedPeerVersion` (joint item).
- Signer-call rate is bounded by the process-wide signer budget (per session, per pin, process); see NF-H-TRANSPORT-NOTES.md. No per-subscriber fair share.
- Server-side predecessor eviction was REMOVED (Sprint 3.6): two tabs never close each other. Tab B can consume tab A's renewal exemption, so A's renewal can be refused near the cap or reserve line, sustainably, until a slot frees. Naming the replaced connection needs a wire change (RENEWAL-PREDECESSOR-PROPOSAL.md).
- Datagram tracks not covered by receive limits; real-QUIC memory test for repeated feed drops missing; N-2/M-1 tests use in-process readers.
- Per-agent cap lets a signer-oracle holder fill the 8 slots; shared CGNAT /24 can be refused inside the reserve.
- `RenewingSubscription` has no production caller; the delta `ad2eab6..e8d2a2a` was lead-reviewed only.
- Carried from 3.5B: F-05, signing oracle, R14 agent keys in warn logs, `AcceptedSession` public fields.

## Recommended next approval gate
1. Accept or reject the Holochain-call exception for admission renewal (default 15 min).
2. Approve a disposable hosted verification ref combining Codex's CI with PR #16 for real-conductor tests (Tasks 5 and 6).
3. Commit the Codex Sprint 3.5A report and agree the reconnect classification in a joint review.
4. Decide on F-05 mitigation scope. No DNA change is proposed here.
NF-3, NF-4, relays, merging and internet exposure remain unauthorised.

Signer-budget sizing assumptions and release blockers: see NF-H-TRANSPORT-NOTES.md, Known limitations (release blockers).
