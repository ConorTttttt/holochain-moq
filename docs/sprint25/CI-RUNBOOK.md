# Sprint 2.5 — Continuous Integration & Windows Builds Runbook

This runbook documents the GitHub Actions CI suite, helper verification scripts, security posture, local validation commands, and the explicit boundary between automated CI and physical hardware QA for **Holochain MoQ**.

---

## 1. Workflow Matrix

| Workflow | File | Runner | Triggers | Purpose |
| --- | --- | --- | --- | --- |
| **Fast PR Checks** | `.github/workflows/ci-pr-fast.yml` | `ubuntu-24.04` | `pull_request`, `push` (`main`), `workflow_dispatch` | Workflow policy lint, supply-chain & DNA SHA-256 checks, static JS (101 tests), React/TS frontend (`typecheck`, `tsx --test`, `vite build`), Rust workspace `--locked` check & non-E2E tests, read-only WASM zome check (`dna/`, `dnas/moq_social/`) |
| **Native Windows x64 MSVC** | `.github/workflows/ci-windows.yml` | `windows-2022` | `pull_request` (Rust/frontend/CI paths), `push` (`main`), `workflow_dispatch` | Native MSVC `x86_64-pc-windows-msvc` build of `holochain-moq-app-web` (+ `--release` on `main`/dispatch), Win32 `kernel32.dll` `procstat::` diagnostics tests (`holochain-moq-codec-av1`), `screen-linux` stub/config tests, `app-web` security/config/integration tests, Windows frontend & static JS |
| **Holochain 0.7.3 DNA & E2E** | `.github/workflows/ci-holochain-e2e.yml` | `ubuntu-24.04` | `push` (`main`), `pull_request` (control-plane paths), nightly `schedule`, `workflow_dispatch` | SHA-256-verified `hc` & `holochain` 0.7.3, exact `DnaHash` verification (`REQUIRE_HC=1`), serial (`--test-threads=1`) execution of all 11 E2E binaries, split across two parallel jobs: `dna` (`dna_sweettest` + dedicated `social_dna` step) and `media` (the other 9) |
| **Browser Live QA** | `.github/workflows/ci-browser-live-qa.yml` | `ubuntu-24.04` | `push` (`main`), nightly `schedule`, `workflow_dispatch` | Builds `holochain-moq-app-web` once, then runs `scripts/live-qa/run.mjs` in **two separate independent jobs**: `browser-qa-chromium` (`QA_BROWSER=chromium`) and `browser-qa-firefox` (`QA_BROWSER=firefox`), uploading sanitized evidence |

---

## 2. Security Hardening Invariants

All workflows enforce the following security baseline (verified automatically by `scripts/ci/validate-workflows.py`):

1. **Least-privilege permissions:** Top-level `permissions: { contents: read }` only; no write permissions anywhere.
2. **SHA-pinned third-party actions:** Every `uses:` pins an immutable 40-character commit SHA with an inline version comment (`actions/checkout`, `actions/setup-node`, `actions/cache`, `actions/upload-artifact`, `actions/download-artifact`). Rust toolchains are installed directly via `rustup`.
3. **No privileged untrusted PR execution:** `pull_request_target` is forbidden; zero repository secrets or deployment credentials are used.
4. **Locked dependencies & verified downloads:**
   - All Rust `check`/`build`/`test` commands pass `--locked`.
   - All Node installs use `npm ci`.
   - `hc` and `holochain` 0.7.3 Linux binaries are verified against exact SHA-256 digests before `chmod +x`.
   - `Cargo.toml` is checked for exactly one `[patch.crates-io]` override (`vendor/moq-transport`, compared with the checksummed release plus the reviewed patch) and exact pins (`moq-transport = "=0.16.2"`, `moq-native-ietf = "=0.10.0"`, `web-transport = "=0.10.9"`).
5. **Resource & abuse limits:** Every job defines an explicit `timeout-minutes`; every workflow defines `concurrency:` with `cancel-in-progress: ${{ github.event_name == 'pull_request' }}`.
6. **Sanitized artifacts only:** Browser Live QA uploads an explicit allowlist of redacted evidence files (`results.json`, `browser-version.txt`, `browser-capabilities.json`, `browser-console.json`, `browser-video-recovery.json`, `browser-refresh.json`, `synthetic-profile.txt`, `*.log`) with `retention-days: 14`. Conductor `.hc` state directories, lair keystores, and raw environment dumps are never uploaded.
7. **GitHub-hosted runners only:** No self-hosted runners and no production deployment automation.

---

## 3. Helper Scripts & Local Validation

Run these locally from the repository root before opening a PR:

