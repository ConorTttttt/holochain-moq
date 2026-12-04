# Windows viewer setup

Use this procedure on computer B. The Windows browser talks to its own local Vite server. App-web on B discovers A through B's conductor and dials A over authenticated MoQ, then forwards encoded AV1 over the local video WebSocket. The browser decodes it with WebCodecs.

## Compatibility audit

| Component | Native Windows x64 | WSL2 |
| --- | --- | --- |
| Holochain 0.7.0 | Official MSVC `holochain.exe` and `hc.exe`, including the conductor and sandbox tooling. Run the preflight below on the actual machine. | Official Linux GNU executables inside Ubuntu. |
| `holochain-moq-app-web` viewer | Build this package and binary with MSVC. The Holochain client pulls in libsodium and SQLite/SQLCipher with vendored OpenSSL. QUIC/TLS also uses native crypto build dependencies. The watch path neither spawns capture tools nor links against GStreamer. | Build the same package and use the same pinned dependencies. Vite and app-web are Linux processes. |
| Capture and workspace extras | The workspace contains Linux-only V4L2 with target-gated `v4l`/bindgen and requires Linux video devices for real camera capture. ALSA mic uses `arecord`. Screen capture uses GStreamer `ximagesrc` on X11. File video uses `gst-discoverer-1.0` and `gst-launch-1.0`; the native CLI display uses GStreamer too. Their presence in the source tree does not require them at viewer runtime. Whole-workspace tests include Linux shell and platform assumptions. | The viewer requires no capture packages, graphics forwarding or capture device access. |
| AV1 | The default native publisher encoder is rav1e. The optional SVT-AV1 experiment uses dynamic loading of a Linux shared library. Neither is used for decoding in the browser watch path. | The Windows host browser performs decoding in this mode as well. |
| React toolchain | The npm lockfile includes Windows x64 binaries for the Vite bundler and Tailwind's native dependencies. | `npm ci` selects the Linux binaries in Ubuntu. |

