"""Measure a defocused foreground of known opacity on a real sign.

Run after tests/street_sign.py. Reuse its output directory as the second
argument. Geometry is fixed and all versions receive the same composite.
"""
from pathlib import Path
import json
import subprocess
import sys
import tempfile

import cv2 as cv
import numpy as np

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "clients/python"))
from frameweft import Cli


def rgb(folder, t):
    data = np.fromfile(folder / f"{t:08d}.png", dtype=np.uint8)
    return cv.imdecode(data, cv.IMREAD_COLOR)[:, :, ::-1].astype(float) / 255


def linear(c):
    return np.where(c < .081, c / 4.5, ((np.maximum(c, 0) + .099) / 1.099) ** (1 / .45))


def code(c):
    return np.where(c < .018, 4.5 * c, 1.099 * np.maximum(c, 0) ** .45 - .099)


def prepare(source, fw, out):
    # Crop the decoded frame without scaling. Different directions,
    # blur widths and colours include a shirt almost as bright as the ink.
    plate = rgb(source / "raw", 74)[:192, 1280:]
    y, x = np.mgrid[0:192, 0:640]
    masks, images = [], [plate]
    for color, blur, angle in [([168, 172, 188], 3.1, .65), ([15, 14, 17], 2.1, -.35),
                               ([149, 53, 35], 4.7, .18), ([206, 206, 208], 3.8, -.89)]:
        texture = 5*np.cos(y*.11) + 4*np.cos(x*.22) + 2*np.sin((y+x)*.081)
        fg = (color + texture[:, :, None]) / 255
        for pos in (222, 247, 281, 319, 360, 400):
            t = np.clip(.5 + (x-pos + angle*(y-50)) / (4.4*blur), 0, 1)
            t = (t*t*(3-2*t))[:, :, None]
            masks.append(t)
            images.append(code(linear(plate)*t + linear(fg)*(1-t)))
    video = out / "sweep.mp4"
    ff = fw.parent / "bin/ffmpeg.exe"
    subprocess.run([ff, "-loglevel", "error", "-f", "rawvideo", "-s", "640x192", "-r", "25",
                    "-pix_fmt", "rgb24", "-i", "-", "-pix_fmt", "yuv420p", "-c:v", "libx264",
                    "-g", "1", "-crf", "8", "-threads", "3", video], check=True,
                   input=np.round(np.stack(images)*255).astype(np.uint8).tobytes())
    before = out / "source.fw"
    subprocess.run([fw, "new", before, "640", "192", "25", video], check=True, stdout=subprocess.DEVNULL)
    p = json.loads(before.read_bytes())
    c = json.loads((source/"full.fw").read_bytes())["clips"][-1]
    anchor = next(s for s in c["plane"]["frames"] if s["key"])
    q = (np.array(anchor["q"]) * [1920, 1080] - [1280, 0]) / [640, 192]
    c.update(start=0, len=len(images), parent=p["clips"][0]["id"],
             rect=[*q.min(axis=0), *(q.max(axis=0) - q.min(axis=0))])
    # Include a weak measurement on every trial frame, no true mask or
    # depth hint. This isolates compositing from motion estimation.
    c["plane"].update(base=0, frames=[
        dict(f=i, q=q.tolist(), key=i == 0, score=1. if i == 0 else .33, support=28)
        for i in range(len(images))])
    p["clips"].append(c)
    p["tracks"] = max(p["tracks"], c["track"] + 1)
    p["revision"] = "crossing"
    after = out / "trial.fw"
    after.write_text(json.dumps(p), encoding="utf-8")
    for f, dst in [(before, "raw"), (after, "edited")]:
        Cli(f, fw).frames(list(range(len(images))), out / dst)
    return masks, (x >= 230) & (x <= 386) & (y >= 34) & (y <= 69)


def run(fw, folder):
    out = Path(tempfile.mkdtemp(prefix="crossing-", dir=folder))
    masks, inside = prepare(Path(folder), Path(fw).resolve(), out)
    raw, change = out / "raw", out / "edited"
    delta = linear(rgb(change, 0)) - linear(rgb(raw, 0))
    errors = {"mixed": [], "clear": [], "all": []}
    hidden = 0
    for i, t in enumerate(masks, 1):
        before, after = rgb(raw, i), rgb(change, i)
        expected = np.clip(code(linear(before) + delta*t), 0, 1)
        diff = np.abs(expected-after)*255
        opaque = inside & (t[:, :, 0] == 0)
        clear = inside & (t[:, :, 0] == 1)
        hidden += np.any(before[opaque] != after[opaque], axis=-1).sum()
        for k, zone in zip(errors, [inside & ~opaque & ~clear, clear, inside]):
            if np.any(zone):
                errors[k].append(diff[zone].mean())
    print(json.dumps(dict(hidden=int(hidden), **{k: round(np.mean(v), 3) for k, v in errors.items()})))


if __name__ == "__main__":
    run(*sys.argv[1:])
