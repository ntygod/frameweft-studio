"""Compare against withheld camera plates, optionally including development baselines."""

from pathlib import Path
import json
import cv2 as cv
import numpy as np

p = Path(".ai-work/deep/matrix")
ref = cv.VideoCapture(".ai-work/motion/camera.mp4")
for f in [18, 32, 58]:
    ref.set(1, f)
    truth = cv.resize(ref.read()[1], (1280, 720), interpolation=cv.INTER_AREA)
    for kind in ["float", "style"]:
        if not (p / f"{kind}-{f}.png").is_file():
            continue
        test = cv.imread(str(p / f"{kind}-{f}.png"))
        diff = abs(truth.astype(float) - test)
        y, x = np.array(json.loads((p / "truth.json").read_text(encoding="utf8"))[f]["inset"][:2])[::-1] * [
            720,
            1280,
        ]
        y, x = int(y), int(x)
        corner = np.s_[y - 10 : y + 69, x - 20 : x + 71]
        line = np.s_[y - 5 : y + 40, x - 10 : x - 5]
        horiz = np.s_[y - 10 : y - 5, x - 10 : x + 40]
        print(
            f,
            kind,
            np.round(
                [
                    diff[corner].mean(),
                    diff[y - 9 : y + 214, x - 10 : x + 370].mean(),
                    np.abs(np.diff(test.astype(float), axis=1)[line].mean(0)).max(),
                    np.abs(np.diff(test.astype(float), axis=0)[horiz].mean(1)).max(),
                ],
                3,
            ),
        )
for a, b, t in [("s0", "group", 193), ("unrim", "style", 32)]:
    dif = cv.absdiff(*[cv.imread(str(p / f"{s}-{t}.png")) for s in [a, b]])
    print(a, b, np.count_nonzero(dif.max(2)), cv.boundingRect(dif.max(2)))

src = cv.VideoCapture(str(p / "coast.mp4"))
data = json.loads((p / "shore-edit.fw").read_text(encoding="utf8"))
marks = [c for c in data["clips"] if c["param"] == "mark_02"]
icon = cv.imread(str(p / "emblem.png"), -1)[:, :, 3]
for f in [10, 25, 49, 95, 131, 157]:
    k = f // 82
    cap = cv.VideoCapture(str([p.parent / "vos/wing.mp4", p.parents[1] / "motion/camera.mp4"][k]))
    cap.set(1, f % 82)
    target = cv.resize(cap.read()[1], (1280, 720), interpolation=cv.INTER_AREA)
    src.set(1, f)
    raw = src.read()[1]
    c = marks[k]
    x, y, w, h = np.rint(np.array(c["rect"]) * [1280, 720, 1280, 720]).astype(int)
    crop = np.s_[y : y + h, x : x + w]
    vis = np.zeros((h, w), np.uint8)
    z = min(w, h)
    l = (w - z) // 2
    u = (h - z) // 2
    vis[u : u + z, l : l + z] = cv.resize(icon, (z, z), interpolation=cv.INTER_AREA)
    valid = cv.dilate(vis, np.ones((9, 9), np.uint8)) < 4
    gt = target[crop]

    def err(t):
        return np.abs(gt.astype(float) - t[crop])[valid].mean()

    kinds = ["beforeAlpha", "alpha", "hybrid"]
    print(
        f,
        "source",
        round(err(raw), 2),
        {
            s: round(err(cv.imread(str(p / f"{s}-{f}.png"))), 2)
            for s in kinds
            if (p / f"{s}-{f}.png").is_file()
        },
    )