Native Holochain support was verified by checking the official x64 release artifacts and published hashes. End-to-end native Windows and WSL2 execution require computer B. A viewer pass requires its own real conductor, independent agent, Holochain discovery and live playback. Keep Windows capture out of the acceptance run. [Holochain 0.7.0 release assets](https://github.com/holochain/holochain/releases/expanded_assets/holochain-0.7.0)

The Linux `/proc` process metrics can be absent in native Windows diagnostics. Use the media counters and browser evidence for playback measurements.

## Preferred path · Native Windows x64

Install the prerequisites in PowerShell. Accept the Windows installer elevation requests where applicable. Open a fresh **Developer PowerShell for VS 2022** with the x64 tools after Build Tools installs. This supplies the MSVC x64 linker, C/C++ compiler and Windows SDK environment. [OpenSSL build requirements](https://github.com/openssl/openssl/blob/master/NOTES-WINDOWS.md)

```powershell
winget install --id Git.Git -e
winget install --id Microsoft.VisualStudio.2022.BuildTools -e --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
winget install --id StrawberryPerl.StrawberryPerl -e
winget install --id NASM.NASM -e
winget install --id Kitware.CMake -e
winget install --id Rustlang.Rustup -e
$NodeMsi = Join-Path $env:TEMP 'node-v22.22.0-x64.msi'
Invoke-WebRequest https://nodejs.org/dist/v22.22.0/node-v22.22.0-x64.msi -OutFile $NodeMsi
$Install = Start-Process msiexec.exe -ArgumentList "/i `"$NodeMsi`" /passive" -Wait -PassThru
if ($Install.ExitCode -notin 0, 3010) { throw "Node installer failed ($($Install.ExitCode))" }
```

In Developer PowerShell, ensure `cl.exe` and `link.exe` resolve to MSVC. Use `npm.cmd` to avoid local PowerShell script policy conflicts.

```powershell
$ErrorActionPreference = 'Stop'
Get-Command cl.exe, link.exe, nmake.exe, perl.exe, nasm.exe, cmake.exe, git.exe, rustup.exe, npm.cmd
rustup toolchain install 1.99.0-x86_64-pc-windows-msvc --profile minimal
node --version
npm.cmd --version

$HcBin = Join-Path $env:LOCALAPPDATA 'moq-qa\hc-0.7.0'
New-Item -Force -ItemType Directory $HcBin | Out-Null
$Release = 'https://github.com/holochain/holochain/releases/download/holochain-0.7.0'
$Tools = @{
  'hc' = '643ed26e84a7ae72a454bd78b9427b50883fb1306406ba7b5fa4857c61c6b322'
  'holochain' = '5d9bd8cf28c45645158d56198cfec38d04ac4cf620ba89ca37db2f7c46d7b3d2'
}
foreach ($Name in $Tools.Keys) {
  $Exe = Join-Path $HcBin "$Name.exe"
  Invoke-WebRequest "$Release/$Name-x86_64-pc-windows-msvc.exe" -OutFile $Exe
  if ((Get-FileHash -Algorithm SHA256 $Exe).Hash -ne $Tools[$Name]) {
    throw "SHA-256 mismatch for $Exe"
  }
}
$env:Path = "$HcBin;$env:Path"
hc --version
holochain --version
```

Repeat the last PATH assignment in new terminals, calculating `$HcBin` from `$env:LOCALAPPDATA` as above. The embedded keystore in the conductor is used by `hc sandbox --in-process-lair` provisioning, via the generate subcommand below.

Fetch the same reviewed full SHA as A. Supply the candidate repository URL or use the same Git bundle file on B. Use a short path to avoid Windows path length limits during compilation.

```powershell
Set-Location $env:USERPROFILE
$Repo = Read-Host 'Candidate repo URL or Git bundle path'
$Rc = Read-Host 'Reviewed candidate SHA'
git clone $Repo mq
if ($LASTEXITCODE) { throw 'Clone failed' }
Set-Location mq
git checkout --detach $Rc
if ($LASTEXITCODE -or (git rev-parse HEAD) -ne $Rc) { throw 'Candidate checkout mismatch' }
git status --short

# Preload the signed source and Windows fallback archives used by libsodium-sys-stable.
$env:SODIUM_DIST_DIR = Join-Path $env:LOCALAPPDATA 'moq-qa\sodium'
New-Item -ItemType Directory -Force $env:SODIUM_DIST_DIR | Out-Null
$SodiumBase = 'https://download.libsodium.org/libsodium/releases'
foreach ($File in 'libsodium-1.0.22-stable-msvc.zip','libsodium-1.0.22-stable-msvc.zip.minisig') {
  Invoke-WebRequest "$SodiumBase/$File" -OutFile (Join-Path $env:SODIUM_DIST_DIR $File)
}
Invoke-WebRequest "$SodiumBase/libsodium-1.0.22-stable.tar.gz" -OutFile (Join-Path $env:SODIUM_DIST_DIR 'LATEST.tar.gz')
Invoke-WebRequest "$SodiumBase/libsodium-1.0.22-stable.tar.gz.minisig" -OutFile (Join-Path $env:SODIUM_DIST_DIR 'LATEST.tar.gz.minisig')
cargo +1.99.0-x86_64-pc-windows-msvc build --locked --target x86_64-pc-windows-msvc -p holochain-moq-app-web
if ($LASTEXITCODE) { throw 'Native app-web build failed' }
npm.cmd ci --prefix frontend
if ($LASTEXITCODE) { throw 'Frontend install failed' }
```

Provision once. Set both URLs to the same services used on A. The generated sandbox uses loopback admin and a machine-local embedded lair. Choose B's own passphrase.

```powershell
$State = Join-Path $env:LOCALAPPDATA 'moq-qa\physical-native'
$Bundle = Join-Path $State 'bundle'
if (Test-Path (Join-Path $State '.hc')) { throw 'Already provisioned. Use the run command below.' }
$BundleHashes = @{
  'dna/workdir/moq_directory.dna' = '531b5aa2ccdbaea64d384616e56fd37f3701fed0a0a4d70942d7730b07ac8f71'
  'dna/workdir/moq_directory.happ' = 'b0def8ef1f143d437d482fce97b14bd57148565a46bd9b900fb6bb229ba99197'
  'dnas/moq_social/workdir/moq_social.dna' = '7231164e2d7ba64e2284ae6a91b9fc7601bb6fcfd25c5efa409ade216cad728d'
}
foreach ($File in $BundleHashes.Keys) {
  if ((Get-FileHash -Algorithm SHA256 $File).Hash -ne $BundleHashes[$File]) {
    throw "DNA or hApp bundle mismatch for $File"
  }
}
New-Item -ItemType Directory -Force $Bundle | Out-Null
Copy-Item dna/workdir/moq_directory.dna,dnas/moq_social/workdir/moq_social.dna -Destination $Bundle
$Manifest = (Get-Content dnas/moq_social/workdir/happ-combined.yaml -Raw).Replace('../../../dna/workdir/moq_directory.dna','./moq_directory.dna')
[IO.File]::WriteAllText((Join-Path $Bundle 'happ.yaml'), $Manifest)
hc app pack $Bundle
if ($LASTEXITCODE) { throw 'hApp pack failed' }
$Bootstrap = 'https://dev-test-bootstrap2.holochain.org/'
$Relay = $Bootstrap
Push-Location $State
try {
  hc sandbox -f 4444 generate (Join-Path $Bundle 'holochain_moq.happ') -a holochain_moq --root $State -d conductor --in-process-lair network --bootstrap $Bootstrap quic $Relay
  if ($LASTEXITCODE) { throw 'Sandbox provisioning failed' }
} finally {
  Pop-Location
}
```

Run the conductor in its own terminal and leave it open. Reuse this same directory and passphrase on restart.

```powershell
$env:Path = "$(Join-Path $env:LOCALAPPDATA 'moq-qa\hc-0.7.0');$env:Path"
Set-Location (Join-Path $env:LOCALAPPDATA 'moq-qa\physical-native')
hc sandbox -f 4444 run --all
```

Run app-web in a separate terminal from the checkout root. The viewer needs no LAN media listener. It initiates its connection when you select a session.

```powershell
Set-Location (Join-Path $env:USERPROFILE mq)
$env:RUST_LOG = 'info'
.\target\x86_64-pc-windows-msvc\debug\holochain-moq-app-web.exe --admin 127.0.0.1:4444 --app-id holochain_moq --bind 127.0.0.1 --port 4480
```

Run Vite in a third terminal and test from a fourth.

```powershell
Set-Location (Join-Path $env:USERPROFILE mq)
Remove-Item Env:VITE_API_TARGET -ErrorAction SilentlyContinue
npm.cmd --prefix frontend run dev -- --strictPort
```

```powershell
$Api = 'http://127.0.0.1:4480/api'
Invoke-RestMethod "$Api/state"
Invoke-RestMethod "$Api/sessions"
Get-NetTCPConnection -State Listen -LocalPort 3000,4444,4480 |
  Format-Table LocalAddress,LocalPort,OwningProcess
Start-Process 'http://127.0.0.1:3000/?backend=real'
```

Use Chromium and Firefox installed on Windows. For the remote profile check after A publishes, run `Invoke-RestMethod "$Api/social/profiles/<A agent key>"` with the actual key. `hc client call -p 4444 list-cells` and `hc client call -p 4444 list-dnas` should show both roles. Keep TCP 3000, 4444 and 4480 on loopback. Follow the [ordered acceptance checklist](CROSS-PLATFORM-QA.md#ordered-acceptance-record).

## Fallback · WSL2 with a Windows browser

From elevated PowerShell install Ubuntu and reboot if prompted. On first launch create a Linux user.

```powershell
wsl --install -d Ubuntu
wsl --update
wsl --list --verbose
# If the Ubuntu distribution is listed as version 1
# wsl --set-version Ubuntu 2
wsl -d Ubuntu
```

Within Ubuntu, work in the Linux home directory, such as `~/moq-physical-qa`. If a candidate bundle is on the Windows filesystem, you can clone it by its `/mnt/c/...` path into that Linux directory. Use the [Bash checkout, dependency install and conductor steps](CROSS-PLATFORM-QA.md#linux-install-and-launch) with the same SHA and bootstrap/relay URLs as A. Skip the GStreamer and Xorg steps. Independently provision B's WSL2 conductor in its Linux state directory. If B previously started native services, stop them before the WSL2 run so Windows localhost reaches the intended Vite server.

In the second Ubuntu terminal at the checkout root:

```bash
RUST_LOG=info target/debug/holochain-moq-app-web --admin 127.0.0.1:4444 \
  --app-id holochain_moq --bind 127.0.0.1 --port 4480
```

In the third Ubuntu terminal at the checkout root:

```bash
unset VITE_API_TARGET
npm --prefix frontend run dev -- --strictPort
```

In **Windows** PowerShell:

```powershell
wsl --list --verbose
Invoke-RestMethod 'http://127.0.0.1:3000/api/state'
Start-Process 'http://127.0.0.1:3000/?backend=real'
```

Default WSL2 NAT supports Windows-to-WSL localhost forwarding. If it was disabled, edit the existing `[wsl2]` section of `%UserProfile%\.wslconfig` to set `localhostForwarding=true`. Run `wsl --shutdown` after stopping your WSL services and restart them. On supported Windows 11 versions, `networkingMode=mirrored` is an alternative if NAT and the network/VPN policy prevent reaching A. Keep all three control binds on loopback in either mode. Keep Windows and Hyper-V firewalls active, and avoid port proxies or public port forwards. [Microsoft WSL networking](https://learn.microsoft.com/en-us/windows/wsl/networking) · [Microsoft WSL install](https://learn.microsoft.com/en-us/windows/wsl/install)

## Viewer troubleshooting

- **Rust linker or dependency errors** — use MSVC Developer PowerShell, check the named Rust target and SDK, and keep the signed libsodium files together under `SODIUM_DIST_DIR`. If the native build or conductor still fails, save the actual error and run WSL2. A Windows GNU cross-build does not qualify the MSVC runtime.
- **Host browser reaches the wrong app** — compare the identity returned by Vite with the identity from the intended backend. Check port 3000 for a stale Windows service and Ubuntu's `ss -ltnp` for the WSL case. Keep the browser URL on `127.0.0.1`.
- **Browse works but Watch fails** — inspect A's UDP 4443 listener and firewall, B's route to A, and the content of B's diagnostics. A visible session proves DHT discovery only. Verify moving frames and admission separately.
- **Browser refuses AV1** — record the OS and browser version, WebCodecs support and console error. Run the other browser independently. A browser without working AV1 decode cannot pass playback. Video remains the only browser media required for this run.
