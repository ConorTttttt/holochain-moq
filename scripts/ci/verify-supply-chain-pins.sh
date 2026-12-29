#!/usr/bin/env bash
# Verify supply-chain invariants:
# - Exactly one dependency override in Cargo.toml: moq-transport from vendor/moq-transport
# - vendor/moq-transport is the checksummed crates.io release plus the one reviewed patch, nothing else
# - Exact transport pins preserved (moq-transport =0.16.2, moq-native-ietf =0.10.0, web-transport =0.10.9)
# - All Cargo and npm lockfiles present
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

echo "==> Checking Cargo.toml dependency overrides..."
python3 - <<'PY'
from pathlib import Path
import sys
import tomllib

manifest = tomllib.loads(Path("Cargo.toml").read_text(encoding="utf-8"))
allowed = {"crates-io": {"moq-transport": {"path": "vendor/moq-transport"}}}
if manifest.get("patch") != allowed or "replace" in manifest:
    print(f"error: the only allowed dependency override is {allowed}", file=sys.stderr)
    sys.exit(1)
PY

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

echo "==> Checking Cargo.lock moq-transport entry..."
python3 - <<'PY'
from pathlib import Path
import sys
import tomllib

lock = tomllib.loads(Path("Cargo.lock").read_text(encoding="utf-8"))
matches = [p for p in lock["package"] if p["name"] == "moq-transport"]
if len(matches) != 1 or matches[0]["version"] != "0.16.2" or "source" in matches[0]:
    print(f"error: expected exactly 1 moq-transport, 0.16.2 from vendor/, found {matches}", file=sys.stderr)
    sys.exit(1)
print("OK Cargo.lock has one moq-transport 0.16.2, from vendor/moq-transport")
PY

echo "==> Checking vendor/moq-transport against the crates.io release plus the patch..."
# The checksum that Cargo.lock held for the registry release.
MOQ_TRANSPORT_SHA256="fdf953e64f2ce8750365d291ec50e738f0b6745f7dcb8fa9c6b862a03687dcad"
MOQ_TRANSPORT_PATCH="$REPO_ROOT/patches/moq-transport-0.16.2-subgroup-cancellation.patch"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
curl --fail --silent --show-error --location --retry 3 --max-time 60 \
  --output "$work/moq-transport.crate" \
  https://static.crates.io/crates/moq-transport/moq-transport-0.16.2.crate
echo "$MOQ_TRANSPORT_SHA256  $work/moq-transport.crate" | sha256sum --check --strict
tar -xzf "$work/moq-transport.crate" -C "$work"
patch --directory="$work/moq-transport-0.16.2" --strip=1 --fuzz=0 --no-backup-if-mismatch <"$MOQ_TRANSPORT_PATCH"
diff --recursive "$work/moq-transport-0.16.2" vendor/moq-transport || {
  echo "error: vendor/moq-transport is not moq-transport 0.16.2 plus the reviewed patch" >&2
  exit 1
}
echo "OK vendor/moq-transport is the crates.io release plus the reviewed patch"

echo "==> Supply-chain pin verification passed."
