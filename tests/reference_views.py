"""Explicit second view, brief inserts, occlusion and simultaneous copies."""
from pathlib import Path
import json
import os
import subprocess as sp
import sys

import cv2 as cv
import numpy as np

fw = Path(sys.argv[1]).resolve()
work = Path(__file__).resolve().parents[1] / ".ai-work" / "reference-views"
work.mkdir(parents=True, exist_ok=True)
env = dict(os.environ, FRAMEWEFT_DATA=str(work / "data"))
w, h = 960, 540
tw, th = 100, 90


def run(*args):
    return json.loads(sp.check_output([fw, *map(str, args)], cwd=work, env=env))


def movie():
    tile = np.full((th, tw, 3), (168, 76, 36), np.uint8)
    cv.rectangle(tile, (1, 1), (98, 88), (236, 220, 192), 4, cv.LINE_AA)
    empty = tile.copy()
    cv.fillConvexPoly(tile, np.array([(12, 70), (54, 12), (76, 70)]), (76, 194, 245), cv.LINE_AA)
    cv.circle(tile, (76, 30), 10, (202, 241, 215), -1, cv.LINE_AA)
    cv.line(tile, (19, 31), (80, 66), (36, 38, 52), 6, cv.LINE_AA)
    cv.line(tile, (20, 76), (83, 76), (106, 236, 230), 5, cv.LINE_AA)
    alt = np.full((th, tw, 3), (10, 146, 88), np.uint8)
    cv.rectangle(alt, (1, 1), (98, 88), (226, 230, 218), 4, cv.LINE_AA)
    cv.putText(alt, "5", (23, 72), cv.FONT_HERSHEY_DUPLEX, 2.4, (23, 15, 28), 7, cv.LINE_AA)
    cv.circle(alt, (26, 23), 9, (250, 245, 228), -1, cv.LINE_AA)
    film = cv.VideoWriter(str(work / "views.mp4"), cv.VideoWriter_fourcc(*"mp4v"), 24, (w, h))
    assert film.isOpened()
    colors = [(25, 70, 92), (155, 177, 78), (80, 112, 178), (18, 42, 19)]
    for f in range(120):
        a = np.full((h, w, 3), colors[f // 30], np.uint8)
        for k in range(8):
            cv.line(a, (0, k * 79), (w, k * 66), (116, 133, 122), 3)

        def paste(img, x, y):
            a[y : y + th, x : x + tw] = img

        if f < 30 and not 12 <= f < 19:
            paste(tile, 110 + f * 2, 114)
        if 31 <= f < 34:
            paste(tile, 310, 214)
        if 43 <= f < 46:
            paste(tile, 620, 232)
        if 60 <= f < 90:
            paste(alt, 620, 232)
            paste(empty, 200, 130)
        if 91 <= f < 94:
            paste(alt, 350, 130)
        if 101 <= f < 107:
            paste(tile, 150, 230)
            paste(alt, 590, 290)
        film.write(a)
    film.release()
    return run("new", "scene.fw", w, h, 24, "views.mp4", "--overwrite")["clips"][0]["id"]


def box(x, y):
    return [x / w, y / h, tw / w, th / h]


source = movie()
query = [fw, "motif", "scene.fw", source, "0", "120", "6", *map(str, box(122, 114))]
views = [{"t": 75, "rect": box(620, 232)}]
first = [(0, 12, 1), (19, 30, 1), (31, 34, 1), (43, 46, 1), (101, 107, 1)]
extra = [(60, 90, 2), (91, 94, 2), (101, 107, 2)]


def search(refs):
    cmd = query + (["--references", "-"] if refs else [])
    plan = json.loads(sp.check_output(cmd, input=json.dumps(refs).encode(), cwd=work, env=env))
    assert plan["cuts"] == [0, 30, 60, 90, 120]
    rows = plan["layers"]
    hits = sorted((*r["matchedRange"], r["view"]) for r in rows)
    assert hits == sorted(first + (extra if refs else [])), hits
    assert [r["matchedRange"] for r in rows if r["enabled"]] == [[0, 12]]
    assert [r["gap"] for r in rows if "gap" in r] == [[12, 19]]
    for r in rows:
        assert r["referenceFrame"] == (6 if r["view"] == 1 else 75)
        assert r["enabled"] or r["needsReview"]
        assert r["ambiguous"] == bool(refs and r["start"] == 101)
    return len(rows)


print(f"one view {search([])}, two views {search(views)}, one enabled")
