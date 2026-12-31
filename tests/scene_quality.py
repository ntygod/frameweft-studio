"""Check moved overlays against the independent video and clean camera source.
Run after the scoped Rust tests (sequence_edit and sequence_emblem)."""

import os, json, subprocess as sp
from pathlib import Path
import cv2 as cv
import numpy as np

p = Path(".ai-work/deep/sequence7")
fw = Path(".ai-work/studio/target/release/fw.exe")
tag = os.environ.get("ROUND", "C")


def frame(name, t):
    out = p / f"{tag}-{name}-{t}.png"
    sp.run([fw, "preview", p / f"{name}.fw", str(t), out], check=True, stdout=sp.DEVNULL)
    return cv.imdecode(np.fromfile(out, dtype=np.uint8), cv.IMREAD_COLOR)


def delta(a, b):
    return np.max(cv.absdiff(a, b), axis=2)


def error(q):
    return round(float(np.mean(q)), 3)


cap = cv.VideoCapture(str(p.with_name("vos") / "wing.mp4"))
cv.setNumThreads(1)
ys, xs = np.mgrid[:720, :1280]
a = np.sqrt((xs - 79) ** 2 + (ys - 636) ** 2)
b = np.sqrt((xs - 160) ** 2 + (ys - 584) ** 2)
footage = []
stages = []
for j in range(26 + 45):
    ok, clean = cap.read()
    if j - 26 not in [0, 3, 16, 22, 23, 24, 37, 44]:
        continue
    t = j - 26 + 100
    clean = cv.resize(clean, (1280, 720), interpolation=cv.INTER_AREA)
    src = frame("镜头手记", t)
    moved = frame("icon", t)
    old = moved[595:682, 32:126].copy()
    color = lambda m: np.max(np.abs(m.astype("float") - np.array([132.0, 210.0, 246.0])), axis=2) < 35
    residual = color(moved) & ~color(clean) & (a < 34)
    rim = (a >= 28) & (a <= 34)
    outside = (a > 45) & (b > 32)
    spill = (delta(src, moved) > 0) & (b > 31.5) & (b < 53) & (a > 43)
    stages.append(
        dict(
            roi=int(np.count_nonzero(delta(src, moved)[565:578, 193:211])),
            t=t,
            inside=error(delta(moved, clean)[a < 29]),
            edge=error(delta(moved, clean)[rim]),
            reference=error(delta(src, clean)[rim]),
            yellow=int(residual.sum()),
            spill=int(spill.sum()),
            untouched=int((delta(src, moved)[outside] > 0).sum()),
        )
    )
    footage.append(np.hstack([m[538:686, 24:227] for m in [src, clean, moved]]))
cv.imwrite(str(p / f"{tag}-badge-check.png"), np.vstack(footage))
print(json.dumps(stages))
(p / f"{tag}-badge.json").write_text(json.dumps(stages, indent=2))
