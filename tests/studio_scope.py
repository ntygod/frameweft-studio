"""Bounded MCP projection, preview and guarded submission on a disposable fixture."""
import json
import os
import subprocess
import sys
from pathlib import Path
from tempfile import mkdtemp

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "clients/python"))
from frameweft import TASK, Cli, FrameweftError, Session


def main():
    data = Path(os.environ.get("FRAMEWEFT_STUDIO_WORK", ROOT / ".ai-work/studio-tests"))
    data.mkdir(exist_ok=True, parents=True)
    exe = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / ".ai-work/deep/windows-open/target/release/fw.exe"
    home = Path(mkdtemp(prefix="scope-", dir=data))
    os.environ.update(FRAMEWEFT_DATA=str(home / "data"), FRAMEWEFT_FFMPEG_DIR=str(exe.parent / "bin"),
                      TEMP=str(home), TMP=str(home))
    original = ROOT / "sample/海岸手记/headlines.fw"
    p = json.loads(original.read_text("utf-8-sig"))
    secret = "PRIVATE-SCOPE-LETTER"
    p["name"] = secret
    for a in p["assets"]:
        a["path"] = str(original.parent / a["path"])
        a["name"] = secret + a["name"]
    p["clips"][4]["text"] = secret
    p["tracks"] = max(8, p["tracks"])
    p["clips"].extend([
        dict(id="crossing", track=4, start=18, len=38, text=secret, y=-200),
        dict(id="masked", track=5, start=1, len=20, text=secret, hidden=True),
        dict(id="inside", track=6, start=1, len=24, text="Shared", param=secret, x=480, y=162),
        dict(id="guarded", track=7, start=2, len=12, text="Read only", manualOnly=True),
    ])
    p["clips"][4]["exclusions"] = [dict(key=secret, side=True)]
    next(c for c in p["clips"] if c["id"]=="inside")["exclusions"] = [dict(key=secret, side=False)]
    project = home / "bounded.fw"
    project.write_text(json.dumps(p), encoding="utf-8")
    original_bytes = project.read_bytes()
    cli = Cli(project, exe)
    cli.run("inspect")
    with Session(project, exe, window=(0, 30), outbox=home) as m:
        def clean(item):
            s = json.dumps(item, ensure_ascii=False)
            assert secret not in s and str(home.name) not in s and p["clips"][4]["id"] not in s, s[:300]
            return item

        def reject(tool, **args):
            try:
                m.call(tool, **args)
            except FrameweftError as e:
                return clean(str(e))
            raise AssertionError((tool, args))

        schemas = {t["name"]: t["inputSchema"]["properties"] for t in clean(m.tools())}
        names = set(schemas)
        assert not names & {"object_index", "version_review", "text_sheet", "dialogue", "time_plan"}
        restricted = json.loads(subprocess.check_output([exe, "workflow-schema", "--range"]))
        assert schemas["review_task"]["candidate"] == restricted["properties"].pop("candidate")
        assert schemas["bind_task"]["task"] == restricted
        target = restricted["properties"]["requirements"]["properties"]["targets"]["items"]["properties"]
        assert target["scope"]["enum"] == ["appearance"]
        assert set(target["values"]["properties"]) == {"text"} and not target["values"]["additionalProperties"]
        assert "param" not in target["before"]["propertyNames"]["enum"]
        info = clean(m.call("project_info"))
        assert info["range"] == [0, 30] and info["restricted"]
        hits = {r["id"]: r for r in clean(m.call("at_frame", frame=19))["clips"]}
        assert "text" not in hits["crossing"] and not hits["crossing"]["editable"]
        assert "masked" not in hits and hits["inside"]["text"] == "Shared"
        assert not next(c for c in info["clips"] if c["id"] == "guarded")["editable"]
        assert not clean(m.call("locate_text", query=secret))["items"]
        assert len(clean(m.call("locate_text", query="Shared", frame=12))["items"]) == 1
        reject("locate_text", query="Shared", frame=30)
        caps = clean(m.call("edit_capabilities"))
        assert [v["op"] for v in caps["edits"]] == ["set"] and "mix" not in caps
        clean(m.raw("scene_index", start=0, end=30))
        reject("at_frame", frame=30)
        reject("preview_frame", frame=-1)
        reject("scene_index", start=0, end=31)
        reject("object_index")
        attrs = {"intent": "Change only a shared title", "base": info["base"]}
        op = {"op": "set", "id": "inside", "values": {"text": "Reviewed"}}
        reject("draft_proposal", **attrs, ops=[dict(op="setObjectExclusion", ids=["inside",p["clips"][4]["id"]],excluded=False)])
        draft = clean(m.call("draft_proposal", **attrs, ops=[op]))["draft"]
        messages = [reject("draft_proposal", **attrs, ops=[{**op, "id": key}])
                    for key in ("masked", "unknown", "crossing", p["clips"][4]["id"], "guarded")]
        assert len(set(messages)) == 1
        for extra in ({"field": secret}, {"values": {"volume": 0}}, {"t": 30},
                      {"op": "delete"}, {"op": "layout"}, {"values": {"hidden": True}}):
            reject("draft_proposal", **attrs, ops=[{**op, **extra}])
        row = dict(id="inside", before={"text": "Shared"}, values=op["values"])
        req = dict(version=1, source="selection", scope=[0, 30], targets=[row],
                   checks=[dict(frame=12, expect="changed")], **attrs)
        goal = dict(schema=TASK, requirements=req)
        for change in (dict(checks=[dict(frame=30)]), dict(scope=[0, 31]),
                       dict(targets=[dict(row, scope="field")]),
                       dict(targets=[dict(row, scope="object")]),
                       dict(targets=[dict(row, before={"param": secret})])):
            reject("bind_task", task=dict(goal, requirements=dict(req, **change)))
        errors = [reject("bind_task", task=dict(goal, requirements=dict(req, targets=[dict(row, id=key)])))
                  for key in ("masked", "unknown", "crossing", p["clips"][4]["id"], "guarded")]
        assert len(set(errors)) == 1
        key = m.bind_task(goal)
        check = clean(m.review_task(key, draft=draft))
        assert check["ok"] and all(0 <= s["frame"] < 30 for s in check["samples"])
        assert "task" not in check and "intent" not in check
        attempt = clean(m.review_task(key, dict(targets=["inside"], ops=[])))
        assert not attempt["ok"] and "draft" not in attempt
        for other in ("masked", "crossing"):
            reject("review_task", taskId=key, candidate=dict(targets=["inside"], ops=[dict(op, id=other)]))
        assert m.frame(12, draft) != m.frame(12)
        repaired = clean(m.review_task(key))
        draft = repaired["draft"]
        assert repaired["ok"] and all(s["frame"] < 30 for s in repaired["samples"])
        assert m.frame(12, draft) != m.frame(12)
        audit = clean(m.call("audit_frame", frame=19, draft=draft))
        assert audit["delta"]["pixels"] > 0 and "crossing" not in str(audit["labels"])
        receipt = clean(m.submit(draft))
        reject("submit_proposal", draft=draft)
        saved = home / receipt["submitted"]
        assert secret not in saved.read_text(encoding="utf-8")
    assert project.read_bytes() == original_bytes
    print("PASS scoped MCP, unchanged source, one local proposal")


if __name__ == "__main__":
    main()
