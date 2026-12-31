"""Plot native comparisons from fw sequence. Equal source rectangle and
scale in every column. Missing layers are transparent, never filled from
a different frame. The movie uses the same raw sequence directories.
"""

import numpy as np
import cv2 as cv
from PIL import Image, ImageDraw, ImageFont
from pathlib import Path
import sys, json, subprocess as sp

p = Path(".ai-work/deep/vos")
tag = sys.argv[1]
paper = (245, 246, 248)
ink = (21, 29, 43)
green = (14, 109, 85)
slate = (77, 91, 111)


def font(n, bold=False):
    return ImageFont.truetype("C:/Windows/Fonts/" + ("msyhbd" if bold else "msyh") + ".ttc", n)


def text(draw, x, y, label, size, color=ink, bold=False, anchor="lm"):
    draw.text((x, y), label, fill=color, font=font(size, bold), anchor=anchor)


def source(name):
    path = p / (name + ".mp4")
    if name == "fish" and not path.exists():
        path = Path(".ai-work/motion/camera.mp4")
    return cv.VideoCapture(str(path))


def cells(name, t, frame, box, bg=(237, 240, 244)):
    x, y, w, h = box
    roi = np.s_[y : y + h, x : x + w]
    imgs = [Image.fromarray(frame[roi][:, :, ::-1])]
    for v in ("14", tag):
        f = p / (name + v) / f"{t:06}.png"
        layer = Image.open(f).crop((x, y, x + w, y + h)).convert("RGBA")
        assert layer.size == imgs[0].size
        photo = Image.new("RGB", layer.size, bg)
        if layer.getbbox():
            photo.paste(layer, mask=layer.getchannel("A"))
        else:
            text(
                ImageDraw.Draw(photo),
                w // 2,
                h // 2,
                "跟踪丢失 · 此帧透明",
                max(12, round(w * 0.047)),
                slate,
                False,
                "mm",
            )
        imgs.append(photo)
    return imgs


def chart():
    rows = [
        ("fish", 101, (259, 232, 330, 220), "游鱼", "细鳍舒展，观察身体两侧"),
        ("fish", 119, (240, 248, 330, 220), "游鱼", "右鳍收窄成线，左侧鳍尖仍有少量杂点"),
        ("wing", 26, (718, 254, 600, 400), "蝴蝶", "触须与白花交叠，细线仍有断点"),
        ("wing", 84, (704, 354, 600, 400), "蝴蝶", "扇翅和运动模糊，触须还需要画笔修正"),
        ("nectar", 60, (730, 426, 288, 192), "熊蜂", "停在花穗上，观察脚和花茎的交界"),
    ]
    width = 468
    height = 312
    gap = 12
    pad = 44
    pitch = height + 68
    w = width * 3 + gap * 2 + pad * 2
    h = 174 + len(rows) * pitch + 107
    card = Image.new("RGB", (w, h), "white")
    g = ImageDraw.Draw(card)
    text(g, pad, 48, "实拍视频里的主体分层", 39, ink, True)
    text(g, w - pad, 48, "Frameweft    /    1.5 研发记录", 22, green, True, "rm")
    text(g, pad, 102, "每行使用同一帧、相同裁切与缩放。两版共用同一个初始蒙版，未补画。", 22, slate)
    for j, v in enumerate(["原片", "1.4", "新算法"]):
        x = pad + j * (width + gap)
        text(g, x, 156, v, 28, green if j == 2 else ink, True)
        g.rectangle((x, 180, x + width - 1, 182), fill=green if j == 2 else (187, 196, 207))
    for k, (name, t, box, title, legend) in enumerate(rows):
        y = 198 + k * pitch
        cap = source(name)
        cap.set(1, t)
        frames = cells(name, t, cap.read()[1], box)
        cap.release()
        for j, f in enumerate(frames):
            card.paste(f.resize((width, height), Image.Resampling.LANCZOS), (pad + j * (width + gap), y))
        text(g, pad, y + height + 27, f"{title}    第 {t} 帧", 21, ink, True)
        text(g, pad + 212, y + height + 27, legend, 21, slate)
    g.line((pad, h - 87, w - pad, h - 87), fill=(198, 207, 217), width=2)
    text(
        g,
        pad,
        h - 58,
        "视频源自 Wikimedia Commons · CC0     /     NOAA Okeanos Explorer     /     Truem     /     Роман Рябенко",
        18,
        slate,
    )
    text(
        g,
        pad,
        h - 27,
        "初始帧    游鱼 46    ·    蝴蝶 0    ·    熊蜂 60          输出取自两版 fw sequence 的透明 PNG，帧号从 0 开始。",
        18,
        slate,
    )
    card.save(p / f"comparison-{tag}.png")
    card.resize((758, round(h * 0.5)), Image.Resampling.LANCZOS).save(p / f"check-{tag}.png")


def reel(ff):
    names = [
        ("fish", 26, 120, (190, 0, 570, 515), "游鱼"),
        ("wing", 0, 144, (652, 190, 684, 618), "蝴蝶"),
        ("nectar", 36, 88, (541, 174, 684, 618), "熊蜂"),
    ]
    proc = sp.Popen(
        [
            ff,
            "-v",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgb24",
            "-s",
            "1440x584",
            "-r",
            "24",
            "-i",
            "pipe:0",
            "-an",
            "-c:v",
            "libx264",
            "-crf",
            "15",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
            str(p / f"camera-{tag}.mp4"),
        ],
        stdin=sp.PIPE,
    )
    for name, a, b, box, title in names:
        cap = source(name)
        cap.set(1, a)
        card = Image.new("RGB", (1440, 584), "white")
        g = ImageDraw.Draw(card)
        for j, v in enumerate(["原片", "1.4", "视频记忆与柔边"]):
            text(g, 20 + 474 * j, 39, v, 25, green if j == 2 else ink, True)
        for t in range(a, b):
            bg = (237, 240, 244) if t < (a + b) // 2 else (19, 23, 33)
            for j, f in enumerate(cells(name, t, cap.read()[1], box, bg)):
                card.paste(f.resize((456, 412), Image.Resampling.LANCZOS), (18 + 474 * j, 73))
            g.rectangle((0, 500, 1439, 583), fill="white")
            text(
                g, 18, 524, f"{title}   /   {t:03} 帧     ·     同帧裁切     ·     未加修正帧", 21, ink, True
            )
            text(
                g,
                18,
                559,
                "CC0    Wikimedia Commons    /    NOAA Okeanos Explorer    /    Truem    /    Роман Рябенко",
                16,
                slate,
            )
            proc.stdin.write(card.tobytes())
        cap.release()
    proc.stdin.close()
    assert proc.wait() == 0


def project(fw):
    for name in ("fish", "wing"):
        target = p / (name + tag + ".fw")
        d = json.loads(target.read_text("utf8"))
        op = {"op": "set", "id": d["clips"][0]["id"], "values": {"hidden": True}}
        demo = p / f"{name}-layer-{tag}.fw"
        sp.run([fw, "edit", str(target), "-", str(demo)], input=json.dumps(op).encode(), check=True)
        sp.run([fw, "preview", str(demo), "101", str(p / f"{name}-frame-{tag}.png")], check=True)
    sp.run(
        [fw, "export", str(p / f"fish-layer-{tag}.fw"), str(p / f"fish-export-{tag}.mp4"), "15"], check=True
    )


chart()
if len(sys.argv) > 2:
    reel(sys.argv[2])
if len(sys.argv) > 3:
    project(sys.argv[3])
