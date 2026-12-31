"""Rebuild a street name while pedestrians cross it. Takes the original
CC0 Pedestrian area WebM from docs/Field.md. No OCR is required.
"""
from collections import Counter
import json
from pathlib import Path
import subprocess
import sys
from tempfile import mkdtemp

import cv2 as cv
import numpy as np

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "clients/python"))
from frameweft import Cli, TASK

# Manually marked inside the passing foreground, avoiding blurred edges.
# Each tuple is (covered x0, x1, revealed x0, x1) on scanlines [42, 67).
PASSING = {
    30: (1565, 1705, 1510, 1551),
    159: (1719, 1783, 1587, 1674),
    163: (1670, 1784, 1590, 1620),
    170: (1723, 1802, 1604, 1667),
    180: (1712, 1814, 1623, 1660),
    184: (1658, 1775, 1626, 1637),
    236: (1633, 1706, 1770, 1783),
    237: (1633, 1686, 1766, 1783),
    238: (1638, 1660, 1740, 1838),
    293: (1633, 1750, 1774, 1783),
    296: (1638, 1660, 1695, 1837),
}
CLEAR = [14, 48, 74, 94, 109, 118, 128, 135, 148, 246, 251, 268, 302, 319, 345, 374]


def crop(folder, t):
    data = np.fromfile(folder / f"{t:08d}.png", np.uint8)
    return cv.imdecode(data, cv.IMREAD_COLOR)[:100, 1480:1880].copy()


def inspect(out, source, edit):
    frames = sorted([*CLEAR, *PASSING])
    source.frames(frames, out / "raw")
    edit.frames(frames, out / "changed")
    affected = revealed = suffix = 0
    # These wider bands include both clothing and partially visible print.
    # Count changes for visual review, without treating the whole band as opaque.
    mixed_ends = {236: 1740, 237: 1715, 238: 1690}
    mixed = {}
    template = crop(out / "raw", 74)[29:75, 15:250]
    for t in frames:
        raw = crop(out / "raw", t)
        diff = np.any(raw != crop(out / "changed", t), axis=2)
        if t in mixed_ends:
            mixed[t] = int(diff[42:66, 1633-1480:mixed_ends[t]-1480].sum())
        if t in PASSING:
            a, b, x, y = PASSING[t]
            affected += int(diff[42:67, a-1480:b-1480].sum())
            revealed += int(diff[42:67, x-1480:y-1480].any())
        else:
            # Use only the original sign to locate the suffix as the camera pans.
            _, score, _, (left, _) = cv.minMaxLoc(cv.matchTemplate(raw, template, cv.TM_CCOEFF_NORMED))
            assert score > .7 and diff[:, left+17:left+168].any(), t
            suffix += int(diff[:, left+176:].sum())
    return dict(foreground=affected, revealed=revealed, suffix=suffix, mixedBand=mixed)


def reconstruction(out, source, op):
    # keepOriginal would hide every fitting error. Force a fresh redraw and
    # an erasure, both at precisely the same clicking point and time span.
    redraw, erase = out / "proof.fw", out / "erased.fw"
    source.run("edit", "-", redraw, data=dict(op, keepOriginal=False))
    proof = Cli(redraw, source.exe)
    row = json.loads(redraw.read_bytes())["clips"][-1]
    proof.run("edit", "-", erase, data=dict(op="set", id=row["id"], values=dict(text="")))
    proof.frames(CLEAR, out / "proof")
    Cli(erase, source.exe).frames(CLEAR, out / "erased")
    template = crop(out / "raw", 74)[29:75, 15:250]
    stats = []
    for t in CLEAR:
        raw = crop(out / "raw", t)
        _, _, _, (l, y) = cv.minMaxLoc(cv.matchTemplate(raw, template, cv.TM_CCOEFF_NORMED))
        region = np.s_[y+7:y+38, l+17:l+170]
        a = crop(out / "proof", t)[region].astype(float)
        b = crop(out / "erased", t)[region].astype(float)
        sides = np.stack([raw[y+7:y+38, l+11:l+15], raw[y+7:y+38, l+171:l+175]])
        # An estimate of bare enamel, not a reference plate.
        tone = sides.mean(axis=(0, 2))[:, None]
        stats.append([np.abs(a-raw[region]).mean(), np.abs(b-tone).mean(),
                      np.sum(np.linalg.norm(b-tone, axis=-1) > 85)])
    return dict(zip(["redraw", "eraseEstimate", "brightResidual"], np.mean(stats, axis=0).round(3)))


