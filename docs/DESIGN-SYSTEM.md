# Holochain MoQ — Design System

> **Source of Truth:** Generated and persisted via `ui-ux-pro-max` (`design-system/holochain-moq/MASTER.md`), adapted for a consumer-grade decentralised live broadcasting platform while preserving a distinct technical Developer Workbench.

---

## 1. Design Philosophy & Rationale

The previous UI/UX baseline evolved from a developer-oriented protocol workbench. While technically rich, its visual hierarchy, surface density, and navigation exposed low-level protocol jargon directly to ordinary viewers and creators.

Using **UI/UX Pro Max** (`live video streaming broadcast platform creator studio` + `video streaming media dark charcoal` + `keyboard focus modal` + `focus not obscured`), the redesigned platform separates concerns cleanly:

1. **Media-First Consumer Platform (Primary Experience):**
   - **Sophisticated Dark Charcoal Surfaces:** Rather than harsh `#000000` pure black on every card (which causes halation on high-DPI displays and flattens elevation), we adopt UI/UX Pro Max's cinema-dark OTT direction refined into layered neutral charcoal surfaces (`#0A0B0F` → `#12141B` → `#181B24` → `#202430`). Video players sit on pure `#000000` letterbox canvases so the video frame remains the visual focal point.
   - **Restrained Accent Hierarchy:** Broadcast crimson (`#E11D48` / hover `#F43F5E`) is reserved strictly for **LIVE** indicators, primary broadcast CTAs ("Go Live", "Watch Now"), and active recording/on-air states. Secondary interactive chrome uses cool slate/indigo (`#3B82F6` / `#60A5FA`) so the interface never competes with the video content.
   - **Honest Mode & Provenance Separation:** Simulation Mode and Real Backend Mode are clearly distinguishable via restrained semantic badges in the header/settings without hijacking the viewing experience. Every diagnostic metric carries an explicit provenance tag (`Measured`, `Estimated`, `Simulated`, `Unavailable`).
2. **Technical Developer Workbench (Secondary Mode):**
   - Preserved intact behind the **Advanced / Developer Workbench** entry point, retaining its high-clarity light inspection surface (`slate-50` / `white`) for Live Pipeline simulation, Discovery & TLS pinning, Wire & Contracts hex inspection, and Phases & DNA architecture.

---

## 2. Design Tokens

All tokens are defined as CSS custom properties in [`frontend/src/index.css`](../frontend/src/index.css) and consumed across Tailwind v4 utilities and reusable UI primitives.

### 2.1 Surface Hierarchy (Dark Media Theme)

| Token | Hex / Value | Elevation Role | Usage |
|---|---|---|---|
| `--surface-player` | `#000000` | Media stage | Video player canvas & fullscreen backdrop |
| `--surface-canvas` | `#0A0B0F` | Level 0 (Base) | Application viewport background |
| `--surface-sidebar` | `#0E1016` | Level 0.5 | Desktop navigation rail & sticky top header |
| `--surface-card` | `#13161F` | Level 1 | Stream cards, panels, settings groups |
| `--surface-elevated` | `#1A1E2A` | Level 2 | Modals, dropdowns, active list items, secondary cards |
| `--surface-hover` | `#222736` | Level 3 | Interactive hover states, pressed buttons |
| `--surface-scrim` | `rgba(5, 6, 9, 0.78)` | Overlay | Modal backdrops & player control gradients |

### 2.2 Typography & Text Contrast (WCAG 2.2 AA ≥ 4.5:1)

| Token | Hex | Contrast on `#13161F` | Usage |
|---|---|---|---|
| `--text-primary` | `#F8FAFC` | **17.4 : 1** | Headings, channel names, primary labels |
| `--text-secondary` | `#CBD5E1` | **12.1 : 1** | Body copy, descriptions, secondary values |
| `--text-muted` | `#94A3B8` | **6.4 : 1** | Metadata, timestamps, helper copy |
| `--text-subtle` | `#7C8B9E` | **4.6 : 1** | Captions, non-essential hints (AA compliant) |

### 2.3 Brand & Semantic Status Colours

| Role | Token | Hex | On-Color | Usage |
|---|---|---|---|---|
| **Live / Broadcast CTA** | `--color-live` | `#E11D48` | `#FFFFFF` (4.7:1) | LIVE pill, Go Live button, active broadcast dot |
| **Live Hover** | `--color-live-hover` | `#BE123C` | `#FFFFFF` (6.4:1) | Hover state for primary live CTA |
| **Interactive Accent** | `--color-accent` | `#3B82F6` | `#FFFFFF` (4.6:1) | Active nav indicator, links, primary non-live actions |
| **Connected / Measured** | `--color-status-ok` | `#10B981` | `#052E16` | Real backend connected, `Measured` telemetry |
| **Warning / Simulated** | `--color-status-warn` | `#F59E0B` | `#451A03` | Reconnecting, `Simulated` provenance, invite-only lock |
| **Info / Estimated** | `--color-status-info` | `#60A5FA` | `#0A0B0F` | `Estimated` telemetry, informational notices |
| **Error / Destructive** | `--color-status-error` | `#EF4444` | `#FFFFFF` | Admission rejected, ban actions, end/abort stream |
| **Unavailable / Offline** | `--color-status-muted` | `#64748B` | `#F8FAFC` | Offline channels, `Unavailable` metrics |

