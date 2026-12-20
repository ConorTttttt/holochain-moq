#!/usr/bin/env bash
# Verify immutable SHA-256 checksums and Holochain DnaHash values for committed
# DNA/hApp artifacts. Never mutates or repacks any artifact.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

REQUIRE_HC="${REQUIRE_HC:-0}"

echo "==> Verifying committed DNA and hApp SHA-256 checksums..."
sha256sum -c <<'SHA'
531b5aa2ccdbaea64d384616e56fd37f3701fed0a0a4d70942d7730b07ac8f71  dna/workdir/moq_directory.dna
b0def8ef1f143d437d482fce97b14bd57148565a46bd9b900fb6bb229ba99197  dna/workdir/moq_directory.happ
7231164e2d7ba64e2284ae6a91b9fc7601bb6fcfd25c5efa409ade216cad728d  dnas/moq_social/workdir/moq_social.dna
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
  verify_dna_hash "dna/workdir/moq_directory.dna" "uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY"
  verify_dna_hash "dnas/moq_social/workdir/moq_social.dna" "uhC0kvGzdqQD0-sn5KkbXuUa38ZQ7FxnHEgvLzts9xM98AlW9V4YQ"
elif [ "$REQUIRE_HC" = "1" ]; then
  echo "error: REQUIRE_HC=1 set but 'hc' binary is not on PATH" >&2
  exit 1
else
  echo "info: 'hc' not on PATH; SHA-256 checksums verified, DnaHash check skipped (set REQUIRE_HC=1 to require)."
fi

echo "==> DNA artifact verification passed."
