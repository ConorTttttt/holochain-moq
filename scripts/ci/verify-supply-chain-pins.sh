#!/usr/bin/env bash
# Verify supply-chain invariants:
# - No [patch.crates-io] overrides in Cargo.toml
# - Exact transport pins preserved (moq-transport =0.16.2, moq-native-ietf =0.10.0, web-transport =0.10.9)
# - All Cargo and npm lockfiles present
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

echo "==> Checking Cargo.toml for forbidden [patch.crates-io]..."
if grep -Eq '^\s*\[patch\.crates-io\]' Cargo.toml; then
  echo "error: [patch.crates-io] is forbidden in Cargo.toml" >&2
  exit 1
fi

echo "==> Checking exact MoQ transport dependency pins..."
grep -Eq '^moq-transport\s*=\s*"=0\.16\.2"' Cargo.toml || {
  echo "error: moq-transport must remain pinned to '=0.16.2' in Cargo.toml" >&2
  exit 1
}
grep -Eq '^moq-native-ietf\s*=\s*"=0\.10\.0"' Cargo.toml || {
  echo "error: moq-native-ietf must remain pinned to '=0.10.0' in Cargo.toml" >&2
  exit 1
}
grep -Eq '^web-transport\s*=\s*"=0\.10\.9"' Cargo.toml || {
  echo "error: web-transport must remain pinned to '=0.10.9' in Cargo.toml" >&2
  exit 1
}

echo "==> Checking required lockfiles..."
for lockfile in \
  Cargo.lock \
  dna/Cargo.lock \
  dnas/moq_social/Cargo.lock \
  frontend/package-lock.json \
  scripts/live-qa/package-lock.json; do
  if [ ! -f "$lockfile" ]; then
    echo "error: required lockfile missing: $lockfile" >&2
    exit 1
  fi
done

echo "==> Checking Cargo.lock moq-transport registry pin..."
python3 - <<'PY'
from pathlib import Path
import sys

text = Path("Cargo.lock").read_text(encoding="utf-8")
blocks = text.split("[[package]]")
matches = [
    b for b in blocks
    if 'name = "moq-transport"' in b and 'version = "0.16.2"' in b
]
if len(matches) != 1:
    print(f"error: expected exactly 1 moq-transport 0.16.2 entry in Cargo.lock, found {len(matches)}", file=sys.stderr)
    sys.exit(1)
if 'source = "registry+https://github.com/rust-lang/crates.io-index"' not in matches[0]:
    print("error: moq-transport 0.16.2 must come from crates.io-index", file=sys.stderr)
    sys.exit(1)
print("OK Cargo.lock moq-transport 0.16.2 pinned from crates.io-index")
PY

echo "==> Supply-chain pin verification passed."
