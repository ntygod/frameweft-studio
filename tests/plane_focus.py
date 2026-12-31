"""Measure the plane compositor's coverage against known optical blur."""
from pathlib import Path
import json
import os
import subprocess as sp
import sys

import cv2 as cv
import numpy as np

folder = Path(__file__).resolve().parents[1] / ".ai-work" / "plane-focus"
folder.mkdir(parents=True, exist_ok=True)
fw = Path(sys.argv[1]).resolve()
env = dict(os.environ, FRAMEWEFT_DATA=str(folder / "data"))


def run(*args, ops=None):
    sp.run([fw, *map(str, args), "--overwrite"], cwd=folder, env=env, check=True,
           input=json.dumps(ops).encode(), stdout=sp.DEVNULL)


def read(name):
    return json.loads((folder / name).read_bytes())


def blur(image, sigma):
    return cv.GaussianBlur(image, (0, 0), sigma) if sigma else image


def measure(sigma):
    src = np.full((240, 560, 3), 214, np.uint8)
    cv.putText(src, "MORNING 58", (52, 149), cv.FONT_HERSHEY_DUPLEX, 2.18, (28,) * 3, 6, cv.LINE_AA)
    cv.imwrite(str(folder / "frame.png"), blur(src, sigma))
    run("new", "plate.fw", 560, 240, 25, "frame.png")
    parent = read("plate.fw")["clips"][0]["id"]
    quad = [[x / 560, y / 240] for x, y in [(30, 70), (530, 70), (530, 168), (30, 168)]]
    run("edit", "plate.fw", "-", "print.fw", ops=[dict(op="plane", id=parent, t=0, start=0, end=1,
        text="HARBOR 35", quad=quad, method="none", protect=0.)])
    project = read("print.fw")
    label = project["clips"][-1]
    label["size"] = 61

    def frame(mode, color):
        label["color"] = color
        label["plane"]["optics"] = mode
        (folder / "sample.fw").write_text(json.dumps(project), encoding="utf8")
        run("preview", "sample.fw", 0, "sample.png")
        return cv.imread(str(folder / "sample.png"), 0).astype(np.float32)

    # Cancelling the background with black and white passes isolates coverage.
    masks = [(frame(k, "#ffffff") - frame(k, "#000000"))[74:164, 31:529]
             for k in ("sharp", "legacy", "lens")]
    expected = blur(masks[0], sigma)
    return [np.abs(expected - actual).mean() for actual in masks]


if __name__ == "__main__":
    scores = []
    for sigma in (0., .45, .8, 1.25, 1.7, 2.4, 3.):
        scores.append(measure(sigma))
        print("sigma", sigma, "sharp, legacy, lens", np.round(scores[-1], 3))
    print("mean absolute error", np.round(np.mean(scores, axis=0), 3))
