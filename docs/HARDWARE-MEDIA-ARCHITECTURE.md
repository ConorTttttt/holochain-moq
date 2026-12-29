# Hardware Media Pipeline — Architecture & Design

- **Starting commit SHA:** `6bd4edbc2c391ac9c448672658c19eaa3994cf28`
- **Feature branch:** `feat/hardware-media-pipeline`
- **Status:** Round 1 design & initial implementation (zero DNA, wire-format, admission, or transport changes)

---

## 1. Design Principles

1. **Additive & reversible:** Software paths (`rav1e 0.8.1`, `rav1d 1.1.0`, optional `SVT-AV1 2.3.x`) remain intact and default until hardware backends are qualified.
2. **Zero link-time GPU dependencies:** Every optional hardware and native codec library is loaded at runtime via `dlopen` (`libloading 0.8`). Headless Linux CI, Windows, and macOS build cleanly with zero GPU packages installed (`readelf -d` verified: zero `DT_NEEDED` entries for `libva*`, `libdav1d*`, `libSvtAv1Enc*`, or `libnvidia*`).
3. **Truthful diagnostics:** Software decoding is never reported as hardware acceleration. Missing drivers, missing devices, unimplemented vendors, and unsupported platforms are distinct variants of `BackendAvailability`.
4. **Control-plane isolation:** Holochain DNAs (`moq_directory.dna`, `moq_social.dna`), `crates/protocol`, `crates/realtime`, and `crates/node` are untouched in Round 1.

---

## 2. Multi-Vendor Hardware Capability Discovery (`crates/codec-av1/src/hw/`)

The discovery interface is deliberately vendor-agnostic so Phase 4 can extract it into `crates/codec-hw` once hardware encoder requirements are proven on real hardware.

```text
probe_hardware_capabilities() -> HardwareCapabilities
├── platform: String ("linux-x86_64", ...)
├── backends: Vec<HwBackendReport>
│   ├── IntelVaApi         (probed via dlopen libva.so.2 + libva-drm.so.2 on /dev/dri/renderD*)
│   ├── AmdVaApiAmf        (classified via VA-API vendor on Linux; amfrt64.dll probe on Windows)
│   ├── IntelQsv           (dlopen probe for libvpl.so.2 / libvpl.dll; Phase 4 candidate)
│   ├── NvidiaNvencNvdec   (dlopen probe for libnvidia-encode / libnvcuvid; Phase 6)
│   └── AppleVideoToolbox  (UnsupportedPlatform off macOS; NotImplemented on macOS)
└── software: SoftwareFallbackReport
    ├── rav1e_available: true
    ├── rav1d_available: true
    ├── svt_av1_available / svt_av1_version   (dlopen libSvtAv1Enc.so.2, pinned 2.3.x)
    └── native_dav1d_available / version      (dlopen libdav1d.so.7)
```

Each `HwBackendReport` distinguishes:
- `BackendAvailability::Available`
- `BackendAvailability::LibraryMissing { detail }`
- `BackendAvailability::DeviceMissing { detail }`
- `BackendAvailability::DriverInitFailed { detail }`
- `BackendAvailability::NotImplemented { detail }`
- `BackendAvailability::UnsupportedPlatform { detail }`

Per-profile capabilities (`CodecProfileCapability`) separate `hw_encode` from `hw_decode`, record `max_width` / `max_height` from `vaGetConfigAttributes`, and cover `AV1`, `H.264`, `HEVC`, and `VP9`.

### VA-API Callback Hygiene
Before calling `vaInitialize`, `vaapi.rs` registers capturing error and quiet info callbacks (`vaSetErrorCallback` / `vaSetInfoCallback`) so `libva` diagnostics never corrupt structured `--json` CLI output, while surfacing driver error messages inside `DriverInitFailed { detail }`.

### Decoder Selection & Fallback Contract
- `RequestedDecoder::IntelVaApi`: **strictly requires** `VAProfileAV1Profile0` + `VAEntrypointVLD` on a real DRM render node; returns `Err` instead of silently falling back to software.
- `RequestedDecoder::Auto`: selects `IntelVaApi` → `NativeDav1d` → `Rav1d`, recording exact `active_backend`, `hw_accelerated: bool`, and `fallback_reason: Option<String>`.
- `RequestedDecoder::NativeDav1d` / `RequestedDecoder::Rav1d`: always report `hw_accelerated: false`.

