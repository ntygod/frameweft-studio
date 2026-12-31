"""A single rendered title revisits its source through hold and reverse.
Build the shared desktop fixture and verify the same interval offline.
"""
import json
import os
import sys
from pathlib import Path
from tempfile import mkdtemp

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "clients/python"))
from frameweft import Cli, FrameweftError, Session, TASK


def main():
    exe = Path(sys.argv[1]).resolve()
    work = Path(os.environ.get("FRAMEWEFT_STUDIO_WORK", ROOT / ".ai-work/studio-tests"))
    work.mkdir(parents=True, exist_ok=True)
    out = Path(mkdtemp(prefix="span-", dir=work))
    os.environ.update(FRAMEWEFT_DATA=str(out / "data"), FRAMEWEFT_FFMPEG_DIR=str(exe.parent / "bin"),
                      TEMP=str(out), TMP=str(out))
    original = json.loads((ROOT / "sample/海岸手记/scene.fw").read_bytes())
    track = dict(knots=[[0,0,1,1], [8,8,1,0], [12,8,0,-1], [20,0,-1,1], [28,8,1,1]],
                 sampling="flow", smooth=False)
    title = dict(id="return", kind="text", track=1, start=2, len=28, text="OUTBOUND", font="Arial",
                 x=480, y=270, width=660, size=48, fadeIn=15, fadeOut=13, warp=track)
    original.update(name="往返航班", assets=[], clips=[title], revision="before-return")
    project = work / "repeat.fw"
    project.write_text(json.dumps(original, ensure_ascii=False), encoding="utf-8")
    cli = Cli(project, exe)
    coverage = cli.objects("return")["items"][0]["coverage"]
    assert [v["direction"] for v in coverage["visits"]] == [1, 0, -1, 1], coverage
    base = original["revision"]
    req = dict(schema=TASK, budget=1, requirements=dict(base=base, version=1, intent="四次经过",
        source="selection", scope=[0,30], targets=[dict(id="return",values=dict(text="HOME"))],
        checks=[dict(frame=17), dict(frame=17)]))
    bounded = cli.workflow(req)
    assert bounded["status"]=="review" and bounded["uniqueFrames"]==1 and bounded["ruleCount"]==2
    assert bounded["targets"][0]["unchecked"]==[[2,10],[10,14],[22,30]]
    full = cli.workflow(dict(req,budget=12))
    print("Confirmed visits",full["status"],full["issues"],full["risks"],[(q["frame"],q["pixels"]) for q in full["targets"][0]["proofs"]])
    assert not full["targets"][0]["unchecked"]
    # The first sample of the fade is completely transparent. Full visit
    # coverage alone must not turn that into evidence of a visible change.
    assert full["status"]=="review" and full["risks"][0]["range"]==[2,3]
    with Session(project, exe, window=(0,30)) as host:
        key = host.bind_task(req)
        try:
            host.review_task(key, dict(targets=["return"], ops=[
                dict(op="setTextSpan", id="return", visit=17, text="HOME")]))
        except FrameweftError:
            pass
        else:
            raise AssertionError("Local interval command escaped the restricted whitelist")
    # The task is keyed to the original layer, even after a second
    # process allocates different child IDs while replaying a proposal.
    target = dict(id="return", scope="segment", range=[14,22],
                  before=dict(text="OUTBOUND"), values=dict(text="RETURN"))
    local = dict(schema=TASK, requirements=dict(req["requirements"], intent="只改倒放段",
                                               targets=[target], checks=[]))
    proposal = out / "reverse.fwp"
    staged = cli.workflow(local, proposal)
    verified = cli.check(local, proposal)
    row = verified["targets"][0]
    assert verified["ok"] and row["preserved"] == [[2,14],[22,30]]
    assert row["resultId"] == staged["targets"][0]["resultId"] != "return"
    assert all(p["id"] == row["resultId"] and p["pixels"] > 0 for p in row["proofs"])
    assert [s["frame"] for s in verified["samples"] if not s["pixels"]] == [13,22]
    accepted = out / "applied.fw"
    cli.run("adopt", proposal, "all", accepted)
    changes = cli.audit_range(accepted, 0, 30)["total"]
    assert (changes["changedFrames"], changes["first"], changes["last"]) == (8,14,21)
    tail = json.loads(proposal.read_bytes())
    tail["groups"][0]["edits"][-1]["clip"]["text"] = "UNASKED"
    other = out / "both.fwp"
    other.write_text(json.dumps(tail), encoding="utf-8")
    assert any(i["code"] == "wrong_segment" for i in cli.check(local, other)["issues"])
    with Session(project, exe) as host:
        key = host.bind_task(dict(local, budget=1))
        assert host.review_task(key)["status"] == "review"
        checked = host.review_task(key, budget=6)
        assert checked["ok"] and host.review_task(key, draft=checked["draft"])["ok"]
    print("PASS strict visit, proposal and all 30 frames", changes)
    dest = out / "reverse.fw"
    result = cli.review_span("return","RETURN",base=base,visit=17,output=dest)
    assert result["range"]==[14,22] and result["status"]=="ready", result
    assert [s["pixels"] for s in result["samples"] if s["expect"]=="same"]==[0,0]
    assert all(s["proof"]["pixels"]>0 for s in result["samples"] if s["expect"]=="changed")
    rows = Cli(dest,exe).objects(result["id"],"object")["items"]
    assert [q["text"] for q in rows]==["OUTBOUND","RETURN","OUTBOUND"], rows
    assert rows[1]["appearanceId"]==result["id"] and rows[1]["coverage"]["visits"][0]["direction"]==-1
    sample = cli.review_span("return","HOLD",base=base,interval=(10,14))
    assert sample["range"]==[10,14] and sample["coverage"]["visits"][0]["direction"]==0
    # The rejection must survive a save, a split and another open. Clearing
    # it on the center piece must affect exactly the original family of pairs.
    pair, ignored, sliced = (out / n for n in ("pair.fw","ignored.fw","sliced.fw"))
    original["clips"].append(dict(id="other",kind="text",start=32,len=6,text="OUTBOUND",track=1))
    pair.write_text(json.dumps(original),encoding="utf-8")
    Cli(pair,exe).set_object_exclusion("return","other",base=base,excluded=True,output=ignored)
    rejected=Cli(ignored,exe)
    relation=rejected.object_pair("return","other")
    assert relation["excluded"] and not relation["same"]
    result2=rejected.review_span("return","RETURN",base=relation["base"],visit=17,output=sliced)
    saved=Cli(sliced,exe)
    parts=saved.objects(result2["id"],"object")["items"]
    assert len(parts)==3 and all(saved.object_pair(c["appearanceId"],"other")["excluded"] for c in parts)
    cleared=out/"clear.fw"
    receipt=saved.set_object_exclusion(result2["id"],"other",base=saved.objects()["base"],excluded=False,output=cleared)
    assert len(receipt["effects"][0]["after"])==4
    assert not any(Cli(cleared,exe).object_pair(c["appearanceId"],"other")["excluded"] for c in parts)
    print("PASS durable rejection on all split pieces and explicit revocation")
    print("PASS four visits, three uncovered, rejected local operation on MCP, exact split and reopen",
          [(q["frame"],q["pixels"]) for q in result["samples"]],dest)


if __name__ == "__main__":
    main()
