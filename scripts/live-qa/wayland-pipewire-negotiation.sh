#!/usr/bin/env bash
# Run with dbus-run-session on PipeWire 1.6.2 and GStreamer 1.28.2.
# All video comes from a generated source on a private PipeWire daemon.
set -euo pipefail

runtime=$(mktemp -d "${TMPDIR:-/tmp}/moq-pw.XXXXXX")
export XDG_RUNTIME_DIR="$runtime" PIPEWIRE_RUNTIME_DIR="$runtime"
export XDG_STATE_HOME="$runtime/state"
unset PIPEWIRE_REMOTE
pipewire >"$runtime/pipewire.log" 2>&1 &
pipewire_pid=$!
wireplumber_pid=
provider_pid=
cleanup() {
    local status=$?
    for pid in "$provider_pid" "$wireplumber_pid" "$pipewire_pid"; do
        if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; fi
    done
    wait || true
    if (( status != 0 )); then tail -n 20 "$runtime"/*.log >&2; fi
    rm -rf -- "$runtime"
}
trap cleanup EXIT

for _ in {1..50}; do
    [[ -S "$runtime/pipewire-0" ]] && break
    sleep 0.1
done
test -S "$runtime/pipewire-0"
wireplumber --profile=policy >"$runtime/wireplumber.log" 2>&1 &
wireplumber_pid=$!
gst-launch-1.0 -q videotestsrc is-live=true pattern=ball ! \
    'video/x-raw,format=BGRA,width=640,height=480,framerate=30/1' ! \
    capssetter caps='video/x-raw,framerate=0/1,max-framerate=30/1' ! \
    pipewiresink mode=provide stream-properties='properties,node.name=moq-test-video,media.class=Video/Source' \
    >"$runtime/provider.log" 2>&1 &
provider_pid=$!
for _ in {1..50}; do
    node=$(pw-dump | jq -r '.[] | select(.type == "PipeWire:Interface:Node" and .info.props."node.name" == "moq-test-video") | .id')
    [[ "$node" =~ ^[0-9]+$ ]] && break
    sleep 0.1
done
[[ "$node" =~ ^[0-9]+$ ]]

python3 - "$node" "$runtime" <<'PY'
import hashlib
import os
from pathlib import Path
import socket
import subprocess
import sys

node, runtime = sys.argv[1:]
source = ["gst-launch-1.0", "-q", "pipewiresrc", "fd=0", f"path={node}", "on-disconnect=eos"]
formats = ["!", "video/x-raw,format=(string){BGRx,BGRA,RGBx,RGBA,xBGR,ABGR,xRGB,ARGB,BGR,RGB,NV12}"]
convert = ["!", "videoconvert"]
scale = ["!", "videoscale"]
i420 = "video/x-raw,format=I420"
size_caps = i420 + ",width=1280,height=720,pixel-aspect-ratio=1/1"
stdout_sink = ["!", "fdsink", "fd=1"]
env = {**os.environ, "GST_DEBUG_NO_COLOR": "1", "GST_DEBUG": "pipewiresrc:6,pipewirepool:5,videorate:5"}


def run(name, chain, count):
    log = Path(runtime, name + ".log")
    with log.open("wb") as stderr:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as remote:
            remote.connect(os.path.join(runtime, "pipewire-0"))
            child = subprocess.Popen(
                source + [f"num-buffers={count}"] + chain,
                stdin=remote, stdout=subprocess.PIPE, stderr=stderr, env=env,
            )
        try:
            pixels, _ = child.communicate(timeout=15)
        except subprocess.TimeoutExpired:
            child.kill()
            child.communicate()
            raise
    return child.returncode, pixels, log.read_text()


status, _, log = run("minimal", ["!", "video/x-raw", "!", "fakesink", "sync=false"], 12)
assert status == 0 and "got stream state streaming" in log, log
print("minimal: inherited descriptor and selected node reached streaming")

for name, chain, width, height in [
    ("convert", convert + ["!", i420] + stdout_sink, 640, 480),
    ("scale", convert + scale + ["!", size_caps] + stdout_sink, 1280, 720),
]:
    status, pixels, log = run(name, chain, 12)
    assert status == 0 and len(pixels) == 12 * width * height * 3 // 2, log
    print(f"{name}: 12 packed {width}x{height} I420 frames")

for name, prefix in [("original", formats), ("original-without-input-filter", [])]:
    chain = prefix + convert + scale + ["!", "videorate", "max-rate=15", "!", size_caps] + stdout_sink
    status, pixels, log = run(name, chain, 90)
    for marker in ("Computed framerate", "disconnect capture", "sending eos downstream", "connect error"):
        assert marker in log, log
    assert len(pixels) < 5 * 1280 * 720 * 3 // 2, len(pixels)
    # EOS can reach gst-launch before the source reports not-negotiated.
    detail = "not-negotiated (-4)" if "not-negotiated (-4)" in log else "EOS reached the sink first"
    print(f"{name}: rate guess, disconnect, failed renegotiation ({detail}, exit {status})")

fixed = formats + convert + scale + ["!", "videorate", "drop-only=true", "max-rate=15",
                                     "!", size_caps + ",framerate=15/1"] + stdout_sink
status, pixels, log = run("fixed", fixed, 90)
assert status == 0 and "disconnect capture" not in log, log
frame_size = 1280 * 720 * 3 // 2
count, remainder = divmod(len(pixels), frame_size)
distinct = len({hashlib.sha256(pixels[i:i + frame_size]).digest()
                for i in range(0, len(pixels), frame_size)})
assert remainder == 0 and 43 <= count <= 47 and distinct == count, (count, remainder, distinct)
print(f"fixed: {count} distinct packed 1280x720 I420 frames from 90 input buffers")
PY
