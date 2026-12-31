"""Camera and object removal stress clip. The renderer never receives the
clean frames, camera trajectory, light field or shadow. Geometry-only matte
fixture isolates the cost of reconstruction from segmentation accuracy.
Run from the source tree on a development machine."""

from pathlib import Path
import numpy as np
import cv2 as cv, sys, subprocess as sp, json, time

root = Path(".ai-work/deep/lift")
root.mkdir(parents=True, exist_ok=True)
W, H, N = 960, 540, 108
y, x = np.mgrid[:H, :W].astype("float32")


def texture():
    noise = np.random.default_rng(17)
    im = np.zeros((720, 1280), np.float32)
    for g, a in [(2, 23), (5, 10), (10, 9), (27, 6), (43, 6), (112, 8), (320, 6), (880, 12)]:
        im += a * cv.resize(
            noise.standard_normal((g, g * 2), dtype="float32"), (1280, 720), interpolation=cv.INTER_CUBIC
        )
    base = np.clip(im[:, :, None] + [126.0, 146.0, 155.0], 0, 255).astype(np.uint8)
    # Irregular tesserae and a fine border make a copied or blurred fill obvious.
    for j in range(0, 720, 55):
        for i in range(-100 + (j // 55 % 2) * 57, 1280, 112):
            cv.rectangle(base, (i, j), (i + 112, j + 55), (64, 81, 91), 3, cv.LINE_AA)
            cv.line(base, (i + 3, j + 3), (i + 108, j + 3), (176, 190, 206), 1, cv.LINE_AA)
            cv.line(base, (i + 3, j + 3), (i + 3, j + 50), (164, 180, 195), 1, cv.LINE_AA)
            if noise.random() < 0.52:
                cv.circle(base, (i + 55, j + 28), 8, (90, 90, 89), 1, cv.LINE_AA)
                cv.circle(base, (i + 55, j + 28), 4, (54, 73, 79), -1, cv.LINE_AA)
            else:
                for n in range(5):
                    center = (i + int(noise.integers(12, 96)), j + int(noise.integers(6, 44)))
                    cv.circle(base, center, int(noise.integers(1, 3)), (127, 132, 144), -1, cv.LINE_AA)
    for j in (132, 551):
        cv.line(base, (0, j), (1279, j), (60, 78, 70), 24)
        for k in range(0, 1280, 15):
            cv.line(base, (k, j + 7), (k + 8, j - 7), (177, 183, 157), 2, cv.LINE_AA)
    for r in [134, 121, 118, 33]:
        cv.circle(base, (663, 344), r, (52, 81, 83), 3, cv.LINE_AA)
    cv.putText(base, "R   3  1", (585, 360), cv.FONT_HERSHEY_DUPLEX, 1.1, (36, 52, 55), 3, cv.LINE_AA)
    return base


def scene(bg, t, variant):
    k = t / (N - 1)
    a = 2 * np.pi * k
    dst = np.float32([[0, 0], [959, 0], [959, 539], [0, 539]])
    d = np.float32([[21, 22], [-16, -5], [27, 4], [-12, -6]])
    q = dst + [119 + 89 * k + 47 * np.sin(a * 0.7), 90 + 21 * np.cos(a)] + d * np.sin(a * 0.82)
    matrix = cv.getPerspectiveTransform(q.astype("float32"), dst)
    lit = 0.94 + 0.10 * np.sin(5.8 * k) + 0.075 * np.sin(8 * k + x / 364) + 0.06 * y / H
    frame = cv.warpPerspective(bg, matrix, (W, H), flags=cv.INTER_CUBIC).astype("float32") * lit[:, :, None]
    cx = 477 + 12 * np.sin(a) if variant == "fixed" else 146 + 648 * k
    cy = 267 + 57 * np.sin(a * 1.21) if variant != "fixed" else 258
    theta = 0.8 * np.sin(a)
    sx = x - cx
    sy = y - cy
    u = sx * np.cos(theta) - sy * np.sin(theta)
    v = sx * np.sin(theta) + sy * np.cos(theta)
    r = np.hypot(u, v)
    d = np.minimum(r - 75, np.maximum(np.abs(u) - 10, np.abs(v) - 112))
    d = np.maximum(d, 19 - np.hypot(u, v + 43))
    alpha = np.clip(0.5 - d, 0, 1)
    if t < 3:
        alpha *= 0
    raw = np.clip(
        0.24
        + np.sin(0.02 * u - 0.04 * v) * 0.18
        + np.maximum(0.0, 1 - r / 75) * 0.76
        + 0.1 * np.cos(0.042 * x),
        0,
        1,
    )
    obj = np.stack([44 + 63 * raw, 38 + 123 * raw, 106 + 149 * raw], axis=2)
    obj[(r > 62) & (r < 68)] = [62, 175, 227]
    obj[(r > 38) & (r < 41)] = [20, 46, 93]
    obj[(r < 32) & (v >= 3)] = [50, 158, 227]
    shadow = cv.warpAffine(
        np.float32(alpha), np.float32([[1, 0, 27 + 16 * np.cos(a)], [0, 1, 42 - 9 * np.sin(a)]]), (W, H)
    )
    shadow = cv.GaussianBlur(shadow, (0, 0), 9) * 0.37
    cover = (np.abs((926 - 911 * k) - x + 0.16 * (y - 270)) < 16) & (variant != "fixed")
    fg = np.zeros_like(frame) + [131, 66, 31]
    fg += (0.6 + 0.4 * np.sin(x * 0.4 - y * 0.066))[:, :, None] * 42
    clean = np.where(cover[:, :, None], fg, frame)
    shadow[cover] = 0
    alpha[cover] = 0
    view = clean * (1 - shadow[:, :, None]) * (1 - alpha[:, :, None]) + obj * alpha[:, :, None]
    cast = lambda a: np.uint8(np.clip(a + 0.5, 0, 255))
    return cast(view), cast(clean), cast(alpha * 255), cast(shadow * 255), cover, matrix


def runs(mask):
    rows = []
    for j, line in enumerate(mask):
        edges = np.flatnonzero(np.diff(np.r_[False, line > 127, False])).tolist()
        rows += [[j, a, b] for a, b in zip(edges[::2], edges[1::2])]
    return rows


def make(fw, ff, name):
    bg = texture()
    folder = root / (name + "-truth")
    folder.mkdir(exist_ok=True)
    clip = root / (name + ".mp4")
    proc = sp.Popen(
        [
            ff,
            "-v",
            "error",
            "-y",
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
            "15",
            str(clip),
        ],
        stdin=sp.PIPE,
    )
    keys = []
    shapes = []
    frames = []
    warps = []
    for t in range(N):
        im, clean, alpha, shadow, cover, m = scene(bg, t, name)
        proc.stdin.write(im.tobytes())
        cv.imwrite(str(folder / f"{t:03}.png"), clean)
        cv.imwrite(str(folder / f"m{t:03}.png"), np.dstack([alpha, shadow, cover.astype("uint8") * 255]))
        warps.append(m.tolist())
        if np.max(alpha) < 128:
            continue
        l, b, w, h = cv.boundingRect(alpha)
        rect = [l / W, b / H, w / W, h / H]
        matte = {"w": w, "h": h, "runs": runs(alpha[b : b + h, l : l + w])}
        keys.append(t)
        shapes.append(dict(id=t, f=t, rect=rect, matte=matte))
        frames.append(
            dict(
                f=t,
                key=t,
                rect=rect,
                center=[(l + w * 0.5) / W, (b + h * 0.5) / H],
                angle=0.0,
                scale=1.0,
                score=1.0,
                support=0,
            )
        )
    proc.stdin.close()
    assert proc.wait() == 0
    (folder / "pose.json").write_text(json.dumps(warps))
    base = root / (name + "Base.fw")
    doc = json.loads(sp.check_output([fw, "new", base, str(W), str(H), "24", clip, "--overwrite"]))
    op = {
        "id": doc["clips"][0]["id"],
        "op": "cutout",
        "t": 3,
        "rect": shapes[0]["rect"],
        "matte": shapes[0]["matte"],
        "mask": "subject",
    }
    file = root / (name + "Seed.fw")
    sp.run([fw, "edit", base, "-", file, "--overwrite"], input=json.dumps(op).encode(), check=True)
    doc = json.loads(file.read_text("utf8"))
    doc["clips"][-1]["rig"] = dict(keys=keys, frames=frames, shapes=shapes)
    file.write_text(json.dumps(doc), encoding="utf8")


def evaluate(name, tag):
    folder = root / (name + "-truth")
    key = name + tag
    doc = json.loads((root / (key + "-stats.json")).read_text("utf8"))
    stats = doc["scenes"][0]
    warps = np.float64(json.loads((folder / "pose.json").read_text()))
    pose = stats["frames"]
    ref = pose[(len(pose) - 1) // 2]["f"]
    test = cv.VideoCapture(str(root / (key + ".mp4")))
    src = cv.VideoCapture(str(root / (name + ".mp4")))
    rows = []
    examples = []
    for t in range(N):
        im = src.read()[1]
        done = test.read()[1]
        if t < 3:
            continue
        m = cv.imread(str(folder / f"m{t:03}.png"))
        clean = cv.imread(str(folder / f"{t:03}.png"))
        msk = m[:, :, 0] > 127
        sh = (m[:, :, 1] > 18) & ~msk
        guard = m[:, :, 2] > 0
        outside = ~(msk | sh | guard)
        edge = cv.dilate(msk.astype("uint8"), np.ones((15, 15), np.uint8)).astype(bool) & ~msk
        base = im.astype(float) - clean
        residual = done.astype(float) - clean
        delta = np.abs(done.astype(float) - im)
        avg = lambda ar, mask: round(float(np.abs(ar[mask]).mean()), 3) if np.any(mask) else None
        row = {
            "t": t,
            "input": avg(base, msk),
            "hole": avg(residual, msk),
            "inputShadow": avg(base, sh),
            "shadow": avg(residual, sh),
            "edge": avg(residual, edge),
            "guard": avg(delta, guard),
            "out": avg(delta, outside),
        }
        poseT = next((a for a in pose if a["f"] == t), None)
        if poseT is not None and poseT["quality"] > 0:
            pts = np.float64([[[u, v] for u in range(190, 840, 80) for v in range(100, 480, 60)]])
            S = np.diag([W, H, 1.0])
            model = S @ np.array(poseT["m"]) @ np.linalg.inv(S)
            dist = cv.perspectiveTransform(pts, model) - cv.perspectiveTransform(
                pts, warps[t] @ np.linalg.inv(warps[ref])
            )
            row["reprojection"] = round(float(np.linalg.norm(dist, axis=2).mean()), 4)
        if t > 3:
            transform = warps[t] @ np.linalg.inv(warps[t - 1])
            overlap = msk & (cv.warpPerspective(prevMask.astype("uint8"), transform, (W, H)) > 0)
            row["flicker"] = avg(residual - cv.warpPerspective(prev, transform, (W, H)), overlap)
        prev = residual
        prevMask = msk
        rows.append(row)
        if t in [17, 51, 85]:
            yy, xx = np.where(msk)
            j = int(np.clip(yy.mean() - 152, 0, H - 304))
            i = int(np.clip(xx.mean() - 175, 0, W - 350))
            examples.append(np.hstack([a[j : j + 304, i : i + 350] for a in (im, done, clean)]))
    test.release()
    src.release()
    cv.imwrite(str(root / (key + "-inspect.png")), np.vstack(examples))
    scores = {}
    for k in rows[-1]:
        if k == "t":
            continue
        v = [r[k] for r in rows if r.get(k) != None]
        if v:
            scores[k] = [round(float(np.mean(v)), 3), round(float(np.percentile(v, 95)), 3)]
    (root / (key + "-eval.json")).write_text(json.dumps(dict(scores=scores, frames=rows)))
    print(key, scores, flush=True)


if __name__ == "__main__":
    if sys.argv[1] == "make":
        for name in ("dolly", "fixed"):
            make(sys.argv[2], sys.argv[3], name)
    else:
        for tag in sys.argv[1:]:
            for name in ("dolly", "fixed"):
                if (root / (name + tag + ".mp4")).exists():
                    evaluate(name, tag)