```bash
# 1. Validate GitHub Actions YAML & security policies
python3 scripts/ci/validate-workflows.py

# 2. Verify supply-chain pins & required lockfiles
./scripts/ci/verify-supply-chain-pins.sh

# 3. Verify immutable DNA/hApp SHA-256 checksums (+ exact DnaHash when hc is on PATH)
./scripts/ci/verify-dna-artifacts.sh
# Require hc to be present:
REQUIRE_HC=1 ./scripts/ci/verify-dna-artifacts.sh
```

### Protected DNA Artifacts Verified by CI

| Artifact | Required SHA-256 | Required `DnaHash` |
| --- | --- | --- |
| `dna/workdir/moq_directory.dna` | `c23afd385f4c63c4cc20189c981b2174401db1c19941fb6de89763cb7762600a` | `uhC0kGcz8Qkz4EG5iWZAHimDo1GBpSZm6F5KTJ2oSPCNkOKPCOKs1` |
| `dna/workdir/moq_directory.happ` | `1782bd1139329509ddd4843cdb72e77168b6eb5aa9d0bf983d936d5d07df294a` | _(bundles `moq_directory.dna`)_ |
| `dnas/moq_social/workdir/moq_social.dna` | `37c881491e281d035d1fc09b0695c6138e385eeddb655d85c2e377f4225c6345` | `uhC0k7qBOUNVxAZkTrj3cdbGIC7jI20WR_RPVgYgbZuyl3G5yVhTE` |

---

## 4. Platform-Specific CI Notes

### Native Windows x64 MSVC (`ci-windows.yml`)
- Uses `windows-2022` with `1.99.0-x86_64-pc-windows-msvc` and `SODIUM_DIST_DIR` preloaded with signed `libsodium-1.0.22-stable-msvc.zip` + `.minisig` + `LATEST.tar.gz` + `.minisig` (matching `docs/WINDOWS-VIEWER-SETUP.md`).
- Directly exercises Win32 `kernel32.dll` process diagnostics in `crates/codec-av1/src/procstat.rs` (`GetCurrentProcess`, `GetProcessTimes`, `K32GetProcessMemoryInfo`, `CreateToolhelp32Snapshot`).
- Linux-only crates (`camera-v4l`, `screen-linux`) target-gate Linux dependencies under `[target.'cfg(target_os = "linux")'.dependencies]`, so `holochain-moq-app-web` compiles cleanly on Windows without GStreamer or V4L2.

### Holochain 0.7.3 E2E (`ci-holochain-e2e.yml`)
- Splits the binaries into a `dna` and a `media` job of about equal length, because the full suite took 40 to 86 minutes in one job depending on the hosted runner's speed. A new test binary must be added to one of the two lists in the workflow.
- Unsets `CARGO_TARGET_DIR` and passes `--target-dir target-e2e` explicitly so nested WASM builds inside `holochain-moq-e2e` never collide with the outer target directory (see `docs/sprint2/DECISIONS.md`).
- Uses a disk-backed `TMPDIR` under `${RUNNER_TEMP}` to prevent tmpfs `SQLITE_IOERR_WRITE` (code 778) failures during conductor restart tests.
- Runs `social_dna` in its own dedicated step without silent retries so any restart/timing regression is immediately visible.

### Browser Live QA (`ci-browser-live-qa.yml`)
- Runs `scripts/live-qa/run.mjs` with two disposable Holochain 0.7.3 conductors, local `kitsune2-bootstrap-srv` `0.5.4`, three loopback `app-web` instances, and the Vite dev proxy.
- **Chromium** and **Firefox** run as separate jobs (`browser-qa-chromium`, `browser-qa-firefox`) so Firefox WebCodecs/WebSocket regressions cannot be hidden behind a passing Chromium run.
- Supports `workflow_dispatch` with `synthetic_profile: compact` (320×180, default) or `standard` (1280×720).

---

## 5. Checks Explicitly Out-of-Scope for Headless CI (`HARDWARE REQUIRED`)

Headless GitHub Actions CI does **not** replace physical acceptance testing. The following checks remain explicitly classified as **`HARDWARE REQUIRED`** (tracked in `docs/sprint2/PHYSICAL-QA-RUNBOOK.md` and `docs/CROSS-PLATFORM-QA.md`):

- `#[ignore]` hardware-gated Rust tests in `camera-v4l`, `mic-alsa`, and `av-subscribe` (require physical V4L2 camera and ALSA microphone devices).
- Interactive GNOME Wayland ScreenCast portal picker and PipeWire live desktop capture on Ubuntu.
- Native Windows host physical LAN viewer/publisher streaming (15-item Physical Acceptance Matrix).
- 2-hour continuous endurance soak and physical coordinator-only upgrade/rollback verification.
