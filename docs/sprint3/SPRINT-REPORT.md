# Holochain MoQ Sprint 3

Sprint 3 prepared independent CI, audiovisual fixture, and platform work for review. The hosted runner, production audio, and physical QA gates remain open. Release disposition is recorded in [release acceptance](RELEASE-ACCEPTANCE.md).

## Exact starting refs

| Reference | Published commit | Prior tested commit |
| --- | --- | --- |
| Frozen physical QA, PR #6 | `64508d71b47f87fef64317ac9066e4241cfcf34c` | `b32af3c0c6055a4252d4e18246fc4dae5b0a61c5` |
| Alpha 2, PR #7 | `e169df221b27079c4ff5f46eff2bb683bab0021c` | `674cc8faac1dbdd1c5a60f5a70f4a666725755a9` |
| Browser audio, PR #8 | `516fafa273fca0c25f2fcda9c96298e6b2cc9c1b` | `d1fe2d89c7d126733233fb95830b568171ec2af2` |
| Networking research, PR #9 | `f043bd8439638bd711f452dc83fb2237462a5fdc` | — |
| Main | `fba4ccf0e11b9840d1f0fa6636d5450fe56fb1e5` | — |

The live GitHub heads matched those refs. The lead branch starts at the browser-audio head. GitHub showed draft PRs #2 through #9 open and no push or pull-request Actions runs for either published development head at preflight.

## Topic branches

| Assignment | Branch | Parent | Final local commit |
| --- | --- | --- | --- |
| Agent 1, CI activation | `fix/sprint3-ci-activation` | Alpha 2 | `a1c50dc1ba6ae913ea53725b4f5611ade3e0d7b9` |
| Agent 2 and lead, audiovisual fixture and browser controls | `feat/sprint3-live-audiovisual-integration` | Browser audio | `6c11b5f18755dfbb0622c902d1e48f50ad27a5e5` |
| Agent 3, browser broadcasting architecture | `design/sprint4-browser-broadcasting` | Browser audio | `87d92b8cc0a3ccdeed1657fa9a234f1ec0269f76` |
| Agent 4, realtime social prototype | `feat/sprint3-realtime-social-foundation` | Browser audio | `19b08b8ad5964403541bd502ddc2db7f01c49dd2` |
| Agent 5, Media Core recording design | `design/live-recording-media-core` | Browser audio | `bc65a5ca3ec0f8e8820a7fb0dbbdc1b96f47f3de` |
| Agent 6, distribution architecture | `design/platform-packaging` | Alpha 2 | `64f27d755c2020fb786b72a6f912b6c7c427d687` |
| Agent 7, independent review | Read-only | Browser audio and topic branches | Findings incorporated into lead report |
| Lead, integration and release record | `integration/codex-sprint3` | Browser audio | This report's commit |

All local worktree paths and final tips are recorded in the lead checkout's ignored `.codex-state/AGENT-REGISTRY.md`. Publication approval is pending. No sprint draft PR URLs or hosted run URLs exist.

## Deliverables

- CI corrects the stacked triggers, action pins and runner setup. The dedicated branch can start all four workflows on an approved push. Scheduling and dispatch depend on workflow presence on the default branch.
- Audio adds deterministic flash-and-tone markers with independent nonzero sample and video origins. The frontend adds watch-local output gain, immediate mute and fencing of superseded configuration or activation. The final frontend candidate passed 109 tests. These checks exercise simulated decoder and worklet interfaces.
- Browser broadcasting specifies local capture and encoding, a bounded same-origin ingress contract, source switching, failure recovery and a staged matrix. Chromium and Firefox API and implementation evidence is documented. Exact codec probes and live interoperability remain unverified.
- Realtime social adds an isolated Rust state machine for authenticated chat, deduplicated presence and moderation, with 11 deterministic tests. The connection adapter, durable policy refresh and transport revocation are future integration work.
- Recording specifies consent-controlled publisher recording, encrypted private custody and separate live-watch, durable-playback and redistribution rights. Media Core main has typed IDs and rights flags. Durable packaging, hosting and grants require reviewed implementations.
- Packaging specifies Ubuntu packages, Windows MSI and per-user startup, including profile adoption and updates without source-chain rewind. Installer and hardware validation remain pending.

## Evidence and release limits

The baseline frontend tests, typecheck, production build, and locked DNA/hApp checks passed. The [test manifest](TEST-MANIFEST.md) captures the first-run IPC error and rerun. Hosts were never reconfigured and physical QA ran independently. GitHub-hosted verification remains required for Linux Rust compilation, Windows MSVC compilation, serial conductor E2E, Chromium live playback and Firefox compatibility.

The production browser watch still advertises video-only audio binding. Live Opus delivery, browser decode, AudioWorklet output and source A/V alignment require the [networking integration handoff](CLAUDE-COORDINATION.md). Browser API documentation and deterministic timing fixtures cannot establish actual codec behavior, audible output or human-perceived lip sync.

Security findings and required mitigations are in the [independent review](INDEPENDENT-SECURITY-REVIEW.md). See the [handover](NEXT-SPRINT-HANDOVER.md) for recovery and the next integration steps.
