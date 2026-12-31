"""Independent alpha, occlusion and identity probe. No use of the editor rasterizer."""

import cv2 as cv
import numpy as np
import json, subprocess, sys
from pathlib import Path
from math import sin

root = Path(".ai-work/deep/vos")
W, H = 960, 540
N = 96


def alpha(t, x, y):
    # Wind-blown textile tassel on a cord: thin yarn, curved loose filaments
    # and a moving translucent veil alongside an opaque ferrule and handle.
    k = 3
    a = np.zeros((H * k, W * k), np.uint8)
    rng = np.random.default_rng(8)
    for i in range(105):
        s = rng.uniform(-1, 1)
        z = np.linspace(0, 1, 20)
        dx = (
            z * z * (43 * np.sin(0.159 * t + 1.1 * z + s / 5) - 3)
            + s * (13 + 63 * z)
            + rng.normal(0, 6) * z**2
        )
        dy = 125 * z + rng.uniform(-12, 13) * z - 9 * z**2 * s * s
        pts = np.stack([dx + x, dy + y + 15], axis=1) * k
        cv.polylines(a, [np.round(pts).astype(np.int32)], False, 255, int(rng.uniform(3, 15)), cv.LINE_AA)
    for s in [-1, 1]:
        for i in range(11):
            z = np.linspace(0, 1, 30)
            dx = (
                z * z * (40 * np.sin(0.159 * t + 1.1 * z + s / 5))
                + s * (13 + (69 + 2 * i) * z)
                + 4 * np.sin(7 * z + i) * z
            )
            dy = (134 - i * 3) * z + 6 * np.sin(z * 7 + i + t * 0.1) * z
            pts = np.stack([dx + x, dy + y + 11], axis=1) * k
            cv.polylines(a, [np.round(pts).astype(np.int32)], False, 255, 2 + i % 5, cv.LINE_AA)
    p = (int(k * x), int(k * y))
    cv.line(a, (p[0], p[1] - 84 * k), p, 255, 16 * k, cv.LINE_AA)
    cv.ellipse(a, p, (20 * k, 26 * k), 0, 0, 360, 255, -1, cv.LINE_AA)
    cv.circle(a, (p[0], p[1] - 87 * k), 22 * k, 255, -1, cv.LINE_AA)
    cv.circle(a, (p[0], p[1] - 87 * k), 8 * k, 0, -1, cv.LINE_AA)
    out = cv.resize(a, (W, H), interpolation=cv.INTER_AREA).astype(np.float32) / 255
    return cv.GaussianBlur(out, (7, 7), 0.78 + 0.40 * sin(0.21 * t))


yy, xx = np.mgrid[:H, :W].astype(np.float32)


def scene(t):
    x = 263 + 3.7 * t
    y = 244 + 23 * sin(t * 0.147)
    m = alpha(t, x, y)
    fg = np.dstack(
        [31 + 12 * np.sin((xx - x) / 11), 91 + 24 * np.cos((yy - y) / 18), 210 + 29 * np.cos((xx - x) / 19)]
    )
    fg[yy < y + 15] = [49, 69, 123]
    core = (
        np.sin((xx + 2 * t) * 0.084) * 11
        + np.cos(yy * 0.23 - xx * 0.075) * 5
        + 12 * np.sin((yy - xx + t) * 0.038)
    )
    bg = np.dstack([172 + core, 143 + core + 19 * np.cos(xx * 0.01), 76 + core + 32 * np.sin(yy * 0.03)])
    if t >= 88:
        bg = np.dstack([90 + core, 52 + core, 166 + core])
        m *= 0
    # A similarly coloured second object stays visible during full occlusion.
    other = alpha(t + 14, 785 - t * 1.15, 243 - 14 * sin(t * 0.1))
    bg = bg * (1 - other[:, :, None]) + (fg + [18, -3, -30]) * other[:, :, None]
    if 40 <= t <= 63:
        half = min(175, 22 * (min(t - 40, 63 - t)))
        m *= np.abs(xx - 451) > half
        bg[np.abs(xx - 451) <= half] = [92, 108, 134]
    return (
        np.uint8(np.clip(bg * (1 - m[:, :, None]) + fg * m[:, :, None], 0, 255)),
        np.uint8(m * 255 + 0.5),
        np.uint8(fg),
    )


def command(*args):
    s = subprocess.check_output([str(v) for v in args])
    return json.loads(s)


