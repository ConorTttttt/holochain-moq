# Hardware Media Pipeline — Development Roadmap

- **Starting commit SHA:** `6bd4edbc2c391ac9c448672658c19eaa3994cf28`
- **Feature branch:** `feat/hardware-media-pipeline`
- **Initial milestone:** Reliable, CPU-efficient **1080p60** streaming on supported hardware (`4K60` is a future hardware-dependent target).

---

## Round 1 (Current — Phases 0–3 Foundation)
- Verified baseline, PR #16 / PR #20 reconciliation audit, and research-report fact-check (`docs/HARDWARE-MEDIA-BASELINE.md`).
- Vendor-extensible hardware capability discovery (`crates/codec-av1/src/hw/`).
- Runtime-loaded native `libdav1d.so.7` decoder comparison (`crates/codec-av1/src/dav1d_dl.rs`).
- Additive DRM `fdinfo` & RAPL telemetry in `crates/codec-av1/src/procstat.rs`.
- Extended `av1-cpu-bench` (`hw-probe`, `decode-bench`) and `media-bench` harnesses with backward compatibility.
- Optional Intel VA-API AV1 hardware decode experiment (`hw/vaapi_decode.rs`) + hardware-vs-software comparisons on Intel i5-12500T / UHD 770.
- SVT-AV1 2.3.x modernisation assessment.
- Phase 5 `FrameHandle` & three-tier pipeline design (`docs/HARDWARE-MEDIA-ARCHITECTURE.md`).

---

