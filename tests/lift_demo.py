"""Exercise Frameweft CLI on real segmented camera footage and generated truth.
All visible edits come from fw.exe. This script crops, labels and scores them.
"""

import sys, json, subprocess as sp, time
from pathlib import Path
import numpy as np
import cv2 as cv
from PIL import Image, ImageDraw, ImageFont

root = Path(".ai-work/deep/lift")
fw, ff, tag = sys.argv[1:4]


def read(name):
    return json.loads((root / (name + ".fw")).read_text("utf8"))


def op(name, cmd, out):
    sp.run(
        [fw, "edit", root / (name + ".fw"), "-", root / (out + ".fw"), "--overwrite"],
        input=json.dumps(cmd).encode(),
        stdout=sp.DEVNULL,
        check=True,
    )


def frame(name, t, suffix="", original=False):
    target = root / (name + "-" + str(t) + suffix + ".png")
    sp.run(
        [fw, "preview", root / (name + ".fw"), str(t), target]
        + (["original"] if original else [])
        + ["--overwrite"],
        check=True,
        stdout=sp.DEVNULL,
    )
    return cv.imread(str(target))


def export(name):
    now = time.perf_counter()
    with open(root / (name + "-export.log"), "w") as fp:
        sp.run(
            [fw, "export", root / (name + ".fw"), root / (name + ".mp4"), "13", "--overwrite"],
            stdout=fp,
            stderr=fp,
            check=True,
        )
    return round(time.perf_counter() - now, 3)


def video(path):
    c = cv.VideoCapture(str(path))
    assert c.isOpened()
    return c


