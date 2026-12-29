# Physical audio QA

**HARDWARE REQUIRED.** Run this checklist using a separately approved post–Gate A2 candidate. Use separate test accounts, keys, conductor data, port allocation and verified application binaries. The Sprint 2 physical QA candidate and its services stay frozen. Use the environment and two-host setup guidance from [the Sprint 2 runbook](../sprint2/PHYSICAL-QA-RUNBOOK.md), with an operator-approved allocation separate from the currently reserved and occupied ports. Leave sandbox requirements and admission enabled.

## Record before testing

- Identical tested application commit on both hosts, installed directory and social DNA hashes, browser name, full build and OS version, audio input/output devices, device rates, and output latency reporting.
- Publisher and viewer each have a disposable independent identity. Verify local app/control and conductor admin interfaces remain loopback-only. Public/private tests use known invite membership and direct transport with pinned identity.
- Retain test samples only with consent. Record redacted build, support, queue, timing and terminal status evidence. Exclude tokens, private device labels and actual content.

## Operator checklist

| Scenario | Expected observation |
| --- | --- |
| Ubuntu publisher, Ubuntu and Windows browsers | Chromium and Firefox show real moving video. Enable audio via the unmute control and confirm audible native Opus from the intended output device. Record one row per OS and exact browser build. |
| Audio controls | New watches begin muted. User gesture starts playback. At low, medium and maximum gain the volume moves in the correct direction. Mute releases the audio socket, leaves video running, and is audibly silent. Unmute resumes fresh audio. |
| Synthetic pair then real capture | Play the paired fixture. Record software marker evidence as described in the timing verification. Separately capture microphone plus camera or screen and verify audible speech/noise follows the selected source. Mark real capture unaligned when publisher alignment metadata is unavailable. |
| Physical A/V timing | For an approved aligned source, use a photodiode on the viewer display and a microphone at a measured distance from the speaker, connected to the same calibrated recorder. Record input event or scope calibration where available, output device latency, mic distance and any propagation correction. Capture at least 20 complete paired events in a dedicated run after warmup. Report per-pair signed skew, median, p95 absolute skew, misses and uncertainty. Report human-perceived lip sync separately, from an actual operator observation. |
| Video-only and unsupported codec | Existing video-only share remains watchable with an explicit unavailable audio state. Unsupported codec or blocked autoplay leaves video usable, with retry through user gesture when supported. |
| Private viewer and multiple viewers | Admitted viewer hears audio. Nonmember and wrong watch owner remain denied with zero protected objects. Independent authorised viewers continue while one mutes or stops. |
| Refresh, reconnect and stop | Refresh the owning page and interrupt only the disposable test connection. Fresh epochs resume, prior epochs remain fenced, and video stays useful during audio recovery. On normal publisher stop both tracks finish, audio falls silent and resources return to baseline. Stop or abandon the owner watch with an audio socket present to confirm it cannot extend attendance. |
| Sustained playback | In a dedicated 10-minute physical run, record dropped/late frames, queue peaks, underruns, drift mode, disconnects and CPU. Observe normal OS output device changes separately. Perform this only with shared machine tests and heavy builds idle. |

Record `PASS`, `FAIL`, `PASS ON RERUN`, `SKIPPED`, `NOT RUN`, `BLOCKED` or `HARDWARE REQUIRED` for each row, with first and repeat results. Use supported runner output where available for programmatic tests and physical measurements for display and audible output claims.
