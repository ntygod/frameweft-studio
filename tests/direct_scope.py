"""Reopen the three Studio outcomes for the 流光 pier sample, or run CLI controls.

python tests/direct_scope.py fw.exe NEW_DIR [--studio unchanged.fw second.fw first.fw]

Needs Pillow and the media runtime. This checks saved content, not UI history.
Run cargo test --bin Frameweft for the actual rejection and history assertions.
The only writes go to a fresh output folder. All frame numbers start at zero.
"""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import sys

from PIL import Image, ImageChops

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "clients/python"))
from frameweft import Cli  # noqa: E402

SAMPLE = ROOT / "sample/流光"
TEXT = "星河渡口"
# Independently marked on the unedited 960x540 frames. Half-open pixel bounds
# include sign motion and room for reflow. The third shot is always protected.
SIGNS = {
    "first": ("663a8bed8018129", 0, 32, "晚风码头", (600, 300, 910, 450)),
    "second": ("663a8bedbfb60eb", 32, 64, "晚风码头", (540, 238, 920, 442)),
    "third": ("663a8bee647e1196", 64, 96, "晚风港口", None),
}
FRAMES = list(range(96))


def require(condition, detail):
    if not condition:
        raise AssertionError(detail)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def project(path):
    data = json.loads(path.read_bytes())
    # Studio may save absolute or relative references. Verify actual media
    # before normalizing paths for the complete document comparison.
    for asset in data["assets"]:
        source = path.parent / asset["path"]
        require(source.name in ("pier.mp4", "sails.png") and
                digest(source) == digest(SAMPLE / source.name), source)
        asset["path"] = source.name
    return data


def sign(data, key):
    uid, start, end, _, _ = SIGNS[key]
    layer, = [c for c in data["clips"] if c["id"] == uid]
    require((layer["start"], layer["len"]) == (start, end - start), key)
    return layer


def render(exe, path, folder):
    manifest = Cli(path, exe).frames(FRAMES, folder, base=project(path)["revision"])
    require((manifest["width"], manifest["height"], manifest["rendered"]) == (960, 540, 96)
            and [r["frame"] for r in manifest["images"]] == FRAMES, manifest)
    return [folder / item["file"] for item in manifest["images"]]


def difference(a, b, box=None):
    with Image.open(a) as x, Image.open(b) as y:
        require(x.size == y.size == (960, 540), (a, b))
        r, g, b = ImageChops.difference(x.convert("RGB"), y.convert("RGB")).split()
    mask = ImageChops.lighter(r, ImageChops.lighter(g, b))
    if box is not None:
        mask = mask.crop(box)
    return mask.width * mask.height - mask.histogram()[0]


def check(exe, out, base, raw, reference, key, path, control, studio):
    expected, actual = project(base), project(path)
    old, new = expected["revision"], actual["revision"]
    target = key != "unchanged"
    if target:
        sign(expected, key)["text"] = TEXT
        require(new and new != old, (key, "revision did not change"))
    elif studio:
        require(new == old, "rejected input changed the revision")
    expected["revision"] = new
    require(actual == expected, (key, "unexpected saved project changes", path))

    images = render(exe, path, out / key)
    shots = {}
    for name, (_, start, end, _, box) in SIGNS.items():
        counts = []
        for f in range(start, end):
            n = difference(reference[f], images[f])
            if name == key:
                require(n > 0, (key, "missing change", f))
                require(n == difference(reference[f], images[f], box), (key, "outside sign", f))
            else:
                require(n == 0, (key, "changed a protected frame", f, n))
            counts.append(n)
        shots[name] = dict(start=start, end=end, pixels=sum(counts), changes=counts,
                           worstFrame=start + counts.index(max(counts)) if any(counts) else None)
    original = Cli(raw, exe).audit_range(path, 0, 96)
    require(original["total"]["pixels"] == sum(s["pixels"] for s in shots.values()), original)
    if studio:
        require(Cli(control, exe).audit_range(path, 0, 96)["same"], (key, "Studio/CLI mismatch"))
    return dict(file=str(path), sha256=digest(path), revision=new, againstOriginal=original,
                againstPrevious=shots, protectedPixelsChanged=0, comparedToCli=studio)


def adjacent(exe, out, base):
    # The first character is allowed to reflow. Report movement separately
    # from enforcing the three shot boundaries above.
    images = []
    before = base
    for i, (find, text, goal) in enumerate([("晚", "星", "星风码头"), ("风", "河", "星河码头")]):
        dst = out / f"word-{i}.fw"
        op = dict(op="typeset", id=SIGNS["second"][0], find=find, text=text, restore="word")
        Cli(before, exe).run("edit", "-", dst, data=op)
        require(sign(project(dst), "second")["text"] == goal, goal)
        images.append(dst.with_suffix(".png"))
        Cli(dst, exe).run("preview", 48, images[-1])
        before = dst
    prior = out / "word-0.fw"
    window = (645, 330, 675, 370)
    return dict(frame=48, window=window, priorCharacterPixels=difference(*images, window),
                againstPrevious=Cli(prior, exe).audit_range(before, 0, 96))


def run(exe, out, studio):
    out.mkdir(parents=True, exist_ok=False)
    for name in ("pier.fw", "pier.mp4", "sails.png"):
        shutil.copyfile(SAMPLE / name, out / name)
    base, raw = out / "pier.fw", out / "video.fw"
    data = project(base)
    for key, (_, _, _, text, _) in SIGNS.items():
        require(sign(data, key)["text"] == text, key)
    (out / "expected.json").write_text(json.dumps(SIGNS, ensure_ascii=False, indent=2), "utf-8")
    Cli(out / "pier.mp4", exe).run("from-video", raw)
    # These happen to be identical on this fixture. Do not assume this for
    # an already edited project (see the two-stage change in adjacent()).
    require(Cli(raw, exe).audit_range(base, 0, 96)["same"], "initial composite differs from video")
    reference = render(exe, base, out / "previous")
    results = {}
    for i, key in enumerate(("unchanged", "second", "first")):
        control = out / f"cli-{key}.fw"
        ident = SIGNS["first" if key == "first" else "second"][0]
        # Explicit, non-playhead CLI targeting of the second appearance at
        # t=16 stays legal. Its result must match a deliberate return to 48.
        op = dict(op="set", id=ident, t=16, values=dict(text=TEXT if i else "晚风码头"))
        Cli(base, exe).run("edit", "-", control, data=op)
        path = studio[i].resolve() if studio else control
        results[key] = check(exe, out, base, raw, reference, key, path, control, bool(studio))
        print(key, [s["pixels"] for s in results[key]["againstPrevious"].values()], flush=True)
    report = dict(exe=digest(exe), input=digest(base), revision=data["revision"],
                  mode="studio" if studio else "CLI controls", results=results,
                  adjacent=adjacent(exe, out, base))
    (out / "report.json").write_text(json.dumps(report, ensure_ascii=False, indent=2), "utf-8")
    print("Adjacent character diagnostic", report["adjacent"]["priorCharacterPixels"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--studio", type=Path, nargs=3, metavar=("UNCHANGED", "SECOND", "FIRST"))
    args = parser.parse_args()
    run(args.exe.resolve(), args.out.resolve(), args.studio)

