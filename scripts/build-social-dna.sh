#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/../dnas/moq_social"

if [ ! -f Cargo.lock ]; then
  echo "error: dnas/moq_social/Cargo.lock is missing. Generate and review it explicitly first." >&2
  exit 1
fi

cargo fmt --all -- --check
cargo check --locked --target wasm32-unknown-unknown -p moq_social_integrity -p moq_social_coordinator
cargo build --locked --release --target wasm32-unknown-unknown -p moq_social_integrity -p moq_social_coordinator
hc dna pack workdir
