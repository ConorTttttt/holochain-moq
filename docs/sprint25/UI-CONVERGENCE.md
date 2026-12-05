# Sprint 2.5 — Professional UI/UX Convergence (Alpha 2 / Deliverable A)

- **Branch:** `feat/sprint25-ui-convergence`
- **Base (Sprint 2 HEAD):** `64508d71b47f87fef64317ac9066e4241cfcf34c`
- **UI/UX Source (`origin/feat/moq-ui-ux`):** `590fd9f5357c05c8025ef97c69b0ae57624f09ac`
- **Shared Ancestor:** `8ea413a5fc45ba866fa9d06308867713ee88c50b`

---

## 1. Three-Way Reconciliation Summary

This branch converges the `origin/feat/moq-ui-ux` consumer-media dark charcoal design system, navigation shell, WCAG 2.2 AA accessibility improvements, and Real Backend identity isolation onto Sprint 2's streaming foundation without losing any Sprint 2 backend contract or operational feature.

### 1.1 Imported Design System, Primitives & Views (Non-Overlapping)
- **Design System & Documentation:** `design-system/holochain-moq/MASTER.md`, `docs/DESIGN-SYSTEM.md`, `docs/UI-UX-AUDIT.md`, `docs/COMPONENT-CATALOGUE.md`, `docs/ACCESSIBILITY-REPORT.md`, `docs/UI-UX-CHANGELOG.md` (legacy binary screenshot archives under `docs/round2/` were deliberately omitted).
- **Theme & Typography:** `frontend/index.html`, `frontend/src/index.css` (Inter, Plus Jakarta Sans, JetBrains Mono, dark charcoal surface hierarchy `#0A0B0F` → `#13161F` → `#1A1E2A`, restrained `#E11D48` LIVE accent, `prefers-reduced-motion`, and WCAG 2.2 AA `scroll-padding-top` focus-not-obscured rules).
- **Reusable UI Primitives (`frontend/src/components/ui/`):** `AppShell.tsx`, `EmptyState.tsx`, `SkeletonCard.tsx`, `StatusBadge.tsx`, `StreamCard.tsx`, `VideoPlayerStage.tsx`, `useModalFocus.ts`.
- **Views, Services & Regression Suites:** `SettingsView.tsx`, `services/activeIdentity.ts`, `components/backendIsolation.test.ts`, `components/presentation.test.ts`, and redesigned `BrowseDirectoryView.tsx`, `WatchChannelView.tsx`, `BroadcasterStudioView.tsx`, `ChannelProfileView.tsx`, `ChannelProfileModal.tsx`, `ChannelAvatar.tsx`, `LivePipelineView.tsx`, `TopBar.tsx`.

### 1.2 Three-Way Reconciled Files
1. **`frontend/src/App.tsx`**
   - Wired `AppShell`, `SettingsView`, `activeIdentity`, URL connection-mode sync, theatre-mode preference, global search, and discovery routes while preserving the light-mode Developer Workbench.
   - Kept `<RealBackendPanel>` mounted across view transitions in Real Backend mode and keyed by `realClient.videoWebSocketUrl()` so switching backend targets cleanly resets tab-scoped watch credentials while in-app navigation preserves active watch ownership.
2. **`frontend/src/components/RealBackendPanel.tsx`**
   - Adopted the consumer-media dark charcoal presentation (`StreamCard`, `VideoPlayerStage`, `EmptyState`, `StreamGridSkeleton`, `StatusBadge`, `ChannelAvatar`, `onIdentityChange`, durable profile publishing via `app-web`).
   - Preserved **all** Sprint 2 streaming foundation features:
     - `GET /api/capabilities` discovery and Broadcaster Studio quality/encoder controls (`profile`, `encoder` `rav1e`/`svt_av1`, `keyframe_interval_ms`, `preset`, `quality`/CRF, `allow_exploratory` opt-in).
     - Active broadcast `effective_config` display, session-scoped `stopShare(session_id)`, and `!appState.share?.finished` guards.
     - Tab-scoped `watchCredential.ts` (`readWatchCredential` / `storeWatchCredential` keyed by `videoUrl`), refresh recovery (`restoringWatch` + `isRefreshRecovery`), `ownedWatch` ownership verification, and race-safe `refresh` / `handleLeaveWatch` with auto-leave on `ownedWatch?.finished`.
     - Browser rendering telemetry via `playWatchVideo`'s `onTelemetry` → `client.postWatchTelemetry(id, token, report)`.
3. **`frontend/src/components/DiagnosticsDashboardView.tsx`**
   - Adopted `ProvenanceBadge`, charcoal surfaces (`#13161F`), WCAG AA contrast (`bg-amber-800`), keyboard-accessible `tabIndex={0}` regions, and real-mode simulation exclusion (`dhtMediaFrameCalls: null`, `dhtChatWrites: null`, real-only `extraContext`).
   - Preserved Sprint 2's 2-second `client.getDiagnostics()` polling in Real Backend mode.
