# Experimental browser video worker

Open the React real-backend frontend with `?backend=real&videoPipeline=worker`, then watch a stream. The status shows “Decoding live AV1 (worker)” after the first draw. The default player and app-web's standalone page continue to use their main-thread renderers.

The React player keeps its authenticated video WebSocket, retry policy and watch ownership on the main thread. It transfers encoded buffers to a dedicated worker that parses the existing video messages, decodes AV1 with WebCodecs, and draws to a transferred Canvas 2D surface. Worker startup errors, repeated decoder errors and canvas context loss fall back to the existing renderer on the same connection, starting with the next keyframe.

- The mailbox permits six in-flight media buffers. The worker caps `VideoDecoder.decodeQueueSize` at three and stages up to three additional encoded chunks to absorb brief bursts. It resets after 32 submitted inputs without matching output or when the mailbox or staging queue overflows. Playback then discards dependent deltas until a new keyframe. These are client-side limits after WebSocket delivery.
- A worker animation callback selects a frame for presentation. The worker retains at most two decoded frames after the output callback returns, one candidate and one replaceable latest frame. It closes replaced, late, reset and rendered frames. Teardown asks the worker to close the decoder and held frames and terminates it on a deadline.
- The worker sends each candidate's epoch and timestamp to the existing audio synchronizer. Opus decode, the AudioWorklet and the output clock stay on the existing audio path. Aligned audio can hold or drop video, with a 150 ms hold budget. Muted or unaligned audio continues with the synchronizer's existing presentation decision. The worker discards frames that have spent more than 250 ms in the decoded-frame queue.

## Hardware and WebGPU

The startup probe checks worker-side AV1 configuration, then asks whether the browser accepts the `prefer-hardware` hint. The decoder uses the browser's default selection. Support for the hint cannot identify the active decoder, and the test machine had no `/dev/dri` device. Chrome accepted ordinary AV1 decoding and rejected the hardware-preference configuration. Firefox accepted both. [WebCodecs hardware acceleration](https://www.w3.org/TR/webcodecs/#hardware-acceleration)

