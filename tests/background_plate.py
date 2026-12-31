"""Compare spatial repair with observed background on a moving opaque badge."""
from pathlib import Path
import json
import os
import subprocess as sp
import sys

import cv2 as cv
import numpy as np

work = Path(__file__).resolve().parents[1] / ".ai-work" / "background-plate"
work.mkdir(parents=True, exist_ok=True)
fw = Path(sys.argv[1]).resolve()
ffmpeg = Path(os.getenv("FRAMEWEFT_FFMPEG_DIR") or fw.parent / "bin") / "ffmpeg.exe"
env = dict(os.environ, FRAMEWEFT_DATA=str(work / "data"))
width, height = 960, 540


def run(*args, ops=None):
    flags = ["--overwrite"] if args[0] in ("new", "edit", "preview") else []
    data = json.dumps(ops).encode() if ops else None
    return json.loads(sp.check_output([fw, *map(str, args), *flags], cwd=work, env=env, input=data))


def position(t):
    return 80 + 9 * t, 202 + round(34 * np.sin(t / 15))


def lighting(frame, t, mode, bg, sx, sy):
    if mode == "split":
        # The printed surface slides independently from the two outer bands.
        q = round(7 * np.sin(t * .2))
        frame[110:359] = bg[sy+110:sy+359, sx+q:sx+q+width]
        return frame
    x = np.linspace(-.5, .5, width, dtype=np.float32)[None, :, None]
    y = np.linspace(-.5, .5, height, dtype=np.float32)[:, None, None]
    a = np.float32(np.sin(.147*t))
    b = np.float32(np.cos(.16*t))
    if mode == "cast":
        gain = np.float32([1. + .24*a, 1. + .065*b, .985 - .16*a])
        bias = (np.float32([9*b, 7*a, -7*a]) + x*np.float32([26*a, -6*a, -22*a])
                + y*np.float32([13*b, -9*b, -23*a]))
    elif mode == "spot":
        gain = 1.05 + np.float32(.2 * np.exp(-((x - .38*np.cos(t*.124))/.19)**2))
        bias = -42 * np.exp(-((x + .44*np.sin(t*.12))/.17)**2)
    else:
        gain = 1. + .18*a
        bias = 18*b + x*(35*a) + y*(25*b)
    return np.uint8(np.clip(np.rint(frame*gain + bias), 0, 255))


def movie(mode=None):
    rng = np.random.default_rng(710)
    y, x = np.mgrid[:660, :1180]
    noise = rng.normal(0, 7, x.shape).astype("float32")
    bg = np.stack([66 + 42 * np.sin((x-y)/95), 112 + 15 * np.cos((x+y)/116),
                   145 + 30 * np.cos((x-2*y)/195)], axis=2)
    bg = np.uint8(np.clip(np.float32(bg + noise[:, :, None]), 0, 255))
    for i in range(72):
        cv.circle(bg, (550, 262), 8 * i, (100, 142, 186), 1, cv.LINE_AA)
    for _ in range(50):
        x, y = rng.integers((50, 120), (1000, 500))
        cv.drawMarker(bg, (int(x), int(y)), (148, 188, 215), cv.MARKER_CROSS, 12, 1, cv.LINE_AA)
    for i in range(5):
        cv.putText(bg, "EAST   /   COAST", (110 + i*37, 160 + i*71), cv.FONT_HERSHEY_DUPLEX,
                   1.6, (39, 46, 72), 4, cv.LINE_AA)
    tile = np.full((90, 100, 3), (168, 76, 36), np.uint8)
    cv.rectangle(tile, (1, 1), (98, 88), (236, 220, 192), 4, cv.LINE_AA)
    cv.fillConvexPoly(tile, np.array([(12, 70), (54, 12), (76, 70)]), (76, 194, 245), cv.LINE_AA)
    cv.circle(tile, (76, 30), 10, (202, 241, 215), -1, cv.LINE_AA)
    cv.line(tile, (19, 31), (80, 66), (36, 38, 52), 6, cv.LINE_AA)
    cv.line(tile, (20, 76), (83, 76), (106, 236, 230), 5, cv.LINE_AA)
    cmd = [ffmpeg, "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "bgr24", "-s", "960x540",
           "-r", "24", "-i", "pipe:0", "-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p",
           "-preset", "ultrafast", work / "sign.mp4"]
    truth = {}
    with sp.Popen(cmd, stdin=sp.PIPE) as proc:
        for t in range(72):
            sy, sx = 45 + round(13 * np.sin(t / 28)), 15 + t * 2
            frame = bg[sy:sy+height, sx:sx+width].copy()
            if mode:
                frame = lighting(frame, t, mode, bg, sx, sy)
            if 8 <= t < 64:
                x, y = position(t)
                if t % 4 == 0:
                    truth[t] = frame[y+2:y+88, x+2:x+98].copy()
                frame[y:y+90, x:x+100] = tile
            proc.stdin.write(frame.tobytes())
    assert proc.returncode == 0
    cv.imwrite(str(work / "empty.png"), np.zeros((90, 100, 4), "uint8"))
    run("new", "start.fw", width, height, 24, "sign.mp4", "empty.png")
    return truth


def restore(known_path=False):
    p = json.loads((work / "start.fw").read_bytes())
    x, y = position(28)
    plan = run("motif", "start.fw", p["clips"][0]["id"], 0, 72, 28,
               x / width, y / height, 100 / width, 90 / height)
    layer = next(q for q in plan["layers"] if q["enabled"])
    assert (layer["start"], layer["end"], layer["role"], layer["solid"]) == (8, 64, "mark", True)
    if known_path:
        # Measure clean plate quality separately from the localisation error.
        layer["motion"] = [[t, [position(t)[0]/width, position(t)[1]/height, 100/width, 90/height]]
                           for t in range(8, 64)]
    layer["replacement"] = p["assets"][1]["id"]
    slot = run("edit", "start.fw", "-", "spatial.fw", ops=plan)["id"]
    assert "plate_estimated" in [f["code"] for f in run("check", "spatial.fw")["findings"]]
    for name, options in [("auto", {}), ("reference", {"reference": 3})]:
        op = dict(op="backgroundPlate", id=slot, localAlign=True, **options)
        run("edit", "spatial.fw", "-", name + ".fw", ops=op)
        info = run("lift-info", name + ".fw", slot)
        assert info["seen"] and not info["lost"], info


def measure(truth, mode=None):
    for name in (("auto", "reference") if mode else ("spatial", "auto", "reference")):
        errors = []
        for t, clean in truth.items():
            run("preview", name + ".fw", t, "preview.png")
            x, y = position(t)
            actual = cv.imread(str(work / "preview.png"))[y+2:y+88, x+2:x+98]
            errors.append(cv.absdiff(clean, actual).mean())
        print(f"{name}: mean {np.mean(errors):.3f}, p95 {np.percentile(errors, 95):.3f}")
        if name != "spatial":
            assert np.mean(errors) < 3.0, (mode, name, errors)


if __name__ == "__main__":
    original = movie()
    restore()
    measure(original)
    if "--lighting" in sys.argv:
        for variant in ("cast", "spot", "split", "neutral"):
            print(variant)
            original = movie(variant)
            restore(known_path=True)
            measure(original, variant)
