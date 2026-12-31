"""Original observations and held-out backgrounds, used only after export."""

from pathlib import Path
import json, sys
import cv2 as cv
import numpy as np

p = Path(".ai-work/deep/glyph")
d = p.with_name("plane")
tag = sys.argv[1]


def get(path):
    return json.loads(path.read_text("utf-8-sig"))


def distance(a, b):
    costs = list(range(len(a) + 1))
    for j, r in enumerate(b):
        new = [j + 1]
        for i, l in enumerate(a):
            new.append(min(costs[i] + (l != r), new[i] + 1, costs[i + 1] + 1))
        costs = new
    return costs[-1]


def match(data, truth):
    # No text in the association. Maximise temporal overlap and reward
    # spatial proximity at each track's chosen exemplar. Each line at most once.
    pairs = []
    for i, g in enumerate(truth):
        for j, row in enumerate(data):
            lo = max(row["start"], g["start"])
            hi = min(row["end"], g["end"])
            if hi <= lo:
                continue
            x, y, w, h = g["rect"]
            x += (row["t"] - g["start"]) * g["velocity"]
            a, b, u, v = np.array(row["rect"]) * [1920, 1080, 1920, 1080]
            xerr = abs(x + w * 0.5 - a - u * 0.5) / max(w, u)
            yerr = abs(y + h * 0.5 - b - v * 0.5) / max(h, v)
            if xerr > 0.65 or yerr > 0.50:
                continue
            pairs.append(
                (
                    (hi - lo)
                    / (max(row["end"], g["end"]) - min(row["start"], g["start"]))
                    / (1 + xerr + yerr),
                    i,
                    j,
                )
            )
    assignment = {}
    used = set()
    for _, i, j in sorted(pairs, reverse=True):
        if i not in assignment and j not in used:
            assignment[i] = j
            used.add(j)
    tot = err = exact = interval = both = 0
    for i, g in enumerate(truth):
        row = data[assignment[i]] if i in assignment else {}
        correct = row.get("text") == g["text"]
        timing = all(g[k] == row.get(k) for k in ("start", "end"))
        tot += len(g["text"])
        err += distance(g["text"], row.get("text", ""))
        exact += correct
        interval += timing
        both += correct and timing
    return dict(
        found=len(used),
        missing=len(truth) - len(used),
        extra=len(data) - len(used),
        exact=exact,
        interval=interval,
        both=both,
        edit_distance=err,
        characters=tot,
        cer=round(err / tot, 4),
    )


truth = get(p / "truth.json")
for f in ("windows", tag + "-field-index"):
    if not (p / (f + ".json")).exists():
        continue
    print(f, match(get(p / (f + ".json"))["ops"], truth))


def read(cap, t):
    cap.set(1, t)
    ok, im = cap.read()
    assert ok
    return im


def grade(a, b):
    return round(cv.absdiff(a, b).mean(), 3)


print("ROI | local erase A / final | style (plain / fitted) | export vs preview")
for scene, times in [("field", [22, 42, 108]), ("pier", [27, 40, 117])]:
    base = p if scene == "field" else d
    plate = cv.VideoCapture(str(base / ("under.mp4" if scene == "field" else "blank.mp4")))
    cap = cv.VideoCapture(str(base / (scene + ".mp4")))
    out = cv.VideoCapture(str(p / (tag + "-" + scene + "-changed.mp4")))
    data = get(p / (tag + "-" + scene + "-changed.fw"))
    rows = []
    for t in times:
        raw, clean, encoded = map(lambda c: read(c, t), (cap, plate, out))

        def im(mode, name=tag):
            path = p / f"{name}-{scene}-{mode}-{t}.png"
            return cv.imread(str(path))

        erased, new, fitted, plain = map(im, ("clean", "changed", "fitted", "plain"))
        early = im("clean", "expA") if (p / f"expA-{scene}-clean-{t}.png").exists() else None
        h, w = raw.shape[:2]
        edits = np.zeros((h, w), "uint8")
        for item in data["clips"][1:]:
            if not item["start"] <= t < item["start"] + item["len"]:
                continue
            if "plane" in item:
                hit = next((v for v in item["plane"]["frames"] if v["f"] == t), None)
                if not hit:
                    continue
                q = np.int32(np.rint(np.array(hit["q"]) * [w, h]))
                cv.fillConvexPoly(edits, q, 1)
            else:
                box = item["rect"]
                if "typeTrack" in item:
                    box = item["typeTrack"][t - item["start"]]["rect"]
                x, y, a, b = np.rint(np.array(box) * [w, h, w, h]).astype(int)
                edits[y : y + b, x : x + a] = 1
        if scene == "field":
            rois = []
            for j, g in enumerate(truth):
                if not g["start"] <= t < g["end"]:
                    continue
                x, y, a, b = np.int32(np.rint(g["rect"]))
                x += g["velocity"] * (t - g["start"])
                margin = round(max(10, b * 0.21))
                rois.append((g["text"], np.s_[y - margin : y + b + margin, x - margin : x + a + margin]))
        else:
            x, y, a, b = cv.boundingRect(q)
            rois = [("TIDE LAB", np.s_[max(0, y - 6) : y + b + 6, max(0, x - 6) : x + a + 6])]
        for label, r in rois:
            print(
                t,
                label,
                grade(clean[r], early[r]) if early is not None else "-",
                grade(clean[r], erased[r]),
                grade(raw[r], plain[r]),
                grade(raw[r], fitted[r]),
                grade(encoded[r], new[r]),
            )
            if t == 42 and "1,290" not in label:
                continue
            row = np.hstack([z[r] for z in [raw, erased, encoded]])
            if row.shape[1] > 1584:
                row = cv.resize(row, (1584, round(row.shape[0] * 1584 / row.shape[1])))
            rows.append(
                cv.copyMakeBorder(row, 3, 3, 0, 1584 - row.shape[1], cv.BORDER_CONSTANT, value=(25, 25, 25))
            )
        outside = cv.dilate(edits, np.ones((5, 5), "uint8")) == 0
        print("outside >6", np.sum(np.max(cv.absdiff(erased, raw), 2)[outside] > 6))
    cv.imwrite(str(p / (tag + "-" + scene + "-edit.png")), np.vstack(rows))
