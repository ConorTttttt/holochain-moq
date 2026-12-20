#!/usr/bin/env python3
"""Generate a small, deterministic comparison matrix for the offline analyzer."""

import argparse
import json
from pathlib import Path
import shutil
import subprocess


FPS = 30
DURATION = 4
TEXT = "Build ID 7815: Upload complete"
SMALL_TEXT = "Queue Q7: 3 frames at 29.97 fps"
CONFIGS = [
    ("720p30-gop1", 1280, 720, 30, 1),
    ("360p30-gop1", 640, 360, 30, 1),
    ("720p15-gop1", 1280, 720, 15, 1),
    ("720p30-gop0.5", 1280, 720, 30, 0.5),
    ("720p30-gop2", 1280, 720, 30, 2),
]


def generate(args):
    encoder = str(Path(args.ffmpeg).resolve()) if "/" in args.ffmpeg else args.ffmpeg
    directory = args.directory.resolve()
    directory.mkdir(parents=True, exist_ok=False)
    shutil.copyfile(args.font, directory / "fixture.ttf")
    (directory / "fixture.txt").write_text(TEXT, encoding="utf-8")
    (directory / "fixture-small.txt").write_text(SMALL_TEXT, encoding="utf-8")

    def ffmpeg(*options):
        subprocess.run([encoder, "-hide_banner", "-loglevel", "error", "-nostdin",
                        "-filter_threads", "2", *options], cwd=directory, check=True)

    entries = []
    for workload in ("static-desktop", "scrolling-text", "moving-video"):
        reference = f"{workload}.mkv"
        if workload == "moving-video":
            source = "testsrc2="
            effects = "setsar=1"
            samples = []
        else:
            source = "color=c=0x202631:"
            y = "330" if workload == "static-desktop" else "500-80*t"
            effects = ("drawbox=x=0:y=0:w=220:h=ih:color=0x394354:t=fill,"
                       "drawbox=x=220:y=52:w=1060:h=618:color=0xf4f4f4:t=fill,"
                       f"drawtext=fontfile=fixture.ttf:textfile=fixture.txt:expansion=none:"
                       f"fontsize=18:fontcolor=black:x=265:y={y},"
                       "drawtext=fontfile=fixture.ttf:textfile=fixture-small.txt:expansion=none:"
                       f"fontsize=11:fontcolor=black:x=265:y=({y})+36")
            samples = []
            for frame in (15, 45, 75, 105):
                top = 330 if workload == "static-desktop" else 500 - 80 * frame // FPS
                samples.extend([
                    {"frame": frame, "crop": [240, top - 12, 410, 42], "text": TEXT},
                    {"frame": frame, "crop": [240, top + 24, 410, 36], "text": SMALL_TEXT},
                ])
        ffmpeg("-f", "lavfi", "-i", f"{source}s=1280x720:r={FPS}:d={DURATION}",
               "-vf", effects, "-pix_fmt", "yuv420p", "-c:v", "ffv1", reference)
        for name, width, height, fps, gop in CONFIGS:
            label = f"{workload}-{name}"
            encoded = f"{label}.mp4"
            bitrate = "640k" if workload == "moving-video" and width == 640 else "600k"
            ffmpeg("-i", reference, "-vf",
                   f"select=not(mod(n\\,{FPS // fps})),setpts=N/({fps}*TB),scale={width}:{height}:flags=bicubic",
                   "-r", str(fps), "-pix_fmt", "yuv420p", "-c:v", "libx264", "-preset", "veryfast",
                   "-threads", "2", "-tune", "zerolatency", "-b:v", bitrate, "-minrate", bitrate,
                   "-maxrate", bitrate, "-bufsize", bitrate, "-g", str(int(fps * gop)),
                   "-x264-params", "nal-hrd=cbr:scenecut=0", encoded)
            entries.append({"id": label, "workload": workload, "comparison_group": workload,
                            "media": {"reference": reference, "reference_fps": FPS, "encoded": encoded,
                                      "encoded_fps": fps}, "ocr_samples": samples})
    (directory / "manifest.json").write_text(json.dumps({"version": 1, "runs": entries}, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="new output directory")
    parser.add_argument("--font", type=Path, required=True, help="DejaVu Sans Mono regular TTF")
    parser.add_argument("--ffmpeg", default="ffmpeg")
    generate(parser.parse_args())


if __name__ == "__main__":
    main()
