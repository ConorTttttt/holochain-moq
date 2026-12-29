# Sprint 2.5 Security Review

Independent security verification performed by Agent 1 across Gate A (`64508d71`), Gate C (`674cc8f`), and Gate D (`d1fe2d8`).

## Verified Security Invariants

1. **DNA & Dependency Integrity:** Zero modifications to `dna/`, `dnas/`, `Cargo.toml`, or `Cargo.lock` across both Deliverable A and Deliverable B. `moq-transport` remains pinned to `=0.16.2` from `crates.io-index` with zero `[patch.crates-io]`.
2. **Watch Ownership & Pre-Upgrade Auth:**
   - Video WebSocket (`GET /api/watch/video`) and Audio WebSocket (`GET /api/watch/audio`) both enforce loopback/same-origin `guard` and pre-upgrade `Sec-WebSocket-Protocol: moq-watch.v1, moq-watch-token.<64-hex>` with constant-time SHA-256 comparison, negotiating only `moq-watch.v1`.
   - Audio WebSocket uses read-only `WatchRegistry::verify_owner` and **never** refreshes `last_owner_contact`, ensuring an open audio socket cannot prevent abandoned-watch cleanup.
   - Unauthorized callers receive HTTP `401`/`403` and zero protected media objects.
3. **Admission & Revocation:** Bounded-staleness transport convergence (`fix/sprint25-bounded-staleness-integration`) preserves `End::Refused` as non-retryable and adds explicit slow-subscriber revocation-on-reconnect regression coverage.
4. **Real-Backend Isolation:** Zero simulation `engine` imports in `RealBackendPanel.tsx`, `components/ui/*`, `frontend/src/audio/*`, or `WatchAudioControls.tsx`. Disconnected and unavailable states remain explicit.
5. **Browser Security Policies:** Neither `app-web` nor `vite.config.ts` weakens browser security headers (no global COOP/COEP change); browser audio uses credit-bounded `MessagePort` `AudioWorklet` transport.
6. **Diagnostic Redaction & Truthful Telemetry:** `telemetry.rs` enforces `av_skew_ms = None` whenever `sync_mode != "audio_master"`, caps strings, and excludes watch tokens/URLs/local paths.
7. **CI Supply-Chain & Least Privilege:** All 4 GitHub Actions workflows enforce `permissions: { contents: read }`, 40-char SHA-pinned third-party actions, locked installs (`--locked` / `npm ci`), explicit timeouts, concurrency cancellation, no `pull_request_target`, no privileged secrets on untrusted PRs, no self-hosted runners, and no production deployment automation.

## Open Security / Verification Items (Non-Blocking for Draft PR Review)

- Execute `ci-windows.yml`, `ci-holochain-e2e.yml`, and `ci-browser-live-qa.yml` on GitHub Actions runners after PR publication.
- Complete live two-conductor Chromium/Firefox A/V QA and physical LAN admission/audio QA before approving Deliverable B for merge into Alpha 2.
