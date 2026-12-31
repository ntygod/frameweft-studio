"""Real recut and handoff, using local silent footage. See docs/Editions.md.

Python 3.10+, Windows fw.exe. No model, network, credentials or third-party
Python modules. The summary is a receipt for the decisions below, not a visual
rating. All inputs are read-only. Use a new output directory for each run.
"""
from argparse import ArgumentParser
from copy import deepcopy
from pathlib import Path
import json
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "clients/python"))
from frameweft import Cli, FrameweftError  # noqa: E402


def read(path):
    return json.loads(path.read_bytes())


def save(path, value):
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False), encoding="utf-8")


# Local sources are the Nocturne, El Fuente and Meridian handoff projects.
# Trim in their own 24 fps clocks. No soundtrack is included in the recuts.
def make_cut(exe, kit, output, order, vertical=False):
    inputs, filters = [], []
    for i, key in enumerate(order):
        project = next(kit.glob(f"0{'ABC'.index(key)+1}-*/project.fw"))
        inputs.extend(["-i", project.parent / read(project)["assets"][0]["path"]])
        first = {"A": 24, "B": 0, "C": 56}[key]
        filters.append(
            f"[{i}:v]trim=start_frame={first}:end_frame={first+48},setpts=PTS-STARTPTS,"
            f"scale=-2:540,pad=1024:540:(ow-iw)/2:(oh-ih)/2,setsar=1[k{i}]")
    join = "".join(f"[k{i}]" for i in range(len(order))) + f"concat=n={len(order)}:v=1:a=0"
    if vertical:
        join += ",scale=576:304,pad=576:1024:(ow-iw)/2:(oh-ih)/2,setsar=1"
    subprocess.run([exe.parent / "bin/ffmpeg.exe", "-loglevel", "error", *inputs,
                    "-filter_complex", ";".join(filters + [join + "[out]"]),
                    "-map", "[out]", "-an", "-r", "24", "-c:v", "libx264", "-crf", "15",
                    "-pix_fmt", "yuv420p", "-n", output], check=True)


def previous(exe, work):
    path = work / "source.fw"
    first = read(path)["clips"][0]["id"]
    actions = [
        dict(op="text", t=0, len=48, track=2, text="NIGHT"),
        dict(op="set", id="$last", values=dict(
            x=300, y=240, font="Cinzel", width=350, size=51, color="#ffffff")),
        dict(op="patch", id=first, t=72, start=48, end=96, projected=True,
             quad=[[0.40660274, 0.5451903], [0.8437773, 0.0],
                   [0.8718412, 0.10408492], [0.4175232, 0.6485469]],
             rect=[0.40660274, 0., 0.46523845, 0.64854687], fitStyle=True, method="auto",
             original="BIENVENIDOS", text="欢迎登船"),
        dict(op="patch", id=first, t=121, start=96, end=144, fitStyle=True, repair="detail",
             rect=[0.32080077, 0.76166668, 0.35933595, 0.14666664],
             original="Los Angeles 1947", text="洛杉矶 1947"),
    ]
    old = work / "previous.fw"
    Cli(path, exe).run("edit", "-", old, data=actions)
    return old


