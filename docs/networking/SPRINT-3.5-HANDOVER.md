# Sprint 3.5 Handover (checkpoint, no new implementation)

Date: 2026-12-06. Detail lives in the linked documents; this file is an index plus state.

## 1. Branches, SHAs, worktrees (verified via git at checkpoint)
| Purpose | Branch | HEAD | Worktree |
|---|---|---|---|
| Research (docs only), PR #9 | `research/internet-wide-streaming` | see `git log` (this handover is the newest commit) ; previous `60d0ef5` | `/mnt/holochain/moq-internet-architecture` |
| Implementation NF-0..NF-2, draft PR #16 | `fix/network-admission-v2` | `97bb839` | `/mnt/holochain/moq-network-admission-v2` (clean) |
| Parent of #16 (Sprint 2.5 convergence) | `integration/sprint25-alpha2-convergence` | `e169df2` | `/mnt/holochain/build-cache/moq-sprint25/worktrees/integration-alpha2` |
| Sprint 3 audio parent | `integration/sprint3-browser-audio-foundation` | `516fafa` | `.../integration-audio` |
| Sprint 2 base | `integration/sprint2-streaming-foundation` | `64508d7` | `/mnt/holochain/build-cache/moq-sprint2/worktrees/integration` |

Research commits: `be67c44`, `abb39a9`, `7f18cde`, `f043bd8`, `60d0ef5`.
Implementation commits: `55d9866` NF-0, `d8fef51` NF-1, `35e6db8` NF-2, `2368c38` G1 transport fixes, `79de6d8` G1 admission fixes, `97bb839` G1 report.
All other worktrees (Sprint 2/2.5 agents, `moq-ui-ux`, `moq-ai-studio-integration`, `/tmp/*`, `hv-work/*`) belong to others: do not modify.

## 2. Open PRs and dependencies (all draft; none merged by us)
- #9 research -> `integration/sprint2-streaming-foundation` (docs only).
- #16 implementation -> `integration/sprint25-alpha2-convergence`.
- Stack: #6 (Sprint 2) <- #7 (2.5 A, alpha2) <- #8 (audio B) <- #13, #14, #15, #11. #10 (CI activation) and #12 (packaging) target alpha2.
- #10/#13/#15 touch `crates/app-web/src/main.rs` (~5 lines): expect a small textual conflict when rebasing #16. No PR has CI results for our branches.

## 3. Completed assignments
Phase 1 research (6 stages, Gates A-C); Phase 2 audit, RFC verification, `ADMISSION-V2-SPEC.md`, D-1 decision, NF-0..NF-7 plan; Phase 3 Stage A: NF-0 verification, NF-1 owned QUIC wrapper + key-log hardening, NF-2 Admission v2, Gate G1 (passed, no Critical/High open).
Detail: `NETWORK-FOUNDATIONS-SPRINT.md`, `ADMISSION-V2-SPEC.md` (rev 2 authoritative), `NETWORK-THREAT-MODEL.md`, `ARCHITECTURAL-DECISIONS.md` (AD-1..AD-29), `OPEN-QUESTIONS.md`, and on the #16 branch `docs/network-foundations/NF0-VERIFICATION.md` and `GATE-G1-REPORT.md`.

## 4. Tests actually executed, and results
- Lead re-ran: `realtime` (70 lib tests, 26 `admission_v2` real-transport tests, NF-0/NF-1 tests) and `screenshare`: pass.
- Implementer-reported only (not re-run by lead): `hdk-bridge`, `app`, `av-reconnect`, `app-web`.
- Not run: `holochain-e2e` (needs conductor); `holochain-moq-node` standalone (tokio `test-util` feature-unification quirk, believed pre-existing, unconfirmed on base); IPv6 beyond loopback; release `compile_error!` for `dev-tls-keylog`; wasm DNA not rebuilt (artifact SHA-256/DnaHash verified: directory `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY`, social `uhC0kvGzdqQD0-sn5KkbXuUa38ZQ7FxnHEgvLzts9xM98AlW9V4YQ`).
- Known flake: `admission_v2_impaired` failed once under host load (4 s assertion; passes alone, worst ~2.2 s). Not loosened.

## 5. Known failures and unresolved risks
See `GATE-G1-REPORT.md`. Headlines: pre-admission memory bounded by time/windows, not a hard byte cap (weak RSS test); pre-admission SUBSCRIBE queueing bounded only by request ids; pool exhaustion from many sources; no client deadline on MoQ SETUP; `PinnedConnection` fields public; `MoqPublishNode` no accept deadline; no jitter in `RetryPolicy`; zome signing oracle reachable via local API; close reasons can be lost above ~50 ms RTT; F-05 (allowlist visible in DHT) unaddressed. All limits are engineering defaults, never benchmarked.

