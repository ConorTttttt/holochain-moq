# Proposed capture interfaces and lifetime tests

[Decision records](CROSS-PLATFORM-CAPTURE.md) · [Native API and dependency notes](CAPTURE-PLATFORMS.md)

Illustrative Rust only. The first boundary can be tested with existing traits. The second belongs in a private offline harness pending joint review. No shared Rust types, new crate names or public feature flags are committed here.

## Application boundary

```rust
enum Selection { ScreenPicker, ConfirmedOutput(LocalOutputId) }
enum Sound { Mic(LocalInputId), System(LocalAudioScope) }
enum PathPolicy { CpuOnly, PreferGpu, RequireGpu }
struct ScreenRequest {
    selection: Selection,
    size: (u32, u32),
    max_fps: u32,
    cursor: bool,
}

trait CaptureProvider {
    fn probe(&self) -> CaptureReport;
    async fn open_video(&self, request: ScreenRequest, cancel: Cancel)
        -> Result<Box<dyn VideoFrameSource>, OpenError>;
    async fn open_audio(&self, request: Sound, pcm: PcmSpec, cancel: Cancel)
        -> Result<Box<dyn AudioFrameSource>, OpenError>;
}
```

Use static dispatch at the platform factory. Return the existing boxed Send sources backed by bounded channels. Keep UI selection and thread-affine native objects on their owning threads. A session controller shares cancellation and, for ScreenCaptureKit system audio, a single authorized stream with separate output queues. Local IDs are ephemeral, resolved by the host and never trusted from remote clients. Initially enable one sound source at a time. Mixing independent clocks requires separate drift, echo and gain work.

Probe reports compiled support, runtime availability, selection modes and unknown permission state without opening a device. Opening may prompt. Distinguish cancellation, permission denial, unavailable API/device, unsupported format and internal failure before adapting errors to current callers. Map user cancellation to Stopped and permission refusal to PermissionDenied. During capture map loss to DeviceDisconnected and bad layout to MalformedFrame. Reserve Ok(None) for clean end. Preserve the original reason locally without logging titles, tokens or FDs.

CpuOnly describes encoder input. WGC and DXGI still need a D3D device. Pass PathPolicy to a separate capture/codec planner for offline tests. PreferGpu tries validated Tier 0, then a supported same-codec upload, then software where allowed. RequireGpu fails if the requested GPU path fails. Never override an explicit backend selection. A software encoder still needs an authorized readable source.

## Private experiment boundary

```rust
struct Stamp {
    generation: u64,
    sequence: u64,
    source_ns: u64,
    received_monotonic_ns: u64,
}
struct Plane { object: usize, offset: usize, pitch: usize, rows: usize, row_bytes: usize }
struct Layout {
    coded: (u32, u32),
    visible: Rect,
    rotation: Rotation,
    format: PixelFormat,
    colour: ColourInfo,
    planes: Vec<Plane>,
}
struct Frame<L> { stamp: Stamp, layout: Layout, backing: L }
enum Input<L> { Packed(RawVideoFrame), Native(Frame<L>) }

trait ImportTrial {
    type Lease; // move-only, local to the worker
    fn requirements(&self) -> InputCaps;
    fn submit(&mut self, frame: Frame<Self::Lease>)
        -> Result<Ticket, (Reject, Frame<Self::Lease>)>;
    fn poll(&mut self) -> Option<Event>;
    fn begin_drain(&mut self);
}
enum Event { InputReleased(Ticket), Output(Ticket, OfflinePacket), Failed(Ticket, Reason) }
```

The harness pairs concrete native types on one worker. Capture exports a lease and descriptors, the codec adapter implements ImportTrial, and the harness owns negotiation. Avoid a capture → codec → capture dependency. No trait-object downcasts or blanket unsafe Send implementations. A future cross-thread handle could carry only a generation and slot ID with a return channel.

**Negotiation.** Intersect adapter identity, codec/profile, size, alignment, format, colour, memory family, modifiers, synchronization, maximum outstanding inputs and readback support. Try one real input before admitting a route. For opaque textures use native descriptors and subresources in L, with no invented linear planes. Linux needs per-object lengths and modifiers in addition to plane records. D3D needs device, texture and subresource. Apple needs retained buffer and attachments. Keep crop, damage and cursor metadata local. Default to full updates when damage is absent.

**Time.** Assign sequence before shedding. Normalize a credible source PTS to elapsed time since source start. Use a monotonic receipt clock when unavailable, record the substitution and rebase discontinuities without moving backward. Carry the original sequence and floor(source_ns / 1,000,000) into RawVideoFrame. Preserve the session epoch across pool recreation. Keep stage timings separate from media time. Bind outputs by ticket in experiments. The existing AV1 FIFO needs ordered output and matching keyframe semantics before any integration.

## Lifetime protocol