Chrome exposed `navigator.gpu` in the worker. Its adapter request returned null. Worker WebGPU was unavailable in this Firefox build. WebGPU can take a `VideoFrame` through `GPUDevice.importExternalTexture()` in a worker. A renderer would need a working adapter and device, a validated external-texture draw path with correct color and frame lifetime, and device-loss recovery. API exposure alone says nothing about copy cost or GPU memory use. This experiment uses Canvas 2D. [MDN external texture API](https://developer.mozilla.org/en-US/docs/Web/API/GPUDevice/importExternalTexture)

## Reproduce

From the repository root, install the locked `frontend` and `scripts/live-qa` dependencies with `npm ci --prefix <directory>`. Start `DISABLE_HMR=true npm --prefix frontend run dev` in a separate terminal. Use FFmpeg with libaom, FFprobe and a Playwright-compatible browser. For Chrome set `BROWSER_EXECUTABLE` to its binary. For Firefox set `BROWSER=firefox` and optionally set `BROWSER_EXECUTABLE` to the Playwright Firefox binary. The default URL is `http://127.0.0.1:3000`.

```sh
ffmpeg -hide_banner -loglevel error -f lavfi -i testsrc2=size=1280x720:rate=30 \
  -frames:v 360 -c:v libaom-av1 -cpu-used 8 -threads 8 -row-mt 1 -g 360 \
  -lag-in-frames 0 -crf 35 -y /tmp/moq-browser-720p.ivf
node scripts/live-qa/browser-video.mjs /tmp/moq-browser-720p.ivf
node scripts/live-qa/browser-video.mjs /tmp/moq-browser-720p.ivf --worker
node scripts/live-qa/browser-video.mjs /tmp/moq-browser-720p.ivf --worker --test
node scripts/live-qa/browser-video.mjs /tmp/moq-browser-720p.ivf --worker --test --blocked
node scripts/live-qa/browser-video.mjs /tmp/moq-browser-720p.ivf --worker --audio
```

Replace `-g 360` with `-g 60` and use a separate output filename for the two-second-keyframe run. FFprobe supplies the keyframe flags. The fixture replays real 720p30 AV1 buffers in the app-web video message format through a local Playwright WebSocket. The 12-second benchmark uses video-only playback and counts successful canvas draw calls. Delivered FPS is the drawn count divided by 12 seconds, and drops are sent frames minus drawn frames after a 500 ms drain. The latency clock starts at the fixture's WebSocket send and ends after the draw call on the owning thread. It includes fixture delivery, decoding and scheduling, and stops before display scan-out. Linux `/proc` counters measure the sum of renderer main-thread CPU as a share of one core. The memory column is peak total browser-process-tree proportional set size (PSS), sampled once per second. It includes process and browser overhead. GPU memory and long-duration retention were outside this measurement.

The lifecycle fixture exercises a deterministic audio clock with the actual synchronizer and verifies hold, present, late drop, an epoch change, burst recovery, socket reconnect and same-socket fallback. The separate audio fixture passes real Opus packets into the existing AudioWorklet path while worker video renders. Its unaligned fixture checks concurrent playout. Physical A/V skew remains unmeasured.

## Measurements

The original player was measured at `b730f1b` before frontend changes. The headless Linux host used an Intel Core i5-12500T. Chrome 153.0.8010.52 and Playwright Firefox Nightly 159.0 each drew all 360 frames at 30 FPS with zero drops. Chrome used 8.42% renderer main-thread CPU and peaked at 851.0 MiB PSS, with 8.2 ms p50 and 137.0 ms p95 send-to-draw latency. Firefox used 5.25% CPU and peaked at 469.0 MiB PSS, with 9.9 ms p50 and 542.5 ms p95. The paired runs below use the same 500 ms settling period for each mode.

The final comparison used the two-second keyframe fixture and two runs per browser and mode. Values are the range across those runs. CPU is a percentage of one logical core. Both latency columns include each run's own percentile. The initial baseline used FFmpeg 8.0.1 and one keyframe in 360 frames. Those IVF files had SHA-256 digests `e185fc293518ea6d6289b42f8efa3ccba3c273e8ab6c5c8beeb3327c235fea8a` (12-second GOP) and `16bbf51d7cf47b6bd25601b6c4eb2e1d5185ed27902c922d0e062d3b66e0aeb9` (two-second GOP).

| Browser and mode | Main thread CPU | Delivered FPS | Drops per 360 | Send-to-draw p50 (ms) | Send-to-draw p95 (ms) | Peak PSS (MiB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Chrome, main | 7.4–10.6% | 30.0 | 0 | 7.5–8.0 | 15.4–2,606.0 | 890.2–890.4 |
| Chrome, worker | 2.5–2.7% | 30.0 | 0 | 8.0–8.5 | 10.0–24.5 | 891.5–892.6 |
| Firefox, main | 5.2% | 30.0 | 0 | 7.0–8.0 | 10.5–23.6 | 487.0–490.5 |
| Firefox, worker | 2.5% | 29.9–30.0 | 0–1 | 13.7–14.1 | 15.0–15.6 | 486.5–492.8 |

Chrome's main-thread latency had a large tail in one comparison run. The last 256 timestamps in its telemetry had a mean receive-to-decode time of 341 ms versus 3.2 ms in the first paired worker run. The median frame was drawn in roughly 8 ms in both modes. Firefox added approximately 6 ms to median fixture-send-to-draw latency with the worker. Across the samples, the worker used less renderer main-thread CPU, while total browser PSS stayed in roughly the same range.

The first worker prototype reset as soon as the decoder queue filled. In its three 12-second-GOP Firefox runs, it dropped 120–241 frames per run, mostly while waiting for the next keyframe. The final worker adds a bounded staging queue before resetting. In one follow-up run on the same fixture, Firefox drew 355 of 360 frames at 29.6 FPS and Chrome drew 360 at 30.0 FPS. Both reported zero deltas discarded while waiting for a keyframe in that run.

Chrome decoded 74 Opus packets and Firefox decoded 73 in their 75-packet concurrent playout tests. Both controllers reported `playing`, the output timestamp clock and zero decoder errors. The deterministic aligned-clock test separately verified the video hold and late-drop decisions.

## Remaining measurements

Moving decode submission and drawing off the main thread is expected to leave more time for input and UI work during playback. This benchmark measures renderer main-thread CPU and does not measure interaction latency, total system CPU or power. Sustained playback, higher resolutions and refresh rates, physical audio/video skew, and hardware-backed decode and rendering require separate measurements.
