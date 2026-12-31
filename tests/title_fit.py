"""Fit known single-line lettering on local frames from restoration_quality.py.

This evaluates the recovered style. It does not measure OCR, reading speed
or the appearance of a different word. Fonts are read from the local machine.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
from tempfile import mkdtemp

import cv2 as cv
import numpy as np
from PIL import Image, ImageDraw, ImageFont

from restoration_quality import CASES, ROOT, Cli, read_png, save

W, H = 432, 208
GROUPS = {
    "study": ("london", "bus", "mobile", "prague"),
    "transfer": ("foreman", "flower", "coastguard", "highway"),
}


def shots(inputs, group):
    for name in GROUPS[group]:
        case = next((root / name for root in inputs if (root / name / "patch.json").exists()), None)
        if case is None:
            continue
        x, y, w, h = json.loads((case / "patch.json").read_bytes())["rect"]
        first = CASES[name]["range"][0]
        images = []
        for i in range(5):
            raw = read_png(case / f"clean-{first + i}.png")
            hh, ww = raw.shape[:2]
            size = round(w * ww * 1.5), round(h * hh * 1.8)
            center = (x + w / 2) * ww, (y + h / 2) * hh
            crop = cv.getRectSubPix(raw, size, center)
            images.append(cv.resize(crop, (W, H)))
        yield name, images


def lettering(group):
    if group == "study":
        return "STOP", "arialbd.ttf", 74, [
            (0, "#ffc21b", "#14141a"), (2, "#ffc21b", "#14141a"), (3, "#ffc21b", "#14141a"),
            (0, "white", "black"), (2, "white", "black"), (4, "white", "#13162a"),
        ]
    return "LOT 12", "verdanab.ttf", 39, [
        (0, "#5ee8f4", "#11172d"), (1, "#5ee8f4", "#11172d"), (2, "#5ee8f4", "#11172d"),
        (0, "white", "#101620"), (2, "white", "#101620"), (3, "white", "#101620"),
    ]


def prepare(inputs, group, folder, ffmpeg, compressed):
    words, family, size, tests = lettering(group)
    font = ImageFont.truetype(str(Path(os.environ["WINDIR"]) / "Fonts" / family), size)
    left, top, right, bottom = font.getbbox(words)
    w, h = right - left, bottom - top
    origin = ((W - w) // 2 - left, (H - h) // 2 - top)
    rect = [((W - w) // 2 - 29) / W, ((H - h) // 2 - 22) / H, (w + 58) / W, (h + 44) / H]
    blocks = list(shots(inputs, group))
    if not blocks:
        raise SystemExit(f"Missing {group} frames. Supply the output of restoration_quality.py.")
    src = folder / "marked.mkv"
    codec = (["-c:v", "libx264", "-crf", "20", "-pix_fmt", "yuv420p"] if compressed else
             ["-c:v", "ffv1", "-level", "3", "-pix_fmt", "bgr0", "-g", "1"])
    args = [ffmpeg, "-loglevel", "error", "-f", "rawvideo", "-video_size", f"{W}x{H}",
            "-pixel_format", "bgr24", "-framerate", "25", "-i", "-", *codec, src]
    cases = []
    with subprocess.Popen(args, stdin=subprocess.PIPE) as encoder:
        for shot, frames in blocks:
            for width, fill, edge in tests:
                start = len(cases) * 5
                for frame in frames:
                    image = Image.fromarray(frame[:, :, ::-1].copy())
                    ImageDraw.Draw(image).text(origin, words, font=font, fill=fill,
                                              stroke_width=width, stroke_fill=edge)
                    encoder.stdin.write(np.asarray(image)[:, :, ::-1].tobytes())
                cases.append(dict(shot=shot, text=words, start=start, rect=rect, face=family,
                                  height=h, fill=fill, width=width, outline=edge))
        encoder.stdin.close()
        if encoder.wait():
            raise RuntimeError("Cannot encode test strip")
    save(folder / "cases.json", cases)
    return src, cases


def measure(fw, src, cases, folder, label):
    source = folder / f"{label}-source.fw"
    clip = Cli(src, fw).run("from-video", source)["clip"]
    edits = [dict(op="patch", id=clip, original=c["text"], text="RIDE", t=c["start"] + 2,
                  rect=c["rect"], start=c["start"], end=c["start"] + 5, repair="detail",
                  fitStyle=True) for c in cases]
    project = folder / f"{label}.fw"
    Cli(source, fw).run("edit", "-", project, data=edits, timeout=600)
    rows = []
    for case, layer in zip(cases, json.loads(project.read_bytes())["clips"][1:], strict=True):
        assert layer["start"] == case["start"]
        style = layer["finish"]
        rows.append(dict(shot=case["shot"], expected=case["width"], actual=layer["outline"],
                         font=layer["font"], color=layer["color"], shadow=layer["shadow"],
                         expectedHeight=case["height"], height=round(style["heightRatio"] * layer["size"], 2)))
    errors = np.array([abs(row["actual"] - row["expected"]) for row in rows])
    summary = dict(total=len(rows), exact=int(sum(errors == 0)), error=float(errors.mean()),
                   incorrectShadow=sum(row["shadow"] for row in rows),
                   heightError=float(np.mean([abs(r["expectedHeight"] - r["height"]) for r in rows])))
    save(folder / f"{label}.json", dict(summary=summary, rows=rows))
    print(label, summary, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fw", type=Path)
    parser.add_argument("inputs", nargs="+", type=Path)
    parser.add_argument("--before", type=Path)
    parser.add_argument("--group", choices=GROUPS, default="study")
    parser.add_argument("--h264", action="store_true", help="encode the strip at CRF 20 with 4:2:0 chroma")
    parser.add_argument("--ffmpeg", type=Path)
    opt = parser.parse_args()
    output = Path(mkdtemp(prefix="title-fit-", dir=ROOT / ".ai-work"))
    print(output, flush=True)
    ffmpeg = opt.ffmpeg or opt.fw.resolve().parent / "bin" / "ffmpeg.exe"
    media, trials = prepare(opt.inputs, opt.group, output, ffmpeg, opt.h264)
    if opt.before:
        measure(opt.before.resolve(), media, trials, output, "before")
    measure(opt.fw.resolve(), media, trials, output, "after")
