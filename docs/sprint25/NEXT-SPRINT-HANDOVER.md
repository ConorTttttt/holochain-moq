# Sprint 2.5 -> Next Sprint Handover & Restart Instructions

## 1. Human Approval Gate (Pending)

Do NOT perform without explicit human approval:
- Changing or restarting the physical QA candidate (`PID 2345024`, port `4444`).
- Deploying Alpha 2 (`integration/sprint25-alpha2-convergence`) to physical QA hosts.
- Running `update_coordinators` on active conductors.
- Merging Draft PRs into `integration/sprint2-streaming-foundation` or `main`.
- Merging Deliverable B (`integration/sprint3-browser-audio-foundation`) into Deliverable A.
- Creating release tags or production deployments.

## 2. Recommended Next Steps

1. **Human Review of Draft PRs:** Review Deliverable A (`integration/sprint25-alpha2-convergence` -> `integration/sprint2-streaming-foundation`) first; let GitHub Actions run `ci-pr-fast.yml` and `ci-windows.yml` to verify native Windows MSVC and clean runner E2E.
2. **Complete Physical QA on Frozen Sprint 2:** Finish the 15 Ubuntu <-> Windows scenarios in `docs/sprint2/PHYSICAL-QA-RUNBOOK.md` and record any external findings.
3. **Wire Native Publisher Audio Track for End-to-End Live A/V QA:** Deliverable B's bridge (`EncodedAudioQueue` + `GET /api/watch/audio`) and browser player (`WatchAudioController` + `WatchAudioControls`) are ready and contract-verified; next sprint should wire `crates/screenshare::Sharer` / `App::start_watch_encoded` to attach live `audio-transport` Opus tracks + `MediaTimeline::aligned` pairs for full Chromium/Firefox and physical audible lip-sync QA.
4. **Deferred Scope for Future Sprints:** Browser camera/mic/screen publishing, authenticated live chat & viewer presence, recording/replay, clips, thumbnails, payments, Holochain Music/Video integration, installers.

## 3. Exact Restart / Resume Instructions

If resuming orchestration later:
1. Inspect persistent state in `/mnt/holochain/build-cache/moq-sprint25/orchestration/SPRINT-STATE.md` and `AGENT-REGISTRY.md`.
2. Worktrees are preserved under `/mnt/holochain/build-cache/moq-sprint25/worktrees/{agent-1..6,integration-alpha2,integration-audio}`.
3. Keep `CARGO_BUILD_JOBS=2`, `CARGO_TARGET_DIR=/mnt/holochain/build-cache/moq-sprint25/cargo-target`, `TMPDIR=/mnt/holochain/build-cache/moq-sprint25/tmp`, and `flock /mnt/holochain/build-cache/moq-sprint25/orchestration/build.lock`.
4. Never touch PID `2345024` or ports `4444, 4480, 3000, 4445, 4481, 4451, 3001`.