def make_edit(out, source, clip):
    choices = source.run("pick", 74, 1615, 57)["candidates"]
    assert choices[0].get("grouping") == "line"
    word = next(c for c in choices if c.get("grouping") == "word")
    assert word["role"] == "text" and word["projected"]
    # Transcription and wider search window are explicit inputs. The
    # default proposal is deliberately conservative near the crossings.
    op = dict(op="patch", id=clip, t=74, start=0, end=375, original="Neuhauser",
              text="Neuhauser", projected=True, rect=word["rect"], quad=word["quad"],
              fitStyle=True, keepOriginal=True, repair="detail")
    base = out / "keep.fw"
    source.run("edit", "-", base, data=op)
    assert source.audit_range(base, 0, 375)["same"]
    project = json.loads(base.read_bytes())
    layer = project["clips"][-1]
    cli = Cli(base, source.exe)
    full = out / "full.fw"
    values = dict(text="Lindenhof")
    cli.run("edit", "-", full, data=dict(op="set", id=layer["id"], values=values))
    stats = inspect(out, source, Cli(full, source.exe))
    assert stats["foreground"] == stats["suffix"] == 0 and stats["revealed"] == len(PASSING), stats
    stats.update(reconstruction(out, source, op))
    change = dict(id=layer["id"], scope="segment", range=[130, 375],
                  before=dict(text=op["original"]), values=values)
    task = dict(schema=TASK, budget=48, requirements=dict(
        base=project["revision"], version=1, source="selection", scope=[0, 375],
        intent="从第 130 帧起改街名，保留路人、后缀和门牌号", targets=[change]))
    proposal = out / "segment.fwp"
    trial = cli.workflow(task, proposal, for_review=True)
    check = cli.check(task, proposal, all_frames=True)
    assert check["scopeCoverage"] == dict(checked=375, total=375, complete=True, untested=[])
    assert trial["requirementKey"] == check["requirementKey"]
    codes = Counter(r["code"] for r in check["risks"])
    assert trial["status"] == check["status"] == "review" and not check["ok"]
    gaps = check["targets"][0]["gaps"]
    assert codes["track_gap"] and gaps == [[185, 236], [278, 293]], gaps
    # Materialise the review in an isolated scratch copy for pixel checks.
    # This does not certify the uncertain intervals or replace the base.
    segment = out / "segment.fw"
    cli.run("adopt", proposal, "all", segment)
    assert source.audit_range(segment, 0, 130)["same"]
    assert Cli(full, source.exe).audit_range(segment, 130, 375)["same"]
    result = source.audit_range(segment, 130, 375, area=[1480/1920, 22/1080, 394/1920, 60/1080])
    assert result["outside"]["pixels"] == 0
    target = check["targets"][0]
    assert target["sampleCount"] == len(target["proofs"]) == result["total"]["changedFrames"] == 179
    for a, b in gaps:
        assert source.audit_range(segment, a, b)["same"]
    return dict(**stats, family=layer["font"], gaps=gaps, risks=codes, result=result["total"])


def run(fw, video):
    (ROOT / ".ai-work").mkdir(exist_ok=True)
    out = Path(mkdtemp(prefix="street-", dir=ROOT / ".ai-work"))
    project = out / "source.fw"
    media = json.loads(subprocess.check_output([fw, "from-video", video, project]))
    assert (media["width"], media["height"], media["frames"]) == (1920, 1080, 375)
    stats = make_edit(out, Cli(project, fw), media["clip"])
    print(json.dumps(dict(folder=str(out), **stats)))


if __name__ == "__main__":
    run(*sys.argv[1:])
