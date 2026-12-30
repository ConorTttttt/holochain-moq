# Shared Browser Audio Contract (Deliverable B)

- **Status:** Draft for Gate B approval (co-authored by Agent 5 & Agent 6)
- **Canonical deliverable path:** `docs/sprint25/AUDIO-CONTRACT.md`
- **Orchestration mirror:** `/mnt/holochain/build-cache/moq-sprint25/orchestration/AUDIO-CONTRACT.md`
- **Native protocol preserved:** `crates/audio-transport/src/lib.rs`, `crates/codec-opus/src/lib.rs`, `crates/media-timeline/src/lib.rs`, `crates/app-web/src/{wire,video_ws,ownership,guard}.rs`

---

## 1. Audio WebSocket Route

- **Endpoint:** `GET /api/watch/audio` (same-origin WebSocket upgrade on `holochain-moq-app-web`).
- **Separation from video:** Video remains on `GET /api/watch/video` with its existing `0x01`/`0x02` binary framing (`crates/app-web/src/wire.rs`) completely unchanged.
- **Guard:** Subject to the exact same `crate::guard::guard` Host/Origin middleware as `/api/watch/video` (loopback Host check when bound to loopback; strict same-authority Origin check whenever `Origin` is present; rejects `Origin: null` and malformed headers with HTTP `403 Forbidden` before upgrade).

## 2. Authentication & Ownership

- **Pre-upgrade authentication:** Identical credential model to `/api/watch/video` (`crates/app-web/src/ownership.rs`):
  - The browser presents the active watch's 256-bit random bearer token (64 lowercase hex chars) in `Sec-WebSocket-Protocol`:
    `moq-watch.v1, moq-watch-token.<64-hex-token>`
  - Missing `moq-watch.v1`, missing token, or malformed token (not 64 lowercase hex chars) -> HTTP `401 Unauthorized` before upgrade.
  - Well-formed token that does not match the active watch's SHA-256 hash (constant-time compare) or when no watch is active -> HTTP `403 Forbidden` before upgrade.
  - Tokens remain strictly in memory; never placed in URLs, query strings, `localStorage`/`sessionStorage`, logs, or `/api/diagnostics`.
- **Re-check on registration and dispatch:** After upgrade, the server re-verifies `registry.is_current(&watch_id)` atomically when registering the audio socket generation and before every queued dispatch, so a socket admitted for Watch A can never read Watch B's queue or drain frames after Watch A ends.
- **Liveness / abandonment invariant (critical):** Audio socket admission, traffic, and disconnect **MUST NOT** refresh `WatchRegistry.last_owner_contact` and **MUST NOT** prevent `spawn_abandoned_watch_watchdog` from ending an abandoned watch. Only authenticated video sockets and authenticated `/api/state` or `/api/watch/{id}/telemetry` calls keep a watch attended. Audio contact alone can never keep an orphaned watch alive after its owning page or video leaves.

## 3. Protocol Negotiation

- **Client offer:** `Sec-WebSocket-Protocol: moq-watch.v1, moq-watch-token.<token>`
- **Server selection:** Negotiates **only** `moq-watch.v1` in the `101 Switching Protocols` response (`Sec-WebSocket-Protocol: moq-watch.v1`). The `moq-watch-token.*` subprotocol is never echoed back.
- **Frame type:** Binary WebSocket messages only (`Message::Binary`). Text frames from client are ignored; client `Close` frames terminate the forwarding loop cleanly.

## 4. Audio Configuration Framing (`opcode = 0x02`)

Sent by the server **strictly before any `0x01` AudioPacket** on:
1. Initial audio socket attach (once valid `AudioStreamMeta` is available),
2. Audio socket reattach / reconnect,
3. Media epoch transition (underlying transport reconnect), or
4. Audio configuration / alignment change.

Fixed **39-byte big-endian** binary frame:

| Offset | Length | Field | Type | Semantics |
|---|---|---|---|---|
| `0` | 1 | `opcode` | `u8` | `0x02` (`OP_AUDIO_CONFIG`) |
| `1` | 1 | `flags` | `u8` | Bit 0 (`0x01`) = `has_av_alignment`. Bits 1–7 reserved, must be `0`. |
| `2..6` | 4 | `epoch` | `u32` BE | Media epoch (`0` initially, `+1` on each transport reconnect/reconfigure). |
| `6..14` | 8 | `audio_generation` | `u64` BE | Server-assigned monotonic audio WebSocket generation (`1, 2, ...`) for telemetry and stale-callback fencing. |
| `14..18` | 4 | `sample_rate` | `u32` BE | Opus sample rate in Hz. Valid set: `{8000, 12000, 16000, 24000, 48000}`. |
| `18` | 1 | `channels` | `u8` | Channel count. Valid set: `{1, 2}`. |
| `19..23` | 4 | `frame_duration_us` | `u32` BE | Nominal Opus frame duration in µs. Valid set: `{2500, 5000, 10000, 20000, 40000, 60000}`. |
| `23..31` | 8 | `align_audio_start_sample` | `u64` BE | Publisher alignment pair audio sample position (`0` when `has_av_alignment == 0`). |
| `31..39` | 8 | `align_video_timestamp_ms` | `u64` BE | Publisher alignment pair video PTS in ms (`0` when `has_av_alignment == 0`). |

Validation rules (both sides):
- Length must be exactly `39` bytes.
- Reserved flag bits (`flags & 0xFE`) must be `0`.
- `sample_rate`, `channels`, and `frame_duration_us` must belong to their valid sets above.
- If `has_av_alignment == 0`, both alignment fields must be `0`.

## 5. Audio Packet Framing (`opcode = 0x01`)

Carries one independently deliverable native Opus packet with the **unchanged** native 21-byte `audio-transport` payload header and raw Opus packet bytes.

Variable-length big-endian binary frame (**minimum 36 bytes**, **maximum 1311 bytes**):

| Offset | Length | Field | Type | Semantics |
|---|---|---|---|---|
| `0` | 1 | `opcode` | `u8` | `0x01` (`OP_AUDIO_PACKET`) |
| `1` | 1 | `flags` | `u8` | Reserved, must be `0`. |
| `2..6` | 4 | `epoch` | `u32` BE | Media epoch this packet belongs to (must match latest `0x02` `epoch`). |
| `6..14` | 8 | `sequence` | `u64` BE | `MediaObject.sequence` (monotonic per epoch; ordering metadata only, never clock). |
| `14` | 1 | `native_version` | `u8` | Unchanged native header byte 0: must be `1` (`HEADER_VERSION`). |
| `15..23` | 8 | `start_sample` | `u64` BE | Unchanged native header bytes 1..9: authoritative audio sample position (samples per channel since stream start). |
| `23..31` | 8 | `timestamp_us` | `u64` BE | Unchanged native header bytes 9..17: `floor(start_sample * 1_000_000 / sample_rate)`. |
| `31..35` | 4 | `samples_per_channel` | `u32` BE | Unchanged native header bytes 17..21: Opus frame sample count per channel. |
| `35..` | `1..=1276` | `opus_packet` | `[u8]` | Unchanged raw Opus packet (TOC byte + payload, RFC 6716 `MAX_PACKET = 1276`). |

Native protocol preservation:
- Bytes `14..` are byte-for-byte identical to `MediaObject.payload` produced by `holochain_moq_audio_transport::to_media_object`.
- The bridge never re-encodes, decodes, or mutates the native payload bytes.
- Validation (enforced on both bridge ingress and browser parser):
  - `len >= 36` and `opus_packet.len() <= 1276`.
  - `flags == 0` and `native_version == 1`.
  - `timestamp_us == floor(start_sample * 1_000_000 / sample_rate)` (exact integer arithmetic).
  - `samples_per_channel` is a valid Opus frame size for `sample_rate` (`r/400, r/200, r/100, r/50, r/25, r*3/50`).

## 6. Timestamp Units & Actual Video Relationship

Verified directly against `crates/audio/src/frame.rs`, `crates/audio-transport/src/lib.rs`, `crates/media-timeline/src/lib.rs`, and `crates/app-web/src/wire.rs`:

- **Audio clock (authoritative):** `start_sample: u64` (samples per channel since audio source started).
  - Converted to microseconds via exact non-accumulating integer arithmetic:
    `audio_source_us = floor(start_sample * 1_000_000 / sample_rate)` (Rust `u128` / TypeScript `BigInt`).
  - `MediaObject.timestamp_ms` (`timestamp_us / 1000`) is truncated transport metadata and is **never** used to compute audio time.
- **Video clock:** `MediaObject.timestamp_ms: u64` (milliseconds since video source started, forwarded unchanged on `/api/watch/video` bytes `6..14`).
  - Converted to microseconds as `video_source_us = timestamp_ms * 1000` (1 ms granularity).
- **Actual relationship in current codebase:**
  - Video (`RawVideoFrame::capture_timestamp_ms`) and audio (`AudioFrame::start_sample`) have **independent zero-based source clocks**. They do not implicitly share a wall-clock origin.
  - When the publisher supplies an explicit alignment pair `(align_audio_start_sample, align_video_timestamp_ms)` (`flags & 0x01 == 1` in `0x02`), both media map onto the shared timeline defined by `MediaTimeline::aligned`:
    - `audio_offset_us = 0`
    - `video_offset_us = floor(align_audio_start_sample * 1_000_000 / sample_rate) - align_video_timestamp_ms * 1000`
    - `audio_media_us = audio_source_us`
    - `video_media_us = video_source_us + video_offset_us`
  - Opus algorithmic lookahead: `Audio`/`Voip` profiles have 6.5 ms lookahead (`LowDelay`: 2.5 ms); decoded PCM is shifted by encoder lookahead while retaining original `start_sample`/`timestamp_us`.
  - When `has_av_alignment == 0`, no cross-medium offset is known and the client MUST NOT invent one from arrival/wall-clock time.

## 7. Sequence Identifiers

- `sequence: u64` is `MediaObject.sequence` (which equals `MediaObject.group` for audio, one Opus packet per MoQ group).
- Monotonically increasing within an `epoch`; restarts at arbitrary values on a new `epoch`.
- Used strictly for ordering, duplicate/out-of-order detection (`sequence <= last_sequence`), and loss telemetry — **never** as a timebase.
- Packets with `sequence <= last_sequence` or overlapping `start_sample < prev_start_sample + prev_samples_per_channel` within the same epoch are dropped and counted as `out_of_order`.

## 8. Watch Lifecycle

- `POST /api/watch` and `POST /api/watch/{watch_id}/stop` remain the sole watch lifecycle authority.
- `/api/watch/audio` is **presentation-only** and **opt-in on user unmute**:
  - Opening or closing `/api/watch/audio` never starts, stops, or extends the underlying watch.
  - When the viewer is muted, no `/api/watch/audio` socket is open and no audio frames are forwarded to the browser.
  - Unmuting opens `/api/watch/audio` against the already-admitted active watch; muting closes `/api/watch/audio` cleanly (`1000`).
- When the watch ends (viewer stop, publisher end, abandonment watchdog, or server shutdown), the server immediately fences and closes any open audio socket (`1000` on clean publisher end, `4001` on stop/revocation/abandonment).

## 9. Session Admission

- Holochain/MoQ session admission (Stage 14F private allowlist + Ed25519 challenge-response proof, session expiry, and pinned TLS fingerprint verification) is performed **exclusively** by the watch's transport layer (`screenshare` / `node` / `realtime`), never by `/api/watch/audio`.
- `/api/watch/audio` attaches **only** to an already-admitted, transport-pinned active watch in `AppHandle`, gated by `guard` + `WatchRegistry` bearer token.
- Native peers that lack browser audio metadata or publish video-only remain fully native-compatible; `/api/watch/audio` surfaces them cleanly as video-only via close code `4010` (`no_audio_track`) or `4011` (`missing_audio_metadata`).

## 10. Subscription Teardown

- **On mute / client close:** Forwarding task exits immediately, drops `AudioSocketGuard` (detaching only its own `audio_generation` from the `EncodedAudioQueue` and decrementing `audio_sockets_open`), cancels timers and pending writes.
- **On audio socket replacement (supersession):** A new audio socket only supersedes the previous one **after** passing `guard` + `WatchRegistry` token authentication. The old generation's oneshot cancel fires immediately; its send future is cancelled via `tokio::select!`; it attempts a bounded `4009` close frame (250 ms limit) and its `Drop` guard only detaches if `generation` is still its own.
- **On watch stop / abandonment / shutdown:** `EncodedAudioQueue` is detached/cleared, active audio socket receives `4001` (or `1000` on clean end), all audio tasks exit with zero leaked tasks or timers.

