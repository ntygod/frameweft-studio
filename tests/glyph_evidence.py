"""Three-column pixel evidence. All columns of a row share one crop and scale.
The centre is a real Rust erase-only preview. Right column decodes the H.264 export.
The script adds labels only outside video pixels."""

from pathlib import Path
import json, sys
import cv2 as cv
from PIL import Image, ImageDraw, ImageFont

p = Path(".ai-work/deep/glyph")
d = p.with_name("plane")
tag, rail = sys.argv[1:3]


def get(f):
    return json.loads(f.read_text("utf-8-sig"))


def read(path, t):
    cap = cv.VideoCapture(str(path))
    cap.set(1, t)
    ok, frame = cap.read()
    assert ok
    cap.release()
    return Image.fromarray(cv.cvtColor(frame, cv.COLOR_BGR2RGB))


def images(scene, t):
    if scene == "train":
        src = d / "express.mp4"
        clean = p / f"{rail}-clean-{t}.png"
        out = p / f"{rail}.mp4"
    else:
        src = (p if scene == "field" else d) / (scene + ".mp4")
        clean = p / f"{tag}-{scene}-clean-{t}.png"
        out = p / f"{tag}-{scene}-changed.mp4"
    return [read(src, t), Image.open(clean).convert("RGB"), read(out, t)]


TINT = "#88e4c6"
FG = "#f3f4f5"
GRAY = "#b4bbc2"
width = 548
edge = 36
gutter = 14
W = edge * 2 + 3 * width + 2 * gutter
X = [edge + i * (width + gutter) for i in range(3)]
out = Image.new("RGB", (W, 2000), "#161a20")
dr = ImageDraw.Draw(out)


def label(x, y, text, size=20, bold=False, color=FG):
    font = ImageFont.truetype("C:/Windows/Fonts/" + ("msyhbd.ttc" if bold else "msyh.ttc"), size)
    dr.text((x, y), text, font=font, fill=color, anchor="lm")


def row(scene, t, box, y, dx=0, dw=width):
    l, a, u, b = box
    dest = (dw, round((b - a) * dw / (u - l)))
    for i, im in enumerate(images(scene, t)):
        out.paste(im.crop(box).resize(dest, Image.Resampling.LANCZOS), (X[i] + dx, y))
    return y + dest[1]


index = get(p / f"{tag}-field-index.json")["ops"]
pier = get(p / f"{tag}-pier-index.json")["ops"]
mark = get(p / f"{rail}-glyphTrain.json")["ops"][0]


def r(item):
    return item["original"]


def interval(a):
    return f"{a['start']}–{a['end'] - 1} 帧"


def band(y, text, detail):
    label(edge, y + 27, text, 21, True, FG)
    label(X[1], y + 27, detail, 19, False, GRAY)
    return y + 54


label(edge, 38, "成片改字", 31, True)
label(W - 313, 40, "Frameweft   /   1.5   ·   研发对照  03", 17, False, GRAY)
dr.line((edge, 75, W - edge, 75), fill="#3a424a", width=1)
for i, txt in enumerate(["原片", "擦除旧字后的底图", "改写后的视频帧"]):
    label(X[i], 107, txt, 24, True, TINT if i == 2 else FG)
y = 132
y = band(
    y,
    "标题与短文替换    ·    第 22 帧",
    f"识别    {r(index[0])}     /     {r(index[1])}          {interval(index[0])}",
)
y = row("field", 22, (101, 113, 677, 360), y)
y = band(
    y,
    "双行字幕    ·    第 22 帧",
    f"识别    {r(index[2])}     /     {r(index[3])}          {interval(index[2])}",
)
y = row("field", 22, (704, 890, 1216, 1012), y)
y = band(
    y,
    "同一位置换数值    ·    第 22、42 帧",
    f"识别    {r(index[4])}    {interval(index[4])}         →         {r(index[6])}    {interval(index[6])}",
)
for t in [22, 42]:
    y = row("field", t, (1336, 137, 1820, 222), y) + 3
y = band(
    y,
    "移动招牌与遮挡    ·    第 40 帧",
    "识别    " + r(next(e for e in pier if "LAB" in r(e))) + "     ·     根据清晰帧重排，前景仍挡在文字前面",
)
y = row("pier", 40, (410, 216, 1062, 476), y)
y = band(
    y,
    "列车实拍    ·    第 11、38、60 帧",
    f"识别    {r(mark)}     →     37          {interval(mark)}     ·     未提供角点，远景已放大，低清帧需复核",
)
for t, x, u in [(11, 220, 525), (38, 389, 542), (60, 699, 575)]:
    end = row("train", t, (x - 53, u - 36, x + 53, u + 36), y, [11, 38, 60].index(t) * 184, 180)
y = end + 25
dr.line((edge, y, W - edge, y), fill="#3a424a", width=1)
label(
    edge,
    y + 30,
    "同帧同尺度裁切。左列为压制后的输入，中列为仅擦除预览，右列从导出的 H.264 视频解码。帧号从 0 起算。",
    18,
    False,
    GRAY,
)
label(
    edge,
    y + 61,
    "水下画面   NOAA Okeanos Explorer · EX1402 Dive 11     /     列车   Quahadi · ICE arrival at Nürnberg Hauptbahnhof     /     CC0    ·    水下文字与透视招牌自制",
    17,
    False,
    GRAY,
)
out.crop((0, 0, W, y + 91)).save(p / f"{tag}-evidence.png")
