"""Drive the actual Rust engine with two flattened MP4s, then compare to withheld geometry.
Run template_scene.py and template_coast.py first. The only annotation edits are enabling
two review titles, publishing the middle shot and choosing clean reference frames for the
optional portrait layout. No source position or artwork is provided to blueprint.
"""

from pathlib import Path
import cv2 as cv, numpy as np, json, time, subprocess as sp

p = Path(".ai-work/deep/matrix")
fw = ".ai-work/studio/target/release/fw.exe"


def run(*args):
    started = time.perf_counter()
    z = sp.run([str(fw), *map(str, args)], capture_output=True)
    print(
        args[0],
        round(time.perf_counter() - started, 3),
        z.returncode,
        z.stderr.decode("utf8", "ignore")[-390:],
    )
    if z.returncode:
        print(z.stdout.decode("utf8", "ignore")[:300])
        raise RuntimeError()
    return json.loads(z.stdout)


def save(path, data):
    path.write_text(json.dumps(data, ensure_ascii=False, indent=1), encoding="utf-8")


def read(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


for j, (source, frames) in enumerate([("source", 228), ("coast", 164)], 1):
    out = p / ("flat.fw" if j == 1 else "shore.fw")
    obj = run("new", out, 1280, 720, 24, p / (source + ".mp4"), "--overwrite")
    clip = obj["clips"][0]["id"]
    plan = run("blueprint", out, clip, 0, frames)
    save(p / f"test{j}.json", plan)
    print(
        "times",
        plan["ms"],
        "cuts",
        plan["cuts"],
        "candidates",
        [(u["param"], u["start"], u["end"]) for u in plan["layers"]],
    )
    box = (23, 0.044, 0.076, 0.062, 0.11) if j == 1 else (115, 0.10, 0.71, 0.115, 0.12)
    located = run("motif", out, clip, 0, frames, *box)
    print("search", [(v["start"], v["end"]) for v in located["layers"]])
    save(p / ("find-gold.json" if j == 1 else "find-icon.json"), located)


def run(*args):
    started = time.perf_counter()
    z = sp.run([str(fw), *map(str, args)], capture_output=True)
    print(
        args[0],
        round(time.perf_counter() - started, 3),
        z.returncode,
        z.stderr.decode("utf8", "ignore")[-390:],
    )
    if z.returncode:
        print(z.stdout.decode("utf8", "ignore")[:300])
        raise RuntimeError()
    return json.loads(z.stdout)


def save(path, data):
    path.write_text(json.dumps(data, ensure_ascii=False, indent=1), encoding="utf-8")


def read(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


plan = read(p / "test1.json")
for i in plan["layers"]:
    if i["role"] == "text":
        i["enabled"] = True
    if i["role"] == "shot" and i["scene"] == 2:
        i["enabled"] = True
save(p / "chosen.json", plan)
run("edit", p / "flat.fw", p / "chosen.json", p / "design.fw", "--overwrite")
project = read(p / "design.fw")
for c in project["clips"][1:]:
    print(
        c["param"],
        c["start"],
        c["len"],
        c["font"],
        c["inkColor"],
        len(c["slot"].get("stamp", {}).get("rows", [])),
    )
rows = [
    dict(
        name="WATER",
        text_01="沿岸观察",
        text_02="LOW TIDE",
        text_03="SOUTH",
        text_04="NORTH",
        text_05="POLLINATORS",
        mark_06="./emblem.png",
        inset_07="./portrait.mp4",
        inset_08="./still.png",
        shot_10="./flight.mp4",
    ),
    dict(
        name="FLIGHT",
        text_01="羽化日记",
        text_02="BLUE HOUR",
        text_03="DUSK",
        text_04="DAWN",
        text_05="WILD WINGS",
        mark_06="./emblem.png",
        inset_07="./dive.png",
        inset_08="./flight.mp4",
        shot_10="./dive.png",
    ),
]
save(p / "rows.json", rows)
ops = [dict(op="csv", path=str(p / "rows.json"))]
save(p / "assemble.json", ops)
run("edit", p / "design.fw", p / "assemble.json", p / "matrix.fw", "--overwrite")
for j in range(2):
    save(p / "apply.json", dict(op="apply", row=j))
    path = p / f"copy{j}.fw"
    run("edit", p / "matrix.fw", p / "apply.json", path, "--overwrite")
    for f in [9, 32, 100, 193] if j == 0 else [32, 193]:
        run("preview", path, f, p / f"s{j}-{f}.png", "--overwrite")
proj = read(p / "matrix.fw")
r = proj["variants"]
r.extend(
    [
        dict(r[0], name="Norway", text_01="自然观察", text_02="ATLANTIC"),
        dict(r[1], name="Night", text_01="昆虫世界", text_05="September"),
    ]
)
save(p / "four.json", dict(op="variants", rows=r))
run("edit", p / "matrix.fw", p / "four.json", p / "many.fw", "--overwrite")
a = read(p / "copy0.fw")
c = next(x for x in a["clips"] if x["param"] == "inset_07")
ops = [
    dict(op="detachInset", id=c["id"], reference=13, expand=7),
    dict(op="set", id=c["id"], values={"x": -693, "y": -54, "scale": 0.92}),
]
save(p / "lift.json", ops)
run("edit", p / "copy0.fw", p / "lift.json", p / "style.fw", "--overwrite")
for t in [18, 32, 58]:
    run("preview", p / "style.fw", t, p / f"style-{t}.png", "--overwrite")
a = read(p / "style.fw")
c = next(x for x in a["clips"] if x["param"] == "inset_07")
for name, path, ops, fs in [
    ("unrim", "style", dict(op="bind", id=c["id"], keepBorder=False), [32]),
    (
        "group",
        "copy0",
        dict(
            op="layout",
            id=next(q for q in a["clips"] if q["param"] == "text_02")["id"],
            dx=98,
            dy=32,
            scale=0.82,
        ),
        [32, 193],
    ),
    ("vertical", "matrix", dict(op="reframe", w=720, h=1280, cover=False), []),
]:
    if ops:
        save(p / f"{name}.json", ops)
        run("edit", p / f"{path}.fw", p / f"{name}.json", p / f"{name}.fw", "--overwrite")
        path = name
    for t in fs:
        run("preview", p / f"{path}.fw", t, p / f"{name}-{t}.png", "--overwrite")

# Make a full portrait layout with the two inset clips re-positioned.
insets = [q for q in a["clips"] if q["param"].startswith("inset_")]
reframe = [dict(op="detachInset", id=q["id"], reference=q["start"] - 2, expand=7) for q in insets] + [
    dict(op="reframe", w=720, h=1280, adapt=True)
]
save(p / "compose.json", reframe)
run("edit", p / "matrix.fw", p / "compose.json", p / "portrait.fw", "--overwrite")
save(p / "apply.json", dict(op="apply", row=0))
run("edit", p / "portrait.fw", p / "apply.json", p / "stacked.fw", "--overwrite")
for t in [6, 9, 15, 32, 65, 100, 165, 193, 214]:
    run("preview", p / "stacked.fw", t, p / f"stacked-{t}.png", "--overwrite")


# A repeated value still belongs to two layout groups.
def identical(left, right):
    return np.array_equal(cv.imread(str(p / left)), cv.imread(str(p / right)))


assert identical("group-193.png", "s0-193.png")
assert not identical("group-32.png", "s0-32.png")
assert not identical("unrim-32.png", "style-32.png")
for ext in ["csv", "json"]:
    table = p / ("portable." + ext)
    run("template", p / "matrix.fw", table, "--overwrite")
    assert "./portrait.mp4" in table.read_text(encoding="utf-8-sig")
    save(p / "fromtable.json", [dict(op="csv", path=str(table)), dict(op="apply", row=0)])
    run("edit", p / "design.fw", p / "fromtable.json", p / "table.fw", "--overwrite")
    run("preview", p / "table.fw", 32, p / f"{ext}-32.png", "--overwrite")
    assert identical(f"{ext}-32.png", "s0-32.png")
cached = run("blueprint", p / "design.fw", a["clips"][0]["id"], 0, 228)
assert cached["reused"]
print("Cached reading, ms", cached["ms"])
save(p / "catalog-repeat.json", cached)
plan = read(p / "test2.json")
save(p / "coast-plan.json", plan)
run("edit", p / "shore.fw", p / "coast-plan.json", p / "shore-design.fw", "--overwrite")
save(
    p / "coast-rows.json",
    [dict(name="替换", mark_02="./emblem.png", inset_03="./flight.mp4", inset_04="./dive.png")],
)
save(p / "coat.json", [dict(op="csv", path=str(p / "coast-rows.json")), dict(op="apply", row=0)])
run("edit", p / "shore-design.fw", p / "coat.json", p / "shore-edit.fw", "--overwrite")
for f in [10, 25, 49, 78, 95, 131, 157]:
    run("preview", p / "shore-edit.fw", f, p / f"hybrid-{f}.png", "--overwrite")
pr = read(p / "shore-edit.fw")
for q in pr["clips"][1:]:
    print(q["param"], q["slot"].get("transfer", {}).get("ink"), q["slot"].get("transfer", {}).get("peak"))


def rectiou(u, v):
    q = [max(0, min(u[i] + u[i + 2], v[i] + v[i + 2]) - max(u[i], v[i])) for i in [0, 1]]
    s = q[0] * q[1]
    return s / (u[2] * u[3] + v[2] * v[3] - s)


for j in [1, 2]:
    data = json.loads((p / f"test{j}.json").read_text(encoding="utf8"))
    truth = json.loads((p / ("truth2.json" if j == 2 else "truth.json")).read_text(encoding="utf8"))
    for c in data["layers"]:
        if c["role"] in ["inset", "mark"]:
            k = c["role"]
            pairs = c["motion"]
            scores = []
            errs = []
            for f in range(c["start"], c["end"]):
                if k not in truth[f]:
                    continue
                r = truth[f][k]
                model = [np.interp(f, *zip(*[(t, rec[d]) for t, rec in pairs])) for d in range(4)]
                scores.append(rectiou(model, r))
                errs.append(abs((np.array(model) - r) * [1280, 720, 1280, 720]))
            print(
                j,
                c["role"],
                c["start"],
                c["end"],
                np.round([np.mean(scores), np.min(scores)], 4),
                np.round(np.mean(errs, axis=0), 2),
            )
        if c.get("opacity"):
            print(
                "alpha",
                np.round([v[1] for v in c["opacity"][:10]], 2),
                np.round([v[1] for v in c["opacity"][-9:]], 2),
            )
        if c.get("anim"):
            vals = []
            sc = []
            for f, (_, _, zoom, opacity) in c["anim"]:
                target = truth[f]["words"][0][2]
                vals.append(abs(target - opacity))
                sc.append(abs(zoom - 0.82 - 0.18 * target))
            print("opacity and zoom error", np.round([np.mean(vals), np.mean(sc)], 4))
# Hiding flattened content must retain its repair. A closed eye on a
# replacement must not bring back the original artwork behind it.
features = read(p / "copy0.fw")
ops = [
    dict(
        op="bind",
        id=c["id"],
        **({"visible": "show"} if c["param"] == "mark_06" else {"tint": "ink", "wrap": True}),
    )
    for c in features["clips"]
    if c["param"] in ("mark_06", "text_02")
]
ops.extend(
    [
        dict(op="variants", rows=[dict(name="净版", show="false", ink="#a5ecff", text_02="LOW TIDE")]),
        dict(op="apply", row=0),
    ]
)
save(p / "visibility.json", ops)
run("edit", p / "copy0.fw", p / "visibility.json", p / "visibility.fw", "--overwrite")
run("preview", p / "visibility.fw", 32, p / "visibility.png", "--overwrite")
pr = read(p / "visibility.fw")
assert len([c for c in pr["clips"] if c.get("slot", {}).get("suppressed")]) == 2
assert any(c["color"].lower() == "#a5ecff" for c in pr["clips"])
# Re-create the isolated desktop fixture with unused alternate assets.
files = ["emblem.png", "flight.mp4", "portrait.mp4", "still.png", "dive.png"]
save(p / "raw-import.json", [dict(op="import", path=str(p / n), append=False) for n in files])
run("edit", p / "flat.fw", p / "raw-import.json", p / "raw.fw", "--overwrite")
