# Sprint 3 integration report

## Branch boundaries

The lead preserves a standalone integration record. Six topic branches have separate worktrees beneath `.codex-worktrees/`. The CI and packaging branches start at Alpha 2. The audio fixture, social prototype, browser design and recording design start at the published browser-audio foundation. The [sprint report](SPRINT-REPORT.md) lists the exact commits.

Code owners established in preflight retain control of their branches. Claude's work is inspected by published specifications and read-only local ownership evidence. Gate A2 remains required for changes where native audio meets the publisher, admission and watch lifecycle. See the [coordination record](CLAUDE-COORDINATION.md).

## Baseline and integration evidence

The protected Cargo manifests and DNA directories match the frozen tested baseline. Both required DnaHashes and bundle checksums passed independent read-only verification. Frontend checks used an exact archived snapshot. Historical Sprint 2.5 test evidence remains distinct from sprint verification. See the [test manifest](TEST-MANIFEST.md).

The frozen QA branch `integration/sprint2-streaming-foundation` and its PR #6 remain untouched. No conductor, local app, service database, keystore, or listener was modified. No sprint branch is merged into `main`.

## Delivery order

Review CI first against Alpha 2. Review the other change sets against their specified parent. Hosted CI, production network convergence, and hardware verification each need actual evidence before release. Use the [release acceptance record](RELEASE-ACCEPTANCE.md) and [handover](NEXT-SPRINT-HANDOVER.md) to resume.
