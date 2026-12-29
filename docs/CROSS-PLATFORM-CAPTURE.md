# Native capture decisions

Proposed · 2026-12-20 · baseline `b730f1b` · design only

Build native screen and audio adapters that can publish through today's software path. Test GPU interoperability offline alongside them. **Keep the shared video model frozen until Antigravity's first hardware encoder has been evaluated for surface input and completion.** No production defaults, manifests, DNA, admission, transport, browser capture or playback changes follow from these proposals.

[Platform evaluations and dependencies](CAPTURE-PLATFORMS.md) · [Interfaces and lifetime rules](CAPTURE-INTERFACES.md) · [Hardware design §§5–6](HARDWARE-MEDIA-ARCHITECTURE.md) · [Hardware roadmap](HARDWARE-MEDIA-ROADMAP.md)

## What the current code allows

| Boundary inspected | Constraint on this design |
|---|---|
| [app-web factory](../crates/app-web/src/config.rs), [app CLI](../crates/app/src/main.rs), [screenshare](../crates/screenshare/src/main.rs), [media-bench](../crates/screenshare/src/bin/media_bench.rs) | These open Linux screen capture directly. Route the screen choice through one application-side factory. Preserve the separate synthetic choice. A browser connected to app-web would capture the server's desktop, so a local user must confirm the target there. |
| [screen-linux](../crates/screen-linux/src/capture.rs), [portal](../crates/screen-linux/src/portal.rs) | The portal returns an owned remote FD and one node. GStreamer writes packed I420 through a pipe. The two-slot queue drops oldest. The width multiple of eight protects this pipe's row layout. Keep it for this adapter. |
| [video](../crates/video/src/lib.rs), [frame](../crates/video/src/frame.rs), [queue](../crates/video/src/queue.rs) | The async Send source yields owned frames. Validation requires even, positive dimensions and exact Y/U/V lengths. The queue stores concrete CPU frames. Neither models GPU completion. |
| [camera-v4l](../crates/camera-v4l/src/lib.rs), [video-file](../crates/video-file/src/lib.rs), [synthetic](../crates/video/src/synthetic.rs) | Keep these as CPU sources and regression fixtures. No platform imports in their interfaces. |
| [Av1Source](../crates/codec-av1/src/source.rs) | A second queue separates validated capture from encode. Keep live drop-oldest distinct from lossless input. Preserve divisor, keyframe requests, timestamp pairing across pipelined submissions and separate source/encoder drop counts. |
| [ALSA](../crates/mic-alsa/src/lib.rs), [audio](../crates/audio/src/frame.rs), [Opus](../crates/codec-opus/src/lib.rs), [audio transport](../crates/audio-transport/src/lib.rs) | Follow the microphone assembler pattern. Sample position drives time. Keep audio independent of screen update cadence. |

## ADR C1 · Select a source before selecting acceleration

**Context.** A compositor grant, a display output and an encoder adapter identify different things. Choosing a faster API can accidentally change the captured content.

**Decision.** Bind one local grant to one target and session. Probe capabilities without starting capture. Request screen, microphone and system audio separately. Preserve Wayland portal selection and explicit X11 routing. Prefer WGC for interactive Windows choices. Offer DXGI for an explicitly chosen whole output. Use ScreenCaptureKit filters on macOS. Keep native API ownership inside the platform worker.

**Consequences.** This revises the DXGI-first suggestion for interactive shares in the hardware roadmap. WGC has a picker and can preserve window scope. DXGI remains a useful monitor benchmark. A missing local picker host may limit availability. Never switch a window to a desktop, mic to loopback, Wayland to X11, or denied capture to synthetic. Stop on cancellation, revocation or selected target closure.

## ADR C2 · Establish CPU compatibility first

**Context.** The [Round 2 experiment](HARDWARE-MEDIA-ROUND2-BENCHMARKS.md) measures offline H.264 on UHD 770. Its [worker](../crates/codec-av1/src/hw/vaapi_h264_encode.rs) writes packed I420 to FFmpeg for NV12 conversion and upload. [AV1 decode](../crates/codec-av1/src/hw/vaapi_decode.rs) exercises the opposite direction. Neither demonstrates capture surface import.

