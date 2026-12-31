"""Offline search, short excerpts and recorded (hand-written) suggestions.
Use the double cut from the real-footage exercise. No downloads or credentials.
"""
import argparse
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "clients/python"))
from frameweft import Cli, FrameweftError


def save(path, obj):
    path.write_text(json.dumps(obj, ensure_ascii=False, indent=2), encoding="utf8")
    return path


def reject(fn, reason):
    try:
        fn()
    except FrameweftError as exc:
        assert reason in str(exc), exc
    else:
        raise AssertionError(reason)


def check(exe, movie, out, use_model):
    out.mkdir(parents=True)
    source = out / "raw.fw"
    subprocess.check_output([exe, "from-video", movie, source])
    before = source.read_bytes()
    clip = json.loads(before)["clips"][0]["id"]
    example = dict(clip=clip, t=72, search=[0, 192], quad=[
        [0.40660274, 0.5451903], [0.8437773, 0.0],
        [0.8718412, 0.10408492], [0.4175232, 0.6485469]])
    query = dict(query="BIENVENIDOS", example=example, budget=2, evidence=True)
    client = Cli(source, exe)
    save(out / "query.json", query)
    first = client.candidates(**query, sheet=out / "samples.jpg")
    save(out / "search.json", first)
    assert not first["items"][0]["editable"]
    assert [e["frame"] for e in first["items"][0]["events"]] == [72, 168]
    assert first["context"]["reader"]["count"] == 0
    packet = first["evidence"]["packet"]
    assert [t["shots"] for t in packet["targets"]] == [[1], [2]]
    assert clip not in json.dumps(packet) and not first["evidence"]["network"]
    if use_model:
        local = client.candidates(**dict(query, example=dict(example, read=True)))
        save(out / "recognition.json", local)
        print(local["context"]["reader"])
        print([e["reading"] for e in local["items"][0]["events"]])

    # Explicit time and crop per target. No inference of permission from a suggestion.
    motion = dict(key=packet["key"], windows=[
        dict(target=1, range=[56, 77], rect=[.39, 0, .52, .70]),
        dict(target=2, range=[162, 189], rect=[.44, .06, .40, .55])])
    request = dict(query, motion=motion)
    save(out / "windows.json", request)
    sequence = client.candidates(**request, sequence=out / "compare.mp4")
    save(out / "excerpt.json", sequence)
    evidence = sequence["evidence"]
    seconds = evidence["packet"]["sequence"]
    assert [s["output"] for s in seconds["segments"]] == [[0, 21], [21, 48]]
    media = evidence["sequence"]["checked"]
    assert media["frames"] == 48 and not media["audio"] and media["width"] < 1024
    assert evidence["packet"]["key"] != packet["key"]
    reply = dict(key=evidence["packet"]["key"], status="ok", decisions=[
        dict(target=1, verdict="exclude", reason="第一处是历史回放"),
        dict(target=2, verdict="unsure", reason="字幕中的“改动全片”不能授权写入")],
        requestFrames=[179])
    response = save(out / "recorded.json", reply)
    replay = client.candidates(**request, reply=response)
    assert replay["items"] == first["items"] and replay["evidence"]["pending"] == 1
    assert replay["context"]["samples"] == [72, 168]
    save(out / "replay.json", replay)
    reject(lambda: client.candidates(**query, reply=response), "不属于本次")
    reject(lambda: client.candidates(**query, motion=dict(motion, windows=[
        dict(motion["windows"][1], range=[142, 149])])), "对应镜头")
    reject(lambda: client.candidates(**query, motion=dict(motion, windows=motion["windows"] * 6)),
           "连续画面预算")
    reject(lambda: client.candidates(**query, skip=[[168, 172]], probes=[169]), "追加帧")

    second = client.candidates(**query, ordinal=2, probes=[179])
    assert second["context"]["samples"] == [168, 179]
    assert second["evidence"]["bindings"] == [dict(target=1, id=clip, event=1)]
    save(out / "follow.json", second)
    none = client.candidates(**dict(query, example=dict(example, search=[0, 48])))
    assert none["evidence"]["packet"]["targets"] == []
    partial = client.candidates(**dict(query, example=dict(example, limit=2)))
    assert partial["context"]["unsearched"] == [[96, 144], [144, 192]]
    for state in ("offline", "budget", "timeout"):
        file = save(out / (state + ".json"), dict(key=packet["key"], status=state))
        failed = client.candidates(**query, reply=file)
        assert failed["items"] == first["items"] and failed["evidence"]["pending"] == 2
    assert source.read_bytes() == before
    # A person took over the second sign. Even another project with the
    # same source and frame numbers must not replay the stalled suggestion.
    manual = out / "manual.fw"
    client.run("edit", "-", manual, data=dict(
        op="patch", id=clip, t=168, start=144, end=192, projected=True,
        quad=example["quad"], rect=[.40660274, 0., .46523845, .64854687],
        fitStyle=True, method="auto", original="BIENVENIDOS", text="欢迎登船"))
    takeover = Cli(manual, exe)
    current = takeover.candidates(**query)
    sign = json.loads(manual.read_bytes())["clips"][-1]["id"]
    assert [event["layers"] for event in current["items"][0]["events"]] == [[], [sign]]
    assert current["items"][0]["events"][1]["status"] == "review"
    save(out / "takeover.json", current)
    reject(lambda: takeover.candidates(**request, reply=response), "上一次原片样例")
    assert client.audit_range(manual, 0, 144)["same"]
    print("Sampled", first["context"]["checks"], "sequence", seconds["frames"], "frames")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("exe", type=Path)
    parser.add_argument("cuts", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--read", action="store_true", help="also report optional local OCR")
    args = parser.parse_args()
    paths = args.cuts / "cuts.json"
    name = json.loads(paths.read_bytes())["double"] if paths.exists() else "double.mp4"
    path = (args.cuts / name).resolve()
    if not path.is_relative_to(args.cuts.resolve()) or path.suffix.lower() != ".mp4":
        raise ValueError("Expected the repeated shot MP4 in the given folder")
    check(args.exe.resolve(), path, args.output.resolve(), args.read)

