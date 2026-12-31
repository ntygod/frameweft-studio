"""One controlled, two-cut handoff on the shared real-background sample.
Pass two local .fw projects with their original video only, plus fw.exe.
No network, synthetic test clicks stand in for a recorded voice take.
"""
from __future__ import annotations

import json
import os
import sys
import wave
from pathlib import Path
from tempfile import mkdtemp

ROOT = Path(__file__).resolve().parents[1]
WORK = Path(os.environ.get("FRAMEWEFT_STUDIO_WORK", ROOT / ".ai-work/studio-tests"))
sys.path.insert(0, str(ROOT / "clients/python"))
from frameweft import Cli, FrameweftError


def save(file, obj):
    file.write_text(json.dumps(obj, ensure_ascii=False), encoding="utf-8")
    return file


def caption(key, start, text):
    return dict(id=key, kind="caption", track=2, start=start, len=26, text=text,
                x=480, y=456, width=630, size=30, font="Arial", param=key,
                script=dict(speaker="Elena"))


def prepare(exe, first, second, out):
    camera = json.loads(first.read_bytes())
    recut = json.loads(second.read_bytes())
    assert [camera["clips"][0]["len"], recut["clips"][0]["len"]] == [193,241]
    for doc, src in ((camera,first),(recut,second)):
        for a in doc["assets"]:
            a["path"] = str((src.parent/a["path"]).resolve())
    camera["clips"].extend([
        caption("sea", 9, "At the coast"),
        caption("garden", 59, "In the garden"),
        caption("wing", 108, "In the air"),
    ])
    camera.update(revision="camera-vo",language=dict(source="en-US",targets={"zh-CN":{
        "tone":"自然简洁", "terms":{"coast":"海边"}}}),variants=[
        {"name":"zh-CN","sea":"在海边","wing":"在空中","garden":"在花园"}])
    # Local PCM timing fixture. No speech synthesis or user media.
    with wave.open(str(out/"take.wav"), "wb") as audio:
        audio.setparams((1,2,24000,0,"NONE","NONE"))
        audio.writeframes((b"\0\40"+b"\0\0"*1199)*13)
    config = save(out/"voice.json", {"request":{"jobs":[
        dict(kind="file", file="take.wav", locale="zh-CN", ids=["sea"])
    ]}})
    old = out/"old.fw"
    Cli(save(out/"voice.fw",camera),exe).run("dub", config, old)
    original = Cli(old,exe).run("inspect")
    assert "zh-CN" in original["clips"][1]["script"]["takes"]
    # Existing local recording is deliberately given a different asset ID.
    recording = dict(next(a for a in original["assets"] if a["kind"]=="audio"))
    recording.update(id="new-audio", path=str(out/"take.wav"))
    recut["assets"].append(recording)
    recut["revision"]="recut-vo"
    target=save(out/"new.fw",recut)
    fresh=Cli(target,exe).run("inspect")
    assert len(fresh["clips"])==1
    printed=[]
    for n,(t,x,y,expected) in enumerate([(14,248,136,[4,44]),(105,593,341,[101,141])]):
        cli=Cli(old,exe)
        hit=cli.run("pick",t,x,y)
        rect=next(c["rect"] for c in hit["candidates"] if c["role"]=="text")
        root=hit["source"]["id"]
        located=cli.run("text-span",root,t,*rect)
        assert [located["start"],located["end"]]==expected, located
        patch=dict(op="patch", id=root,t=t,rect=rect,text="FIELD GUIDE",original="FIELD NOTES",
                   start=expected[0],end=expected[1],fitStyle=True,repair="detail",
                   neighbors=[expected[0]-1,expected[1]])
        if located["moving"]:
            patch.update({k:located[k] for k in ("moving","motionScore","path")})
        old=out/f"old-{n}.fw"
        printed.append(cli.run("edit","-",old,data=patch)["id"])
    cli=Cli(old,exe)
    old=out/"confirmed.fw"
    cli.run("edit","-",old,data=[dict(op="linkObject",ids=printed),
        dict(op="setObjectExclusion",ids=["sea","wing"],excluded=True)])
    assert Cli(old,exe).object_pair(*printed)["same"]
    print("Old cut", old, "titles", printed, "new", target, flush=True)
    return old,target,printed



