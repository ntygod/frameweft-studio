"""Offline evaluation only. Uses independent truth AFTER the Rust edits.
Run from repo root. Fixtures in .ai-work/deep/read7, glyph and matrix.
No network or credentials are used by this script.
"""
import json
import sys
from pathlib import Path

import cv2 as cv
import numpy as np

root = Path(".ai-work/deep/read7")


def read(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def expected(k, dims):
    if k != "source":
        return read(root / "voyage-truth.json" if k == "voyage" else root.parent / "glyph/truth.json")
    sequence = read(root.parent / "matrix/truth.json")
    spans = {}
    for t, frame in enumerate(sequence):
        for i, (s, r, alpha) in enumerate(frame["words"]):
            if alpha <= 0:
                continue
            key = frame["shot"], s, i
            item = spans.setdefault(key, dict(text=s, start=t, rects={}))
            item["end"] = t + 1
            item["rects"][t] = np.array(r) * np.tile(dims, 2)
    return list(spans.values())


def match(tag, k):
    # Assign by geometry and time only, ignoring the text value.
    doc = read(root / f"{tag}-{k}.fw")
    clip = doc["clips"][0]
    asset = doc["assets"][0]
    dims = asset["w"], asset["h"]
    ops = clip["catalog"]["rows"]["ops"]
    truth = expected(k, dims)
    scores = []
    for i, r in enumerate(ops):
        for j, target in enumerate(truth):
            left = max(target["start"], r["start"])
            right = min(target["end"], r["end"])
            if right <= left:
                continue
            t = min(right - 1, max(left, r["t"]))
            rect = np.array(r["rect"]) * np.tile(dims, 2)
            goal = (target["rects"][t].copy() if "rects" in target else np.array(target["rect"], dtype=float))
            goal[0] += (t - target["start"]) * target.get("velocity", 0)
            overlap = (np.minimum(rect[:2]+rect[2:], goal[:2]+goal[2:]) - np.maximum(rect[:2], goal[:2])).clip(min=0)
            area = np.prod(overlap)
            iou = area / (np.prod(rect[2:]) + np.prod(goal[2:]) - area)
            temporal = (right-left)/(max(target["end"], r["end"])-min(target["start"], r["start"]))
            if iou > .35 and temporal > .40:
                scores.append((iou * temporal, i, j, iou))
    got, used, audit = set(), set(), []
    for _, i, j, iou in sorted(scores, reverse=True):
        if i in got or j in used:
            continue
        got.add(i)
        used.add(j)
        v, w = ops[i], truth[j]
        audit.append(dict(slot=v["param"], recognized=v["original"], truth=w["text"],
                          exact=v["original"] == w["text"], spaces=v["original"].split() == w["text"].split(),
                          time=[v["start"]-w["start"], v["end"]-w["end"]],
                          iou=round(float(iou), 3)))
    live = read(root / f"live-{k}.json")
    stats = dict(available=len(ops), matched=len(got), missing=len(truth)-len(used),
                 extra=len(ops)-len(got), exact=sum(v["exact"] for v in audit),
                 normalized=sum(v["spaces"] for v in audit),
                 timing=sum(not any(v["time"]) for v in audit), review=sum(int(v.get("needsReview", False)) for v in ops),
                 detection_ms=live["ms"], requests=[{a: b for a, b in r.items() if a != "rows"} for r in live["requests"]])
    print(k, {a: b for a, b in stats.items() if a != "requests"})
    return dict(stats=stats, audit=audit)


def video(erased):
    # All three files are decoded identically. The erased file has one
    # extra lossy encode, so leave that error in the measurement.
    caps = [cv.VideoCapture(str(root/name)) for name in ("voyage.mp4", "bare.mp4", erased)]
    checks = dict(card=(4, 69, 20, 8, 585, 270), captions=(10, 56, 420, 630, 984, 782),
                  flash=(58, 64, 590, 385, 826, 482), heading=(76, 135, 65, 86, 550, 295),
                  number=(86, 125, 1080, 590, 1390, 716), small=(0, 74, 1080, 68, 1350, 143))
    out = {name: [] for name in checks}
    for t in range(138):
        frames = [c.read()[1] for c in caps]
        assert all(x is not None and x.shape[:2] == (810, 1440) for x in frames), t
        for key, (l, r, x, y, ex, ey) in checks.items():
            if l <= t < r:
                src, bg, dst = (im[y:ey, x:ex] for im in frames)
                d = cv.absdiff(src, bg)
                mask = d.max(2) > 28
                err = cv.absdiff(dst, bg).mean(2)
                out[key].append(dict(frame=t, pixels=int(mask.sum()), before=round(float(d[mask].mean()), 3),
                                  after=round(float(err[mask].mean()), 3), spill=int(((err > 16) & ~mask).sum())))
    for c in caps:
        assert not c.read()[0]
        c.release()
    for name, frames in out.items():
        a = np.array([f["after"] for f in frames])
        print(name, "mean", round(a.mean(), 2), "p95", round(np.percentile(a, 95), 2),
              "worst", frames[a.argmax()]["frame"], round(a.max(), 2))
    return out


if __name__ == "__main__":
    tag, erased = sys.argv[1:]
    results = {name: match(tag, name) for name in ("field", "source", "voyage")}
    results["erase"] = video(erased)
    (root / f"metrics-{tag}.json").write_text(json.dumps(results, ensure_ascii=False, indent=2), encoding="utf8")