## 6. Security decisions and compatibility
- Admission v2 replaces v1: no legacy window, no downgrade, no production flag; mixed-version private peers fail closed with an actionable error.
- Exporter label `EXPORTER-holochain-moq-admission-v2`; zome signing function unchanged; DNA hashes, identities, AV1/Opus wire contracts preserved; `crates/protocol`, `dna/`, `dnas/`, root dependency versions have no diff.
- TLS key logging off in all builds; release refuses `SSLKEYLOGFILE`; dev logging only via debug-only `dev-tls-keylog` feature + env var.
- Wire is ALPN `h3` + WebTransport `moqt-16` (not draft-14). Pinned: moq-transport 0.16.2, quinn 0.11.9, rustls 0.23.45.
- Owner decisions: OD-1, OD-2 approved. OD-3 deferred (no relay issuer signing via the admission function; no coordinator/DNA changes without approval). OD-4/OD-5 conditional, nothing implemented. OD-6 standards-first (CAT etc.), no permanent custom capability format. OD-7 research only, no dependency upgrade without a reviewed proposal.
- Relay: public streams only, relayed media labelled unverified, no private unencrypted relay delivery (E2E design NF-7 first).

## 7. Outstanding work (all need explicit approval; none authorised now)
Rebase #16; make impaired test deterministic; publisher-only RSS measurement and limit benchmarks; privatise `PinnedConnection` fields; CI feature-tree check for `test-insecure`; then NF-3 (path selector), NF-4 (public relay prototype, Gate G2), NF-5..NF-7 deferred. No relay forwarding, NAT traversal, relay-discovery DNA, or dependency upgrades.

## 8. File ownership and coordination boundaries
- Research branch: docs only, owned by lead. #16: wrapper `quic_transport.rs` owned by one agent at a time; admission (`admission.rs`, `admission_v2.rs`, `access.rs`) by one agent at a time.
- Do not touch Antigravity (Sprint 2.5/3) worktrees or other agents' branches. `.claude/` stays untracked. Never commit credentials, TLS keys, session secrets or personal paths.

## 9. Physical QA and human approval boundaries
- Do not interfere with the human operator's physical Ubuntu/Windows streaming tests or the QA checkout.
- Local tests only on disposable endpoints, isolated ports, synthetic media; no third-party systems, no public endpoints. The test authorisation was granted for Stage A only; CLAUDE.md's manual-test rule applies again unless re-granted.
- Human approval required for: pushes of new work, opening PRs, merging (never by us), deploys (never), any NF-3+ work, OD-3..OD-7 decisions, DNA/dependency changes. Rule 11 relaxation covered only NF-0..NF-2.

## 10. Resource and concurrency limits
Max two concurrent subagents; no nested agents; no experimental Agent Teams; specialists read-only unless an implementer is explicitly assigned one worktree; no repeated polling; avoid repeat repo scans.

## 11. Agent reuse
Custom specialists (read-only) are reusable by type: `moq-repository-auditor`, `moq-protocol-researcher`, `moq-relay-architect`, `moq-scalability-analyst`, `moq-security-reviewer` (auditor needed a resume after a turn limit).
Session agents (IDs valid only while the session lives; context large, treat as non-durable):
- `a9786f529d8b8b3cc` wrapper owner and `ac437a8784970baff` admission owner: reusable for follow-ups inside their own files (flake fix, field privacy) if still alive.
- `aa942cdb1fac5397b`, `a63c1259318370096` G1 reviewers: they saw the fixes; use FRESH reviewers for G2 and for any new code (independence).
- Fresh contexts required: any NF-3/NF-4 implementation, G2 review, dependency-upgrade proposal (OD-7), capability-format standards review (OD-6).


## Sprint 3.5B outcome (2026-12-06)

- PR #16 (`fix/network-admission-v2`) head `0bd29d8ad0ae825db0aacbf523bd8406bb759126`, pushed non-force; base unchanged. Code-reviewed SHA `faa19bc69d9ff442187a36d83b61d54efc441ec4`; later commit is docs only. Start was `97bb839`.
- Authoritative records live on the PR #16 branch under `docs/network-foundations/`: `SPRINT-3.5B-REPORT.md` (work packages, findings register, release gates, honest test ledger),
  `NF-H-VERIFICATION.md`, `NF-H-VERIFICATION-2.md`, `NF-H-TRANSPORT-NOTES.md`, `F05-AND-SIGNING-EXPOSURE.md`, `AUDIOVISUAL-INTEGRATION-HANDOFF.md` (Codex).
- Lead-detected regression (task leak, passes on e169df2, failed at 1be6488) fixed in faa19bc; do not describe it as flakiness.
- Gate status: independent reviewers A and B found no unresolved Critical/High at the final code. Open Mediums R1 (admitted-pool exhaustion by many sources), R2 (viewer memory vs hostile publisher), P1 (distinct-source pool pressure unmeasured), P2 (no max admission age). These and F-05/signing exposure block internet exposure.
- Not executed: holochain-e2e, real conductors, distinct-source/hosted tests, release-profile RSS. Not approved/started: NF-3, NF-4, relays, dependency upgrades, merging, deployment.
- Codex-facing shared edits: `crates/node/src/reconnect.rs` (jitter; its retry classification mismatches the handoff rules), `crates/node/Cargo.toml` (tokio `test-util` dev-dependency), `crates/hdk-bridge` (error text, no agent keys). Codex's published branches touch only `crates/app-web`.
- Agent reuse: transport owner (`a9786f529d8b8b3cc`) and admission owner (`ac437a8784970baff`) are reusable for follow-ups in their files; reviewers A (`af479436b15a7b60b`) and B (`a648fd286ee7a6696`) have now seen the fixes and must be replaced with fresh contexts for any future review.