---

## 3. Round 1 Hardware AV1 Decode Experiment (`hw/vaapi_decode.rs`)

- **Pre-flight gate:** `VaapiAv1Decoder::open()` runs `vaapi::probe_vaapi()` first and refuses to start unless `VAProfileAV1Profile0` + `VAEntrypointVLD` is genuinely advertised.
- **Zero-link-dep streaming worker:** Spawns `ffmpeg` strictly locked to `-hwaccel vaapi -hwaccel_device <render_node> -hwaccel_output_format vaapi -flags low_delay -c:v av1 -f ivf -i pipe:0`.
  - With `readback = true`: `-vf hwdownload,format=nv12 -pix_fmt gray -f rawvideo pipe:1` emits exact `width × height` luma bytes for pixel-diff and PSNR verification against `rav1d`.
  - With `readback = false`: `-f null -` measures pure GPU-resident decode without CPU pixel download.
- **Telemetry:** Exposes `child_pid()` so `av1-cpu-bench decode-bench` samples `/proc/<pid>/fdinfo/*` (`drm-engine-video` / `drm-engine-vcs`) and `/proc/<pid>/stat` (CPU% and RSS) directly on the decode worker process.
- **Future promotion:** Once Round 1 validates Intel UHD 770 AV1 decode performance and correctness, Phase 4 evaluates promoting decode/encode to in-process `libva` (`VAPictureParameterBufferAV1`) or `libvpl` (oneVPL) inside `crates/codec-hw` to eliminate subprocess pipe/IVF overhead and enable zero-copy GPU surfaces.

---

## 4. Runtime-Loaded Native `libdav1d` (`crates/codec-av1/src/dav1d_dl.rs`)

- Dynamically loads `libdav1d.so.7` (`1.5.3` on Ubuntu 26.04.1) via `libloading` with padded `#[repr(C)]` ABI structs verified against `rav1d 1.1.0`'s dav1d-compatible headers.
- Enforces `validate_access_unit()` before calling `dav1d_send_data`.
- Verified pixel-for-pixel identical (`max_abs_luma_diff == 0`) to `rav1d 1.1.0` in unit tests.
- Clearly classified as **software decoding** (`hw_accelerated: false`).

---

## 5. Phase 5 Design — GPU-Resident `FrameHandle` & Three-Tier Pipeline

> **Design only in Round 1.** Do not refactor `crates/video::RawVideoFrame` across the workspace until the first hardware encoder backend proves concrete surface and stride requirements.

### Current Baseline (`crates/video/src/frame.rs`)
`RawVideoFrame` is currently a tightly packed planar 8-bit I420 CPU buffer (`y`/`u`/`v: Vec<u8>`) with `sequence` and `capture_timestamp_ms`. `FrameQueue` already enforces bounded `push_drop_oldest` eviction.

### Proposed Additive `FrameHandle` Model
Keep `RawVideoFrame` unchanged and introduce an additive envelope alongside it:

```rust
pub enum FrameBacking {
    Cpu(RawVideoFrame),
    Gpu(Arc<dyn GpuSurface>),
}

pub struct FrameHandle {
    pub sequence: u64,
    pub capture_timestamp_ms: u64,
    pub capture_monotonic_ns: Option<u64>, // t0 for stage-decomposed latency
    pub width: u32,
    pub height: u32,
    pub pixel_format: PixelFormat,         // I420, Nv12, P010, Bgra8, Yuyv
    pub colourimetry: Colourimetry,        // BT.709 / BT.601, limited / full
    pub damage_rects: Option<Vec<DamageRect>>,
    pub backing: FrameBacking,
}

pub trait GpuSurface: Send + Sync + std::any::Any {
    fn backend_kind(&self) -> GpuBackendKind;     // DmaBuf, D3D11, IoSurface, Cuda, Vulkan
    fn dimensions(&self) -> (u32, u32);
    fn pixel_format(&self) -> PixelFormat;
    fn adapter_id(&self) -> Option<u64>;          // DRM node or DXGI LUID
    fn download_to_cpu(&self) -> Result<RawVideoFrame, VideoSourceError>;
}
```

