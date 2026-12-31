"""Unlabelled input for fw. Truth is a separate scoring file only.
Silent background from the NOAA excerpt already used in the motion test."""

import os
from pathlib import Path
from PIL import ImageFont, Image, ImageDraw, ImageFilter
import cv2 as cv, numpy as np, subprocess as sp, json

D = Path(".ai-work/deep/glyph")
D.mkdir(exist_ok=True, parents=True)
W, H, N = 1920, 1080, 164
# half-open frame interval, centre, font, letter spacing, colour, stroke, shadow, velocity
items = [
    ("潮汐图志", 0, 83, 387, 204, "msyhbd.ttc", 118, 9, "#F8DF97", 3, 1, 0),
    ("NORTH PACIFIC  /  07", 0, 83, 385, 320, "arialbd.ttf", 38, 4, "#EDE9DC", 0, 1, 0),
    ("観覧券  ¥1,280", 6, 39, 1580, 180, "YuGothB.ttc", 53, 1, "#FEFCF2", 2, 0, 0),
    ("観覧券  ¥1,290", 39, 83, 1580, 180, "YuGothB.ttc", 53, 1, "#FEFCF2", 2, 0, 0),
    ("沿着等深线，向北 12 km。", 3, 46, 960, 924, "msyh.ttc", 36, 0, "#FFFFFF", 2, 1, 0),
    ("Into the blue, 12 km north.", 3, 46, 960, 980, "arial.ttf", 34, 0, "#FFFFFF", 2, 1, 0),
    ("LIVE", 19, 25, 1710, 672, "arialbd.ttf", 68, 2, "#FFBB77", 0, 1, 0),
    ("海流  2.7 m/s", 48, 83, 960, 936, "msyhbd.ttc", 42, 0, "#FFFFFF", 2, 1, 0),
    ("潮汐图志", 83, 164, 421, 200, "msyhbd.ttc", 118, 9, "#F8DF97", 3, 1, 0),
    ("Field Notes", 88, 159, 321, 779, "georgiab.ttf", 65, 2, "#FFDE9C", 1, 1, 6),
    ("南へ  35 km", 89, 139, 960, 939, "YuGothB.ttc", 45, 0, "#FFFFFF", 2, 1, 0),
    ("TIDE", 94, 150, 234, 346, "arialbd.ttf", 45, 1, "#FFFFFF", 2, 0, 0),
    ("TIDE", 94, 150, 1612, 348, "arialbd.ttf", 45, 1, "#FFFFFF", 2, 0, 0),
    ("LIVE", 126, 131, 1710, 672, "arialbd.ttf", 68, 2, "#FFBB77", 0, 1, 0),
]


def raster(t, s, e, x, y, font, sz, k, col, rim, shadow, v):
    f = ImageFont.truetype("C:/Windows/Fonts/" + font, sz)
    w = int(sum(f.getlength(a) + k for a in t) + sz)
    h = sz * 2
    m = Image.new("L", (w, h))
    dr = ImageDraw.Draw(m)
    u = sz // 2
    for a in t:
        dr.text((u, 1.33 * sz), a, 255, font=f, anchor="ls")
        u += f.getlength(a) + k
    l, b, r, d = m.getbbox()
    edge = m.filter(ImageFilter.MaxFilter(rim * 2 + 1)) if rim else m
    a = Image.new("RGBA", (w, h))
    if shadow:
        a.paste(
            (0, 2, 6, 185),
            (round(sz * 0.056), round(sz * 0.075)),
            edge.filter(ImageFilter.GaussianBlur(max(1, sz * 0.032))),
        )
    if rim:
        a.paste((12, 21, 29, 255), (0, 0), edge)
    a.paste(col, (0, 0), m)
    return a, round(x - (l + r) / 2), round(y - (b + d) / 2), [x - (r - l) / 2, y - (d - b) / 2, r - l, d - b]


layers = [raster(*t) for t in items]
(D / "truth.json").write_text(
    json.dumps(
        [dict(text=i[0], start=i[1], end=i[2], rect=l[-1], velocity=i[-1]) for i, l in zip(items, layers)],
        ensure_ascii=False,
    ),
    "utf8",
)
cap = cv.VideoCapture(".ai-work/motion/camera.mp4")
enc = []
for name in ("field", "under"):
    enc.append(
        sp.Popen(
            [
                Path(os.environ.get("FRAMEWEFT_FFMPEG_DIR", "")) / "ffmpeg.exe",
                "-loglevel",
                "error",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
                "-s",
                "1920x1080",
                "-r",
                "30",
                "-i",
                "-",
                "-vcodec",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-crf",
                "18",
                "-preset",
                "veryfast",
                "-g",
                "150",
                "-y",
                str(D / (name + ".mp4")),
            ],
            stdin=sp.PIPE,
        )
    )
for t in range(N):
    if t == 83:
        cap.set(1, 15)
    ok, frame = cap.read()
    assert ok
    b = cv.resize(frame, (W, H))
    if t >= 83:
        b = cv.flip(b, 1)
        b = cv.convertScaleAbs(b, alpha=0.57, beta=22)
        b[:, :, 2] += 38
    else:
        b = cv.convertScaleAbs(b, alpha=0.64, beta=4)
    im = Image.fromarray(cv.cvtColor(b, cv.COLOR_BGR2RGB))
    enc[1].stdin.write(im.tobytes())
    for i, (layer, x, y, _) in zip(items, layers):
        if i[1] <= t < i[2]:
            im.paste(layer, (x + (t - i[1]) * i[-1], y), layer)
    if t == 22:
        im.resize((960, 540)).save(D / "sample.png")
    enc[0].stdin.write(im.tobytes())
for w in enc:
    w.stdin.close()
    assert w.wait() == 0
