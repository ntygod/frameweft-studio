"""Independent CC0 footage baked into one timeline, with repeated scenes and a PiP decoy."""

from pathlib import Path
import cv2 as cv
from PIL import ImageDraw, ImageFont, Image
import numpy as np
import subprocess as sp, os

root = Path(".ai-work/deep/sequence7")
root.mkdir(parents=True, exist_ok=True)
v = root.with_name("vos")
paths = [
    root.parent.parent / "motion/camera.mp4",
    v / "wing.mp4",
    v / "nectar.mp4",
    root.parent / "plane/ice.webm",
]
w, h = 1280, 720


def frames(path):
    cap = cv.VideoCapture(str(path))
    while True:
        ok, img = cap.read()
        if not ok:
            break
        if path.name == "ice.webm":
            img = cv.rotate(img, cv.ROTATE_90_CLOCKWISE)[1350:2430, 240:2160]
        yield cv.resize(img, (w, h), interpolation=cv.INTER_AREA)


def face(name, size):
    return ImageFont.truetype("C:/Windows/Fonts/" + name, size)


font = face("arialbd.ttf", 37)
ink = "#fbf5e2"


def paint(n, im):
    m = Image.fromarray(cv.cvtColor(im, cv.COLOR_BGR2RGB))
    brush = ImageDraw.Draw(m)
    for x in [48, 1024]:
        brush.rounded_rectangle((x, 36, x + 210, 103), radius=8, fill="#112632")
        brush.text((x + 105, 69), "NATURE", font=font, fill=ink, anchor="mm")
    # Same mark turns up at different positions and at different scales.
    for x, y in [(49 if n % 2 == 0 else 1166, 606)]:
        brush.ellipse((x, y, x + 60, y + 60), fill="#f6d284")
        brush.polygon(
            [(x + 13, y + 42), (x + 25, y + 18), (x + 31, y + 27), (x + 39, y + 23), (x + 51, y + 42)],
            fill="#183d3e",
        )
    return np.asarray(m)


ff = Path(os.environ["FRAMEWEFT_FFMPEG_DIR"]) / "ffmpeg.exe"
spec = [(0, 8, 48), (2, 12, 52), (1, 26, 45), (3, 224, 61), (0, 49, 47), (3, 285, 48)]
# A low, short timing signal only. No sound from the source clips.
cmd = [
    str(ff),
    "-v",
    "error",
    "-y",
    "-f",
    "rawvideo",
    "-s",
    f"{w}x{h}",
    "-pix_fmt",
    "rgb24",
    "-r",
    "24",
    "-i",
    "-",
    "-f",
    "lavfi",
    "-i",
    "aevalsrc=0.16*sin(2*PI*570*t)*lt(mod(t\\,0.5)\\,0.09):s=48000",
    "-shortest",
    "-pix_fmt",
    "yuv420p",
    "-c:v",
    "libx264",
    "-crf",
    "17",
    "-g",
    "120",
    "-c:a",
    "aac",
    str(root / "镜头手记.mp4"),
]
proc = sp.Popen(cmd, stdin=sp.PIPE)
from itertools import islice

for i, (k, off, count) in enumerate(spec):
    if i == 1:
        insert = islice(frames(paths[3]), 225, None)
    for j, x in enumerate(islice(frames(paths[k]), off, off + count)):
        if i == 1:
            x[415:631, 840:1224] = cv.resize(next(insert), (384, 216), interpolation=cv.INTER_AREA)
        img = paint(i, x)
        if j == 18:
            Image.fromarray(img).resize((480, 270)).save(root / f"cut{i}.png")
        proc.stdin.write(img.tobytes())
proc.stdin.close()
assert proc.wait() == 0
