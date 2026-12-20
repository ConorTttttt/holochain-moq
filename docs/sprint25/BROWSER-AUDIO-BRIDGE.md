# Browser Audio Bridge (Deliverable B — Rust Backend)

- **Branch:** `feat/sprint25-browser-audio-bridge`
- **Canonical Contract:** `docs/sprint25/AUDIO-CONTRACT.md`
- **Scope:** Authenticated, generation-fenced, bounded browser Opus WebSocket bridge (`GET /api/watch/audio`) in `crates/app-web`, strictly separate from Alpha 2 and preserving 100% native protocol compatibility.

---

## 1. Architecture & Native Protocol Preservation

- **Route:** `GET /api/watch/audio` (registered alongside `GET /api/watch/video` in `crates/app-web/src/routes/mod.rs`).
- **Wire format (`crates/app-web/src/audio_wire.rs`):**
  - `OP_AUDIO_CONFIG` (`0x02`): fixed 39-byte big-endian frame carrying `flags` (`has_av_alignment`), `epoch: u32`, `audio_generation: u64`, `sample_rate: u32`, `channels: u8`, `frame_duration_us: u32`, `align_audio_start_sample: u64`, and `align_video_timestamp_ms: u64`. Sent strictly before any media packet on attach, reattach, epoch transition, or reconfiguration.
  - `OP_AUDIO_PACKET` (`0x01`): 14-byte big-endian envelope (`opcode=0x01`, `flags=0`, `epoch: u32`, `sequence: u64`) followed by the **byte-for-byte unchanged** native 21-byte `holochain-moq-audio-transport` payload header (`version=1`, `start_sample: u64`, `timestamp_us: u64`, `samples_per_channel: u32`) and raw Opus packet (`1..=1276` bytes, RFC 6716).
  - Validates `timestamp_us == floor(start_sample * 1_000_000 / sample_rate)` (exact `u128` arithmetic), Opus sample rate (`8/12/16/24/48 kHz`), channel count (`1 | 2`), and valid Opus frame size (`2.5/5/10/20/40/60 ms`) without ever decoding or re-encoding Opus on the server.
- **Zero DNA / `Cargo.lock` / Alpha 2 conflicts:**
  - Zero edits to `dna/`, `dnas/`, `crates/protocol/src/session.rs`, `crates/realtime/`, `frontend/`, `Cargo.toml`, or `Cargo.lock`.
  - Video-only native sessions remain 100% compatible and close `/api/watch/audio` cleanly with `4010` (`no_audio_track`).

## 2. Security, Ownership & Liveness Guarantees

- **Pre-upgrade enforcement (`crates/app-web/src/audio_ws.rs`, `ownership.rs`, `guard.rs`):**
  - Host/Origin middleware (`guard::guard`) rejects cross-origin, `Origin: null`, and non-loopback `Host` requests with `403 Forbidden` before upgrade.
  - Requires `Sec-WebSocket-Protocol` containing both `moq-watch.v1` and well-formed `moq-watch-token.<64-hex>` (`401 Unauthorized` if missing/malformed).
  - Verifies active watch ownership via constant-time SHA-256 comparison (`WatchRegistry::verify_owner`, `403 Forbidden` on wrong/stale token or no active watch).
  - Negotiates **only** `moq-watch.v1`; the token is never echoed, logged, stored in URLs, or exposed in `/api/diagnostics`.
- **Single-consumer generation fencing & supersession (`routes/mod.rs`, `audio_queue.rs`):**
  - Independent `audio_ws_open`, `audio_ws_generation`, and `audio_ws_cancel` on `Liveness`.
  - An older audio socket is superseded **only after** a new audio owner passes pre-upgrade authentication and atomic `registry.is_current(&watch_id)` verification.
  - Teardown of generation `N` (`AudioSocketGuard::drop`) can only detach generation `N` and never disturbs generation `N+1`.
- **Abandonment invariant:**
  - `WatchRegistry::verify_owner` does **not** refresh `last_owner_contact`, `audio_ws` never calls `registry.socket_disconnected`, and `spawn_abandoned_watch_watchdog` checks only `video_sockets_open() > 0 || owner_attended`. An open audio socket alone can never keep an abandoned watch alive.

## 3. Queue Bounds, Backpressure & Telemetry

- **`EncodedAudioQueue` (`crates/app-web/src/audio_queue.rs`):**
  - Triple capacity cap (whichever is reached first): `160 ms` duration, `16` packets, `64 KiB` payload bytes.
  - Drop-oldest eviction preserving `Config` / epoch markers.
  - `160 ms` pre-send age bound (`MAX_AUDIO_PACKET_AGE`) enforced before sending.
  - `250 ms` per-send WebSocket write deadline (`AUDIO_SEND_DEADLINE`), fencing stalled generations and closing with `4012` (`audio_temporarily_unavailable`).
  - Conservation invariant verified: `objects_received == objects_forwarded + discards.total() + queue_depth`.
- **Diagnostics & Telemetry (`diag.rs`, `telemetry.rs`):**
  - Additive `audio_sockets_open`, `audio_socket_generation`, and `media.audio_viewer` counters in `GET /api/diagnostics`.
  - Additive optional `audio?: BrowserAudioTelemetry` on `POST /api/watch/{watch_id}/telemetry` with allowlisted enum sanitization and strict `av_skew_ms: None` enforcement whenever `sync_mode != "audio_master"`.

## 4. Verification Results

All commands run with `--locked`, `CARGO_BUILD_JOBS=2`, zero compiler warnings, zero edits to `Cargo.lock` or DNA artifacts:

| Suite | Result | Notes |
|---|---|---|
| `holochain-moq-app-web` audio bridge tests (`audio_wire`, `audio_queue`, `audio_ws`, `tests_audio_bridge`) | **22/22 PASS** | Covers all 8 shared Rust/TS binary test vectors, triple queue bounds, 160 ms age eviction, 250 ms write deadline, Host/Origin guard, auth 401/403, `4010`/`4011`/`4009`/`4001` close codes, supersession race, abandonment watchdog, and audio telemetry sanitization. |
| `holochain-moq-app-web` full suite | **167/167 PASS** | 165/167 on initial parallel run (`open_audio_socket_does_not_prevent_abandoned_watch_cleanup` close code fixed `1000 -> 4001`; `share_stop_records_single_finalisation_timing_and_build_info` passed individually without default UDP port `4443` contention). |
| `holochain-moq-audio-transport` | **24/24 PASS** | 14 unit + 10 integration tests. |
| `holochain-moq-av-subscribe` | **9/9 PASS** | 8 unit + 1 QUIC test (3 physical hardware tests `ignored`). |
| `holochain-moq-av-reconnect` | **PASS** | `encoded_feed`, `reconnect`, `skew` all pass. |
| `holochain-moq-media-timeline` | **21/21 PASS** | 9 unit + 10 skew + 2 timeline tests. |
| Live two-conductor browser Chromium/Firefox A/V QA | **DEFERRED (Stage 4)** | Requires integrating Agent 5 (`feat/sprint25-browser-audio-bridge`) + Agent 6 (`feat/sprint25-browser-audio-playback`) + Agent 2 UI hook. |
| Physical microphone/speaker hardware QA | **HARDWARE REQUIRED** | Deferred to physical device verification. |