def make(ff, fw):
    folder = root / "alphaTruth"
    folder.mkdir(exist_ok=True)
    proc = subprocess.Popen(
        [
            ff,
            "-y",
            "-v",
            "error",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgr24",
            "-s",
            "960x540",
            "-r",
            "24",
            "-i",
            "pipe:0",
            "-an",
            "-pix_fmt",
            "yuv420p",
            "-crf",
            "14",
            str(root / "alpha.mp4"),
        ],
        stdin=subprocess.PIPE,
    )
    for t in range(N):
        im, a, f = scene(t)
        proc.stdin.write(im.tobytes())
        if t == 0:
            seed = a.copy()
        cv.imwrite(str(folder / f"{t:06}.png"), np.dstack([f, a]))
    proc.stdin.close()
    assert proc.wait() == 0
    p = command(fw, "new", root / "alphaBase.fw", W, H, 24, root / "alpha.mp4")
    runs = []
    for y, row in enumerate(seed):
        ix = np.nonzero(np.diff(np.r_[False, row >= 128, False]))[0].tolist()
        runs.extend([[y, l, r] for l, r in zip(ix[::2], ix[1::2])])
    op = {
        "op": "cutout",
        "t": 0,
        "id": p["clips"][0]["id"],
        "mask": "subject",
        "rect": [0, 0, 1, 1],
        "matte": {"w": W, "h": H, "runs": runs},
    }
    (root / "alphaCmd.json").write_text(json.dumps(op))
    print(command(fw, "edit", root / "alphaBase.fw", root / "alphaCmd.json", root / "alphaSeed.fw"))


def evaluate(tag):
    stats = []
    for t in range(N):
        read = lambda d: cv.imread(str(root / ("alpha" + d) / f"{t:06}.png"), -1).astype(np.float32) / 255.0
        truth = read("Truth")
        pred = read(tag)
        a = truth[:, :, 3]
        b = pred[:, :, 3]
        A = a >= 0.5
        B = b >= 0.5
        soft = (a > 0.02) & (a < 0.98)
        err = np.abs(a - b)
        area = a.sum()
        halo = []
        for bg in [[0, 0, 0], [1, 1, 1], [0.08, 0.88, 0.54]]:
            bg = np.asarray(bg, dtype=np.float32)
            delta = (truth[soft][:, :3] - bg) * a[soft, None] - (pred[soft][:, :3] - bg) * b[soft, None]
            halo.append(np.abs(delta).mean() * 255 if soft.any() else -1)
        solid = cv.morphologyEx(A.astype("uint8"), cv.MORPH_OPEN, np.ones((7, 7), "uint8"))
        wisps = A & (solid == 0)
        # Evaluate internal opacity separately from fringes and from
        # the hole in the handle. Account for sub-pixel motion of the prop.
        cx = int(263 + 3.7 * t)
        cy = int(244 + 23 * sin(0.147 * t))
        handle = (a > 0.997) & (yy < cy + 12)
        hole = ((xx - cx) ** 2 + (yy - cy + 87) ** 2 < 25) & (a == 0)
        core = cv.erode((a > 0.997).astype("uint8"), np.ones((5, 5), "uint8")) > 0

        def avg(x, m):
            return float(x[m].mean()) if m.any() else -1

        stats.append(
            dict(
                t=t,
                handle=avg(1 - b, handle),
                core=avg(1 - b, core),
                hole=avg(b, hole),
                area=float(area),
                mass=float(b.sum()),
                iou=float((A & B).sum() / max(1, (A | B).sum())),
                sad=float(err.sum() / max(1.0, area)),
                partial=float(err[soft].mean()) if soft.any() else -1,
                composite=list(map(float, halo)),
                fine=float(b[wisps].mean()) if wisps.any() else -1,
                distractor=float(np.maximum(b[:, 695:] - a[:, 695:], 0).sum()),
                behind=float(np.maximum(b[:, 635:] - a[:, 635:], 0).sum()),
            )
        )
    (root / ("alpha" + tag + ".json")).write_text(json.dumps(stats, indent=1))
    valid = [z for z in stats if z["t"] < 41 or 63 <= z["t"] < 88]
    print(
        tag,
        {
            k: np.round(np.mean([z[k] for z in valid], axis=0), 4).tolist()
            for k in ("iou", "sad", "partial", "fine", "core", "handle", "hole", "composite")
        },
        "max other",
        max(z["distractor"] for z in stats),
    )
    print(
        "expected vs predicted",
        [
            (z["t"], round(z["area"]), round(z["mass"]))
            for z in stats
            if 43 <= z["t"] <= 62 or z["t"] in (0, 25, 88)
        ],
    )


if __name__ == "__main__":
    if sys.argv[1] == "make":
        make(*sys.argv[2:])
    else:
        for tag in sys.argv[1:]:
            evaluate(tag)