1. **Acquire.** Allocate a unique (generation, slot, serial) token and register the producer return action. Reject corrupt or stale metadata. Wait for producer readiness before reading. Return even discarded leases according to platform synchronization rules.
2. **Choose storage.** Default to one retained producer lease and two private conversion slots where supported. Never exhaust the producer pool. With unknown depth, copy during acquisition or decline retention. Drop oldest pending work only if it has no GPU reader. If all slots are busy skip the new update. No waiting for encoder capacity on a device callback.
3. **Submit.** Rejection returns the untouched lease only if no reads were scheduled. Once any read starts the worker owns cleanup, including partial failures. Register the ticket before processing callbacks. A copy requires two lifetimes. After the copy finishes release the producer, then hold the destination until the encoder releases it. Where the API guarantees command ordering, a producer may be returned after a safe ordered copy submission. Direct import retains the producer through final input release.
4. **Complete.** InputReleased means all reads of that input have finished. Emit it exactly once per accepted ticket even on failure after safe retirement. Output and Failed describe encoding only. Neither authorizes reuse. Release on the owner loop via non-lossy per-slot return state and a wakeup. Eviction or Drop marks abandonment. No blocking GPU waits under a queue lock.
5. **Reconfigure or stop.** Close intake, invalidate the generation, wake waiting readers, discard pending frames and suppress stale outputs. Stop callbacks while keeping return machinery alive. Drain or cancel outstanding work, then retire pools, close sessions and join workers. On revocation immediately stop delivery and close the grant. Retire invalid producer tokens without calling a destroyed stream. On timeout mark the route failed and quarantine unresolved resources until device teardown guarantees no reads. Never recycle on timeout or retry into an unbounded pool.

Example with a two-slot private pool. Copy A completes and returns the producer buffer. Encoder A stays busy while B fills slot two. Drop C if neither slot is reusable. An output packet for A alone changes nothing. InputReleased(A) makes slot one available. A late callback for A must never release D using that same slot.

## CPU and audio adapters

- Bound dimensions and total bytes before allocating. For each linear plane require positive rows, pitch ≥ row_bytes and checked offset + (rows − 1) × pitch + row_bytes ≤ object length. Validate the visible rectangle against coded bounds. Reject unsupported negative strides, overflow and inconsistent plane counts. Copy only visible content, clear padding and letterbox regions, rotate and scale to fixed even dimensions.
- Handle BGRA/BGRx channel order and alpha explicitly. Split NV12 interleaved UV and repack padded I420 rows. Chroma subsampling must respect crop origin. Resample odd crops before 4:2:0 packing. Track primaries, transfer, matrix and range. Trial SDR BT.709 limited output against the existing encoder and viewers with colour bars. RawVideoFrame carries no colour tags, so verify interpretation before adoption. Reject HDR/P010 without a qualified SDR conversion. Call validate() before enqueue.
- If readback is supported, synchronize, map, copy and unmap on the owning worker. Otherwise request readable memory for the next frame under the same grant. Keep source and encoder queues separate. On live GPU failure resume only through a tested AV1 restart with a fresh keyframe and continuous timestamps. Until available, stop and surface a software restart option.
- Audio callbacks write a bounded preallocated ring. Off callback convert float or integer input, map channels, resample continuously and assemble fixed interleaved i16 AudioFrames matching Opus configuration. Example at 48 kHz and 20 ms gives 960 samples per channel. Advance start_sample by output samples per channel and derive timestamp_us via timestamp_us_for. Keep sequence and sample gaps on dropped blocks. Account for known silence, report unknown discontinuities and restart if position cannot be recovered. Compare device position against monotonic time to detect drift. Never pace audio from video arrivals.

## Deterministic acceptance tests

| Inject | Assert |
|---|---|
| Padded 2×2 NV12 with Y rows [16,32] and [64,128], UV [90,240] and sentinel padding | Packed Y = [16,32,64,128], U = [90], V = [240]. No sentinel bytes. Truncated and overflowing layouts fail before reads. |
| Separate and shared plane objects, unknown modifier, wrong LUID, denied mapping | No invalid import. PreferGpu reports the fallback reason. RequireGpu errors. Denial of source consent terminates both. |
| Fake three-buffer producer, delayed fence, out-of-order completion, duplicate callback, resize and stop | Assert one safe retirement per acquisition, bounded outstanding count, no stale output and no blocked next_frame. |
| 44,100 samples/channel over one second in irregular blocks, then resampler flush with delay accounted for | At 48 kHz exactly 50 blocks of 960 per channel, last start_sample 47,040 and timestamp_us 980,000. Repeat with silence and a dropped block to verify the gap. |
| Software-only build, idle screen, revoked grant and capture worker exit | No GPU requirement, independent audio progress, prompt terminal errors and no silent source substitution. |

Report requested and active backend, memory kind, conversion path, actual codec and acceleration separately. Include generation, normalized error, fallback reason, queue drops, release lag and peak outstanding slots. Reuse existing source counters and subprocess_pid where applicable. Keep diagnostics local and leave media object fields unchanged.
