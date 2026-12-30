#!/usr/bin/env bash
# Install pinned upstream release tools into a GitHub-hosted runner's job directory.
set -euo pipefail

release=https://github.com/holochain/holochain/releases/download/holochain-0.7.3
bin_dir="${RUNNER_TEMP:?RUNNER_TEMP is required}/moq-holochain-bin"
mkdir -p "$bin_dir"

download() {
  local name="$1" sha256="$2"
  curl --fail --silent --show-error --location --retry 3 --max-time 120 \
    "$release/$name-x86_64-unknown-linux-gnu" --output "$bin_dir/$name"
  (cd "$bin_dir" && printf '%s  %s\n' "$sha256" "$name" | sha256sum --check --strict)
  chmod +x "$bin_dir/$name"
}

download hc cc093421f8f24046ed12a0181d739adb95fa62d4d9d674a9cb567561683b57b6
download holochain 1221b0c240ae305f64fa34cc75abbbeb07d2a91e54b031ceb29ec0c3ee63f30a
"$bin_dir/hc" --version
"$bin_dir/holochain" --version

if [[ "${1:-}" == "--with-bootstrap" ]]; then
  download kitsune2-bootstrap-srv e4711f02a8e302bba140eb0e8a9cea2f0a51ad7fbf4b696d99c8e65bfef38991
  "$bin_dir/kitsune2-bootstrap-srv" --version
fi

printf '%s\n' "$bin_dir" >> "${GITHUB_PATH:?GITHUB_PATH is required}"