def metrics():
    out = {}
    for name, db in [("fish", -156), ("dolly", -147)]:
        src = name + tag
        doc = read(src)
        base, c = doc["clips"][:2]
        move = name + "Move" + tag
        t = 59
        key = lambda t, dx: {"op": "set", "t": t, "id": c["id"], "key": True, "values": {"x": c["x"] + dx}}
        cfg = {"op": "liftOptions", "id": c["id"], "mode": "lift", "strength": 0.9, "shift": [0, 3]}
        op(src, [cfg, key(0, db + 21), key(59, db), key(c["len"] - 1, db + 30)], move)
        stats = {}
        if name == "fish":
            stats["removeSeconds"] = export(src)
        stats["liftSeconds"] = export(move)
        still = frame(move, t)
        v = video(root / (move + ".mp4"))
        v.set(1, t)
        stats["previewVsEncode"] = round(float(np.abs(still.astype(float) - v.read()[1]).mean()), 3)
        v.release()
        op(move, [dict(cfg, strength=0)], name + "NoShadow" + tag)
        no = frame(name + "NoShadow" + tag, t)
        diff = no.astype("int") - still.astype("int")
        idx = (diff.min(axis=2) > 3) & (no.min(axis=2) > 32)
        stats["darkened"] = int(idx.sum())
        stats["brightened"] = int((diff.min(axis=2) < 0).sum())
        stats["channelRatioSpread"] = round(float(np.ptp(still[idx] / no[idx], axis=1).mean()), 5)
        assert stats["darkened"] > 40 and stats["brightened"] == 0
        stats["sameChart"] = read(move)["clips"][1]["lift"]["book"] == c["lift"]["book"]
        out[name] = stats
        print(name, stats, flush=True)
    name = "fish" + tag
    base, c = read(name)["clips"][:2]
    props = {"op": "liftOptions", "id": c["id"]}
    short = "fishSplit" + tag
    op(
        name,
        [
            dict(props, first=30, end=91),
            {"op": "split", "id": base["id"], "t": 72},
            {"op": "split", "id": c["id"], "t": 72},
        ],
        short,
    )
    for t in (29, 70, 80, 91):
        diff = np.abs(
            frame(name, t, "-check", not (30 <= t < 91)).astype("int") - frame(short, t).astype("int")
        )
        out["split" + str(t)] = int(diff.max())
        assert not diff.any()
    y, x = np.mgrid[:400, :300]
    pattern = np.uint8(
        np.stack(
            [205 - 52 * np.sin(x / 26), 130 + 25 * np.cos(y / 47), 2 + 200 * ((x // 41 + y // 45) % 2)],
            axis=2,
        )
    )
    texture = root / "pattern.png"
    cv.imwrite(str(texture), pattern)
    tile = "fishTexture" + tag
    op(name, [{"op": "import", "path": str(texture.resolve()), "append": False}], tile + "Source")
    asset = read(tile + "Source")["assets"][-1]["id"]
    op(tile + "Source", [dict(props, mode="replace", replace=asset)], tile)
    frame(tile, 59)
    (root / ("metrics-" + tag + ".json")).write_text(json.dumps(out, indent=2))


def protected():
    from lift_scene import runs, N, W, H

    name = "dolly"
    doc = read("dollySeed")
    base, c = doc["clips"][:2]
    front = dict(c, id="foreground", track=c["track"] + 1, hidden=True)
    keys = []
    shapes = []
    frames = []
    for t in range(N):
        clip = cv.imread(str(root / "dolly-truth" / f"m{t:03}.png"))[:, :, 2]
        x, y, w, h = cv.boundingRect(clip)
        rect = [x / W, y / H, w / W, h / H]
        keys.append(t)
        shapes.append(
            dict(id=t, f=t, rect=rect, matte={"w": w, "h": h, "runs": runs(clip[y : y + h, x : x + w])})
        )
        frames.append(
            dict(
                f=t,
                key=t,
                rect=rect,
                center=[(x + w * 0.5) / W, (y + h * 0.5) / H],
                angle=0.0,
                scale=1.0,
                score=1.0,
                support=0,
            )
        )
    front["rig"] = dict(keys=keys, frames=frames, shapes=shapes)
    doc["clips"].append(front)
    src = root / ("guardSeed" + tag + ".fw")
    src.write_text(json.dumps(doc))
    final = "guard" + tag
    opts = {"guard": front["id"], "shade": 100, "strength": 0.9, "expand": 3, "first": 3, "end": 108}
    record = sp.check_output(
        [fw, "lift", src, c["id"], "-", root / (final + ".fw"), "--overwrite"],
        input=json.dumps(opts).encode(),
    )
    (root / (final + ".log")).write_bytes(record)
    op(final, [{"op": "set", "id": c["id"], "values": {"x": c["x"] - 152}}], final + "Moved")
    op(final + "Moved", [{"op": "split", "id": front["id"], "t": 54}], final + "Split")
    for t in (51, 59, 63):
        im = frame(final + "Moved", t)
        ref = frame(final, t, "-base", True)
        assert np.array_equal(frame(final + "Split", t), im)
        cover = cv.imread(str(root / "dolly-truth" / f"m{t:03}.png"))[:, :, 2] > 0
        error = np.abs(im.astype("int") - ref.astype("int"))[cover]
        print("Protected", t, np.round(error.mean(), 4), error.max())
        assert error.max() == 0


def reel():
    # Exactly the same crop in the three columns. Do not retouch any pixels.
    bg = "#131819"
    mint = "#8EE5CE"
    white = "#F4F7F6"
    sub = "#B8C4C2"

    def font(n, b=False):
        return ImageFont.truetype("C:/Windows/Fonts/" + ("msyhbd.ttc" if b else "msyh.ttc"), n)

    def template(detail):
        sheet = Image.new("RGB", (1920, 754), bg)
        draw = ImageDraw.Draw(sheet)
        draw.text((22, 14), "Frameweft", font=font(25, True), fill=mint)
        draw.text((204, 16), "海底实拍   /   主体分层与投影", font=font(23), fill=sub)
        draw.text(
            (1893, 16),
            "局部回放   ·   0.5 倍速" if detail else "同步对照   ·   原速",
            anchor="ra",
            font=font(23),
            fill=sub,
        )
        for j, label in enumerate(["原片", "移除主体，重建海床", "向左移动主体和投影"]):
            draw.text((22 + j * 632, 59), label, font=font(32, True), fill=white if j == 0 else mint)
        draw.text(
            (22, 674),
            "底图优先用原片中露出的海床，缺少可靠取样的位置用本机模型补绘。投影只改变新位置的明暗。"
            if not detail
            else "同帧放大   ·   留意鱼鳍下的纹理、下颌边缘和投影随鱼身变化的速度。",
            font=font(22),
            fill=white,
        )
        draw.text(
            (22, 710),
            "影像来源    NOAA Okeanos Explorer    /    EX1402 Dive 11    /    CC0 1.0           同尺度裁切    ·    无声",
            font=font(19),
            fill=sub,
        )
        return cv.cvtColor(np.asarray(sheet), cv.COLOR_RGB2BGR)

    file = root / ("demo-" + tag + ".mp4")
    proc = sp.Popen(
        [
            ff,
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgr24",
            "-s",
            "1920x754",
            "-r",
            "24",
            "-i",
            "pipe:0",
            "-an",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libx264",
            "-crf",
            "15",
            "-preset",
            "medium",
            "-movflags",
            "+faststart",
            file,
        ],
        stdin=sp.PIPE,
    )
    for detail in (False, True):
        sheet = template(detail)
        inputs = [
            video(x)
            for x in [
                root.parent.parent / "motion" / "camera.mp4",
                root / ("fish" + tag + ".mp4"),
                root / ("fishMove" + tag + ".mp4"),
            ]
        ]
        for i in range(120):
            row = [c.read()[1] for c in inputs]
            if detail and not 37 <= i < 85:
                continue
            if detail:
                # Follow only the vertical coordinate. Both the original
                # and displaced subject stay inside every crop.
                y = 92 + round((i - 37) * 1.24)
                row = [
                    cv.resize(a[y : y + 396, 206:661], (620, 540), interpolation=cv.INTER_CUBIC) for a in row
                ]
            else:
                row = [a[:, 118:738] for a in row]
            for j, im in enumerate(row):
                u = 18 + j * 632
                sheet[116:656, u : u + 620] = im
            for _ in range(2 if detail else 1):
                proc.stdin.write(sheet.tobytes())
        for c in inputs:
            c.release()
    proc.stdin.close()
    assert proc.wait() == 0
    clip = video(file)
    for i in [0, 59, 118, 164]:
        clip.set(1, i)
        cv.imwrite(str(root / f"demo-{tag}-{i}.png"), clip.read()[1])
    clip.release()


def evidence():
    # Decoded camera frames and uncompressed CLI output only. Proxy metrics
    # measure the visible discontinuities, not ground-truth accuracy.
    names = ["fish" + tag, "fishMove" + tag]
    labels = ["原片", "首轮底图   F", "当前底图   " + tag, "移位与投影   " + tag]
    font = ImageFont.truetype("C:/Windows/Fonts/msyhbd.ttc", 22)
    sheet = Image.new("RGB", (1840, 1196), "#171C1E")
    draw = ImageDraw.Draw(sheet)
    for z, label in enumerate(labels):
        draw.text((14 + 456 * z, 9), label, font=font, fill="#BBEEDD")
    raw = video(root.parent.parent / "motion" / "camera.mp4")
    for i, t in enumerate([0, 59, 118]):
        raw.set(1, t)
        items = [
            raw.read()[1],
            cv.imread(str(root / f"fishF-{t}-clean.png")),
            cv.imread(str(root / f"fish{tag}-{t}-clean.png")),
            frame(names[1], t, "-proof"),
        ]
        x = [261, 202, 125][i]
        y = [0, 98, 166][i]
        for z, im in enumerate(items):
            sheet.paste(Image.fromarray(im[y : y + 372, x : x + 444, ::-1]), (14 + z * 456, 51 + 382 * i))
        draw.text(
            (23, 64 + 382 * i), str(t), font=font, fill="#FFFFFF", stroke_fill="#141417", stroke_width=2
        )
    raw.release()
    sheet.save(root / ("repair-" + tag + ".png"))
    halo = []
    scores = {}
    for k in ("H", tag):
        moved = cv.imread(str(root / f"fishMove{k}-59.png"))
        clean = cv.imread(str(root / f"fishNoShadow{k}-59.png"))
        signal = clean.mean(2) - moved.mean(2)
        lines = signal[:14, 420:510].mean(1)
        a = cv.imread(str(root.parent / "vos" / "fishQ" / "000059.png"), -1)[:, :, 3]
        row = []
        for x in range(330, 392):
            y = np.flatnonzero(a[:, x + 156] > 200)[-1]
            row.append(signal[y + 2 : y + 16, x])
        row = np.mean(row, axis=0)
        scores[k] = {
            "topStep": round(float(np.max(np.abs(np.diff(lines)))), 3),
            "underJawDarkening": np.round(row, 1).tolist(),
        }
        halo.append(
            np.vstack(
                [cv.resize(moved[0:70, 257:537], (840, 210)), cv.resize(moved[265:425, 257:537], (840, 480))]
            )
        )
    cv.imwrite(str(root / ("jaw-" + tag + ".png")), np.hstack(halo))
    (root / ("cast-" + tag + ".json")).write_text(json.dumps(scores, indent=2))
    print(scores)


if __name__ == "__main__":
    if sys.argv[4] == "reel":
        reel()
    if sys.argv[4] == "evidence":
        evidence()
    if sys.argv[4] == "guard":
        protected()
    if sys.argv[4] == "metrics":
        metrics()
