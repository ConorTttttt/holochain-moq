# GitHub Actions activation

The CI branch `fix/sprint3-ci-activation` starts at Alpha 2 commit `e169df221b27079c4ff5f46eff2bb683bab0021c`. Its draft PR targets `integration/sprint25-alpha2-convergence`. GitHub reported Actions enabled, all actions allowed, and zero repository runs on 2026-12-05. The authenticated read-only inspection had admin visibility into the repository settings. The current default branch `main` at `fba4ccf0e11b9840d1f0fa6636d5450fe56fb1e5` has no workflow files. The original workflows filtered pushes and pull requests to `main`, and Browser Live QA had no pull-request trigger.

## First runner event

After approval, push the exact reviewed commit to `fix/sprint3-ci-activation` on the repository with an authorized human credential. All four workflows match that push without path conditions. The connected GitHub API in preflight was used only to read settings and run inventory. Actions-generated repository events may be suppressed by GitHub, so publish through normal authenticated Git with appropriate workflow-file access. Open a draft PR to Alpha 2 after approval. The PR event can also run all four workflows because it targets an allowed base and changes each workflow file. A push and PR event can produce distinct runs. Record the event, ref and head SHA for each result, and avoid attributing checks run on a PR merge ref to earlier Alpha 2 or browser audio heads. [GitHub workflow triggers](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows)

| Workflow | First push to the CI branch | Checks on qualifying ordinary PRs |
| --- | --- | --- |
| Fast PR | Linux Rust workspace compilation and unit/integration tests, serial app-web regression, directory and social WASM checks, built-in JS, React, TS and Vite | All changes |
| Windows | MSVC app-web build, targeted diagnostics and app-web tests, JS and frontend checks | Rust, frontend or CI inputs |
| Holochain E2E | Exact artifact checksums and DNA hashes, serial real-conductor tests, separate serial social DNA step | Rust, DNA or CI inputs |
| Browser Live QA | Shared app-web build, then independent Chromium and Firefox jobs using the Playwright lockfile | Rust, DNA, frontend, live-QA or CI inputs |

Every PR trigger uses base branches `main`, `integration/sprint2-streaming-foundation`, `integration/sprint25-alpha2-convergence` and `integration/sprint3-browser-audio-foundation`. Push triggers target `main` and the exact activation branch. A later browser audio evaluation needs the verified workflow changes on its own test ref or in that PR stack to exercise the audio foundation. The Alpha 2 browser job exercises the existing two-conductor synthetic AV1 runner, which includes real video decoding, refresh, recovery and authorization checks. Audio and physical device acceptance require separate evidence.

GitHub requires workflow files on the default branch for `workflow_dispatch` and schedules. Schedules execute only on that branch, and a stub that runs a stack's unpublished application would introduce an avoidable privileged checkout design. The reviewed push event provides hosted CI without a default-branch bootstrap. Manual dispatch and schedules are inactive while `main` lacks these files. If those triggers become an operational requirement, review a separate, narrowly scoped workflow-only proposal against the actual default-branch application before requesting authorization. [GitHub workflow triggers](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#workflow_dispatch)

## Verification of dependencies

The original upload-artifact pin `65c4c4a1dd6b7af2ef9348ce6fbc104446c76e53` returned GitHub API status 422. The repository's line-level SHA check could recognize its format but could not verify the commit. All current pins were checked against the upstream tagged commits. These Action runtimes use Node 24, which GitHub now requires for JavaScript actions. Application JS continues to use the released Node 22.22.0 and Rust remains pinned to Rust 1.99.0. [GitHub Node 20 retirement](https://github.blog/changelog/2026-09-23-node-20-is-no-longer-available-in-github-actions/) [Node 22.22.0](https://nodejs.org/en/blog/release/v22.22.0) [Rust 1.99.0](https://blog.rust-lang.org/2026/10/01/Rust-1.99.0/)