## 11. Stream Generation & Epoch Semantics

- Two distinct monotonic counters (never conflated):
  1. **`epoch: u32`** — media/transport epoch from the underlying audio subscription (`0` initially, `+1` on each transport reconnect or publisher reconfiguration). Every `0x01` packet carries its `epoch`.
  2. **`audio_generation: u64`** — server-side WebSocket connection generation for `/api/watch/audio` (`1, 2, ...`, independent of `video_socket_generation`). Delivered in `0x02` `AudioConfig`.
- **Single-consumer guarantee:** At most one audio WebSocket generation is active per watch; a newer generation fences the older one from draining `EncodedAudioQueue`.
- **Server-side queue & write bounds:**
  - `EncodedAudioQueue` enforces triple bounds (whichever is reached first):
    - **Max duration:** `160 ms` (`160_000 µs`) of queued audio
    - **Max packets:** `16` packets
    - **Max payload bytes:** `65_536` bytes (`64 KiB`)
  - Overflow policy: drop oldest `Item` packets (never dropping the latest `Config`/`Epoch` marker).
  - Pre-send age bound: any packet whose queue residence exceeds `160 ms` is dropped before send and counted under `age_expired`.
  - Per-send write deadline: `250 ms` (`AUDIO_SEND_DEADLINE`). On timeout, the generation is fenced and the socket is closed with `4012` (`audio_temporarily_unavailable`).

---

## 12. Reconnect Behaviour

- **Retry policy:** Bounded exponential backoff `[250, 500, 1000, 2000, 4000]` ms (max `5` attempts) on retryable closes (`4012`, `1006`, abnormal network drop) **only while** `ownsWatch() && unmuted`.
- **Non-retryable closes:** `1000`, `1005`, `1008`, `4001`, `4004`, `4009`, `4010`, `4011`, and HTTP `401`/`403` never auto-retry.
- **Reconnect sequence:**
  1. Increment client generation fence (invalidating any in-flight decoder/worklet callbacks).
  2. Close `AudioDecoder`, flush compressed & PCM queues, reset worklet credits.
  3. Open new `/api/watch/audio` socket with the active watch token and wait for a complete fresh `0x02` `AudioConfig` before accepting any `0x01` packet.
  4. Reset `retryCount = 0` only after at least one valid decoded PCM block is produced.
  5. On retry exhaustion, transition to `temporarily_unavailable`, leave video unaffected, and allow manual retry via Unmute.

## 13. Codec Availability & Autoplay

- **Feature detection (never UA sniffing):**
  - Require secure context (`isSecureContext !== false`), `WebSocket`, `AudioDecoder` + `EncodedAudioChunk`, and `AudioContext` + `AudioWorkletNode`.
  - Probe `AudioDecoder.isConfigSupported({ codec: 'opus', sampleRate, numberOfChannels })` (omit `description`; submit raw Opus chunks with `type: 'key'`).
  - Missing capability or unsupported config transitions to honest video-only state (`insecure_context`, `codec_unsupported`, or `worklet_unavailable`).
- **Autoplay policy:**
  - Playback starts **muted** by default.
  - Clicking Unmute calls `audioContext.resume()` synchronously inside the user gesture handler.
  - If the context remains suspended, surface retryable `autoplay_suspended` state while keeping video running.

## 14. Decoder Reset & Teardown

- **Reset triggers:** New `epoch`, changed `(sample_rate, channels, frame_duration_us)`, `AudioDecoder` error/throw, socket reconnect, mute, or watch stop.
- **Strict reset order:**
  1. Increment `decoderGeneration` fence (any late `output`/`error` callback from an older generation immediately calls `audioData.close()` and returns).
  2. Close old `AudioDecoder` (ignoring close errors).
  3. Clear compressed packet queue, post `flush` message to `AudioWorkletNode`, and reset credit counter.
  4. Reconfigure a fresh `AudioDecoder` from the validated `0x02` `AudioConfig` and re-prebuffer from fresh packets.