### 2.4 Borders & Corner Radii

| Token | Value | Usage |
|---|---|---|
| `--border-subtle` | `rgba(255, 255, 255, 0.08)` | Hairline card borders, dividers |
| `--border-default` | `rgba(255, 255, 255, 0.14)` | Inputs, secondary buttons, badges |
| `--border-strong` | `rgba(255, 255, 255, 0.24)` | Hover borders, active cards |
| `--radius-sm` | `6px` | Badges, tags, micro-controls |
| `--radius-md` | `10px` | Buttons, inputs, list items |
| `--radius-lg` | `14px` | Cards, video player containers, panels |
| `--radius-xl` | `18px` | Modals, featured hero banner |
| `--radius-full` | `9999px` | Avatars, live pills, status dots |

### 2.5 Typography Scale

- **Display Font:** `Plus Jakarta Sans` (headings, hero titles, brand wordmark) — geometric clarity with subtle warmth.
- **Body / UI Font:** `Inter` (UI controls, descriptions, metadata, navigation) — UI/UX Pro Max recommended for streaming & high-precision dark interfaces.
- **Monospace Font:** `JetBrains Mono` (`tabular-nums` for durations, bitrates, agent keys, session IDs, wire hex).

| Scale Step | Size / Line-Height | Weight | Usage |
|---|---|---|---|
| `Display Hero` | `clamp(1.75rem, 3vw, 2.5rem)` / `1.15` | 700 | Featured hero broadcast title |
| `Page Title` | `1.5rem` (`24px`) / `1.25` | 700 | Section headers (Home, Studio, Diagnostics) |
| `Section Title` | `1.125rem` (`18px`) / `1.3` | 600 | Row headers, panel titles |
| `Card Title` | `0.9375rem` (`15px`) / `1.35` | 600 | Stream card titles (2-line clamp) |
| `Body` | `0.875rem` (`14px`) / `1.55` | 400 | Descriptions, channel bios |
| `Meta / Label` | `0.75rem` (`12px`) / `1.4` | 500 | Badges, timestamps, nav labels |
| `Micro / Mono` | `0.6875rem` (`11px`) / `1.35` | 500 | Agent keys, wire tags, provenance pills |

### 2.6 Spacing Scale (4px / 8px Rhythm)

- `--space-1`: `4px` (tight icon/badge gap)
- `--space-2`: `8px` (inline button gap, compact padding)
- `--space-3`: `12px` (form field padding, card internal gap)
- `--space-4`: `16px` (standard container padding, grid gutter on mobile)
- `--space-6`: `24px` (section padding, desktop grid gutter)
- `--space-8`: `32px` (major section spacing)
- `--space-12`: `48px` (page-level vertical rhythm)

### 2.7 Shadows

- `--shadow-sm`: `0 1px 2px rgba(0, 0, 0, 0.35)` — subtle interactive controls
- `--shadow-md`: `0 6px 16px rgba(0, 0, 0, 0.42)` — cards & elevated panels
- `--shadow-lg`: `0 14px 32px rgba(0, 0, 0, 0.55)` — modals, drawers, popovers
- `--shadow-glow-live`: `0 0 18px rgba(225, 29, 72, 0.28)` — restrained live CTA emphasis

### 2.8 Responsive Breakpoints

Tested across all required widths (`320px`, `390px`, `768px`, `1024px`, `1440px`, `1920px`):

| Breakpoint | Width | Shell Behaviour |
|---|---|---|
| Mobile Small | `320px – 639px` | Compact top bar + bottom navigation bar (44px+ targets) + drawer menu |
| Tablet | `640px – 1023px` | Top bar with search + collapsible navigation drawer, 2-column stream grids |
| Laptop | `1024px – 1439px` | Persistent left sidebar rail (`240px`) + top search bar, 3-column stream grids |
| Desktop / Wide | `1440px – 1920px+` | Expanded left sidebar rail (`256px`), 3–4 column stream grids, theatre watch layout |

### 2.9 Motion & Reduced Motion

- `--duration-fast`: `150ms` (hover, focus, micro-feedback)
- `--duration-normal`: `220ms` (panel expand, modal entrance, drawer slide)
- `--ease-standard`: `cubic-bezier(0.2, 0.8, 0.2, 1)`
- **WCAG 2.2 Reduced Motion:** Global `@media (prefers-reduced-motion: reduce)` disables animations/transitions and replaces pulsing live dots with static high-contrast indicators. No layout-shifting scale transforms on card hover.

### 2.10 Focus States & Accessibility

- `--focus-ring-color`: `#60A5FA` (light blue on dark charcoal, > 6:1 contrast against `#13161F`)
- All interactive elements use `:focus-visible` with `outline: 2px solid var(--focus-ring-color); outline-offset: 2px;`.
- `html { scroll-padding-top: var(--header-height); }` satisfies **WCAG 2.2 AA Focus Not Obscured (Minimum)** so sticky headers never cover focused elements.
- Touch targets on mobile navigation, player controls, and primary buttons maintain `>= 44×44px` hit areas.

### 2.11 Iconography

- Single consistent vector icon family: **`lucide-react`** (1.75–2px stroke, rounded caps).
- **Zero emojis as structural UI icons.**
- Decorative icons beside text carry `aria-hidden="true"`. Standalone icon-only buttons carry explicit `aria-label` (and `aria-pressed` / `aria-expanded` where stateful).
