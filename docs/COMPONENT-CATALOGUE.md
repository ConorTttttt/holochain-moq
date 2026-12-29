# Holochain MoQ — Reusable Presentation Component Catalogue

All presentation primitives in `frontend/src/components/ui/` and `ChannelAvatar.tsx` are pure UI components with **zero imports from `frontend/src/engine/`**, enabling safe reuse across both Simulation Mode and `RealBackendPanel`.

---

## 1. Navigation & Shell

### `AppShell` (`frontend/src/components/ui/AppShell.tsx`)
- **Purpose:** Coherent desktop + mobile consumer application shell.
- **Desktop (`>= 1024px`):** Sticky 64px top header (brand, global search, restrained Backend Mode badge, Go Live CTA, profile avatar) + persistent 248px left sidebar split into `Discover` (`Home`, `Following`, `Browse`, `Categories`, `Search`), `Creator & Account` (`Broadcaster Studio`, `Channel Profile`, `Settings`), and separated `Advanced` (`Network Diagnostics`, `Protocol Labs`, `Developer Workbench`).
- **Tablet & Mobile (`< 1024px` / `< 768px`):** Accessible slide-over drawer (`role="dialog"`, `aria-modal="true"`, Escape dismissal) + fixed bottom quick-nav bar with `>= 48px` tall touch targets.

### `TopBar` (`frontend/src/components/TopBar.tsx`)
- **Purpose:** Preserved header for the light-mode Technical Developer Workbench (`Live Pipeline`, `Discovery & TLS`, `Wire & Contracts`, `Phases & DNA`).

---

## 2. Media Discovery & Feedback Primitives

### `StreamCard` (`frontend/src/components/ui/StreamCard.tsx`)
- **Purpose:** Consistent 16:9 media-first broadcast card shared by Home, Following, Browse, Categories, Search, and `RealBackendPanel`.
- **Props:** `title`, `channelName`, `channelHandle?`, `avatarUrl?`, `thumbnailUrl?`, `isLive`, `isPrivate?`, `category?`, `sourceLabel?`, `metaText?`, `tags?`, `onWatch`, `onOpenProfile?`, `disabled?`, `testId?`.
- **Accessibility:** Descriptive `aria-label` on play and profile buttons; decorative scrims/icons marked `aria-hidden="true"`; no layout-shifting scale hover transforms.

### `EmptyState` (`frontend/src/components/ui/EmptyState.tsx`)
- **Purpose:** Uniform empty, offline, disconnected, and error states (`neutral | warning | error` tones) with optional primary/secondary `>= 44px` action buttons.

### `StreamCardSkeleton` & `StreamGridSkeleton` (`frontend/src/components/ui/SkeletonCard.tsx`)
- **Purpose:** Reduced-motion-safe loading placeholders with `role="status"`, `aria-busy="true"`, and screen-reader status announcement.

### `ChannelAvatar` (`frontend/src/components/ChannelAvatar.tsx`)
- **Purpose:** Circular broadcaster avatar supporting both `profile` objects and standalone `displayName` + `avatarUrl` props, automatic fallback initials, `referrerPolicy="no-referrer"`, and `xs | sm | md | lg | xl` sizes.

---

## 3. Video Playback & Status Primitives

### `VideoPlayerStage` (`frontend/src/components/ui/VideoPlayerStage.tsx`)
- **Purpose:** Distraction-free `#000000` 16:9 / 21:9 video stage shared by `WatchChannelView` and `RealBackendPanel`.
- **Features:**
  - Fullscreen (`requestFullscreen` / `exitFullscreen`) and Theatre Mode toggles (`aria-pressed`).
  - Accessible `role="toolbar"` control bar with `>= 44×44px` hit areas.
  - Honest disabled audio indicator (`Video only · Audio not wired`) so unimplemented browser audio is never misrepresented.
  - Terminal/admission overlays (`ended`, `expired`, `unauthorized`, `unavailable`) with `role="status"` and `aria-live="polite"`.
  - Collapsible `Stream Stats` diagnostics panel (`aria-expanded` + `aria-controls`).

### `StatusBadge` (`frontend/src/components/ui/StatusBadge.tsx`)
- `LiveBadge`: Broadcast crimson `#E11D48` pill (static dot under `prefers-reduced-motion`).
- `AccessBadge`: `Public` vs `Invite-only` with `Globe` / `Lock` icons.
- `BackendModeBadge`: `Real Backend` (emerald) vs `Simulation` (amber).
- `ProvenanceBadge`: `Measured` / `Estimated` / `Simulated` / `Unavailable`.
- `ConnectionStateBadge`: `Connected`, `Connecting`, `Reconnecting`, `Stream Ended`, `Expired`, `Admission Rejected`, `Offline`.

---

## 4. Feature Views

- `BrowseDirectoryView`: Unified discovery engine supporting `home`, `following`, `browse`, `categories`, and `search` sections.
- `WatchChannelView`: Player-first simulation watch experience with `VideoPlayerStage`, invite-only unlock gate, channel info, and honest deferred chat notice.
- `BroadcasterStudioView`: Creator workspace with large preview, source selection, stream metadata, access policy, browser-local mic meter clearly distinguished from network Opus delivery, and durable moderation controls.
- `ChannelProfileView` & `ChannelProfileModal`: Channel identity, follow/following lists, durable moderation policy, and Escape/focus-managed profile editor dialog.
- `SettingsView`: Runtime connection mode, gateway URL, theatre-mode default, profile shortcut, and advanced tool links.
- `DiagnosticsDashboardView`: Provenance-tagged telemetry groups + preserved safe-field redaction allowlist JSON export.
- `RealBackendPanel`: Real Holochain & MoQ controller now presenting its genuine data through `StreamCard`, `VideoPlayerStage`, `EmptyState`, `StreamGridSkeleton`, and `StatusBadge`.
