"""Rebuild a removed or relocated emblem from fresh pixels on a second import."""
from __future__ import annotations
import json
import os
import sys
from pathlib import Path
from tempfile import mkdtemp

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "clients/python"))
from frameweft import Cli


def main():
    exe = Path(sys.argv[1]).resolve()
    work = Path(os.environ.get("FRAMEWEFT_STUDIO_WORK", ROOT / ".ai-work/studio-tests"))
    work.mkdir(exist_ok=True, parents=True)
    folder = Path(mkdtemp(prefix="mark-", dir=work))
    os.environ.update(FRAMEWEFT_DATA=str(folder/"data"), FRAMEWEFT_FFMPEG_DIR=str(exe.parent/"bin"),
                      TEMP=str(folder), TMP=str(folder))
    scene = ROOT / "sample/海岸手记/scene.fw"
    cli = Cli(scene, exe)
    hit = cli.run("pick", 14, 152, 158)
    box = next(c["rect"] for c in hit["candidates"] if c["role"] == "mark")
    for remove in (True, False):
        previous = folder / f"before-{remove}.fw"
        cmd = dict(op="graphic", id=hit["source"]["id"], t=14, rect=box, remove=remove, shape="auto")
        if not remove:
            cmd.update(dx=92, dy=20, scale=1.15)
        key = cli.run("edit", "-", previous, data=cmd)["id"]
        info = cli.recut(previous)
        row, = info["rows"]
        print("Markup",row["label"],row["status"],row["range"],row["oldRect"],row["rect"],flush=True)
        assert row["graphic"] == ("remove" if remove else "lift")
        request = info["request"]
        request["decisions"] = {key: dict(action="inherit", candidate=0)}
        plan = cli.recut(previous, request)["preview"]
        item, = plan["rows"]
        print("Trial",plan["summary"],item["detail"],item.get("proof",{}).get("region"),flush=True)
        assert item["status"] == "inherited"
        assert item["proof"]["region"]["status"] == "matched"
        assert item["proof"]["status"] == "review"
        assert "drawn_plate" in [x["code"] for x in item["proof"]["risks"]]
        dest = folder / f"new-{remove}.fw"
        result = cli.recut(previous, request, output=dest, accept=plan["token"])
        ident = result["resume"]["decisions"][key]["existing"]
        assert key != ident
        assert cli.run("audit", dest, 14)["pixels"] > 0
        assert Cli(previous,exe).run("audit", dest, 14)["pixels"] == 0
        duplicate = Cli(dest,exe).recut(previous, result["resume"])["preview"]
        assert not duplicate["changed"]
        print("PASS",row["graphic"],dest.name)
    old = scene.with_name("mixed.fw")
    current = Cli(scene.with_name("recut.fw"), exe)
    choices = current.recut(old)
    assert len(choices["suggested"]) == 5
    request = choices["request"]
    request.update(decisions={key: {"action": "inherit"} for key in choices["suggested"]},
                   language={"locales": ["en-US", "zh-TW"]})
    local = current.recut(old, request)["preview"]
    assert local["summary"]["languagePending"] == 2 and not local["linkedImages"]
    request["linkImages"] = True
    plan = current.recut(old, request)["preview"]
    assert plan["summary"]["languagePending"] == 0
    image, = plan["linkedImages"]
    dest = folder / "editions.fw"
    current.recut(old, request, output=dest, accept=plan["token"])
    versions = {v["name"]:v for v in json.loads(dest.read_bytes())["variants"]}
    assert versions["en-US"]["motif"] == image["id"] and versions["zh-TW"]["motif"] == ""
    report = Cli(dest, exe).run("version-review", "en-US", "--filter", "graphic", "--frame", 14)
    target, = report["evidence"]["targets"]
    assert report["total"] == 2 and target["state"] == "visible" and target["pixels"] > 0
    print("PASS editions", target["pixels"])
    print("Outputs",folder)

if __name__ == "__main__":
    main()
