# Sprint 2 Outstanding Development Branch Audit & Integration Matrix

- **Audited Candidate:** `integration/sprint2-streaming-foundation` (`b32af3c0c6055a4252d4e18246fc4dae5b0a61c5`)
- **Starting Baseline:** `fix/publisher-lifecycle-finalisation` (`265fa5223917d066695841134c4188fccb87a0f4`)

---

## 1. Ancestry & Status Matrix

| Branch | Remote / Local Tip | PR | Ancestry vs `b32af3c0` | Ahead | Behind | Merge Base | Classification |
| --- | --- | --- | --- | ---: | ---: | --- | --- |
| `feat/ai-studio-integration` | `origin`: `8ea413a` / local: `0fdc6cf` | #2 (Draft) | Strict ancestor | 0 | 18 / 15 | `8ea413a5` / `0fdc6cfa` | **Already included** |
| `feat/wayland-screen-capture` | `origin`: `fde3f92` / local: `74e5a58` | #4 (Draft) | Strict ancestor | 0 | 12 / 14 | `fde3f925` / `74e5a581` | **Already included** |
| `fix/application-lifecycle-recovery` | `origin`: `8b4e095` | — | Strict ancestor | 0 | 11 | `8b4e095a` | **Already included** |
| `fix/publisher-lifecycle-finalisation` | `origin`: `265fa52` | #5 (Draft) | Strict ancestor (exact baseline) | 0 | 9 | `265fa522` | **Already included** |
| `feat/moq-ui-ux` | `origin` & local: `590fd9f` | #3 (Draft) | **Diverged** | 12 | 18 | `8ea413a5` | **Still outstanding (requires convergence branch)** |
| `fix/realtime-bounded-staleness` | `origin` & local: `468a6b1` | — | **Diverged** | 5 | 31 | `8f70135f` | **Partially independently implemented; core `subscribe.rs` fix still outstanding** |

---

## 2. Detailed Feature Audit of Diverged Branches

### A. `feat/moq-ui-ux` (`590fd9f`, PR #3 — 12 commits ahead of `8ea413a5`)

- **Outstanding features NOT in `b32af3c0`:**
  - `063720b` — Consumer media design system & CSS tokens (`design-system/holochain-moq/MASTER.md`, `docs/DESIGN-SYSTEM.md`, `frontend/index.html`, `frontend/src/index.css`).
  - `cf746d9` — Reusable UI presentation primitives (`AppShell`, `EmptyState`, `SkeletonCard`, `StatusBadge`, `StreamCard`, `VideoPlayerStage`, `SettingsView`, `ChannelAvatar`).
  - `1c07d82`, `8068c11`, `6aa1918` — Media-first redesigned views (`App.tsx`, `BroadcasterStudioView`, `BrowseDirectoryView`, `ChannelProfileModal`, `ChannelProfileView`, `DiagnosticsDashboardView`, `RealBackendPanel`, `WatchChannelView`, `LivePipelineView`, `TopBar`) and narrow-layout/reflow accessibility fixes.
  - `121ae77` — **Real-backend identity isolation** (`frontend/src/services/activeIdentity.ts`, `frontend/src/components/backendIsolation.test.ts`, `frontend/src/components/ui/useModalFocus.ts`, isolated identity/profile/broadcast state).
  - `b5c3c13`, `45862e6`, `590fd9f` — **Presentation and accessibility regression tests & Round 2 browser verification** (`frontend/src/components/presentation.test.ts`, `docs/ACCESSIBILITY-REPORT.md`, `docs/COMPONENT-CATALOGUE.md`, `docs/UI-UX-AUDIT.md`, `docs/UI-UX-CHANGELOG.md`, `frontend/scripts/round2-browser-qa.mjs`, `frontend/scripts/round2-zoom-qa.mjs`).
- **Overlapping / Superseded files requiring manual reconciliation:**
  - `frontend/src/components/RealBackendPanel.tsx`, `frontend/src/components/DiagnosticsDashboardView.tsx`, `frontend/src/api/realBackendClient.ts`, `frontend/src/api/types.ts`, `frontend/src/api/watchVideo.ts`, `frontend/src/engine/diagnostics.ts` were modified independently on both branches. Convergence must retain Sprint 2 quality profile controls, capabilities API, browser decoded/rendered telemetry, discard accounting, build provenance, and lease diagnostics **alongside** the UI/UX redesign and identity isolation.
  - Backend files in `feat/moq-ui-ux` (`crates/app-web/src/routes/watch.rs`, `crates/app-web/src/video_ws.rs`, etc.) predate `8b4e095` (`fix/application-lifecycle-recovery`), `fde3f92` (`feat/wayland-screen-capture`), `265fa52` (`fix/publisher-lifecycle-finalisation`), and all Sprint 2 backend work. **Backend changes from `b32af3c0` must strictly take precedence.**