def verify(exe,old,target,printed,folder):
    cli=Cli(target,exe)
    started=cli.recut(old)
    q=started["request"]
    assert q["schema"]=="frameweft.recut/1"
    assert not q["decisions"]
    assert sorted(s["status"] for s in started["shots"])==["added"]*2+["deleted"]+["matched"]*3
    assert len(started["exclusions"])==1
    items={r["id"]:r for r in started["rows"]}
    assert len(items)==5 and items["wing"]["range"]==[59,85]
    assert [items[k]["at"] for k in printed]==[110,56]
    q.update(language=dict(locales=["zh-CN"],terms=True,voices=True),relations=True,neighbors=True)
    q["decisions"]={k:dict(action="inherit") for k in items}
    q["decisions"].update(garden=dict(action="reject"),
                           wing=dict(action="keep",existing=q["targetId"]))
    trial=cli.recut(old,q)["preview"]
    print("Results",trial["summary"],[(v["id"],v["status"],v["detail"]) for v in trial["rows"]])
    assert trial["summary"]["retry"]==1 and trial["summary"]["applied"]==3
    assert trial["status"]=="conflict"
    for row in trial["rows"]:
        if row["id"] in printed:
            local=row["proof"]["region"]
            print("Local comparison",row["id"],local)
            assert local["status"]=="matched" and row["proof"]["repair"]["reviewFrames"]>0
    # Different decisions must not be approved by the old preview.
    try:
        cli.recut(old,dict(q,relations=False),output=folder/"wrong.fw",accept=trial["token"])
        raise AssertionError("an unreviewed change reached disk")
    except FrameweftError:
        assert not (folder/"wrong.fw").exists()
    partial=folder/"partial.fw"
    stored=cli.recut(old,q,output=partial,accept=trial["token"])
    resume=stored["resume"]
    assert resume["decisions"]["garden"]["action"]=="reject"
    assert resume["base"]==stored["revision"]
    current=Cli(partial,exe)
    kept=current.run("inspect")
    sea=next(c for c in kept["clips"] if c["kind"]=="caption")
    assert kept["variants"][0][sea["param"]]=="在海边"
    assert sea["script"]["cells"]["zh-CN"]["locked"] and not sea["script"]["cells"]["zh-CN"]["approved"]
    assert sea["script"]["takes"]["zh-CN"]["parts"][0]["asset"]=="new-audio"
    ids=[d["existing"] for k,d in resume["decisions"].items() if k in printed]
    assert current.object_pair(*ids)["same"]
    assert len(kept["clips"])==4
    resume["decisions"]["wing"]={"action":"inherit"}
    retry=current.recut(old,resume)["preview"]
    assert retry["summary"]["applied"]==1 and retry["summary"]["retry"]==0, retry["summary"]
    finished=folder/"final.fw"
    last=current.recut(old,resume,output=finished,accept=retry["token"])
    new=Cli(finished,exe)
    info=new.run("inspect")
    assert len(info["clips"])==5
    assert new.object_pair(sea["id"],last["resume"]["decisions"]["wing"]["existing"])["excluded"]
    assert all(c["text"]=="FIELD GUIDE" and c["parent"]==q["targetId"]
               for c in info["clips"] if c["kind"]=="patch")
    # New title locations actually draw. The two additions and the similar
    # unselected title are pixel-identical at these timeline frames.
    for t,changed in [(14,False),(56,True),(110,True),(159,False),(217,False)]:
        delta=cli.run("audit",finished,t)
        assert (delta["pixels"]>0)==changed, delta
    assert not new.recut(old,last["resume"])["preview"]["changed"]
    print("PASS selection, review, manual translation, recording, rejected look-alike and retry",folder.name)


