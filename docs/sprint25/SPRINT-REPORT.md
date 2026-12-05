# Holochain MoQ — Sprint 2.5 Final Report

- **Date:** 2026-12-05
- **Deliverable A (Alpha 2 Convergence):** `READY FOR REVIEW` (Draft PR targeting `integration/sprint2-streaming-foundation`; release acceptance requires deferred E2E, Windows runner, and physical QA)
- **Deliverable B (Browser Audio Foundation):** `READY FOR REVIEW` (Separate stacked Draft PR targeting `integration/sprint25-alpha2-convergence`; kept strictly separate from Alpha 2 until live browser/physical audio QA)
- **Physical QA:** `INDEPENDENT HUMAN TESTING` (Protected and untouched throughout Sprint 2.5)

---

## 1. Starting and Final SHAs

| Reference / Deliverable | Branch | Starting SHA | Code Candidate SHA |
| --- | --- | --- | --- |
| Frozen Physical QA Tested Code | `integration/sprint2-streaming-foundation~1` | `b32af3c0c6055a4252d4e18246fc4dae5b0a61c5` | Unchanged (frozen) |
| Convergence Baseline (Docs HEAD) | `origin/integration/sprint2-streaming-foundation` (PR #6) | `64508d71b47f87fef64317ac9066e4241cfcf34c` | Unchanged (docs-only diff from `b32af3c0`) |
| Agent 1 (Baseline & Reviewer) | `chore/sprint25-release-baseline` | `64508d71b47f87fef64317ac9066e4241cfcf34c` | Read-only review reports in `/mnt/holochain/build-cache/moq-sprint25/reports/` |
| Agent 3 (Bounded Staleness) | `fix/sprint25-bounded-staleness-integration` | `64508d71b47f87fef64317ac9066e4241cfcf34c` | `f72507b` (reconciled from `468a6b19`) |
| Agent 2 (UI/UX Convergence) | `feat/sprint25-ui-convergence` | `64508d71b47f87fef64317ac9066e4241cfcf34c` | `7e61772324baceb58b18a9f1a01fd2f70a436df4` (reconciled from `590fd9f5`) |
| Agent 4 (CI & Windows Builds) | `ci/sprint25-streaming-foundation` | `64508d71b47f87fef64317ac9066e4241cfcf34c` | `22adb948e5aeade77548183afad218b33fff9d74` |
| **Deliverable A — Alpha 2 Convergence** | **`integration/sprint25-alpha2-convergence`** | `64508d71b47f87fef64317ac9066e4241cfcf34c` | `674cc8f` (+ docs-only final report commit) |
| Agent 5 (Rust Audio Bridge) | `feat/sprint25-browser-audio-bridge` | `64508d71b47f87fef64317ac9066e4241cfcf34c` | `162e1daac71938ee9d4a7e6a11dd2daec4093b2c` |
| Agent 6 (Browser Opus Playback) | `feat/sprint25-browser-audio-playback` | `64508d71b47f87fef64317ac9066e4241cfcf34c` | `0ae1622bdbb567d8774ea0930de2857fef172d79` |
| **Deliverable B — Browser Audio Foundation** | **`integration/sprint3-browser-audio-foundation`** | `674cc8f` (Alpha 2) | `d1fe2d8` (+ docs-only final report commit) |

## 2. Branch Dependency Graph

```text
main (fba4ccf0)
 └─ integration/sprint2-streaming-foundation (PR #6, 64508d71; tested code b32af3c0)
     └─ integration/sprint25-alpha2-convergence (Deliverable A Draft PR, 674cc8f)
         ├─ Merge fix/sprint25-bounded-staleness-integration (Agent 3, f72507b)
         ├─ Merge feat/sprint25-ui-convergence (Agent 2, 7e617723)
         ├─ Merge ci/sprint25-streaming-foundation (Agent 4, 22adb948)
         └─ integration/sprint3-browser-audio-foundation (Deliverable B Draft PR, d1fe2d8)
             ├─ Merge feat/sprint25-browser-audio-bridge (Agent 5, 162e1daa)
             ├─ Merge feat/sprint25-browser-audio-playback (Agent 6, 0ae1622b)
             └─ Wire WatchAudioControls into VideoPlayerStage audioControlsSlot (d1fe2d8)
```

## 3. Completed Feature Summary

- **Alpha 2 Convergence (`integration/sprint25-alpha2-convergence`):**
  - **Bounded Staleness (`docs/sprint25/TRANSPORT-CONVERGENCE.md`):** `SUBSCRIPTION_QUEUE_AGE = 500 ms` ingress-time age eviction in `ObjectQueue::push()` preserving initial buffering (`has_read || dropped > 0`), additive `queue_bytes()` / `stale_dropped()`, unified `ImpairedUdpProxy`, sequential `forward_subgroups` preserving pinned `moq-transport 0.16.2` stability on impaired paths, and unapplied upstream patch reference.
  - **UI/UX Convergence (`docs/sprint25/UI-CONVERGENCE.md`):** Professional dark charcoal UI shell (`design-system/holochain-moq/MASTER.md`, `components/ui/*`, `SettingsView`, `activeIdentity`) converged onto Sprint 2 without losing streaming quality capabilities, `effective_config`, session lease renewal diagnostics, `watchCredential` refresh recovery, `moq-watch.v1` ownership, browser rendering telemetry, discard accounting, build provenance, or real-backend identity isolation. Headless Chromium responsive QA verified across `320, 390, 768, 1024, 1440, 1920px`.
  - **Reproducible CI & Windows Builds (`docs/sprint25/CI-RUNBOOK.md`):** 4 GitHub Actions workflows (`ci-pr-fast.yml`, `ci-windows.yml`, `ci-holochain-e2e.yml`, `ci-browser-live-qa.yml`) with least-privilege `contents: read`, 40-char SHA-pinned actions, `--locked`/`npm ci`, DNA/supply-chain verification scripts, and separate Chromium/Firefox Live QA targets.
- **Browser Audio Foundation (`integration/sprint3-browser-audio-foundation`):**
  - **Shared Audio Contract (`docs/sprint25/AUDIO-CONTRACT.md`):** 20-section protocol specification + 8 deterministic binary test vectors verified identically in Rust and TypeScript.
  - **Rust Authenticated Audio Bridge (`docs/sprint25/BROWSER-AUDIO-BRIDGE.md`):** Watch-scoped `GET /api/watch/audio` enforcing pre-upgrade `guard` + `moq-watch.v1` + `moq-watch-token.<64-hex>` auth, `0x02` `AudioConfig` (39 B BE) + `0x01` `AudioPacket` (14 B envelope + unchanged 21 B native `audio-transport` header + raw Opus), triple-capped `EncodedAudioQueue` (`160 ms` / `16` pkts / `64 KiB`), `250 ms` send deadline, strict non-attendance (never extends abandoned watches), and `4010` clean close on video-only sessions.
  - **Browser Opus Playback & Sync (`docs/sprint25/BROWSER-AUDIO-PLAYBACK.md`):** Feature-detected WebCodecs `AudioDecoder` (`codec: 'opus'`) + credit-bounded `MessagePort` `AudioWorklet` (no COOP/COEP weakening), continuous-phase resampler (`±0.25%` bounded drift slewing), honest 3-mode A/V sync (`audio_master` only when `has_av_alignment == 1`, `unaligned` with `av_skew_ms: null` otherwise, `video_only`), and minimal opt-in `WatchAudioControls` wired into `VideoPlayerStage`'s `audioControlsSlot`.

## 4. Independent Review Results (Agent 1)

- **Gate A (Baseline):** **APPROVED** (`/mnt/holochain/build-cache/moq-sprint25/reports/agent-1-baseline.md`).
- **Gate C (Alpha 2 Convergence `674cc8f`):** **APPROVED** (`/mnt/holochain/build-cache/moq-sprint25/reports/agent-1-gate-c-review.md`).
- **Gate D (Browser Audio Foundation `d1fe2d8`):** **APPROVED** (`/mnt/holochain/build-cache/moq-sprint25/reports/agent-1-gate-d-review.md`).

## 5. Physical QA Impact Assessment

- Active Physical QA Holochain conductor (`PID 2345024`, port `4444`, `/home/sf/.local/state/moq-physical-qa/`) and frozen Sprint 2 checkout were **never modified, restarted, rebuilt in place, or probed mutatingly**.
- All builds/tests used `/mnt/holochain/build-cache/moq-sprint25/{cargo-target,tmp}` with `CARGO_BUILD_JOBS=2` under central `build.lock` and reserved port range `14410–14499`.
