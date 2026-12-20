# Video quality and adaptation

The [offline analyzer](../scripts/media-quality/analyze.py) reads existing benchmark JSON and optionally scores saved video against a source reference. The [pilot generator](../scripts/media-quality/make_pilot.py) provides a controlled resolution, frame-rate and keyframe sweep. Both run outside the publisher and encoder.

## How to run it

Use Python 3.10+, FFprobe, and an FFmpeg build with the `psnr`, `ssim` and `libvmaf` filters. OCR additionally uses Tesseract 5 and the selected language data. Report-only runs use Python alone. The analyzer fails explicitly if VMAF is unavailable. With `--allow-missing-vmaf`, PSNR and SSIM still run and VMAF fields are null. Set `TMPDIR` to a scratch volume with enough room for an unpacked I420 reference and encoded stream when analyzing benchmark dumps.

```bash
python3 scripts/media-quality/make_pilot.py target/quality-pilot \
  --font /usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf
python3 scripts/media-quality/analyze.py target/quality-pilot/manifest.json \
  --output target/quality-pilot/report.json
```

The pilot requires FFmpeg with FFV1, drawtext and libx264. It uses four seconds per workload, a 1280×720 30 fps lossless master per workload, and libx264 veryfast with zero-latency CBR. The configured rate is 600 kbps except for the 360p moving-video run, which uses 640 kbps to match its measured rate more closely. H.264 filler bytes count toward the payload rate. The generated moving-video fixture uses FFmpeg's moving test pattern. Test actual camera clips and embedded video alongside the synthetic workloads before drawing product conclusions.

### Importing Antigravity benchmark outputs

Put the following manifest beside the artifacts or use absolute paths. Each run needs an ID. The raw benchmark object is preserved in the output, including nested quality fields. A top-level JSON list or a named aggregate section can be imported as a batch. Choose a zero-based `row` for each individually scored artifact in a batch.

```json
{
  "version": 1,
  "runs": [
    {
      "id": "round2-telemetry",
      "benchmark": "round2_results.json",
      "section": "matrix_unpaced"
    },
    {
      "id": "moving-svt",
      "workload": "moving-content",
      "comparison_group": "moving-master-A-unpaced",
      "benchmark": "moving-svt.json",
      "media": {
        "reference": "moving-content_1080p60.i420",
        "encoded": "moving-svt.frames",
        "encoded_size": [1920, 1080]
      }
    }
  ]
}
```

For the second entry, save the existing command's artifacts, for example `av1-cpu-bench svt --input moving-content_1080p60.i420 --fps 60 --preset 10 --bitrate-kbps 4000 --keyint 60 --out moving-svt.frames --json > moving-svt.json`. Use the repository's [Round 2 runbook](HARDWARE-MEDIA-ROUND2-BENCHMARKS.md) for the other encoders. AV1 `.frames` records are wrapped in IVF for decoding. VA-API's `--out` writes Annex B and should use a `.h264` filename. For containerized video provide `reference_fps` in the media object. Use `encoded_fps` when a benchmark row does not supply `target_fps`. The AV1 `.frames` import uses `encoded_size` or a benchmark width and height. The tool also accepts framed H.264 with an explicit `"codec": "h264"`.

Use a shared `comparison_group` only for runs with identical source, segment, display target and measurement scope. Keep paced, unpaced, publisher-pipeline, and decoder-only runs in their respective groups. If applicable, give each `bitrate_basis` a common name for the accounting convention used by those runs. Equivalent pairs are reported when higher measured kbps divided by lower measured kbps is at most 1.05 by default. The threshold is configurable with `--bitrate-tolerance-percent`. Benchmark-reported actual bitrate takes precedence. Without a reported value, the analyzer uses video payload bytes divided by media duration. Keep source IDs unique and independently confirm artifact provenance. The analyzer cannot establish identical content from timestamps alone.

### Scoring the same timeline

