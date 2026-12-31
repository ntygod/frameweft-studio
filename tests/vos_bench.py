"""Equal-input tracking comparison using two real Frameweft command line executables.
Run from the repository root. Place the three CC0 camera clips named in Deep-03A
in .ai-work/deep/vos before --prepare. No downloads, uploads or user projects.
"""

import subprocess as sp
import json, time, sys, argparse
from pathlib import Path

root = Path(".ai-work/deep/vos")
parser = argparse.ArgumentParser()
parser.add_argument("fw")
parser.add_argument("fw14")
parser.add_argument("tag")
parser.add_argument("--prepare", action="store_true")
parser.add_argument("--ffmpeg", default="ffmpeg")
parser.add_argument("--reference", action="store_true")
args = parser.parse_args()
root.mkdir(exist_ok=True, parents=True)
spec = {
    "fish": ("noaa.webm", 1, 5, 14, 46, [[0.545, 0.47, 1], [0.552, 0.208, 1], [0.566, 0.152, 1]]),
    "wing": ("monarch.webm", 5.5, 6, 15, 0, [[0.416, 0.248, 2], [0.658, 0.57, 3]]),
    "nectar": ("bee.webm", 2.5, 5.5, 14, 60, [[0.426, 0.43, 2], [0.494, 0.53, 3]]),
}


def command(*a):
    return json.loads(sp.check_output(list(map(str, a))))


if args.prepare:
    for job, (asset, start, seconds, crf, t, pts) in spec.items():
        movie = root / (job + ".mp4")
        dim = (960, 540) if job == "fish" else (1920, 1080)
        filt = ("scale=960:540," if job == "fish" else "") + "fps=24"
        if not movie.exists():
            sp.run(
                [
                    args.ffmpeg,
                    "-v",
                    "error",
                    "-ss",
                    str(start),
                    "-i",
                    str(root / asset),
                    "-an",
                    "-vf",
                    filt,
                    "-t",
                    str(seconds),
                    "-c:v",
                    "libx264",
                    "-crf",
                    str(crf),
                    "-n",
                    str(movie),
                ],
                check=True,
            )
        base = root / (job + "Base.fw")
        if not base.exists():
            command(args.fw14, "new", base, *dim, 24, movie)
        key = root / (job + "Seed.fw")
        if not key.exists():
            ptsfile = key.with_suffix(".json")
            ptsfile.write_text(json.dumps(pts))
            command(
                args.fw14,
                "segment",
                base,
                json.loads(base.read_text("utf8"))["clips"][0]["id"],
                t,
                ptsfile,
                key,
            )
    if not (root / "alphaSeed.fw").exists():
        sp.run([sys.executable, "tests/vos_alpha.py", "make", args.ffmpeg, args.fw14], check=True)
tags = ["14", args.tag] if args.reference else [args.tag]
for job in ["alpha", *spec]:
    seed = root / (job + "Seed.fw")
    if not seed.is_file() and job == "fish":
        seed = Path(".ai-work/motion/camera-seg.fw")
    subject = json.loads(seed.read_text("utf8"))["clips"][-1]["id"]
    t = 0 if job == "alpha" else spec[job][4]
    for tag in tags:
        out = root / (job + tag + ".fw")
        fw = args.fw14 if tag == "14" else args.fw
        if out.exists():
            raise FileExistsError(out)
        start = time.perf_counter()
        stats = command(fw, "follow", seed, subject, t, out, *([] if tag == "14" else ["--video"]))
        seconds = time.perf_counter() - start
        (out.with_suffix(".log")).write_text(json.dumps(stats) + "\n" + str(seconds) + "\n")
        print(job, tag, round(seconds, 3), "s incl cold start and save", stats, flush=True)
        command(fw, "sequence", out, subject, root / (job + tag))
for suite in ("alpha", "real", "stability"):
    sp.run([sys.executable, f"tests/vos_{suite}.py", *tags], check=True)