def render_cuts(exe, old, target, folder):
    """Optional, 868 full-size frames plus the two masters and their language runs."""
    import subprocess

    def frames(path, dest, n, size):
        data = Cli(path, exe).frames(list(range(n)), dest, timeout=300)
        assert data["rendered"] == data["requested"] == n
        assert (data["width"], data["height"]) == size
        return {i["frame"]: dest / i["file"] for i in data["images"]}

    # Fixed truth of the joint fixture. Its recut crops and scales the
    # foreground; x=754 belongs to the new foreground, too.
    report = {}
    for label, original, result, n, size, starts, occlusion in [
        ("camera", folder/"old.fw", old, 193, (960, 540), (4, 101), (113, 600, 684)),
        ("recut", target, folder/"final.fw", 241, (1024, 610), (52, 100), (64, 656, 755)),
    ]:
        first, left, right = occlusion
        before = frames(original, folder/(label+"-before"), n, size)
        after = frames(result, folder/(label+"-after"), n, size)
        actual = {t for t in range(n) if before[t].read_bytes() != after[t].read_bytes()}
        expected = {start+i for start in starts for i in range(40)}
        guard = []
        for t in range(first, first+9):
            check = Cli(original, exe).run("audit", result, t, left/size[0], 0, (right-left)/size[0], 1)
            assert check["pixels"] > 0
            guard.append(check["pixels"] - check["outside"])
        row = report[label] = dict(changed=len(actual), untouched=n-len(actual), guard=guard,
            missed=sorted(expected-actual), unexpected=sorted(actual-expected))
        print(label, row, flush=True)
        save(folder/"evidence.json", report)
        cli = Cli(result, exe)
        master = folder/(label+"-master.mp4")
        cli.run("export", master, timeout=300)
        loc = folder/(label+"-locale")
        loc.mkdir()
        batch = cli.run("batch", "-", loc, timeout=300)
        assert len(batch) == 1 and not batch[0]["error"]
        row["streams"] = []
        probe = exe.parent/"bin"/("ffprobe.exe" if os.name == "nt" else "ffprobe")
        for movie in (master, batch[0]["file"]):
            streams = json.loads(subprocess.check_output([
                str(probe) if probe.is_file() else "ffprobe", "-v", "error", "-of", "json",
                "-show_entries", "stream=width,height,nb_frames,r_frame_rate,codec_name,channels,duration", movie,
            ]))["streams"]
            video = next(s for s in streams if "width" in s)
            assert int(video["nb_frames"]) == n and video["r_frame_rate"] == "24/1"
            assert (video["width"], video["height"]) == size
            if movie != master:
                audio = next(s for s in streams if "channels" in s)
                assert audio["channels"] == 2 and abs(float(audio["duration"]) - n/24) < 1/24
            row["streams"].append(streams)
        save(folder/"evidence.json", report)
    assert all(not (r["missed"] or r["unexpected"] or any(r["guard"])) for r in report.values()), folder
    print("PASS both cuts, foreground, master exports and localized audio", folder)


def with_timeline(first, long):
    """Append the 2.0 scale fixture to the two repaired shots for the UI load run."""
    head, tail = (json.loads(path.read_bytes()) for path in (first, long))
    assert (head["width"], head["height"]) == (tail["width"], tail["height"]) == (960,540)
    assert (head["fps"], tail["fps"]) == (24,30)
    for p, path in ((head, first), (tail, long)):
        for asset in p["assets"]:
            asset["path"] = str((path.parent / asset["path"]).resolve())
    cut = max(c["start"] + c["len"] for c in head["clips"])
    for c in tail["clips"]:
        start = round(c["start"] * 24 / 30)
        stop = round((c["start"] + c["len"]) * 24 / 30)
        c.update(start=cut+start, len=stop-start)
        if c.get("offset"):
            c["offset"] = round(c["offset"] * 24 / 30)
    head["clips"].extend(tail["clips"])
    head["assets"].extend(tail["assets"])
    head.update(name="load", revision="load-"+head["revision"], tracks=tail["tracks"])
    media = WORK/"bench/media"
    media.mkdir(parents=True, exist_ok=True)
    return save(media/"load.fw", head)


def main():
    exe=Path(sys.argv[1]).resolve()
    folder=Path(mkdtemp(prefix="joint-", dir=WORK))
    os.environ.update(FRAMEWEFT_DATA=str(folder/"data"),FRAMEWEFT_FFMPEG_DIR=str(exe.parent/"bin"),
                      TEMP=str(folder), TMP=str(folder))
    camera,recut=[Path(s).resolve() for s in sys.argv[2:4]] if len(sys.argv)>3 and not sys.argv[2].startswith("--") else (
        WORK/"joint/camera.fw", WORK/"joint/recut.fw")
    old,target,printed=prepare(exe,camera,recut,folder)
    if "--prepare" in sys.argv:
        (WORK/"joint").mkdir(exist_ok=True)
        save(WORK/"joint/session.json",dict(previous=str(old),project=str(target),titles=printed))
        if "--long" in sys.argv:
            load=with_timeline(old,Path(sys.argv[sys.argv.index("--long")+1]).resolve())
            assert len(Cli(load,exe).run("inspect")["clips"])==1566
    else:
        verify(exe,old,target,printed,folder)
        if "--render" in sys.argv:
            render_cuts(exe, old, target, folder)


if __name__=="__main__":
    main()
