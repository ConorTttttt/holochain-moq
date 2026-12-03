# Round 2 reconciliation and browser evidence

The [browser recovery follow-up](recovery/README.md) records verification after integrating authenticated socket recovery. The results below reflect the original Round 2 checkpoint.

The UI branch merged integration commit `8f70135f2534af34295e01cd7ab604fb2bbe4188` in `cb85eb42f6d3964f494bd084c590248527938886`. Git reported one conflict, in `frontend/package.json`. The merged test command includes the engine, API, presentation and proxy suites. `App.tsx` and `RealBackendPanel.tsx` merged automatically and were reviewed for the retained history query string and `moq-watch.v1` / `moq-watch-token` subprotocol. The proxy guard, HTTP and WebSocket regression tests, and token redaction came from the parent.

A second merge, `a10d5a2158cfcac2da9d1d4f75f2a130adda274a`, brought in parent `506c642509cd46363735c0ce2438ee2a377d0c3c`. That revision includes the parent's disposable runner and its optional media port. The UI changes are in `121ae771ad2900fefce38483f632b4f4836ba5cb` `8068c11bcc8811dc5b51ced28a9860f74d19e401` and `6aa191884bcdd26269e28f6e5c4cb57a18b42e91`.

`npm ci`, `npm run typecheck`, `npm test` and `npm run build` passed. The merge baseline passed 55 tests, and the isolation follow-up passed 59, including four cases covering divergent simulated and real identities, missing data, stale profiles and real broadcast status. Vite emitted its chunk size warning for the 630 kB JavaScript bundle.

The browser runner exercises the production API and real transport with separate app-web processes and two real agent IDs in an isolated disposable conductor. Chromium decodes the synthetic AV1 test pattern, which provides deterministic video frames without screen or camera permissions. The zoom script uses the browser's actual tab zoom and checks that the settings layout reflows without overflow.

The disposable-conductor run passed 17 browser and API checks, including the deliberately different simulated and real profiles, real publishing and discovery, invite-only refusal and acceptance, watch ownership, and disconnection. Headless Chromium found no document-level horizontal overflow in the 66 view and width combinations after the reflow fixes. Axe reported zero violations across 22 scans at 390 and 1440 CSS pixels after a focused rescan of the affected views. The report retains the initial contrast, accessible name, description list and scroll-region findings. These automated scans and keyboard, motion and zoom checks cover the tested states only and do not establish WCAG conformance.

- [Browser results and axe findings](browser-results.json)
- [Actual Chromium tab zoom results](zoom-results.json)
- [Mobile live Watch](screenshots/watch-390.png)
- [Desktop live Watch](screenshots/watch-1440.png)
- [Screenshots by view and width](screenshots/)

The [cross-conductor results](cross-conductor-results.json) come from the integration checkout’s runner at `d6291db744606bd8a5d6cac3337d6373d922c840`. It passed local profile publishing, cross-conductor profiles and verified follows, session discovery, watch ownership, simultaneous subscribers, AV1 playback and refresh with fresh decoding. It reported a missing favicon, no automatic recovery after a forced browser WebSocket close, and timeouts in the follow-up shutdown and invite checks.

The screenshot script uses Playwright and axe-core. The prerequisites in [Live browser QA](../LIVE-QA.md) provide Chromium and the Holochain tools. Install `axe-core` and `@holochain/client@0.21.0` into a temporary tools directory. Set `MOQ_INTEGRATION_REPO`, `PLAYWRIGHT_MODULE`, `AXE_PATH`, `QA_BROWSER_BIN` and `HOLOCHAIN_CLIENT_MODULE` to the integration checkout and the installed modules if they differ from the script defaults. Run `node frontend/scripts/round2-browser-qa.mjs` from the UI checkout. The script uses dedicated loopback ports 4280–4282, 4780–4782 and 4801. Use `QA_AUDIT_ONLY=1` with the browser runner to repeat the focused audit of Categories, Diagnostics and Workbench. Use `node frontend/scripts/round2-zoom-qa.mjs` for actual tab zoom on port 4290.

The Chromium matrix used a synthetic video source and actual app-web data. The Moderation images show the durable moderation panel in Studio.

| View | 320 | 390 | 768 | 1024 | 1440 | 1920 |
|---|---|---|---|---|---|---|
| Home and discovery | [320](screenshots/home-320.png) | [390](screenshots/home-390.png) | [768](screenshots/home-768.png) | [1024](screenshots/home-1024.png) | [1440](screenshots/home-1440.png) | [1920](screenshots/home-1920.png) |
| Following | [320](screenshots/following-320.png) | [390](screenshots/following-390.png) | [768](screenshots/following-768.png) | [1024](screenshots/following-1024.png) | [1440](screenshots/following-1440.png) | [1920](screenshots/following-1920.png) |
| Categories | [320](screenshots/categories-320.png) | [390](screenshots/categories-390.png) | [768](screenshots/categories-768.png) | [1024](screenshots/categories-1024.png) | [1440](screenshots/categories-1440.png) | [1920](screenshots/categories-1920.png) |
| Search | [320](screenshots/search-320.png) | [390](screenshots/search-390.png) | [768](screenshots/search-768.png) | [1024](screenshots/search-1024.png) | [1440](screenshots/search-1440.png) | [1920](screenshots/search-1920.png) |
| Live Watch | [320](screenshots/watch-320.png) | [390](screenshots/watch-390.png) | [768](screenshots/watch-768.png) | [1024](screenshots/watch-1024.png) | [1440](screenshots/watch-1440.png) | [1920](screenshots/watch-1920.png) |
| Broadcaster Studio | [320](screenshots/studio-320.png) | [390](screenshots/studio-390.png) | [768](screenshots/studio-768.png) | [1024](screenshots/studio-1024.png) | [1440](screenshots/studio-1440.png) | [1920](screenshots/studio-1920.png) |
| Channel profile | [320](screenshots/profile-320.png) | [390](screenshots/profile-390.png) | [768](screenshots/profile-768.png) | [1024](screenshots/profile-1024.png) | [1440](screenshots/profile-1440.png) | [1920](screenshots/profile-1920.png) |
| Settings | [320](screenshots/settings-320.png) | [390](screenshots/settings-390.png) | [768](screenshots/settings-768.png) | [1024](screenshots/settings-1024.png) | [1440](screenshots/settings-1440.png) | [1920](screenshots/settings-1920.png) |
| Diagnostics | [320](screenshots/diagnostics-320.png) | [390](screenshots/diagnostics-390.png) | [768](screenshots/diagnostics-768.png) | [1024](screenshots/diagnostics-1024.png) | [1440](screenshots/diagnostics-1440.png) | [1920](screenshots/diagnostics-1920.png) |
| Moderation | [320](screenshots/moderation-320.png) | [390](screenshots/moderation-390.png) | [768](screenshots/moderation-768.png) | [1024](screenshots/moderation-1024.png) | [1440](screenshots/moderation-1440.png) | [1920](screenshots/moderation-1920.png) |
| Developer workbench | [320](screenshots/workbench-320.png) | [390](screenshots/workbench-390.png) | [768](screenshots/workbench-768.png) | [1024](screenshots/workbench-1024.png) | [1440](screenshots/workbench-1440.png) | [1920](screenshots/workbench-1920.png) |
