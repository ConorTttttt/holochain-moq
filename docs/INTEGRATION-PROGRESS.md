# Holochain MoQ — AI Studio Integration Progress Report (Rounds 1 & 2)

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
  - *(next commit)* — Round 3 Tasks 3–6: fixed WebSocket subprotocol in `RealBackendPanel.tsx` (`moq-watch.v1`, `moq-watch-token.<token>`), fixed `?backend=real` preservation across browser refresh in `App.tsx`, completed live two-conductor + Chromium AV1 playback QA, and added `docs/BROWSER-AUDIO-PLAN.md`, `docs/SLOW-SUBSCRIBER-ANALYSIS.md`, and `docs/PHASE7-REALTIME-SOCIAL-SPEC.md`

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
- **Real-backend frontend isolation:** `frontend/src/components/RealBackendPanel.tsx` and `frontend/src/api/*` have zero imports from `frontend/src/engine/` (simulation). Watch ownership tokens (`watch_token`) are kept in memory only, sent as `Authorization: Bearer` on `GET /api/state` and `POST /api/watch/{watch_id}/stop` and as WebSocket subprotocol `holochain-moq-watch.<token>`, and excluded from diagnostic exports.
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
