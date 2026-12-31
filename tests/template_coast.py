"""Independent artwork. Only source.mp4 is handed to Frameweft, never truth2.json."""

import json, subprocess as sp
from pathlib import Path
import cv2 as cv
import numpy as np
from PIL import Image, ImageFont, ImageDraw

p = Path(".ai-work/deep/matrix")
p.mkdir(parents=True, exist_ok=True)
ff = Path(".ai-work/studio/target/release/bin/ffmpeg.exe")
W, H, N = 1280, 720, 228


def encoder(name, w, h):
    return sp.Popen(
        [
            str(ff),
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-s",
            f"{w}x{h}",
            "-r",
            "24",
            "-i",
            "-",
            "-an",
            "-c:v",
            "libx264",
            "-crf",
            "17",
            "-g",
            "96",
            "-pix_fmt",
            "yuv420p",
            str(p / name),
        ],
        stdin=sp.PIPE,
    )


def frames(name, n, w=W, h=H):
    cap = cv.VideoCapture(str(p.parent / "vos" / name))
    vs = []
    for i in range(n):
        ok, f = cap.read()
        if not ok:
            break
        vs.append(cv.cvtColor(cv.resize(f, (w, h), interpolation=cv.INTER_AREA), cv.COLOR_BGR2RGB))
    assert len(vs) >= n
    return vs


sea = frames("../../motion/camera.mp4", 100)
wing = frames("wing.mp4", 95)
nectar = frames("nectar.mp4", 88)


# Second independent film, dark translucent line-art, no white rails.
def norm(box):
    x, y, r, b = box
    return [x / W, y / H, (r - x) / W, (b - y) / H]


def other():
    e = encoder("coast.mp4", W, H)
    truth = []
    for t in range(164):
        k = t // 82
        u = t % 82
        if not k:
            frame = wing[u].copy()
            src = sea
        else:
            frame = sea[u].copy()
            src = nectar
        meta = {}
        if 13 <= u < 72:
            x = round(105 - 72 * max(0, (29 - u) / 16)) if k == 0 else 824
            y = 432 if k == 0 else 52
            dx = 336
            dy = 189
            if k == 1:
                cv.rectangle(frame, (x - 1, y - 1), (x + dx, y + dy), (12, 18, 24), 2)
            frame[y : y + dy, x : x + dx] = cv.resize(src[u], (dx, dy), interpolation=cv.INTER_AREA)
            meta["inset"] = norm((x, y, x + dx, y + dy))
        if 6 <= u < 78:
            x = 990 if k == 0 else 134
            y = 72 if k == 0 else 500
            patch = frame[y : y + 108, x : x + 140].copy()
            tone = (17, 42, 96)
            for q in [0, 27, 54]:
                cv.polylines(
                    patch, [np.int32([(6 + q, 81), (39 + q, 24), (74 + q, 81)])], False, tone, 12, cv.LINE_AA
                )
            fade = min(1, (u - 5) / 10, (78 - u) / 9)
            alpha = fade * 0.64
            frame[y : y + 108, x : x + 140] = cv.addWeighted(
                patch, alpha, frame[y : y + 108, x : x + 140], 1 - alpha, 0
            )
            meta["mark"] = norm((x, y + 14, x + 140, y + 92))
            meta["alpha"] = alpha
        e.stdin.write(frame.tobytes())
        truth.append(meta)
        if t in [49, 131]:
            Image.fromarray(frame).save(p / f"other-{t}.png")
    e.stdin.close()
    assert e.wait() == 0
    (p / "truth2.json").write_text(json.dumps(truth), encoding="utf8")


other()
