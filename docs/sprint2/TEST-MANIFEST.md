# Sprint 2 Test Manifest

- **Baseline Commit:** `265fa5223917d066695841134c4188fccb87a0f4`
- **Tested Integration Candidate:** `b32af3c0c6055a4252d4e18246fc4dae5b0a61c5`

## 1. Mandatory Automated Suites

1. **Rust workspace non-E2E (26 crates; 688 baseline -> 764 integrated tests):**
   ```bash
   CARGO_TARGET_DIR=<target-dir> CARGO_BUILD_JOBS=4 cargo test --workspace --exclude holochain-moq-e2e --locked
   ```
2. **Rust real-conductor Holochain E2E (`holochain-moq-e2e`, 11 binaries; 61 baseline -> 62 integrated tests):**
   ```bash
   unset CARGO_TARGET_DIR
   TMPDIR=<persistent-tmp-dir> CARGO_BUILD_JOBS=4 cargo test --target-dir <target-dir> --locked -p holochain-moq-e2e -- --test-threads=1
   ```
3. **Built-in static JS tests (4 files; 100 baseline -> 101 integrated tests):**
   ```bash
   node --test crates/app-web/src/static/*.test.js
   ```
4. **React/TS frontend (61 baseline -> 63 integrated tests + typecheck + production build):**
   ```bash
   npm --prefix frontend ci
   npm --prefix frontend run typecheck
   npm --prefix frontend test
   npm --prefix frontend run build
   ```
5. **Release binary build:**
   ```bash
   CARGO_TARGET_DIR=<target-dir> CARGO_BUILD_JOBS=4 cargo build --release --locked -p holochain-moq-app-web
   ```
6. **DNA & hApp checksum preservation (must match baseline byte-for-byte):**
   - `dna/workdir/moq_directory.dna`: `531b5aa2ccdbaea64d384616e56fd37f3701fed0a0a4d70942d7730b07ac8f71`
   - `dna/workdir/moq_directory.happ`: `b0def8ef1f143d437d482fce97b14bd57148565a46bd9b900fb6bb229ba99197`
   - `dnas/moq_social/workdir/moq_social.dna`: `7231164e2d7ba64e2284ae6a91b9fc7601bb6fcfd25c5efa409ade216cad728d`

## 2. Mandatory Platform-Specific Checks

1. **Linux PipeWire / GStreamer negotiation:** `dbus-run-session -- bash scripts/live-qa/wayland-pipewire-negotiation.sh` — **PASSED (6/6 checks)** on Ubuntu Wayland host.
2. **Playwright two-conductor browser QA (`scripts/live-qa/run.mjs`):** Not installed in headless worktree; tracked as platform-specific gap pending physical browser QA.
3. **Native Windows compilation & execution:** Reserved for native Windows QA host (Stage 4).
4. **Remote CI:** No `.github/workflows/` configured in repository.

## 3. Hardware-Gated & Physical Acceptance (Outstanding Until Physically Executed)

- **5 `#[ignore]` hardware-gated Rust tests** (`camera-v4l`, `mic-alsa`, `av-subscribe`) — remain ignored/outstanding until executed with physical capture hardware.
- **15-item Physical Acceptance Matrix** (Ubuntu GNOME Wayland + Native Windows LAN, including 2-hour continuous broadcast and coordinator-only upgrade/rollback) — see `docs/sprint2/PHYSICAL-QA-RUNBOOK.md`.

## 4. Exploratory / Informational

- 1080p60 High Performance profile
- `av1_cpu_bench` encoder profiling
- Initial Tailscale qualification
