#!/usr/bin/env python3
"""Analyze Holochain MoQ benchmark JSON and aligned offline video artifacts."""

import argparse
import itertools
import json
import math
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile


MODEL = "vmaf_v0.6.1"
RECORD = struct.Struct("<BI")


def invoke(command, **options):
    result = subprocess.run(command, capture_output=True, **options)
    if result.returncode:
        raise ValueError(f"{command[0]}: {result.stderr.decode(errors='replace').strip()}")
    return result


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


def i420_input(source, target):
    with source.open("rb") as data:
        magic, width, height, fps = struct.unpack("<4sIII", data.read(16))
        if magic != b"I420" or not all((width, height, fps)) or width % 2 or height % 2:
            raise ValueError("invalid av1-cpu-bench I420 header")
        frames, remainder = divmod(source.stat().st_size - 16, width * height * 3 // 2)
        if not frames or remainder:
            raise ValueError("I420 dump must contain whole frames")
        with target.open("wb") as raw:
            shutil.copyfileobj(data, raw)
    options = ["-f", "rawvideo", "-pixel_format", "yuv420p", "-video_size",
               f"{width}x{height}", "-framerate", str(fps)]
    return [*options, "-i", str(target)], (width, height), fps, frames


def unpack_frames(source, target, codec, width, height, fps):
    sizes, keys = [], []
    length = source.stat().st_size
    with source.open("rb") as data, target.open("wb") as output:
        if codec == "av1":
            output.write(struct.pack("<4sHH4sHHIIII", b"DKIF", 0, 32, b"AV01", width, height, fps, 1, 0, 0))
        while header := data.read(RECORD.size):
            key, size = RECORD.unpack(header)
            if key not in (0, 1) or not 0 < size <= length - data.tell():
                raise ValueError("invalid .frames key flag or payload length")
            if key:
                keys.append(len(sizes))
            if codec == "av1":
                output.write(struct.pack("<IQ", size, len(sizes)))
            output.write(data.read(size))
            sizes.append(size)
        if not keys or keys[0] != 0:
            raise ValueError(".frames stream must start on a keyframe")
        if codec == "av1":
            output.seek(24)
            output.write(struct.pack("<I", len(sizes)))
    return sizes, keys


def probe(args, inputs, fps, check_pts=True):
    info = invoke([args.ffprobe, "-v", "error", "-select_streams", "v:0", "-show_streams",
                   "-show_frames", "-show_entries",
                   "stream=width,height,time_base:frame=width,height,pkt_size,key_frame,best_effort_timestamp",
                   "-of", "json", *inputs])
    if info.stderr:
        raise ValueError(info.stderr.decode(errors="replace").strip())
    data = json.loads(info.stdout)
    stream, = data["streams"]
    frames = data.get("frames", [])
    size = stream["width"], stream["height"]
    if not frames or any((frame["width"], frame["height"]) != size for frame in frames):
        raise ValueError("expected a nonempty stream with constant dimensions")
    if check_pts:
        tick, second = map(int, stream["time_base"].split("/"))
        origin = frames[0]["best_effort_timestamp"]
        for index, frame in enumerate(frames):
            elapsed = frame["best_effort_timestamp"] - origin
            if abs(elapsed * tick * fps - index * second) > tick * fps:
                raise ValueError(f"frame {index} is off the declared {fps} fps grid")
    return size, frames


def encoded_input(args, path, media, report, fps, temp):
    if path.suffix != ".frames":
        inputs = ["-i", str(path)]
        raw_h264 = path.suffix == ".h264"
        size, frames = probe(args, inputs, fps, check_pts=not raw_h264)
        if raw_h264:
            inputs = ["-r", str(fps), *inputs]
        return inputs, size, [int(frame["pkt_size"]) for frame in frames], [
            index for index, frame in enumerate(frames) if frame["key_frame"]]
    codec = media.get("codec", "av1")
    if codec not in ("av1", "h264"):
        raise ValueError(".frames codec must be av1 or h264")
    report_size = report.get("resolution", f"{report.get('width')}x{report.get('height')}")
    width, height = map(int, media.get("encoded_size", report_size.split("x")))
    target = temp / ("encoded.ivf" if codec == "av1" else "encoded.h264")
    sizes, keys = unpack_frames(path, target, codec, width, height, fps)
    inputs = ["-i", str(target)]
    size, frames = probe(args, inputs, fps, check_pts=codec == "av1")
    if len(frames) != len(sizes) or size != (width, height):
        raise ValueError("decoded stream disagrees with the .frames count or declared size")
    if keys != [i for i, frame in enumerate(frames) if frame["key_frame"]]:
        raise ValueError(".frames key flags disagree with the decoder")
    if codec == "h264":
        inputs = ["-r", str(fps), *inputs]
    return inputs, size, sizes, keys


def graph(index, canvas, fps, display_fps):
    width, height = canvas
    return (f"[{index}:v:0]settb=1/{fps},setpts=N,fps={display_fps}:start_time=0:round=up,"
            f"scale={width}:{height}:flags=bicubic,format=yuv420p,setsar=1")


def ffmpeg(args, inputs, filtergraph, output, **options):
    return invoke([args.ffmpeg, "-hide_banner", "-nostdin", "-xerror", "-filter_complex_threads", "2",
                   *inputs, "-filter_complex", filtergraph, "-an", *output], **options)


def to_number(value):
    return "inf" if value == "inf" else float(value)


def metric_series(path, key, count):
    values = [to_number(re.search(rf"\b{key}:(\S+)", line)[1]) for line in path.read_text().splitlines()]
    if len(values) != count:
        raise ValueError(f"{path.name}: expected {count} aligned frames, got {len(values)}")
    return values


def p05(values):
    return sorted(values, key=float)[math.ceil(len(values) * 0.05) - 1]


def score(args, temp, inputs, ref, enc, count, vmaf):
    filters = (f"{enc}[d];{ref},split={3 if vmaf else 2}[p][s]{'[v]' if vmaf else ''};"
               "[d][p]psnr=stats_file=psnr.txt:shortest=1:repeatlast=0[ps];"
               "[ps][s]ssim=stats_file=ssim.txt:shortest=1:repeatlast=0")
    if vmaf:
        filters += (f"[ss];[ss][v]libvmaf=model=version={MODEL}:log_fmt=json:"
                    "log_path=vmaf.json:n_threads=2:shortest=1:repeatlast=0")
    result = ffmpeg(args, inputs, filters, ["-f", "null", "-"], cwd=temp)
    psnr = re.search(r"PSNR y:(\S+) u:(\S+) v:(\S+) average:(\S+)", result.stderr.decode())
    if not psnr:
        raise ValueError("FFmpeg did not report aggregate PSNR")
    values = dict(zip(("psnr_y_db", "psnr_u_db", "psnr_v_db", "psnr_avg_db"), map(to_number, psnr.groups())))
    ssim = metric_series(temp / "ssim.txt", "All", count)
    values.update(psnr_y_p05_db=p05(metric_series(temp / "psnr.txt", "psnr_y", count)),
                  ssim_mean=sum(ssim) / count, ssim_p05=p05(ssim), vmaf_mean=None, vmaf_p05=None)
    if vmaf:
        scores = [frame["metrics"]["vmaf"] for frame in read_json(temp / "vmaf.json")["frames"]]
        if len(scores) != count:
            raise ValueError("VMAF frame count differs from the aligned window")
        values.update(vmaf_mean=sum(scores) / count, vmaf_p05=p05(scores))
    return values


def edit_distance(expected, observed):
    previous = list(range(len(observed) + 1))
    for i, left in enumerate(expected, 1):
        row = [i]
        for j, right in enumerate(observed, 1):
            row.append(min(row[-1] + 1, previous[j] + 1, previous[j - 1] + (left != right)))
        previous = row
    return previous[-1]


def readability(args, samples, streams, canvas, count):
    rows = []
    width, height = canvas
    for sample in samples:
        frame = sample["frame"]
        x, y, w, h = sample["crop"]
        expected = " ".join(sample["text"].split())
        if not (0 <= frame < count and 0 <= x < x + w <= width and 0 <= y < y + h <= height and expected):
            raise ValueError("OCR sample needs a transcript and a crop inside the scoring window")
        row = {**sample, "text": expected}
        for name, inputs, filters in streams:
            image = ffmpeg(args, inputs, f"{filters},format=gray,select=eq(n\\,{frame}),crop={w}:{h}:{x}:{y}",
                           ["-frames:v", "1", "-c:v", "pgm", "-f", "image2pipe", "-"]).stdout
            text = invoke([args.tesseract, "stdin", "stdout", "-l", args.ocr_language, "--psm", "6"],
                          input=image).stdout.decode()
            row[f"{name}_text"] = " ".join(text.split())
            row[f"{name}_edits"] = edit_distance(expected, row[f"{name}_text"])
        rows.append(row)
    total = sum(len(row["text"]) for row in rows)
    return {"samples": rows, **{f"{name}_cer": sum(row[f"{name}_edits"] for row in rows) / total
                                for name, *_ in streams}}


def analyze_media(args, entry, base, report, vmaf, temp):
    media = entry["media"]
    fps = media.get("encoded_fps", report.get("target_fps"))
    if type(fps) is not int or fps < 1:
        raise ValueError("media needs a positive integer encoded_fps")
    reference = (base / media["reference"]).resolve()
    if reference.suffix == ".i420":
        ref_inputs, canvas, ref_fps, count = i420_input(reference, temp / "reference.yuv")
    else:
        ref_fps = media["reference_fps"]
        if type(ref_fps) is not int or ref_fps < 1:
            raise ValueError("reference_fps must be a positive integer")
        ref_inputs = ["-i", str(reference)]
        canvas, frames = probe(args, ref_inputs, ref_fps)
        count = len(frames)
    enc_inputs, size, sizes, keys = encoded_input(args, (base / media["encoded"]).resolve(), media, report, fps, temp)
    if ref_fps % fps or count != len(sizes) * (ref_fps // fps):
        raise ValueError("expected exact durations and a reference FPS divisible by encoded FPS")
    if canvas[0] * size[1] != canvas[1] * size[0] or any(side % 2 for side in canvas):
        raise ValueError("expected matching aspect ratios and an even reference canvas")
    if report.get("frames_encoded") not in (None, len(sizes)) or any(
        report.get(field) for field in ("dropped_frames", "dropped_source", "dropped_encoder_queue")
    ):
        raise ValueError("media scoring requires a matching frame count and no reported drops")
    if not keys or keys[0] != 0:
        raise ValueError("encoded stream must start on a keyframe")
    ref = graph(1, canvas, ref_fps, ref_fps)
    enc = graph(0, canvas, fps, ref_fps)
    metrics = score(args, temp, [*enc_inputs, *ref_inputs], ref, enc, count, vmaf)
    samples = entry.get("ocr_samples", [])
    duration = count / ref_fps
    return {"encoded_size": size, "encoded_fps": fps, "display_size": canvas, "display_fps": ref_fps,
            "display_frames": count, "duration_seconds": duration, "encoded_frames": len(sizes),
            "coded_frame_kbps": sum(sizes) * 8 / (1000 * duration),
            "keyframes": {"count": len(keys),
                          "gap_max_seconds": max(((b - a) / fps for a, b in itertools.pairwise(keys)), default=None),
                          "tail_seconds": (len(sizes) - 1 - keys[-1]) / fps,
                          "max_bytes": max(sizes[i] for i in keys),
                          "byte_share": sum(sizes[i] for i in keys) / sum(sizes)},
            "metrics": metrics, "readability": readability(args, samples, [
                ("reference", ref_inputs, graph(0, canvas, ref_fps, ref_fps)), ("encoded", enc_inputs, enc),
            ], canvas, count) if samples else None}


def benchmark_rows(entry, base):
    if "benchmark" not in entry:
        return [{}]
    data = read_json(base / entry["benchmark"])
    if "section" in entry:
        data = data[entry["section"]]
    if "row" in entry:
        data = data[entry["row"]]
    return data if isinstance(data, list) else [data]


def analyze(args):
    manifest = read_json(args.manifest)
    base = args.manifest.resolve().parent
    entries = manifest["runs"]
    if manifest["version"] != 1 or not entries:
        raise ValueError("expected version 1 with at least one run")
    has_media = any("media" in entry for entry in entries)
    has_ocr = any(entry.get("ocr_samples") for entry in entries)
    if any(entry.get("ocr_samples") and "media" not in entry for entry in entries):
        raise ValueError("OCR samples require a media pair")
    filters = invoke([args.ffmpeg, "-hide_banner", "-filters"]).stdout if has_media else b""
    vmaf = bool(re.search(rb"\blibvmaf\s+VV->V", filters))
    if has_media and not vmaf and not args.allow_missing_vmaf:
        raise ValueError("FFmpeg needs libvmaf. Use --allow-missing-vmaf for PSNR/SSIM only.")
    rows, ids = [], set()
    for entry in entries:
        batch = benchmark_rows(entry, base)
        if not batch or (len(batch) != 1 and "media" in entry):
            raise ValueError(f"{entry['id']}: select exactly one benchmark row for a media pair")
        for index, report in enumerate(batch):
            label = f"{entry['id']}/{index}" if len(batch) > 1 else entry["id"]
            if label in ids:
                raise ValueError(f"duplicate run id {label}")
            ids.add(label)
            try:
                media = None
                if "media" in entry:
                    with tempfile.TemporaryDirectory(prefix="moq-quality-") as directory:
                        media = analyze_media(args, entry, base, report, vmaf, Path(directory))
                bitrate = report.get("actual_bitrate_kbps", report.get("bitrate_kbps"))
                basis = entry.get("bitrate_basis", "benchmark")
                if bitrate is None and media:
                    bitrate, basis = media["coded_frame_kbps"], "coded_frames"
                if bitrate is not None and (type(bitrate) not in (float, int) or not math.isfinite(bitrate) or bitrate < 0):
                    raise ValueError("invalid measured bitrate")
                rows.append({"id": label, "workload": entry.get("workload", report.get("input", report.get("source"))),
                             "comparison_group": entry.get("comparison_group"), "actual_kbps": bitrate,
                             "bitrate_basis": basis, "benchmark": report, "media": media})
            except (ValueError, OSError, KeyError, TypeError, struct.error) as error:
                raise ValueError(f"{label}: {error}") from error
    pairs = []
    eligible = [row for row in rows if row["comparison_group"] and row["actual_kbps"]]
    for left, right in itertools.combinations(eligible, 2):
        if (left["comparison_group"], left["bitrate_basis"]) == (right["comparison_group"], right["bitrate_basis"]):
            low, high = sorted((left["actual_kbps"], right["actual_kbps"]))
            if high / low - 1 <= args.bitrate_tolerance_percent / 100:
                pairs.append([left["id"], right["id"]])
    tools = [(args.ffmpeg, "-version", "ffmpeg"), (args.ffprobe, "-version", "ffprobe")] if has_media else []
    if has_ocr:
        tools.append((args.tesseract, "--version", "tesseract"))
    return {"version": 1, "vmaf_model": MODEL if vmaf else None, "ocr_language": args.ocr_language if has_ocr else None,
            "tools": {name: invoke([command, flag]).stdout.decode().splitlines()[0] for command, flag, name in tools},
            "bitrate_tolerance_percent": args.bitrate_tolerance_percent, "equivalent_pairs": pairs, "runs": rows}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--ffmpeg", default="ffmpeg")
    parser.add_argument("--ffprobe", default="ffprobe")
    parser.add_argument("--tesseract", default="tesseract")
    parser.add_argument("--ocr-language", default="eng")
    parser.add_argument("--allow-missing-vmaf", action="store_true")
    parser.add_argument("--bitrate-tolerance-percent", type=float, default=5)
    args = parser.parse_args()
    for option in ("ffmpeg", "ffprobe", "tesseract"):
        if "/" in getattr(args, option):
            setattr(args, option, str(Path(getattr(args, option)).resolve()))
    try:
        if not math.isfinite(args.bitrate_tolerance_percent) or args.bitrate_tolerance_percent < 0:
            raise ValueError("bitrate tolerance must be finite and nonnegative")
        report = json.dumps(analyze(args), indent=2, allow_nan=False)
        args.output.write_text(report + "\n", encoding="utf-8")
    except (ValueError, OSError, KeyError, TypeError, IndexError, struct.error) as error:
        parser.exit(1, f"analysis failed: {error}\n")


if __name__ == "__main__":
    main()
