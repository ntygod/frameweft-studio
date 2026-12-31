"""Isolated high-contrast title fits on real backgrounds. See docs/RepairReview.md."""
import argparse
import json
import os
from pathlib import Path
import subprocess
from tempfile import mkdtemp

import cv2 as cv
import numpy as np
from PIL import Image, ImageDraw, ImageFont

from title_fit import ROOT, W, H, Cli, prepare, read_png, save, shots

# The engine receives only the transcription and a loose, often offset box.
# The last two instructions describe text we did not draw.
TESTS = [
    ("flower", "PORT 6", "arialbd", 45, "white", 12, -4),
    ("flower", "9 GATES", "tahomabd", 33, "white", -20, -6),
    ("flower", "NEW PRICE", "arial", 38, "white", 9, 11),
    ("flower", "LAKE ST", "verdanab", 39, "#fffce9", -13, 4),
    ("foreman", "LAKE ST", "verdanab", 39, "#fffce9", -15, 4),
    ("foreman", "WEST 23", "segoeuib", 34, "white", 12, -9),
    ("foreman", "Arrivals", "calibrib", 41, "white", 8, 5),
    ("coastguard", "MILE 56", "arialbd", 35, "#12232d", 4, -8),
    ("highway", "2nd EXIT", "segoeuib", 48, "white", 14, 4),
    ("flower", "RETURN 20", "tahomabd", 38, None, -1, 4),
    ("foreman", "LEVEL 8", "arialbd", 37, None, 13, -6),
]


# A separate, frozen set of crops. Each tuple gives the first of five
# frames and the position of the crop in the original webm.
LOCATIONS = [
    ("freight", 111, "Track 02", "arialbd", 36, "white", .27, -10, 4),
    ("steam", 214, "SOUTH", "tahomabd", 35, "#f5f3f9", .23, 9, -11),
    ("london", 563, "10 MIN", "segoeuib", 44, "#182232", .36, 4, 9),
    ("prague", 182, "Park Rd", "arial", 44, "white", .42, -12, -7),
    ("lathe", 315, "B2 015", "verdanab", 30, "#151515", .36, 14, -5),
    ("freight", 310, "LOCAL", "calibrib", 36, "#ffffd8", .55, 0, 10),
    ("steam", 178, "ZONE 3", "verdanab", 36, "#ffffeb", .20, 4, -9),
    ("london", 314, "REVIEW", "arialbd", 43, "white", .64, -4, 6),
    ("prague", 262, "120 km", "tahomabd", 35, "#161525", .25, 15, 0),
    ("lathe", 236, "WOOD", "segoeuib", 37, "#fbfbff", .47, 0, -6),
]


def crop_frames(base, shot, first, anchor):
    video = cv.VideoCapture(str(base / (shot + ".webm")))
    try:
        for _ in range(first):
            if not video.grab():
                raise ValueError(f"Missing frames in {shot}")
        result = []
        for _ in range(5):
            ok, frame = video.read()
            if not ok:
                raise ValueError(f"Cannot decode {shot}")
            h, w = frame.shape[:2]
            cw = min(w, 1120)
            ch = round(cw * H / W)
            x = (w-cw)//2
            y = int(np.clip(anchor*h-ch/2, 0, h-ch))
            result.append(cv.resize(frame[y:y+ch, x:x+cw], (W, H), interpolation=cv.INTER_AREA))
        return result
    finally:
        video.release()


