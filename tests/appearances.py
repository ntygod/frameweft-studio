"""Reproducible pick → track → proposal on a single flattened clip. No model or network."""
from pathlib import Path
import json
import os
import subprocess as sp
import sys
import time

import cv2 as cv
import numpy as np

root = Path(__file__).resolve().parents[1]
work = root / ".ai-work" / "appearances"
work.mkdir(parents=True, exist_ok=True)
fw = Path(sys.argv[1]).resolve()
env = dict(os.environ, FRAMEWEFT_DATA=str(work / "data"))
width, height = 960, 540


def run(*args, ops=None):
    data = None if ops is None else json.dumps(ops).encode()
    return json.loads(sp.check_output([fw, *map(str, args)], cwd=work, env=env, input=data))


def movie():
    # One hard cut leaves a graphic in place. A second instance traverses the
    # same shot. A decoy shares the border, and the last shot has a true gap.
    badge = np.full((90, 100, 3), (168, 76, 36), np.uint8)
    cv.rectangle(badge, (1, 1), (98, 88), (236, 220, 192), 4, cv.LINE_AA)
    decoy = badge.copy()
    cv.fillConvexPoly(badge, np.array([(12, 70), (54, 12), (76, 70)]), (76, 194, 245), cv.LINE_AA)
    cv.circle(badge, (76, 30), 10, (202, 241, 215), -1, cv.LINE_AA)
    cv.line(badge, (19, 31), (80, 66), (36, 38, 52), 6, cv.LINE_AA)
    cv.line(badge, (20, 76), (83, 76), (106, 236, 230), 5, cv.LINE_AA)
    film = cv.VideoWriter(str(work / "flat.mp4"), cv.VideoWriter_fourcc(*"mp4v"), 24, (width, height))
    assert film.isOpened()
    truth = []
    for t in range(120):
        shot = t // 30
        color = [(26, 64, 96), (155, 177, 78), (80, 112, 178), (18, 42, 19)][shot]
        im = np.full((height, width, 3), color, np.uint8)
        for j in range(9):
            cv.line(im, (0, 20 + j * 64), (width, j * 72), (110, 132, 125), 3)
        cv.putText(im, f"RELAY {shot:02}", (325, 456), cv.FONT_HERSHEY_DUPLEX, 2, (207, 213, 236), 4, cv.LINE_AA)
        rects = []

        def paste(x, y, scale):
            w, h = round(100 * scale), round(90 * scale)
            im[y:y+h, x:x+w] = cv.resize(badge, (w, h), interpolation=cv.INTER_AREA)
            rects.append([x, y, x + w, y + h])

        if t < 60:
            paste(110, 114, 1)
        if 30 <= t < 60:
            paste(659 + (t - 30) * 3, 235, 0.75)
        if 60 <= t < 90:
            paste(80 + (t - 60) * 2, 295, 1.12 + (t - 60) * 0.01)
            im[86:176, 535:635] = decoy
        if 94 <= t < 104 or t >= 111:
            paste(420 + t - 95, 165, 1)
        truth.append(rects)
        film.write(im)
    film.release()
    run("new", "scene.fw", width, height, 24, "flat.mp4", root / "art/mark.png", "--overwrite")
    return truth


