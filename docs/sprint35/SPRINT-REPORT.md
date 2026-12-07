# Sprint 3.5A engineering stabilisation

PR #10 has the reviewed CI correction. Stacked draft #17 verifies the Windows display test fixture and draft #18 verifies browser start-up sequencing. Release acceptance remains open for reconnect reliability, conductor/browser readiness, the intermittent teardown crash and Claude's pending application-facing handoff. Physical QA remains on the frozen PR #6 candidate.

| Reference | Exact commit |
| --- | --- |
| Local lead starting checkpoint | `c3fa85b79c889bb19807b6769267e08d0a494baf` |
| Published Sprint 3 lead report | `aee4149b59864bf9bd5823a6d92bce473fc32eeb` |
| Initial CI validation head | `a1c50dc1ba6ae913ea53725b4f5611ade3e0d7b9` |
| Corrective draft PR #10 head | `f02869110963fffa3b5fd037e1b0990706c743d6` |
| Windows fixture draft #17 head | `9eb0d9d1b45f36926ea7dfa44c74cad65b0108c1` |
| Browser fixture draft #18 head | `239a3b4ea799af4554cbdbe9e6e857d1f3558f09` |
| Claude Stage A head | `97bb839d8544e1c124fa745c8ec4c2cc2a298366` |

Windows (`/root/windows35`), reconnect (`/root/reconnect35`), browsers (`/root/browser35`) and E2E (`/root/e2e35`) specialists completed their assigned corrections and investigations. The lead retained independent downstream regression reporting, reviewed workflow triggers, coordinated ownership and prepared the consolidation procedure. Fresh independent reviewer `/root/acceptance35` inspected the exact three corrective commits and found no publication-blocking issue. Its review covered signature verification, workflow trust, test validity, secret-safe crash capture, and unchanged application and DNA scope.

[CI history and new hosted runs](CHECKS-AND-FAILURES.md) · [PR #10](https://github.com/ConorTttttt/holochain-moq/pull/10) · [PR #2–#18 inventory](BRANCH-CONSOLIDATION.md) · [Sprint 3.6 gated procedure](SECURE-AUDIOVISUAL-HANDOFF.md)

## Remaining gates

- Windows follow-up passed the complete native PR workflow. Chromium on #10 and Firefox on #18 each passed their full live suite. The #18 Chromium run timed out on the initial cross-conductor follow check with all its later checks passing. The first Firefox directory timeout repeated on #10. A joint green browser result remains outstanding.
- Reconnect has an actionable source-level startup race in Claude-owned code. Reproduce and correlate it at runtime, then require two clean targeted executions on the corrected head. No timeout or assertion relaxation.
- Non-social serial E2E passed including screenshare exit. The original post-summary SIGSEGV remains unresolved after one clean execution of the diagnostic revision. Social restart persistence failed with the historical get_links response timeout. Add phase evidence with the owning team before proposing a fixture or native fix.
- Both exact protected DNA hashes passed locally. Full secure/native A/V and physical audible playback and sync remain **BLOCKED** and **HARDWARE REQUIRED**, respectively. GitHub hosts testing while the local build lock and host headroom remain unconfirmed.
- Approve Sprint 3.6 implementation and an exact networking revision only after the Claude handoff, runtime evidence and independent compatibility review. Physical testing on a later candidate requires separate operator approval.
