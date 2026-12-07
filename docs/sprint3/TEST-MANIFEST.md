# Sprint 3 test manifest

## Baseline verification

The baseline was `516fafa273fca0c25f2fcda9c96298e6b2cc9c1b`. Local tests ran on Linux with Node 22.22.0 and persistent temporary storage under `/mnt/holochain/build-cache/codex-sprint3/tmp`. The frontend ran in an archived checkout of that exact SHA with installed dependencies copied from the matching Antigravity checkout. The Vite version reported by the build matches the lockfile.

| Command | Result | Duration and evidence |
| --- | --- | --- |
| `git diff --exit-code b32af3c 516fafa -- dna dnas Cargo.toml Cargo.lock` | PASS | No diff. Tested-to-published differences were documentation files at all three baseline commits. |
| `REQUIRE_HC=1 ./scripts/ci/verify-dna-artifacts.sh` | PASS | 0.154 s. All three bundle digests and both DnaHashes matched with Holochain CLI 0.7.0. |
| `node --test crates/app-web/src/static/*.test.js` | PASS | 0.111 s wall time. Node reports 4 passing test files. Log at `baseline-static-js.log` under the persistent temp directory. |
| `cd frontend && npm run typecheck` | PASS | 0.464 s. TypeScript emitted no diagnostics. |
| `cd frontend && npm test` | PASS ON RERUN | First run failed with EPERM on the tsx IPC socket after 0.128 s. Approved rerun passed 105 tests in 19 suites in 2.325 s. Log at `frontend-baseline.oMJILf/react-tests.log` under the persistent temp directory. |
| `cd frontend && npm run build` | PASS | 0.659 s. Vite 8.4.1 produced production assets with a chunk-size warning. |
| GitHub exact-commit Actions lookup for Alpha 2 and browser audio, push and pull request | NOT RUN | All four API queries returned empty workflow-run arrays at the start of the sprint. |
| Heavy Rust suites, live conductors and live browsers | DEFERRED | Available RAM 4.7 GiB, swap full and shared resource lock participation unconfirmed. |
| Physical audible output, capture, lip sync and endurance | HARDWARE REQUIRED | Operator validation on an isolated, approved candidate. |

Directory DnaHash `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY`.

Social DnaHash `uhC0kvGzdqQD0-sn5KkbXuUa38ZQ7FxnHEgvLzts9xM98AlW9V4YQ`.

Sprint 2.5 evidence and rerun history remain in [its acceptance report](../sprint25/INTEGRATION-ACCEPTANCE.md). Historical browser and audio tests do not establish live playback at the Sprint 3 candidate.

Baseline `python3 scripts/ci/validate-workflows.py` and `./scripts/ci/verify-supply-chain-pins.sh` also **PASS** (combined command completed within 0.1 s wall time). Pin syntax and policy validation do not establish upstream action availability or runner behavior.

## Audiovisual marker fixture

Commit `b11e736024d3e47383356d4ac5bf4c0bdce6432e`, Linux Node 22.22.0 with persistent TMPDIR. `node --experimental-test-isolation=none --test scripts/live-qa/fixtures/av-markers.test.mjs` **PASS**, five named tests, reported 29.8 ms. Both fixture modules passed `node --check`. These tests exercise paired synthetic PCM and luma observations on nonzero sample/PTS origins. Live encoder, transport and browser output are **BLOCKED**; physical measurements are **HARDWARE REQUIRED**.

## CI activation candidate

Commit `a1c50dc1ba6ae913ea53725b4f5611ade3e0d7b9`. The CI worktree's `docs/sprint3/CI-RESULTS.md` records exact local invocations. Actionlint 1.7.12 and policy checks passed for four workflows. The installer verified three upstream Linux binary digests and versions. Alpha 2 source exercised four static JS files, 78 frontend tests, typecheck and Vite. Its offline dependency install passed after the sandboxed esbuild child process failed. These Alpha 2 results do not add to the browser-audio baseline counts. Hosted jobs are blocked pending publication.

## Independent platform verification

