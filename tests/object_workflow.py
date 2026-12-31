"""An object crosses two separate shots. Preserve the gap and the other titles."""
import json
import os
import shutil
import sys
from pathlib import Path
from tempfile import mkdtemp

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "clients/python"))
from frameweft import TASK, Cli, FrameweftError, Session


def reject(fn, *args, **kwargs):
    try:
        fn(*args, **kwargs)
    except FrameweftError:
        return
    raise AssertionError(f"expected rejection of {fn.__name__}")


def main():
    exe = Path(sys.argv[1]).resolve()
    work = Path(os.environ.get("FRAMEWEFT_STUDIO_WORK", ROOT / ".ai-work/object-workflow"))
    work.mkdir(parents=True, exist_ok=True)
    work = Path(mkdtemp(dir=work))
    os.environ["FRAMEWEFT_DATA"] = str(work / "profile")
    source = ROOT / "sample/海岸手记/headlines.fw"
    before = source.read_bytes()
    base = json.loads(before)
    ids = [c["id"] for c in base["clips"] if c.get("text") in ("晨 光", "暗 流")]
    assert len(ids) == 2
    first, last = ids
    package = work / "同目录"
    package.mkdir()
    for media in ("coast.mp4", "mark.png", source.name):
        shutil.copyfile(source.parent / media, package / media)
    original = Cli(package / source.name, exe)
    action = dict(op="linkObject", ids=ids, base=base["revision"])
    linked = package / "linked.fw"
    receipt = original.run("edit", "-", linked, data=action)
    link = receipt["effects"][0]
    assert link["fields"] == ["objectId"] and link["ranges"] == [[0, 30], [60, 90]]
    assert [r["id"] for r in link["after"]] == ids
    cli = Cli(linked, exe)
    index = cli.objects(first, "object", frame=74)
    assert index["durable"] and index["total"] == 2
    assert [row["observation"]["state"] for row in index["items"]] == ["outside", "present"]
    assert "rect" in index["items"][1]["observation"]
    identity = index["items"][0]["objectId"]
    assert all(c["confirmed"] and c["objectId"] == identity for c in index["items"])
    assert cli.run("objects", first, "field")["total"] == 1
    assert cli.run("objects", first, "appearance")["total"] == 1
    # Freeze the selected appearances. A later link must not expand the edit.
    req = dict(version=1, source="selection", scope=[0, 120], base=index["base"],
               intent="核对同一对象跨两处改字",
               targets=[dict(id=row["appearanceId"], values=dict(text="雾 海")) for row in index["items"]],
               checks=[dict(frame=f, expect=expect) for f, expect in
                       ((14, "changed"), (48, "same"), (74, "changed"), (91, "same"))])
    req["checks"].append(dict(frame=14, area=[0, 0, 1, 1], expect="changed"))
    plan = dict(schema=TASK, requirements=req)
    pending = package / "titles.fwp"
    report = cli.workflow(plan, pending)
    repeated = [s for s in report["samples"] if s["frame"] == 14]
    assert [s["outside"] for s in repeated] == [None, 0]
    assert repeated[0]["pixels"] == repeated[1]["pixels"] > 0
    assert report["ok"] and {c["id"] for c in report["targets"]} == set(ids), report
    with Session(linked, exe) as m:
        assert m.objects(first, "object", frame=74) == index
        proposal = m.review_task(m.bind_task(plan))
        assert proposal["ok"] and len(proposal["targets"]) == 2
        assert m.frame(48) == m.frame(48, proposal["draft"])
        assert m.frame(74) != m.frame(74, proposal["draft"])
    with Session(linked, exe, window=(0, 30)) as m:
        assert "object_index" not in {tool["name"] for tool in m.tools()}
        reject(m.call, "object_index", id=first, scope="object")
        reject(m.bind_task, dict(plan, requirements=dict(req, scope=[0, 30], checks=[])))
        safe = json.dumps(m.locate("晨 光"), ensure_ascii=False)
        assert identity not in safe and last not in safe and "暗 流" not in safe
    changed = work / "changed.fw"
    update = dict(op="setObjectText", objectId=identity,
                  scope="allConfirmedAppearances", text="雾 海", base=index["base"])
    text = cli.run("edit", "-", changed, data=update)["effects"][0]
    assert text["fields"] == ["text"] and text["ranges"] == link["ranges"]
    edited = Cli(changed, exe)
    assert edited.locate("雾 海")["total"] == 2
    reject(edited.run, "edit", "-", work / "stale.fw", data=update)
    split = work / "split.fw"
    edited.run("edit", "-", split, data=dict(op="unlinkObject", ids=[last]))
    assert Cli(split, exe).run("objects", first, "object")["total"] == 1
    check = [74, 14, 48, 14, 91]
    table = cli.frames(check, work / "before", width=720, base=index["base"])
    reject(cli.frames, check, work / "before", width=720)
    reject(cli.frames, check, work / "old", base=base["revision"])
    assert not (work / "old").exists()
    assert table["rendered"] == 4 and table["requested"] == 5
    assert [row["frame"] for row in table["images"]] == check
    assert table == json.loads((work / "before/frames.json").read_bytes())
    edited.frames(check, work / "after", width=720)
    for row in table["images"]:
        file = row["file"]
        equal = (work / "before" / file).read_bytes() == (work / "after" / file).read_bytes()
        assert equal == (row["frame"] in (48, 91)), row
    cli.run("adopt", pending, "all", package / "adopted.fw")
    cli.run("merge", pending, linked, "safe", package / "merged.fw")
    reject(cli.run, "adopt", pending, "all", linked)
    moved = package.rename(work / "搬迁后")
    for name in ("adopted.fw", "merged.fw"):
        state = json.loads((moved / name).read_bytes())
        assert [a["path"] for a in state["assets"]] == ["coast.mp4", "mark.png"]
        restored = Cli(moved / name, exe)
        restored.frames([74], work / name, width=720)
        assert (work / name / "00000074.png").read_bytes() == (work / "after/00000074.png").read_bytes()
    assert source.read_bytes() == before
    print("PASS durable object, two disjoint visits, restricted MCP, batched frames and portable adopt/merge")


if __name__ == "__main__":
    main()
