# Holochain MoQ integration progress

## P0 automatic publisher finalisation

On 5 December 2026, the physical GNOME Wayland publisher and native Windows subscriber ran candidate `8b4e095a690a2bc5b8f442e9b4d977da00aa56ac`. Closing the window in **Wayland Window QA** terminated operation `S0003-2eaa` for session `091e2121-17b2-472b-a5f5-73c76b065074`. GStreamer exited, UDP 4443 was released and local session discovery was empty. At 114,638 ms into `share.failed`, the API still advertised `sharing / live` with `finished: true`, 5,422 published objects, zero viewers and no last error. A previous capture termination also made the next start return HTTP 409 until an explicit Stop.

The publisher task already announced the durable end and drained the MoQ publication. It then sent the terminal result to `App::finish_share`, the only method that cleared the active publisher and returned to Ready. App-web called it during Stop and shutdown. The bundled UI attempted Stop after observing `finished` in a poll. The React UI polled state without making that call. Without an attending bundled UI, the result could remain unconsumed indefinitely.

The automated reproducer at `a19bdad80d51576d9f1cf495439dffcf4661df93` injects a failing capture source into the normal app-web start path. The publisher reported a terminal outcome without a state request, then the test failed with “media completed but the app stayed in Sharing.”

On the repair, the publisher task closes a completion channel after its directory update and media drain. App-web wakes and takes the application lock. Only the matching publisher operation can complete the existing App transition and release the picker and publisher reservation. Stop and shutdown use the same transition. The stop request can identify the displayed session, so a delayed request leaves a later session running. Capture, encoder and media publication failures remain visible across state reads until a new operation is accepted. The durable Ended update is attempted before draining. A three-second directory deadline keeps a stalled conductor from holding publisher resources indefinitely. Session expiry remains the fallback if the Ended update fails. [Physical acceptance procedure](WAYLAND-SCREEN-CAPTURE.md#automatic-publisher-finalisation)

## P0 watch ownership and subscriber reconnection

The physical Wayland run on candidate `fde3f925e4b186767e2932a715bc9c51e65df6a5` recorded these events for viewer operation `W0008-4c65`.

| Lifecycle event | Elapsed |
| --- | ---: |
| `watch.connect_started` | 43 ms |
| `watch.admission_check` | 43 ms |
| `watch.admission_ok` | 75 ms |
| `watch.connected` | 170 ms |
| `watch.live` | 197 ms |
| `ws.first_frame` | 214 ms |
| `ws.closed` (`client_closed`) | 35,997 ms |
| `watch.abandoned` | 69,181 ms |
| `watch.leave_requested` | 69,182 ms |
| `watch.ended` | 69,183 ms |

The watchdog recorded `no owner contact for 34159ms (limit 30000ms), video sockets open: 0, watch state: Some(Connected)` while the failure snapshot recorded `last_page_contact_age_ms=947`. The initial connection and first-frame timings are the physical performance baseline for the retest.

The candidate minted a per-watch ID and bearer on `POST /api/watch`. Both browser implementations held the bearer in page memory, which a full refresh discarded. Subsequent anonymous state or session polling updated the page-contact clock. Only a valid bearer on the state request or video handshake renewed the owner clock. The static UI could try to open video without credentials and fail HTTP 401. The React UI skipped opening video when its token was absent. The trace itself contains the old socket closure and watchdog decision. The account of what the refreshed document did follows from the candidate code.

The repair stores the grant in the owning tab’s session storage before starting video. A reload restores the grant and uses the authenticated state response to validate it against the current watch ID. Leave or a server snapshot showing the grant no longer owns the watch clears it. The video handshake still requires the active bearer and selects `moq-watch.v1`. The next authenticated socket takes over the consumer generation, cancelling any previous sender. A detached queue discards incoming media after its initial startup buffer. The replacement starts at the live edge and waits for a random-access frame, with the current epoch sent first when needed. The watchdog still cleans up after genuine browser loss. [Chrome and Firefox physical verification](LIVE-QA.md#physical-wayland-watch-refresh)

Headless tests with 320×180 synthetic AV1 passed same-watch refresh in Chrome 153.0.8010.52 in 0.74 s and Firefox 159.0 in 1.13 s, measured through three fresh canvas paints and the final state check. Each refreshed document opened one authenticated socket and received a keyframe as its first media message. An independent tab could neither attach video nor leave the watch, and the owning tab continued to play. The 1280×720 physical Wayland timing comparison is pending.

## Round 5 physical QA candidate

- App-web has separate UDP bind and advertised media addresses. The HTTP listener and admin connection require loopback. A live regression exercised a wildcard UDP bind, the advertised endpoint, a pinned TLS connection and one AV1 keyframe through the browser WebSocket. The existing private-session checks covered authorised playback, refusal before media and renewed admission after reconnect.
- The broader app-web run passed 105 checks with six soaks excluded and two failures. A publisher-stop test timed out waiting for a keyframe and passed in isolation. A watch resource-count test also failed in an initial isolated run, then passed three isolated candidate repeats and three baseline repeats.
- The documented provisioning commands brought up two disposable Holochain 0.7.0 conductors on Ubuntu 26.04.1. Each attached both roles, reported Ready with a distinct agent key, and reported the original directory DNA hash and the expected social DNA hash. Sweettest packs its rebuilt directory fixture into a temporary directory so release and migration checks continue to read the committed bundle.
- Vite typecheck, all 59 frontend tests including the HTTP/WebSocket origin guard, the production build, all 26 media/control boundary checks and all 11 directory Sweettests passed. Five social cases passed together, including existing-install and dual-role coverage. The restart case first failed before Iroh had a relay URL, then passed independently after the fixture waited for the restarted agent's fresh peer advertisement and a completed gossip round. It verified the original profile, category, moderator and follower records after restart.
- On Ubuntu 26.04.1, Chrome for Testing 158.0.8127.18 and Playwright Firefox 159.0 painted 320×180 AV1 and passed active refresh and automatic video WebSocket recovery with the same watch ID. The replacement sockets received five and four media messages respectively, including one keyframe each. Firefox passed the full compact suite, including profile propagation before stream discovery. Chromium's initial profile read timed out. Its session discovery, admission and stop checks passed.
- Chromium also painted 1280×720 AV1 on the initial standard-source watch. The replacement socket received one delta and zero keyframes within the recovery window. Refresh decode and the simultaneous-subscriber check also timed out. Standard-source qualification remains open.
- The app-web Windows GNU cross-build linked an x64 Windows executable after building the signed libsodium source for the installed MinGW runtime. The native MSVC setup, WSL2, public bootstrap/relay and physical capture still need evidence from the two-computer run.
- The QA candidate keeps the locked registry transport versions. The late-subgroup cancellation under loss and pacing remains a release gate pending review and qualification of a fix. The static frontend stays available for release and rollback. [Acceptance gates](INTEGRATION-ACCEPTANCE.md)

[Physical acceptance and Linux setup](CROSS-PLATFORM-QA.md) · [Native Windows and WSL2 setup](WINDOWS-VIEWER-SETUP.md)

## Round 4 follow-up — 3 December 2026

- A replacement React video WebSocket reuses the current in-memory watch grant and negotiates the same watch subprotocols. It resets the decoder and waits for a keyframe. Retries are bounded, cancel on teardown and stop on ended, unavailable and superseded watches. The recovery assertion compares the backend watch IDs and requires at least three new decoded frames. The HTML entry point also declares an empty favicon so browsers skip the failing default request.
- Firefox 159.0 passed the complete compact-profile live suite, including same-watch recovery, fresh frames, active refresh and a clean console. Chrome for Testing 158.0.8127.18 passed the compact-profile same-watch recovery check on the isolated redesigned snapshot based on `45862e6e23d8919907efc93b0bdab779bada993d`. The active UI branch and its presentation files stayed with the UI owner. The [handoff on draft PR #3](https://github.com/ConorTttttt/holochain-moq/pull/3#issuecomment-7386628954) links the integration patch.
- An earlier 1280×720 Chromium run reopened the media socket within the deadline, then received only two delta frames and zero keyframes within the 15-second playback budget. Compact QA uses the same AV1 and authenticated watch path at lower encoder load and asserts the canvas resolution. The app's standard synthetic and screen settings are preserved. The standard profile remains selectable in the runner.
- Integration frontend typecheck, 59 tests and Vite build passed. The isolated UI snapshot with the recovery patch passed typecheck, 71 tests and Vite build. The rebuilt app-web binary passed all seven private-session tests, including renewed admission after native reconnect.
- The unchanged sustained-slow fanout assertion passed 15/15 repeat runs of the refined [transport branch](https://github.com/ConorTttttt/holochain-moq/tree/fix/realtime-bounded-staleness), including six under two-CPU contention. The largest sampled frame age was 511 ms and the largest sequence gap was 254 against the existing bound of 356. Publisher task budgets and impaired-network coverage remain open.
- The compact Chromium UI run recorded timeouts in initial session discovery and simultaneous subscriber setup before the browser recovered successfully. Conductor logs in failed runs include iroh connection timeouts and SQLite lock errors. Test evidence includes browser and service logs, profile, dimensions and per-socket media counters. Compact Firefox evidence is in `/tmp/moq-evidence-wnddd3`. The compact Chromium UI recovery run is in `/tmp/moq-evidence-BTC9DI`. The first Chromium UI recovery run is in `/tmp/moq-evidence-ZceQcQ` and the standard-source recovery latency failure is in `/tmp/moq-evidence-RZopjm`. Physical capture and the static frontend cutover remain outside this verification.

The next QA run explicitly verified cross-conductor profile propagation before starting media and preserved a separate session discovery assertion. This ordering passed the full compact suite in both Firefox 159.0 on integration and Chrome for Testing 158.0.8127.18 on the patched UI snapshot. Both runs passed same-watch reconnect, refresh, admission, fanout, removal and browser console checks. Evidence is in `/tmp/moq-evidence-xSh1d1` and `/tmp/moq-evidence-daCKuc`. The runner distinguishes empty directory reads, HTTP failures and request deadlines when discovery fails. Earlier cold-start timeouts remain recorded above.

A later transport experiment added 10 ms downstream delay, 4 Mbit/s pacing and 1% loss to the slow viewer only. The locked MoQ dependency failed four of four repeats. An isolated cancellation patch passed four of four impaired repeats and all 13 normal fanout cases without weakening assertions. The transport report contains the reproducer, measurements and a reviewable patch. The release dependency pin remains in place pending backport review. [Transport report](https://github.com/ConorTttttt/holochain-moq/blob/fix/realtime-bounded-staleness/docs/SLOW-SUBSCRIBER-ANALYSIS.md)

## Round 4 — 3 December 2026

[Draft integration PR #2](https://github.com/ConorTttttt/holochain-moq/pull/2) · [Draft UI PR #3](https://github.com/ConorTttttt/holochain-moq/pull/3)

The runner in [Live QA](LIVE-QA.md) starts disposable conductors and a local bootstrap/relay. The browser exercises actual AV1 carried from a synthetic publisher over QUIC/MoQ and the authenticated WebSocket. Physical screen and camera capture were outside these runs. The integration changes preserve the original static frontend and directory DNA. The [release acceptance criteria](INTEGRATION-ACCEPTANCE.md) remain open.

| Check | Round 4 evidence |
|---|---|
| Chromium playback | **Passed**, Chrome for Testing 158.0.8127.18 on Linux. Playwright counted real `VideoFrame` paints in integration and in the redesigned UI at `cb85eb42f6d3964f494bd084c590248527938886`. |
| Browser refresh | **Passed** in Chrome in integration and both tested UI snapshots, and in Firefox in integration. Playback resumed after reopening Browse and starting a fresh watch. The URL retained real mode. This flow waits for the abandoned watch to release. |
| Public admission | **Passed**. A remote viewer received keyframes and media from a public share. |
| Invite-only admission | **Passed** for an explicitly permitted remote Holochain identity. The live socket received AV1 keyframes and media. |
| Unauthorised viewer | **Passed** the two-conductor typed refusal and zero received media assertions. Native app-web also asserted refusal before any media on real QUIC with an in-memory directory. Earlier combined refusal/cleanup checks timed out after a captured `watch.unauthorized` event and completed scoped stop. The runner reports private session removal separately. |
| Watch token ownership and isolation | **Passed**. The two live watches received distinct grants, state omitted tokens, cross-grant stop and upgrade were denied, and the second subscriber continued receiving after the first stopped. |
| Multiple independent subscribers | **Passed**. Both viewer processes received live media independently using conductor B's agent. |
| Broadcast stop and session removal | **Passed** for a public share in the integration live run. Other runs had DHT query timeouts and could not reassert removal. |
| Connection interruption and recovery | Native app-web QUIC reconnect and renewed private admission **passed**. Automatic browser WebSocket recovery **failed** in Chrome and Firefox. No replacement media socket appeared within 12 seconds. |
| Social service unavailable | **Passed**. The missing social role returned 503 and the same app-web instance could read the media directory. |
| Social discovery and follow | **Passed** in a fresh integration run. Profile discovery and some live session lookups timed out in other runs. |
| Browser console | Chrome recorded one `/favicon.ico` 404 per tested app, with no uncaught JavaScript exceptions in the completed browser checks. The console gate marked those Chromium runs failed. The Firefox playback run logged zero console errors or uncaught exceptions. |
| Firefox | **Passed initial live AV1 playback** on patched Playwright Firefox 159.0 for Linux. Independent capability checks accepted the AV1 preset and Opus configuration. Browser audio playback was outside this release. Early directory polling and two concurrent viewers timed out in this run, then Firefox decoded when the directory converged. A follow-up run with the corrected navigation passed refresh and newly decoded frames. The system Firefox Snap launcher was unable to start in this environment. |

The reconciled UI preserves the video subprotocols `moq-watch.v1` and `moq-watch-token.<token>`, real-mode query preservation and the Vite proxy guard regressions. The later UI snapshot `121ae771ad2900fefce38483f632b4f4836ba5cb` also passed typecheck, 59 frontend tests and the Vite build. The redesigned viewer also passed live AV1 playback, refresh and public share removal at this later snapshot. Its earlier DHT discovery and simultaneous-viewer assertions timed out. See the [coordination handoff on PR #3](https://github.com/ConorTttttt/holochain-moq/pull/3#issuecomment-7386008639).

The native app-web private-session suite passed 7/7 tests including authorised and refused viewers, refusal before media, and renewed proof after reconnect. The existing-install test passed again on a disposable conductor and preserved the directory CellId, agent and data. The DNA hash and production social bundle hygiene test passed, as did all 26 control/media-plane boundary assertions. The integration frontend passed typecheck, 47/47 tests and build. The static browser test command reported 98/98 assertions passed. Directory DNA and hApp SHA-256 match the baseline below.

[Browser audio specification](BROWSER-AUDIO-PLAN.md) covers raw native Opus compatibility and the required future implementation and tests. The [independent transport branch](https://github.com/ConorTttttt/holochain-moq/tree/fix/realtime-bounded-staleness) contains the measurements and correction. Sequential realtime and native audio tests passed, but concurrent and traced repeats still failed the existing slow overflow-count assertion. The sequence gap was within the original bound in those candidate repeats. The refined candidate also passed the original targeted fanout assertion and all nine AV1 transport and recovery tests. Stress acceptance remains open.

The runner writes version and capability data, assertion results, browser errors and sanitised service logs under the evidence directory printed for each invocation. The integration playback/admission/stop/follow run used `/tmp/moq-evidence-9GmzTw`, the integration refresh run `/tmp/moq-evidence-VPwsZI`, the reconciled UI run `/tmp/moq-evidence-Pp0z95`, the newer UI run `/tmp/moq-evidence-rlAUwF`, and the Firefox refresh run `/tmp/moq-evidence-x8Fly9`. The integration live refusal assertion passed in `/tmp/moq-evidence-8nwQTX`. The stronger Chromium rerun confirmed typed refusal, zero media and both private cleanups in `/tmp/moq-evidence-6pjGZg`. The corrected Firefox run passed the public and invite-only cases, watch isolation, refresh, browser console check and follow discovery. Its automatic WebSocket recovery assertion remained red.

## 1. Repository & Toolchain Baseline

- **Repository:** `https://github.com/ConorTttttt/holochain-moq`
- **Draft PR:** https://github.com/ConorTttttt/holochain-moq/pull/2
- **Integration Branch:** `feat/ai-studio-integration`
- **Worktree:** `/mnt/holochain/moq-ai-studio-integration`
- **Starting / `origin/main` Commit:** `fba4ccf0e11b9840d1f0fa6636d5450fe56fb1e5`
- **Milestone Commits:**
  - `a3286e5` — Phase 3: isolated React frontend import (`frontend/`) with typed real-backend adapter & explicit Simulation/Real Backend mode switcher
  - `e2f8c1a` — Phase 4: standalone `moq_social` DNA (`dnas/moq_social/`), locked `Cargo.lock`, build script, `docs/SOCIAL-DNA.md`, and real-conductor Sweettest + adversarial validation suite
  - `5b09198` — Phases 5 & 6: dual-role HDK bridge (`HolochainSocialDirectory`), `app-web` `/api/social/*` routes, combined hApp manifest (`happ-combined.yaml`), real-backend frontend social + streaming UI, and dual-role real-conductor Sweettest
  - `42cfab1` — Round 2 Task 1: committed `Cargo.lock` dependency update and opened draft PR #2
  - `9dd0e0b` — Round 2 Task 3: existing `moq_directory` installation upgrade compatibility test & migration procedure
  - `ac71f80` — Round 2 Tasks 4–6: selective AI Studio v3 UI integration + independent review fixes (strict runtime validation, honest provenance, safe-field allowlist export, mic async race guard, Vite dev proxy Origin alignment)
  - `ff6b3e6` — Round 2 progress report
  - `cfa25e5` — Round 3 Task 2 (P0 Security): enforced strict loopback `Host` + same-origin `Origin == Host` validation in `frontend/devProxyGuard.ts` + `frontend/vite.config.ts` BEFORE proxy forwarding (HTTP & WebSocket), with live Vite proxy regression tests (`frontend/devProxyGuard.test.ts`) and `docs/DEV-PROXY-SECURITY.md`
  - `8f70135` — Round 3 Tasks 3–6: fixed WebSocket subprotocol in `RealBackendPanel.tsx` (`moq-watch.v1`, `moq-watch-token.<token>`), fixed `?backend=real` preservation across browser refresh in `App.tsx`, completed live two-conductor + Chromium AV1 playback QA, and added `docs/BROWSER-AUDIO-PLAN.md`, `docs/SLOW-SUBSCRIBER-ANALYSIS.md`, and `docs/PHASE7-REALTIME-SOCIAL-SPEC.md`

### Development Toolchain Versions

| Tool | Version |
|---|---|
| `rustc` | `1.99.0 (b940084d7 2026-09-28)` |
| `cargo` | `1.99.0 (5f94df478 2026-08-27)` |
| WASM target | `wasm32-unknown-unknown` (installed) |
| `holochain` | `0.7.0` |
| `hc` (`holochain_cli`) | `0.7.0` |
| `node` | `v22.22.0` |
| `npm` | `10.9.4` |
| `gh` | `2.46.0` |

## 2. DNA Hash & Bundle Checksum Verification

| Artifact | DNA Hash | SHA-256 | Status |
|---|---|---|---|
| `dna/workdir/moq_directory.dna` (baseline) | `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY` | `531b5aa2ccdbaea64d384616e56fd37f3701fed0a0a4d70942d7730b07ac8f71` | **Preserved unchanged** |
| `dna/workdir/moq_directory.happ` (baseline) | *(bundles `moq_directory.dna`)* | `b0def8ef1f143d437d482fce97b14bd57148565a46bd9b900fb6bb229ba99197` | **Preserved unchanged** |
| `dnas/moq_social/workdir/moq_social.dna` (new) | `uhC0kvGzdqQD0-sn5KkbXuUa38ZQ7FxnHEgvLzts9xM98AlW9V4YQ` | `7231164e2d7ba64e2284ae6a91b9fc7601bb6fcfd25c5efa409ade216cad728d` | **Built & verified** |

## 3. Round 2 Integration Audit (Task 2)

- **Production `moq_social` bundle hygiene:** Verified by `directory_dna_hash_is_preserved_and_production_social_bundle_is_clean` (`moq_social_integrity` + `moq_social_coordinator` only; `adversarial_coordinator` excluded). Zero occurrences of `recv_remote_signal`, `send_remote_signal`, `create_cap_grant`, or `Unrestricted` in `dnas/moq_social/coordinator/`.
- **Social API route security (`crates/app-web/src/routes/social.rs`):** Protected by `guard.rs` (`Host` loopback check + `Origin == Host` check across `GET`, `POST`, `DELETE`, WS). Write routes never trust caller-supplied agent identities; all writes execute as the conductor's authenticated local agent. Returns HTTP `503` when `moq_social` is not connected.
- **Per-cell signing credentials (`crates/hdk-bridge/src/social.rs`):** `HolochainPeerDirectory` and `HolochainSocialDirectory` each call `authorize_signing_credentials` explicitly for their own `CellId`.
- **Real-backend frontend isolation:** `frontend/src/components/RealBackendPanel.tsx` and `frontend/src/api/*` have zero imports from `frontend/src/engine/` (simulation). Watch ownership tokens (`watch_token`) are kept in memory only, sent as `Authorization: Bearer` on `GET /api/state` and `POST /api/watch/{watch_id}/stop` and as WebSocket subprotocol `moq-watch-token.<token>` alongside `moq-watch.v1` after the Round 3 correction, and excluded from diagnostic exports.
- **Native media vs. React UI distinction:** Native Rust crates support AV1 video + Opus audio over MoQ/QUIC, V4L2 camera, ALSA mic, and Linux screen capture. The browser WebSocket bridge (`/api/watch/video`) currently carries AV1 video frames decoded via browser WebCodecs `VideoDecoder`; browser Opus audio playback and browser-to-Rust publish ingestion are not yet wired (browser mic metering in Simulation Mode is explicitly browser-local `AnalyserNode` input metering, not Opus delivery).

## 4. Existing Installation Migration Compatibility (Task 3)

Verified on a real disposable conductor in `social_dna::existing_directory_install_adds_social_app_preserving_identity_and_data`:
1. Installed `moq_directory.dna` alone (`uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY`) and published a `PeerEndpoint` to its source chain.
2. Installed `moq_social.dna` side-by-side as app `moq_social` reusing the exact same `AgentPubKey`.
3. Verified original `AgentPubKey`, original `moq_directory` `CellId`, and existing endpoint data remained intact.
4. Published social profile and category to `moq_social`, restarted the conductor (`shutdown()` + `startup()`), and verified both cells, identity, and data persisted.

## 5. Slow-Subscriber Baseline Failure Investigation (Task 8)

- **Test:** `crates/realtime/tests/live_fanout.rs::a_persistently_slow_subscriber_stays_bounded_and_is_never_more_than_a_queue_stale`
- **Observed failure (unchanged baseline `fba4ccf`):**
  - Parallel run: `seq 43` when `427` generated (staleness `384` vs bound `256 + 100 = 356`).
  - Single-threaded run: `seq 593` when `951` generated (staleness `358` vs bound `356`, off by 2 frames).
- **Root-cause finding:** `ObjectQueue` in `crates/realtime/src/subscribe.rs` strictly enforces `SUBSCRIPTION_QUEUE_CAPACITY = 256` and `SUBSCRIPTION_QUEUE_MAX_BYTES = 32 MiB` (non-blocking `push`, drop-oldest), and subscriber isolation held (`fast` subscriber and `src` were unaffected; `slow` stayed monotonic with 0 duplicates). The excess staleness (`2–28` objects over `256 + 100`) comes from in-flight QUIC unidirectional stream and `moq-transport` `SubgroupsReader` buffering at 500 subgroups/sec (`2 ms` interval -> `100` objects is only `200 ms` of loopback QUIC + Tokio scheduling lag). Per Task 8 instructions, test assertions and timeouts were **not** weakened.

## 6. Test Execution Summary (Task 9 Regression)

| Suite | Command | Result |
|---|---|---|
| Frontend TypeScript + unit/integration/proxy-security tests + build | `cd frontend && npm run typecheck && npm test && npm run build` | **0 TS errors, 47/47 passed (incl. live Vite HTTP+WS origin guard tests), Vite build succeeded** |
| Live 2-conductor + 3 `app-web` + Vite proxy + Headless Chromium QA | `run_live_qa.mjs` (disposable `hc sandbox` conductors + Chromium 1254) | **Passed:** social 503 unavailability, cross-conductor profile discovery, cross-conductor follow & verification, real session discovery, real-backend React UI Browse, **real AV1 WebCodecs live `<canvas>` decode in Chromium** (screenshots captured) |
| Existing browser static JS tests | `node --test crates/app-web/src/static/*.test.js` | **98/98 passed** |
| Core Rust crates (`protocol`, `node`, `hdk-bridge`) | `cargo test -p holochain-moq-protocol -p holochain-moq-node -p holochain-moq-hdk-bridge` | **All passed** |
| `app-web` social API routes | `cargo test -p holochain-moq-app-web routes::social::tests` | **2/2 passed** |
| `app` & `app-web` full native suite (baseline) | `cargo test -p holochain-moq-app -p holochain-moq-app-web` | **110/110 passed** in `app-web` |
| Dual-plane boundary tests | `cargo test -p holochain-moq-e2e --test boundaries` | **26/26 passed** |
| `moq_social` Sweettest (all 6 tests) | `cargo test -p holochain-moq-e2e --test social_dna -- --test-threads=1` | **6/6 passed** (baseline hash + bundle hygiene, honest path, 22 adversarial rejections, conductor restart persistence, dual-role HDK bridge, existing-install migration) |
| `moq_directory` Sweettest (baseline) | `cargo test -p holochain-moq-e2e --test dna_sweettest -- --test-threads=1` | **11/11 passed** |

### Not Executed (Requires Live Browser / Hardware)

- Automated Chrome screenshots could not be captured because no Chrome instance with remote debugging (`DevToolsActivePort`) was running in this environment.
- Manual Chrome & Firefox live AV1 playback QA across two conductors / two `app-web` instances.
- Phase 7 authenticated realtime live chat, viewer presence, timeouts, and live ban enforcement (explicitly excluded from Round 2).

## 7. Local Launch & Manual QA Procedure

```bash
# 1. Build standalone social DNA (uses committed dnas/moq_social/Cargo.lock)
./scripts/build-social-dna.sh

# 2. Start a disposable Holochain conductor with combined hApp (dnas/moq_social/workdir/happ-combined.yaml)
#    or existing moq_directory + side-by-side moq_social on admin port 4444.

# 3. Start Rust app-web (fresh combined install):
cargo run -p holochain-moq-app-web -- --admin 127.0.0.1:4444 --app-id holochain_moq --port 4480
#    Or existing moq_directory + side-by-side moq_social:
cargo run -p holochain-moq-app-web -- --admin 127.0.0.1:4444 --app-id moq_directory --social-app-id moq_social --port 4480

# 4. Start React frontend dev server (proxies /api + WS to 127.0.0.1:4480):
cd frontend && npm run dev

# 5. Open in Chrome or Firefox:
#    Real Backend Mode: http://127.0.0.1:3000/?backend=real
#    Simulation Mode:   http://127.0.0.1:3000/?backend=simulation
```
