#!/usr/bin/env bash
# Cargo runner for the screenshare E2E binary on disposable GitHub-hosted VMs.
set -euo pipefail

if [[ ${GITHUB_ACTIONS:-} != true || ${RUNNER_ENVIRONMENT:-} != github-hosted ||
  ${MOQ_SCREENSHARE_CORE_CAPTURE:-} != true ]]; then
  exec "$@"
fi

umask 077
if ! core_dir=$(mktemp -d "${RUNNER_TEMP}/moq-screenshare-core.XXXXXX"); then
  echo "::warning::Could not create private crash scratch"
  exec "$@"
fi

original_pattern=
restore_pattern=false
cleanup() {
  if [[ "${restore_pattern}" == true ]]; then
    sudo sysctl -q -w "kernel.core_pattern=${original_pattern}" ||
      echo "::warning::Could not restore the runner core pattern"
  fi
  rm -rf -- "${core_dir}" || echo "::warning::Could not remove private crash scratch"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# Use a private per-job file destination instead of the image's default core
# pipe, which may discard dumps or store them outside the job's scratch.
if ! original_pattern=$(sysctl -n kernel.core_pattern) ||
  ! ulimit -c 1048576; then
  echo "::warning::Could not prepare bounded screenshare crash capture"
  "$@"
  exit
fi
restore_pattern=true
if ! sudo sysctl -q -w "kernel.core_pattern=${core_dir}/core.%p"; then
  echo "::warning::Could not configure screenshare crash capture"
  "$@"
  exit
fi

# Run normally so the Wasm engine's handled signals are undisturbed.
"$@" &
test_pid=$!
status=0
wait "${test_pid}" || status=$?

if [[ "${status}" == 139 ]]; then
  core_file="${core_dir}/core.${test_pid}"
  if [[ -s "${core_file}" ]]; then
    echo "::group::Screenshare SIGSEGV backtrace"
    timeout 45s gdb -q -nx -batch \
      -iex 'set auto-load off' -iex 'set debuginfod enabled off' \
      -ex 'set print frame-arguments none' -ex 'bt 35' -ex 'info sharedlibrary' \
      --core="${core_file}" --se "$1" ||
      echo "::warning::Could not read a complete crash backtrace"
    echo "::endgroup::"
  else
    echo "::warning::Screenshare exited with SIGSEGV status and no usable core"
  fi
fi

exit "${status}"
