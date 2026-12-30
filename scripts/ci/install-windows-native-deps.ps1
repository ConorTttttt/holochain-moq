# Verified native build dependencies for x64 MSVC on a GitHub-hosted runner: NASM on PATH and a static
# libsodium in SODIUM_LIB_DIR, both for the following steps of the job.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

# --- NASM 3.02 ---
$NasmDir = Join-Path $env:RUNNER_TEMP 'moq-nasm'
$Archive = Join-Path $env:RUNNER_TEMP 'nasm-3.02-win64.zip'
$Uri = 'https://www.nasm.us/pub/nasm/releasebuilds/3.02/win64/nasm-3.02-win64.zip'
Invoke-WebRequest $Uri -OutFile $Archive
$Expected = '161d0bfaff53c2f9e9f3e69fd0672323ebabafd1268976a5cec11be92a19aee7'
if ((Get-FileHash $Archive -Algorithm SHA256).Hash -ne $Expected) {
  throw 'NASM archive SHA-256 mismatch'
}
Expand-Archive -Path $Archive -DestinationPath $NasmDir
Join-Path $NasmDir 'nasm-3.02' | Out-File -FilePath $env:GITHUB_PATH -Encoding utf8 -Append

# --- libsodium 1.0.22 ---
$SodiumDir = Join-Path $env:RUNNER_TEMP 'moq-sodium'
New-Item -ItemType Directory -Force $SodiumDir | Out-Null

$MinisignZip = Join-Path $SodiumDir 'minisign-2.0.0-win64.zip'
$MinisignUri = 'https://github.com/jedisct1/minisign/releases/download/2.0.0/minisign-2.0.0-win64.zip'
Invoke-WebRequest $MinisignUri -OutFile $MinisignZip
$MinisignSha256 = '36853768a2b621f8b8366837563e16cdab8425ee94dafd921acb9f364774442a'
if ((Get-FileHash $MinisignZip -Algorithm SHA256).Hash -ne $MinisignSha256) {
  throw 'Minisign archive SHA-256 mismatch'
}
Expand-Archive -LiteralPath $MinisignZip -DestinationPath $SodiumDir
$Minisign = Join-Path $SodiumDir 'minisign-win64/x86_64/minisign.exe'

$Base = 'https://download.libsodium.org/libsodium/releases'
$File = 'libsodium-1.0.22-msvc.zip'
$Archive = Join-Path $SodiumDir $File
$Signature = "$Archive.minisig"
Invoke-WebRequest "$Base/$File" -OutFile $Archive
Invoke-WebRequest "$Base/$File.minisig" -OutFile $Signature
# Use the same signing key as libsodium-sys-stable v1.24.0.
$SodiumKey = 'RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3'
& $Minisign -Vm $Archive -x $Signature -P $SodiumKey
$SodiumSha256 = '3e03a726fac4bc09cb61d8f29d658ef7a5eca0811de59082130414f7ca2e4279'
if ((Get-FileHash $Archive -Algorithm SHA256).Hash -ne $SodiumSha256) {
  throw 'Libsodium stable archive changed. Review the new signed artifact before updating the pin.'
}

# The crate tries Autotools before the MSVC ZIP fallback. Point its
# documented static-link override at the verified v143 release library.
Expand-Archive -LiteralPath $Archive -DestinationPath $SodiumDir
$SodiumLib = Join-Path $SodiumDir 'libsodium/x64/Release/v143/static'
if (-not (Test-Path -LiteralPath (Join-Path $SodiumLib 'libsodium.lib') -PathType Leaf)) {
  throw 'Verified libsodium archive is missing the x64 v143 static library'
}
"SODIUM_LIB_DIR=$SodiumLib" | Out-File -FilePath $env:GITHUB_ENV -Encoding utf8 -Append
