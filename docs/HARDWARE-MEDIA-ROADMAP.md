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

## Next Sprint — Phase 2/4: First Hardware Encoder & SVT-AV1 Modernisation
1. **Reconcile PR #16 and PR #20** (external dependency — do not duplicate admission/reconnect work in media branches).
2. **Prototype first hardware encoder (`crates/codec-hw`):**
   - Start on available physical hardware: Intel UHD 770 VA-API (`H.264` / `HEVC` low-power `VAEntrypointEncSliceLP`) and/or Intel oneVPL (`libvpl.so.2` + `libmfx-gen1.2`), keeping `dlopen` loading and zero CI GPU dependencies.
   - Enforce strict ultra-low-latency profile: **0 lookahead, 0 B-frames, 1–2 frame VBV**, inline SPS/PPS or Sequence Header OBU on every keyframe aligned to MoQ Group boundaries.
   - Add out-of-process startup probe (`--probe-hw`, bounded timeout) so driver segfaults never take down the Holochain conductor.
   - Keep `crates/video-adapt` wired through a clean `EncoderControl` trait supporting dynamic bitrate, FPS, and forced-IDR requests.
   - *Gate:* Requires explicit approval before changing wire codec IDs (`crates/realtime/src/media.rs`) or production default encoders.
3. **Qualify newer stable SVT-AV1 (3.x / 4.x `--rtc`):**
   - Regenerate `crates/codec-av1/src/svt/ffi.rs` via `tools/gen_svt_ffi/` in an isolated branch/feature.
   - Re-verify dual-thread FIFO safety and multi-instance process stability.
   - Benchmark speed, CPU%, VMAF/PSNR, keyframe sizes, live bitrate adaptation, and screen-content text quality against `rav1e 0.8.1` and SVT-AV1 `2.3.0`.
   - Keep `rav1e` and SVT-AV1 `2.3.x` until qualified.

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
