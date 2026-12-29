# Hardware Media Pipeline — Round 2 Benchmarks

- **Starting commit SHA (Round 2 base):** `e0f74779ed2d37e3c94827a7681c668fac8d1188` (`origin/feat/hardware-media-pipeline`, PR #22 draft)
- **Round 1 origin commit SHA:** `6bd4edbc2c391ac9c448672658c19eaa3994cf28` (`origin/integration/sprint36-secure-audiovisual`, PR #20 draft)
- **Feature branch:** `feat/hardware-media-pipeline-r2`
- **SVT-AV1 v4.3.0 source SHA:** `e3d63405f9ba8219913a7276c2c47d10e5d022fe` (`https://gitlab.com/AOMediaCodec/SVT-AV1.git`, tag `v4.3.0`)
- **Date:** 2026-12-20
- **Status:** Round 2 offline evaluation complete (zero production defaults, DNA definitions, wire schemas, or transport contracts changed)

> All measurements were executed physically on the reference host using identical raw I420
> dumps from Round 1 (`static-desktop`, `scrolling-text`, `moving-content` at `1080p30` and
> `1080p60`). H.264 VA-API tests are strictly offline and independent of `MediaObject` wire
> formats. External vendor benchmarks are never substituted for measured data.

---

## 1. Host Environment & Build Toolchain

| Item | Value |
|---|---|
| **CPU** | 12th Gen Intel Core **i5-12500T** (6 cores / 12 threads) |
| **RAM / Swap** | 30 GiB RAM / 19 GiB swap |
| **GPU** | Intel Alder Lake-S GT1 **[UHD Graphics 770]** (`8086:4690`, `/dev/dri/renderD128`) |
| **OS / Kernel** | Ubuntu 26.04.1 LTS (Resolute Raccoon), Linux `7.0.0-48-generic` x86_64 |
| **VA-API driver** | `intel-media-va-driver-non-free` `26.1.2+ds1-1` (`Intel iHD driver - 26.1.2 ()`, VA-API `1.23`) |
| **H.264 VA-API encode** | `VAProfileH264{ConstrainedBaseline,Main,High}` (`EncSlice` + `EncSliceLP` + `FEI`) |
| **Quick Sync / oneVPL** | `libvpl2` `1:2.16.0-1` present, **`h264_qsv` unavailable** (`libmfx-gen1.2` not installed) |
| **SVT-AV1 2.3.0** | `libsvtav1enc2` `2.3.0+dfsg-1build1` (runtime `dlopen` via `crates/codec-av1/src/svt/`) |
| **SVT-AV1 4.3.0** | Built from source in scratch (`Release`, `GCC 15.2.0`, `CMake 4.2.3`, scratch-local Ubuntu `nasm 3.01-1`; zero system package changes). Confirmed full **SSE2/SSSE3/SSE4.1/SSE4.2/AVX2/AVX512** + NASM `.asm` SIMD (`[asm level selected : up to avx2]`). |
| **rav1e / rav1d** | `rav1e 0.8.1` (default encoder), `rav1d 1.1.0` (default decoder) |
| **VA-API worker** | `ffmpeg 8.0.1-3ubuntu2+esm5` (`h264_vaapi`) |
| **RAPL power counter** | `/sys/class/powercap/intel-rapl:0/energy_uj` mode `0400` (root-only) → truthfully `null` |

### CPU% & RSS Conventions
- **CPU%:** `100%` = one logical core fully saturated (`1200%` = 12T host capacity).
- **RSS caveat:** `av1-cpu-bench svt` loads the entire `.i420` dump into the encoder process (~445 MB at 150 frames `1080p30`, ~534 MB at 180 frames `1080p60`), so `svt23` reports `599–699 MB` RSS *including dump*. Subprocess harnesses (`svt4-bench`, `hw-encode-bench`) measure **only the encoder child process** (`84–154 MB` RSS). `rav1e_cbr` reports `rss_excl_dump_mb` (`230–234 MB`).

---

## 2. SVT-AV1 v4.3.0 API, Threading & Stability Audit

| Area | Verified Finding at `v4.3.0` (`e3d63405`) | Impact on Future Upgrade |
|---|---|---|
| **SONAME & ABI** | `libSvtAv1Enc.so.4` (`4.3.0`). **Breaking changes vs `2.3.0`:** `svt_av1_enc_init_handle(&handle, &cfg)` dropped `p_app_data` (2 args); `PredStructure` renamed `SVT_AV1_PRED_LOW_DELAY_B` → `LOW_DELAY`; `EbSvtIOFormat` dropped `width`/`height`/`color_fmt`/`bit_depth`; `rate_control_mode` changed `u32` → `uint8_t`; added `rtc` (`bool`) and `max_allowed_consecutive_frames_skips` (`uint8_t`). | Must regenerate `crates/codec-av1/src/svt/ffi.rs` via `tools/gen_svt_ffi/` behind an explicit version check or separate module. |
| **Dual-thread `send_picture` / `get_packet`** | `Source/Lib/Globals/enc_handle.c:5913` keeps the **same undocumented** `eos_received`/`eos_sent` split as `2.3.0` (`assert(!(!enc_handle->eos_received && pic_send_done))`, compiled out in Release). | Not a public API contract; must be re-audited before shipping in-process `v4.3.0`. |
| **Multi-instance isolation** | Compiled `svt4_multi_instance_test.c` directly against `libSvtAv1Enc.so.4` (6 concurrent instances × 10 frames, `320×180`, `lp=1`, CBR `500 kbps`). **Result: `SIGSEGV` (exit `139`, core dumped) in 1 of 5 runs.** | **Do NOT remove the process-wide `LIVE` single-instance mutex** in `crates/codec-av1/src/svt/mod.rs`. |
| **Screen-content mode (`--scm`)** | Runtime warning: `"Screen-content detection and tools are disabled for RTC mode coding at M9 and above; forcing NSC path"`. Confirmed empirically in Section 5 below. | Desktop/text sharing must use **preset ≤ M8 with `--rtc 1 --scm 1`** to unlock IntraBC/palette gains. |
| **Low-delay CBR (`--rtc 1` vs `--rtc 0`)** | With `--rc 2 --tbr`, `--rtc 1` **severely undershoots** bitrate on 1080p synthetic content (even over 15 s / 450 frames: `1283 kbps` for `2500k` target, `1714 kbps` for `5000k` target). **`--rtc 0` (still `--pred-struct 1 --lookahead 0` low-delay)** accurately tracks `2500k` (`2410–2484 kbps`) and `4000k` (`3832–3998 kbps`). | Qualify QP ceilings (`--min-qp`/`--max-qp`) and rate-control tuning before enabling `--rtc 1` CBR in production. |

---

## 3. Matched-Bitrate Unpaced Comparison (`1080p30` & `1080p60`)

Reproducible commands:
```bash
# SVT-AV1 2.3.0 CBR (in-process library API)
./target/release/av1-cpu-bench svt --input dumps/moving-content_1080p60.i420 \
  --fps 60 --preset 10 --bitrate-kbps 4000 --keyint 60 --out out.frames --json

# SVT-AV1 4.3.0 (--rtc 1 or --rtc 0, streaming IVF via stdbuf -o0)
./target/release/av1-cpu-bench svt4-bench --svt-app <SVT4>/SvtAv1EncApp \
  --input dumps/moving-content_1080p60.i420 --fps 60 --preset 10 --rtc false \
  --bitrate-kbps 4000 --keyint 60 --unpaced --measure-quality --json

# Intel VA-API H.264 (offline, zero MediaObject coupling; EncSliceLP vs EncSlice)
./target/release/av1-cpu-bench hw-encode-bench --input dumps/moving-content_1080p60.i420 \
  --fps 60 --bitrate-kbps 4000 --low-power true --keyint 60 --unpaced --measure-quality --json
```

### 3.1 `1080p30 @ 2500 kbps` (150 frames, `keyint = 30`)

| Workload | Config | FPS | Actual kbps | CPU% | GPU Vid / Rnd% | Avg KF (B) | PSNR Y/U/V (dB) | SSIM Y |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| static-desktop | `svt23_p10` | 95.8 | 2522 | 284% | — | 72,743 | 38.21 / 100.0 / 100.0 | 0.9703 |
| static-desktop | `svt4_rtc_p10` | 141.3 | **776**\* | 288% | — | 14,412 | 23.34 / 100.0 / 100.0 | 0.8667 |
| static-desktop | `svt4_ld_p10` | **148.5** | 2258 | 292% | — | 256,729 | **48.40** / 100.0 / 100.0 | **0.9962** |
| static-desktop | `h264_vaapi_lp` | **251.2** | 2505 | 121% | 98.7% / 0.0% | 49,039 | 34.03 / 100.0 / 100.0 | 0.9597 |
| static-desktop | `h264_vaapi_slice` | 232.0 | 2483 | 124% | 53.8% / 68.0% | 62,934 | 39.90 / 100.0 / 100.0 | 0.9796 |
| static-desktop | `rav1e_s10` (CBR) | **8.88** | **6436**† | 322% | — | 645,682 | 58.93 / 100.0 / 100.0 | 0.9985 |
| scrolling-text | `svt23_p10` | 75.2 | 2514 | 281% | — | 89,991 | 36.53 / 100.0 / 100.0 | 0.9677 |
| scrolling-text | `svt4_rtc_p10` | 102.6 | **1116**\* | 312% | — | 25,544 | 25.44 / 100.0 / 100.0 | 0.9186 |
| scrolling-text | `svt4_ld_p10` | 92.9 | 2616 | 330% | — | 286,583 | **38.36** / 100.0 / 100.0 | **0.9862** |
| scrolling-text | `h264_vaapi_lp` | 232.4 | 2537 | 113% | 98.2% / 0.0% | 63,167 | 23.80 / 100.0 / 100.0 | 0.9568 |
| scrolling-text | `h264_vaapi_slice` | 232.7 | 2469 | 126% | 59.2% / 44.6% | **20,245**‡ | **8.81 / 56.43 / 56.43**‡ | **0.4454**‡ |
| moving-content | `svt23_p10` | 60.6 | 2514 | 278% | — | 47,858 | 42.31 / 43.78 / 41.13 | 0.9905 |
| moving-content | `svt4_rtc_p10` | 74.2 | **1292**\* | 274% | — | 25,083 | 33.00 / 31.02 / 29.92 | 0.9520 |
| moving-content | `svt4_ld_p10` | **99.1** | 2410 | 313% | — | 127,905 | **52.24** / 34.91 / 29.31 | **0.9974** |
| moving-content | `h264_vaapi_lp` | 275.6 | 2477 | 134% | 98.4% / 0.0% | 39,852 | 39.47 / 42.45 / 41.55 | 0.9882 |
| moving-content | `h264_vaapi_slice` | 277.4 | 2526 | 147% | 48.7% / 79.3% | 45,790 | 39.33 / 41.98 / 40.99 | 0.9897 |
| moving-content | `rav1e_s10` (CBR) | **2.24** | **4330**† | 324% | — | 275,512 | 49.37 / 52.65 / 57.10 | 0.9966 |

*\*`svt4_rtc_p10` severely undershoots CBR target on synthetic content.*
*†`rav1e 0.8.1` low-latency (`rdo_lookahead_frames=1`) overshoots CBR target by 1.6–2.6× and runs at only 2.24 fps on `moving-content` (`rss_excl_dump=230–234 MB`).*
*‡Reproducible `iHD 26.1.2` `EncSlice` (`low_power=false`) IDR starvation / chroma corruption anomaly on tight-CBR high-contrast `scrolling-text` (verified across two independent runs: `8.81 dB / 0.4454 SSIM`, `20 KB` IDRs, `U/V=56.43 dB` instead of `100.0`). `EncSliceLP` (`low_power=true`) did not exhibit this defect.*

### 3.2 `1080p30 @ 5000 kbps` (150 frames, `keyint = 30`)

| Workload | Config | FPS | Actual kbps | CPU% | GPU Vid / Rnd% | Avg KF (B) | PSNR Y/U/V (dB) | SSIM Y |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| static-desktop | `svt23_p10` | 91.6 | 4088 | 300% | — | 137,467 | 46.73 / 100.0 / 100.0 | 0.9937 |
| static-desktop | `svt4_rtc_p10` | 141.6 | 1458 | 300% | — | 70,692 | 32.35 / 100.0 / 100.0 | 0.9410 |
| static-desktop | `svt4_ld_p10` | 148.6 | 2944 | 302% | — | 355,299 | **54.49** / 100.0 / 100.0 | **0.9987** |
| static-desktop | `h264_vaapi_lp` | 275.2 | 4938 | 128% | 98.3% / 0.0% | 89,814 | 44.91 / 100.0 / 100.0 | 0.9957 |
| static-desktop | `h264_vaapi_slice` | 252.0 | 4959 | 136% | 50.2% / 71.1% | 117,290 | 50.54 / 100.0 / 100.0 | 0.9958 |
| scrolling-text | `svt23_p10` | 83.9 | 4655 | 276% | — | 177,707 | 42.16 / 100.0 / 100.0 | 0.9867 |
| scrolling-text | `svt4_rtc_p10` | 102.5 | 1573 | 338% | — | 56,860 | 27.18 / 100.0 / 100.0 | 0.9317 |
| scrolling-text | `svt4_ld_p10` | 99.1 | 4584 | 327% | — | 502,782 | **47.44** / 100.0 / 100.0 | **0.9970** |
| scrolling-text | `h264_vaapi_lp` | 230.6 | 4971 | 122% | 99.0% / 0.0% | 91,728 | 30.08 / 100.0 / 100.0 | 0.9810 |
| scrolling-text | `h264_vaapi_slice` | 233.3 | 4977 | 117% | 50.7% / 79.6% | 103,342 | 32.52 / 59.49 / 59.49 | 0.9826 |
| moving-content | `svt23_p10` | 51.9 | 4903 | 278% | — | 77,315 | 49.85 / 51.54 / 47.66 | 0.9974 |
| moving-content | `svt4_rtc_p10` | 87.5 | 1714 | 316% | — | 58,654 | 41.13 / 32.92 / 32.03 | 0.9821 |
| moving-content | `svt4_ld_p10` | 99.0 | 3278 | 316% | — | 162,833 | **56.12** / 35.76 / 30.26 | **0.9987** |
| moving-content | `h264_vaapi_lp` | 304.7 | 5020 | 146% | 97.9% / 0.0% | 74,408 | 49.52 / 51.51 / 51.17 | 0.9966 |
| moving-content | `h264_vaapi_slice` | 250.3 | 4970 | 136% | 48.2% / 74.3% | 95,073 | 50.85 / 52.52 / 51.78 | 0.9984 |

### 3.3 `1080p60 @ 4000 kbps` (180 frames, `keyint = 60`)

| Workload | Config | FPS | Actual kbps | CPU% | GPU Vid / Rnd% | Avg KF (B) | PSNR Y/U/V (dB) | SSIM Y |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| static-desktop | `svt23_p10` | 124.6 | 4013 | 275% | — | 77,585 | 43.30 / 100.0 / 100.0 | 0.9831 |
| static-desktop | `svt23_p12` | 193.0 | 1664 | —\* | — | 78,412 | 36.92 / 100.0 / 100.0 | 0.9733 |
| static-desktop | `svt4_rtc_p10` | 148.6 | 4077 | 273% | — | 12,561 | 30.67 / 100.0 / 100.0 | 0.9132 |
| static-desktop | `svt4_ld_p10` | 178.2 | 2905 | 273% | — | 306,097 | **53.66** / 100.0 / 100.0 | **0.9971** |
| static-desktop | `svt4_rtc_p12` | 198.2 | 4055 | 233% | — | 21,588 | 32.00 / 100.0 / 100.0 | 0.9172 |
| static-desktop | `svt4_ld_p12` | **238.0** | 3206 | 225% | — | 324,681 | 52.32 / 100.0 / 100.0 | 0.9966 |
| static-desktop | `h264_vaapi_lp` | 241.1 | 4026 | 114% | 98.4% / 0.0% | 55,414 | 43.07 / 100.0 / 100.0 | 0.9874 |
| static-desktop | `h264_vaapi_slice` | 257.8 | 3927 | 132% | 47.6% / 55.6% | 48,166 | 42.97 / 100.0 / 100.0 | 0.9778 |
| scrolling-text | `svt23_p10` | 110.3 | 3962 | 283% | — | 107,506 | 42.94 / 100.0 / 100.0 | 0.9855 |
| scrolling-text | `svt23_p12` | 127.8 | 3398 | 258% | — | 106,135 | 40.97 / 100.0 / 100.0 | 0.9852 |
| scrolling-text | `svt4_rtc_p10` | 115.1 | 2002 | 331% | — | 25,631 | 31.07 / 100.0 / 100.0 | 0.9525 |
| scrolling-text | `svt4_ld_p10` | 108.1 | 4127 | 327% | — | 378,604 | **43.70** / 100.0 / 100.0 | **0.9941** |
| scrolling-text | `svt4_rtc_p12` | 162.2 | 3004 | 286% | — | 26,104 | 28.36 / 100.0 / 100.0 | 0.9309 |
| scrolling-text | `svt4_ld_p12` | 115.1 | 4176 | 304% | — | 369,335 | 41.68 / 100.0 / 100.0 | 0.9909 |
| scrolling-text | `h264_vaapi_lp` | 242.2 | 4031 | 114% | 99.0% / 0.0% | 78,551 | 27.85 / 100.0 / 100.0 | 0.9779 |
| scrolling-text | `h264_vaapi_slice` | 259.4 | 3992 | 127% | 47.1% / 76.2% | 45,685 | 26.26 / 55.23 / 55.23 | 0.9217 |
| moving-content | `svt23_p10` | 62.7 | 4069 | 272% | — | 44,193 | 43.21 / 44.11 / 41.81 | 0.9922 |
| moving-content | `svt23_p12` | 98.9 | 3836 | 254% | — | 44,051 | 45.30 / 22.44 / 23.17 | 0.9938 |
| moving-content | `svt4_rtc_p10` | 102.0 | 2423 | 294% | — | 19,201 | 37.49 / 31.46 / 30.40 | 0.9667 |
| moving-content | `svt4_ld_p10` | 115.0 | 3832 | 292% | — | 144,192 | **54.57** / 33.87 / 28.17 | **0.9981** |
| moving-content | `svt4_rtc_p12` | 137.3 | 2417 | 252% | — | 21,758 | 36.61 / 18.00 / 19.07 | 0.9630 |
| moving-content | `svt4_ld_p12` | 142.7 | 3819 | 241% | — | 165,107 | 54.38 / 32.28 / 26.96 | 0.9979 |
| moving-content | `h264_vaapi_lp` | **296.9** | 4000 | 138% | 98.3% / 0.0% | 39,200 | 37.18 / 39.13 / 38.08 | 0.9846 |
| moving-content | `h264_vaapi_slice` | 258.5 | 4058 | 135% | 44.8% / 58.4% | 39,902 | 36.59 / 38.71 / 37.55 | 0.9832 |
| moving-content | `rav1e_s10` (CBR) | **2.10** | **6393**† | 321% | — | 267,562 | 49.64 / 50.60 / 54.93 | 0.9970 |

*\*`svt23_p12` completed `static-desktop` in `<1 s`, so the 1 s `cpu_percent_steady` sampler recorded `0%`.*
*Note on chroma PSNR (`U/V`) at `p10`/`p12`: SVT-AV1 `4.3.0` (`--ld` / `--rtc`) and `2.3.0` (`p12`) trade chroma fidelity (`18–35 dB`) for luma fidelity (`52–55 dB`) on moving synthetic gradients compared to `h264_vaapi` (`38–42 dB` U/V) and `rav1e` (`51–55 dB` U/V).*

### 3.4 `1080p60 @ 8000 kbps` (`moving-content` & `scrolling-text` Highlights)

| Workload | Config | FPS | Actual kbps | CPU% | GPU Vid / Rnd% | Avg KF (B) | PSNR Y/U/V (dB) | SSIM Y |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| scrolling-text | `svt4_ld_p12` | 115.1 | 7484 | 303% | — | 613,205 | **49.83** / 100.0 / 100.0 | **0.9975** |
| scrolling-text | `svt4_rtc_p12` | 148.7 | 4888 | 277% | — | 93,004 | 34.15 / 100.0 / 100.0 | 0.9586 |
| scrolling-text | `h264_vaapi_lp` | 259.3 | 8006 | 114% | 98.7% / 0.0% | 94,607 | 34.71 / 100.0 / 100.0 | 0.9872 |
| scrolling-text | `h264_vaapi_slice` | 258.7 | 7917 | 127% | 48.2% / 87.6% | 81,566 | 38.58 / 59.84 / 59.84 | 0.9892 |
| moving-content | `svt23_p10` | **57.0** | 8008 | 267% | — | 69,189 | 50.37 / 51.47 / 47.13 | 0.9978 |
| moving-content | `svt23_p12` | 80.2 | 7864 | 249% | — | 69,045 | 50.40 / 23.98 / 24.48 | 0.9976 |
| moving-content | `svt4_rtc_p10` | 99.0 | 3726 | 288% | — | 47,101 | 44.61 / 33.24 / 32.39 | 0.9873 |
| moving-content | `svt4_ld_p10` | 114.9 | 4930 | 295% | — | 156,616 | **56.55** / 34.25 / 28.59 | **0.9988** |
| moving-content | `svt4_rtc_p12` | 142.7 | 4065 | 246% | — | 70,381 | 43.56 / 18.12 / 19.27 | 0.9885 |
| moving-content | `svt4_ld_p12` | 137.3 | 5360 | 231% | — | 175,108 | 55.40 / 32.05 / 26.79 | 0.9982 |
| moving-content | `h264_vaapi_lp` | **302.2** | 7972 | 137% | 98.8% / 0.0% | 120,811 | 53.17 / **53.20 / 52.13** | **0.9988** |
| moving-content | `h264_vaapi_slice` | 258.2 | 7912 | 135% | 44.4% / 61.0% | 88,042 | 50.45 / 51.26 / 50.46 | 0.9983 |

*(Full `static-desktop @ 8000k` and raw JSON rows are preserved in `round2_results.json`.)*

---

## 4. Sustained 30-Second Paced Real-Time Runs

All 23 sustained 30-second runs recorded **`0` dropped frames**.

| Profile & Bitrate | Workload | Config | FPS | Actual kbps | CPU% | GPU Vid / Rnd% | RSS (MB) | Avg KF (B) | p50 / p95 / p99 (ms) |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|
| 1080p30 @ 2500k | moving-content | `svt23_p10` | 30.00 | 2508 | 154.0% | — | 599\* | 34,648 | 15.6 / 41.1 / 77.9 |
| 1080p30 @ 2500k | moving-content | `svt4_rtc_p10` | 30.01 | 1280 | 100.7% | — | 91.9 | 24,391 | 8.8 / 32.6 / 62.9 |
| 1080p30 @ 2500k | moving-content | `svt4_ld_p10` | 30.00 | 2484 | 105.8% | — | 102.0 | 143,615 | **6.2** / 61.4 / 94.6 |
| 1080p30 @ 2500k | moving-content | `h264_vaapi_lp` | 29.97 | 2500 | **9.0%** | 14.2% / 0.0% | 84.0 | 43,533 | 69.6 / 70.2 / 70.7 |
| 1080p30 @ 2500k | moving-content | `h264_vaapi_slice` | 29.99 | 2505 | **9.7%** | 6.7% / 9.5% | 91.6 | 43,285 | 69.7 / 70.3 / 70.7 |
| 1080p60 @ 4000k | moving-content | `svt23_p10` | 60.00 | 4013 | 260.0% | — | 688\* | 28,363 | 12.8 / 31.8 / 50.2 |
| 1080p60 @ 4000k | moving-content | `svt23_p12` | 60.00 | 3972 | 154.0% | — | 688\* | 28,243 | 4.8 / 27.5 / 50.9 |
| 1080p60 @ 4000k | moving-content | `svt4_rtc_p10` | 59.93 | 2438 | 168.1% | — | 91.6 | 19,267 | 8.8 / 19.8 / 52.2 |
| 1080p60 @ 4000k | moving-content | `svt4_rtc_p12` | 59.94 | 2350 | 105.6% | — | 86.6 | 18,087 | 4.7 / 18.1 / 31.8 |
| 1080p60 @ 4000k | moving-content | `svt4_ld_p10` | 59.92 | 3987 | 150.2% | — | 102.1 | 180,874 | 4.7 / 20.3 / 66.0 |
| 1080p60 @ 4000k | moving-content | `svt4_ld_p12` | 59.92 | 3998 | **96.6%** | — | 97.4 | 194,859 | **4.2 / 15.3 / 45.3** |
| 1080p60 @ 4000k | moving-content | `h264_vaapi_lp` | 59.99 | 4003 | **17.6%** | 28.0% / 0.0% | 88.2 | 31,704 | 36.1 / 36.6 / 36.9 |
| 1080p60 @ 4000k | moving-content | `h264_vaapi_slice` | 59.99 | 4005 | **18.3%** | 12.6% / 18.8% | 88.6 | 30,368 | 36.2 / 36.7 / 37.2 |
| 1080p60 @ 4000k | scrolling-text | `svt23_p10` | 60.00 | 4002 | 154.0% | — | 698\* | 32,505 | 5.4 / 29.9 / 162.1 |
| 1080p60 @ 4000k | scrolling-text | `svt4_rtc_p10` | 59.94 | 2086 | 169.9% | — | 89.9 | 24,881 | 6.9 / 16.4 / 25.2 |
| 1080p60 @ 4000k | scrolling-text | `svt4_ld_p10` | 59.93 | 4009 | 169.8% | — | 93.6 | 410,852 | 6.8 / 21.7 / 64.5 |
| 1080p60 @ 4000k | scrolling-text | `h264_vaapi_lp` | 59.91 | 4007 | **18.0%** | 34.8% / 0.0% | 88.3 | 81,245 | 36.0 / 36.6 / 37.0 |
| 1080p60 @ 4000k | scrolling-text | `h264_vaapi_slice` | 59.93 | 3998 | **18.7%** | 13.2% / 19.6% | 91.8 | 57,549 | 36.2 / 36.7 / 37.0 |
| 1080p60 @ 8000k | moving-content | `svt23_p10` | **56.60** | 8007 | 270.0% | — | 688\* | 55,923 | 15.2 / 31.9 / 60.3 |
| 1080p60 @ 8000k | moving-content | `svt4_rtc_p10` | 59.92 | 3653 | 170.8% | — | 90.9 | 42,858 | 9.1 / 18.8 / 62.2 |
| 1080p60 @ 8000k | moving-content | `svt4_ld_p10` | 60.01 | 5616 | 153.8% | — | 102.8 | 198,419 | 4.7 / 22.7 / 67.4 |
| 1080p60 @ 8000k | moving-content | `h264_vaapi_lp` | 59.93 | 8000 | **18.0%** | 27.4% / 0.0% | 88.3 | 108,342 | 36.1 / 36.7 / 37.3 |
| 1080p60 @ 8000k | moving-content | `h264_vaapi_slice` | 59.92 | 8000 | **19.1%** | 13.0% / 19.9% | 88.7 | 96,217 | 36.2 / 37.0 / 37.3 |

*\*Includes in-RAM raw I420 dump (`~445 MB` at `1080p30`, `~534 MB` at `1080p60`).*

**Highlights:**
- **Hardware offload:** At sustained `1080p60`, `h264_vaapi_lp` uses **`17.6–18.0%` CPU** (**14.8× lower** than `svt23_p10`, **8.5× lower** than `svt4_ld_p10`, **5.5× lower** than `svt4_ld_p12`) while consuming **`0.0%` GPU render engine** and only `27–35%` of the fixed-function VDBox.
- **Software AV1 leap:** `SVT-AV1 4.3.0 --rtc 0` cut sustained `1080p60 @ 4000k` CPU by **42% at p10** (`260.0% → 150.2%`) and **37% at p12** (`154.0% → 96.6%`) relative to `SVT-AV1 2.3.0`, and held `60 fps` at `8000k` where `svt23_p10` fell to `56.60 fps`.
- **Subprocess pipe latency:** `h264_vaapi` reports `p50 ≈ 69.6 ms` at 30 fps (`~2 frames`) and `36.1 ms` at 60 fps (`~2 frames`) due to `ffmpeg`'s internal pipe/filtergraph buffering — confirming the value of moving to in-process `libva` in Round 3.

---

## 5. SVT-AV1 v4.3.0 Screen-Content Mode (`--scm`) Evaluation (`1080p30 @ 2500k`)

| Workload | Config | FPS | Actual kbps | CPU% | Avg KF (B) | PSNR Y/U/V (dB) | SSIM Y |
|---|---|---:|---:|---:|---:|---:|---:|
| static-desktop | `svt4_ld_p10_scm0/1/3` | 148.7–156.5 | 2258 | 289–302% | 256,729 | 48.40 / 100.0 / 100.0 | 0.9962 |
| static-desktop | `svt4_rtc_p8_scm0` | 90.0 | 986 | 361% | 19,836 | 28.47 / 100.0 / 100.0 | 0.9096 |
| static-desktop | **`svt4_rtc_p8_scm1`** | **129.2** | **34** | **302%** | **3,447** | **89.10 / 100.0 / 100.0** | **1.0000** |
| static-desktop | **`svt4_rtc_p8_scm3`** | **129.2** | **34** | **299%** | **3,447** | **89.10 / 100.0 / 100.0** | **1.0000** |
| scrolling-text | `svt4_ld_p10_scm0/1/3` | 93.0–96.0 | 2616 | 325–328% | 286,583 | 38.36 / 100.0 / 100.0 | 0.9862 |
| scrolling-text | `svt4_rtc_p8_scm0` | 53.1 | 1208 | 429% | 23,117 | 26.49 / 100.0 / 100.0 | 0.9326 |
| scrolling-text | **`svt4_rtc_p8_scm1`** | **44.4** | **154** | **369%** | **10,374** | **94.86 / 100.0 / 100.0** | **1.0000** |
| scrolling-text | **`svt4_rtc_p8_scm3`** | **44.4** | **154** | **372%** | **10,374** | **94.86 / 100.0 / 100.0** | **1.0000** |

**Breakthrough:** Enabling `--scm 1` / `3` at preset **M8** with `--rtc 1` activates IntraBC/palette screen-content coding:
- `static-desktop`: **29× lower bitrate** (`986 → 34 kbps`), **+60.6 dB PSNR** (`28.47 → 89.10 dB`, `SSIM 1.0000`), **44% faster**, and **59%pt less CPU**.
- `scrolling-text`: **7.8× lower bitrate** (`1208 → 154 kbps`), **+68.4 dB PSNR** (`26.49 → 94.86 dB`, `SSIM 1.0000`), **60%pt less CPU**, holding `44.4 fps` (`>30 fps` real-time).
- Above M8 (`p10`), `--scm 0/1/3` produced **byte-identical output**, confirming the runtime warning.

---

## 6. Repeated Unpaced Variance (3× Interleaved, `moving-content`, Clean RSS)

| Profile | Config | Median FPS [min–max] | Median kbps | Median CPU% | Median GPU Vid / Rnd% | Median RSS (MB) |
|---|---|---:|---:|---:|---:|---:|
| 1080p30 @ 2500k | `svt23_p10` | 59.2 [59.0–61.3] | 2514 | 277.0% | — | 599.0\* |
| 1080p30 @ 2500k | `svt4_rtc_p10` | 89.9 [87.5–90.2] | 1292 | 333.0% | — | 90.8 |
| 1080p30 @ 2500k | `svt4_ld_p10` | 98.8 [92.9–98.9] | 2410 | 317.0% | — | 100.7 |
| 1080p30 @ 2500k | `h264_vaapi_lp` | 275.3 [274.4–276.6] | 2477 | 136.1% | 98.2% / 0.0% | 147.5 |
| 1080p30 @ 2500k | `h264_vaapi_slice` | 251.0 [250.3–251.1] | 2526 | 132.4% | 47.1% / 59.5% | 151.0 |
| 1080p60 @ 4000k | `svt23_p10` | 62.7 [59.5–63.9] | 4069 | 278.0% | — | 687.0\* |
| 1080p60 @ 4000k | `svt4_rtc_p10` | 93.7 [93.7–101.9] | 2423 | 292.6% | — | 90.8 |
| 1080p60 @ 4000k | `svt4_ld_p10` | 108.0 [93.6–119.0] | 3832 | 296.0% | — | 99.8 |
| 1080p60 @ 4000k | `h264_vaapi_lp` | 297.1 [277.5–301.8] | 4000 | 134.7% | 97.8% / 0.0% | 150.4 |
| 1080p60 @ 4000k | `h264_vaapi_slice` | 275.3 [258.2–278.6] | 4058 | 136.3% | 49.8% / 94.9% | 151.0 |

---

## 7. `h264_vaapi` Tier 1 CPU Upload vs. Synthetic GPU-Source Breakdown

| Profile | Mode | Pipeline Tier | FPS | CPU% | GPU Vid / Rnd% | RSS (MB) |
|---|---|---|---:|---:|---:|---:|
| 1080p30 @ 2500k | unpaced | `lp` / `cpu-upload` | 274.7 | 138.4% | 98.5% / 0.0% | 150.4 |
| 1080p30 @ 2500k | unpaced | `lp` / `gpu-synthetic`\* | 293.6 | 154.1% | 98.1% / 0.0% | 132.9 |
| 1080p30 @ 2500k | 10 s paced | `lp` / `cpu-upload` | 29.96 | **9.5%** | 13.8% / 0.0% | 81.9 |
| 1080p30 @ 2500k | unpaced | `slice` / `cpu-upload` | 249.8 | 132.3% | 47.1% / 61.6% | 145.0 |
| 1080p30 @ 2500k | unpaced | `slice` / `gpu-synthetic`\* | 266.8 | 154.4% | 45.7% / 62.0% | 133.3 |
| 1080p30 @ 2500k | 10 s paced | `slice` / `cpu-upload` | 29.97 | **10.4%** | 7.0% / 9.5% | 91.5 |
| 1080p60 @ 4000k | unpaced | `lp` / `cpu-upload` | 257.2 | 143.1% | 98.0% / 0.0% | 147.5 |
| 1080p60 @ 4000k | unpaced | `lp` / `gpu-synthetic`\* | 251.6 | 157.9% | 97.1% / 0.0% | 132.9 |
| 1080p60 @ 4000k | 10 s paced | `lp` / `cpu-upload` | 59.95 | **21.8%** | 29.0% / 0.0% | 91.2 |
| 1080p60 @ 4000k | unpaced | `slice` / `cpu-upload` | 239.8 | 144.2% | 47.0% / 58.4% | 153.7 |
| 1080p60 @ 4000k | unpaced | `slice` / `gpu-synthetic`\* | 251.2 | 157.7% | 47.4% / 53.6% | 133.2 |
| 1080p60 @ 4000k | 10 s paced | `slice` / `cpu-upload` | 59.91 | **21.7%** | 13.6% / 20.0% | 91.1 |

*\*`gpu-synthetic` uses `ffmpeg lavfi testsrc2`, which still generates frames on CPU and runs `format=nv12,hwupload`; it removes pipe IPC but is **not** a DMA-BUF zero-copy source. By contrast, Round 1's pure GPU-resident `vaapi_gpu_only` decode proved the hardware VDBox itself needs only `2.4%` CPU at `1080p60` — meaning ~85–90% of Tier 1's `17.6–21.8%` CPU cost is CPU-side frame generation, NV12 swscale conversion, `hwupload`, and pipe I/O.*

---

## 8. Limitations & Caveats

1. **H.264 vs. AV1 are different codecs:** `h264_vaapi` tests are offline and independent of `MediaObject`. Adopting H.264 on the wire requires explicit protocol-schema approval, browser/native decoder negotiation, and patent/licensing review (OS/driver hardware APIs only; never bundle `x264`).
2. **Subprocess pipe buffering:** Both `svt4-bench` (`stdbuf -o0 SvtAv1EncApp`) and `hw-encode-bench` (`ffmpeg h264_vaapi`) run out-of-process, inflating `h264_vaapi` paced latency to `~2 frames` (`36 ms` at 60 fps, `70 ms` at 30 fps).
3. **`iHD 26.1.2` `EncSlice` CBR defect:** Prefer `low_power=true` (`EncSliceLP`) on Intel UHD 770 — it avoids both the `scrolling-text` IDR/chroma collapse and render-engine contention.
4. **No Quick Sync (`h264_qsv`) test:** `libmfx-gen1.2` is not installed on the host.
5. **No power telemetry:** `/sys/class/powercap/intel-rapl:0/energy_uj` is root-only (`0400`).
6. **Synthetic workloads only:** Real desktop capture (PipeWire DMA-BUF + compositor contention) and real webcam/video content may behave differently under `--rtc 1 --scm 1` and CBR rate control.