def revisions(exe, work, old, name):
    folder = work / name
    folder.mkdir()
    new = work / (name + ".fw")
    client = Cli(new, exe)
    survey = client.recut(old)
    save(folder / "survey.json", survey)
    title, sign, city = survey["rows"]
    chosen = [144, 192] if name == "double" else [48, 96]
    options = [s["newRange"] for s in sign["options"]]
    assert chosen in options, options
    initial = deepcopy(survey["request"])
    choices = initial["decisions"]
    key = sign["id"]
    choices[key] = dict(action="inherit", text="欢迎登船")
    if name == "double":
        assert [48, 96] in options and sign["status"] == "review"
        choices[key]["candidate"] = options.index(chosen)
    elif name == "remix":
        choices[title["id"]] = dict(action="inherit", text="AFTER DARK")
        choices[city["id"]] = dict(action="inherit", text="洛杉矶 1947",
                                   range=city["range"], rect=city["rect"])
    else:
        assert title["status"] == "deleted", title
    short, long = deepcopy(initial), deepcopy(initial)
    short["decisions"][key]["text"] = "欢迎上船"
    long["decisions"][key]["text"] = "WELCOME ABOARD THE MORNING SERVICE"
    if name == "remix":
        long["decisions"][title["id"]]["text"] = "PLEASE JOIN US AT THE EVENING PERFORMANCE"
        long["decisions"][city["id"]]["text"] = "LOS ANGELES IN THE WINTER OF 1947"
    requests = [initial, short, long]
    if name == "double":
        wrong = deepcopy(short)
        wrong["decisions"][key].update(range=[48, 96], at=72)
        requests.append(wrong)
    if name == "remix":
        anchor = deepcopy(long)
        anchor["decisions"][key]["at"] = 73
        requests.append(anchor)
    save(folder / "requests.json", requests)
    trials = client.recut_trials(old, requests)
    save(folder / "previews.json", trials)
    assert all(t["summary"]["retry"] == 0 for t in trials[:3])
    assert all(t["rows"][1]["range"] == chosen for t in trials[:3])
    assert key not in trials[0]["reusedLayers"]
    assert trials[1]["rewordedLayers"] == [key]
    assert trials[1]["rows"][1]["proof"]["requirements"]["selection"]["goal"]["text"] == "欢迎上船"
    assert trials[0]["token"] != trials[1]["token"]
    if name == "double":
        assert not trials[3]["changed"] and trials[3]["rows"][1]["status"] == "retry"
        wrong_out = folder / "wrong.fw"
        try:
            client.recut(old, short, output=wrong_out, accept=trials[0]["token"])
        except FrameweftError as err:
            assert "重新确认" in str(err), str(err)
        else:
            raise AssertionError("Accepted another wording's preview")
        assert not wrong_out.exists()
    if name == "remix":
        assert key not in trials[3]["reusedLayers"]
        assert city["id"] in trials[3]["reusedLayers"]
        layout = trials[2]["rows"][0]["proof"]["layout"]
        assert layout["samples"][0]["size"] < 25
        assert any(o["balanceLines"] == 2 for o in layout["alternatives"])
    project = folder / "second.fw"
    saved = client.recut(old, short, output=project, accept=trials[1]["token"])
    save(folder / "accepted.json", saved)
    assert saved["preview"]["token"] == trials[1]["token"]
    if name != "double":
        client.recut(old, long, output=folder / "long.fw", accept=trials[2]["token"])
        if name == "remix":
            alternate = deepcopy(long)
            alternate["decisions"][title["id"]]["balanceLines"] = 3
            preview = client.recut(old, alternate)["preview"]
            actual = preview["rows"][0]["proof"]["layout"]["samples"][0]
            assert actual["lines"] == 3 and actual["size"] > 35
            wrapped = folder / "wrapped.fw"
            client.recut(old, alternate, output=wrapped, accept=preview["token"])
            difference = Cli(folder / "long.fw", exe).audit_range(wrapped, 0, 144)
            save(folder / "wrap-audit.json", difference)
            assert difference["total"]["first"] == 96 and difference["total"]["last"] == 143
    else:
        # Every frame of the first occurrence and both other shots must survive.
        receipt = client.audit_range(project, 0, 192)
        save(folder / "audit.json", receipt)
        changes = receipt["total"]
        assert (changes["first"], changes["last"], changes["changedFrames"]) == (144, 191, 48)
        continue_after_edit(exe, old, folder, project, saved)
    return {name: {"ranges": options, "chosen": chosen,
                   "previewMs": [round(t["elapsedMs"]) for t in trials],
                   "checks": [t["rows"][1].get("work") for t in trials]}}