### Cross-Platform Resource Ownership Evaluation

| Platform | Native Handle | RAII Cleanup on `Drop` | Key Pitfalls & Trade-offs |
|---|---|---|---|
| **Linux** | DMA-BUF FD(s) + explicit DRM format modifier | `F_DUPFD_CLOEXEC`-owned FD close + PipeWire buffer requeue token | Requires explicit modifier fixation (avoid modifier-less `mmap` on tiled buffers) and startup `16×16` probe (some Intel modifiers rejected by VA-API). Requires native PipeWire client replacing `gst-launch-1.0`. |
| **Windows** | `ID3D11Texture2D` (BGRA/NV12) | COM `Release()` via `windows-rs` | Hybrid laptops return `DXGI_ERROR_UNSUPPORTED` on dGPU DDA; WGC handles cross-GPU capture. Compare adapter LUID before zero-copy interop. Avoid cross-process D3D12↔D3D11 stalls. |
| **macOS** | `IOSurface`-backed `CVPixelBuffer` | `CFRelease` / `CVBufferRelease` | Direct zero-copy from ScreenCaptureKit to VideoToolbox (`H.264`/`HEVC`). No Apple Silicon hardware AV1 encode. Requires TCC Screen Recording and Microphone grants. |

### Three-Tier Media Pipeline

| Tier | Path | When Used | Trade-offs |
|---|---|---|---|
| **Tier 0** | GPU capture → GPU CSC/scale (VPP) → Hardware encode | Native Wayland DMA-BUF + VA-API VPP, Windows DXGI/WGC + D3D11 VideoProcessorBlt, macOS ScreenCaptureKit → VideoToolbox | Lowest CPU and RAM bus traffic (eliminates ~1.37 GB/s at 1080p60 and ~5.47 GB/s at 4K60); highest driver/modifier complexity. |
| **Tier 1** | CPU capture → SIMD convert / GPU upload → Hardware encode | Camera/file/synthetic sources, modifier rejection fallback, cross-adapter GPU mismatch | Immediate hardware encode offload with modest upload overhead; ideal stepping stone for Phase 4. |
| **Tier 2** | CPU capture → Software encode (`rav1e` / `SVT-AV1`) | No GPU, headless CI, driver init failure, session limit reached, explicit override | Guaranteed royalty-free portability; highest CPU load and thermal ceiling. |

### Key Trade-offs Before Refactoring
- **Queue eviction & pool starvation:** When `FrameQueue` drops an oldest `FrameHandle`, dropping its `Arc<dyn GpuSurface>` immediately returns the compositor buffer — essential for avoiding PipeWire `<3` buffer stalls.
- **Luma-only decoder/playback boundary:** Both `DecodedFrame` (`crates/codec-av1`) and `VideoPicture` (`crates/playback`) currently carry luma-only bytes. Full-colour hardware presentation requires extending them to planar YUV or `FrameHandle` additively.
- **Wire format & access control:** Multi-codec negotiation (`AV1` + `H.264`/`HEVC`) requires an explicit, approved additive protocol extension in `crates/realtime/src/media.rs` (currently `WIRE_VERSION = 1` rejects unknown flag bits) and session capability exchange — distinct from `crates/protocol/src/capability.rs` (which is access control).

---

## 6. GPU Surface Requirements for Zero-Copy Capture-to-Encode (Round 2)

Empirical Round 1 & Round 2 measurements on Intel UHD Graphics 770 quantify why Tier 0
zero-copy matters:
- **Decode side (Round 1, `1080p60`):** pure GPU-resident `vaapi --no-readback` needed **`2.4%` CPU** vs **`30.7–32.9%` CPU** with CPU readback (~90% of CPU overhead is surface download + pipe copy).
- **Encode side (Round 2, `1080p60`):** Tier 1 `h264_vaapi_lp` (`cpu-upload` via pipe + `format=nv12,hwupload`) needed **`17.6–21.8%` CPU** vs `96.6–260.0%` CPU for software AV1 — and most of that remaining `17.6–21.8%` is CPU-side I420→NV12 packing, `hwupload`, and pipe copy (`~3.1 MB/frame × 60 fps ≈ 187 MB/s` raw I420 + `~187 MB/s` NV12 staging).
- At `4K60`, raw CPU staging quadruples to **`~1.5 GB/s`** per plane format conversion, making zero-copy mandatory for low-power 4K60.

