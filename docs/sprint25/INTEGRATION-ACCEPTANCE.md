# Sprint 2.5 Integration Acceptance & Classified Test Inventory

Every test result uses the strict taxonomy: `PASS`, `FAIL`, `PASS ON RERUN`, `SKIPPED`, `NOT RUN`, `BLOCKED`, `DEFERRED`, `HARDWARE REQUIRED`.

## 1. Deliverable A — Alpha 2 Convergence (`integration/sprint25-alpha2-convergence`, `674cc8f`)

| Suite / Verification | Command | Classification | Counts / Evidence |
| --- | --- | --- | --- |
| DNA & hApp integrity | `REQUIRE_HC=1 ./scripts/ci/verify-dna-artifacts.sh` | **PASS** | 3/3 SHA-256 + both `DnaHash` exact match |
| Supply-chain pins | `./scripts/ci/verify-supply-chain-pins.sh` | **PASS** | `moq-transport 0.16.2` pinned, zero `[patch.crates-io]` |
| GitHub Actions policy & YAML | `python3 scripts/ci/validate-workflows.py` | **PASS** | 4/4 workflows validated |
| Built-in static JS | `node --test crates/app-web/src/static/*.test.js` | **PASS** | 101/101 PASS |
| React TypeScript check | `cd frontend && npm run typecheck` | **PASS** | 0 errors |
| React frontend tests | `cd frontend && npm test` | **PASS** | 78/78 PASS (12 suites, unique test inventory) |
| Vite production build | `cd frontend && npm run build` | **PASS** | Built in 466 ms |
| Responsive browser QA (Chromium) | Headless `chrome-headless-shell` on port `14420` (`320–1920px`, Sim + Real) | **PASS** | 0 horizontal overflows, 0 uncaught errors, 0 sim identity leaks |
| Rust locked workspace check | `cargo check --locked --workspace` | **PASS** | 26 crates compiled cleanly |
| `holochain-moq-realtime` full suite | `cargo test --locked -p holochain-moq-realtime` | **PASS** | 87/87 PASS (+ 5/5 slow-subscriber repeats on `f72507b`: `max_gap=252`, `max_age_ms=502–503 ms`) |
| `holochain-moq-app-web` suite | `cargo test --locked -p holochain-moq-app-web` | **PASS** (142) + **PASS ON RERUN** (3) | 3 tests returned HTTP 400 under parallel run, then 3/3 passed serially (`--test-threads=1`) in 11.02 s; initial failure honestly retained (`crates/app-web/` untouched in Alpha 2) |
| Serial `holochain-moq-e2e` (incl. `social_dna_persists_across_conductor_restart`) | `cargo test --locked -p holochain-moq-e2e -- --test-threads=1` | **DEFERRED** | Deferred locally to protect active Physical QA & 100%-full host swap; Sprint 2 baseline `b32af3c0` reused with `social_dna_persists_across_conductor_restart` classified `PASS ON RERUN` |
| Native Windows MSVC CI | `.github/workflows/ci-windows.yml` on `windows-2022` | **DEFERRED** | Workflow authored & linted; requires GitHub Actions Windows runner |
| Live Browser QA CI (Chromium & Firefox) | `.github/workflows/ci-browser-live-qa.yml` | **DEFERRED** | Workflow authored & linted; requires GitHub Actions / non-QA host |
| 5 `#[ignore]` hardware tests + 15 Physical QA scenarios | Ubuntu <-> Windows LAN physical QA | **HARDWARE REQUIRED** | Independent human execution in progress |

## 2. Deliverable B — Browser Audio Foundation (`integration/sprint3-browser-audio-foundation`, `d1fe2d8`)

| Suite / Verification | Command | Classification | Counts / Evidence |
| --- | --- | --- | --- |
| DNA, Supply-Chain, Workflows | `verify-dna-artifacts.sh`, `verify-supply-chain-pins.sh`, `validate-workflows.py` | **PASS** | 100% unchanged protected integrity |
| Built-in static JS | `node --test crates/app-web/src/static/*.test.js` | **PASS** | 101/101 PASS |
| React TypeScript + Vite build | `npm run typecheck && npm run build` | **PASS** | 0 errors; built in 301 ms |
| React frontend + Audio/Sync suite | `cd frontend && npm test` | **PASS** | 105/105 PASS (19 suites: 78 Alpha 2 + 27 Browser Audio/Sync, incl. all 8 shared binary vectors) |
| Rust locked workspace check | `cargo check --locked --workspace` | **PASS** | Clean locked check |
| Rust Browser Audio Bridge suite | `cargo test --locked -p holochain-moq-app-web --bin holochain-moq-app-web -- --test-threads=1 tests_audio_bridge audio_wire audio_queue audio_ws` | **PASS** | 22/22 PASS (incl. all 8 shared Rust/TS binary vectors) |
| Native `holochain-moq-audio-transport` | `cargo test --locked -p holochain-moq-audio-transport` | **PASS** | 24/24 PASS (14 lib + 10 integration) |
| Live 2-conductor Chromium/Firefox A/V QA | End-to-end live Opus + AV1 playback in Chromium & Firefox | **DEFERRED** | Deferred from local QA host; protocol/unit/simulated-clock verified |
| Physical audible output & lip-sync QA | Real speakers/headphones + simultaneous A/V marker capture | **HARDWARE REQUIRED** | Cannot be claimed from protocol tests alone |

## 3. DNA & Compatibility Evidence

| Artifact | Verified SHA-256 | Verified `DnaHash` |
| --- | --- | --- |
| `dna/workdir/moq_directory.dna` | `531b5aa2ccdbaea64d384616e56fd37f3701fed0a0a4d70942d7730b07ac8f71` | `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY` |
| `dna/workdir/moq_directory.happ` | `b0def8ef1f143d437d482fce97b14bd57148565a46bd9b900fb6bb229ba99197` | Unchanged |
| `dnas/moq_social/workdir/moq_social.dna` | `7231164e2d7ba64e2284ae6a91b9fc7601bb6fcfd25c5efa409ade216cad728d` | `uhC0kvGzdqQD0-sn5KkbXuUa38ZQ7FxnHEgvLzts9xM98AlW9V4YQ` |
