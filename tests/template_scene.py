"""Independent artwork. Only source.mp4 is handed to Frameweft, never truth.json."""

import json, subprocess as sp
from pathlib import Path
import cv2 as cv
import numpy as np
from PIL import Image, ImageFont, ImageDraw

p = Path(".ai-work/deep/matrix")
p.mkdir(parents=True, exist_ok=True)
ff = Path(".ai-work/studio/target/release/bin/ffmpeg.exe")
W, H, N = 1280, 720, 228


def encoder(name, w, h):
    return sp.Popen(
        [
            str(ff),
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-s",
            f"{w}x{h}",
            "-r",
            "24",
            "-i",
            "-",
            "-an",
            "-c:v",
            "libx264",
            "-crf",
            "17",
            "-g",
            "96",
            "-pix_fmt",
            "yuv420p",
            str(p / name),
        ],
        stdin=sp.PIPE,
    )


def frames(name, n, w=W, h=H):
    cap = cv.VideoCapture(str(p.parent / "vos" / name))
    vs = []
    for i in range(n):
        ok, f = cap.read()
        if not ok:
            break
        vs.append(cv.cvtColor(cv.resize(f, (w, h), interpolation=cv.INTER_AREA), cv.COLOR_BGR2RGB))
    assert len(vs) >= n
    return vs


sea = frames("../../motion/camera.mp4", 100)
wing = frames("wing.mp4", 95)
nectar = frames("nectar.mp4", 88)


def logo(alt=False):
    im = Image.new("RGBA", (288, 288))
    d = ImageDraw.Draw(im)
    if not alt:
        d.polygon([(144, 8), (278, 143), (144, 279), (9, 143)], fill=(255, 180, 40))
        d.ellipse((79, 78, 210, 209), fill=(0, 0, 0, 0))
        d.ellipse((116, 115, 173, 172), fill=(255, 180, 40))
    else:
        for x in [0, 90, 180]:
            d.rounded_rectangle(
                (x + 18, 100 - 0.46 * x, x + 91, 267 - 0.46 * x), radius=36, fill=(86, 252, 221)
            )
    return im


logo(True).save(p / "emblem.png")
Image.fromarray(wing[60]).save(p / "still.png")
Image.fromarray(sea[28]).save(p / "dive.png")
for name, clip, short in [("portrait.mp4", nectar, 46), ("flight.mp4", wing, 74)]:
    e = encoder(name, 360, 640) if short == 46 else encoder(name, 640, 360)
    for base in clip[:short]:
        z = cv.resize(base[:, 440:845], (360, 640)) if short == 46 else cv.resize(base, (640, 360))
        e.stdin.write(z.tobytes())
    e.stdin.close()
    assert e.wait() == 0


def text(im, txt, x, y, size, a=1.0, color="white", font="msyhbd.ttc"):
    f = ImageFont.truetype("C:/Windows/Fonts/" + font, size)
    b = Image.new("RGBA", im.size)
    d = ImageDraw.Draw(b)
    d.text((x + 3, y + 4), txt, font=f, fill=(0, 0, 0, int(165 * a)), anchor="lm")
    d.text(
        (x, y),
        txt,
        font=f,
        fill=(*color, int(255 * a)) if isinstance(color, tuple) else (255, 255, 255, int(255 * a)),
        anchor="lm",
    )
    im.paste(b, mask=b)
    return d.textbbox((x, y), txt, font=f, anchor="lm")


def norm(box):
    x, y, r, b = box
    return [x / W, y / H, (r - x) / W, (b - y) / H]


e = encoder("source.mp4", W, H)
truth = []
for t in range(N):
    shot = 0 if t < 80 else 1 if t < 150 else 2
    u = t - [0, 80, 150][shot]
    base = sea[t] if shot == 0 else nectar[u] if shot == 1 else wing[u + 6]
    if 144 <= t < 156:
        base = cv.addWeighted(nectar[t - 80], 1 - (t - 143) / 13, wing[t - 144], (t - 143) / 13, 0)
    if t in [41, 42]:
        base = cv.convertScaleAbs(base, alpha=0.26, beta=174)
    b = Image.fromarray(base)
    meta = dict(shot=shot, words=[])
    if shot != 1:
        x, y = (59, 56) if shot == 0 else (618, 477)
        a = min(1.0, max(0, u - 4) / 9, (76 - u) / 8)
        bx = x + 98 - int(47 * (1 - a))
        s = round(60 * (0.82 + 0.18 * a))
        if a > 0:
            meta["words"].append(["自然笔记", norm(text(b, "自然笔记", bx, y + 40, s, a)), a])
        if 11 <= u < 69:
            val = "OPEN WATER" if shot == 0 else "LATE SUMMER"
            meta["words"].append(
                [val, norm(text(b, val, x + 100, y + 104, 32, 1, (255, 208, 120), "arialbd.ttf")), 1]
            )
        mark = logo().resize((74, 74), Image.Resampling.LANCZOS)
        b.paste(mark, (x, y), mark)
        meta["mark"] = norm([x, y, x + 74, y + 74])
        if 15 <= u < 67:
            k = min(1, (u - 15) / 14)
            w = int(round(304 + 56 * k))
            h = round(w * 9 / 16)
            l = round(900 - 50 * k) if shot == 0 else 62
            v = round(368 + 48 * k) if shot == 0 else round(54 + 27 * k)
            im = Image.fromarray((wing if shot == 0 else sea)[u]).resize((w, h))
            ImageDraw.Draw(b).rectangle((l - 5, v - 5, l + w + 4, v + h + 4), fill="white")
            b.paste(im, (l, v))
            meta["inset"] = norm((l, v, l + w, v + h))
    elif 5 <= u < 59:
        for x in (66, 982):
            meta["words"].append(
                ["FIELD", norm(text(b, "FIELD", x, 613, 46, 1.0, "white", "arialbd.ttf")), 1]
            )
    truth.append(meta)
    e.stdin.write(b.tobytes())
    if t in [32, 110, 193]:
        b.save(p / f"in-{t}.png")
e.stdin.close()
assert e.wait() == 0
(p / "truth.json").write_text(json.dumps(truth, ensure_ascii=False), encoding="utf8")
