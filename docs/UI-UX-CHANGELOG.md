# Holochain MoQ — UI/UX Redesign Changelog

Branch: `feat/moq-ui-ux` (based on `feat/ai-studio-integration` commit `ff6b3e6bad473a60352d8873ef94b2ee30f25ce9`).

## Round 2 integration

Real Backend mode now uses the authenticated Holochain agent, durable profile and backend broadcast status throughout the shell and Settings. The profile editor publishes through app-web. Watch ownership stays in memory during navigation, and switching connection mode updates the URL for refresh. Diagnostics exclude simulated metrics in Real Backend mode, and the workbench is identified as a simulation environment. The profile modal and mobile drawer contain keyboard focus and restore it on dismissal.

See the [merge, test and browser results](round2/README.md).

## Added
- **Design System (`design-system/holochain-moq/MASTER.md`, `docs/DESIGN-SYSTEM.md`):** Consumer-media charcoal dark theme, restrained `#E11D48` live broadcast accents, WCAG 2.2 AA typography/contrast tokens, spacing, radii, shadows, reduced-motion, and `scroll-padding-top` focus rules.
- **Reusable UI Primitives (`frontend/src/components/ui/`):**
  - `AppShell.tsx` — Desktop persistent sidebar rail + sticky top header with global search + mobile slide-over drawer + mobile bottom quick-nav bar.
  - `StreamCard.tsx` — Consistent 16:9 media-first broadcast card shared by Simulation Mode and Real Backend Mode.
  - `VideoPlayerStage.tsx` — Distraction-free player stage with fullscreen, theatre mode, accessible toolbar, honest non-operational audio indicator, terminal/admission overlays, and collapsible stream telemetry.
  - `StatusBadge.tsx` — `LiveBadge`, `AccessBadge`, `BackendModeBadge`, `ProvenanceBadge`, `ConnectionStateBadge`.
  - `EmptyState.tsx` & `SkeletonCard.tsx` — Accessible empty/disconnected/loading states.
- **New Views & Routes:** `SettingsView.tsx` (`/settings`) plus dedicated consumer routes for `/following`, `/browse`, `/categories`, and `/search`.
- **Presentation & Accessibility Regression Suite (`frontend/src/components/presentation.test.ts`):** 8 new tests covering UI primitives, ARIA semantics, WCAG 2.2 AA contrast ratios, and zero-engine-import boundaries (raising total passing frontend tests from 44 to 52).
- **Documentation:** `docs/DESIGN-SYSTEM.md`, `docs/UI-UX-AUDIT.md`, `docs/COMPONENT-CATALOGUE.md`, `docs/ACCESSIBILITY-REPORT.md`, `docs/UI-UX-CHANGELOG.md`.

## Changed
- **`frontend/index.html` & `frontend/src/index.css`:** Loaded `Inter`, `Plus Jakarta Sans`, and `JetBrains Mono`; added CSS custom properties and WCAG 2.2 AA focus-not-obscured & reduced-motion rules.
- **`frontend/src/App.tsx`:** Wired `AppShell`, `SettingsView`, global search state, theatre-mode preference, and discovery section routing while preserving the light-mode Developer Workbench.
- **`frontend/src/components/BrowseDirectoryView.tsx`:** Redesigned into a media-first discovery experience with Featured Hero, Following, Browse, Categories, and Search views.
- **`frontend/src/components/WatchChannelView.tsx`:** Centered playback on `VideoPlayerStage` with clear ended/expired/admission-rejected/unavailable overlays and honest deferred Phase 7 live chat notice.
- **`frontend/src/components/BroadcasterStudioView.tsx`:** Creator-focused studio with large preview, broadcast duration, explicit browser-local mic meter separation, and durable-only moderation controls.
- **`frontend/src/components/ChannelProfileView.tsx` & `ChannelProfileModal.tsx`:** Refined channel hero banner, durable social metadata, Escape-key & initial-focus dialog accessibility, and linked validation error summary.
- **`frontend/src/components/DiagnosticsDashboardView.tsx`:** Adopted shared `ProvenanceBadge` and charcoal surfaces while preserving the exact telemetry & safe-field redaction allowlist.
- **`frontend/src/components/RealBackendPanel.tsx`:** Progressively upgraded presentation to use `StreamCard`, `VideoPlayerStage`, `EmptyState`, `StreamGridSkeleton`, and `StatusBadge` across Home/Browse/Following/Categories/Search/Watch/Studio/Profile while preserving all real API calls, watch ownership tokens, WebCodecs AV1 decoding, and strict no-simulation-fallback isolation.
- **`frontend/src/components/ChannelAvatar.tsx`:** Decoupled from `engine/socialPlane` so `RealBackendPanel` and shared primitives maintain zero simulation imports.

## Unchanged (Mandatory Restrictions Preserved)
- Zero changes to Rust crates (`crates/`), Holochain DNAs (`dna/`, `dnas/`), backend API contracts (`frontend/src/api/`), watch ownership token handling, browser origin protections, or production hApp packages.
