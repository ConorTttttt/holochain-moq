# Native Wayland screen capture

Launch the Linux broadcaster as the logged-in graphical desktop user. Choose **Screen** in the app and select one monitor or window in the system dialog. Start with a non-sensitive test window. Application access settings govern which Holochain agents can watch after the compositor grants capture.

## Ubuntu GNOME setup

Run these checks in a terminal opened from the desktop. A separately created D-Bus session will have different portal state from the desktop's session bus.

```bash
printf '%s\n' "${XDG_SESSION_TYPE:-}" "${WAYLAND_DISPLAY:-}"
sudo apt-get install gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-pipewire \
  pipewire xdg-desktop-portal xdg-desktop-portal-gnome
gst-inspect-1.0 pipewiresrc
busctl --user get-property org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop \
  org.freedesktop.portal.ScreenCast version
busctl --user get-property org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop \
  org.freedesktop.portal.ScreenCast AvailableSourceTypes
```

Check that `pipewiresrc` exposes `fd`, `path` and `on-disconnect=eos`. The development environment has PipeWire 1.6.2, GStreamer 1.28.2 and ScreenCast API 5. Monitor and window support use bits 1 and 2 of `AvailableSourceTypes`. The portal's compositor backend controls which choices appear, and some compositors expose monitor capture only.

Use the existing conductor and native Windows setup for the networked test. Keep TCP ports 3000, 4444 and 4480 on loopback and follow the scoped UDP 4443 instructions. On A, set the following in the app-web launch terminal before starting app-web. Confirm that the installed library resolves to SVT-AV1 2.3.x. [Cross-platform QA](CROSS-PLATFORM-QA.md) · [Windows viewer setup](WINDOWS-VIEWER-SETUP.md) · [Encoder setup](../crates/codec-av1/README.md)

```bash
ldconfig -p | grep libSvtAv1Enc.so.2
export HOLOCHAIN_MOQ_AV1_ENCODER=svt
export HOLOCHAIN_MOQ_SVT_IN_FLIGHT=1
cargo build --release --locked -p holochain-moq-app-web
```

Use `target/release/holochain-moq-app-web` with the existing launch flags.

## Local GNOME acceptance

From the candidate checkout, use a terminal in the actual GNOME Wayland session. Build the candidate once, then select a monitor and a single window in the two separate runs. Keep non-sensitive content moving continuously for each 30-second sample. The benchmark does local capture and AV1 encoding without a conductor or a network share.

```bash
cache=/mnt/holochain/build-cache/moq-wayland
export TMPDIR="$cache/tmp" CARGO_TARGET_DIR="$cache/target"
export HOLOCHAIN_MOQ_AV1_ENCODER=svt HOLOCHAIN_MOQ_SVT_IN_FLIGHT=1
mkdir -p "$TMPDIR" "$cache/logs"
cargo +1.99.0 build --release --locked -p holochain-moq-screenshare --bin media-bench

for selection in monitor window; do
  printf 'Choose a %s in the GNOME picker.\n' "$selection"
  GST_DEBUG_NO_COLOR=1 GST_DEBUG='pipewiresrc:6,pipewirepool:5,videorate:5' \
    PIPEWIRE_DEBUG=3 "$CARGO_TARGET_DIR/release/media-bench" \
    --source screen --width 1280 --height 720 --fps 15 --seconds 30 --json \
    >"$cache/logs/wayland-$selection.json" 2>"$cache/logs/wayland-$selection.stderr"
  printf '%s exit status %s\n' "$selection" "$?"
done
```

Record the candidate SHA, selected source, capture and encode FPS, encoded frame count, dropped frames and end reason. Check stderr for SVT-AV1 initialization, the PipeWire node and buffer type, and whether `pipewiresrc` renegotiates after receiving frames. Expected results are moving 1280×720 content and approximately 15 FPS during continuous updates. Verify visible motion in the viewer during the paired test. A static source may deliver fewer frames.

Run the same benchmark again and dismiss the picker. It should report cancellation and leave no capture process or sharing indicator. For revocation, grant a source, then stop sharing from GNOME's indicator while the benchmark is running. Expect a terminal capture error, removal of the indicator and exit of the GStreamer child. Finally, let an approved run reach its duration and check the same cleanup. Preserve the separate stderr logs for each case.

If the picker fails, verify the session environment and inspect `journalctl --user -u xdg-desktop-portal -u xdg-desktop-portal-gnome -u pipewire`. A screen request on Wayland always uses the portal, even when XWayland sets `DISPLAY`. X11 sessions use `ximagesrc` with the configured display. Synthetic is a separately selected source.

