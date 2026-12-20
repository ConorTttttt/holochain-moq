# Browser Opus Playback & Synchronisation — Sprint 2.5 (Deliverable B)

- **Branch:** `feat/sprint25-browser-audio-playback`
- **Shared Contract:** `docs/sprint25/AUDIO-CONTRACT.md` (co-authored with Agent 5)
- **Scope:** Isolated, reusable browser-side Opus WebCodecs decoding, `AudioWorklet` playout, output-clock estimation, honest 3-mode A/V synchronisation, and typed integration hooks for `VideoPlayerStage` (`audioControlsSlot`).

---

## 1. Module Architecture

All playback logic is isolated under `frontend/src/audio/` with zero edits to Rust transport, Holochain DNAs, or Agent 2's UI redesign components:

| Module | Responsibility |
|---|---|
| `frontend/src/audio/wire.ts` | Big-endian parser/encoder for `0x02` `AudioConfig` (39 B) and `0x01` `AudioPacket` (14 B envelope + unchanged 21 B native `audio-transport` header + `1..=1276` B raw Opus). Exact `BigInt` `floor(start_sample * 1_000_000 / sample_rate)` clock validation and `MediaTimeline::aligned` offset math. |
| `frontend/src/audio/capabilities.ts` | Feature-detection probe (no UA sniffing) for secure context, `WebSocket`, `AudioDecoder` + `EncodedAudioChunk`, `AudioContext` + `AudioWorkletNode`, and `AudioDecoder.isConfigSupported({ codec: 'opus', sampleRate, numberOfChannels })` (raw Opus, omitting `description`). |
| `frontend/src/audio/resampler.ts` | Continuous-phase planar Float32 PCM resampler for source-to-output sample-rate conversion (e.g., 48 kHz -> 44.1 / 96 kHz) and bounded `±0.25%` (`[0.9975, 1.0025]`) clock-drift slewing. |
| `frontend/src/audio/workletProcessor.ts` | `PcmPlayoutRing` (pure deterministic playout ring) + self-contained `WORKLET_PROCESSOR_SOURCE` (`AudioWorkletProcessor`) enforcing `40–60 ms` prebuffer (`50 ms` default), `160 ms` hard max PCM cap, `≤ 100 ms` silence fill, `> 100 ms` gap / `> 120 ms` underrun rebuffer, stale block discard, and exact 128-frame `(sourceSamplePos, contextFrameIndex)` presentation-boundary anchoring. |
| `frontend/src/audio/playbackClock.ts` | `estimateAudibleAudioUs`: primary `AudioContext.getOutputTimestamp()` (without double-counting `baseLatency`/`outputLatency`/ring fill), bounded `currentTime - clamp(baseLatency + outputLatency, 0, 200ms)` fallback, and `unavailable` mode when timing is invalid or suspended. |
| `frontend/src/audio/avSync.ts` | `AvSynchronizer`: honest 3-mode A/V sync (`audio_master`, `unaligned`, `video_only`). |
| `frontend/src/audio/watchAudio.ts` | `WatchAudioController`: opt-in `/api/watch/audio` WebSocket (`moq-watch.v1`, `moq-watch-token.<64-hex>`), generation-fenced `AudioDecoder`, bounded submit queue (`≤ 8` packets / `≤ 32 KiB`), credit-gated `MessagePort` worklet bridge (`8` credits), bounded reconnect (`[250, 500, 1000, 2000, 4000]` ms), full teardown, and `BrowserAudioTelemetry`. |
| `frontend/src/audio/hooks.ts` | Minimal typed React hook (`useWatchAudio`) and `WatchAudioControlsProps` for Stage 4 wiring into Agent 2's `VideoPlayerStage` (`audioControlsSlot`). |

Additive API edits:
- `frontend/src/api/types.ts`: `BrowserAudioState`, `BrowserAudioTelemetry`, optional `audio?: BrowserAudioTelemetry | null` on `BrowserTelemetryReport`.
- `frontend/src/api/realBackendClient.ts`: `audioWebSocketUrl()` returning `/api/watch/audio`.
- `frontend/package.json`: 1-line `"test"` script update adding `src/audio/*.test.ts` (zero dependency changes).

---

## 2. SharedArrayBuffer (SAB) & COOP/COEP Assessment

