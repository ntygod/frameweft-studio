"""Exercise task review against the shipped title cards using the actual CLI, MCP and compositor."""
import json
import os
import subprocess
import sys
from pathlib import Path
from tempfile import mkdtemp

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "clients/python"))
from frameweft import TASK, Cli, FrameweftError, Session


def rejected(fn, *args, **kwargs):
    try:
        fn(*args, **kwargs)
    except FrameweftError:
        return
    raise AssertionError(f"unexpectedly accepted {fn.__name__}")


def codes(report):
    return {r["code"] for r in report["issues"]}


def verify_sampling(exe, home, source):
    # Disjoint captions make it possible to attribute each sampled frame.
    # Keep the project self-contained, with no decoder or service required.
    project = home / "captions.fw"
    rows = [dict(id=f"line-{i}", kind="caption", text=f"旧 {i}", start=48*i, len=48, track=1,
                 x=480, y=430, size=32) for i in range(18)]
    source.update(assets=[], variants=[], clips=rows, revision="captions-1")
    project.write_text(json.dumps(source), encoding="utf-8")
    req = dict(version=1, source="list", scope=[0, 48*len(rows)],
               base=source["revision"], intent="逐条核对",
               targets=[dict(id=c["id"], before={"text": c["text"]}, values={"text": f"新 {i}"})
                        for i, c in enumerate(rows)])
    goal = dict(schema=TASK, requirements=req)
    cli = Cli(project, exe)
    quick = cli.workflow(goal)
    assert not quick["ok"] and quick["status"] == "review" and quick["uniqueFrames"] == 12
    unseen = {r["id"] for r in quick["targets"] if not r["sampleCount"]}
    assert len(unseen) >= 6
    assert unseen == {r["id"] for r in quick["risks"] if r["code"] == "unsampled"}
    probes = [dict(frame=c["start"]+24, expect="changed") for c in rows]
    complete = cli.workflow(dict(goal, requirements=dict(req, checks=probes)))
    assert complete["ok"] and len(complete["samples"]) == len(rows)
    assert all(r["sampleCount"] == 1 for r in complete["targets"])
    assert not any(r["code"] == "unsampled" for r in complete["risks"])
    print("PASS bounded sampling, unsampled warnings and explicit coverage", len(unseen), flush=True)


