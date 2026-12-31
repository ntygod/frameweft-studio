"""Strict checklist regression: one real proposal, two composited controls, one bounded host."""
import json
import os
import sys
from pathlib import Path
from tempfile import mkdtemp

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "clients/python"))
from frameweft import Cli, FrameweftError, Session, TASK


def rejected(fn, *args, **kw):
    try:
        fn(*args, **kw)
    except FrameweftError:
        return
    raise AssertionError(f"unexpectedly accepted {fn.__name__}")


def main():
    exe = Path(sys.argv[1]).resolve()
    work = Path(os.environ.get("FRAMEWEFT_STUDIO_WORK", ROOT / ".ai-work/studio-tests"))
    work.mkdir(parents=True, exist_ok=True)
    out = Path(mkdtemp(prefix="proof-", dir=work))
    os.environ.update(FRAMEWEFT_DATA=str(out / "data"), FRAMEWEFT_FFMPEG_DIR=str(exe.parent / "bin"),
                      TEMP=str(out), TMP=str(out))
    project = ROOT / "sample/海岸手记/headlines.fw"
    cli = Cli(project, exe)
    task = json.loads((ROOT / "examples/studio/headlines-task.json").read_bytes())
    req = task["requirements"]
    a, b = req["targets"]
    first = dict(targets=[a["id"]])
    no_third = dict(task, candidate=first)
    failed = cli.workflow(no_third, out / "no.fwp")
    assert failed["status"] == "blocked" and not (out / "no.fwp").exists()
    assert any(x["code"] == "missing_plan" and x["frame"] == 74 for x in failed["issues"])
    assert failed["task"]["requirements"] == req
    op = dict(op="set", id=a["id"], values=a["values"])
    dropped = cli.workflow(dict(task, candidate=dict(targets=[a["id"], b["id"]], ops=[op])))
    assert {i["code"] for i in dropped["issues"]} == {"missed", "missing_pixels"}
    fixed = cli.workflow(no_third, out / "titles.fwp", repair=True)
    assert fixed["status"] == "ready" and fixed["requirementKey"] == failed["requirementKey"]
    assert all(t["proofs"] and all(p["pixels"] > 0 for p in t["proofs"]) for t in fixed["targets"])
    assert cli.check(task, out / "titles.fwp", ["g1"])["canAcceptSelection"]
    partial = cli.workflow(dict(task, requirements=dict(req, checks=[{"frame": 14}, {"frame": 14}]), budget=1))
    assert partial["uniqueFrames"] == 1 and partial["ruleCount"] == 2
    assert partial["scopeCoverage"] == dict(checked=1, total=120, complete=False, untested=[[0, 14], [15, 120]])
    assert partial["status"] == "review" and partial["targets"][1]["unchecked"] == [[60, 90]]
    assert partial["targets"][0]["sampleCount"] == 1
    assert cli.workflow(dict(task, requirements=dict(req, source="inferred")))["status"] == "review"
    print("PASS omitted plan, execution, repair, evidence, budget & selective review")
    with Session(project, exe, outbox=out) as host:
        key = host.bind_task(task)
        rejected(host.bind_task, task)
        assert host.review_task(key, first)["status"] == "blocked"
        ready = host.review_task(key)
        checked = host.review_task(key, draft=ready["draft"])
        assert checked["status"] == "ready" and checked["cost"]["reusedFrames"] > 0
        subset = host.review_task(key, draft=ready["draft"], groups=["g1"])
        assert subset["status"] == "blocked" and subset["cost"]["reusedFrames"] > 0
        rejected(host.submit, ready["draft"])
        assert host.review_task(key, draft=ready["draft"])["status"] == "ready"
        assert host.submit(ready["draft"])["status"] == "pending_review"
        rejected(host.submit, ready["draft"])
        print("PASS MCP subset cannot submit, incremental recheck", subset["cost"])
    with Session(project, exe, window=(0, 30)) as host:
        rejected(host.bind_task, task)
        local = dict(schema=TASK, requirements=dict(req, scope=[0, 30], intent="仅第一张", preserve=[],
                                                   targets=[a], checks=[req["checks"][0]]))
        key = host.bind_task(local)
        rejected(host.review_task, key, probes=[74])
        rejected(host.review_task, key, dict(targets=[b["id"]]))
        result = host.review_task(key, all_frames=True)
        assert result["scopeCoverage"] == dict(checked=30, total=30, complete=True, untested=[])
        assert result["ok"] and len(result["targets"]) == 1
        assert not set(result) & {"task", "intent", "replay", "requirementKey"}
        assert b["id"] not in str(result) and "暗 流" not in str(result)
        print("PASS restricted report without full task or external target")
    scene = project.with_name("scene.fw")
    source = json.loads(scene.read_bytes())
    for asset in source["assets"]:
        asset["path"] = str(scene.parent / asset["path"])
    source["clips"][0].update(x=960, track=3, len=8)
    source["clips"].extend(dict(id=k, kind="text", start=0, len=8, track=i, x=x, y=270, width=300,
                                size=42, font="Arial", text="HELLO " + v)
                           for i, (k, x, v) in enumerate([("left", 215, "A"), ("right", 720, "B")], 1))
    source["tracks"] = max(source["tracks"], 3)
    path = out / "cover.fw"
    goal = dict(schema=TASK, requirements=dict(version=1, base=source["revision"], scope=[0, 8],
        source="selection", intent="左右文字", targets=[dict(id=k, values=dict(text="WORLD "+s))
        for k, s in [("left", "A"), ("right", "B")]], checks=[dict(frame=f) for f in (0, 3, 7)]))
    for covered in (True, False):
        source["clips"][0]["hidden"] = not covered
        path.write_text(json.dumps(source), encoding="utf-8")
        result = Cli(path, exe).workflow(goal)
        assert result["status"] == ("review" if covered else "ready"), result
        left, right = result["targets"]
        assert all(q["pixels"] > 0 for q in left["proofs"])
        assert all((q["pixels"] == 0) == covered for q in right["proofs"])
        print("PASS composite covered", covered, [t["proofs"][0]["pixels"] for t in (left, right)])
    # A one-frame foreground can be missed by a short initial sample.
    # Asking to look again must not erase a negative result.
    source["clips"][0].update(start=4, len=1, hidden=False)
    path.write_text(json.dumps(source), encoding="utf-8")
    goal["budget"] = 3
    with Session(path, exe, outbox=out) as host:
        key = host.bind_task(goal)
        brief = host.review_task(key)
        assert brief["status"] == "ready"
        assert brief["scopeCoverage"]["checked"] == 3
        at = host.review_task(key, draft=brief["draft"], all_frames=True)
        assert at["status"] == "review" and at["risks"][0]["code"] == "no_contribution"
        again = host.review_task(key, draft=brief["draft"], budget=1, probes=[2])
        assert again["status"] == "review" and again["budget"] == 3
        assert {p["frame"] for p in again["targets"][1]["proofs"]} == set(range(8))
        assert again["scopeCoverage"]["complete"]
        rejected(host.submit, brief["draft"])
    # The reverse case: probing a visible frame must not replace
    # an automatically sampled occluded frame.
    source["clips"][0].update(start=3, len=1, hidden=False)
    path.write_text(json.dumps(source), encoding="utf-8")
    one = dict(goal, requirements=dict(goal["requirements"], checks=[]), budget=1)
    assert Cli(path, exe).workflow(one)["status"] == "review"
    plus = Cli(path, exe).workflow(dict(one, probes=[2]))
    assert plus["status"] == "review" and plus["uniqueFrames"] == 2
    print("PASS additive coverage and retained probes")
    # A shorter second guard can protect a different area. It must be
    # sampled even when its owner is omitted from the selected group.
    source["clips"][0].update(start=2, len=4, hidden=False)
    path.write_text(json.dumps(source), encoding="utf-8")
    app = Cli(path, exe)
    goal["budget"] = 1
    guards = goal["requirements"]["foreground"] = [dict(id="right", range=[2,6], area=[.5,0,.5,1])]
    pair = out/"pair.fwp"
    assert app.workflow(goal, pair)["status"] == "ready"
    assert app.check(goal, pair, ["g1"])["canAcceptSelection"]
    guards.append(dict(id="right", range=[4,5], area=[0,0,1,1]))
    for result in (app.workflow(goal), app.check(goal, pair, ["g1"])):
        assert result["status"] == "blocked" and not result["canAcceptSelection"]
        assert result["uniqueFrames"] == 8
        assert any(i["code"] == "foreground_changed" and i["frame"] == 4 for i in result["issues"])
    print("PASS nested guards in full and partial selections")
    mixed = project.with_name("mixed.fw")
    todo = json.loads((ROOT / "examples/studio/mixed-task.json").read_bytes())
    title, mark = todo["requirements"]["targets"]
    with Session(mixed, exe) as host:
        info = host.call("project_info")
        assert mark["values"]["replacement"] in {item["id"] for item in info["images"]}
        assert "glass.png" not in str(info)
        key = host.bind_task(todo)
        ready = host.review_task(key)
        assert ready["ok"] and len(ready["groups"]) == 2
        assert all(t["proofs"][0]["pixels"] for t in ready["targets"])
        half = host.review_task(key, draft=ready["draft"], groups=["g1"])
        assert half["status"] == "blocked" and half["canAcceptSelection"]
    with Session(mixed, exe, window=(0, 120)) as host:
        info = host.call("project_info")
        assert "images" not in info and mark["before"]["replacement"] not in str(info)
        rejected(host.bind_task, todo)
    source = json.loads(mixed.read_bytes())
    for a in source["assets"]:
        a["path"] = str(mixed.parent / a["path"])
    # A duplicate of the original video covers the graphic, above the title.
    source["tracks"] = 5
    source["clips"].append(dict(source["clips"][0], id="upper", track=4, y=-45))
    path = out / "mixed-cover.fw"
    path.write_text(json.dumps(source), encoding="utf-8")
    report = Cli(path, exe).workflow(todo)
    left, right = report["targets"]
    assert report["status"] == "review" and not report["ok"]
    assert left["id"] == title["id"] and all(x["pixels"] for x in left["proofs"])
    assert right["kind"] == "graphic" and all(x["pixels"] == 0 for x in right["proofs"])
    print("PASS mixed title and image, limited scope, independent visibility")
    print("PASS task flow", out)


if __name__ == "__main__":
    main()
