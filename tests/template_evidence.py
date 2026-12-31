"""Same-frame comparators. Decoded render files only; no reconstruction here."""

from pathlib import Path
import subprocess as sp
from PIL import Image, ImageFont, ImageDraw
import cv2 as cv, numpy as np

p = Path(".ai-work/deep/matrix")
h = p / "pulseWide-p0"
v = p / "pulseVertical-p0"
ff = Path(".ai-work/studio/target/release/bin/ffmpeg.exe")
W, H = 1920, 1080


def movie():
    return sp.Popen(
        [
            ff,
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgr24",
            "-s",
            "1920x1080",
            "-r",
            "24",
            "-i",
            "-",
            "-an",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-crf",
            "16",
            "-movflags",
            "+faststart",
            "-pix_fmt",
            "yuv420p",
            p / "04-模板复用.mp4",
        ],
        stdin=sp.PIPE,
    )


def read(clips):
    out = []
    for c in clips:
        ok, f = c.read()
        assert ok
        out.append(f)
    return out


def place(dst, im, x, y, w, h):
    dst[y : y + h, x : x + w] = cv.resize(
        im, (w, h), interpolation=cv.INTER_AREA if w <= im.shape[1] else cv.INTER_LINEAR
    )


green = "#89ead1"
dim = "#b0bcc8"
white = "#f2f5f8"


def base(title, note, names, manual):
    b = Image.new("RGB", (W, H), "#12161c")
    draw = ImageDraw.Draw(b)

    def label(x, y, s, z, color=white, bold=False):
        f = ImageFont.truetype("C:/Windows/Fonts/msyh" + ("bd" if bold else "") + ".ttc", z)
        draw.text((x, y), s, font=f, anchor="lt", fill=color)
        assert draw.textlength(s, font=f) + x <= 1902

    label(42, 32, title, 36, white, True)
    label(1150, 43, note, 22, dim)
    for j, (x, y, n) in enumerate(names):
        label(x, y, n, 24, dim if j == 0 else green, True)
    label(42, 998, manual, 22, white)
    label(
        42,
        1034,
        "实拍素材  ·  CC0     NOAA Okeanos Explorer     /     Truem     /     Роман Рябенко",
        18,
        dim,
    )
    return cv.cvtColor(np.array(b), cv.COLOR_RGB2BGR)


def final_frame(b, t):
    cv.putText(b, "F %03d" % t, (1775, 1048), cv.FONT_HERSHEY_SIMPLEX, 0.72, (209, 219, 220), 1, cv.LINE_AA)
    pipe.stdin.write(b.tobytes())


pipe = movie()
first = [
    cv.VideoCapture(str(q))
    for q in (p / "source.mp4", h / "01-WATER.mp4", h / "02-FLIGHT.mp4", v / "01-WATER.mp4")
]
x1, x2, x3 = 42, 727, 1412
y1, y2 = 140, 592
a = base(
    "从一段成片提取模板",
    "样片 01     9 个字段联动 11 处内容      /      同帧对照",
    [
        (x1, 97, "压制原片"),
        (x2, 97, "版本 A    沿岸观察"),
        (x3, 97, "版本 A    竖屏重排"),
        (x1, 548, "版本 B    羽化日记"),
        (x2, 548, "局部对比    上为原片，下为版本 A"),
    ],
    "人工操作    复核两处片名，选中间镜头替换。竖版为两处画中画各指定了一帧补底参考。",
)
for t in range(228):
    b = a.copy()
    src, m, n, phone = read(first)
    for x, y, frame in ((x1, y1, src), (x2, y1, m), (x1, y2, n)):
        place(b, frame, x, y, 656, 369)
    place(b, phone, x3, y1, 462, 821)
    for j, im in enumerate([src, m]):
        # Show the same spatial detail before and after, without resynthesis.
        if t < 80:
            crop = im[38:198, 12:588]
        elif t < 150:
            crop = np.hstack(
                [im[553:713, :285], np.full((160, 6, 3), (28, 22, 18), np.uint8), im[553:713, 910:1195]]
            )
        else:
            crop = im[455:615, 540:1116]
        place(b, crop, x2, y2 + 187 * j, 656, 182)
    final_frame(b, t)
for c in first:
    c.release()
second = [cv.VideoCapture(str(q)) for q in [p / "coast.mp4", p / "coast-final.mp4"]]
a = base(
    "换一段成片，识别淡入标志和移动插镜",
    "样片 02     两处标志共用一个字段      /      同帧对照",
    [
        (42, 97, "压制原片"),
        (974, 97, "替换结果"),
        (42, 693, "标志局部    原片"),
        (974, 693, "标志局部    估计峰值不透明度 65%"),
    ],
    "自动找回两处半透明标志和两处插镜，无需重框或重新标时间。纹理误识为字母 N，默认未采用。",
)
for t in range(164):
    b = a.copy()
    for x, frame in zip([42, 974], read(second)):
        place(b, frame, x, 140, 904, 508)
        crop = frame[50:192, 752:1277] if t < 82 else frame[486:628, 0:525]
        place(b, crop, x, 735, 904, 244)
    final_frame(b, t)
pipe.stdin.close()
assert pipe.wait() == 0
capture = cv.VideoCapture(str(p / "04-模板复用.mp4"))
assert int(capture.get(cv.CAP_PROP_FRAME_COUNT)) == 392
for t in [32, 100, 193, 277, 359]:
    capture.set(1, t)
    ok, f = capture.read()
    assert ok
    cv.imwrite(str(p / f"evidence-{t}.png"), cv.resize(f, (1344, 756), interpolation=cv.INTER_AREA))
