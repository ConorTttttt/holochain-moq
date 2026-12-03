# Linux to Windows physical acceptance

Computer A runs the Linux broadcaster. Computer B runs its own conductor, app-web and React dev server, and uses a Windows browser. Start with the native x64 procedure in [Windows viewer setup](WINDOWS-VIEWER-SETUP.md). Use its WSL2 procedure if the Windows build or conductor preflight fails. Record which stack actually ran. Both machines must use the same reviewed Git SHA and committed bundles.

## Candidate checkout

Use the integration repository URL and the full candidate SHA supplied with the handoff. If the candidate is supplied as a Git bundle, clone from that bundle path instead. The commands verify the checkout before any build or install.

```bash
read -rp 'Candidate repo URL or Git bundle path: ' MOQ_REPO
read -rp 'Reviewed candidate SHA: ' MOQ_RC
git clone "$MOQ_REPO" moq-physical-qa
cd moq-physical-qa
git checkout --detach "$MOQ_RC"
test "$(git rev-parse HEAD)" = "$MOQ_RC"
git status --short
```

The physical QA candidate keeps the registry versions `moq-transport = 0.16.2`, `moq-native-ietf = 0.10.0` and `web-transport = 0.10.9`, with exact manifest pins and the existing lockfile checksums. Use `cargo build --locked`. The previously reproduced impaired slow-viewer cancellation is an open release gate. Keep the isolated subgroup-cancellation backport in transport review and qualify the fix with the original fanout and impaired-path assertions before shipping it. [Transport experiment and patch](https://github.com/ConorTttttt/holochain-moq/blob/468a6b193abd57ef0ace266ca0d6d636450398c1/docs/SLOW-SUBSCRIBER-ANALYSIS.md)

## Networking

Use a trusted LAN with client isolation disabled. Reserve A's and B's IPv4 addresses in DHCP for the test. The examples use `192.168.1.10` for A and `192.168.1.20` for B. Substitute the actual addresses. With default WSL2 NAT, A should see traffic from B's Windows LAN address. In mirrored mode confirm the observed source address.

| Service | Listen address | Required network access |
| --- | --- | --- |
| Holochain admin | Loopback TCP 4444 on each machine | Local app-web and local CLI |
| Rust HTTP and browser video WebSocket | `127.0.0.1:4480` on each machine | Local client and local Vite |
| React/Vite | `127.0.0.1:3000` on each machine | Local browser, including WSL localhost forwarding on B |
| Direct MoQ | A's LAN IPv4, UDP 4443, while sharing | B to A and stateful UDP replies |
| Kitsune2 bootstrap and Iroh relay | Shared HTTPS service | Outbound TCP 443 from both machines, and stateful replies |
| Iroh address discovery and direct peer path | Iroh selects UDP sockets | Outbound UDP 7842 to the relay when provided. Direct peer UDP uses dynamically selected endpoints. The relay path allows both conductors to communicate with inbound connections blocked. |

Using the Holochain Foundation test service for bootstrap and relay avoids inbound Holochain firewall rules on A or B. Use the same URL on both, or the same operator-provided trusted HTTPS bootstrap and relay URLs. The public service is for tests and has no uptime guarantee. Keep DNS and clock synchronisation working. The Iroh relay carries Holochain discovery traffic. The MoQ viewer still needs a direct route to A's UDP socket. [Holochain network infrastructure](https://developer.holochain.org/resources/howtos/running-network-infrastructure/)

On A, with UFW already active and default-deny inbound, add just the scoped UDP rule. Run `ip -4 -brief address` to identify A's LAN interface. On a system with a different firewall, use the equivalent rule in its active ruleset.

```bash
A_IP=192.168.1.10
B_IP=192.168.1.20
LAN_IF=enp3s0
sudo ufw status verbose
sudo ufw allow in on "$LAN_IF" proto udp from "$B_IP" to "$A_IP" port 4443
# After QA
# sudo ufw delete allow in on "$LAN_IF" proto udp from "$B_IP" to "$A_IP" port 4443
```

B needs no inbound Windows firewall allow rule. On a managed default-deny outbound Windows network, request UDP to A port 4443 and outbound service access as above, including in the Hyper-V/WSL policy if applicable. For a host that uses Windows Defender Firewall to restrict outbound traffic, the narrow MoQ exception in an elevated PowerShell is:

```powershell
New-NetFirewallRule -Name MoqPhysicalQa -DisplayName "MoQ physical QA to Linux" -Direction Outbound -Action Allow -Protocol UDP -RemoteAddress 192.168.1.10 -RemotePort 4443 -Profile Private
# After QA
# Remove-NetFirewallRule -Name MoqPhysicalQa
```

Verify TCP 3000, 4444 and 4480 listen only on loopback. Do not add LAN allow rules or router forwards for them. The host browser joins via its own Vite URL. Both media capture and publisher access settings are controlled locally on A.

## Linux install and launch

These x86-64 Ubuntu commands apply to A and to the Ubuntu userland on B under WSL2. Run the GStreamer block only on A. Install the release assets into the current user's PATH.

```bash
set -e
sudo apt-get update
sudo apt-get install -y ca-certificates curl git build-essential clang cmake pkg-config perl xz-utils jq iproute2
mkdir -p "$HOME/.local/bin" "$HOME/.local/opt"
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"
hc_release=https://github.com/holochain/holochain/releases/download/holochain-0.7.0
curl -fsSL "$hc_release/hc-x86_64-unknown-linux-gnu" -o "$HOME/.local/bin/hc"
curl -fsSL "$hc_release/holochain-x86_64-unknown-linux-gnu" -o "$HOME/.local/bin/holochain"
(
  cd "$HOME/.local/bin"
  sha256sum -c <<'SHA'
f1eca56b97bc2261324e00e0e86a274f7dc8363f73264e697fd0c0216b2aac23  hc
ffa40a0c6fab5ce062c4af76328dfe2de143256ddf791a504d72bca698a9ba20  holochain
SHA
)
chmod +x "$HOME/.local/bin/hc" "$HOME/.local/bin/holochain"
holochain --version
hc --version

curl -fsSL https://sh.rustup.rs -o "$HOME/.local/opt/rustup-init.sh"
sh "$HOME/.local/opt/rustup-init.sh" -y --profile minimal --default-toolchain 1.99.0
node_dist=https://nodejs.org/dist/v22.22.0
node_archive=node-v22.22.0-linux-x64.tar.xz
(
  set -e
  cd "$HOME/.local/opt"
  curl -fsSLO "$node_dist/$node_archive"
  curl -fsSLO "$node_dist/SHASUMS256.txt"
  awk -v archive="$node_archive" '$2==archive' SHASUMS256.txt | sha256sum -c -
  tar -xf "$node_archive"
)
export PATH="$HOME/.local/opt/node-v22.22.0-linux-x64/bin:$PATH"
rustc +1.99.0 -V
node --version
npm --version
```

Add those PATH exports to your shell profile or repeat them in each new terminal. The release executables require a compatible glibc. If the loader reports a missing GLIBC symbol, use a supported Ubuntu release or build the same Holochain version from source. [Official release assets and checksums](https://github.com/holochain/holochain/releases/expanded_assets/holochain-0.7.0)

From the checkout root, build app-web and provision **once per machine**. `hc sandbox generate` packs the installation into a dedicated local state directory and creates a fresh key in its embedded lair. The hApp is packed from the two committed DNA bundles. Use the same URLs and no network seed override. A seed override would change the original directory DNA identity.

```bash
set -e
sodium_base=https://download.libsodium.org/libsodium/releases
export SODIUM_DIST_DIR="$HOME/.local/opt/moq-sodium"
mkdir -p "$SODIUM_DIST_DIR"
curl -fsSL "$sodium_base/libsodium-1.0.22-stable.tar.gz" -o "$SODIUM_DIST_DIR/LATEST.tar.gz"
curl -fsSL "$sodium_base/libsodium-1.0.22-stable.tar.gz.minisig" -o "$SODIUM_DIST_DIR/LATEST.tar.gz.minisig"
cargo +1.99.0 build --locked -p holochain-moq-app-web
npm ci --prefix frontend
MOQ_STATE="$HOME/.local/state/moq-physical-qa"
MOQ_BOOTSTRAP=https://dev-test-bootstrap2.holochain.org/
MOQ_RELAY=$MOQ_BOOTSTRAP
install -d -m 700 "$MOQ_STATE" "$MOQ_STATE/bundle"
test ! -e "$MOQ_STATE/.hc"
sha256sum -c <<'SHA'
531b5aa2ccdbaea64d384616e56fd37f3701fed0a0a4d70942d7730b07ac8f71  dna/workdir/moq_directory.dna
b0def8ef1f143d437d482fce97b14bd57148565a46bd9b900fb6bb229ba99197  dna/workdir/moq_directory.happ
7231164e2d7ba64e2284ae6a91b9fc7601bb6fcfd25c5efa409ade216cad728d  dnas/moq_social/workdir/moq_social.dna
SHA
cp dna/workdir/moq_directory.dna dnas/moq_social/workdir/moq_social.dna "$MOQ_STATE/bundle/"
sed 's|../../../dna/workdir/moq_directory.dna|./moq_directory.dna|' \
  dnas/moq_social/workdir/happ-combined.yaml > "$MOQ_STATE/bundle/happ.yaml"
hc app pack "$MOQ_STATE/bundle"
(
  cd "$MOQ_STATE"
  hc sandbox -f 4444 generate "$MOQ_STATE/bundle/holochain_moq.happ" \
    -a holochain_moq --root "$MOQ_STATE" -d conductor --in-process-lair \
    network --bootstrap "$MOQ_BOOTSTRAP" quic "$MOQ_RELAY"
)
```

Choose a local lair passphrase when prompted. Start the conductor in its own terminal. Enter the same passphrase on every restart. The generated admin interface uses Holochain's loopback default. The app attaches its local application WebSocket as needed. The two computers share public bundle bytes only. Keep `.hc`, conductor databases, lair files, and the transport private key local.

```bash
cd "$HOME/.local/state/moq-physical-qa"
hc sandbox -f 4444 run --all
```

On A, use a graphical Xorg session as the logged-in desktop user. The screen source launches GStreamer's `ximagesrc` with the current `DISPLAY`, scales to 1280×720 at 15 fps, and sends I420 to the Rust encoder. The web flow uses the current X display. On Wayland, Xwayland may show only X11 windows or a blank screen. Log into Xorg for the full desktop test.

```bash
sudo apt-get install -y gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-x x11-utils tcpdump
gst-inspect-1.0 ximagesrc
printf '%s\n' "$XDG_SESSION_TYPE" "$DISPLAY"
xdpyinfo >/dev/null
```

On A, in a second terminal at the checkout root, start app-web. For the standard phase, stop the active share and restart only app-web with `--synthetic-profile standard`. Screen capture uses the same settings under either synthetic profile.

```bash
A_IP=192.168.1.10
RUST_LOG=info target/debug/holochain-moq-app-web --app-id holochain_moq \
  --admin 127.0.0.1:4444 --bind 127.0.0.1 --port 4480 \
  --media-bind "$A_IP:4443" --media-advertise "$A_IP:4443" \
  --synthetic-profile compact
```

In a third terminal at the checkout root:

```bash
unset VITE_API_TARGET
npm --prefix frontend run dev -- --strictPort
```

Open `http://127.0.0.1:3000/?backend=real`. Inspect local listeners using `ss -ltnp` and, while sharing, `ss -lunp`. For localhost-only tests, omit both media flags. A concrete bind is advertised automatically unless an override is supplied. A wildcard bind requires a concrete advertised IP and port. The advertised address changes only the routing address. The viewer still verifies the Holochain-advertised certificate fingerprint and the TLS handshake signature. Invite-only viewing still requires a signed challenge from the viewing conductor.

## Ordered acceptance record

Mark each item **Pass**, **Fail**, or **Not run** and attach evidence. All physical rows start **Not run**. Preserve UTC timestamps and export only sanitised logs. Redact watch tokens, passphrases, private keys and browser WebSocket request headers.

| # | Action | Pass evidence |
| --- | --- | --- |
| 1 | Check `/api/state` and `/api/sessions` on both local apps. Open the React frontend in Real Backend mode. Inspect listeners. | Both are `ready`, sessions return a JSON list and each startup log confirms the social DNA. Control TCP sockets are loopback. |
| 2 | On each machine run `hc client call -p 4444 list-cells` and `hc client call -p 4444 list-dnas`. Compare against `/api/state`. | A and B have different agent public keys. Each machine has the same two DNA hashes and uses its own state directory. |
| 3 | On A publish a uniquely named Linux channel profile. On B look up A's real key and the profile, before starting a stream. | B reads the exact name and bio from its own social API. Record propagation time. |
| 4 | Start a public compact synthetic share on A. Use a unique title. | A reports `live`, increasing `objects_published`, and the A LAN address listens on UDP 4443. |
| 5 | Refresh Browse on B, select the session by title and Watch. | B sees the session ID authored by A and paints advancing video at 320×180. Record discovery time, first frame and frame count over 10 s. |
| 6 | Stop compact, leave the old watch, restart A's app-web with the standard profile and repeat. | B discovers the new session and paints advancing 1280×720 video. Record the same measurements. |
| 7 | Stop synthetic and launch source `screen`. On A display a non-sensitive, visibly changing stopwatch and move a test window. | Linux app reports source `screen`, publication continues and the X11 capture process remains running. |
| 8 | Watch from B and compare both displays. | Windows shows the moving window and changing stopwatch at 1280×720. Use a camera showing both displays in the same shot to measure glass-to-glass delay. Record several samples and the median and range. |
| 9 | Watch the physical stream in Chromium and Firefox separately. Leave each watch before changing browsers. | Each browser decodes moving frames. Record actual browser builds and frame counts. Capture codec or console errors. |
| 10 | Refresh during an active watch and rejoin. Then briefly interrupt B's LAN connection, restore it, and observe recovery with the tab open. Repeat in both browsers. | At least three new painted frames after refresh/rejoin and automatic playback recovery after the network interruption. Record time to new media and whether the watch ID or epoch changed. Record any manual rejoin separately. |
| 11 | Watch an explicitly public stream on B, then stop it and create a new invite-only stream with B's actual Holochain agent key in the allowlist. | B can watch both sessions and logs fresh media for each. Record session IDs and method. |
| 12 | Stop the invited share. Start another invite-only share with an empty allowlist. Attempt to join from the same B identity. | The session is discoverable, B reports `unauthorized` and the browser receives zero media messages. A connectivity or TLS error fails this check. |
| 13 | Stop the denied broadcast from A. Use B's local session endpoint and refresh Browse. | The matching session ID disappears before its lease expires. Record stop-to-removal time and verify the publisher's UDP socket closes. |
| 14 | Follow A from B and verify it. Stop app-web and conductors cleanly, restart both with their original state, then re-read the profile and follow from B. | Same agent keys and durable profile/follow records after restart. |
| 15 | Repeat `hc client call -p 4444 list-dnas` on both and compare with `hc dna hash dna/workdir/moq_directory.dna`. | Both installed directory hashes equal `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY`. The installed social DNA is `uhC0kvGzdqQD0-sn5KkbXuUa38ZQ7FxnHEgvLzts9xM98AlW9V4YQ`. |

Local API examples for host A, with an optional API share if a control is missing from the React UI:

```bash
api=http://127.0.0.1:4480/api
curl -fsS "$api/state" | jq
curl -fsS "$api/sessions" | jq
curl -fsS -H 'Content-Type: application/json' \
  -d '{"display_name":"Linux physical QA","bio":"Replace with a unique run ID","avatar_url":null}' \
  "$api/social/profile" | jq
curl -fsS -H 'Content-Type: application/json' \
  -d '{"source":"synthetic","title":"Compact physical QA","access":"public"}' "$api/share" | jq
curl -fsS -X POST "$api/share/stop" | jq
```

For screen use `"source":"screen"`. For admission, use `"access":"allowed","allowed_agents":["<B agent key>"]` or `"allowed_agents":[]`. On B, read `GET /api/social/profiles/<A agent key>`, use `POST /api/social/follow/<A agent key>`, and confirm via `GET /api/social/follows/<B agent key>` before and after restart. Use the UI for watch grants and WebSocket connections.

For a frame sample, choose the live viewer canvas from the browser's Elements panel and run `[$0.width, $0.height]` in its Console. Keep the Watch page foregrounded. Take two local `GET /api/diagnostics` samples 10 seconds apart and record the deltas in B's `media.viewer.objects_received` and `objects_forwarded` and A's `media.publisher.frames_encoded`. Count AV1 media messages (binary opcode byte `0x01`) in the browser's video WebSocket inspector and record visible motion separately. For refresh, if the old watch still owns the local slot, let the 30-second abandoned-watch watchdog clear it and record the delay before rejoining.

Use distinct measurements for session discovery, click-to-first motion, refresh/reconnect time, and glass-to-glass latency. Save A and B's actual OS versions, Windows native/WSL mode, browser versions, app SHA, toolchain versions, firewall path, test row and outcome, requested and observed dimensions, message count/sample duration, latency and errors.

On A record `cat /etc/os-release` and `uname -r`. On B use `Get-CimInstance Win32_OperatingSystem | Select-Object Caption,Version,BuildNumber` and, for WSL, also record `wsl --list --verbose` and the Ubuntu release. Copy the Chromium version from `chrome://version` or the corresponding page for your browser, and the Firefox version from `about:support`.

## Troubleshooting

- **Local health fails** — check the admin port in the conductor output, app id `holochain_moq`, and that both hApp roles are installed. A social 503 means app-web could not attach the social role. Check Vite on the exact loopback URL and clear a stale `VITE_API_TARGET`.
- **Profile or session discovery fails** — compare installed hashes, peer keys, bootstrap/relay URLs and clock. Look for conductor relay/connectivity, DHT and SQLite errors. Record HTTP errors separately from empty successful reads. Confirm the profile crosses the DHT before exercising MoQ.
- **Session appears but video stays blank** — check the publisher's LAN bind and B's UDP route, traffic with `sudo tcpdump -ni "$LAN_IF" "host $B_IP and udp port 4443"` on A, and the app diagnostics on both machines. A TCP port probe cannot validate MoQ. If a TLS pin mismatch follows a restart, wait for the new endpoint advertisement to propagate and retry with the current session. Keep fingerprint and handshake verification enabled.
- **Black or failing Linux capture** — verify `DISPLAY`, Xorg access, plugin availability and the desktop login user which launched app-web. Test moving content and actual frame count. Camera (V4L2), microphone (ALSA), Windows screen broadcasting, browser audio, live chat and presence are outside this run.
- **Stop has not propagated** — verify the local stop response, record the old session ID and poll B. Distinguish delayed DHT convergence from watch teardown and natural expiry.

The physical run needs the project owner's two computers. Existing local browser and conductor tests are tracked in [Integration progress](INTEGRATION-PROGRESS.md). The release and frontend cutover gates are tracked in [Integration acceptance](INTEGRATION-ACCEPTANCE.md).
