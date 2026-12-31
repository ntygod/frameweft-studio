"""Independent flattened 24 fps two-shot artwork. No project hints, OCR or annotations."""

from pathlib import Path
import subprocess, os
import numpy as np
from PIL import Image, ImageDraw, ImageFont
from functools import lru_cache

root = Path(".ai-work/deep/agent")
root.mkdir(parents=True, exist_ok=True)
ff = Path(os.environ["FRAMEWEFT_FFMPEG_DIR"]) / "ffmpeg.exe"
w, h = 1440, 810


@lru_cache(None)
def face(name, size):
    return ImageFont.truetype("C:/Windows/Fonts/" + name, size)


def scene(f):
    dusk = f < 56
    a, b = ("#0a1a2e", "#173952") if dusk else ("#203933", "#415f52")
    m = Image.new("RGB", (w, h), a)
    d = ImageDraw.Draw(m)

    def write(x, y, s, size, col="#fff5da", font="msyhbd.ttc", anchor="ls"):
        d.text((x, y), s, font=face(font, size), fill=col, anchor=anchor)

    def dot(x, y, r, col):
        d.ellipse((x - r, y - r, x + r, y + r), fill=col)

    rng = np.random.default_rng(17)
    for _ in range(137):
        x, y = rng.integers(w), rng.integers(285)
        r = rng.choice([1, 1, 1.4, 2, 3])
        dot(x, y, r, "#8499aa")
    moon = 1178 + f * 0.8
    dot(moon, 166, 96, "#ffd895")
    if dusk:
        dot(moon - 37, 136, 92, a)
    for j, (y, col) in enumerate(
        [(344, b), (405, "#21536a" if dusk else "#386650"), (462, "#336b79" if dusk else "#578060")]
    ):
        pts = [
            (x, y - 86 * np.sin(x / 194 + j + f / 105) - x * 0.081 + 15 * np.sin(x / 122))
            for x in range(0, w + 8, 8)
        ]
        d.polygon(pts + [(w, h), (0, h)], fill=col)
    write(92, 97, "N O C T U R N E    /    2 0 2 6", 24, "#7bd3cd", "arialbd.ttf")
    write(86, 211, "山谷星空夜游" if dusk else "山间日出漫游", 85)
    write(
        94,
        273,
        "观星步道   ·   19:00 开放" if dusk else "晨光步道   ·   05:00 开放",
        31,
        "#cae6e0",
        "msyh.ttc",
    )
    for i, (name, sub) in enumerate([("东岸线", "EAST BANK"), ("西岸线", "WEST BANK")]):
        x = 92 + 642 * i
        d.rounded_rectangle((x, 362, x + 610, 692), radius=26, fill="#f6efdc")
        write(x + 46, 442, name, 42, a)
        write(x + 49, 484, sub, 25, "#587875", "arialbd.ttf")
        d.line((x + 49, 514, x + 563, 514), fill="#d5d0bd", width=2)
        write(x + 44, 650, "76", 133, "#112c3f", "arialbd.ttf")
        write(x + 228, 644, "元 / 人", 32, "#577077", "msyh.ttc")
        for j in range(3):
            d.line((x + 494 + j * 22, 450, x + 518 + j * 22, 412), fill="#66958e", width=7)
    write(94, 761, "01   /   02" if dusk else "02   /   02", 26, "#e7f0dd", "arial.ttf")
    return m


cmd = [
    str(ff),
    "-loglevel",
    "error",
    "-y",
    "-f",
    "rawvideo",
    "-s",
    f"{w}x{h}",
    "-r",
    "24",
    "-pix_fmt",
    "rgb24",
    "-i",
    "-",
    "-pix_fmt",
    "yuv420p",
    "-g",
    "90",
    "-c:v",
    "libx264",
    "-crf",
    "17",
    str(root / "漫游指南.mp4"),
]
proc = subprocess.Popen(cmd, stdin=subprocess.PIPE)
for f in range(96):
    proc.stdin.write(scene(f).tobytes())
proc.stdin.close()
assert proc.wait() == 0