def continue_after_edit(exe, old, folder, accepted, receipt):
    """Keep a hand-edited second sign, add just the title, and catch a lost link."""
    title, sign, city = (row["id"] for row in receipt["rows"])
    key = receipt["resume"]["decisions"][sign]["existing"]
    revised = folder / "revised.fw"
    Cli(accepted, exe).run("edit", "-", revised, data=dict(
        op="surfaceArt", id=key, t=168, values=dict(text="请您登船", tracking=11)))
    cli = Cli(revised, exe)
    linked = cli.recut_after(old, accepted, receipt)
    save(folder / "continued.json", linked)
    assert linked["continuation"]["edited"][0]["current"] == "请您登船"
    request = linked["request"]
    assert request["decisions"][sign]["action"] == "keep"
    assert not cli.recut(old, request)["preview"]["changed"]
    request["decisions"][title] = dict(action="inherit", text="NOCTURNE · 夜曲")
    request["decisions"][city] = dict(action="skip")
    final = folder / "title.fw"
    preview = cli.recut(old, request)["preview"]
    assert preview["summary"]["applied"] == 1
    approved = cli.recut(old, request, output=final, accept=preview["token"])
    save(folder / "title-receipt.json", approved)

    def board(path):
        return next(c for c in read(path)["clips"] if c["id"] == key)

    assert board(revised) == board(final)
    audit = cli.audit_range(final, 0, 192)
    save(folder / "title-audit.json", audit)
    delta = audit["total"]
    assert (delta["first"], delta["last"], delta["changedFrames"]) == (96, 143, 48)
    removed = folder / "removed.fw"
    cli.run("edit", "-", removed, data=dict(op="delete", id=key))
    lost = Cli(removed, exe).recut_after(old, accepted, receipt)
    assert sign in lost["continuation"]["pending"]
    assert lost["request"]["decisions"][sign]["action"] == "pending"


def measure_trim(exe, work, name):
    """Count strong red and green trim in the input, before seeing either edit."""
    import cv2
    import numpy as np

    def frame(path):
        return cv2.imdecode(np.fromfile(str(path), np.uint8), 1).astype(np.int16)

    folder = work / name
    before = folder / "before"
    times = list(range(48, 96))
    Cli(work / f"{name}.fw", exe).frames(times, before)
    results = {}
    for version in ("second", "long"):
        after = folder / f"{version}-frames"
        Cli(folder / f"{version}.fw", exe).frames(times, after)
        totals = {rail: dict(samples=0, changed=0, strong=0) for rail in ("green", "red")}
        for t in times:
            file = f"{t:08}.png"
            original = frame(before / file)
            h, w = original.shape[:2]
            x = (np.arange(w)[None, :] + .5) * 1024 / w
            y = (np.arange(h)[:, None] + .5 - (h - 304) / 2) * 540 / 304 if h == 1024 else (
                np.arange(h)[:, None] + .5)
            line = y + .65 * (x - 675)
            rail = (x >= 466) & (x < 837)
            b, g, r = original.transpose(2, 0, 1)
            masks = {
                "green": rail & (abs(line - 134) <= 21) & (g - r > 41) & (g > b - 6),
                "red": rail & (abs(line - 181) <= 19) & (r - g > 62) & (r - b > 30),
            }
            diff = np.abs(frame(after / file) - original).max(axis=2)
            for key, mask in masks.items():
                values = diff[mask]
                totals[key]["samples"] += int(values.size)
                totals[key]["changed"] += int(np.count_nonzero(values))
                totals[key]["strong"] += int(np.count_nonzero(values >= 16))
        results[version] = totals
    save(folder / "trim.json", results)
    print(name, results, flush=True)


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--trim", action="store_true", help="measure selected rail pixels with NumPy and OpenCV")
    src = parser.add_mutually_exclusive_group(required=True)
    src.add_argument("--kit", type=Path, help="Studio-Projects with its three local collections")
    src.add_argument("--cuts", type=Path, help="source, remix, double and tall MP4s from this exercise")
    args = parser.parse_args()
    exe, work = args.exe.resolve(), args.output.resolve()
    work.mkdir(parents=True)
    paths = (read(args.cuts / "cuts.json")
             if args.cuts and (args.cuts / "cuts.json").is_file() else {})
    for name, order in [("source", "ABC"), ("remix", "CBA"), ("double", "CBAB"), ("tall", "CB")]:
        target = work / (name + ".mp4")
        if args.kit:
            make_cut(exe, args.kit, target, order, name == "tall")
        else:
            source = (args.cuts / paths.get(name, target.name)).resolve()
            if not source.is_relative_to(args.cuts.resolve()) or source.suffix.lower() != ".mp4":
                raise ValueError(f"Expected a local MP4 in {args.cuts}")
            shutil.copyfile(source, target)
        Cli(target, exe).run("from-video", target.with_suffix(".fw"))
    old = previous(exe, work)
    summary = {}
    for name in ("double", "tall", "remix"):
        summary.update(revisions(exe, work, old, name))
        print(name, summary[name]["previewMs"], flush=True)
    save(work / "summary.json", summary)
    if args.trim:
        for name in ("tall", "remix"):
            measure_trim(exe, work, name)


if __name__ == "__main__":
    main()

