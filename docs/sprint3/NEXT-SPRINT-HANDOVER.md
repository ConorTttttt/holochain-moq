# Sprint 3 handover

## Resume

Read the [sprint report](SPRINT-REPORT.md), [integration report](INTEGRATION-REPORT.md), and [test manifest](TEST-MANIFEST.md). The lead checkout is `/mnt/holochain/moq-codex-sprint3`. In that checkout, read `.codex-state/SPRINT-STATE.md`, `AGENT-REGISTRY.md`, and `TASK-BOARD.md`. Compare local topic tips and worktree status before making edits. Keep the audio and CI parents distinct.

## Next release work

1. Once approved, publish the CI branch and draft PR against Alpha 2. Capture each hosted workflow's exact commit and run URL, diagnose failures and keep the failed first attempts visible.
2. Agree the active networking baseline and file ownership with Claude. Review authenticated access and revocation against NF-1/NF-2 before editing publisher or watch lifecycle code. Use the [coordination record](CLAUDE-COORDINATION.md).
3. Attach existing native capture and Opus publication and subscription to the authorized watch lifecycle, then use the deterministic fixture to verify publisher alignment. Verify browser decode, worklet output and cancellation on isolated CI. Record separate physical audible and timing evidence.
4. Use the prototype and design branches as independent reviews for later work. Keep the production social transport, recording persistence, and packaged conductor lifecycle on their own acceptance gates.

Before local heavy tests, confirm the resource lock protocol and operator schedule. Keep temporary files and artifacts on `/mnt/holochain`, set `CARGO_BUILD_JOBS=2`, and verify listener ownership. The frozen physical branch and PR #6 are operator-managed.

## Sprint 3.5 checkpoint

The steps above describe the earlier release handoff. Publication and the first hosted runs have since completed. Use the [Sprint 3.5 handover](SPRINT-3.5-HANDOVER.md) for the current restart point and the [completed CI results](TEST-MANIFEST.md#completed-hosted-ci) for observed outcomes.
