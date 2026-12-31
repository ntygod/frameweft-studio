"""Move an editable package with a version-only alias and an unused input."""
import json
import os
from pathlib import Path
import subprocess
import sys
import wave
from tempfile import mkdtemp

root = Path(__file__).resolve().parents[1]
exe = Path(sys.argv[1]).resolve()
base = root / ".ai-work" / "collection"
base.mkdir(parents=True, exist_ok=True)
work = Path(mkdtemp(dir=base))
os.environ.update(FRAMEWEFT_DATA=str(work / "profile"), TEMP=str(work), TMP=str(work))
src = root / "sample" / "海岸手记"


def run(*args, code=0):
    result = subprocess.run([exe, *args], capture_output=True)
    assert result.returncode == code, (args, result.stderr.decode(errors="replace"))
    return json.loads(result.stdout) if result.stdout else None


p = json.loads((src / "headlines.fw").read_bytes())
for item in p["assets"]:
    item["path"] = str(src / item["path"])
p["assets"] += [dict(p["assets"][1], id=key, name=key + ".png")
                for key in ("variant", "unused")]
p["variants"][0]["motif"] = "variant.png"
project = work / "source.fw"
original = json.dumps(p, ensure_ascii=False).encode()
project.write_bytes(original)
inventory = run("collect", project)
assert inventory["omitted"] == 1 and inventory["assets"][-1]["id"] == "variant"
copy = work / "out"
sent = run("collect", project, copy)
assert (sent["files"], sent["assets"]) == (2, 3)
assert sent["base"] != inventory["base"]
run("collect", project, copy, code=1)
copy = copy.rename(work / "接手")
os.environ["FRAMEWEFT_DATA"] = str(work / "recipient")
project_copy = json.loads((copy / "project.fw").read_bytes())
assert all(not Path(a["path"]).is_absolute() for a in project_copy["assets"])
assert run("verify-collection", copy)["status"] == "ready"
all_files = run("collect", project, work / "all", "--library")
assert all_files["base"] == inventory["base"] and all_files["assets"] == 4
file = next((copy / "media").glob("*.png"))
with file.open("r+b") as f:
    f.write(b"X")
assert run("verify-collection", copy, code=2)["status"] == "blocked"
assert project.read_bytes() == original
# Windows cannot publish the directory if the mixer still leases a source.
wav = work / "sound.wav"
with wave.open(str(wav), "wb") as f:
    f.setparams((1, 2, 48000, 12000, "NONE", "raw"))
    f.writeframes(bytes(24000))
audio = work / "voice.fw"
run("new", audio, "320", "180", "24", wav)
rendered = work / "with-sound"
run("collect", audio, rendered, "--render")
assert (rendered / "movie.mp4").is_file()
assert run("verify-collection", rendered)["status"] == "ready"
print("collection ok", work)
