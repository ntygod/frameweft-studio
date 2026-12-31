"""Small lettering in UHD, filmed background and a fractional timebase."""

import numpy as np, cv2 as cv, json, subprocess as sp, sys
import os
from pathlib import Path

p = Path(".ai-work/deep/glyph")
fw = sys.argv[1]
from PIL import Image, ImageFont, ImageDraw

ff = Path(os.environ.get("FRAMEWEFT_FFMPEG_DIR", "")) / "ffmpeg.exe"
cap = cv.VideoCapture(str(p / "under.mp4"))
out = sp.Popen(
    [
        ff,
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "rawvideo",
        "-s",
        "3840x2160",
        "-pix_fmt",
        "rgb24",
        "-r",
        "30000/1001",
        "-i",
        "-",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-crf",
        "17",
        "-g",
        "160",
        "-threads",
        "7",
        "-preset",
        "veryfast",
        "-y",
        str(p / "resolve.mp4"),
    ],
    stdin=sp.PIPE,
)
items = [
    ("航次  T24-07", 28, 0, 63, 105, 126),
    ("测站  N-023", 30, 0, 32, 3180, 156),
    ("测站  N-028", 30, 32, 63, 3180, 156),
    ("DEPTH  7.20 m", 32, 6, 58, 234, 1840),
    ("東京  16:35", 36, 17, 24, 3140, 1930),
    ("深海觀察記錄", 92, 10, 61, 1572, 1190),
]
for t in range(63):
    ok, img = cap.read()
    im = Image.fromarray(cv.resize(cv.cvtColor(img, cv.COLOR_BGR2RGB), (3840, 2160)))
    dr = ImageDraw.Draw(im)
    for text, size, start, end, x, y in items:
        if start <= t < end:
            dr.text(
                (x, y),
                text,
                fill="#fff5e7",
                font=ImageFont.truetype("C:/Windows/Fonts/msyhbd.ttc", size),
                stroke_fill="#151a21",
                stroke_width=2,
            )
    out.stdin.write(im.tobytes())
out.stdin.close()
assert out.wait() == 0
(p / "resolve.json").write_text(json.dumps(items, ensure_ascii=False), encoding="utf-8")
sp.run(
    [fw, "new", str(p / "resolve.fw"), "1920", "1080", "30000/1001", str(p / "resolve.mp4"), "--overwrite"],
    capture_output=True,
    check=True,
)
