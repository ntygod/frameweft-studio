"""Compare raw engine frames before compression at both sides of a cut."""

import cv2 as cv
import numpy as np
from pathlib import Path
import json, subprocess as sp

root = Path(".ai-work/deep/agent")
cli = Path(".ai-work/studio/target/release/fw.exe")


def frame(doc, at):
    path = root / (doc + "-" + str(at) + ".png")
    sp.run([cli, "preview", root / (doc + ".fw"), str(at), path], stdout=sp.DEVNULL, check=True)
    return cv.imread(str(path))


metrics = {}
for t in (0, 24, 55, 56, 95):
    before = frame("new", t)
    after = frame("KimiLive-initial", t)
    result = frame("KimiLive-edit", t)
    d = np.max(cv.absdiff(before, after), axis=2)
    diff = d.copy()
    diff[517:690, 746:945] = 0
    metrics[t] = {
        "left_changed": int((d[:, :720] > 0).sum()),
        "outside_changed": int((diff > 0).sum()),
        "all_changed": int((d > 0).sum()),
        "compound_changed": int((before != result).any(axis=2).sum()),
    }
    if t == 24:
        cv.imwrite(
            str(root / "actual.png"), np.vstack([x[510:697, 730:1040] for x in [before, after, result]])
        )
print(metrics)
(root / "boundary.json").write_text(json.dumps(metrics))