### 6.1 Linux DMA-BUF & VA-API Surface Contract
| Requirement | Specification / API | Pitfall to Avoid |
|---|---|---|
| **Import handle** | `VADRMPRIMESurfaceDescriptor` via `vaCreateSurfaces` with `VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2` | Legacy `DRM_PRIME` drops per-plane format modifiers and fails on tiled Intel buffers. |
| **Format modifiers (Intel Alder Lake)** | Negotiate explicit modifiers (`I915_FORMAT_MOD_Y_TILED_GEN12_RC_CCS`, `Y_TILED`, fallback `DRM_FORMAT_MOD_LINEAR`) via PipeWire `SPA_PROP_videoModifier` fixation | Modifier-less `mmap` reads scrambled tiles. Run a **startup `16×16` VA-API import probe** because some compositor-advertised CCS modifiers are rejected by `iHD` encode. |
| **Pixel format & CSC** | Wayland compositors commonly emit `BGRx`/`ARGB8888` (`XRGB8888`); hardware H.264/HEVC/AV1 encoders require `NV12` (8-bit) or `P010` (10-bit). Perform CSC + scaling on GPU via **VA-API VPP** (`VAProcPipelineParameterBuffer`) rather than CPU `swscale`. | Never convert `BGRx → I420 → NV12` on CPU; keep `BGRx` GPU-resident into VPP. |
| **Buffer pool & lifetime** | PipeWire `SPA_DATA_DmaBuf` pools are small (typically 3–6 buffers). Wrap each FD with `F_DUPFD_CLOEXEC` and hold the PipeWire buffer-return token inside `Arc<dyn GpuSurface>`. | Holding queued frames past pool depth stalls the compositor. Bounded `FrameQueue::push_drop_oldest` must drop the oldest `FrameHandle` immediately to requeue its buffer. |
| **Synchronisation** | Honour implicit kernel `dma_buf` reservation fences or explicit `sync_file` / `DMA_BUF_IOCTL_EXPORT_SYNC_FILE` before submitting `vaBeginPicture` / `vaEndPicture`. | Reading a compositor-written surface without waiting produces tearing/half-frame artefacts. |
| **Low-power engine** | Prefer `VAEntrypointEncSliceLP` (`low_power = true`) on Intel UHD 770. | Round 2 verified `EncSliceLP` uses **`0.0%` GPU render engine** and avoids the `iHD 26.1.2` `EncSlice` tight-CBR `scrolling-text` IDR/chroma collapse (`8.81 dB` vs `23.80 dB`). |

### 6.2 Mapping `FrameHandle` Across Platforms
| Platform | `GpuSurface` Handle | Zero-Copy Capture → CSC → Encode Path | Adapter Check |
|---|---|---|---|
| **Linux** | `VADRMPRIMESurfaceDescriptor` (DMA-BUF FDs + modifier) | Native `libpipewire` (`SPA_DATA_DmaBuf`) → VA-API VPP (`BGRx→NV12`) → `h264_vaapi` / `hevc_vaapi` `EncSliceLP` | Match `/dev/dri/renderD*` device node; fallback to Tier 1 `MemFd` upload on mismatch or probe failure. |
| **Windows** | `ID3D11Texture2D` (shared handle / keyed mutex) | DXGI DDA (or WGC on hybrid laptops) → `ID3D11VideoContext::VideoProcessorBlt` → Intel oneVPL / NVENC / AMF | Compare `DXGI_ADAPTER_DESC::AdapterLuid`; fallback to CPU staging on cross-GPU mismatch. |
| **macOS** | `IOSurface`-backed `CVPixelBuffer` | ScreenCaptureKit → VideoToolbox (`VTCompressionSession`) | Unified memory on Apple Silicon; zero adapter mismatch, requires TCC grants. |

---

## 7. Native `libdav1d` Optional Application Decoder Adoption Assessment (Round 2)

