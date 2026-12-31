"""Compare same release binary in sequential and shared modes. Decoded frames must agree."""

import os, json, subprocess as sp, time, sys
from pathlib import Path
import cv2 as cv
import numpy as np

p = Path(".ai-work/deep/matrix")
fw = Path(".ai-work/studio/target/release/fw.exe")


def run(label, project, runs="sp"):
    records = []
    for n, kind in enumerate(runs):
        env = os.environ.copy()
        if kind == "s":
            env["FRAMEWEFT_SERIAL_BATCH"] = "1"
        dest = p / f"{label}-{kind}{n}"
        t = time.perf_counter()
        z = sp.run([fw, "batch", project, "-", dest], env=env, capture_output=True)
        sec = time.perf_counter() - t
        data = json.loads(z.stdout)
        print(dest, round(sec, 3), data[0].get("shared"), flush=True)
        if z.returncode:
            print(z.stderr.decode("utf8", "replace"), [d.get("error") for d in data])
            raise SystemExit(1)
        records.append(dict(path=str(dest), mode=kind, seconds=sec, shared=data[0].get("shared")))
    if "p" in runs and "s" in runs:
        l, r = (Path(records[runs.index(x)]["path"]) for x in "sp")
        for f in sorted(l.glob("*.mp4")):
            a, b = cv.VideoCapture(str(f)), cv.VideoCapture(str(r / f.name))
            n = 0
            diff = 0
            total = 0
            changed = 0
            while True:
                u, x = a.read()
                v, y = b.read()
                assert u == v
                if not u:
                    break
                n += 1
                if not np.array_equal(x, y):
                    changed += 1
                    d = cv.absdiff(x, y)
                    diff = max(diff, int(d.max()))
                    total += float(np.mean(d))
            print(f.name, n, changed, diff, total / n)
            records.append(dict(file=f.name, n=n, changed=changed, peak=diff, mae=total / n))
    (p / f"{label}.json").write_text(json.dumps(records, indent=2))


if __name__ == "__main__":
    run(sys.argv[1], p / (sys.argv[2] + ".fw"), sys.argv[3])
