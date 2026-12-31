"""OCR, recomposition and measured style. Neither the analysis nor any edit
receives truth.json, the typefaces or clean plates. Read truth only for scoring."""

import cv2 as cv, numpy as np, time, json, subprocess as sp, sys
from pathlib import Path

p = Path(".ai-work/deep/glyph")
d = p.with_name("plane")
fw, tag = sys.argv[1:3]
old = ".ai-work/review14/全新解压 验证/Frameweft-1.4/fw.exe"


def run(*args, ops=None, exe=fw):
    r = sp.run(
        [exe, *map(str, args), "--overwrite"],
        input=json.dumps(ops, ensure_ascii=False).encode(),
        capture_output=True,
    )
    if r.returncode:
        raise RuntimeError((args, r.stderr.decode("utf-8")[-500:]))
    return json.loads(r.stdout)


def get(path):
    return json.loads(path.read_text("utf-8-sig"))


def write(path, x):
    path.write_text(json.dumps(x, ensure_ascii=False, indent=1), "utf8")


def dest(label):
    return p / (tag + "-" + label)


def new():
    for name, folder, frames in [("field", p, 164), ("pier", d, 144)]:
        proj = folder / (name + ".fw")
        c = get(proj)["clips"][0]["id"]
        start = time.perf_counter()
        idx = dest(name + "-index.fw")
        res = run("index", proj, c, 0, frames, 15, idx)
        span = time.perf_counter() - start
        start = time.perf_counter()
        raw = run("discover", proj, c, 0, frames, 15) if "twice" in sys.argv else None
        second = time.perf_counter() - start
        start = time.perf_counter()
        read = run("find", idx, c, "")
        tx = time.perf_counter() - start
        res.update(seconds=span, query=tx, second=second if raw else None)
        print(name, res, flush=True)
        write(dest(name + "-speed.json"), res)
        write(dest(name + "-index.json"), read)


def render():
    for kind in ("field", "pier"):
        idx = dest(kind + "-index.fw")
        read = get(dest(kind + "-index.json"))
        entries = read["ops"]
        if kind == "pier":
            entries = [
                max(
                    [z for z in entries if "tide" in z["text"].lower() and "lab" in z["text"].lower()],
                    key=lambda z: z["end"] - z["start"],
                )
            ]
        variants = ["fitted", "plain", "clean", "changed"]
        if "short" in sys.argv:
            variants = ["clean", "changed"]
        for mode in variants:
            start = time.perf_counter()
            src = idx
            target = dest(kind + "-" + mode + ".fw")
            commands = [dict(z) for z in entries]
            if mode == "changed":
                # These are the intended replacements, in reading-time order.
                lines = [
                    "深海手记",
                    "BENTHIC  /  08",
                    "顺着洋流，向东 18 km。",
                    "East along the current.",
                    "入場券  ¥1,580",
                    "DIVE",
                    "入場券  ¥1,590",
                    "水深  38.6 m",
                    "洋流图谱",
                    "Drift Study",
                    "北へ  28 km",
                    "GLOW",
                    "WAVE",
                    "DIVE",
                ]
                if kind == "pier":
                    lines = ["BLUE BAY"]
                assert len(lines) == len(entries)
                for a, t in zip(commands, lines):
                    a["text"] = t
            if mode == "clean":
                for a in commands:
                    a["text"] = ""
            if mode == "plain":
                if kind == "field":
                    for a in commands:
                        a.pop("fitStyle")
                    src = p / "field.fw"
                else:
                    for a in commands:
                        a.pop("fitStyle")
                    # Equal tracking, original colour, unadjusted default layout for
                    # measuring the independent contribution of the matched style.
                    src = dest(kind + "-fitted.fw")
                    c = get(src)["clips"][-1]
                    commands = [
                        dict(
                            op="set",
                            id=c["id"],
                            values=dict(
                                finish=None,
                                font="Microsoft YaHei UI",
                                shadow=False,
                                outline=0,
                                x=0,
                                y=0,
                                width=c["rect"][2] * 1280,
                            ),
                        )
                    ]
            run(
                "edit", src, "-", target, ops=commands, exe=old if mode == "plain" and kind == "field" else fw
            )
            print("built", target, round(time.perf_counter() - start, 2), flush=True)
            for f in [22, 42, 108] if kind == "field" else [27, 40, 117]:
                run(
                    "preview",
                    target,
                    f,
                    target.with_name(target.stem + "-" + str(f) + ".png"),
                    exe=old if mode == "plain" and kind == "field" else fw,
                )
            if mode == "changed":
                run("export", target, target.with_suffix(".mp4"), 17)


if __name__ == "__main__":
    if "index" in sys.argv:
        new()
    if "render" in sys.argv:
        render()