Neither `crates/app-web` nor `frontend/vite.config.ts` sets `Cross-Origin-Opener-Policy: same-origin` + `Cross-Origin-Embedder-Policy: require-corp` / `credentialless`. Consequently `globalThis.crossOriginIsolated` is `false` and `SharedArrayBuffer` is unavailable in default builds.

Deliverable B therefore uses a **credit-bounded `MessagePort` transport** (`8` credits = `≤ 160 ms` in-flight, transferring `Float32Array` channel buffers) combined with:
1. Bounded WebCodecs submit queue (`≤ 8` packets and `≤ 32 KiB`), and
2. Bounded `AudioWorkletProcessor` PCM ring (`50 ms` prebuffer, `160 ms` max).

This guarantees bounded memory and end-to-end latency without weakening or altering global COOP/COEP headers. `capabilities.ts` still reports `crossOriginIsolated` and `sabAvailable` so a future deployment with COOP/COEP can adopt an SPSC SAB ring behind the same transport boundary.

---

## 3. Honest A/V Synchronisation

- **`audio_master`** (active ONLY when `0x02` sets `has_av_alignment = 1`, audio is playing, and `clock_source !== 'unavailable'`):
  - Maps video via `MediaTimeline::aligned`: `video_offset_us = floor(align_audio_start_sample * 1e6 / sample_rate) - align_video_timestamp_ms * 1000`.
  - `±30 ms` presentation target band; early video held in 1-frame slot up to `150 ms`; late video `> 45 ms` dropped and counted.
  - Sustained device-clock drift slewed via `±0.25%` (`[0.9975, 1.0025]`) continuous-phase resampling; errors `> 150 ms` or epoch discontinuities trigger rebuffer + re-anchor.
- **`unaligned`** (when `has_av_alignment == 0`): Audio plays on its own sample clock; video presents immediately via `LatestFrameSlot`; `av_skew_ms` is reported as `null` (never fabricated from arrival time).
- **`video_only`** (when muted, suspended, unsupported, or unavailable): Video runs uninterrupted with bounded `LatestFrameSlot` presentation.

---

## 4. Security & Teardown Guarantees

- Watch bearer token is sent solely via `Sec-WebSocket-Protocol: ['moq-watch.v1', 'moq-watch-token.<64-hex>']` from memory; never placed in URLs, logs, or `BrowserAudioTelemetry`.
- Audio is muted by default and opt-in via user gesture (`AudioContext.resume()` synchronously inside click handler).
- Every `AudioData` is closed in a `finally` block (including stale-generation callbacks from closed decoders).
- `dispose()` closes the WebSocket, cancels retry timers, closes `AudioDecoder`, flushes & disconnects `AudioWorkletNode`, closes its `MessagePort`, revokes the Blob URL, and closes `AudioContext`.

---

## 5. Verification Matrix

| Check | Status | Evidence |
|---|---|---|
| Shared Rust/TS binary test vectors (`wire.test.ts`, Vectors 1–8) | **PASS** | `npm test` (`tsx --test`) — 11/11 tests in `wire.test.ts` |
| Controller lifecycle, auth, backpressure, close codes, teardown (`watchAudio.test.ts`) | **PASS** | `npm test` — 7/7 tests in `watchAudio.test.ts` |
| Simulated-clock resampler, playout ring, clock, A/V sync (`avSync.test.ts`) | **PASS** | `npm test` — 9/9 tests in `avSync.test.ts` |
| Full frontend unit suite (`npm test`) | **PASS** | 90/90 tests across 19 suites |
| TypeScript strict check (`npm run typecheck`) | **PASS** | `tsc --noEmit` — 0 errors |
| Production bundle (`npm run build`) | **PASS** | `vite build` succeeded |
| Static browser JS regression (`crates/app-web/src/static/*.test.js`) | **PASS** | Verified via `node --test` |
| Live two-conductor AV1 + Opus Chromium/Firefox QA against Agent 5 bridge | **DEFERRED (Stage 4)** | Requires merging Agent 5 (`feat/sprint25-browser-audio-bridge`) + Agent 6 branches on reserved ports `14460–14469` |
| Physical speaker/microphone hardware audio-device QA | **HARDWARE REQUIRED** | Deferred to physical QA environment |
