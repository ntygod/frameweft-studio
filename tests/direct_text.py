"""Compare the measured visits with an independent title animation and a hidden interval."""
from pathlib import Path
import json
import os
import subprocess as sp
import sys

import cv2 as cv
import numpy as np

fw = Path(sys.argv[1]).resolve()
work = Path(__file__).resolve().parents[1] / ".ai-work" / "direct-text"
work.mkdir(parents=True, exist_ok=True)
env = dict(os.environ, FRAMEWEFT_DATA=str(work / "data"))
w, h = 960, 540


def run(*args, ops=None):
    data = json.dumps(ops).encode() if ops else None
    return json.loads(sp.check_output([fw, *map(str, args)], cwd=work, env=env, input=data))


def layout(t, row):
    x = 160 + round((t - 32) * 3.4) if row == 0 else 305 + round(111 * np.sin(t * .04))
    y = 102 + round(18 * np.sin(t * .08)) if row == 0 else 160 + 96 * row
    text = ["WINTER WALK", "TIME  07:55", "STUDIO 102", "CAMERA B"][row]
    return x, y, "TIME  07:56" if row == 1 and t >= 48 else text


def movie():
    rng = np.random.default_rng(0)
    bg = np.uint8(np.clip(70 + rng.normal(0, 12, (h, w + 200, 3)), 0, 230))
    for i in range(21):
        cv.line(bg, (i * 58, 0), (i * 58 + 190, h), (79, 60, 52), 4)
    writer = cv.VideoWriter(str(work / "source.mp4"), cv.VideoWriter_fourcc(*"mp4v"), 24, (w, h))
    assert writer.isOpened()
    for t in range(96):
        im = bg[:, 2*t:2*t + w].copy()
        for row, (a, b) in enumerate([(10, 82), (6, 92), (16, 76), (34, 68)]):
            if not a <= t < b or (row == 3 and 49 <= t < 55):
                continue
            x, y, s = layout(t, row)
            alpha = 1 if row != 2 else min(1, (t - a + 1) / 9, (b - t) / 10)
            cv.putText(im, s, (x, y), cv.FONT_HERSHEY_DUPLEX, 1.55, (70 + 175 * alpha,)*3, 3, cv.LINE_AA)
        writer.write(im)
    writer.release()
    run("new", "source.fw", w, h, 24, "source.mp4", "--overwrite")


def measure():
    refs = [(0, 32, (10, 82)), (1, 25, (6, 48)), (1, 57, (48, 92)),
            (2, 43, (16, 76)), (3, 38, (34, 49)), (3, 60, (55, 68))]
    errors = []
    for row, t, expected in refs:
        x, y, s = layout(t, row)
        hit = run("pick", "source.fw", t, x + 16, y - 16)
        r = next(c["rect"] for c in hit["candidates"] if c["role"] == "text")
        visit = run("text-span", "source.fw", hit["source"]["id"], t, *r)
        bounds = visit["start"], visit["end"]
        print(s.ljust(14), bounds, "expected", expected)
        assert bounds == expected and visit["needsReview"] and visit["moving"]
        assert len(visit["path"]) == bounds[1] - bounds[0]
        for f, q in visit["path"]:
            u, v, _ = layout(f, row)
            errors.append(np.hypot((q[0][0] - r[0])*w - (u - x), (q[0][1] - r[1])*h - (v - y)))
    print(f"{len(errors)} source displacements, median {np.median(errors):.3f} px, p95 {np.percentile(errors,95):.3f} px")
    assert np.percentile(errors, 95) < 1.3


def rotating_title():
    """Independent source-space reference for translation, scale and rotation."""
    ref = np.float32([[222, 222], [738, 222], [738, 318], [222, 318]])

    def pose(t):
        k = (t - 45) / 36
        m = cv.getRotationMatrix2D((480, 270), k * 17, 1 + .22 * k)
        m[:, 2] += [k * 71, 23 * np.sin(3 * k)]
        return m

    rng = np.random.default_rng(1395)
    bg = cv.GaussianBlur(rng.integers(15, 100, (h, w + 110, 3), dtype=np.uint8), (15, 15), 4)
    cv.line(bg, (54, 200), (856, 280), (84, 71, 61), 3)
    layer = np.zeros((h, w), np.uint8)
    cv.putText(layer, "WIND TRACE", (249, 294), cv.FONT_HERSHEY_DUPLEX, 2.25, 255, 5, cv.LINE_AA)
    writer = cv.VideoWriter(str(work / "rotation.mp4"), cv.VideoWriter_fourcc(*"mp4v"), 24, (w, h))
    assert writer.isOpened()
    for t in range(96):
        frame = bg[:, t:t + w].copy()
        if 8 <= t < 83:
            ink = cv.warpAffine(layer, pose(t), (w, h), flags=cv.INTER_CUBIC)
            frame = (frame + (231 - frame) * (ink[:, :, None] / 255)).astype(np.uint8)
        writer.write(frame)
    writer.release()
    run("new", "rotation.fw", w, h, 24, "rotation.mp4", "--overwrite")
    clip = json.loads((work / "rotation.fw").read_text(encoding="utf8"))["clips"][0]
    rect = [222 / w, 222 / h, 516 / w, 96 / h]
    visit = run("text-span", "rotation.fw", clip["id"], 45, *rect)
    assert (visit["start"], visit["end"]) == (8, 83)
    errors = []
    for t, q in visit["path"]:
        ideal = cv.transform(ref[None, :, :], pose(t))[0]
        errors.extend(np.linalg.norm(np.array(q) * [w, h] - ideal, axis=1))
    print(f"{len(errors)} corners, p95 {np.percentile(errors, 95):.3f} px")
    assert len(errors) == 300 and np.percentile(errors, 95) < 1.5
    change = {k: visit[k] for k in ("id", "rect", "start", "end", "path", "moving")}
    change.update(op="patch", t=45, text="SEA TRACK", original="WIND TRACE", fitStyle=True)
    run("edit", "rotation.fw", "-", "layer.fw", "--overwrite", ops=change)
    track = json.loads((work / "layer.fw").read_text(encoding="utf8"))["clips"][-1]["typeTrack"]
    assert len(track) == 75 and abs(track[0]["zoom"] - .774) < .012
    assert abs(track[-1]["tilt"] + 17.47) < .35


if __name__ == "__main__":
    movie()
    measure()
    rotating_title()