## Round 2 (Completed — `feat/hardware-media-pipeline-r2`)
- Base: `origin/feat/hardware-media-pipeline` (`e0f74779ed2d37e3c94827a7681c668fac8d1188`, PR #22 remains in draft).
- **SVT-AV1 `v4.3.0` evaluation (scratch build, full AVX2/AVX512 SIMD via scratch-local `nasm 3.01-1`):**
  - Audited breaking C-ABI changes vs `2.3.0`, confirmed undocumented dual-thread `eos_received`/`eos_sent` split persists, and **reproduced in-process multi-instance `SIGSEGV` (1/5 runs)** — keeping the `LIVE` gate mandatory.
  - Measured matched-bitrate `1080p30` & `1080p60` vs `rav1e 0.8.1` and `SVT-AV1 2.3.0`: `--rtc 0` cut sustained `1080p60 @ 4000k` CPU by **42% at p10** (`260% → 150%`) and **37% at p12** (`154% → 97%`) with 7× lower child RSS; `--rtc 1` severely undershot CBR targets on synthetic content.
  - Verified **`--rtc 1 --preset 8 --scm 1/3`** breakthrough on desktop/text (`static-desktop`: `986 → 34 kbps`, `PSNR 89.1 dB`, `SSIM 1.0000`; `scrolling-text`: `1208 → 154 kbps`, `PSNR 94.9 dB`, `SSIM 1.0000` at `44.4 fps`).
- **Offline Intel VA-API H.264 encoder prototype (`crates/codec-av1/src/hw/vaapi_h264_encode.rs`):**
  - Strictly hardware-gated (`EncSliceLP` / `EncSlice`, 0 B-frames, inline SPS/PPS on all IDRs, `AnnexBAuSplitter`, zero `MediaObject` coupling, explicit refusal without fallback).
  - Measured **`17.6–18.0%` CPU** at sustained `1080p60` (`EncSliceLP`, `0.0%` render engine, `27–35%` VDBox, `0` drops) and isolated a reproducible `iHD 26.1.2` `EncSlice` tight-CBR `scrolling-text` IDR/chroma collapse (`8.81 dB` vs `23.80 dB`).
- **Zero-copy GPU surface requirements & native `libdav1d` adoption assessment:** Added Sections 6 & 7 of `docs/HARDWARE-MEDIA-ARCHITECTURE.md`.
- **Full Round 2 measurements:** `docs/HARDWARE-MEDIA-ROUND2-BENCHMARKS.md`.

---

## Next Sprint — Round 3: In-Process `libva`, SVT-AV1 v4.3.0 Qualification & Optional `libdav1d`
1. **Reconcile PR #16 and PR #20** (external dependency — do not duplicate admission/reconnect work in media branches).
2. **In-process VA-API H.264/HEVC encoder (`crates/codec-hw`):**
   - Replace `ffmpeg` subprocess pipe with `dlopen`-loaded `libva` (`EncSliceLP`) + `VADRMPRIMESurfaceDescriptor` (`DRM_PRIME_2`) to eliminate the `~2 frame` subprocess latency (`36 ms` @ 60 fps) and most of the `17.6–21.8%` Tier 1 upload CPU.
   - Add startup `16×16` modifier probe + out-of-process `--probe-hw` guard + `EncoderControl` trait.
   - *Gate:* Requires explicit approval before changing wire codec IDs (`crates/realtime/src/media.rs`) or production default encoders.
3. **SVT-AV1 `v4.3.0` opt-in qualification:**
   - Regenerate `crates/codec-av1/src/svt/ffi.rs` (or separate `svt4`) via `tools/gen_svt_ffi/`, keeping `LIVE` gate and `2.3.x` / `rav1e 0.8.1` fallbacks.
   - Tune `--rtc 1` CBR QP ceiling/rate-control parameters to eliminate undershoot; validate `--rtc 1 --preset 8 --scm 1` on real desktop captures.
4. **Opt-in `libdav1d` in `RecoveringDecoder` / `VideoReceiver`:**
   - Add explicit `HOLOCHAIN_MOQ_AV1_DECODER=rav1d|dav1d|auto` (default `rav1d`), major-version pin (`dav1d_version()` major == `1`), and malformed-tile fuzz verification before considering `auto` default.

---

## Future Phases (Not Started in Round 1)

| Phase Area | Scope | Key Gates / Dependencies |
|---|---|---|
| **Multi-codec negotiation** | Additive codec ID in `MediaObject` framing and ephemeral session capability handshake (`AV1` HW → OS-native `HEVC`/`H.264` HW → `SVT-AV1` SW), defaulting legacy peers to AV1. | Explicit protocol-schema approval required. Patent/licensing review for H.264/HEVC (OS/driver HW APIs only; never bundle `x264`/`x265`). |
| **Phase 5 `FrameHandle` implementation** | Additive `FrameHandle` (`Cpu \| Gpu`) in `crates/video` with RAII surface lifetime guards and deterministic `download_to_cpu()` fallback; extend `DecodedFrame` / `VideoPicture` beyond luma-only. | Stable interface informed by first working `crates/codec-hw` encoder. |
| **Direct PipeWire DMA-BUF capture** | Replace `gst-launch-1.0` subprocess in `crates/screen-linux` with native `libpipewire` `SPA_DATA_DmaBuf` + explicit DRM modifier negotiation, startup `16×16` probe, and in-place `MemFd` fallback. | Wayland physical hardware testing across Intel iHD and AMD radeonsi. |
| **Browser WebCodecs Dedicated Worker + WebGPU** | Move `watchVideo.ts` binary WebSocket parsing, `VideoDecoder`, and rendering into a Dedicated Web Worker with `OffscreenCanvas`, `decodeQueueSize <= 3` cap, WebGPU `importExternalTexture` (WebGL2 fallback), and 1-frame trial decode probing. | Note: `try { ... } finally { frame.close(); }` is already present in `watchVideo.ts`. Add 60-minute VRAM soak verification (`<= 1 MiB/hr`). |
| **NVIDIA & AMD backend expansion** | `dlopen`-loaded NVENC/NVDEC (`libnvidia-encode.so.1`, `libnvcuvid.so.1`) on Linux/Windows and AMD VA-API (`radeonsi`) / AMF (`amfrt64.dll` on Windows). | Physical NVIDIA Ada/Blackwell and AMD RDNA 3/4 lab rigs. |
| **Native Windows publishing** | `crates/capture-win`: DXGI Desktop Duplication + Windows Graphics Capture hybrid-GPU fallback + `ID3D11VideoContext::VideoProcessorBlt` + WASAPI mic/loopback; expand `ci-windows.yml`. | Windows 11 single- and dual-GPU lab hardware. |
| **Native macOS publishing** | `crates/capture-macos`: ScreenCaptureKit (`IOSurface` zero-copy) + CoreAudio (TCC permission pre-flight) + Apple VideoToolbox (`HEVC`/`H.264` encode, M3+ `AV1` decode); add `ci-macos.yml`. | Apple Silicon Mac runner & physical M1/M2 + M3/M4 test pair. |
| **Vulkan Video** | Opt-in `hw-vulkan` (`ash`) backend using `VK_KHR_video_encode_*` / `decode_*` for unified Linux/Windows GPU path. | Deferred until Mesa RADV/ANV CBR/VBR rate control and intra-refresh mature. |
| **Advanced ABR & screen damage** | Dirty-rect VFR static-frame suppression (`SPA_META_VideoDamage`, `GetFrameDirtyRects`, `SCFrameStatus::Idle`), temporal SVC (`L1T2`/`L1T3`), and `nf_36b_age` backpressure into `video-adapt`. | Hardware encoder + `FrameHandle` damage metadata. |
| **Live-to-VOD Media Core integration** | Publisher-owned recording / segmented VOD handoff aligned with `design/live-recording-media-core` (PR #11). | Reconciled Sprint 3.6+ baseline and approved recording schema. |
