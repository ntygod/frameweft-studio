"""Hide a known patch on filmed material, then score the engine against the withheld frames.

See docs/RestorationQuality.md. The withheld originals stay local and never enter
the project. --exposed-ends leaves a few neighbouring frames free of the lettering.
"""
from concurrent.futures import ThreadPoolExecutor
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
from tempfile import mkdtemp

import cv2 as cv
import numpy as np

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "clients/python"))
from frameweft import Cli

CASES = json.loads(Path(__file__).with_suffix(".json").read_bytes())
PAD = 18


def save(path, data):
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")


def write_png(path, data):
    cv.imencode(".png", data)[1].tofile(str(path))


def read_png(path):
    return cv.imdecode(np.fromfile(str(path), np.uint8), cv.IMREAD_COLOR)


def identify(video):
    with video.open("rb") as f:
        # The full highway source and a byte-range download use the same prefix.
        first = hashlib.sha256(f.read(CASES["highway"]["bytes"])).hexdigest()
        if first == CASES["highway"]["sha256"]:
            return "highway"
        f.seek(0)
        digest = hashlib.file_digest(f, "sha256").hexdigest()
    for key, case in CASES.items():
        if case["sha256"] == digest:
            return key
    raise SystemExit(f"{video}: expected an original from tests/restoration_quality.json")


