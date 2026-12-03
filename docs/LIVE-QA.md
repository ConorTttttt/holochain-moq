# Live browser QA

Run from the integration checkout. The runner builds a disposable two-conductor network using a local Kitsune bootstrap/relay, starts three loopback `app-web` processes and serves the selected React checkout through its Vite development proxy. It streams paced synthetic AV1 over real QUIC/MoQ from conductor A to B and verifies the browser paints decoded frames. The two subscriber processes have independent transport sessions and watch grants. They share conductor B's agent identity. The invite-only refusal and acceptance checks use that same remote agent with different publisher allowlists.

## Requirements

Linux, Node 22.12+ (as required by Vite), npm, Rust/Cargo, Holochain and `hc` 0.7.0 on PATH, and a compatible `kitsune2-bootstrap-srv` with embedded relay support. Prepare the production social bundle with the repository build script and retain the committed directory bundle.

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

The interruption case closes the real browser media WebSocket and requires a replacement socket and new decoded frames. The native app-web reconnect test exercises a different boundary, QUIC/MoQ interruption with reconnect and renewed admission. Run both before claiming full recovery. Physical screen, camera, microphone and browser audio require separate coverage.