- **Consecutive error bound:** `MAX_CONSECUTIVE_DECODER_ERRORS = 3` -> transition to `decoder_error` (video-only, no infinite reset loop).
- **Full teardown (mute / watch stop / unmount):** Close WebSocket, cancel reconnect/telemetry timers, close `AudioDecoder`, close every pending `AudioData`, flush & disconnect `AudioWorkletNode`, close `MessagePort`, and close `AudioContext` when the owning watch ends.

## 15. Queue Capacity

- **Server (`EncodedAudioQueue`, §11):** Capped at `160 ms` duration, `16` packets, and `64 KiB` payload bytes (whichever is reached first), with `160 ms` pre-send age expiry and `250 ms` per-send write deadline.
- **Browser decode submit queue:** Capped at `<= 8` packets (`<= 160 ms`) and `<= 32 KiB`.
- **Main -> Worklet `MessagePort` backpressure:** Explicit credit pool of `8` credits (`<= 160 ms` of transferable `Float32Array` PCM blocks), or as many blocks as fill the ring when §18 has made it longer, so `MessagePort` cannot grow unbounded.
- **Worklet PCM ring buffer:** `40–60 ms` prebuffer target (default `50 ms`), `160 ms` hard ceiling. If the picture is always later than the sound, §18 raises both together, to at most `400 ms` and `510 ms`.
- **SAB / COOP-COEP assessment:** Neither `crates/app-web` nor `frontend/vite.config.ts` sets `Cross-Origin-Opener-Policy` / `Cross-Origin-Embedder-Policy` (`crossOriginIsolated === false`), so primary browser playback uses credit-bounded `MessagePort` transfers (zero `SharedArrayBuffer` requirement). A future feature-detected SAB ring may sit behind the same worklet interface if deployment headers are later added.

## 16. Queue Overflow & Discontinuities

- **Decode queue overflow:** Drop oldest pending packet and increment `packets_dropped_overflow`.
- **Worklet credit exhaustion:** Drop oldest pending PCM block (always closing `AudioData` in `finally`).
- **PCM ring overflow (`> 160 ms`):** Drop oldest queued PCM samples down toward the `50 ms` prebuffer target.
- **Overlapping / stale blocks (`block_end <= playout_sample`):** Discard and increment `packets_dropped_out_of_order`.
- **Short gaps / underruns (`<= 100 ms`):** Output zero silence, incrementing `underrun_count` and `silence_ms`.
- **Large gaps (`> 100 ms`) or prolonged underruns (`> 120 ms`):** Flush worklet ring, increment `rebuffer_count`, and re-prebuffer near the live edge.

## 17. Playback Clock

- **Resampling:** Continuous-phase resampling when source `sample_rate !== audioContext.sampleRate`.
- **Presentation anchoring:** The AudioWorklet anchors `(anchorSourceSample, anchorContextFrame)` at the exact 128-frame render quantum presentation boundary.
- **Output presentation time:**
  1. **Primary (`clock_source = "output_timestamp"`):** `AudioContext.getOutputTimestamp()` when supported and finite/monotonic — avoiding double-counting `baseLatency`, `outputLatency`, or ring fill already included in the mapping.
  2. **Fallback (`clock_source = "fallback_estimated"`):** `audioContext.currentTime - clamp(baseLatency + outputLatency, 0, 0.200)`.
  3. **Unavailable (`clock_source = "unavailable"`):** When neither provides a valid monotonic timestamp; sync falls back to video-only/unaligned presentation.

## 18. A/V Synchronisation

Honest assessment: the current native stack provides independent zero-based clocks for video (`timestamp_ms`, 1 ms granularity) and audio (`start_sample`, exact µs). True A/V sync is only possible when an explicit publisher alignment pair is supplied in `0x02`. Three explicit modes:

1. **`audio_master`:** Active **only** when `has_av_alignment == 1`, audio is playing, and `clock_source != "unavailable"`:
   - Maps both streams onto `MediaTimeline::aligned` (`audio_offset_us = 0`, `video_offset_us = floor(align_audio_start_sample * 1e6 / sample_rate) - align_video_timestamp_ms * 1000`).
   - Target alignment window: `±30 ms`.
   - Early video frame: hold for at most `200 ms`. Up to 6 frames wait at once; each is closed when painted or replaced.
   - Late video frame (`> 45 ms` behind audio clock): drop in favour of current frames (`av_video_dropped_late`), but never more than `100 ms` of video in a row, and in the main-thread player only if a newer frame is already waiting to be decoded. The picture never freezes.
   - Picture out of reach for 30 frames in a row (`> 45 ms` late, or `> 200 ms` early): move the sound by the smallest skew seen, by changing the prebuffer (`50` to `400 ms`). The worklet pauses until that much is buffered, or skips its oldest PCM. Nothing is flushed.
   - Sustained device-clock drift: bounded resampling correction within `±0.25%` (`[0.9975, 1.0025]`).
   - Epoch change: re-anchor both timelines. A new `0x02` that changes only the alignment pair re-anchors without touching the decoder or any queue; publishers send it about a second after the sound starts.
2. **`unaligned`:** Active when `has_av_alignment == 0`: audio plays smoothly on its own sample clock, video renders via `LatestFrameSlot`, and `av_skew_ms` is reported as `null` (never fabricated from arrival time).
3. **`video_only`:** Active when muted, suspended, or audio unavailable; video renders via bounded `LatestFrameSlot` unaffected by audio state.

## 19. Telemetry

Additive optional `audio?: BrowserAudioTelemetry` object on `POST /api/watch/{watch_id}/telemetry` (`BrowserTelemetryReport` / `BrowserTelemetryView`). Contains **only** bounded plain scalars and enum labels — never tokens, URLs, raw error strings, or media bytes:

- `state`: browser audio state enum (§20)
- `audio_generation`: `u64` (from `0x02`, used for generation fencing)
- `epoch`: `u32`
- `sample_rate`: `u32`, `channels`: `u8`, `output_sample_rate`: `u32`
- `clock_source`: `"output_timestamp" | "fallback_estimated" | "unavailable"`
- `sync_mode`: `"audio_master" | "unaligned" | "video_only"`
- Counters (`u64`): `packets_received`, `packets_decoded`, `packets_dropped_invalid`, `packets_dropped_old_epoch`, `packets_dropped_out_of_order`, `packets_dropped_overflow`, `decoder_errors`, `decoder_resets`, `underrun_count`, `rebuffer_count`, `av_video_held`, `av_video_dropped_late`
- Gauges (`f64` / `Option<f64>`, finite-sanitized): `silence_ms`, `buffer_fill_ms`, `resampler_ratio`, `av_skew_ms` (`null` unless `sync_mode == "audio_master"`)

## 20. Error Taxonomy & Close Codes

### HTTP Pre-Upgrade Errors (`GET /api/watch/audio`)
| HTTP Status | Condition | Client Action |
|---|---|---|
| `401 Unauthorized` | Missing `moq-watch.v1` or missing/malformed `moq-watch-token.<64-hex>` | Non-retryable `invalid_credentials` |
| `403 Forbidden` | Host/Origin guard rejection, wrong token, or no active watch grant | Non-retryable `invalid_credentials` |

### WebSocket Close Codes (`GET /api/watch/audio`)
| Close Code | Reason String | Meaning | Retryable? |
|---|---|---|---|
| `1000` | `normal` / `watch ended` | Viewer muted or publisher ended session cleanly | No |
| `4001` | `watch ended` | Active watch was stopped, abandoned, or replaced | No |
| `4004` | `no active browser watch` | No decode-free watch active on server | No |
| `4009` | `superseded by a newer audio connection` | Replaced by a newer authenticated audio socket | No (newer socket owns playback) |
| `4010` | `no_audio_track` | Session has no audio track (video-only session) | No (stay video-only) |
| `4011` | `missing_audio_metadata` | Audio track lacks valid `OpusConfig` metadata | No (stay video-only) |
| `4012` | `audio_temporarily_unavailable` | Transient transport/write stall (`250 ms` deadline) or reconnect gap | Yes (bounded backoff) |

