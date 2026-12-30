# Live browser QA

Run from the integration checkout. The runner builds a disposable two-conductor network using a local Kitsune bootstrap/relay, starts three loopback `app-web` processes and serves the selected React checkout through its Vite development proxy. It streams paced synthetic AV1 over real QUIC/MoQ from conductor A to B and verifies the browser paints decoded frames. The two subscriber processes have independent transport sessions and watch grants. They share conductor B's agent identity. The invite-only refusal and acceptance checks use that same remote agent with different publisher allowlists.

## Requirements

Linux, Node 22.12+ (as required by Vite), npm, Rust/Cargo, Holochain and `hc` 0.7.3 on PATH, and a compatible `kitsune2-bootstrap-srv` with embedded relay support. Prepare the production social bundle with the repository build script and retain the committed directory bundle.

```bash
./scripts/build-social-dna.sh
cargo build --locked -p holochain-moq-app-web
npm ci --prefix frontend
npm ci --prefix scripts/live-qa
node scripts/live-qa/node_modules/playwright-core/cli.js install chromium firefox
```

Playwright uses its pinned browser builds from its normal cache or `PLAYWRIGHT_BROWSERS_PATH`. Use `install --with-deps chromium firefox` on a machine lacking browser system libraries. Chromium may be overridden with an absolute `QA_BROWSER_BIN` pointing to an installed Chromium or Chrome executable. Firefox automation requires Playwright's patched Firefox. Its system Firefox package may use a sandbox launcher incompatible with the runner. Keep the Chromium sandbox enabled where available. Set `QA_CHROMIUM_NO_SANDBOX=1` only for disposable local test environments where headless Chromium cannot start with its sandbox.

## Run and read results

```bash
node scripts/live-qa/run.mjs
QA_BROWSER=firefox node scripts/live-qa/run.mjs
QA_CHECKOUT=/path/to/reconciled-ui node scripts/live-qa/run.mjs
```

Use `npm ci --prefix /path/to/reconciled-ui/frontend` before the last command. `QA_CHECKOUT` selects the frontend under test. The integration checkout still supplies the hApp artifacts and default `app-web` binary. Set `QA_APP_WEB` to an absolute path to select a different build with `--media-port` and `--synthetic-profile` support. Record the frontend and backend revisions for comparison.

By default, the runner uses a 320×180 synthetic source and asserts the decoded canvas dimensions. Set `QA_SYNTHETIC_PROFILE=standard` to test the app’s default 1280×720 synthetic source. Both profiles use the same native AV1 pipeline. Screen capture uses the existing app settings.

Before starting media, the runner checks that the viewer can read the disposable publisher’s real Holochain profile across conductors. This records convergence separately from session discovery. Directory failure reports distinguish empty successful reads, HTTP failures and request timeouts. The remaining checks still run after a failure.

The runner prints its evidence directory under `TMPDIR` by default. Set `QA_ARTIFACT_ROOT` to an existing directory to retain evidence elsewhere. It writes the exact browser version and WebCodecs probe, assertions, browser errors, and bounded process logs with QA credentials and installation paths redacted. It captures no raw network trace, browser storage or conductor database. It returns nonzero for an assertion failure, startup failure or browser launch error. Browser-dependent cases require a successful launch and playback. Read the individual results to see how far the run progressed.

The runner uses ephemeral conductor, bootstrap, HTTP and media ports. It reserves a candidate loopback port for Vite and starts Vite with strict port binding. If another process takes that port between reservation and startup, rerun the suite. Services run in process groups created by this invocation. Cleanup closes browser contexts and sockets, signals the owned groups and removes the disposable directory. It never uses the current checkout's `.hc` state or a shared port and never matches process names.

The interruption case closes the real browser media WebSocket and requires a replacement socket and new decoded frames. The native app-web reconnect test exercises a different boundary, QUIC/MoQ interruption with reconnect and renewed admission. Run both before claiming full recovery. Physical screen, camera and microphone require separate coverage.

## Sound

The sound case shares the synthetic picture with `sound: "microphone"`, opens it in the browser, turns the sound on and records what the page sends to its audio output. It checks the level of the tone, that at most 5% of it is missing, that muting works on both sides, and that the picture is at most 100 ms from its sound. The encoder of a plain debug build is far too slow for the last one, because rav1e's generic code is compiled into `holochain-moq-codec-av1`. Build with `--config 'profile.dev.package.holochain-moq-codec-av1.opt-level=3'`, as CI does, or with `--release`. The runner puts `scripts/live-qa/arecord-tone.mjs` in front of the real `arecord`, so a constant tone is captured and never a real microphone. The app still looks for a capture device first. Without one the case is skipped, or fails with `QA_REQUIRE_SOUND=1`. On a machine without a sound card, name one:

```bash
sudo mkdir -p /dev/snd && sudo touch /dev/snd/pcmC0D0c
```

That tone says nothing about the picture. A second script sends beeps and flashes made at the same moment to the same two players, over connections with different delays, and measures the time between them. It needs `ffmpeg` with libopus and libaom, takes about a minute, and starts its own Vite server.

```bash
node scripts/live-qa/browser-sound.mjs
QA_BROWSER=firefox node scripts/live-qa/browser-sound.mjs
node scripts/live-qa/browser-sound.mjs 'uneven network'
```

Firefox needs an audio device for both, for example a PulseAudio server with `module-null-sink`. Chromium does without.

Firefox subtracts the output latency from both times of `getOutputTimestamp()`, so the pair says the sound is heard that much too early. The recorder in `sound-tap.mjs` corrects for that. The player uses only the first time, which is right in Firefox.

Neither script includes the delay of real loudspeakers or a real screen.


## Physical Wayland watch refresh

Use the same build on the publisher and viewer. Start a Wayland screen or window share with continuously changing 1280×720 content on the publisher. On the viewer, use its own loopback app-web address and allow its agent if the share is private. Repeat the procedure in Chrome and Firefox using fresh browser sessions. Record the full revision, exact browser versions and AV1 WebCodecs support. If qualifying both the app-web UI and the React UI in real mode, repeat on each entry point. [Wayland setup](WAYLAND-SCREEN-CAPTURE.md) · [Cross-platform setup](CROSS-PLATFORM-QA.md)

1. Join normally and confirm changing video. Save the viewer's `watch_id`, lifecycle operation and initial `watch.connected`, `watch.live` and `ws.first_frame` timestamps. Repeat fresh joins against the same source and comparable network conditions and compare with the physical 170 ms, 197 ms and 214 ms baseline.
2. While video is moving, reload the owning tab with Ctrl+R, then repeat with a hard reload. In Chrome use the Network panel's **Preserve log** setting and WS filter. In Firefox use **Persist Logs** and the WS filter. After each reload, verify the same watch ID and operation, one new video socket with HTTP 101 and selected subprotocol `moq-watch.v1`, and at least three newly displayed frames. Measure reload to fresh playback and require recovery comfortably before 30 seconds with no Watch click or new admission. Inspect only the selected response subprotocol and status when recording the handshake. Request headers and session storage contain the bearer.
3. Open the viewer URL in an independent tab from the address bar while the owner is still playing. Its state may show the current watch. It should have no video and no usable Leave control, and the owner should keep playing. Check an overlapping authorised reconnect in the automated socket test or by duplicating a tab in a browser that copies session storage. A copied grant can attach and the old socket should close with 4009. Expect one remaining video consumer.
4. To check genuine abandonment, close the owning browser session or terminate a disposable browser profile while streaming. Keep a separate unauthenticated tab polling. Confirm the final video socket closes and the queue stays empty while the underlying subscriber is still receiving media. The watchdog should record `watch.abandoned` after 30 seconds of owner inactivity plus the next watchdog tick. Verify Ready, no active watch or video socket and a publisher that can still serve viewers. Repeat with explicit Leave and verify that reload does not restart that watch.
5. Run the active-token and stale-token Rust regressions alongside the physical test. They check 401 for a missing or malformed video credential, 403 for a different or ended watch's credential, owner-only state attendance, and continued delivery to the active owner during unauthorised attempts. Use disposable test credentials for these checks.

From the viewer machine, capture the following before and after refresh and during the owner-absent interval. The state request below is anonymous. Do not use it to measure whether the browser's authenticated polling stopped.

```bash
viewer=http://127.0.0.1:4480
curl -fsS "$viewer/api/state" | jq '{state, watch_id: .watch.watch_id, diag}'
curl -fsS "$viewer/api/diagnostics" | jq '{
  liveness, resources,
  watch: .current_watch,
  recent_watch: [.recent[] | select(.kind == "watch")][0],
  viewer: .media.viewer
}'
```

Record the rendered-frame result with the lifecycle events and both contact ages. Use the page's Media stats when available, or inspect the canvas and a moving source in both browsers. The synthetic browser runner separately asserts that the replacement socket's first media message is a keyframe and that the fresh page paints three frames on the original watch.