4. **`frontend/src/engine/diagnostics.ts`**
   - Preserved all Sprint 2 real-backend telemetry metrics (publisher/viewer bitrate & rolling bitrate, FPS, bounded queue occupancy, viewer discard accounting, encoder keyframes & browser WebCodecs decode errors/backlog, backend process CPU/RSS/threads/uptime + capture subprocess RSS, running binary build revision, lifecycle & finalisation timing).
   - Added a `session_lease` metric surfacing `realDiagnostics.lease` (`state`, `renewal_count`, `consecutive_failures`, `expires_in_ms`) with `measured` provenance in Real Backend mode.
   - Adopted nullable `dhtMediaFrameCalls: number | null` and `dhtChatWrites: number | null` on `SanitizedDiagnosticExport` so zero simulated counters leak into Real Backend exports.

### 1.3 Approved Protected-File Edit & Unchanged Boundaries
- **`frontend/package.json` (Gate B approved):** 1-line `"test"` script update adding `src/components/*.test.ts` to `tsx --test` (zero dependency changes).
- **Untouched:** `crates/*`, `dna/*`, `dnas/*`, `Cargo.lock`, `frontend/src/api/*`, `frontend/devProxyGuard.ts`, `frontend/vite.config.ts`.

---

## 2. Stage 4 Browser Audio Integration Hook (Deliverable B / Agent 6)

`VideoPlayerStageProps` (`frontend/src/components/ui/VideoPlayerStage.tsx`) exposes an optional, additive slot:

```ts
audioControlsSlot?: React.ReactNode;
```

- When omitted (Alpha 2 / Deliverable A default), `VideoPlayerStage` renders the honest disabled `Video only · Audio not wired` control.
- During Stage 4 integration, Agent 6's `useWatchAudio` / Opus controls can be passed directly into `audioControlsSlot` without modifying `VideoPlayerStage` internals or `AppShell`.

---

## 3. Security & Isolation Verification

- **Watch Ownership & Subprotocol:** `watchVideo.ts` (`moq-watch.v1` + `moq-watch-token.<token>`) and `watchCredential.ts` (strict UUID + 64-hex validation, `sessionStorage` scoped per backend URL) are preserved verbatim; credentials never enter DOM text or sanitized diagnostic exports.
- **Dev Proxy Origin Guard:** `devProxyGuard.ts` and `vite.config.ts` are untouched (`devProxyGuard.test.ts` PASS).
- **Zero Simulation Leakage:** Verified by `backendIsolation.test.ts` (4/4), `presentation.test.ts` static zero-engine-import assertion on `RealBackendPanel.tsx`, `ChannelAvatar.tsx`, and `components/ui/*`, `diagnostics.test.ts` (zero `simulated` provenance and `null` simulated DHT counters in Real Backend mode), and live headless Chromium verification of `/?backend=real`.

---

## 4. Verification Results

### 4.1 Typecheck, Unit & Regression Suite, and Build
- `npm run typecheck` (`tsc --noEmit`): **PASS** (0 errors)
- `npm test` (`tsx --test`): **78 / 78 PASS** across 12 suites (including `devProxyGuard`, `realBackendClient`, `watchCredential`, `watchVideo`, `watchTelemetry`, `backendIsolation`, `presentation`, `diagnostics`, `controlPlane`, `round2`, `simulation`, `socialPlane`, `webcodecs`)
- `npm run build` (`vite build`): **PASS** (`dist/assets/index-*.js` built cleanly in 1.11s)

### 4.2 Responsive Browser Verification (Headless Chromium on Reserved Port `14420`)
Verified `vite preview --host 127.0.0.1 --port 14420 --strictPort` using Playwright's `chrome-headless-shell` across all 6 required widths (`320, 390, 768, 1024, 1440, 1920px`):

| Mode / View | Viewports Tested | Horizontal Overflow | Uncaught Errors | Notes |
|---|---|---|---|---|
| Simulation — Home | `320, 390, 768, 1024, 1440, 1920` | `0 / 6` | `0` | Hero, sidebar/mobile nav, live cards verified |
| Simulation — Watch | `1440` | `0` | `0` | `VideoPlayerStage`, honest video-only audio control, deferred chat notice verified |
| Simulation — Diagnostics | `1440` | `0` | `0` | `ProvenanceBadge`, `Session Lease Renewal`, `Running Binary Build Revision` verified |
| Real Backend — Home (disconnected) | `320, 390, 768, 1024, 1440, 1920` | `0 / 6` | `0` | `Real Backend` badge shown; `leakedSimulatedIdentity: false` across all 6 viewports |

### 4.3 Deferred / Hardware-Gated Checks
- Live two-conductor real-backend browser streaming QA and physical screen-capture QA are deferred to Stage 3/4 integration and Physical QA (protected conductors untouched).
