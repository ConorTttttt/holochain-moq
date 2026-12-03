# Integration release acceptance

The React app remains a loopback development and QA frontend. The static app-web frontend is the release baseline. Make the replacement decision on a named commit with a recorded browser and deployment matrix.

## Functional requirements

- [x] Real Backend mode uses real session, profile, follow and moderation APIs. Simulation is an explicit mode.
- [x] A synthetic AV1 publisher and real remote viewer have demonstrated session discovery and browser decoding in Chromium. Previous two-conductor evidence includes profile discovery and verified follows.
- [x] Social API returns 503 for a directory-only connection. The media directory remains usable.
- [ ] On the release build, verify refresh during an active watch, public and invite-only playback, unauthorised rejection, concurrent independent viewers, publisher stop and discovery removal, plus browser socket and native transport recovery. Record each assertion in the progress report.
- [ ] Verify the reconciled UI on the same release commit and retain its test and live browser evidence.

## Security requirements

- [ ] Run the Vite HTTP and WebSocket loopback Host and same-origin Origin regressions. Repeat the rejection checks on the proposed deployment ingress, including cross-origin upgrades and malformed origins.
- [ ] Verify scoped bearer ownership for stop and video WebSocket admission. Exercise missing, incorrect, expired and other viewers' tokens. Session IDs must confer no authority. Confirm credentials stay out of URLs, browser persistence, diagnostics and logs.
- [ ] Verify that private media never reaches an unauthorised peer and that a permitted viewer re-proves identity after a transport reconnect. Verify local conductor identity determines social writes.
- [ ] Verify the production social bundle contains the production integrity and coordinator zomes only.

## Holochain compatibility

- [x] The original directory DNA hash is `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY`. Baseline DNA SHA-256 is `531b5aa2ccdbaea64d384616e56fd37f3701fed0a0a4d70942d7730b07ac8f71`. Baseline hApp SHA-256 is `b0def8ef1f143d437d482fce97b14bd57148565a46bd9b900fb6bb229ba99197`.
- [x] A disposable existing-install test preserved directory CellId, agent and existing endpoints while adding the social app, then verified the cells and data after conductor restart.
- [ ] Rerun directory and social Sweettests and the boundary suite on the release candidate with Holochain 0.7.0. Verify existing directory-only and dual-role installs. Install social beside directory under the existing identity. Exercise restart and rollback on a copy of representative installation data.

## Browser and manual requirements

- [ ] Record exact browser versions, operating systems and codec capability for Chromium and Firefox separately. Check real-mode navigation, initial and late join, active refresh and rejoin, deliberate disconnect, recovery, stop, unsupported browser behaviour and console errors.
- [ ] With a physical capture target, verify Linux screen capture start, permission denial where applicable, display selection, correct dimensions, remote playback and stop. Validate native camera and mic for distributions advertising them. Synthetic video verifies the media path without exercising capture hardware.
- [ ] Verify social unavailability in the UI and recovery after restoring normal backend access. Confirm absence of simulated sessions and profiles in real mode.
- [ ] If browser audio is a release requirement, deliver it and run its dedicated tests. The current React viewer is video-only. [Browser audio plan](BROWSER-AUDIO-PLAN.md)

## Known release blockers and restrictions

- Chromium and Firefox decoded synthetic AV1, but neither restored its browser media socket automatically after interruption. The native QUIC reconnect assertion passed separately. Chromium logged a favicon 404. Some fresh DHT lookups also timed out. [Round 4 results](INTEGRATION-PROGRESS.md)
- Sustained slow-subscriber staleness has previously exceeded the baseline test bound. Verify the dedicated transport work and the original assertion under load before closing that failure.
- Bind HTTP control and conductor admin interfaces to loopback. App-web provides local control without deployment-grade user authentication. The Vite development proxy is a QA surface. Keep it off public networks and keep the conductor admin socket private.
- A shared or remote deployment requires documented authentication and authorisation for the control API, secure delivery over HTTPS/WSS, strict ingress origin policy and a deployment-specific security review.
- Keep the original static frontend available for rollback. Rollback must use the existing installation and preserve the directory DNA identity and persisted data.

## Static frontend replacement decision

Require one reviewed candidate to clear every applicable gate in this document. Attach frontend typecheck, unit and proxy regressions, production build, Rust tests, both browser runs, manual screen capture evidence and rollback results. The browser run must show at least three fresh decoded canvas frames after refresh and rejoin. After forced socket close, require a replacement socket within 12 seconds and at least three new decoded frames within the next 15 seconds. Verify that a second subscriber stays live when the first leaves, that unauthorised viewers receive no media, and that a stopped session disappears from a remote viewer's directory. Record browser support and unresolved limitations in release notes, with explicit approval for any browser excluded from the supported matrix. Confirm the approved deployment topology and data-preserving rollback before switching the default entry point.
