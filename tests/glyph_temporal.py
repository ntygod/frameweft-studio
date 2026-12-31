"""Temporal repair error on the actual re-encoded frames, with clean frames withheld."""

from pathlib import Path
import sys, json
import numpy as np
import cv2 as cv

p = Path(".ai-work/deep/glyph")
tag = sys.argv[1]
names = ["field", "under", tag + "-field-clean"]
videos = [cv.VideoCapture(str(p / (s + ".mp4"))) for s in names]


def areas():
    # Labels intentionally share a boundary between the two subtitle lines.
    return [
        ("title", 103, 109, 683, 289, 0, 83),
        ("strap", 118, 290, 663, 357, 0, 83),
        ("price", 1363, 118, 1810, 230, 6, 83),
        ("bilingual", 718, 882, 1202, 1020, 3, 46),
        ("flash", 1599, 619, 1826, 720, 19, 25),
        ("title in shot 2", 132, 113, 720, 300, 83, 164),
    ]


items = areas()
bins = {e[0]: [] for e in items}
last = {}
for t in range(164):
    src, ref, test = [v.read()[1] for v in videos]
    assert test is not None
    for name, x, y, u, b, start, end in items:
        if not start <= t < end:
            continue
        s = np.s_[y:b, x:u]
        err = test[s].astype(np.float32) - ref[s]
        text = cv.absdiff(src[s], ref[s]).mean(2) > 32
        bins[name].append(
            [
                t,
                abs(err).mean(),
                abs(err[text]).mean(),
                (abs(err[text]).mean(1) > 24).mean(),
                abs(err - last.get(name, err)).mean(),
            ]
        )
        last[name] = err
for k, records in bins.items():
    a = np.array(records)
    print(
        k,
        len(a),
        "abs/ink/ink>24/temporal residual",
        np.round(a[:, 1:].mean(0), 4),
        "worst frame/abs",
        a[a[:, 1].argmax(), :2].round(3),
    )
(p / (tag + "-temporal.json")).write_text(json.dumps(bins, default=float))