def main():
    data = Path(os.environ.get("FRAMEWEFT_STUDIO_WORK", ROOT / ".ai-work/studio-tests"))
    data.mkdir(exist_ok=True, parents=True)
    exe = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / ".ai-work/deep/windows-open/target/release/fw.exe"
    home = Path(mkdtemp(prefix="workflow-", dir=data))
    os.environ.update(FRAMEWEFT_DATA=str(home / "data"), FRAMEWEFT_FFMPEG_DIR=str(exe.parent / "bin"),
                      TEMP=str(home), TMP=str(home))
    project = ROOT / "sample/海岸手记/headlines.fw"
    original = project.read_bytes()
    cli = Cli(project, exe)
    hits = [cli.locate(text) for text in ("晨 光", "暗 流", "余 晖")]
    assert all(r["total"] == 1 and r["items"][0]["exact"] for r in hits)
    assert cli.locate("晨 光", frame=30)["total"] == 0
    a, b, other = [r["items"][0] for r in hits]
    targets = [dict(id=h["id"], scope="appearance", range=h["range"], before=dict(text=h["text"]), values=dict(text=v))
               for h, v in ((a, "晨 雾"), (b, "潮 声"))]
    plan = json.loads((ROOT / "examples/studio/headlines-task.json").read_text(encoding="utf-8"))
    req = plan["requirements"]
    assert req["targets"] == targets and plan["schema"] == TASK and req["base"] == hits[0]["base"]
    full = json.loads(subprocess.check_output([exe, "workflow-schema"]))
    assert full == json.loads((ROOT / "src/review/workflow.schema.json").read_text(encoding="utf-8"))
    ids = [t["id"] for t in targets]
    wrong = [dict(op="set", id=a["id"], values=dict(text="错 字", color="#12c4a3")),
             dict(op="set", id=other["id"], values=dict(text="误 改"))]
    bad = dict(plan, candidate=dict(targets=ids, ops=wrong))
    out = home / "checked.fwp"
    failed = cli.workflow(bad, out)
    assert {"wrong_value", "missed", "unexpected_field", "unexpected_target", "missing_pixels",
            "unexpected_pixels"} <= codes(failed), failed["issues"]
    assert not failed["ok"] and not out.exists()
    tiny = dict(req, checks=[dict(frame=14, area=[0., 0., .01, .01])])
    failed_area = cli.workflow(dict(plan, requirements=tiny), out)
    assert "outside_area" in codes(failed_area) and not out.exists()
    for invalid in (dict(base="old"), dict(targets=targets + [targets[0]]),
                    dict(targets=[dict(targets[0], before={"text": "早 晨"})]),
                    dict(targets=[dict(targets[0], range=[0, 29])]),
                    dict(checks=[dict(frame=120)])):
        rejected(cli.workflow, dict(plan, requirements=dict(req, **invalid)), out)
    assert not out.exists()
    print("PASS offsets, wrong target, property, pixels, temporal and spatial guards", flush=True)
    fixed = cli.workflow(bad, out, repair=True)
    assert fixed["ok"] and out.is_file() and "candidate" not in fixed["task"]
    assert fixed["spans"] == [[0, 30], [60, 90]] and len(fixed["groups"]) == 2
    samples = {s["frame"]: s for s in fixed["samples"]}
    assert samples[14]["pixels"] > 0 and samples[14]["outside"] == 0 and samples[47]["pixels"] == 0
    checked = cli.check(fixed["task"], out)
    assert checked["ok"] and checked["samples"] == fixed["samples"]
    subset = cli.check(plan, out, [fixed["groups"][0]["id"]])
    assert not subset["ok"] and {"missed", "missing_pixels"} <= codes(subset)
    assert [g["selected"] for g in subset["groups"]] == [True, False]
    assert len(cli.run("review", out)["groups"]) == 2
    applied = home / "adopted.fw"
    cli.run("adopt", out, "all", applied)
    changed = json.loads(applied.read_bytes())
    titles = {c["id"]: c.get("text") for c in changed["clips"]}
    assert [titles[h["id"]] for h in (a, b, other)] == ["晨 雾", "潮 声", "余 晖"]
    rejected(Cli(applied, exe).workflow, fixed["task"])
    print("PASS repair, selection, review/adopt and stale requirements", flush=True)
    with Session(project, exe, outbox=home) as m:
        schemas = {t["name"]: t["inputSchema"]["properties"] for t in m.tools()}
        assert "locate_text" in schemas
        assert schemas["review_task"]["candidate"] == full["properties"].pop("candidate")
        assert schemas["bind_task"]["task"] == full
        assert m.locate("晨 光", frame=14)["items"] == [a]
        marks = [c["id"] for c in json.loads(original)["clips"] if c.get("param") == "motif"]
        assert len(marks) == 2
        for scope, ids in (("appearance", marks[:1]), ("object", marks[:1]), ("field", marks)):
            page = m.call("object_index", id=marks[0], scope=scope)
            assert page == cli.run("objects", marks[0], scope)
            assert [r["clipId"] for r in page["items"]] == ids
            assert all(r["family"] == "graphic" and r["appearanceId"] == r["clipId"]
                       for r in page["items"])
        review = m.call("version_review", locale="en-US", voice=True, filter="screen")
        assert review == cli.run("version-review", "en-US", "--voice", "--filter", "screen")
        assert review["summary"]["manual"] == 4
        print("PASS object scopes and version review agree across CLI and MCP", flush=True)
        key = m.bind_task(plan)
        first = m.review_task(key, dict(targets=ids, ops=[]))
        assert not first["ok"] and "no_edits" in codes(first) and "draft" not in first
        repaired = m.review_task(key)
        draft = repaired["draft"]
        assert repaired["ok"] and repaired["task"] == fixed["task"]
        rejected(m.bind_task, plan)
        rejected(m.review_task, key, bad["candidate"], draft=draft)
        assert m.frame(14) != m.frame(14, draft)
        assert m.frame(47) == m.frame(47, draft)
        dropped = m.review_task(key, draft=draft, groups=[repaired["groups"][0]["id"]])
        assert "missed" in codes(dropped)
        rejected(m.submit, draft)
        second = m.review_task(key, bad["candidate"])
        assert not second["ok"] and "draft" not in second and "unexpected_target" in codes(second)
        rejected(m.submit, draft)
        assert m.review_task(key, draft=draft)["ok"]
        saved = home / m.submit(draft)["submitted"]
        rejected(m.call, "submit_proposal", draft=draft)
        assert saved.is_file() and cli.check(plan, saved)["ok"]
    assert original == project.read_bytes()
    print("PASS MCP correction, previous draft retained, bounded samples, explicit submission", home, flush=True)
    # Multi-view searches use the same engine request and explicit choice
    # numbers on the command line and in a full-project MCP session.
    scene = project.with_name("scene.fw")
    video = json.loads(scene.read_bytes())["clips"][0]["id"]
    first, extra = [h["rect"] for h in json.loads(original)["clips"][1:3]]
    references = [{"t": 74, "rect": extra}]
    args = [video, "0", "120", "14", *map(str, first), "--references", "-"]
    book = Cli(scene, exe).run("motif", *args, data=references)
    assert any(r.get("view") == 2 for r in book["layers"])
    assert all(not r["enabled"] for r in book["layers"] if not r["reference"])
    with Session(scene, exe) as m:
        find = dict(id=video, frame=14, rect=first, start=0, end=120)
        rejected(m.call, "find_appearances", **find, references=[{"t": 120, "rect": extra}])
        hits = m.call("find_appearances", **find, references=references)
        assert hits["total"] == len(book["layers"])
        assert any(r.get("view") == 2 and r.get("referenceFrame") == 74 for r in hits["items"])
        anchor = next(r for r in hits["items"] if r["reference"])
        staged = m.call("draft_appearances", base=hits["base"], plan=hits["plan"],
                        include=[anchor["number"]], intent="仅保留主参考")
        assert len(staged["groups"]) == 1
        assert "submit_proposal" not in {x["name"] for x in m.tools()}
    print("PASS supplemental view and explicit occurrence choice")
    verify_sampling(exe, home, json.loads(original))


if __name__ == "__main__":
    main()
