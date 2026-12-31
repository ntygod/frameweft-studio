"""Apply an explicit correction on one real camera frame, without supplying motion."""

import cv2 as cv
import numpy as np
import subprocess as sp, sys, json
from pathlib import Path

root = Path(".ai-work/deep/vos")
exe, src, tag = sys.argv[1:4]
origin = root / f"wing{src}.fw"
cut = json.loads(origin.read_text(encoding="utf8"))["clips"][-1]["id"]
t = 84


def call(*args):
    return json.loads(sp.check_output([str(s) for s in (exe, *args)]))


a = call("mask-at", origin, cut, t)
m = a["matte"]


def runs(mask):
    for y, row in enumerate(mask):
        ix = np.nonzero(np.diff(np.r_[False, row > 0, False]))[0].tolist()
        for l, r in zip(ix[::2], ix[1::2]):
            yield [y, l, r]


raw = np.zeros((m["h"], m["w"]), np.uint8)
for y, l, r in m["runs"]:
    raw[y, l:r] = 1
rect = a["rect"]
xy = np.array([1920, 1080])


def trace(lines):
    coords = np.round(((np.float32(lines) / xy - rect[:2]) / rect[2:]) * [m["w"], m["h"]]).astype("int32")
    p = np.zeros_like(raw)
    cv.polylines(p, [coords], False, 1, 2)
    return p


keep = trace(
    [
        [795, 429],
        [799, 426],
        [803, 424],
        [810, 425],
        [821, 431],
        [836, 440],
        [851, 449],
        [872, 465],
        [885, 475],
    ]
)
drop = trace([[827, 503], [832, 507], [838, 510]])
a["op"] = "anchor"
a["t"] = t
a["id"] = cut
a["paint"] = [r + [1] for r in runs(keep)] + [r + [0] for r in runs(drop)]
m["runs"] = list(runs((raw | keep) & (1 - drop)))
key = root / f"paint{tag}.fw"
file = root / f"paint{tag}.json"
file.write_text(json.dumps(a), encoding="utf8")
call("edit", origin, file, key)
out = root / f"wing{tag}.fw"
local = "--between" in sys.argv
result = call("follow", key, cut, t - 1, out, "--video", *(["--between"] if local else []))
data = call("motion", out, cut)
print(result["analysis"])
before = json.loads(origin.read_text(encoding="utf8"))["clips"][-1]["rig"]["frames"]
after = json.loads(out.read_text(encoding="utf8"))["clips"][-1]["rig"]["frames"]
if local:
    assert [r for r in before if r["f"] > t] == [r for r in after if r["f"] > t]
print(
    "guided",
    [
        (h["t"], h["matte"]["guided"])
        for h in data["frames"]
        if h.get("matte") and h["matte"]["guided"] and abs(h["t"] - t) < 13
    ],
)
(root / f"paint{tag}-stats.json").write_text(json.dumps(data))
folder = root / f"wing{tag}"
call("sequence", out, cut, folder)
v = cv.VideoCapture(str(root / "wing.mp4"))
out = []
for i in [78, 81, 82, 83, 84, 85, 86, 87, 88, 94]:
    v.set(1, i)
    roi = np.s_[390:527, 746:936]
    frame = v.read()[1][roi]
    row = [frame]
    for r in [src, tag]:
        im = cv.imread(str(root / f"wing{r}" / f"{i:06}.png"), -1)[roi]
        row.append(np.uint8(im[:, :, :3] * (im[:, :, 3:4] / 255.0) + (255.0 - im[:, :, 3:4])))
    out.append(np.hstack(row))
cv.imwrite(str(root / f"paint{tag}-check.png"), np.vstack(out))