| Action | Verified tag | Pinned upstream commit |
| --- | --- | --- |
| checkout | v6.0.2 | [`de0fac2e4500dabe0009e67214ff5f5447ce83dd`](https://github.com/actions/checkout/commit/de0fac2e4500dabe0009e67214ff5f5447ce83dd) |
| setup-node | v6.3.0 | [`53b83947a5a98c8d113130e565377fae1a50d02f`](https://github.com/actions/setup-node/commit/53b83947a5a98c8d113130e565377fae1a50d02f) |
| cache | v5.0.4 | [`668228422ae6a00e4ad889ee87cd7109ec5666a7`](https://github.com/actions/cache/commit/668228422ae6a00e4ad889ee87cd7109ec5666a7) |
| upload-artifact | v6.0.0 | [`b7c566a772e6b6bfb58ed0dc250532a479d7789f`](https://github.com/actions/upload-artifact/commit/b7c566a772e6b6bfb58ed0dc250532a479d7789f) |
| download-artifact | v7.0.0 | [`37930b1c2abaa49bbe596cd826c3c89aef350131`](https://github.com/actions/download-artifact/commit/37930b1c2abaa49bbe596cd826c3c89aef350131) |

Linux uses release assets from Holochain 0.7.0 with SHA-256 values checked by the installer before execution. Browser QA uses that same release's prebuilt Kitsune bootstrap 0.5.0, which exposes the harness's `--quic-bind-addr` flag. This changes the previous 0.5.1 source-install plan and removes two duplicate runner builds. Two-conductor behavior with this release combination needs confirmation on a hosted runner. [Holochain 0.7.0 release assets and digests](https://github.com/holochain/holochain/releases/expanded_assets/holochain-0.7.0)

Windows uses the native `x86_64-pc-windows-msvc` toolchain, Visual Studio 2022 supplied by the `windows-2022` image, and an explicit SHA-256-verified NASM 3.02 portable archive. Its signed MSVC libsodium archive name matches `libsodium-sys-stable` 1.24.0. The crate verifies the minisign signature during the build. Release compilation also runs on a main push or manual dispatch when the relevant event is available. The initial CI-branch push covers native debug compilation. [Windows runner image](https://github.com/actions/runner-images/blob/main/images/windows/Windows2022-Readme.md) [Netwide Assembler releases](https://www.nasm.us/)

## Isolation and failure handling

- Each job uses a GitHub-hosted runner and a read-only contents token. Checkout credentials are removed from Git config after checkout. No repository secrets or release jobs are used.
- Compiler jobs are capped at two, with incremental and dev/test debug information disabled to reduce runner storage use. Caches include Cargo downloads and Git dependencies, omitting compiled targets. Cold runner timeouts remain to be measured.
- Browser jobs create job-local temporary storage and loopback endpoints through the existing harness. They retain allowlisted browser outputs and logs sanitized by the harness. Each browser job must succeed independently.
- Alpha 2 reported three app-web HTTP 400 failures under parallel execution, followed by a serial pass for the three failing tests. The suite documents shared default media ports for several route tests. Cold-run contention is plausible, and the historical output does not establish a root cause. CI runs the full app-web regression separately with one test thread. The Windows subset also runs serially. [Alpha 2 integration acceptance](../sprint25/INTEGRATION-ACCEPTANCE.md)
- Historical social restart runs included timing failures and SQLite I/O error 778, followed by a pass on persistent storage. The E2E job uses independent disk-backed temporary folders, runs the real-conductor binaries serially, and reports the social binary even after earlier test failures when the DNA precheck succeeded. A failure remains a failed job. [Sprint 2 test history](../sprint2/INTEGRATION-REPORT.md)
- Promotion requires actual hosted pass evidence for each required job. Capture untouched first-attempt evidence before any rerun and classify reruns separately. Review storage and process setup if the failure precedes tests. Escalate application regressions to the lead without changing assertions or network security.
