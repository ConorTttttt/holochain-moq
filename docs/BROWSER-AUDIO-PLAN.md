# Browser Audio Integration Plan (Opus over Authenticated WebSocket)

## 1. Current State Audit

- **Native Rust Audio Plane (Complete & Tested):**
  - `crates/audio`: Codec-independent `AudioFrame` / `AudioFrameSource` with authoritative sample clock (`start_sample`, `timestamp_us = floor(start_sample * 1e6 / sample_rate)`).
  - `crates/codec-opus`: Pure-Rust Opus encoder/decoder + bounded PLC (`unsafe-libopus`).
  - `crates/audio-transport`: Publishes on MoQ track `AUDIO_TRACK = "audio"`, 1 packet per MoQ group, `random_access = true`, 21-byte payload header (`version:u8 = 1`, `start_sample:u64 BE`, `timestamp_us:u64 BE`, `samples_per_channel:u32 BE`) + raw Opus bytes.
  - `crates/av-subscribe` & `crates/av-reconnect`: Independent video + audio subscriptions; `crates/media-timeline` computes signed A/V skew from media clocks without wall-clock arrival time.
- **Browser WebSocket Bridge (`crates/app-web/src/video_ws.rs` + `wire.rs`):**
  - Currently carries **AV1 video only** (`OP_MEDIA = 0x01`, `OP_EPOCH_STARTED = 0x02`) over `/api/watch/video`, authenticated via `Sec-WebSocket-Protocol: moq-watch.v1, moq-watch-token.<token>`.
  - `crates/screenshare` / `crates/app` currently start video-only browser watches (`start_watch_encoded`); no encoded audio queue is exposed to `app-web` yet.
  - Browser mic metering in `frontend/src/engine/webcodecs.ts` is strictly browser-local `AnalyserNode` input metering and does NOT transmit or play Opus audio.

## 2. Preserving Existing Wire Contracts

1. **Zero changes to MoQ/QUIC media wire format:** `crates/audio-transport`'s 21-byte header + Opus payload on track `"audio"` remains untouched.
2. **Additive browser WebSocket framing (Option A — separate authenticated audio socket, preferred):**
   - Keep `/api/watch/video` (`0x01`, `0x02`) 100% unchanged so existing `crates/app-web/src/static/video.js` and all 98 static JS tests remain unaffected.
   - Add an authenticated sibling endpoint `GET /api/watch/audio` reusing the exact same `guard.rs` Host/Origin check and `ownership.rs` watch-token subprotocol (`Sec-WebSocket-Protocol: moq-watch.v1, moq-watch-token.<token>`).
   - Binary frame opcodes on `/api/watch/audio`:
     - `0x02` `EpochStarted`: `[0x02, epoch:u32 BE]` — signals reconnect/decoder reset.
     - `0x03` `AudioConfig`: `[0x03, sample_rate:u32 BE, channels:u8, frame_samples:u16 BE]` — sent once per epoch before audio frames so WebCodecs `AudioDecoder` configures cleanly.
     - `0x04` `AudioMedia`: `[0x04, epoch:u32 BE, start_sample:u64 BE, timestamp_us:u64 BE, samples_per_channel:u32 BE, opus_payload...]` — carries the exact `audio-transport` sample clock without ms truncation!

## 3. Rust Application & `app-web` Integration Steps

1. **`crates/app`:** Add optional `EncodedAudioQueue` (bounded drop-oldest, e.g. 64 packets ≈ 1.28 s at 20 ms/packet, ~256 KiB cap) alongside `EncodedVideoQueue` when a session advertises an audio track (`App::encoded_audio_queue()`).
2. **`crates/app-web/src/audio_ws.rs`:**
   - Mirror `video_ws.rs`: verify `watch_token` BEFORE WebSocket upgrade, register a single active audio socket generation per watch (superseding stale tabs), drain `EncodedAudioQueue` every 10 ms with `SEND_STALL_LIMIT = 10s`.
   - Close with `4004` if the watched session has no audio track (explicitly surfaced as "Video-only session" in the UI, never an error).
3. **No Holochain calls on audio path:** Audio subscription uses the same already-verified pinned QUIC/MoQ session (`crates/holochain-e2e/tests/boundaries.rs` invariant preserved).

## 4. Browser Playback & Buffering Architecture

1. **Decode path:**
   - Primary: WebCodecs `AudioDecoder` configured with `{ codec: 'opus', sampleRate, numberOfChannels }` fed `EncodedAudioChunk({ type: 'key', timestamp: timestamp_us, data: opus_payload })`.
   - Capability detection: `AudioDecoder.isConfigSupported({ codec: 'opus', ... })`; if unsupported (or `AudioContext` autoplay-blocked), surface explicit "Audio unavailable / Click to unmute" UI state — never silent failure.
2. **Jitter buffer & `AudioWorklet` playback:**
   - Dedicated `AudioWorkletProcessor` backed by a bounded ring buffer (target prebuffer 40–60 ms, max 160 ms, drop-oldest on overflow, silence-fill + short crossfade on underrun).
   - Reset ring buffer cleanly on `OP_EPOCH_STARTED` (`0x02`) and on `stop()` / tab unmount.
3. **A/V Synchronization (`MediaTimeline` alignment):**
   - Audio sample clock (`start_sample / sample_rate`, adjusted by `AudioContext.outputLatency` + ring-buffer fill) is the master playback clock.
   - Video renderer compares decoded `VideoFrame.timestamp` (`timestamp_ms * 1000`) against the established audio timeline offset:
     - Within `±30 ms`: present normally.
     - Video early (`> +30 ms`): hold in `LatestFrameSlot` until audio clock catches up (up to 150 ms cap).
     - Video late (`< -45 ms`): present latest frame immediately (drop superseded frames).
   - Never derive sync from WebSocket packet arrival time or `Date.now()`.

## 5. Verification Plan

- Rust unit tests for `audio_ws` framing, token auth (401/403), bounded queue drop-oldest, and epoch reset.
- Browser JS unit tests for binary `0x02`/`0x03`/`0x04` parsing, ring-buffer overflow/underrun, autoplay unlock, and A/V skew decision logic.
- Two-conductor E2E test with synthetic AV1 + synthetic Opus confirming decoded audio samples + bounded A/V skew in Chrome and Firefox.
