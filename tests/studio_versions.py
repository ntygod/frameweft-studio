"""Local two-column export with one deliberately missing graphic."""
import hashlib
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path
from tempfile import mkdtemp

ROOT = Path(__file__).resolve().parents[1]
DATA = Path(os.environ.get("FRAMEWEFT_STUDIO_WORK", ROOT / ".ai-work/studio-tests"))
EXE = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / ".ai-work/deep/windows-open/target/release/fw.exe"
SAMPLE = ROOT / "sample/海岸手记/headlines.fw"


def main():
    DATA.mkdir(exist_ok=True, parents=True)
    folder = Path(mkdtemp(prefix="batch-", dir=DATA))
    env = {**os.environ, "FRAMEWEFT_DATA": str(folder / "data"),
           "FRAMEWEFT_FFMPEG_DIR": str(EXE.parent / "bin"), "TMP": str(folder), "TEMP": str(folder)}

    def run(*args, code=0):
        p = subprocess.run([EXE, *args], capture_output=True, encoding="utf-8",
                           env=env, cwd=ROOT, check=False, timeout=240)
        assert p.returncode == code, (p.returncode, p.stdout[-400:], p.stderr[-600:])
        return json.loads(p.stdout)

    checked = run("version-review", SAMPLE, "en-US", "--filter", "screen")
    assert checked["summary"]["manual"] == 4 and not checked["summary"]["retry"]
    assert any(i["code"] == "small_type" for r in checked["items"] for i in r["issues"])
    table = folder / "rows.json"
    shutil.copy2(SAMPLE.parent / "mark.png", folder / "imported.png")
    rows = [{"name": "coast", "title_1": "晨 光", "motif": "./imported.png"},
            {"name": "coast", "title_1": "海 面", "motif": "absent.png"}]
    table.write_text(json.dumps(rows), encoding="utf-8")
    batch = ("batch", SAMPLE, table, folder, "--editable")
    a, b = run(*batch, code=2)
    assert not a["error"] and b["error"], (a, b)
    assert (a["index"], b["index"]) == (1, 2)
    kept = Path(a["file"])
    stamp = kept.stat()
    rows[1]["motif"] = "mark.png"
    table.write_text(json.dumps(rows), encoding="utf-8")
    checkpoint = ("--retry", a["report"])
    same, completed_row = run(*batch, *checkpoint)
    assert (same["state"], completed_row["state"]) == ("kept", "exported")
    assert same["projectReused"] and same["file"] == a["file"]
    for item in (same, completed_row):
        output = item["output"]
        assert hashlib.sha256(Path(item["file"]).read_bytes()).hexdigest() == output["sha256"]
        assert hashlib.sha256(Path(item["project"]).read_bytes()).hexdigest() == item["projectSha256"]
        assert [s["frame"] for s in output["content"]["samples"]] == [0, 60, 119]
        assert output["content"]["unchecked"] == 117 and output["frames"] == 120
    saved = run("inspect", completed_row["project"])
    assert any(c.get("text") == "海 面" for c in saved["clips"])
    assert "第 1 行" in run(*batch, *checkpoint, "--quality", "28", code=1)["error"]
    [retry] = run("batch", SAMPLE, table, folder, "--rows", "2")
    completed = Path(retry["file"])
    assert not retry["error"] and completed.is_file() and retry["index"] == 2
    assert completed.parent.parent == folder and kept.parent == folder
    assert (kept.stat().st_mtime_ns, kept.stat().st_size) == (stamp.st_mtime_ns, stamp.st_size)
    for path in [kept, completed]:
        video = json.loads(subprocess.check_output([
            EXE.parent / "bin/ffprobe.exe", "-v", "error", "-select_streams", "v:0",
            "-show_entries", "stream=width,height,nb_frames", "-of", "json", path], env=env))
        stream = video["streams"][0]
        assert (stream["width"], stream["height"], int(stream["nb_frames"])) == (960, 540, 120)
    # The saved length and modification time alone must not prove reuse.
    # Work in a new copy, keeping both valid films available for inspection.
    changed = folder / "changed"
    changed.mkdir()
    copy = changed / kept.name
    shutil.copy2(kept, copy)
    shutil.copytree(folder / ".frameweft", changed / ".frameweft")
    shutil.copy2(a["project"], changed / Path(a["project"]).name)
    with copy.open("r+b") as file:
        first = file.read(1)
        file.seek(0)
        file.write(bytes([first[0] ^ 1]))
    os.utime(copy, ns=(stamp.st_atime_ns, stamp.st_mtime_ns))
    assert copy.stat().st_mtime_ns == stamp.st_mtime_ns
    rejected = run("batch", SAMPLE, table, changed, "--editable", *checkpoint, code=1)
    assert "第 1 行" in rejected["error"] and len(list(changed.glob("*.mp4"))) == 1
    print("PASS version review, verified retry, editable copies and changed output", folder.name)


if __name__ == "__main__":
    main()