## PipeWire negotiation failure and regression

The Ubuntu 26.04.1 failure trace from `74e5a581ec2129ad8f0edf107f11a9aca7263a0c` shows that GStreamer 1.28.2 connected to the portal's selected node 66 over its inherited PipeWire 1.6.2 connection. It negotiated progressive 3840×2160 BGRA at variable rate (`0/1`, maximum `30/1`) and received eight 33,177,600-byte MemFd buffers. That stream reached the streaming state and dequeued two frames. The GNOME parent-window warning occurred during portal setup and the subsequent grant delivered frames.

At 166.7 ms, downstream caps changed from `0/1` to `20000/827`, which matches the first two frame timestamps about 41.35 ms apart. At 170.7 ms, `pipewiresrc` disconnected to renegotiate. Buffer teardown under `on-disconnect=eos` sent EOS downstream. The reconnect was still in `connecting` when GStreamer set the source to flushing at 171.5 ms. `wait_negotiated` returned an error from that flushing path. The trace has no PipeWire stream-state transition to `error`. Initial buffer allocation and the inherited connection had already succeeded before the rate change.

GStreamer 1.28.2's `videorate` guesses a rate from the first two timestamps when the output caps allow variable rate, then requests upstream reconfiguration. PipeWire 1.6.2's GStreamer source reconnects when its peer caps change and emits EOS when that disconnect removes its buffers. Fixing the output caps at the requested rate removes the startup guess. Explicit drop-only mode discards early frames and allows gaps when updates are sparse. The physical failure used system memory through MemFd and required no DMA-BUF modifiers. [GStreamer videorate 1.28.2](https://raw.githubusercontent.com/GStreamer/gstreamer/1.28.2/subprojects/gst-plugins-base/gst/videorate/gstvideorate.c) · [PipeWire GStreamer source 1.6.2](https://raw.githubusercontent.com/PipeWire/pipewire/1.6.2/src/gst/gstpipewiresrc.c)

Reproduce the negotiation sequence with a private PipeWire daemon and a moving BGRA test source that advertises `0/1`. The script needs `dbus-run-session`, PipeWire tools, WirePlumber, Python 3, jq and the GStreamer debug plugin for `capssetter`.

```bash
TMPDIR=/mnt/holochain/build-cache/moq-wayland/tmp \
  dbus-run-session -- scripts/live-qa/wayland-pipewire-negotiation.sh
```

The minimal capture, conversion and scaling stages succeed. With the original rate element, the isolated stream disconnects after guessing a new rate, both with and without the input format list. The repaired pipeline produces about 45 distinct packed 1280×720 I420 frames from 90 source frames. The Rust regression also exercises sparse input and checks that it produces one output frame per update.

## Capture architecture and resource lifecycle

```text
ScreenSource::open
  → Linux XDG ScreenCast portal over a dedicated session-bus connection
  → CreateSession → SelectSources → Start → OpenPipeWireRemote
  → gst-launch-1.0 pipewiresrc (portal fd and selected node)
  → convert, scale and cap frame rate → packed I420 → bounded FrameQueue
  → existing rav1e or SVT-AV1 → existing authenticated MoQ publication
```

- Subscribe to each `Request.Response` before issuing its method call, using the path derived from the connection's unique bus name and request token. Subscribe to `Session.Closed` before requesting the session. User dismissal, explicit denial, portal failure and loss of the portal owner surface as errors. Portal response code 2 groups miscellaneous failures and can include a backend rejection. On GNOME, cancellation can make the request response and session closure ready together. A bounded wait lets the pending response report cancellation while a closed session remains ineligible to start capture.
- Request a single monitor or window from the supported types. Each share obtains a fresh grant. The application supplies no restore token and requests no persistent permission. The picker uses an empty parent-window handle because the application server and CLI have no native parent window.
- Require exactly one node from `Start`. Pass the scoped remote descriptor to GStreamer through the child's stdin and pass the numeric node ID through `pipewiresrc path`. This avoids a global PipeWire connection and keeps the descriptor out of the app's other children. The source uses the shared packed-I420 reader and the existing two-frame, drop-oldest source queue. Fixed output dimensions protect the encoder from input size changes. The Wayland pipeline uses fixed output-rate caps with drop-only frame selection, so sparse compositor updates stay sparse.
- Wait for permission and a first converted frame before announcing a session. The picker has a two-minute timeout after the portal is discovered. First-frame startup has a ten-second timeout after the PipeWire connection is authorised. Stop and application shutdown can cancel an outstanding web screen request.
- On portal closure, bus loss, PipeWire EOS or process failure, the source reports a terminal capture error and the existing share path ends its session. Frames already in the encoder or transport may drain. Drop stops and reaps GStreamer and joins the raw reader. The portal task closes a pending request and the session with bounded waits, then disconnects from D-Bus. The portal also reclaims grant state when the D-Bus client disappears. The GStreamer subprocess receives a parent-death signal on Linux.
- The Linux-only D-Bus dependency lives in the capture crate. The standard Windows viewer uses the existing AV1 payload, TLS fingerprint and challenge-response admission. Capture setup touches neither the local control binds nor conductor state or DNA bundles.

[ScreenCast API](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html) · [Request API](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Request.html) · [PipeWire 1.6.2 GStreamer source](https://raw.githubusercontent.com/PipeWire/pipewire/1.6.2/src/gst/gstpipewiresrc.c)

## Physical acceptance on Ubuntu and native Windows

After the local GNOME monitor and window checks succeed, use the same candidate SHA on both computers. Reuse each machine's own conductor identity and committed DNA bundles. On A, use `source=screen` with `access=allowed` and B's real agent key. Only bring up the existing scoped MoQ UDP listener on the LAN. A and B should each open the viewer controls on their own loopback URL.

| Case | Evidence to record | Status |
| --- | --- | --- |
| Grant one monitor | The system picker grants access. B displays changing desktop content at 1280×720. | Not run |
| Grant one window | Move and resize a test window while its contents change. B displays the selected window. | Not run |
| Deny permission | The app reports the denial. The request produces no live session or media. | Not run |
| Cancel selection | Dismiss the picker. The app returns to Ready and a new share opens a fresh picker. | Not run |
| Stop and restart | For five cycles, stop and grant again. Verify the portal sharing indicator, GStreamer child and publisher UDP socket disappear after each stop. | Not run |
| Stop from the compositor | Use GNOME's sharing indicator to revoke the grant. Record the last frame, session removal and viewer terminal state. | Not run |
| Close the selected window | The stream ends if the compositor closes the node or the session. Record the reported error and window-to-end time. | Not run |
| Change display resolution | Change A's monitor mode while sharing. Record whether framing resumes and check 1280×720 output. If the compositor ends the session, check that a fresh grant works. | Not run |
| Shutdown | Shut down app-web with a picker open and repeat during a live share. Confirm the dialog or indicator closes, and record child and socket cleanup. | Not run |
| Private viewing and load | Run 60 seconds of continuously changing content with SVT-AV1. Verify B's permitted key sees motion and verify a second run with an empty allowlist denies B with zero media. | Not run |
| X11 and synthetic | Confirm X11 capture on a real Xorg session when available, and switch to synthetic explicitly. | Not run on the physical pair |

On A and B, capture diagnostics locally at the start of steady motion and at least 60 seconds later. Divide the changes in `frames_captured`, `frames_encoded`, `objects_published`, and `objects_forwarded` by the actual interval. Capture FPS here means frames delivered to the encoder queue after GStreamer rate limiting. Record `source_dropped`, `encoder_queue_dropped` and viewer `queue_dropped` deltas. Sample queue depth and capacity each second and count visible freezes while the content keeps moving. Record process CPU from `media.process.cpu_percent_since_last` and sample GStreamer's CPU separately with `pidstat` or an equivalent process monitor.

```bash
date -u +%FT%TZ
curl -fsS http://127.0.0.1:4480/api/diagnostics | jq '.media'
curl -fsS http://127.0.0.1:4480/api/media/timings | jq
```

Match timings by `media_ts_ms` for the same session and use synchronised clocks for cross-host differences. Record capture-to-encode, handoff-to-arrival and arrival-to-forwarding where present. Use a camera pointed at both screens with a running stopwatch to measure actual glass-to-glass delay and report median and range. The timing endpoint covers server stages and does not measure screen presentation. Keep the Watch page foregrounded.

Save timestamps, full SHAs, OS, portal, GStreamer, PipeWire, encoder and browser versions, listener addresses, per-stage FPS, CPU, queue metrics, latency and errors. Acceptance requires changing 720p content at approximately 15 FPS, bounded queues and clean termination. Leave the PR in draft until the physical results are reviewed.

## Automatic publisher finalisation

Use the same candidate on the GNOME Wayland publisher and native Windows subscriber. Before each case, start an allowed screen or window share, join from the subscriber and confirm changing video. Record the candidate SHA, browser and OS versions, the publisher operation ID and the session ID. Run with the publisher UI closed after granting the capture permission. Leave the subscriber browser open so you can see its terminal behaviour.

| Action | Expected publisher result |
| --- | --- |
| End Broadcast | Ready, no terminal error, session removed. Repeat for five consecutive broadcasts. |
| Close the captured window | Ready within five seconds of capture termination. If the portal reports a capture error, retain `capture_failed` and the cause. A clean EOF records `share.ended`. |
| Revoke permission with the GNOME sharing indicator | Ready within five seconds of capture termination. Record the matching terminal event and capture error if the portal reports one. |
| Terminate only the test share’s GStreamer subprocess | Ready within five seconds, with `capture_failed` and a meaningful cause. |
| Cancel the permission picker | Ready, no announced session, and a subsequent share can obtain a fresh grant. |
| Click End Broadcast as the capture terminates | A single terminal transition and a usable Ready state. An actual capture failure remains visible if the pipeline already observed it. |
| Shut down during capture or while the picker is open | The owned capture and UDP listener are released. A live session is ended using the usual drain path. |
| Start again after each terminal case | A new session ID and successful subscriber playback without a cleanup Stop request or HTTP 409. |

Measure from the capture ending to the Ready state. For the unattended case, issue **no** application requests for five seconds after termination, then query the publisher. Take another state snapshot to verify that the terminal error persists. This separates automatic finalisation from any behaviour of a polling UI.

```bash
publisher=http://127.0.0.1:4480
curl -fsS "$publisher/api/state" | jq '{state, share, last_error, last_error_kind}'
curl -fsS "$publisher/api/diagnostics" | jq '{resources, recent: [.recent[] | select(.kind == "share")][0]}'
curl -fsS "$publisher/api/sessions" | jq .
ss -H -lun 'sport = :4443'
```

Check that the scoped GStreamer child and portal indicator disappear, the old session is absent from the subscriber’s discovery list, and the subscriber sees the stream end. Verify encoder and MoQ publication errors with the automated regressions. Repeat same-watch reload and reconnect in both browsers on the resulting revision. [Chrome and Firefox verification](LIVE-QA.md#physical-wayland-watch-refresh)

## Development verification

The candidate starts at `0fdc6cfa4874033ce0e827daf7617d6b47e0381b`. Tests ran in a separate worktree and used a private session bus, private PipeWire daemon, loopback sockets or an isolated X server as applicable.

| Check | Result |
| --- | --- |
| Linux regression suites | 200 tests passed across video, screen-linux, screenshare, app and app-web. Includes synthetic capture, queue bounds, local admission and MoQ, and mock portal grant, early response, cancel, deny, failure, stop and revocation. The portal test requires `dbus-daemon`. |
| Local desktop preflight | The GNOME portal reported API version 5 and source mask 7. This check queried properties only. |
| PipeWire FD handoff | An isolated PipeWire daemon provided generated video to GStreamer through an inherited connection descriptor. The pipeline emitted 47 packed 1280×720 frames with changing content from 90 source buffers at a nominal 30 FPS. |
| X11 regression | Xvfb produced two different 640×480 I420 captures after changing the root-window colour. A 320×240, 10 FPS screen-source smoke test handed off 16 AV1 objects with rav1e and 41 with SVT-AV1 2.3.0. |
| Windows executable | `cargo build --locked --target x86_64-pc-windows-gnu -p holochain-moq-app-web` cross-linked a native x64 Windows executable from Linux using MinGW and a static Windows-target libsodium. The native MSVC toolchain and playback on Windows were unavailable. |
| Bundle integrity | The committed hApp and both compiled DNAs match the SHA-256 digests in the cross-platform runbook. |

```bash
cargo test --locked -p holochain-moq-video -p holochain-moq-screen-linux \
  -p holochain-moq-screenshare -p holochain-moq-app-web -p holochain-moq-app
```

## Current limitations

The backend handles one visual source per share. Cursor and window picker behaviour depend on the compositor. A compositor can interrupt a stream during a mode change and require a new share. A static desktop may deliver fewer than 15 frames per second by design. In the web app, local state requests wait while the screen-start request is awaiting the picker. The stop route and shutdown can cancel it independently. Live capture on the Ubuntu and Windows pair, picker behaviour in GNOME, and the performance target require physical review. Existing slow-subscriber transport work is tracked separately. [Cross-platform QA](CROSS-PLATFORM-QA.md)