**Decision.** Ship candidates first behind the existing CPU source traits. Use Tier 2 (CPU → software AV1) as the reference, Tier 1 (CPU → upload → hardware) as the comparison and Tier 0 (GPU → optional GPU conversion → hardware) as the experiment. Count readbacks, uploads and GPU copies separately. A CPU-free conversion can still copy pixels. Match codec and settings for performance claims.

**Consequences.** CPU adapters incur conversion and memory traffic but allow independent platform testing. Keep rav1e as default and SVT opt-in with its existing instance guard. Explicit encoder requests retain their error semantics. Hardware availability alone never selects H.264 or HEVC for live peers. Multi-codec negotiation and licensing remain separate decisions.

## ADR C3 · Separate producer ownership from encoder ownership

**Context.** A retained native handle can outlive the producer's permission to read its pixels. A queue eviction cannot prove GPU completion.

**Decision.** Start with a worker-local lease and bounded encoder-owned pool. Copy or convert into that pool before handing work to a slow encoder. Allow direct import only where both sides prove synchronization and bounded retention. Keep the proposed Phase 5 FrameHandle as a candidate. Do not implement it, generalize FrameQueue or require all surfaces to be Send + Sync in this round.

**Consequences.** An extra GPU copy can free scarce capture slots earlier. A future Arc may reference a worker token. Its last drop relinquishes consumer interest only. The worker owns completion and recycling. See the [contract](CAPTURE-INTERFACES.md).

## Implementation roadmap

Phases are capture milestones, independent of hardware phase numbering. The criteria below are proposed tests, with no new measurements claimed.

| Phase | Work and exit evidence |
|---|---|
| C0 · Reference | Replay the [Wayland runbook](WAYLAND-SCREEN-CAPTURE.md) at 720p15 and record media-bench JSON plus driver, OS, input format and queue sizes. Test moving and sparse sources, cancel, revoke and stop. Establish synthetic/file AV1 and PCM/Opus round trips on headless CI. |
| C1 · CPU adapters | Add a factory and fake provider first. Then test native PipeWire MemFd against GStreamer, WGC and DXGI staging on Windows 11, ScreenCaptureKit CPU output on macOS 13+. Add WASAPI and CoreAudio input separately. Require colour fixtures, exact PCM counts, same-target fallback, clean reopen and existing viewer decode for each candidate. Leave unavailable targets explicitly disabled. |
| C2 · Offline interop | In parallel with C1, pair the codec team with each capture owner. Start with real PipeWire → VA VPP on Intel and AMD, then D3D11 on single/hybrid GPUs and CVPixelBuffer on Apple Silicon. Compare CPU upload and GPU import with identical inputs and codec. Exercise failure cases in the contract. No shared frame edits. |
| C3 · Joint review gate | Evaluate Antigravity's first backend using the evidence below. Record a go/no-go decision with the codec owner. If missing or inconclusive, stay on CPU and private experiments. Only after a positive review propose a separate additive shared API change against Phase 5. |
| C4 · Opt-in integration | For qualified live AV1 only, test keyframe recovery, late join, adaptation, stop/restart and forced software with native features enabled and disabled. Start at 1080p30 then target 1080p60. Keep 4K60 exploratory. Roll back per platform by disabling the new provider or GPU path. Require separate review to change defaults. |

### Evidence for the joint review

- Attach backend revision, actual codec/profile, driver, adapter, accepted formats, alignment, plane layouts, modifiers, colour handling, import ownership, thread restrictions, readiness and input-release signals. Include one successful full-size frame and a rejected import with verified recovery. A tiny probe or capability listing alone cannot pass.
- Replay static desktop, scrolling text and motion for 30 seconds each. Record delivered and encoded FPS, p50/p95/p99 capture-to-submit and capture-to-output times, CPU including children, GPU engines, RSS/VRAM, copies, pool high-water marks, drops by stage, A/V drift and decoded Y/U/V comparisons. Count sparse updates separately. Require a measurable benefit over upload at comparable quality before promotion.
- Run a 60-minute soak and 100 open/stop cycles. Hold completion artificially, resize, switch modes, remove a device and revoke mid-submit. Require bounded queues, no early reuse, zero outstanding leases after teardown, no growing FD/handle count and no publication of revoked or stale-generation output. Include results for unavailable hardware as skipped. Report any unexplained resource growth before approval.