1. Save a lossless, square-pixel SDR master and start all encodes at the same frame. Use the same source window, color matrix, range, chroma layout and display crop. Encode frame-rate variants by selecting source indices 0, N, 2N and onward from the master. Generate lower-resolution input from that master too. Antigravity's independently generated 30 and 60 fps synthetic clips advance patterns by source frame index. They are useful at native cadence, but a resolution or cadence comparison needs a common master.
2. Score at the reference dimensions and integer frame rate. Reduced-rate frames are held from their source instant until the next frame. Bicubic scaling reconstructs the display canvas. The analyzer checks dimensions, duration and decoded frame counts, validates CFR presentation timestamps for timestamped inputs, and rejects reported drops. Raw artifacts rely on their declared clock. Treat arbitrary offsets, short captures, variable-rate presentation and suspected drops as separate playout experiments with a receiver timeline.
3. Read whole-clip PSNR by plane and its framewise luma 5th percentile in dB. Perfect scores use the string `"inf"`. Read mean and 5th-percentile FFmpeg SSIM and VMAF. The pinned VMAF model is `vmaf_v0.6.1`. Use a 1080p display canvas for model-calibrated comparisons. The 720p pilot's VMAF is useful for checking the pipeline and comparing within that pilot. Interpret screen text with OCR and human reading tasks alongside pixel and perceptual metrics. FFmpeg scores and the benchmark's native PSNR/SSIM have different pooling and channel conventions and should be reported as separate series. [FFmpeg filter reference](https://ffmpeg.org/ffmpeg-filters.html) · [Netflix VMAF model notes](https://github.com/Netflix/vmaf/blob/master/resource/doc/models_v0.md)
4. For readability, add `ocr_samples` to a run, for example `[{"frame":15,"crop":[240,310,410,64],"text":"Build ID 7815: Upload complete"}]`. Coordinates are display pixels `[x, y, width, height]` and frame numbers are zero-based at display cadence. Sample full visible lines of code, table cells, UI labels and small text at multiple scroll speeds and phases. Use a fixed font, OCR language data and Tesseract PSM 6. Character error rate (CER) is total edit distance divided by total reference characters, including spaces after whitespace normalization. Case and punctuation matter and insertions can push CER above 100%. Compare decoded and pristine CER on identical crops. Review any poor pristine crop before interpreting its result. Human checks should include transcription accuracy, time to read, small high-contrast labels and colored glyphs at normal viewing scale. [Tesseract command-line usage](https://tesseract-ocr.github.io/tessdoc/Command-Line-Usage.html)
5. Compare runs across three workload classes. Use static IDE and browser views, controlled text at multiple scroll speeds, and representative moving video with scene cuts and saturated content. Start with 1080p60 masters and compare 1080p, 720p and 360p at 15, 30 and 60 fps, changing one variable at a time before evaluating joint profiles. Vary GOP duration at 0.5, 1 and 2 seconds with scene-cut, lookahead and preset settings held fixed. Tune measured bitrate per workload and profile using repeat runs and compare only within the declared tolerance. Preserve encoder versions and commands, source IDs and hashes, run lengths, the manifest, tools and report, and host and driver versions. Use at least three paced 30-second repeats in alternating order for deployment candidates.
6. Record keyframe count, maximum inter-keyframe gap, final tail, peak keyframe bytes and fraction of bytes in keyframes. Measure capture-to-display p95/p99, drops, queue age, short-window bitrate peaks, join-to-first-decodable-frame and recovery after a scripted loss in a separate paced receiver test. Report both cold joins and joins at random offsets, plus a forced-keyframe burst with multiple viewers. A periodic interval is a recovery budget estimate. An offline encode alone cannot measure join or loss-recovery latency.

## Measured results

The pilot compared 15 H.264 encodes with FFmpeg 8.0.1 for encoding and FFprobe, FFmpeg 7.0.2 for scoring, and Tesseract 5.5.0 with English data. All ten within-workload pairs per workload met the 5% measured-rate tolerance. The pristine OCR crops had 0% CER. These four-second synthetic runs support initial hypotheses. A deployment choice needs the paced and human validation above.

| Workload | Profile | GOP (s) | kbps | PSNR Y (dB) | SSIM | VMAF mean / p05 | CER | Keyframe bytes |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Static desktop | 720p30 | 1 | 587.1 | 57.80 | 0.9999 | 97.06 / 96.85 | 0.0% | 5.6% |
| Static desktop | 360p30 | 1 | 587.1 | 33.99 | 0.9889 | 72.51 / 72.48 | 6.1% | 4.1% |
| Static desktop | 720p15 | 1 | 586.7 | 62.86 | 0.9999 | 97.21 / 96.64 | 0.0% | 6.2% |
| Static desktop | 720p30 | 0.5 | 587.1 | 57.74 | 0.9998 | 97.00 / 96.74 | 0.0% | 12.0% |
| Static desktop | 720p30 | 2 | 587.1 | 57.78 | 0.9998 | 97.10 / 96.91 | 0.0% | 2.3% |
| Scrolling text | 720p30 | 1 | 587.1 | 55.73 | 0.9997 | 96.84 / 95.79 | 0.0% | 5.3% |
| Scrolling text | 360p30 | 1 | 587.1 | 34.24 | 0.9892 | 72.28 / 69.84 | 5.7% | 4.0% |
| Scrolling text | 720p15 | 1 | 586.7 | 33.12 | 0.9969 | 69.66 / 39.41 | 1.6% | 6.2% |
| Scrolling text | 720p30 | 0.5 | 587.1 | 55.79 | 0.9997 | 96.82 / 95.42 | 0.0% | 11.3% |
| Scrolling text | 720p30 | 2 | 587.1 | 55.67 | 0.9997 | 96.86 / 95.45 | 0.0% | 2.3% |
| Moving video | 720p30 | 1 | 683.9 | 33.30 | 0.9607 | 64.12 / 57.33 | — | 10.1% |
| Moving video | 360p30 | 1 | 685.3 | 34.97 | 0.9621 | 81.17 / 79.56 | — | 11.1% |
| Moving video | 720p15 | 1 | 672.8 | 28.61 | 0.9590 | 58.18 / 20.79 | — | 18.8% |
| Moving video | 720p30 | 0.5 | 681.6 | 33.09 | 0.9591 | 62.55 / 52.74 | — | 19.0% |
| Moving video | 720p30 | 2 | 685.7 | 33.30 | 0.9606 | 64.00 / 58.83 | — | 5.1% |

- **Static desktop.** 720p15 preserved OCR accuracy and VMAF at essentially the same rate as 720p30. Downscaling to 360p raised CER to 6.1%. The errors occurred in the 11 px line. The 18 px line remained readable to OCR.
- **Scrolling text.** At 720p, halving cadence reduced VMAF p05 from 95.79 to 39.41 even though SSIM remained 0.9969. At 360p30, CER rose to 5.7%. These results support separate cadence and text-fidelity gates for scrolling.
- **Moving video.** At about 680 kbps, 360p30 scored 81.17 mean VMAF versus 64.12 at 720p30 and 58.18 at 720p15. Higher detail per coded pixel at 360p30 outweighed the spatial loss on this fixture.
- **Keyframes.** At 720p30 on moving video, keyframes accounted for 19.0% of payload bytes at 0.5 seconds versus 5.1% at 2 seconds. Peak keyframe size was about 9 KB in both runs and mean VMAF moved from 62.55 to 64.00. The shorter interval creates more frequent bursts and more periodic recovery opportunities.

### Antigravity benchmark cross-check

The analyzer imported all 78 rows of the archived Round 2 unpaced matrix. At 1080p30 and a nominal 2,500 kbps, SVT 2.3, VA-API low-power and VA-API slice encodes formed nine matched pairs across the three workloads. Their measured rates spanned 2,469–2,537 kbps. On scrolling text, benchmark-native PSNR Y / SSIM Y were 36.53 dB / 0.9677 for SVT 2.3, 23.80 dB / 0.9568 for VA-API low-power, and 8.81 dB / 0.4454 for VA-API slice. The slice run is the documented hardware anomaly. SVT 4.3 RTC measured 776–1,292 kbps across the same workloads and fell outside the match. [Round 2 benchmark evidence](HARDWARE-MEDIA-ROUND2-BENCHMARKS.md#31-1080p30--2500-kbps-150-frames-keyint--30)

The offline decoder separately scored three existing Round 1 720p30 AV1 streams against their I420 dumps. The scrolling pattern measured 52.64 dB PSNR Y, 0.9995 SSIM and 99.98 VMAF at 1,995.8 kbps. Its largest keyframe was 248,552 bytes and keyframes accounted for 99.2% of payload bytes. The near-ceiling scores show good reproduction of the pattern. Its simulated text contains no real glyphs, so readability comes from the separate OCR fixture. [Round 1 benchmark corpus](HARDWARE-MEDIA-BENCHMARKS.md#2-benchmark-scopes--reproducible-commands)

## Current video adaptation

- [VideoAdaptationPolicy](../crates/video-adapt/src/lib.rs) derives separate pressure levels from subscriber queue fill/overflow and encoder raw-frame drops. It applies the deeper level. The default ladder is `(1,k), (2,k), (2,2k), (4,2k)` for divisor and keyframe interval. It steps down after three pressured observations and recovers after six healthy observations. Subscriber fill thresholds are 50% and 10%. Missing observations are neutral and the adapter needs a caller to supply snapshots and reset at the session boundary.
- [VideoAdapter](../crates/video-adapt/src/lib.rs) sets the two `VideoControl` values. A repository search found it exercised in encoder and reconnect tests. The current app, app-web and screenshare publisher entry points do not instantiate it. Consequently, configuring a fixed encoding profile in an app does not activate the ladder.
- [The encoder loop](../crates/codec-av1/src/source.rs) skips after dequeue, preserving capture timestamps for the retained frames. Capture and pre-queue work still run at source cadence. Keyframe intervals count submitted encoder frames. At nominal 30 fps and `k=30`, the four rungs imply approximately 1, 2, 4 and 8 seconds between periodic keyframes under stable input, before runtime requests and queue effects. The encoder can still receive coalesced keyframe requests. Encoder FPS and rate control are configured at initialization. Fewer submitted frames can reduce measured bitrate, but the divisor cannot enforce a bandwidth budget. Mid-stream size changes currently fail.

## Recommended sequence

| Priority | Change | Evidence needed before rollout |
| --- | --- | --- |
| 1 | Wire the existing policy into a publisher-owned, opt-in controller. Sample monotonic time windows with an explicit duration. Observe capture-to-encode age, drop deltas, delivered frame age, measured payload rate and encoder service time. Log source and effective cadence, decision reasons, eligibility and transitions. | Replay healthy, missing, overloaded and reconnect traces. Check startup and recovery deadlines and ensure resets clear stale evidence. Queue fill and overflow alone cannot distinguish decoder or subscriber backpressure from link capacity. |
| 2 | Decouple the keyframe deadline in wall time from cadence. Coalesce recovery requests and enforce a deadline even when unchanged frames are suppressed. For desktop sharing, preserve native resolution and reduce cadence first when the screen is idle, then restore cadence on damage with bounded latency. | Measure p95/p99 time to recover, max keyframe burst and OCR after a still-to-scroll transition. Keep a bounded refresh interval and compare 0.5/1/2-second candidates at measured bitrate. |
| 3 | Add capability-gated bitrate and quantizer control with requested/effective-rate telemetry. Give congestion a rate budget based on delivered bytes over time, while encoder overload selects lower capture cadence, a faster preset or a smaller profile. Use sustained headroom for upgrades and cooldown after changes. | Exercise step-down/step-up bandwidth, long static scenes, CPU contention and slow viewers. Verify target tracking, no control oscillation, and group recovery for viewers on different links. Fixed-only backends need an explicit restart path. |
| 4 | Qualify distinct content ladders. For static desktop prioritize text detail. For active scrolling balance native resolution with cadence and an OCR floor. For motion prefer smooth cadence, then reduce resolution if needed to meet rate and latency targets. Use a clean random-access boundary and fresh decoder configuration for any resize or encoder restart. | Validate readability and viewer-perceived motion by workload. Verify decoder recovery and no stale frame or queue regressions across profile switches. Evaluate multiple renditions only after checking shared publisher cost and that a slow subscriber cannot drag healthy subscribers down. |

Use repeated cohorts to set thresholds. A practical gate requires lower p95 age or drop rate under pressure, bounded keyframe bursts, and sustained recovery on healthy traces, with no agreed readability or smoothness regression in healthy conditions.
