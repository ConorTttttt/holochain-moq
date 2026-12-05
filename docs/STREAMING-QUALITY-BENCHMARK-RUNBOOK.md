# Streaming Quality & Encoder Physical Benchmark Runbook

This runbook documents how to qualify configurable streaming profiles, frame-rate enforcement,
and keyframe interval trade-offs on the native Ubuntu Wayland publisher and Windows subscriber
physical QA environment.

## 1. Prerequisites
- Both Ubuntu publisher and Windows subscriber are built from the **exact same integration commit**.
- Existing Holochain identities, installed `holochain_moq` apps, and DNA hashes are preserved.
- Verify available encoders on the publisher via:
  ```bash
  curl -s http://127.0.0.1:4480/api/capabilities | jq .
  ```
- Confirm `rav1e` is available on both platforms and check whether `svt_av1` (`libSvtAv1Enc.so.2`, 2.3.x) is available on Ubuntu.

## 2. Core Profile Qualification Matrix

For each profile below, start a real Wayland screen share via the Broadcaster Studio UI (or `POST /api/share` with `stream_config`) and record a 60-second steady-state sample from `GET /api/diagnostics` on both publisher and Windows subscriber:

| Profile ID | Target | Encoder(s) to Test | Status |
| --- | --- | --- | --- |
| `low_bandwidth` | 640×360 @ 15 FPS | `rav1e`, `svt_av1` | Core |
| `standard` *(default)* | 1280×720 @ 15 FPS | `rav1e`, `svt_av1` | Core (baseline) |
| `smooth` | 1280×720 @ 30 FPS | `rav1e`, `svt_av1` | Core |
| `high_quality` | 1920×1080 @ 30 FPS | `svt_av1` (recommended), `rav1e` | Core |
| `high_performance` | 1920×1080 @ 60 FPS | `svt_av1` (`allow_exploratory: true`) | **Exploratory only** |

### Checks per Profile
1. **Effective configuration visibility:** Verify `GET /api/state` (`share.effective_config`) and `GET /api/diagnostics` (`effective_config`) report the exact requested resolution, FPS, encoder, preset, quality value, and keyframe interval.
2. **Frame-rate enforcement:** Verify `capture_fps <= configured_fps + 0.5` and `output_fps <= configured_fps + 0.5` under continuous 60 Hz desktop motion (e.g., scrolling window or browser animation), and verify no frame duplication under a static desktop.
3. **Encoder headroom:** Record `encode_avg_ms`, `encode_p95_ms`, `encode_max_ms`, `source_dropped`, `encoder_queue_dropped`, `cpu_percent_since_last`, and `rss_mb`.
4. **Windows subscriber compatibility:** Verify Chrome and Firefox decode and display moving video at the configured `width × height` with clean refresh recovery (10/10 on `standard`).

## 3. Invalid Configuration Rejection Check
With the publisher in `ready` state, send invalid `stream_config` payloads (odd height, width not divisible by 8, `fps: 0`, `high_performance` without `allow_exploratory: true`, `svt_av1` on a host without `libSvtAv1Enc.so.2`):
- Confirm HTTP `400 Bad Request` with a clear error message.
- Confirm the Wayland permission picker does **not** open.
- Confirm `GET /api/state` remains `"ready"` with `share: null` and `effective_config: null`.

## 4. Keyframe Interval Physical Comparison (`333 ms`, `500 ms`, `1000 ms`, `2000 ms`)
At `standard` (`1280×720 @ 15 FPS`), run 60-second shares at each `keyframe_interval_ms` (`333`, `500`, `1000`, `2000`) under:
1. Static desktop (IDE / terminal)
2. Scrolling text
3. Moving video / browser animation

Record for each run:
- `bitrate_bps` & `rolling_bitrate_bps`
- `avg_keyframe_bytes`, `avg_interframe_bytes`, and keyframe byte share %
- `encode_avg_ms`, `encode_p95_ms`, `cpu_percent_since_last`, `rss_mb`
- Windows subscriber join-to-first-frame latency and browser refresh recovery duration (verifying on-demand `KeyframeRequests` keeps refresh recovery fast even at `2000 ms`).

## 5. Offline Controlled Benchmark Commands (Linux Dev Host)
```bash
# Generate controlled 10-second I420 corpora
av1-cpu-bench dump --source static-desktop --width 1280 --height 720 --fps 15 --frames 150 --out static_720p15.i420
av1-cpu-bench dump --source scrolling-text --width 1280 --height 720 --fps 15 --frames 150 --out scroll_720p15.i420
av1-cpu-bench dump --source moving-content --width 1280 --height 720 --fps 15 --frames 150 --out motion_720p15.i420

# Sweep keyframe intervals (5 = 333ms, 8 = 500ms, 15 = 1000ms, 30 = 2000ms)
for k in 5 8 15 30; do
  av1-cpu-bench rav1e --input static_720p15.i420 --unpaced --keyint $k --encoder rav1e --json
  av1-cpu-bench rav1e --input static_720p15.i420 --unpaced --keyint $k --encoder svt --json
done
```