def measure(truth):
    hit = run("pick", "scene.fw", 14, 164, 152)
    rect = hit["candidates"][0]["rect"]
    start = time.perf_counter()
    plan = run("motif", "scene.fw", hit["source"]["id"], 0, len(truth), 14, *rect)
    elapsed = time.perf_counter() - start
    layers = plan["layers"]
    assert hit["candidates"][0]["role"] == "mark"
    assert plan["cuts"] == [0, 30, 60, 90, 120]
    assert len(layers) == 6 and sum(q["enabled"] for q in layers) == 1
    assert sum(q["ambiguous"] for q in layers) == 2
    ious, errors = [], []
    for t, refs in enumerate(truth):
        boxes = []
        for q in layers:
            if q["start"] <= t < q["end"]:
                x, y, w, h = min(q["motion"], key=lambda row: abs(row[0] - t))[1]
                boxes.append([x * width, y * height, (x + w) * width, (y + h) * height])
        assert len(boxes) == len(refs), (t, boxes, refs)
        for box, ref in zip(sorted(boxes), sorted(refs)):
            x, y, r, b = box
            l, u, i, j = ref
            common = max(0, min(r, i) - max(x, l)) * max(0, min(b, j) - max(y, u))
            ious.append(common / ((r - x) * (b - y) + (i - l) * (j - u) - common))
            errors.append(np.abs(np.subtract(box, ref)).mean())
    print(f"{elapsed:.3f}s, {len(ious)} boxes, mean IoU {np.mean(ious):.4f}, mean edge error {np.mean(errors):.3f}px")
    assert min(ious) > 0.9
    for q in layers:
        q["enabled"] = q["start"] in (0, 60)
    effect = run("edit", "scene.fw", "-", "layers.fw", "--overwrite", ops=plan)["effects"][0]
    assert len(effect["after"]) == 2 and effect["ranges"] == [[0, 30], [60, 90]]
    return hit["source"]["id"], rect


def audit(clip, rect):
    path = work / "scene.fw"
    original = path.read_bytes()
    donor = json.loads(original)["clips"][1]["id"]
    with sp.Popen([fw, "mcp", path], stdin=sp.PIPE, stdout=sp.PIPE, env=env) as proc:
        def rpc(method, params, notify=False):
            req = dict(jsonrpc="2.0", method=method, params=params)
            if not notify:
                req["id"] = 1
            proc.stdin.write(json.dumps(req).encode() + b"\n")
            proc.stdin.flush()
            if not notify:
                return json.loads(proc.stdout.readline())["result"]

        def call(name, **args):
            reply = rpc("tools/call", dict(name=name, arguments=args))
            assert not reply.get("isError"), reply["content"][0]
            return reply["structuredContent"]

        rpc("initialize", dict(protocolVersion="2025-11-25", capabilities={}, clientInfo=dict(name="audit", version="1")))
        rpc("notifications/initialized", {}, True)
        found = call("find_appearances", id=clip, frame=14, rect=rect)
        selected = [q["number"] for q in found["items"] if q["start"] in (0, 60)]
        draft = call("draft_appearances", base=found["base"], plan=found["plan"], include=selected,
                     intent="Replace two approved occurrences", replacement=donor)["draft"]
        issues = call("quality_report", draft=draft)["items"]
        assert sorted(i["range"] for i in issues if i["code"] == "plate_estimated") == [[0, 30], [60, 90]]
        for t in (0, 14, 29, 30, 47, 59, 60, 65, 77, 89, 90, 99, 119, 135):
            delta = call("audit_frame", draft=draft, frame=t)["delta"]
            expected = t < 30 or 60 <= t < 90
            assert bool(delta["pixels"]) == expected, (t, delta)
            if expected:
                assert delta["rect"][2] < 350, delta

        # No text catalog or recognition service. A single source can host
        # two independent lettering corrections that the editor reviews apart.
        edits = []
        for shot in (0, 2):
            t = shot * 30 + 14
            pick = call("pick_object", frame=t, point=[350, 435])["candidates"][0]
            assert pick["role"] == "text"
            visit = call("text_span", id=clip, frame=t, rect=pick["rect"])
            assert [visit["start"], visit["end"]] == [shot * 30, shot * 30 + 30]
            edits.append(dict(op="patch", id=clip, t=t, start=visit["start"], end=visit["end"],
                              rect=pick["rect"], original=f"RELAY {shot:02}", text=f"TAKE {shot:02}",
                              fitStyle=True, projected=True))
        result = call("draft_proposal", base=found["base"], intent="Rename selected titles", ops=edits)
        assert len(result["groups"]) == 2
        second = [result["groups"][1]["id"]]
        for t, changed in [(14, False), (59, False), (74, True), (90, False)]:
            delta = call("audit_frame", draft=result["draft"], frame=t, groups=second)["delta"]
            assert bool(delta["pixels"]) == changed, (t, delta)
        assert call("project_info")["base"] == found["base"]
        assert path.read_bytes() == original
    print("Audited linked graphics, isolated title review, unselected shots, gap and donor. No project write.")


if __name__ == "__main__":
    audit(*measure(movie()))
