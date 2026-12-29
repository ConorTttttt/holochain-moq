# Hardware Media Pipeline — Repository Baseline & Audit

- **Starting commit SHA:** `6bd4edbc2c391ac9c448672658c19eaa3994cf28`
- **Source branch:** `origin/integration/sprint36-secure-audiovisual` (PR #20, draft)
- **Feature branch:** `feat/hardware-media-pipeline`
- **Remote repository:** `https://github.com/ConorTttttt/holochain-moq.git`
- **Date:** 2026-12-20
- **Status:** Round 1 complete (Phase A software baselines + Phase B live UHD 770 validation across all 3 driver states)

> All findings in this document were verified directly against source files at
> `6bd4edbc2c391ac9c448672658c19eaa3994cf28` and against the physical reference host.
> Measurements are never substituted with external vendor numbers.

---

## 1. Git Baseline & PR #16 / PR #20 Reconciliation Status

| Reference | PR | State | Head SHA | Base | Notes |
|---|---:|---|---|---|---|
| `main` | — | Default | `fba4ccf0e11b9840d1f0fa6636d5450fe56fb1e5` | — | Predates Sprint 2 media/benchmark tooling |
| `integration/sprint36-secure-audiovisual` | #20 | Open (Draft) | `6bd4edbc2c391ac9c448672658c19eaa3994cf28` | `integration/sprint25-alpha2-convergence` | Approved Round 1 baseline |
| `fix/network-admission-v2` | #16 | Open (Draft) | `1fea06ce507f09d4e581a9cadc589d316eda5652` | `integration/sprint25-alpha2-convergence` | Not yet reconciled with #20 |
| Merge-base (#16, #20) | — | Ancestor | `5139eb4bcbbf2565e156408d82f3bccb961d1d4f` | — | Verified via `git merge-base` |

### Dependency on Pending Reconciliation
- PR #16 and PR #20 are **not reconciled**. PR #20 integrates PR #16 through `5139eb4`
  (Sprint 3.6A) together with PRs #7, #8, #10, #13, #17, and #18.
- PR #16 has 5 commits after `5139eb4` (`562c279..1fea06c`) modifying only
  `crates/realtime`, `crates/node`, `crates/app-web/Cargo.toml`, `crates/app-web/src/tests.rs`,
  and `docs/network-foundations/`.
- None of those post-`5139eb4` commits touch `crates/codec-av1`, `crates/video`,
  `crates/playback`, `crates/screen-linux`, or `crates/screenshare`.
- To avoid complicating reconciliation, Round 1 modifies **only** media/benchmark crates
  (`crates/codec-av1`, `crates/screenshare`) and `docs/HARDWARE-MEDIA-*.md`.
  Protected paths (`dna/`, `dnas/`, `crates/protocol/`, `crates/realtime/`, `crates/node/`,
  root `Cargo.toml`, `Cargo.lock`) remain untouched.

### Known Baseline CI Status at `6bd4edbc`
- **PASS:** Native Windows x64 MSVC, Holochain 0.7.0 DNA & E2E, Policy/Pins/DNA Checksums,
  Static JS & React Frontend, Build `app-web` for Browser Live QA.
- **FAIL (pre-existing on PR #20):** `Non-E2E workspace tests (--locked)`, Browser Live QA
  (Chromium & Firefox two-conductor Live QA).
- **Verified unchanged DNA hashes (via `scripts/ci/verify-dna-artifacts.sh`):**
  - `moq_directory.dna`: `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY`
  - `moq_social.dna`: `uhC0kvGzdqQD0-sn5KkbXuUa38ZQ7FxnHEgvLzts9xM98AlW9V4YQ`

---

## 2. Verified Media Pipeline Audit vs. Research Report Assumptions

The attached Gemini Deep Research report inspected directory manifests and file sizes rather
than source file contents. The table below records the verified state at `6bd4edbc2c39`:

| Component | Research Report Assumption | Verified Implementation at `6bd4edbc` | Impact on Programme |
|---|---|---|---|
| **Primary encoder (`crates/codec-av1`)** | SVT-AV1 is the sole encoder; retire `rav1e` if present | **`rav1e = "=0.8.1"`** (pure Rust, `threading`) is the **only production default** (`EncoderKind::Rav1e`). `svt` is experimental, `dlopen`-loaded via `libloading 0.8`, pinned to **SVT-AV1 `(2, 3)`**, single-instance-gated (`LIVE` mutex), CRF-only. | Keep `rav1e` and SVT-AV1 2.3.x working. Do not change production defaults in Round 1. |
| **Software decoder (`crates/codec-av1/src/decoder.rs`)** | Possible C `libdav1d` with `max_frame_delay > 1` | Pure-Rust **`rav1d = "=1.1.0"`** (`bitdepth_8`), **already sets `max_frame_delay = 1` and `n_threads = 1`**, outputs **luma-only (`DecodedFrame { width, height, luma }`)**. Known upstream `rav1d 1.1.0` abort on corrupt tile data. | No `max_frame_delay` quick win in `rav1d`. Round 1 compares `rav1d` vs runtime-loaded native `libdav1d 1.5.3` vs VA-API HW decode. |
| **Frame & queue (`crates/video`)** | Unknown `VideoFrame` layout; needs bounded drop-oldest queue | **`RawVideoFrame`** is tightly packed planar 8-bit I420 (`y`/`u`/`v: Vec<u8>`, no stride/format/colourimetry/damage metadata). **`FrameQueue`** already implements bounded `push_drop_oldest` (capacity 2 in capture crates). | `FrameHandle` can wrap `RawVideoFrame` additively as `FrameBacking::Cpu` in a future phase. |
| **Linux screen capture (`crates/screen-linux`)** | Native PipeWire client ready to patch for `SPA_DATA_DmaBuf` | Uses `zbus` for `xdg-desktop-portal`, then spawns **`gst-launch-1.0`** (`pipewiresrc` / `ximagesrc`) converting to packed I420 over stdout (`fdsink fd=1`). | Direct PipeWire DMA-BUF requires a net-new native PipeWire backend (deferred beyond Round 1). |
| **Linux camera (`crates/camera-v4l/src/linux.rs`)** | Unknown pixel format / memory mode | Uses `v4l` `MmapStream` (4 buffers), hard-requires `FourCC("YUYV")`, converts `yuyv_to_i420` on CPU. | Deferred beyond Round 1. |
| **Native playback (`crates/playback/src/lib.rs`)** | Possible `wgpu` presenter | Pure trait/test-sink boundary (`VideoSink`, `AudioSink`, `MemoryVideoSink`); no platform backend, no `wgpu`; `VideoPicture` is **luma-only**. | GPU presentation deferred beyond Round 1. |
| **Adaptation (`crates/video-adapt/src/lib.rs`)** | Adapts bitrate, FPS, resolution, keyframes | Adapts **only `frame_divisor` and `keyframe_interval`** via `VideoControl`. Bitrate/quantizer/resolution are fixed at encoder creation. | Exact `EncoderControl` gap documented for future hardware encoder phase. |
| **Wire format & capabilities (`crates/realtime/src/media.rs`, `crates/protocol/src/capability.rs`)** | Assumed `capability.rs` negotiates codecs and `media.rs` may carry codec ID | `MediaObject` (`WIRE_VERSION = 1`, 26-byte header) is **codec-agnostic with no codec ID** (unknown flag bits 1–7 are rejected). `capability.rs` is **access control** (`PublishStream`, `SubscribeStream`, `ManageAccess`). | Multi-codec wire negotiation is a protocol-schema change requiring explicit approval (Phase 6). |
| **Browser video (`crates/app-web/src/wire.rs`, `frontend/`)** | Unverified chunk vs raw pixel; `FrameCanvas.tsx` assumed WebCodecs | `video_ws.rs`/`wire.rs` **already forwards raw encoded AV1 chunks** (14-byte header, `opcode 0x01`, no codec ID). `watchVideo.ts` **already uses WebCodecs `VideoDecoder` with `try { ... } finally { frame.close(); }`** (`av01.0.08M.08`), on main thread without Worker/OffscreenCanvas/WebGPU or `decodeQueueSize` cap. `FrameCanvas.tsx` is only the 32×32 synthetic luma fallback; `SubscriberVideoCanvas.tsx` is WebCodecs. | Missing `.close()` VRAM leak hazard is already mitigated in `watchVideo.ts`; Worker + OffscreenCanvas + WebGPU remain Phase 6 items. |
| **Benchmarking & telemetry** | `media_bench.rs` / `procstat.rs` schema unverified | `media_bench.rs` benchmarks `Av1Source` (capture → queue → encode) with flat `--json`. `procstat.rs` measures Linux `/proc` + Windows Win32 CPU/RSS/threads (previously lacked DRM `fdinfo` / RAPL / decoder-only bench). | Extended additively in Round 1 without breaking `regression17.sh` or `analyze_stage17*.py`. |
| **CI** | Windows viewer CI; unknown macOS runner | `ci-windows.yml` runs on `windows-2022` (Rust `1.99.0`, NASM `3.02`); `ci-pr-fast.yml` runs on `ubuntu-24.04`. No macOS runner configured. | All new Linux hardware/sysfs code is `#[cfg(target_os = "linux")]` gated with zero link-time GPU deps. |

---

## 3. Reference Hardware Environment (Pre-Driver Installation)

- **CPU:** 12th Gen Intel Core **i5-12500T** (6 cores / 12 threads)
- **RAM / Swap:** 30 GiB RAM (11 GiB available at audit), 19 GiB swap
- **OS / Kernel:** Ubuntu 26.04.1 LTS (Resolute Raccoon), Linux `7.0.0-48-generic` x86_64
- **GPU:** Intel Alder Lake-S GT1 **[UHD Graphics 770]** (`00:02.0`, `/dev/dri/card1`, `/dev/dri/renderD128`)
- **Installed media runtime libraries:**
  - `libva2` `2.23.0-1ubuntu1.1`, `libva-drm2` `2.23.0-1ubuntu1.1`, `libva-x11-2` `2.23.0-1ubuntu1.1`
  - `libvpl2` `1:2.16.0-1` (no `libmfx-gen1.2` runtime installed yet)
  - `libsvtav1enc2` `2.3.0+dfsg-1build1`
  - `libdav1d7` `1.5.3-1`
  - `libpipewire-0.3.so.0`
  - `ffmpeg` `8.0.1-3ubuntu2+esm5` (reports `vaapi`, `qsv`, `drm`, `vulkan` hwaccels)
- **Missing Intel VA-API driver packages (official Ubuntu 26.04 `resolute` repos):**
  - `intel-media-va-driver-non-free` `26.1.2+ds1-1` (`resolute/multiverse`) — recommended (`iHD_drv_video.so`, unlocks AV1 HW decode + full H.264/HEVC low-power HW encode)
  - `intel-media-va-driver` `26.1.2+dfsg1-1` (`resolute/universe`) — open-source alternative (sufficient for AV1 HW decode)
  - `vainfo` `2.22.0+ds1-2build1` (`resolute/universe`) — CLI verification utility
  - Optional for future Phase 4 QSV testing: `libmfx-gen1.2` `26.1.2-1` (`resolute/universe`)
- **RAPL power counter permissions:**
  - `/sys/class/powercap/intel-rapl:0/energy_uj` exists with mode `0400` (root-only, per CVE-2020-8694). `sample_rapl_package()` truthfully returns `None` (`null` in JSON) rather than fabricating zero.
- **Rust toolchain:** `rustc 1.99.0` / `cargo 1.99.0`

---

## 4. SVT-AV1 Modernisation Assessment

### Current State (`crates/codec-av1/src/svt/mod.rs`)
- Loaded via `libloading 0.8` (`libSvtAv1Enc.so.2`, never linked at compile time).
- Hard version pin: `SUPPORTED_VERSION = (2, 3)` (`libSvtAv1Enc.so.2.3.0` installed on host).
- Rate control: **CRF only** (no CBR / VBR / dynamic bitrate reconfiguration wired).
- Keyframes: caller-scheduled/forced (`force_key_frames`).
- Concurrency limitation: **global `LIVE` mutex limits process to 1 live encoder instance** because SVT-AV1 2.3.0 crashes intermittently with multiple concurrent instances (SIGSEGV/SIGABRT recorded in Stage 17G).
- Threading caveat: relies on **undocumented** 2.3.0 `enc_handle.c` FIFO internals for splitting `send_picture` and `get_packet` across two threads.

### Upgrade Assessment (SVT-AV1 2.3.x → 3.x / 4.x)
- **Why upgrading is valuable:** Newer stable SVT-AV1 releases (3.x/4.x, and especially 4.2/4.3 `--rtc` noted in the research report) add real-time CBR rate control, live bitrate/FPS reconfiguration, improved multi-threading, and RTC screen-content tools (IntraBC/palette coding).
- **Required work before adopting (do NOT replace 2.3.x blindly):**
  1. Regenerate C-ABI bindings via `crates/codec-av1/tools/gen_svt_ffi/` against the target version's headers (struct layout breaks across major versions).
  2. Re-audit `send_picture` / `get_packet` dual-thread safety against the new release's source/API contract.
  3. Re-test multi-instance process stability (10+ parallel/overlapping instances) before removing the `LIVE` gate.
  4. Compare speed, CPU%, rate-distortion, keyframe size, and screen-content text quality side-by-side against `rav1e 0.8.1` and SVT-AV1 `2.3.0` on the identical `av1-cpu-bench` corpus.
  5. Keep `rav1e` and SVT-AV1 `2.3.x` available until the replacement passes qualification.
- **Note on Ubuntu 26.04 packaging:** Official Ubuntu `resolute` currently ships `libsvtav1enc2` `2.3.0+dfsg-1build1`, so evaluating 3.x/4.x requires either a newer distro package or an isolated lab build loaded explicitly without disturbing the system `libSvtAv1Enc.so.2`.

---

## 5. Pre-Driver Verification & Software Baseline Results

All measurements below were executed on the reference host (`i5-12500T`, Ubuntu 26.04.1 LTS,
kernel `7.0.0-48-generic`) at commit `6bd4edbc2c391ac9c448672658c19eaa3994cf28` **before**
installing any Intel VA-API driver package. Raw JSON artifacts are saved outside git in the
session scratch directory (`round1-baselines/phase_a_results.json`).

### 5.1 Zero Hard-Linked GPU Dependencies (`readelf -d`)
Both `target/release/av1-cpu-bench` and `target/release/media-bench` report **only**:
`libgcc_s.so.1`, `libm.so.6`, `libc.so.6`, `ld-linux-x86-64.so.2` (zero `libva*`, `libdav1d*`,
`libSvtAv1Enc*`, or `libnvidia*` `DT_NEEDED` entries).

### 5.2 Truthful Pre-Driver Hardware Probe & Fallback Verification
`av1-cpu-bench hw-probe --json` (clean JSON, zero `libva info:` pollution):
- `hw_av1_decode`: `false` | `hw_av1_encode`: `false` | `recommended_av1_decoder`: `"dav1d"`
- `intel_vaapi`: `driver_init_failed` on `/dev/dri/renderD128` (`vaInitialize failed: unknown libva error (-1)`)
- `amd_vaapi_amf`: `device_missing`
- `intel_qsv`: `not_implemented` (`libvpl.so.2 present; Intel oneVPL/QSV backend deferred to Phase 4`)
- `nvidia_nvenc_nvdec`: `library_missing` (`libnvidia-encode.so.1 and libnvcuvid.so.1 not found`)
- `apple_videotoolbox`: `unsupported_platform`
- `software`: `rav1e=true`, `rav1d=true`, `svt_av1=true (v2.3.0)`, `native_dav1d=true (1.5.3)`

Decoder fallback verification on `moving-content_720p30_svt.frames`:
- `decode-bench --decoder vaapi --unpaced --json` → **exited `1`** with:
  `Error: VA-API AV1 hardware decode unavailable (driver_init_failed: vaInitialize failed: unknown libva error (-1)); refusing silent software fallback`
- `decode-bench --decoder auto --unpaced --json` → **exited `0`**, `active_decoder: "dav1d"`,
  `hw_accelerated: false`, `fallback_reason: "vaapi unavailable (driver_init_failed): vaInitialize failed: unknown libva error (-1)"`

### 5.3 Software Encoder-Only Baseline (`av1-cpu-bench rav1e --unpaced`, `keyint = fps`)

| Profile | Workload | `rav1e 0.8.1` FPS | `rav1e` kbps | `rav1e` CPU% (1-core=100%) | `SVT-AV1 2.3.0` (p10, crf35) FPS | `SVT` kbps | `SVT` CPU% |
|---|---|---:|---:|---:|---:|---:|---:|
| 640×360 @ 15 | static-desktop | 68.1 | 293 | 277% | 149.2 | 150 | 76% |
| 640×360 @ 15 | scrolling-text | 37.0 | 585 | 235% | 305.1 | 438 | 106% |
| 640×360 @ 15 | moving-content | 14.8 | 630 | 292% | 238.0 | 293 | 201% |
| 1280×720 @ 15 | static-desktop | 22.7 | 1242 | 313% | 138.1 | 659 | 272% |
| 1280×720 @ 15 | scrolling-text | 15.3 | 2304 | 276% | 121.0 | 1900 | 252% |
| 1280×720 @ 15 | moving-content | 5.3 | 1984 | 326% | 119.6 | 853 | 271% |
| 1280×720 @ 30 | static-desktop | 28.6 | 1239 | 320% | 214.6 | 659 | 278% |
| 1280×720 @ 30 | scrolling-text | 16.9 | 2280 | 280% | 173.2 | 2010 | 255% |
| 1280×720 @ 30 | moving-content | 5.2 | 2681 | 324% | 131.9 | 1257 | 265% |
| 1920×1080 @ 30 | static-desktop | — | — | — | 127.7 | 1862 | 322% |
| 1920×1080 @ 30 | scrolling-text | — | — | — | 101.3 | 4609 | 289% |
| 1920×1080 @ 30 | moving-content | 2.2 | 5657 | 324% | 62.4 | 2857 | 290% |
| 1920×1080 @ 60 | static-desktop | — | — | — | 167.0 | 1867 | 310% |
| 1920×1080 @ 60 | scrolling-text | — | — | — | 127.8 | 4644 | 285% |
| 1920×1080 @ 60 | moving-content | 2.2 | 8310 | 326% | 66.3 | 4686 | 287% |

### 5.4 Decoder-Only Software Baseline (`benchmark_scope: "decoder_only"`, Identical SVT-AV1 Bitstreams)

Every `libdav1d 1.5.3` run matched `rav1d 1.1.0` **pixel-for-pixel** (`exact_match_vs_rav1d: true`,
`max_abs_luma_diff_vs_rav1d: 0`). Note: unpaced runs loaded `--reference` raw I420 dumps for PSNR
verification, inflating reported RSS (349–927 MB); paced runs below omit `--reference` and reflect
true decoder-only RSS (21–39 MB).

**Unpaced throughput & latency:**

| Profile | Workload | `rav1d 1.1.0` (1t) | `libdav1d 1.5.3` (1t) | `libdav1d 1.5.3` (4t) | Source PSNR (dB) |
|---|---|---|---|---|---:|
| 720p30 | static-desktop | 246.6 fps (p50 0.59 ms) | 1336.2 fps (p50 0.41 ms) | 1059.8 fps (p50 0.57 ms) | 54.38 |
| 720p30 | scrolling-text | 233.7 fps (p50 0.61, p95 9.55 ms) | 532.1 fps (p50 0.44, p95 0.77 ms) | 167.5 fps (p50 0.62 ms) | 52.70 |
| 720p30 | moving-content | 33.0 fps (p50 20.50, p95 37.91 ms) | 388.2 fps (p50 2.27, p95 3.36 ms) | 173.3 fps (p50 1.39 ms) | 47.34 |
| 1080p30 | static-desktop | 182.6 fps (p50 1.15 ms) | 558.0 fps (p50 0.94 ms) | 487.4 fps (p50 1.25 ms) | 53.56 |
| 1080p30 | scrolling-text | 122.3 fps (p50 1.31, p95 28.94 ms) | 434.3 fps (p50 1.00, p95 1.87 ms) | 385.4 fps (p50 1.29 ms) | 52.80 |
| 1080p30 | moving-content | 18.7 fps (p50 48.99, p95 88.45 ms) | 169.9 fps (p50 5.51, p95 7.05 ms) | 212.5 fps (p50 3.92 ms) | 48.70 |
| 1080p60 | static-desktop | 298.7 fps (p50 1.20 ms) | 757.1 fps (p50 0.90 ms) | 592.7 fps (p50 1.25 ms) | 53.56 |
| 1080p60 | scrolling-text | 204.6 fps (p50 1.37, p95 4.06 ms) | 615.8 fps (p50 0.98, p95 1.63 ms) | 506.2 fps (p50 1.30 ms) | 53.09 |
| 1080p60 | moving-content | 20.1 fps (p50 47.86, p95 81.93 ms) | 165.9 fps (p50 5.83, p95 7.03 ms) | 243.0 fps (p50 3.87 ms) | 48.47 |

**Paced real-time decode (`moving-content`, 5 seconds, no `--reference`):**

| Profile | Decoder | Achieved / Target FPS | Drops | CPU% (1 core = 100%) | RSS (MB) |
|---|---|---:|---:|---:|---:|
| 720p30 | `rav1d 1.1.0` (1t) | 30.0 / 30 | 0 | 68.4% | 21.0 |
| 720p30 | `libdav1d 1.5.3` (1t) | 30.0 / 30 | 0 | 8.4% | 22.5 |
| 720p30 | `libdav1d 1.5.3` (4t) | 30.0 / 30 | 0 | 9.8% | 23.6 |
| 1080p30 | `rav1d 1.1.0` (1t) | **18.8 / 30** | 0 | **99.9%** | 38.2 |
| 1080p30 | `libdav1d 1.5.3` (1t) | 30.0 / 30 | 0 | 18.4% | 38.0 |
| 1080p30 | `libdav1d 1.5.3` (4t) | 30.0 / 30 | 0 | 22.0% | 39.2 |
| 1080p60 | `rav1d 1.1.0` (1t) | **20.2 / 60** | 0 | **100.0%** | 38.0 |
| 1080p60 | `libdav1d 1.5.3` (1t) | 60.0 / 60 | 0 | 34.8% | 37.8 |
| 1080p60 | `libdav1d 1.5.3` (4t) | 60.0 / 60 | 0 | 42.2% | 39.1 |

### 5.5 End-to-End Publisher Pipeline Baseline (`media-bench`, `benchmark_scope: "publisher_pipeline"`, 5 s Paced)

| Profile | Workload | Encoder | Out / Target FPS | Drops | Enc Avg / p95 (ms) | kbps | Avg KF (B) | CPU% | RSS (MB) |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|
| 720p15 | static-desktop | `rav1e` | 15.6 / 15 | 0 | 41.1 / 211.5 | 1294 | 152445 | 195% | 105 |
| 720p15 | moving-content | `rav1e` | **5.0 / 15** | 53 | 176.1 / 230.5 | 914 | 164879 | 315% | 104 |
| 720p15 | static-desktop | `svt-av1` | 15.1 / 15 | 0 | 7.8 / 58.0 | 779 | 80803 | 32% | 165 |
| 720p15 | moving-content | `svt-av1` | 15.1 / 15 | 0 | 9.1 / 37.9 | 933 | 58930 | 37% | 92 |
| 720p30 | static-desktop | `rav1e` | 28.0 / 30 | 13 | 35.9 / 45.7 | 1281 | 152517 | 313% | 115 |
| 720p30 | moving-content | `rav1e` | **5.1 / 30** | 121 | 172.1 / 235.7 | 685 | 162115 | 322% | 102 |
| 720p30 | static-desktop | `svt-av1` | 30.2 / 30 | 0 | 5.3 / 4.9 | 778 | 80804 | 43% | 170 |
| 720p30 | moving-content | `svt-av1` | 30.1 / 30 | 0 | 7.8 / 14.0 | 1339 | 59589 | 64% | 96 |
| 1080p30 | static-desktop | `rav1e` | 13.1 / 30 | 85 | 78.4 / 83.4 | 1138 | 325909 | 317% | 218 |
| 1080p30 | moving-content | `rav1e` | **2.2 / 30** | 132 | 336.1 / 508.6 | 1698 | 369467 | 326% | 202 |
| 1080p30 | static-desktop | `svt-av1` | 30.2 / 30 | 0 | 8.7 / 7.9 | 2218 | 230262 | 90% | 162 |
| 1080p30 | moving-content | `svt-av1` | 30.2 / 30 | 0 | 16.1 / 28.2 | 3046 | 129788 | 146% | 159 |
| 1080p60 | static-desktop | `rav1e` | 14.5 / 60 | 234 | 71.7 / 75.8 | 621 | 325891 | 332% | 217 |
| 1080p60 | moving-content | `rav1e` | **2.1 / 60** | 288 | 346.0 / 521.4 | 1764 | 369467 | 335% | 197 |
| 1080p60 | static-desktop | `svt-av1` | 58.7 / 60 | 15 | 6.0 / 6.9 | 1855 | 230266 | 119% | 156 |
| 1080p60 | moving-content | `svt-av1` | 60.8 / 60 | 2 | 14.9 / 28.0 | 4755 | 128900 | 274% | 156 |

### 5.6 Three-State Intel VA-API Driver Verification (UHD Graphics 770)

All three driver states were verified physically on `/dev/dri/renderD128` (`Intel UHD Graphics 770`,
Ubuntu 26.04.1 LTS `resolute`), confirming truthful capability reporting and no silent software
fallback in every state:

| Driver State | Installed Package | `vainfo` AV1 VLD | `hw-probe` `intel_vaapi` | `hw_av1_decode` | `--decoder vaapi` | `--decoder auto` |
|---|---|:---:|---|:---:|---|---|
| **1. No driver** | None | N/A | `driver_init_failed` (`vaInitialize failed: unknown libva error (-1)`) | `false` | Exits `1` | `dav1d` (`hw_accelerated: false`) |
| **2. Free DFSG** | `intel-media-va-driver 26.1.2+dfsg1-1` | **Absent** (H.264/HEVC/VP9 `VLD`+`EncSliceLP` only) | `available` | **`false`** | Exits `1` (no AV1 VLD profile) | `dav1d` (`hw_accelerated: false`) |
| **3. Non-free** | `intel-media-va-driver-non-free 26.1.2+ds1-1` | **Present** (`VAProfileAV1Profile0 : VAEntrypointVLD`, max `16384×16384`) | `available` (also adds `EncSlice`/`FEI` for H.264/HEVC/VP9) | **`true`** | Hardware decode (`hw_accelerated: true`) | `vaapi` (`hw_accelerated: true`) |

Additionally, setting `LIBVA_DRIVER_NAME=nonexistent_driver` with the non-free package installed
cleanly reproduces State 1 (`driver_init_failed`, `hw_av1_decode: false`, explicit `--decoder vaapi`
exits `1`, `--decoder auto` falls back to `dav1d` with `hw_accelerated: false` and explicit
`fallback_reason`). Neither driver package is required as an application dependency.

Full hardware vs software AV1 decode benchmark results (including 30 s sustained `1080p60` runs
and full-colour I420 correctness verification) are recorded in
[`HARDWARE-MEDIA-BENCHMARKS.md`](HARDWARE-MEDIA-BENCHMARKS.md).

### 5.7 Native Library Binding Review (ABI, Ownership & Portability)

| Module | Loaded Library | ABI / Layout Safety | Ownership & Cleanup | Portability |
|---|---|---|---|---|
| `crates/codec-av1/src/hw/vaapi.rs` | `libva.so.2`, `libva-drm.so.2` | Frozen libva 2.x constants + `const` size assert on `VaConfigAttrib` (`8` bytes); `capture_error_cb` wrapped in `std::panic::catch_unwind` to prevent unwinding across `extern "C"`. | `DisplayGuard` RAII detaches error/info callbacks before dropping `errors` (`Box<Mutex<Vec<String>>>`), and calls `vaTerminate` before closing the DRM FD. | `#[cfg(target_os = "linux")]`; non-Linux returns truthful `UnsupportedPlatform`; zero `DT_NEEDED`. |
| `crates/codec-av1/src/hw/vaapi_decode.rs` | `ffmpeg` subprocess | IVF header/frame layout unit-tested; strictly gates on `VAProfileAV1Profile0` + `VAEntrypointVLD` via `probe_vaapi()`; uses `extractplanes=y` for bit-exact `LumaOnly` output (avoiding `-pix_fmt gray` `swscale` range expansion). | `Drop` closes stdin, kills, and waits on child process to prevent zombies. | `#[cfg(target_os = "linux")]`; non-Linux fails explicitly; zero `DT_NEEDED`. |
| `crates/codec-av1/src/dav1d_dl.rs` | `libdav1d.so.7` (`1.5.3`) | Compile-time `offset_of!` / `size_of!` assertions against `rav1d::include::dav1d::*`; 512-byte trailing padding on `Dav1dSettingsPadded`/`Dav1dPicturePadded`; runtime `bpc == 8`, `layout == I420 (1)`, non-null plane, positive dimension, and negative-stride handling. | `dav1d_data_unref` always called on send path; `dav1d_picture_unref` called on every error and success path; `InnerDecoder::drop` calls `dav1d_close`. | `#[cfg(target_os = "linux")]`; non-Linux fails explicitly; pixel-exact Y/U/V unit tests vs `rav1d`; zero `DT_NEEDED`. |