def stamp(face, size, word):
    font = ImageFont.truetype(str(Path(os.environ["WINDIR"]) / "Fonts" / face), size)
    l, t, r, b = font.getbbox(word)
    return font, ((W - r + l) // 2 - l, (H - b + t) // 2 - t), r - l, b - t


def extra(frames, ffmpeg, folder, locations=None):
    tests = TESTS
    pad_x, pad_y, crf = 28, 22, "20"
    if locations:
        tests = []
        pad_x, pad_y, crf = 29, 20, "21"
        for shot, first, word, name, size, fill, anchor, dx, dy in LOCATIONS:
            key = f"{shot}-{first}"
            frames[key] = crop_frames(locations, shot, first, anchor)
            tests.append((key, word, name, size, fill, dx, dy))
    file = folder / "glare.mkv"
    cmd = [ffmpeg, "-loglevel", "error", "-f", "rawvideo", "-video_size", f"{W}x{H}",
           "-pixel_format", "bgr24", "-framerate", "25", "-i", "-", "-c:v", "libx264",
           "-crf", crf, "-pix_fmt", "yuv420p", file]
    cases = []
    with subprocess.Popen(cmd, stdin=subprocess.PIPE) as encoder:
        for shot, word, name, size, fill, dx, dy in tests:
            font, at, w, h = stamp(name + ".ttf", size, word)
            rect = [((W-w)//2-pad_x+dx)/W, ((H-h)//2-pad_y+dy)/H,
                    (w+2*pad_x)/W, (h+2*pad_y)/H]
            cases.append(dict(shot=shot, text=word, start=len(cases)*5, face=name+".ttf",
                              size=size, fill=fill, height=h, rect=rect))
            for raw in frames[shot]:
                image = Image.fromarray(raw[:, :, ::-1].copy())
                if fill:
                    ImageDraw.Draw(image).text(at, word, font=font, fill=fill)
                encoder.stdin.write(np.asarray(image)[:, :, ::-1].tobytes())
        encoder.stdin.close()
        if encoder.wait():
            raise RuntimeError("Cannot encode title strip")
    save(folder / "cases.json", cases)
    return file, cases


def measure(exe, file, case, clean, out):
    out.mkdir()
    src, draft = out / "input.fw", out / "draft.fw"
    clip = Cli(file, exe).run("from-video", src)["clip"]
    t = case["start"] + 2
    op = dict(op="patch", id=clip, original=case["text"], text="RIDE", t=t,
              start=t-2, end=t+3, rect=case["rect"], fitStyle=True, repair="detail")
    Cli(src, exe).run("edit", "-", draft, data=op)
    layer = json.loads(draft.read_bytes())["clips"][-1]
    style = layer["finish"]
    row = dict(shot=case["shot"], text=case["text"], font=layer["font"],
               similarity=style["similarity"], present=bool(case["fill"]))
    row["keptBox"] = bool(np.allclose(layer["rect"], case["rect"]))
    engine = Cli(draft, exe)
    for name, flags in [("original", ["--original"]), ("erase", [])]:
        engine.run("repair", layer["id"], t, out / (name + ".png"), *flags)
    engine.run("preview", t, out / "composite.png")
    old, plate, result = [read_png(out / (s + ".png")) for s in ("original", "erase", "composite")]
    x, y, w, h = np.rint(np.array(case["rect"]) * [W, H, W, H]).astype(int)
    outside = np.ones((H, W), dtype=bool)
    outside[y:y+h, x:x+w] = False
    row["outside"] = int(np.any(old[outside] != plate[outside], axis=1).sum())
    row["compositeOutside"] = int(np.any(old[outside] != result[outside], axis=1).sum())
    if not row["present"]:
        return row
    row["heightError"] = abs(style["heightRatio"] * layer["size"] - case["height"])
    x, y, w, h = layer["rect"]
    row["centerError"] = float(np.hypot(W*(x+w/2-0.5)+layer["x"], H*(y+h/2-0.5)+layer["y"]))
    font, at, _, _ = stamp(case["face"], case.get("size", 39), case["text"])
    bitmap = Image.new("L", (W, H))
    ImageDraw.Draw(bitmap).text(at, case["text"], font=font, fill=255)
    alpha = np.asarray(bitmap)
    row["hidden"] = float(cv.absdiff(plate, clean)[alpha >= 250].mean())
    far = cv.dilate(alpha, np.ones((9, 9), np.uint8)) == 0
    row["beyondStrokes"] = int((far & np.any(old != plate, axis=2)).sum())
    return row


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fw", type=Path)
    parser.add_argument("inputs", nargs="+", type=Path)
    parser.add_argument("--before", type=Path)
    parser.add_argument("--ffmpeg", type=Path)
    parser.add_argument("--locations", action="store_true", help="Pass a folder of five original webm files")
    opt = parser.parse_args()
    out = Path(mkdtemp(prefix="title-glare-", dir=ROOT / ".ai-work"))
    print(out, flush=True)
    tool = opt.ffmpeg or opt.fw.resolve().parent / "bin" / "ffmpeg.exe"
    queue, frames = [], {}
    if not opt.locations:
        frames = dict(shots(opt.inputs, "transfer"))
        if any(test[0] not in frames for test in TESTS):
            raise SystemExit("Supply the four transfer backgrounds from restoration_quality.py")
        for compressed in (True, False):
            folder = out / ("lossy" if compressed else "raw")
            folder.mkdir()
            movie, cases = prepare(opt.inputs, "transfer", folder, tool, compressed)
            queue += [(movie, c) for c in cases if c["shot"] in (["flower", "foreman"] if compressed else ["flower"])
                      and c["fill"] == "white" and not c["width"]]
    movie, cases = extra(frames, tool, out, opt.inputs[0] if opt.locations else None)
    queue.extend((movie, c) for c in cases)
    for name, exe in [("before", opt.before), ("after", opt.fw)]:
        if not exe:
            continue
        rows = [measure(exe.resolve(), film, c, frames[c["shot"]][2], out / f"{name}-{i}")
                for i, (film, c) in enumerate(queue)]
        actual = [row for row in rows if row["present"]]
        means = {key: float(np.mean([r[key] for r in actual])) for key in ("heightError", "centerError", "hidden")}
        totals = {key: sum(r[key] for r in actual) for key in ("outside", "compositeOutside", "beyondStrokes")}
        save(out / f"{name}.json", dict(means=means, totals=totals, rows=rows))
        print(name, len(actual), means, totals, flush=True)

