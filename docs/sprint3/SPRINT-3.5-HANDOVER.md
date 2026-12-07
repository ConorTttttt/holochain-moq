# Sprint 3.5 handover

Checkpoint dated 2026-12-06. Sprint 3 work is committed and the six topic drafts are open. Sprint 3.5 implementation awaits direction. Start with the [Sprint 3 report](SPRINT-REPORT.md), [test manifest](TEST-MANIFEST.md#completed-hosted-ci), and [release acceptance](RELEASE-ACCEPTANCE.md).

## Resume from the workspace

Lead checkout is `/mnt/holochain/moq-codex-sprint3`. Read `.codex-state/SPRINT-STATE.md`, `PUBLICATION.md`, `AGENT-REGISTRY.md`, and `RECOVERY.md` for exact refs, PR dependencies, worktree paths, agents, and evidence. The published lead report remains at `aee4149b59864bf9bd5823a6d92bce473fc32eeb`. This documentation checkpoint is on the local lead branch. Confirm current HEAD and clean worktree status before assigning any work.

## Priority work after authorization

1. **CI, PR #10.** Use the existing run records first. All eight finished. The serial conductor PR run passed, its push counterpart failed in non-social E2E, and the Linux test, Windows build, and two browser runs have failures to triage. Keep push and PR outcomes distinct. Hosted failure details are pinned in the [test manifest](TEST-MANIFEST.md#completed-hosted-ci).
2. **Live audio, PR #13.** Agree the baseline and file ownership with Claude before changing shared Rust. Draft #16 now carries NF-0 through NF-2 and Claude reports Gate G1 passed. Codex Gate A2 still requires independent compatibility and an explicit handoff. Attach admitted native Opus, fence writer cancellation on watch end and revocation, and verify publisher timestamp alignment, real browser output, and physical audible sync. Use the [coordination record](CLAUDE-COORDINATION.md) and [live audio plan](https://github.com/ConorTttttt/holochain-moq/blob/6c11b5f18755dfbb0622c902d1e48f50ad27a5e5/docs/sprint3/LIVE-AUDIO-INTEGRATION.md).
3. **Independent future tracks.** Review browser publishing #14, social #15, recording #11, and packaging #12 in separate workstreams. Social needs a verified Admission v2 adapter, policy refresh and revocation. Recording needs reviewed Media Core persistence and grant interfaces. Browser encoding and platform installer behavior still need implementation and verification. Start from the links in the [sprint report](SPRINT-REPORT.md#publication-record).

## Boundaries

- Preserve the verified directory and social DNA hashes, existing identities and source chains, native AV1/Opus formats, and loopback management guards. Admission v2 is fail-closed for mixed-version private peers. Keep private relay delivery disabled. See the [security review](INDEPENDENT-SECURITY-REVIEW.md) and [networking handover](https://github.com/ConorTttttt/holochain-moq/blob/5c12cca01fc8cef1866f5564aa4f59ac9f1e864a/docs/networking/SPRINT-3.5-HANDOVER.md).
- Preserve the frozen physical QA branch and PR #6, operator services and data, and Antigravity and Claude worktrees. Future disposable tests require isolated endpoints and verified port ownership. Physical measurements require a separate candidate and operator approval.
- One lead, at most two concurrent native subagents when explicitly authorized, and no nested agents. Reuse Sprint 3 specialists for their existing scope and use fresh contexts for new implementation and independent convergence review. Prefer hosted CI. Keep scratch and build artifacts on `/mnt/holochain`, set `CARGO_BUILD_JOBS=2` for approved local builds, and wait for shared resource and lock confirmation.
- Prior approval covered publication of the reviewed Sprint 3 topics and lead report. Obtain fresh approval for new pushes or draft PRs, integration of Claude's branch, and any change to the physical candidate. This checkpoint carries no authorization to merge, change `main`, deploy, tag a release, or update a conductor.