| Topic and commit | Exact checks and results |
| --- | --- |
| Browser broadcasting `87d92b8cc0a3ccdeed1657fa9a234f1ec0269f76` | **PASS** for `git diff --check`, per-file no-index whitespace checks and seven relative links. Browser and codec probes **NOT RUN**. |
| Recording `bc65a5ca3ec0f8e8820a7fb0dbbdc1b96f47f3de` | **PASS** for per-file diff whitespace and 13 relative links. Link and file inventory validation took 0.045 s. Design only. Recording and playback **NOT RUN**. |
| Realtime social `19b08b8ad5964403541bd502ddc2db7f01c49dd2` | Linux Rust 1.99.0 `rustc --edition 2024 --test -D warnings prototypes/realtime-social/lib.rs -o /mnt/holochain/build-cache/codex-sprint3/tmp/realtime-social.z2ucXR/social-tests` **PASS** in 0.196 s. The binary passed 11 tests in 0.008 s. `rustfmt --edition 2024 --check prototypes/realtime-social/{lib,tests}.rs` **PASS**. Network runtime **NOT RUN**. |

Recording research checked actual Media Core main `9027a1026dff0bf62f655dfbbb99ec54fd0a44f9`, relevant open Core PRs, Music and Video source. Main contains typed identifiers and rights flags. A reviewed end-to-end package, storage and grant implementation remains a dependency.

- Packaging `64f27d755c2020fb786b72a6f912b6c7c427d687` **PASS** for whitespace and 11 relative links. The file and link check took 0.045 s. Installer runtime **NOT RUN**.
- Final browser audio frontend `6c11b5f18755dfbb0622c902d1e48f50ad27a5e5` **PASS** for `npm run typecheck` in 0.426 s and `npm run build` in 0.726 s with the existing size warning. `npm test` passed 109 tests in 19 suites in 1.556 s with approved disposable loopback and local IPC. A sandboxed run on the earlier gain patch failed with EPERM on the dev proxy fixture. The final suite's log is under persistent temporary storage at `frontend-audio-volume.Cgy1qt/frontend-approved-tests.log`. Audible output and timing remain **HARDWARE REQUIRED**.

## Completed hosted CI

Read-only snapshot on 2026-12-06 for PR #10 head `a1c50dc1ba6ae913ea53725b4f5611ade3e0d7b9`. GitHub labels all eight runs with that head SHA. Push and pull-request runs use different event refs. The two E2E outcomes are independent runs, not an explicit rerun. Job durations below are calculated from GitHub job start and completion timestamps. The [publication snapshot](SPRINT-REPORT.md#hosted-ci-snapshot) preserves the earlier in-progress state.

| Workflow | Push outcome | Pull-request outcome | Verified step evidence |
| --- | --- | --- | --- |
| Fast PR | [FAIL](https://github.com/ConorTttttt/holochain-moq/actions/runs/47581674305) | [FAIL](https://github.com/ConorTttttt/holochain-moq/actions/runs/47581690795) | Policy, SHA checks, static JS, React, TypeScript, production build and locked workspace check passed both. Non-E2E workspace tests failed both. Rust jobs took 10m14s and 8m35s. Subsequent serial app-web step **NOT RUN**. |
| Windows MSVC | [FAIL](https://github.com/ConorTttttt/holochain-moq/actions/runs/47581674307) | [FAIL](https://github.com/ConorTttttt/holochain-moq/actions/runs/47581690678) | Toolchain, NASM and libsodium preload passed. Native app-web build failed in both jobs, 3m18s and 2m30s. Subsequent regression steps **NOT RUN**. |
| Holochain DNA and E2E | [FAIL](https://github.com/ConorTttttt/holochain-moq/actions/runs/47581674345) | [PASS](https://github.com/ConorTttttt/holochain-moq/actions/runs/47581690699) | Exact bundle hashes and social DNA tests passed both. The non-social serial E2E step failed on push and passed on PR. Jobs took 81m16s and 40m16s. |
| Browser Live QA | [FAIL](https://github.com/ConorTttttt/holochain-moq/actions/runs/47581674306) | [FAIL](https://github.com/ConorTttttt/holochain-moq/actions/runs/47581690758) | App-web built and browser setup passed. Both real-conductor browser steps failed on both events. Push Chromium/Firefox jobs took 2m44s/3m51s. PR jobs took 3m08s/3m28s. Sanitized evidence upload succeeded. |

These results use existing run and job metadata. Underlying failure causes remain unverified. The programmatic audio fixture and frontend checks above still do not establish native live Opus, worklet output, or physical sync. No checks were rerun for this checkpoint. Holochain CI here covers the Alpha 2-based CI branch and does not validate Claude's separate PR #16.