def lettering(word, w, h, scale, thick, shift):
    mask = np.zeros((h, w), np.uint8)
    (tw, th), _ = cv.getTextSize(word, cv.FONT_HERSHEY_SIMPLEX, scale, thick)
    cv.putText(mask, word, ((w - tw) // 2, (h + th) // 2 - shift),
               cv.FONT_HERSHEY_SIMPLEX, scale, 255, thick, cv.LINE_AA)
    return mask


def traffic(cap, case):
    x, y, w, h = case["roi"]
    left, top = max(0, x - 195) // 2 * 2, max(0, y - 196) // 2 * 2
    width = min(int(cap.get(3)) - left, x + w + 200 - left) // 2 * 2
    height = min(int(cap.get(4)) - top, y + h + 200 - top) // 2 * 2
    u, v = x - left, y - top
    word = case["word"]
    scale, thick = (h * .64 - 6) / 21, round(h * .095)
    (tw, _), _ = cv.getTextSize(word, cv.FONT_HERSHEY_SIMPLEX, scale, thick)
    scale *= min(1, (w - 32) / tw)
    mask = np.zeros((height, width), np.uint8)
    mask[v:v + h, u:u + w] = lettering(word, w, h, scale, thick, thick // 2)
    ink = np.float32(list(bytes.fromhex(case.get("ink", "ffc21b")))[::-1])
    rect = [u / width, v / height, w / width, h / height]
    length = case["range"][1] - case["range"][0]

    def mark(i, frame):
        raw = frame[top:top + height, left:left + width]
        strength = min(1, i / 5)
        if case.get("fadeOut") and i >= PAD:
            strength = 1 - .95 * (i - PAD) / (length - 1)
        # Score the same stroke interiors throughout the fade. The engine
        # receives only the stamped clip, never its true opacity curve.
        alpha = mask.astype(np.float32)[:, :, None] * (strength / 255)
        marked = raw * (1 - alpha) + ink * alpha
        return raw, np.rint(marked).astype(np.uint8), mask

    return (width, height), mark, dict(t=PAD, rect=rect, keepOriginal=True, text=word)


def timber_ink(case):
    return lettering(case["word"], 560, 158, 4.4, 16, 8)


def timber(frames, case, opaque):
    t = case["frame"] - case["range"][0]
    h, w = frames[0].shape[:2]
    q = np.float32(case["quad"])
    ink = timber_ink(case)
    zone = cv.fillConvexPoly(np.zeros((h, w), np.uint8), q.astype(np.int32), 255)
    base = cv.cvtColor(frames[t], cv.COLOR_BGR2GRAY)
    pts = cv.goodFeaturesToTrack(base, 200, .006, 7, mask=zone)
    poses = []
    for i, frame in enumerate(frames):
        xy = q
        if i != t:
            track, status, _ = cv.calcOpticalFlowPyrLK(base, cv.cvtColor(frame, cv.COLOR_BGR2GRAY), pts, None)
            live = status[:, 0] > 0
            m, _ = cv.estimateAffinePartial2D(pts[live], track[live], ransacReprojThreshold=1.5)
            xy = cv.transform(q[None], m)[0]
        poses.append(dict(f=i, q=(xy / [w, h]).tolist(), key=i == t, score=1., support=0))

    def mark(i, frame):
        src = np.float32([[0, 0], [560, 0], [560, 158], [0, 158]])
        dst = np.float32(np.array(poses[i]["q"]) * [w, h])
        mask = cv.warpPerspective(ink, cv.getPerspectiveTransform(src, dst), (w, h))
        alpha = mask.astype(np.float32)[:, :, None] / 255
        dye = np.float32([65, 39, 27]) if opaque else np.float32([50, 30, 19]) + .12 * frame.astype(np.float32)
        marked = np.rint(frame * (1 - alpha) + dye * alpha).astype(np.uint8)
        return frame, marked, mask

    rect = [*q.min(0) / [w, h], *np.ptp(q, axis=0) / [w, h]]
    # Supply the same motion that put the ink on the surface. This isolates the fill.
    return (w, h), mark, dict(t=t, rect=rect, projected=True, verified=poses,
                              quad=poses[t]["q"], keepOriginal=False, text="FRAME")


def prepare(video, case, folder, ffmpeg, opaque):
    wood = "quad" in case
    lo, hi = case["range"]
    origin = lo if wood else lo - PAD
    rim = 3 if wood and case.get("exposedEnds") else 0
    cap = cv.VideoCapture(str(video))
    for _ in range(origin):
        if not cap.grab():
            raise ValueError(f"Cannot read frame {origin} in {video}")
    if wood:
        frames = [cap.read()[1] for _ in range(hi - origin)]
        (w, h), mark, patch = timber(frames, case, opaque)
    else:
        frames = (cap.read()[1] for _ in range(hi - origin))
        (w, h), mark, patch = traffic(cap, case)
    rate = case.get("rate", "30000/1001" if wood else str(round(cap.get(5), 5)))
    encoding = (["-c:v", "libx264", "-crf", "20", "-pix_fmt", "yuv420p"] if case.get("h264") else
                ["-c:v", "ffv1", "-level", "3", "-pix_fmt", "bgr0", "-g", "1"])
    cmd = [ffmpeg, "-loglevel", "error", "-f", "rawvideo", "-video_size", f"{w}x{h}",
           "-pixel_format", "bgr24", "-framerate", rate, "-i", "-", "-an", *encoding, folder / "marked.mkv"]
    with subprocess.Popen(cmd, stdin=subprocess.PIPE) as encoder:
        for i, frame in enumerate(frames):
            raw, marked, mask = mark(i, frame)
            t = origin + i
            if rim and not lo + rim <= t < hi - rim:
                marked = raw
            encoder.stdin.write(marked.tobytes())
            if t >= lo:
                write_png(folder / f"clean-{t}.png", raw)
                write_png(folder / f"mask-{t}.png", mask)
            if i == patch["t"]:
                write_png(folder / "input.png", marked)
        encoder.stdin.close()
        if encoder.wait():
            raise RuntimeError("FFV1 encoding failed")
    cap.release()
    patch.update(op="patch", start=rim, end=hi - origin - rim, original=case["word"], repair="detail", fitStyle=True)
    save(folder / "patch.json", patch)
    return origin, patch


def measure(clean, result, mask, zone):
    error = cv.absdiff(clean, result).mean(2)
    core = mask >= 250
    y, z = [cv.cvtColor(im, cv.COLOR_BGR2GRAY).astype(np.float32) for im in (clean, result)]
    score = dict(mae=float(error[core].mean()), p95=float(np.percentile(error[core], 95)))
    if zone is not None:
        a, b = [(m - cv.GaussianBlur(m, (0, 0), 2.5))[core] for m in (y, z)]
        score.update(bare=float(error[(zone > 0) & (mask == 0)].mean()),
                     detailMAE=float(np.abs(a - b).mean()), detailRatio=float(b.std() / a.std()),
                     detailCorrelation=float(np.corrcoef(a, b)[0, 1]))
    else:
        def gradient(channel):
            return np.stack([cv.Sobel(channel, -1, 1, 0), cv.Sobel(channel, -1, 0, 1)], 2) / 8

        g = gradient(y)
        contour = np.linalg.norm(g, axis=2) >= 8
        edge = core & contour
        rim = (mask > 0) & (mask < 250)
        rim_edge = rim & contour
        outside = cv.dilate(mask, np.ones((13, 13), np.uint8)) == 0
        score.update(edge=float(error[edge].mean()) if edge.any() else None,
                     rim=float(error[rim].mean()),
                     rimEdge=float(error[rim_edge].mean()) if rim_edge.any() else None,
                     g=float(np.linalg.norm(gradient(z) - g, axis=2)[core].mean()),
                     outside=int((error[outside] > 0).sum()))
    return score


def run(fw, folder, case, origin, patch, label, two_sided=False, composite=False):
    out = folder / label
    out.mkdir()
    project = out / "source.fw"
    media = Cli(folder / "marked.mkv", fw).run("from-video", project)
    assert media["frames"] == case["range"][1] - origin
    layer = media["clip"]

    def edit(name, **operation):
        nonlocal project
        dest = out / f"{name}.fw"
        change = dict(id=layer, **operation)
        receipt = Cli(project, fw).run("edit", "-", dest, data=change, timeout=900)
        save(out / f"{name}.json", dict(request=change, result=receipt))
        project = dest

    edit("patch", **patch)
    layer = json.loads(project.read_bytes())["clips"][-1]["id"]
    if "quad" in case and not case.get("autoPaint"):
        edit("board", op="planeOptions", t=patch["t"], method="paint", ink="#1b2741")
    elif "quad" not in case:
        n = patch["end"]
        edit("ink-color", op="set", values=dict(inkColor="#" + case.get("ink", "ffc21b"), tolerance=70, halo=2.4))
        # Repeated letters at the same position are deliberately protected
        # by partial edits. They would not belong in a full-ink error metric.
        text = case.get("replacement", "ROAD" if case["word"] == "CITY" else "RIDE")
        assert not any(a == b for a, b in zip(case["word"], text))
        edit("replace", op="typeset", find=case["word"], text=text, restore="word")
        edit("ink", op="solve", t=PAD, change=dict(task="ink", range=[0, n], reference=PAD, matchFade=False))
        change = dict(task="reveal", range=[PAD, n], reference=PAD - 1)
        if two_sided:
            change["opposite"] = n - 1
        edit("reveal", op="solve", t=PAD + 2, change=change)

    cli = Cli(project, fw)
    compressed = case.get("h264")
    if not compressed:
        cli.run("repair", layer, patch["t"], out / "decoded.png", "--original")
        assert np.array_equal(read_png(out / "decoded.png"), read_png(folder / "input.png")), "RGB transport"
    pictures = {}
    if composite:
        wanted = [t - origin for t in range(*case["range"])]
        final = out / "final"
        manifest = cli.frames(wanted, final)
        pictures = {v["frame"]: final / v["file"] for v in manifest["images"]}
        assert list(pictures) == wanted
        if compressed:
            source = out / "unmodified"
            manifest = Cli(out / "source.fw", fw).frames(wanted, source)
            originals = {v["frame"]: source / v["file"] for v in manifest["images"]}
        if "quad" not in case:
            layer_box = json.loads(project.read_bytes())["clips"][-1]["rect"]

    if "quad" in case:
        # Compare matching points on the surface as it moves in the shot.
        # Leave out the fringe where inexpensive warp filters mix in bare wood.
        core = cv.erode(timber_ink(case), np.ones((5, 5), np.uint8)) == 255
        height, width = core.shape
        board = np.float32([[0, 0], [width, 0], [width, height], [0, height]])
        if composite:
            path = out / "front.png"
            info = cli.surface(layer, patch["t"], path, mode="result")
            save(out / "front.json", info)
            if info.get("hasEstimates"):
                detail = cli.surface(layer, patch["t"], out / "estimates.png", mode="estimates")
                atlas = json.loads(project.read_bytes())["clips"][-1]["plane"]["atlas"]
                assert detail["fromVideo"] == atlas["used"]
                groups = ("spatial", "directional", "transmitted")
                assert sum(detail[k]["pixels"] for k in groups) + atlas["used"] == atlas["pixels"]
                if not patch["start"]:
                    assert detail["fromVideo"] == 0
                if "donors" in detail:
                    assert detail["observed"]["pixels"] == atlas["used"]
                    assert all(i not in range(patch["start"], patch["end"]) for i in detail["donors"])
                save(out / "estimates.json", detail)
            if patch["start"]:
                for i in wanted:
                    if not patch["start"] <= i < patch["end"]:
                        path = originals[i] if compressed else folder / f"clean-{i + origin}.png"
                        assert np.array_equal(read_png(pictures[i]), read_png(path)), f"end frame {i} changed"

    def step(t):
        dst = out / f"{t}.png"
        info = cli.run("repair", layer, t - origin, dst)
        mask = read_png(folder / f"mask-{t}.png")[:, :, 0]
        zone = None
        if "quad" in case:
            corners = np.array(patch["verified"][t - origin]["q"]) * mask.shape[::-1]
            zone = cv.fillConvexPoly(np.zeros_like(mask), corners.astype(np.int32), 255)
        clean = read_png(folder / f"clean-{t}.png")
        result = read_png(dst)
        record = dict(frame=t, method=info["method"], **measure(clean, result, mask, zone))
        h, w = mask.shape
        # Measure the hidden area against the known clean plate. For
        # immutability compare the same decoded source and rendering path.
        decoded = clean
        if compressed:
            path = out / f"input-{t}.png"
            cli.run("repair", layer, t - origin, path, "--original")
            decoded = read_png(path)
            if zone is None:
                far = cv.dilate(mask, np.ones((13, 13), np.uint8)) == 0
                record["outside"] = int(np.any(decoded[far] != result[far], axis=1).sum())
        if zone is not None:
            warp = cv.getPerspectiveTransform(np.float32(corners), board)

            def off_surface(pixels, ref):
                y, x = np.nonzero(np.any(pixels != ref, axis=2))
                if not len(x):
                    return 0
                centres = np.float32(np.column_stack([x, y])) + .5
                uv = cv.perspectiveTransform(centres[None], warp)[0]
                return int(np.any((uv < 0) | (uv > [width, height]), axis=1).sum())

            record["outsideQuad"] = off_surface(result, decoded)
            far = cv.dilate(mask, np.ones((13, 13), np.uint8)) == 0
            record["outsideInk"] = int(np.any(result[far] != decoded[far], axis=1).sum())
            if pictures:
                rendered = read_png(pictures[t - origin])
                unmodified = read_png(originals[t - origin]) if compressed else clean
                record["finalOutsideQuad"] = off_surface(rendered, unmodified)
            error = result.astype(np.float32) - clean
            return record, cv.warpPerspective(error, warp, (width, height))[core]

        def outside(pixels, ref, rect):
            x, y, width, height = np.rint(np.array(rect) * [w, h, w, h]).astype(int)
            changed = np.any(pixels != ref, axis=2)
            changed[y:y + height, x:x + width] = False
            return int(changed.sum())

        record.update(outsideBox=outside(result, decoded, patch["rect"]), observed=info.get("observedPixels", 0))
        if pictures:
            # Keep the input box as a separate check. The style fit can
            # enlarge the saved layer to allow for an outline or a shadow.
            rendered = read_png(pictures[t - origin])
            unmodified = read_png(originals[t - origin]) if compressed else clean
            record.update(finalOutsideBox=outside(rendered, unmodified, patch["rect"]),
                          finalOutsideLayer=outside(rendered, unmodified, layer_box))
        # Only the static overlay has the same hidden pixels in successive frames.
        active = mask >= 250
        return record, result[active].astype(np.int16) - clean[active]

    with ThreadPoolExecutor(2) as pool:
        rows = []
        previous = None
        frames = range(max(case["range"][0], origin + patch["start"]), origin + patch["end"])
        for record, residual in pool.map(step, frames):
            if residual is not None:
                record["temporal"] = None if previous is None else float(np.abs(residual - previous).mean())
            rows.append(record)
            previous = residual
    save(out / "scores.json", rows)
    averages = {k: round(float(np.mean([s[k] for s in rows if s[k] is not None])), 4)
                for k in rows[0] if k not in ("frame", "method")}
    save(out / "averages.json", averages)
    print(folder.name, label, averages, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fw", type=Path)
    parser.add_argument("videos", nargs="+", type=Path)
    parser.add_argument("--before", type=Path)
    parser.add_argument("--two-sided", action="store_true", help="match both ways on the after run")
    parser.add_argument("--before-two-sided", action="store_true",
                        help="also give a compatible baseline the same future frames")
    parser.add_argument("--composite", action="store_true", help="also check the final render against its boxes or tracked quad")
    parser.add_argument("--fade-out", action="store_true", help="fade stationary lettering from 100% to 5%")
    parser.add_argument("--h264", action="store_true", help="compress the stamped input at CRF 20, 4:2:0")
    parser.add_argument("--auto-paint", action="store_true", help="keep the initial plane repair and omit the pigment hint")
    parser.add_argument("--exposed-ends", action="store_true",
                        help="auto paint with three clear frames at both ends of each wood shot")
    parser.add_argument("--ffmpeg", type=Path)
    args = parser.parse_args()
    (ROOT / ".ai-work").mkdir(exist_ok=True)
    work = Path(mkdtemp(prefix="restoration-", dir=ROOT / ".ai-work"))
    print(work, flush=True)
    ffmpeg = args.ffmpeg or args.fw.resolve().parent / "bin" / "ffmpeg.exe"
    for video in args.videos:
        case_name = identify(video)
        case = dict(CASES[case_name], fadeOut=args.fade_out, h264=args.h264,
                    autoPaint=args.auto_paint or args.exposed_ends, exposedEnds=args.exposed_ends)
        for opaque in ([False, True] if "quad" in case else [False]):
            opaque_name = "opaque" if case_name == "lathe" else case_name + "-opaque"
            folder = work / (opaque_name if opaque else case_name)
            folder.mkdir()
            origin, patch = prepare(video, case, folder, ffmpeg, opaque)
            if args.before:
                run(args.before.resolve(), folder, case, origin, patch, "before",
                    args.before_two_sided, args.composite)
            run(args.fw.resolve(), folder, case, origin, patch, "after", args.two_sided, args.composite)