### B. `fix/realtime-bounded-staleness` (`468a6b1` — 5 commits ahead of `8f70135f`)

- **Outstanding changes NOT in `b32af3c0`:**
  - `e15a146`, `3815771`, `87f40ed` — End-to-end bounded queued age and advancing stalled subgroup reads in `crates/realtime/src/subscribe.rs` (preserving initial buffering for short streams). `crates/realtime/src/subscribe.rs` was not modified in Sprint 2, so this fix is cleanly separable.
  - `e15a146`, `468a6b1` — Slow-subscriber queue/delivery-age/MoQ-stream measurement and late-subgroup cancellation test in `crates/realtime/tests/live_fanout.rs`.
  - `docs/SLOW-SUBSCRIBER-ANALYSIS.md` and `moq-transport-0.16.2-subgroup-cancellation.patch`.
- **Independently implemented in `b32af3c0`:**
  - `crates/realtime/tests/support/impaired_path.rs` was independently implemented by Sprint 2 Agent 3 alongside `crates/realtime/src/live.rs` (replay guard), `crates/realtime/tests/admission.rs`, and `crates/realtime/tests/network_impairment.rs`. Convergence must keep Agent 3's `live.rs`, `admission.rs`, and `network_impairment.rs` while reconciling helper utilities in `impaired_path.rs`.

---

## 3. Preservation Checklist for Mandatory Invariants

| Required Invariant | Current Location | Status in `b32af3c0` | Convergence Action |
| --- | --- | --- | --- |
| Real-backend identity isolation | `feat/moq-ui-ux` (`121ae77`) | Missing | Port `activeIdentity.ts`, `backendIsolation.test.ts`, and isolated state hooks into convergence branch |
| Correct watch WebSocket authentication | `8ea413a` (`9170d48`) + `8b4e095` | **Present** | Preserve `b32af3c0` `watchVideo.ts` + `routes/watch.rs` (`Cache-Control: no-store`, bearer token) |
| Development proxy security | `frontend/vite.config.ts` (`8ea413a`) | **Present** (identical on both) | Preserve unchanged |
| Browser refresh behaviour | `fix/application-lifecycle-recovery` (`8b4e095`) + `9170d48` | **Present** | Preserve `b32af3c0` backend (`drain_browser(generation)`, `4009` superseded cancel) and frontend watch recovery |
| Professional UI/UX design | `feat/moq-ui-ux` (`063720b`, `cf746d9`, `1c07d82`, `8068c11`, `6aa1918`) | Missing | Port design system, primitives, and redesigned views into convergence branch |
| Presentation & accessibility regression tests | `feat/moq-ui-ux` (`b5c3c13`, `45862e6`, `590fd9f`) | Missing | Port `presentation.test.ts`, `useModalFocus.ts`, and Round 2 QA scripts into convergence branch |
| End-to-end bounded subscriber staleness | `fix/realtime-bounded-staleness` (`e15a146`, `3815771`, `87f40ed`, `468a6b1`) | Missing in `subscribe.rs` | Cherry-pick `subscribe.rs` + `live_fanout.rs` bounded staleness into convergence branch; reconcile `impaired_path.rs` |

---

## 4. Proposed Convergence Plan (Do NOT Merge into `b32af3c0`)

Keep `integration/sprint2-streaming-foundation` (`b32af3c0`) untouched as the tested Sprint 2 streaming foundation candidate. After physical QA sign-off, create a dedicated convergence branch:

```text
integration/sprint2-streaming-foundation (b32af3c0)
  └── integration/sprint2-ui-and-staleness-convergence  (new branch)
        ├── 1. Cherry-pick/reconcile `fix/realtime-bounded-staleness` (`subscribe.rs`, `live_fanout.rs`, `SLOW-SUBSCRIBER-ANALYSIS.md`, reconciled `impaired_path.rs`)
        ├── 2. Port `feat/moq-ui-ux` design system, primitives, redesigned views, identity isolation (`121ae77`), and presentation/accessibility tests (`presentation.test.ts`, `backendIsolation.test.ts`)
        ├── 3. Reconcile `RealBackendPanel.tsx`, `DiagnosticsDashboardView.tsx`, `watchVideo.ts`, `diagnostics.ts` to keep Sprint 2 quality + telemetry + lease UI inside the redesigned shell
        └── 4. Re-run full Gate C + `presentation.test.ts` + `backendIsolation.test.ts` + `live_fanout` slow-subscriber tests + browser refresh QA
```
