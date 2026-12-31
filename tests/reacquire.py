"""A moving foreground, an identical copy, full occlusion and a hard cut."""
from pathlib import Path
import json
import os
import subprocess as sp
import sys

import cv2 as cv
import numpy as np

fw = Path(sys.argv[1]).resolve()
work = Path(__file__).resolve().parents[1] / ".ai-work" / "reacquire"
work.mkdir(parents=True, exist_ok=True)
env = dict(os.environ, FRAMEWEFT_DATA=str(work / "data"))
w, h = 720, 416
tw, th = 108, 92


def run(*args, ops=None):
    data = json.dumps(ops).encode() if ops else None
    return json.loads(sp.check_output([fw, *map(str, args)], cwd=work, env=env, input=data))


def xy(t):
    return 50 + 6 * t, 135 + round(11 * np.sin(t / 7.))


def hidden(f, gradual):
    if gradual:
        return max(0, min(tw, (f - 19) * 18, (40 - f) * 18))
    return tw if 25 <= f < 35 else 0


def movie(gradual):
    rng = np.random.default_rng(50)
    film = cv.VideoWriter(str(work / "pass.mp4"), cv.VideoWriter_fourcc(*"mp4v"), 24, (w, h))
    assert film.isOpened()
    bg = rng.integers(35, 57, (h, w, 3), dtype=np.uint8)
    tile = np.full((th, tw, 3), (156, 115, 60), np.uint8)
    for _ in range(38):
        p = tuple(rng.integers([4, 4], [tw - 4, th - 4]))
        cv.circle(tile, p, int(rng.integers(2, 7)),
                  tuple(map(int, rng.integers(10, 243, 3))), -1, cv.LINE_AA)
    cv.putText(tile, "31", (13, 72), cv.FONT_HERSHEY_DUPLEX, 2, (243, 244, 219), 4, cv.LINE_AA)
    for f in range(72):
        a = bg.copy() if f < 60 else 255 - bg
        x, y = xy(f)
        a[y:y + th, x:x + tw] = tile
        cover = hidden(f, gradual)
        if gradual and cover:
            left = x + tw - cover if f < 30 else x
            cv.rectangle(a, (left, 100), (left + cover - 1, 280), (29, 51, 68), -1)
        elif cover:
            cv.rectangle(a, (175, 101), (380, 284), (29, 51, 68), -1)
        a[282:282 + th, 470:470 + tw] = tile
        film.write(a)
    film.release()
    return run("new", "pass.fw", w, h, 24, "pass.mp4", "--overwrite")["clips"][0]["id"]


def measure(source, t, gradual):
    x, y = xy(t)
    matte = dict(w=tw, h=th, runs=[[i, 0, tw] for i in range(th)])
    op = dict(op="cutout", id=source, t=t, mask="subject", rect=[x/w, y/h, tw/w, th/h], matte=matte)
    key = run("edit", "pass.fw", "-", "cut.fw", "--overwrite", ops=op)["id"]
    for mode in ["--geometry", "--adaptive"]:
        run("follow", "cut.fw", key, t, "tracked.fw", mode, "--overwrite")
        info = run("motion", "tracked.fw", key)
        truth = {i for i in range(60) if not 25 <= i < 35}
        found = {f["t"] for f in info["frames"]}
        errors, masks = [], []
        for f in info["frames"]:
            x, y = xy(f["t"])
            a, b = f["center"]
            width = tw
            cover = hidden(f["t"], gradual)
            if mode == "--adaptive" and cover:
                # Check the exported alpha against only the still-visible
                # portion, whose centre moves differently from the full card.
                width -= cover
                if f["t"] >= 30:
                    x += cover
                run("layer", "tracked.fw", key, f["t"], "layer.png", "--overwrite")
                alpha = cv.imread(str(work / "layer.png"), cv.IMREAD_UNCHANGED)[:, :, 3] > 127
                l, u, _, _ = np.rint(np.array(f["bounds"]) * [w, h, w, h]).astype(int)
                yy, xx = np.nonzero(alpha)
                area = ((xx+l >= x) & (xx+l < x+width) & (yy+u >= y) & (yy+u < y+th)).sum()
                masks.append(area / (len(yy) + width * th - area))
            errors.append(np.hypot(a*w - x - width/2, b*h - y - th/2))
        p95 = np.percentile(errors, 95)
        print(mode, t, "gradual" if gradual else "abrupt", "tracked", len(found & truth), "of", len(truth),
              "extra", sorted(found - truth), "review", info["review"], "P95 error", round(p95, 3), "px",
              "alpha IoU", round(np.mean(masks), 4) if masks else "n/a")
        # A rigid tracker needs distributed feature support. Missing a
        # narrow fragment is preferable to moving a complete rigid mask.
        assert found <= truth
        assert all(0 < hidden(i, gradual) < tw and mode == "--geometry" for i in truth - found)
        assert p95 < 2.
        if masks:
            assert np.mean(masks) > .96
        resumed = min(i for i in found if i >= 35) if t < 25 else max(i for i in found if i < 25)
        assert any(a <= resumed < b for a, b in info["review"])


for gradual in (False, True):
    source = movie(gradual)
    for anchor in (12, 45):
        measure(source, anchor, gradual)

def lettering(changed):
    """The final digit changes behind a two-second occlusion."""
    rng = np.random.default_rng(69)
    bg = cv.GaussianBlur(rng.integers(21, 64, (h, w + 120, 3), dtype=np.uint8), (13, 13), 3)
    film = cv.VideoWriter(str(work / "title.mp4"), cv.VideoWriter_fourcc(*"mp4v"), 24, (w, h))

    def at(t):
        return 32 + 3*t, 170 + round(7 * np.sin(t / 14))

    for f in range(98):
        frame = bg[:, f:f+w].copy()
        if f < 23 or f >= 72:
            title = "CHAPTER 08" if changed and f >= 72 else "CHAPTER 07"
            cv.putText(frame, title, at(f), cv.FONT_HERSHEY_DUPLEX, 1.38, (246,)*3, 3, cv.LINE_AA)
        film.write(frame)
    film.release()
    src = run("new", "title.fw", w, h, 24, "title.mp4", "--overwrite")["clips"][0]["id"]
    for t in ([12] if changed else [12, 88]):
        x, y = at(t)
        op = dict(op="patch", id=src, t=t, start=0, end=98, rect=[(x-7)/w, (y-42)/h, 290/w, 56/h],
                  text="chapter", original="CHAPTER 07", fitStyle=True)
        key = run("edit", "title.fw", "-", "letter.fw", "--overwrite", ops=op)["id"]
        run("lettering", "letter.fw", key, t, "follow.fw", "--overwrite")
        data = run("motion", "follow.fw", key)
        truth = set(range(23)) if changed else set(range(23)) | set(range(72, 98))
        assert {hit["f"] for hit in data["frames"]} == truth
        if not changed:
            resumed = 72 if t == 12 else 22
            assert any(a <= resumed < b for a, b in data["review"])


lettering(False)
lettering(True)
