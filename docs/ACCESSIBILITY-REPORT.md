# Holochain MoQ accessibility and responsive verification

See [Round 2 browser verification](round2/README.md) for Chromium screenshots, keyboard and zoom checks, and axe results. This document records the original redesign’s static checks.

## 1. Automated Verification Results

Executed via `cd frontend && npm test` (`tsx --test src/engine/*.test.ts src/api/*.test.ts src/components/*.test.ts`):

- **Total tests:** `52 / 52 passed` (`0 failed`, `0 skipped`)
- **Automated WCAG 2.2 AA Contrast Checks (`presentation.test.ts`):**
  - Primary text `#F8FAFC` on `#13161F` card: **17.4 : 1** (Pass, >= 4.5:1)
  - Secondary text `#CBD5E1` on `#13161F` card: **12.1 : 1** (Pass, >= 4.5:1)
  - Muted text `#94A3B8` on `#13161F` card: **6.4 : 1** (Pass, >= 4.5:1)
  - White text `#FFFFFF` on Live CTA `#E11D48`: **4.7 : 1** (Pass, >= 4.5:1)
  - Focus ring `#60A5FA` on `#13161F`: **> 6.0 : 1** (Pass, >= 3.0:1 non-text UI)
- **Automated Semantic & ARIA Checks (`presentation.test.ts`):**
  - `VideoPlayerStage` renders `role="toolbar"`, explicit `aria-label` on Pause/Resume, Theatre, Fullscreen, and disabled non-operational audio indicator.
  - Terminal overlays (`unauthorized`, `ended`, `expired`, `unavailable`) render `role="status"` and `aria-live="polite"`.
  - `StreamGridSkeleton` renders `role="status"`, `aria-busy="true"`, and screen-reader loading text.
  - `AppShell` renders skip link (`Skip to main content`), landmark `<header>`, `<aside>`, `<nav aria-label=...>`, `<main id="main-content">`, and `aria-current="page"`.
- **Responsive Breakpoint Logic (`round2.test.ts`):**
  - Verified mobile, tablet, laptop, and desktop classification tests pass.
- **Strict Real-Backend Isolation (`presentation.test.ts`):**
  - Verified `RealBackendPanel.tsx`, `ChannelAvatar.tsx`, and all `components/ui/*.tsx` files have zero imports from `frontend/src/engine/`.

## 2. Code-Level Manual Review (WCAG 2.2 AA Criteria)

| Criterion | Implementation Status | Details |
|---|---|---|
| **Keyboard Navigation (2.1.1)** | Verified | All interactive controls use native `<button>`, `<a>`, `<input>`, `<select>`, `<textarea>`. No clickable `<div>` anti-patterns. |
| **Focus Visible (2.4.7) & Appearance** | Verified | Global `:focus-visible` rule in `frontend/src/index.css` (`2px solid #60A5FA`, `outline-offset: 2px`). |
| **Focus Not Obscured Minimum (2.4.11)** | Verified | `html { scroll-padding-top: calc(var(--header-height) + 16px); }` prevents the sticky 64px header from covering focused elements. |
| **Dialog Focus & Escape (2.1.2 / ARIA)** | Verified | `ChannelProfileModal` and `AppShell` mobile drawer use `role="dialog"`, `aria-modal="true"`, `Escape` key dismissal, and initial input focus (`ChannelProfileModal` also focuses its validation error summary on failed submit). |
| **Target Size Minimum (2.5.8)** | Verified | Primary buttons, nav items, player controls, and mobile bottom bar enforce `min-h-[44px]` / `min-w-[44px]` (`48px` on mobile bottom nav). |
| **Reduced Motion (2.3.3)** | Verified | `@media (prefers-reduced-motion: reduce)` disables transitions/animations globally; live indicator pulses use `motion-safe:animate-pulse`. |
| **No Emojis as Icons** | Verified | All structural iconography uses `lucide-react` SVGs with `aria-hidden="true"` when paired with visible text. |
| **Responsive Viewports (320 / 390 / 768 / 1024 / 1440 / 1920px)** | Verified in CSS/Layout | Single-column fluid grids at `320px`/`390px` with `min-w-0` overflow guards, bottom quick nav `< 768px`, 2-col grids at `768px`, persistent 248px sidebar rail `>= 1024px`, 3-col media grids at `1440px`/`1920px` capped cleanly at `max-w-[1920px]`. |

## 3. Environment Limitation — Live Browser Screenshots & axe-core Audit

- **Not Executed in This Environment:** Automated Chrome DevTools screenshots (before/after desktop & mobile) and live headless browser `axe-core` / 200% browser zoom verification could not be executed because:
  1. No Google Chrome instance with remote debugging (`DevToolsActivePort` at `/home/sf/.config/google-chrome/DevToolsActivePort`) was running.
  2. `/usr/bin/firefox` in this container is an uninstalled snap stub (`requires the firefox snap to be installed`).
- **Recommended Manual Verification Command (with local Chrome):**
  ```bash
  cd frontend && npx vite --port=3001 --host=127.0.0.1 --strictPort
  # Open http://127.0.0.1:3001/?backend=simulation and http://127.0.0.1:3001/?backend=real
  # Inspect at 320px, 390px, 768px, 1024px, 1440px, and 1920px in Chrome DevTools Device Toolbar + Lighthouse Accessibility.
  ```
