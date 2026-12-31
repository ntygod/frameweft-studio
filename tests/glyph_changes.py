"""Near-identical lettering changes on moving video. Ground truth stays outside the project."""

import os
from pathlib import Path
import sys, cv2 as cv, json, subprocess as sp
from PIL import Image, ImageDraw, ImageFont

d = Path(".ai-work/deep/glyph")
ff = Path(os.environ.get("FRAMEWEFT_FFMPEG_DIR", "")) / "ffmpeg.exe"


def font(n, s):
    return ImageFont.truetype("C:/Windows/Fonts/" + n, s)


# A new character, a fast-changing measurement, a correction during motion.
data = [
    (
        89,
        73,
        "msyhbd.ttc",
        44,
        0,
        [(3, "阿拉斯加航线 / 东站"), (28, "阿拉斯加航线 / 西站"), (64, "阿拉斯加航线 / 北站"), (102, None)],
    ),
    (
        884,
        123,
        "consolab.ttf",
        36,
        0,
        [(i + 7, "Depth  230." + str(j) + " m") for j, i in enumerate([0, 11, 28, 40, 56, 59, 73, 89])]
        + [(108, None)],
    ),
    (81, 500, "arial.ttf", 40, 2, [(17, "Channel WA"), (60, "Channel WB"), (105, None)]),
    (
        502,
        613,
        "msyh.ttc",
        29,
        0,
        [(4, "温度约为 11.3°C"), (50, "温度约为 11.8°C"), (79, "温度约为 11.3°C"), (112, None)],
    ),
]
p = sp.Popen(
    [
        ff,
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "rawvideo",
        "-s",
        "1280x720",
        "-pix_fmt",
        "rgb24",
        "-r",
        "24000/1001",
        "-i",
        "-",
        "-pix_fmt",
        "yuv420p",
        "-c:v",
        "libx264",
        "-threads",
        "6",
        "-preset",
        "veryfast",
        "-crf",
        "19",
        "-g",
        "90",
        "-y",
        str(d / "station.mp4"),
    ],
    stdin=sp.PIPE,
)
c = cv.VideoCapture(str(d / "under.mp4"))
for i in range(112):
    ok, z = c.read()
    image = Image.fromarray(cv.cvtColor(cv.resize(z, (1280, 720)), cv.COLOR_BGR2RGB))
    dr = ImageDraw.Draw(image)
    for x, y, n, s, dx, labels in data:
        a = next((t for f, t in reversed(labels) if f <= i), None)
        if a:
            dr.text(
                (x + i * dx, y), a, font=font(n, s), fill="#fef3d7", stroke_width=2, stroke_fill="#12161f"
            )
    p.stdin.write(image.tobytes())
p.stdin.close()
assert p.wait() == 0
sp.run(
    [
        sys.argv[1],
        "new",
        str(d / "station.fw"),
        "1280",
        "720",
        "24000/1001",
        str(d / "station.mp4"),
        "--overwrite",
    ],
    check=True,
    capture_output=True,
)
(d / "station.json").write_text(json.dumps(data, ensure_ascii=False), "utf-8")
