# CI activation results

Date 2026-12-05. The tested branch is `fix/sprint3-ci-activation` with parent `e169df221b27079c4ff5f46eff2bb683bab0021c`. Local workflow checks exercised the working-tree activation patch. Source checks used this exact parent for application, frontend and DNA bytes, which the patch leaves unchanged. Record the immutable activation head in the sprint integration manifest when this patch is committed. Local artifact and npm scratch was stored at `/mnt/holochain/build-cache/codex-sprint3/tmp/ci-activation`.

## Hosted runs

| Source | Event or endpoint | Classification | Evidence |
| --- | --- | --- | --- |
| Repository at inspection | `gh api --method GET repos/ConorTttttt/holochain-moq/actions/permissions` and `.../actions/runs` | PASS | Actions enabled, all actions allowed, total count 0. The settings and run inventory requests completed within the 0.93 s elapsed group. |
| Alpha 2 `e169df221b27079c4ff5f46eff2bb683bab0021c` | Read-only API queries by SHA for `push` and `pull_request` | NOT RUN | Both returned empty run lists. |
| Browser audio foundation `516fafa273fca0c25f2fcda9c96298e6b2cc9c1b` | Read-only API queries by SHA for `push` and `pull_request` | NOT RUN | Both returned empty run lists. |
| CI activation candidate | GitHub-hosted push/PR jobs | BLOCKED | Publication approval pending. No runner URL or duration exists yet. [Actions inventory](https://github.com/ConorTttttt/holochain-moq/actions) |
| Manual and scheduled CI | `workflow_dispatch`, `schedule` | BLOCKED | Default branch has no workflows. The reviewed branch push can start all four CI workflows. |

## Local verification

The environment was Linux x86_64, Node 22.22.0, Rust 1.99.0, PyYAML 6.0.3 and actionlint 1.7.12. No physical QA services were changed. Node's frontend test harness started only its own ephemeral loopback fixture.

| Exact command or invocation | Classification | Duration | Evidence |
| --- | --- | --- | --- |
| `actionlint .github/workflows/*.yml` using SHA-256-verified upstream 1.7.12 executable | PASS | 0.003 s | Four workflows parsed, zero diagnostics. |
| `python3 scripts/ci/validate-workflows.py` | PASS | 0.056 s | Four workflows checked with PyYAML and policy checks. |
| `bash -n scripts/ci/install-holochain-linux.sh` | PASS | 0.002 s | Exit 0. |
| `RUNNER_TEMP=<persistent release-tools dir> GITHUB_PATH=<scratch file> bash scripts/ci/install-holochain-linux.sh --with-bootstrap` | PASS | 6.503 s | All three upstream Linux release bytes matched pinned SHA-256. Version output confirmed Holochain CLI 0.7.0, conductor 0.7.0 and Kitsune bootstrap 0.5.0. Its help exposed `--quic-bind-addr`. The installer started no listening services. |
| `bash scripts/ci/verify-supply-chain-pins.sh` | PASS | 0.032 s | Exact transport dependency pin and registry-source checks passed. |
| `REQUIRE_HC=1 bash scripts/ci/verify-dna-artifacts.sh` | PASS | 0.082 s | Three checksums and both DnaHash values matched. Neither DNA was rebuilt or executed. |
| `node --test crates/app-web/src/static/*.test.js` | PASS | 0.115 s | Four test files passed, zero failures. |
| `npm ci --offline --prefix <persistent frontend copy> --cache /home/sf/.npm --logs-dir <persistent log dir>` | PASS ON RERUN | Initial 1.641 s, rerun 1.372 s | The sandboxed attempt failed with an esbuild child-process `spawnSync EPERM`. The approved offline rerun installed 54 packages under persistent scratch with exit 0. |
| `npm --prefix <persistent frontend copy> run typecheck` | PASS | 0.348 s | TypeScript `tsc --noEmit` exit 0. |
| `npm --prefix <persistent frontend copy> test` | PASS | 1.570 s | Node TAP reported 78 passing tests in 12 suites, zero failures or skips. |
| `npm --prefix <persistent frontend copy> run build` | PASS | 0.606 s | Vite 8.4.1 built production assets, with an existing bundle-size warning. |
| `git diff --check` | PASS | 0.032 s | No whitespace errors. |
| Windows download and archive inspection | PASS | 31.18 s for the complete release-tool inspection command, including the Linux installer check above | Downloaded both libsodium MSVC files and verified expected VS 2022 x64 Debug and Release library paths with `unzip -Z1`. The crate's signature verification and linking are pending Windows CI. NASM 3.02 ZIP content and SHA-256 were inspected separately from its upstream download. |

The verified directory hash is `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY`. The verified social hash is `uhC0kvGzdqQD0-sn5KkbXuUa38ZQ7FxnHEgvLzts9xM98AlW9V4YQ`.

## Required runtime evidence

| Check | Classification | Remaining evidence |
| --- | --- | --- |
| Linux Rust compilation and app-web regression | DEFERRED | Hosted locked workspace and app-web serial test results. Local Rust builds are held pending shared capacity. |
| Windows MSVC | DEFERRED | Hosted MSVC app-web build and tests, including NASM invocation and crate-level signature validation. |
| Directory and social DNA WASM validation | DEFERRED | Read-only WASM checks and runtime validation on the hosted runner. Static checksums and hashes are already recorded above. |
| Real-conductor E2E | DEFERRED | Hosted serial runs of all E2E targets, with the separate social restart result and any first-attempt failure retained. |
| Chromium and Firefox | DEFERRED | Hosted browser/version, codec capability and AV1 playback, refresh and recovery artifacts on the tested SHA. |
| Audible output, lip sync and physical capture | HARDWARE REQUIRED | Separate physical OS/browser/device evidence for the eventual accepted audio candidate. |

The hosted verification commands and escalation path are in [CI activation](CI-ACTIVATION.md).
