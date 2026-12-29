# Holochain MoQ — UI/UX Audit & Remaining Backend Integration Requests

## 1. Baseline Audit Findings (Before Redesign)

Inspecting commit `ff6b3e6bad473a60352d8873ef94b2ee30f25ce9` across `frontend/src/` revealed six high-impact UX issues:

1. **Developer-First Navigation Dominated Ordinary Viewing:**
   - The top bar exposed only `Home`, `Watch`, `Studio`, `Diagnostics`, `Labs`, plus prominent `Simulation / Real Backend` and `Workbench Mode` controls at equal visual weight. Missing consumer navigation destinations included `Following`, `Browse`, `Categories`, `Search`, `Channel Profile`, and `Settings`.
2. **Inconsistent Presentation Between Simulation Mode & Real Backend Mode:**
   - `RealBackendPanel.tsx` rendered raw developer cards (`Session: ...`, inline text links, bare `<canvas>` with no theatre/fullscreen chrome) separate from the main application's components.
3. **Unrefined Dark Surfaces & Ad-Hoc Styling:**
   - Surface colors (`#0B0E14`, `#121721`), spacing, and badge styles were hardcoded across components without a CSS custom property token system or documented surface hierarchy.
4. **Crowded Watch & Studio Layouts:**
   - Watch pages mixed simulated chat panels, protocol controls, and player chrome tightly beside the video frame, competing with the broadcast itself.
5. **Misleading / Ambiguous Feature Boundaries:**
   - Browser audio playback and Phase 7 realtime chat/timeouts needed stronger, unmistakable visual separation from currently operational native/durable features.
6. **Accessibility & Touch-Target Gaps:**
   - Missing `scroll-padding-top` for WCAG 2.2 AA Focus Not Obscured, inconsistent `>= 44×44px` mobile hit areas, and no Escape-key/initial-focus management in `ChannelProfileModal`.

## 2. Redesign Resolution Summary

- Generated and persisted a consumer-media design system via **UI/UX Pro Max** (`design-system/holochain-moq/MASTER.md` and `docs/DESIGN-SYSTEM.md`).
- Introduced `AppShell` with persistent desktop sidebar (`Discover`, `Creator & Account`, separated `Advanced` section), top global search, mobile slide-over drawer, and mobile bottom bar.
- Extracted pure, engine-free presentation primitives (`StatusBadge`, `EmptyState`, `SkeletonCard`, `StreamCard`, `VideoPlayerStage`, updated `ChannelAvatar`) shared by both Simulation Mode and `RealBackendPanel`.
- Preserved 100% of `RealBackendClient`, watch ownership tokens, WebCodecs AV1 decoding, durable `moq_social` flows, and the light-mode Developer Workbench.

## 3. Remaining Backend Integration Requests (Non-Invasive)

Per Task 6, no backend contracts were rewritten or fabricated. The following capabilities would further unify Real Backend Mode with the consumer media UX:

| Priority | Request | Current Behaviour | Proposed Backend / API Addition |
|---|---|---|---|
| **P1** | Browser Opus audio playback bridge | VideoPlayerStage displays an honest disabled indicator (`Video only · Audio not wired`). | Add an authenticated Opus audio track/subprotocol alongside `/api/watch/video` for browser WebCodecs `AudioDecoder` playback. |
| **P1** | Browser-to-Rust ingest preview / capture | Real Studio uses native Rust `synthetic` or `screen` capture via `POST /api/share` without a local browser preview frame. | Expose a low-bitrate local preview feed or WebRTC/WebTransport ingest endpoint if browser camera/mic publishing is desired. |
| **P2** | Real stream thumbnail / poster frames | Real `StreamCard` renders a clean charcoal placeholder with source label. | Expose optional latest-keyframe poster image endpoint `/api/sessions/{session_id}/poster.jpg` (or inline metadata). |
| **P2** | Category list & reverse channel-category lookup | `RealBackendPanel` queries a single canonical slug at a time via `GET /api/social/categories/{slug}`. | Add `GET /api/social/categories` (active slugs + counts) or per-channel category list so the Categories grid populates automatically. |
| **P3** | Phase 7 authenticated realtime chat & presence | Watch view shows an explicit `Deferred (Phase 7)` notice without fake chat controls. | Deliver broadcaster-authorized MoQ realtime chat, viewer presence, and temporary timeouts off-DHT. |
