#!/usr/bin/env bash
# Verify immutable SHA-256 checksums and Holochain DnaHash values for committed
# DNA/hApp artifacts. Never mutates or repacks any artifact.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

REQUIRE_HC="${REQUIRE_HC:-0}"

echo "==> Verifying committed DNA and hApp SHA-256 checksums..."
sha256sum -c <<'SHA'
5686fd6ac5698d2020bdcf49522e3b63b645c73e1eec16fa4f04cb4ffe8c9208  dna/workdir/moq_directory.dna
420280c8b486f9481c1bd2a1cb6710115badc0be3c69f00abfcd6c290594f282  dna/workdir/moq_directory.happ
94f17b941a900b7e3ac56e745c2694f0dd9cd126cb700f0bbb3b6e22b26a491e  dnas/moq_social/workdir/moq_social.dna
SHA

verify_dna_hash() {
  local path="$1"
  local expected="$2"
  local actual
  # hc 0.7 may emit this startup banner on stdout. Keep every other line for the exact comparison.
  actual="$(hc dna hash "$path" | tr -d '\r' | sed '/^Initialising log output formatting with option Log$/d')"
  if [ "$actual" != "$expected" ]; then
    echo "error: DnaHash mismatch for $path" >&2
    echo "  expected: $expected" >&2
    echo "  actual:   $actual" >&2
    exit 1
  fi
  echo "OK DnaHash $path -> $actual"
}

if command -v hc >/dev/null 2>&1; then
  echo "==> Verifying Holochain DnaHash values via $(hc --version)..."
  verify_dna_hash "dna/workdir/moq_directory.dna" "uhC0k-riojI0ucsHK2m2cUrsV8JHN-NYbJsEJG2ifI2ADniAKTGbS"
  verify_dna_hash "dnas/moq_social/workdir/moq_social.dna" "uhC0kojUVxiDJyHTRHz-qEqdpPlwQcIpA2zlgyO9-voUeamabpAYC"
  # The .happ must bundle the same directory DNA, or its users end up on another network.
  unpacked="$(mktemp -d)"
  trap 'rm -rf "$unpacked"' EXIT
  hc app unpack dna/workdir/moq_directory.happ --output "$unpacked/happ" >/dev/null
  cmp dna/workdir/moq_directory.dna "$unpacked/happ/moq_directory.dna"
  echo "OK moq_directory.happ bundles moq_directory.dna"
elif [ "$REQUIRE_HC" = "1" ]; then
  echo "error: REQUIRE_HC=1 set but 'hc' binary is not on PATH" >&2
  exit 1
else
  echo "info: 'hc' not on PATH; SHA-256 checksums verified, DnaHash check skipped (set REQUIRE_HC=1 to require)."
fi

echo "==> DNA artifact verification passed."