### 7.1 Evidence Summary (Round 1 Measured Data, Intel i5-12500T)
| Metric (`1080p60` `moving-content`, 30 s paced) | `rav1d 1.1.0` (1t) | `libdav1d 1.5.3` (1t) | `libdav1d 1.5.3` (4t) |
|---|---:|---:|---:|
| Sustained / target FPS | **18.95 / 60** (cannot keep up) | **60.00 / 60** | **60.00 / 60** |
| CPU% (1 core = 100%) | **99.9%** (saturated) | **45.8%** | **54.7%** |
| p50 / p95 / p99 latency (ms) | 49.64 / 87.39 / 103.31 | **6.94 / 12.00 / 24.14** | **4.51 / 6.04 / 19.23** |
| RSS (MB) | 38.8 | 38.0 | 39.3 |
| Pixel correctness vs `rav1d` | Baseline | **Bit-exact Y/U/V (`diff=0`)** | **Bit-exact luma (`diff=0`)** |

### 7.2 Integration Points & Minimal Adoption Design
1. **Where decoding actually lives:**
   - `crates/codec-av1/src/decoder.rs`: `Decoder` and `RecoveringDecoder`.
   - `crates/av-subscribe/src/lib.rs`: `VideoReceiver` wraps `RecoveringDecoder` directly (zero Holochain dependency).
   - `crates/screenshare`: consumes `VideoReceiver` / `Decoder`.
   - **Browser viewers** (`frontend/`, `watchVideo.ts`) use WebCodecs `VideoDecoder` and are **unaffected** by native `libdav1d`.
2. **Loading strategy — runtime `dlopen` (recommended) vs. compile-time linking:**
   - **Recommend keeping `dav1d_dl.rs` runtime `dlopen`** (`libdav1d.so.7` on Linux; future `dav1d.dll` / `libdav1d.7.dylib`): preserves zero mandatory native build dependencies on headless CI, Windows, and macOS, avoids `cargo` supply-chain churn, and lets the app run identically whether or not `libdav1d` is installed.
   - Add an explicit opt-in selector (e.g. `DecoderBackendChoice` / `HOLOCHAIN_MOQ_AV1_DECODER=rav1d|dav1d|auto`, keeping **`rav1d` as the default** until cross-platform qualification completes).
   - Report the active backend (`"rav1d"` vs `"dav1d"`) and `hw_accelerated: false` truthfully in diagnostics.
3. **Hostile-bitstream safety & mitigating the `rav1d 1.1.0` abort:**
   - Both backends **must** continue passing `validate_access_unit()` and enforcing `MAX_FRAME_PIXELS` (`35_651_584`) before decoding.
   - `rav1d 1.1.0` has a known upstream abort (`unwrap()` inside `extern "C"` `on_error` in single-threaded mode) on corrupted tile data. C `libdav1d 1.5.3` returns a negative error code instead of aborting — making optional `libdav1d` strictly **more resilient** to corrupt tiles *when* the input framing and ABI contract are guarded.
   - Fuzz-test `NativeDav1dDecoder` with malformed/truncated OBUs and corrupt tile payloads before making `auto` prefer `dav1d` over `rav1d` in production.
4. **ABI / layout hardening & cross-platform packaging:**
   - `dav1d_dl.rs` already asserts `offset_of!` / `size_of!` at compile time against `rav1d`'s C-compatible structs, adds 512-byte trailing padding, handles negative strides, and validates `bpc == 8`, `layout == I420 (1)`, non-null planes, and positive dimensions.
   - Add an explicit **major-version check** (`dav1d_version()` major == `1`) before calling `dav1d_open`, matching `svt/mod.rs`'s version-pin discipline.
   - **Threading & latency:** `n_threads = 1, max_frame_delay = 1` already hits `60/60 fps` at `45.8%` CPU (`1080p60`) with minimal RSS and 1-in/1-out zero-delay semantics; reserve `n_threads = 2–4` for higher-resolution or heavy-grain streams where `p50` latency matters more than CPU%.
   - **Colour boundary:** `DecodedFrame` is currently luma-only; `decode_i420()` is already implemented additively on both `Decoder` and `NativeDav1dDecoder` for full-colour native playback when `crates/playback::VideoPicture` is extended.
   - **Packaging:** Ubuntu 26.04 ships `libdav1d7 1.5.3-1` in `main`; Windows/macOS installers can ship an optional signed `dav1d.dll`/`libdav1d.7.dylib` alongside the binary, falling back seamlessly to `rav1d 1.1.0` if absent.
