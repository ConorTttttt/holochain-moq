#!/usr/bin/env bash
# Install pinned upstream release tools into a GitHub-hosted runner's job directory.
set -euo pipefail

release=https://github.com/holochain/holochain/releases/download/holochain-0.7.0
bin_dir="${RUNNER_TEMP:?RUNNER_TEMP is required}/moq-holochain-bin"
mkdir -p "$bin_dir"

download() {
  local name="$1" sha256="$2"
  curl --fail --silent --show-error --location --retry 3 --max-time 120 \
    "$release/$name-x86_64-unknown-linux-gnu" --output "$bin_dir/$name"
  (cd "$bin_dir" && printf '%s  %s\n' "$sha256" "$name" | sha256sum --check --strict)
  chmod +x "$bin_dir/$name"
}

download hc f1eca56b97bc2261324e00e0e86a274f7dc8363f73264e697fd0c0216b2aac23
download holochain ffa40a0c6fab5ce062c4af76328dfe2de143256ddf791a504d72bca698a9ba20
"$bin_dir/hc" --version
"$bin_dir/holochain" --version

if [[ "${1:-}" == "--with-bootstrap" ]]; then
  download kitsune2-bootstrap-srv ba5a61c981300c1854e33cec5a091bfb2f9137ea977a938685eef0afa809b7be
  "$bin_dir/kitsune2-bootstrap-srv" --version
fi

printf '%s\n' "$bin_dir" >> "${GITHUB_PATH:?GITHUB_PATH is required}"
