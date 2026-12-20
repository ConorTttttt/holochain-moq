#!/usr/bin/env bash
# NF-H6 measurement driver. See docs/network-foundations/NF-H-VERIFICATION.md.
# Usage: nf-h6-measure.sh <BIN> <label> <scenario> [env assignments for the client, e.g. NFH6_N=20 NFH6_MODE=moqt]
#   BIN = path of the compiled test binary (cargo prints it: `Executable tests/nf_h6_measure.rs (...)`)
#   Server env (optional): NFH6_MAX_PER_SOURCE=64
# Aborts if MemAvailable < 2.5 GiB. Server and client are separate processes so the publisher's RSS
# is measured alone. Results are written under ${TMPDIR:-/mnt/holochain/tmp}/nfh6/<label>/.
set -u
BIN=$1; LABEL=$2; SCEN=$3; shift 3
RECOVER=${RECOVER:-8}
avail=$(awk '/MemAvailable/{print int($2/1024)}' /proc/meminfo)
if [ "$avail" -lt 2560 ]; then echo "ABORT: MemAvailable ${avail} MiB < 2560"; exit 3; fi
D=${TMPDIR:-/mnt/holochain/tmp}/nfh6/$LABEL; rm -rf "$D"; mkdir -p "$D"
env NFH6_ROLE=server NFH6_DIR="$D" "$BIN" --ignored --exact nf_h6_role --nocapture > "$D/server.log" 2>&1 &
SP=$!
for _ in $(seq 1 100); do [ -e "$D/ready" ] && break; sleep 0.2; done
[ -e "$D/ready" ] || { echo "server did not start"; kill $SP; exit 4; }
echo "label=$LABEL scen=$SCEN avail_before_MiB=$avail"
# REPEAT>1 runs the client scenario several times against the SAME server (distinguishes allocator
# retention - a plateau - from a leak - growth per wave). Server RSS after each wave is printed.
for w in $(seq 1 "${REPEAT:-1}"); do
  env NFH6_ROLE=client NFH6_DIR="$D" NFH6_SCEN="$SCEN" "$@" "$BIN" --ignored --exact nf_h6_role --nocapture > "$D/client.$w.log" 2>&1
  echo "wave $w client exit=$? server_rss_kib_after_wave=$(sleep 2; awk "/VmRSS/{print \$2}" /proc/$SP/status)"
  cp "$D/client.txt" "$D/client.$w.txt" 2>/dev/null
done
sleep "$RECOVER"; touch "$D/stop"; wait $SP
cat "$D/server-summary.txt"; grep -h "^SUMMARY" "$D"/client.[0-9]*.txt 2>/dev/null || tail -5 "$D/client.1.log"
