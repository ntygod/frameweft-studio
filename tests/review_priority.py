"""Grade review stops on the motion cases produced by restoration_quality.py.

The engine only receives the marked video and the saved repair project. This
script reads the withheld scores *after* asking each engine for review stops.
"""
import argparse
import json
from pathlib import Path
from tempfile import NamedTemporaryFile
from time import perf_counter

import numpy as np
from restoration_quality import Cli, PAD, save


def inspect(project, exe, layer, stop):
    start = perf_counter()
    report = Cli(project, exe).inspect_result(layer, (PAD, stop))
    return report, round(perf_counter() - start, 3)


def grade(scores, choices):
    values = np.array([row["edge"] if row["edge"] is not None else np.nan for row in scores])
    # A relative stress test, not a judgement of whether the repair looks bad.
    # Retain ties. A flat, low-error shot need not have any positives.
    threshold = max(10, float(np.nanpercentile(values, 80)))
    high = list(map(int, np.flatnonzero(values >= threshold)))
    episodes = []
    for frame in high:
        if not episodes or frame - episodes[-1][-1] > 2:
            episodes.append([])
        episodes[-1].append(frame)
    first = scores[0]["frame"]
    worst = int(np.nanargmax(values)) if np.isfinite(values).any() else None
    results = {}
    for name, stops in choices.items():
        offsets = [t - PAD for t in stops]
        assert len(stops) <= 3 and len(set(stops)) == len(stops)
        assert all(0 <= i < len(scores) for i in offsets)
        slots = [n + 1 for n, i in enumerate(offsets) if i in high]
        hits = sum(any(i in episode for i in offsets) for episode in episodes)
        results[name] = dict(
            frames=[first + i for i in offsets],
            found=hits, missed=len(episodes) - hits, highFrames=len(slots),
            firstHit=slots[0] if slots else None,
            empty=sum(i not in high and np.isfinite(values[i]).item() for i in offsets),
            unknown=sum(not np.isfinite(values[i]) for i in offsets),
            worstInStops=worst is not None and worst in offsets,
            withinTwo=worst is not None and any(abs(worst - i) <= 2 for i in offsets),
        )
    return dict(
        range=[first, first + len(scores)], threshold=round(threshold, 4),
        worst=None if worst is None else first + worst,
        highFrames=[first + i for i in high],
        episodes=[[first + e[0], first + e[-1] + 1] for e in episodes],
        methods=results,
    )


def controls(project, exe, layer, stop):
    """Keep the source intact, then inject three reversible one-frame errors."""
    kept, _ = inspect(project.with_name("patch.fw"), exe, layer, stop)
    data = json.loads(project.read_bytes())
    clip = data["clips"][-1]
    events = {"opacity": (PAD + 5, .18), "x": (PAD + 13, clip["x"] + 4), "scale": (stop - 5, 1.1)}
    for prop, (t, value) in events.items():
        start = clip[prop]
        clip["keys"][prop] = [[t - 1, start], [t, value], [t + 1, start]]
    # Stay next to the source project in case the input uses relative paths.
    with NamedTemporaryFile(dir=project.parent, suffix=".fw", delete=False) as tmp:
        tmp.write(json.dumps(data).encode("utf8"))
    try:
        errors, _ = inspect(Path(tmp.name), exe, layer, stop)
    finally:
        Path(tmp.name).unlink()
    found = {s["t"] for s in errors["stops"] if s["kind"] == "flash"}
    return dict(keptStops=kept["stops"], injected=events, stops=errors["stops"],
                found=[key for key, (t, _) in events.items() if t in found])


def check(case, fw, before=None, events=False):
    after = case / "after"
    project = after / "reveal.fw"
    clip = json.loads(project.read_bytes())["clips"][-1]
    n = clip["len"] - PAD
    choices = {"ends": [PAD, PAD + n - 1], "even": [PAD + n * k // 6 for k in (1, 3, 5)]}
    reports = {}
    for method, exe in [("before", before), ("current", fw)]:
        if not exe:
            continue
        report, elapsed = inspect(project, exe, clip["id"], clip["len"])
        reports[method] = dict(seconds=elapsed, report=report)
        choices[method] = [item["t"] for item in report["stops"]]
    result = grade(json.loads((after / "scores.json").read_bytes()), choices)
    result["inspections"] = reports
    if events:
        result["controls"] = controls(project, fw, clip["id"], clip["len"])
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fw", type=Path)
    parser.add_argument("experiment", type=Path)
    parser.add_argument("--before", type=Path)
    parser.add_argument("--controls", action="store_true", help="check kept and perturbed input")
    args = parser.parse_args()
    for case in sorted(args.experiment.iterdir()):
        if not (case / "after/reveal.fw").is_file():
            continue
        result = check(case, args.fw, args.before, args.controls)
        save(case / "priority.json", result)
        print(case.name, "episodes", len(result["episodes"]),
              {key: row["found"] for key, row in result["methods"].items()})