### Browser Audio States (Exhaustive)
`muted`, `connecting`, `buffering`, `playing`, `autoplay_suspended`, `no_audio_track`, `missing_metadata`, `invalid_credentials`, `superseded`, `temporarily_unavailable`, `codec_unsupported`, `worklet_unavailable`, `insecure_context`, `decoder_error`, `protocol_error`, `watch_ended`.

---

## Deterministic Shared Rust/TypeScript Binary Test Vectors

Both Rust (`crates/app-web`) and TypeScript (`frontend/src/audio/`) tests MUST assert byte-for-byte encoding/decoding equivalence against these exact 8 vectors.

### Vector 1 — Valid `0x02` AudioConfig (Aligned, 48 kHz Stereo, 20 ms)
- **Fields:** `opcode=0x02`, `flags=0x01` (`has_av_alignment=true`), `epoch=1`, `audio_generation=2`, `sample_rate=48000`, `channels=2`, `frame_duration_us=20000`, `align_audio_start_sample=96000`, `align_video_timestamp_ms=1500`
- **Length:** 39 bytes
- **Hex:**
  `02010000000100000000000000020000bb800200004e20000000000001770000000000000005dc`
- **Expected derived timeline:** `audio_offset_us = 0`, `video_offset_us = 500000` (+500 ms).

### Vector 2 — Valid `0x02` AudioConfig (Unaligned, 48 kHz Mono, 10 ms)
- **Fields:** `opcode=0x02`, `flags=0x00` (`has_av_alignment=false`), `epoch=0`, `audio_generation=1`, `sample_rate=48000`, `channels=1`, `frame_duration_us=10000`, `align_audio_start_sample=0`, `align_video_timestamp_ms=0`
- **Length:** 39 bytes
- **Hex:**
  `02000000000000000000000000010000bb80010000271000000000000000000000000000000000`
- **Expected derived timeline:** `alignment_mode = "unaligned"` (no video offset applied).

### Vector 3 — Valid `0x01` AudioPacket (Matches `crates/audio-transport` golden test)
- **Fields:** `opcode=0x01`, `flags=0x00`, `epoch=1`, `sequence=41`, `native_version=1`, `start_sample=39360`, `timestamp_us=820000`, `samples_per_channel=960`, `opus_packet=[0xfc, 0x01, 0x02, 0x03]`
- **Length:** 39 bytes (14-byte WS envelope + 21-byte native header + 4-byte Opus payload)
- **Hex:**
  `01000000000100000000000000290100000000000099c000000000000c8320000003c0fc010203`
- **Clock check:** `floor(39360 * 1_000_000 / 48000) == 820000`.

### Vector 4 — Invalid `0x01` AudioPacket (Timestamp/Sample Clock Mismatch)
- **Fields:** Same as Vector 3, except `timestamp_us=820001` (off by +1 µs from `floor(39360 * 1e6 / 48000) = 820000`).
- **Length:** 39 bytes
- **Hex:**
  `01000000000100000000000000290100000000000099c000000000000c8321000003c0fc010203`
- **Expected:** Rejected (`timestamp_mismatch`); never submitted to decoder.

### Vector 5 — Invalid `0x01` AudioPacket (Empty Opus Payload / Truncated at 35 Bytes)
- **Length:** 35 bytes
- **Hex:**
  `01000000000100000000000000290100000000000099c000000000000c8320000003c0`
- **Expected:** Rejected (`empty_opus_payload`).

### Vector 6 — Invalid `0x01` AudioPacket (Unsupported Native Header Version `0x02`)
- **Length:** 39 bytes
- **Hex:**
  `01000000000100000000000000290200000000000099c000000000000c8320000003c0fc010203`
- **Expected:** Rejected (`unsupported_native_version`).

### Vector 7 — Invalid `0x02` AudioConfig (Unsupported Sample Rate `44100 Hz`)
- **Length:** 39 bytes
- **Hex:**
  `02000000000000000000000000010000ac440200004e2000000000000000000000000000000000`
- **Expected:** Rejected (`invalid_sample_rate`).

### Vector 8 — Invalid `0x02` AudioConfig (Non-Zero Alignment When `has_av_alignment == 0`)
- **Length:** 39 bytes
- **Hex:**
  `02000000000000000000000000010000bb800200004e2000000000000177000000000000000000`
- **Expected:** Rejected (`unexpected_alignment_fields`).
