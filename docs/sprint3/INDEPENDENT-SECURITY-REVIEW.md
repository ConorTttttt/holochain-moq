# Independent Sprint 3 security review

## Baseline at 516fafa273fca0c25f2fcda9c96298e6b2cc9c1b

Agent 7 conducted a read-only review. Findings below describe source evidence. No runtime security reproduction was performed.

| Severity | Evidence | Acceptance condition |
| --- | --- | --- |
| High | Claude's published network threat model documents unresolved connection-binding and TLS pinning findings. The network branch status establishes active ownership. | Independently review NF-1/NF-2 before approving new production media integration. Maintain private admission before namespace exposure and preserve authenticated reconnect. |
| High, functional | `crates/app-web/src/routes/watch.rs:103–120` attaches `NoAudioTrack` in the normal watch path. `frontend/src/components/RealBackendPanel.tsx:305–340` displays audio controls while painting video without consuming the decision from `frontend/src/audio/hooks.ts:99–120`. | Connect audio to the admitted generation and wire verified publisher alignment to browser presentation. Prove actual AV1 and Opus decoding and AudioWorklet output. |
| Medium, future integration | `crates/app-web/src/routes/mod.rs:193–197,308–316` clears the slot on watch end and signals writer cancellation on supersession. `audio_ws.rs:232–268` checks ownership before draining an audio batch. | Before enabling live audio, explicitly cancel writers on watch end and revocation, including in-flight sends. Test queued data across generation changes and termination. |
| Informational, local trust | `crates/app-web/src/main.rs` requires loopback HTTP and conductor admin at startup. The local origin/host guard carries a local-process trust assumption. | Retain loopback enforcement and document the scope of the single-user profile. Resolve cross-user authorization before advertising shared-machine support. |
| Informational | `crates/realtime/src/live.rs:319–369` gates namespace service with private admission. `crates/app-web/src/audio_ws.rs:91–109,128–144` guards upgrades and verifies current watch/socket ownership. `audio_queue.rs:227–284` caps age, packets and bytes. | Preserve those controls and keep socket traffic outside watch attendance. |

A future social adapter must require a verified session-scoped identity for posting in public sessions as well as private ones. Presence deduplicates verified identities. Moderation must purge queued and retained content while explaining the limits of deletion on recipient devices.

A future audio telemetry integration must preserve `crates/app-web/src/telemetry.rs:340–355` redaction and reporting of skew only when audio is the presentation master. The page owner's existing telemetry API can extend attendance. An audio-only heartbeat would violate the watch lifecycle.

[Published networking review](https://github.com/ConorTttttt/holochain-moq/blob/f043bd8439638bd711f452dc83fb2237462a5fdc/docs/networking/NETWORK-THREAT-MODEL.md)

## Review of completed branches

Agent 7 found no new Critical or High findings in the changed scope. The CI patch uses GitHub-hosted runners, read-only repository permission, checkout without persisted credentials, pinned dependencies and same-run browser binary artifacts. Hosted verification remains open.

The reviewer identified a Medium frontend lifecycle race in the baseline. A stale resume completion could replace a newer audio socket or mute its controller. The lead added activation and context checks, ownership fencing, and immediate promise rejection handling. The reviewer verified the correction in source. Deterministic tests cover stale success and rejection across mute and unmute plus rejection during codec probing. The committed frontend changes also fence outdated audio configuration while a worklet module is loading.

The social prototype enforces typed trusted-adapter inputs, bounded retained identity state, queue resnapshot, and authorization on each moderation operation. Integration must enforce transport revocation and bound policy refresh failures. The recording and packaging assessments are design-level. Recording uses distinct private rights and stays conditional on verified Media Core interfaces. Packaging preserves loopback, profiles and source-chain recovery rules.

The baseline Medium watch-end writer finding remains a gate for live audio. The admitted subscription adapter must cancel and invalidate the writer on watch end, revocation and generation replacement before a live queue is exposed.
