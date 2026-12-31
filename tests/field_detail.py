"""Review real foreground and print detail after running field_prints.py.

Pass the same fw.exe and the field-prints-* output folder. Uses independent
camera references, never the tracking output or an alpha mask from the edit.
Needs OpenCV and NumPy. Reports measurements, not a visual pass/fail.
"""
import argparse
import json
from pathlib import Path

import cv2 as cv
import numpy as np

from field_prints import CASES, Cli


def corners(case, size):
    return np.array(CASES[case]['quad']) * size


def from_source(fw, folder, name, rect):
    start, end = CASES[name]['range']
    frames = list(range(start, end))
    state = folder / 'source.fw'
    new = folder / (CASES[name]['words'][1] + '.fw')
    erased = folder / 'blank.fw'
    layer = json.loads(new.read_bytes())['clips'][-1]['id']
    Cli(new, fw).run('edit', '-', erased, data=dict(op='set', id=layer, values=dict(text='')))
    for stage in (state, new, erased):
        dest = folder / ('detail-' + stage.stem)
        Cli(stage, fw).frames(frames, dest)
        yield [cv.imdecode(np.fromfile(dest / f'{t:08}.png', 'uint8'), cv.IMREAD_COLOR)[rect].copy()
               for t in frames]


def gray(im):
    return cv.cvtColor(im, cv.COLOR_BGR2GRAY).astype('float32')


def uv(area, x, y):
    transform = cv.getPerspectiveTransform(np.float32(area), np.float32([[0, 0], [1, 0], [1, 1], [0, 1]]))
    return cv.perspectiveTransform(np.float32(np.stack([x+.5, y+.5], 2)), transform).transpose(2, 0, 1)


def needle(x, y, u, v, diff, t, scale):
    # Use only the unedited plate above and below each label. The hand is
    # fainter and crosses later at the radius of the short line of print.
    distance = np.full_like(diff, np.inf)
    if scale:
        if not 14 <= t <= 20:
            return distance
        evidence = ((v < -.08) | (v > 1.08)) & (diff > 32)
        evidence &= (v > -.72) & (v < 1.72) & (u > -.46) & (u < 1.46)
    else:
        if not 9 <= t <= 24:
            return distance
        evidence = ((v < -.075) | (v > 1.075)) & (diff > 46)
        evidence &= (v > -.57) & (v < 1.57) & (u > -.45) & (u < 1.45)
    for _ in range(3 if scale else 2):
        points = np.float32(np.stack((x[evidence], y[evidence]), 1))
        if len(points) < (32 if scale else 60):
            break
        vx, vy, cx, cy = cv.fitLine(points, cv.DIST_HUBER, 0, .01, .01).ravel()
        distance = abs(vx*(y-cy) - vy*(x-cx))
        evidence &= distance < (7 if scale else 8)
    return distance


def stopwatch(fw, folder):
    # Fit only the two stretches OUTSIDE the name. Before and after
    # defocus we have separate references with no hand across the name.
    rect = np.s_[241:534, 905:1400]
    sources, outputs, blank = from_source(fw, folder, 'stopwatch', rect)
    y, x = np.mgrid[rect]
    u, v = uv(corners('stopwatch', [2620, 1072]), x, y)
    target = (u >= .025) & (u <= .975) & (v >= .035) & (v <= .965)
    soft = np.median([gray(sources[k]) for k in [28, 29, 32, 35, 39, 41]], 0)
    for t, (src, dst, bare) in enumerate(zip(sources, outputs, blank)):
        ref = gray(sources[4]) if t < 12 else soft
        diff = ref-gray(src)
        distance = needle(x, y, u, v, diff, t, scale=False)
        core = (distance < 3.) & (diff > 36) & target
        edge = (distance < 7.) & (diff > 42) & target
        changed = np.any(src != dst, axis=2)
        clean = gray(bare)
        paper = target & (distance >= 22) & (abs(diff) < 8) & (ref > 191)
        letters = target & (distance >= 22) & (ref < 165)
        shadows = np.maximum(np.median(gray(src)[paper]) - clean[letters], 0)
        yield dict(frame=t, core=int(core.sum()), touched=int(changed[core].sum()),
                   strong=int(edge.sum()), moved=int(changed[edge].sum()),
                   darkness=float(shadows.mean()), spots=int((shadows > 27).sum()),
                   extraDark=int(((gray(src)-clean) > 8).sum()))


def stopwatch_scale(fw, folder):
    rect = np.s_[322:578, 845:1161]
    sources, outputs, blank = from_source(fw, folder, 'stopwatch_scale', rect)
    y, x = np.mgrid[rect]
    u, v = uv(corners('stopwatch_scale', [2620, 1072]), x, y)
    target = (u >= .01) & (u <= .99) & (v >= .02) & (v <= .98)
    stock = (u >= -.14) & (u <= 1.14)
    stock &= ((v < -.11) & (v > -.37)) | ((v > 1.11) & (v < 1.37))
    soft = np.median([gray(sources[k]) for k in [28, 29, 32, 35, 39, 41]], 0)
    for t, (src, dst, bare) in enumerate(zip(sources, outputs, blank)):
        ref = gray(sources[4]) if t < 12 else soft
        diff = ref-gray(src)
        distance = needle(x, y, u, v, diff, t, scale=True)
        core = target & (distance < 3.) & (diff > 31)
        edge = target & (distance < 6.) & (diff > 32)
        changed = np.any(src != dst, axis=2)
        white = np.median(gray(src)[stock & (distance >= 19) & (abs(diff) < 13)])
        area = target & (distance > 20)
        dark = [float(white-np.percentile(gray(im)[area], 4)) for im in (src, bare, dst)]
        yield dict(frame=t, core=int(core.sum()), touched=int(changed[core].sum()),
                   strong=int(edge.sum()), moved=int(changed[edge].sum()),
                   original=dark[0], erased=dark[1], edited=dark[2])


def fuel(fw, folder):
    # Estimate rotation and translation from the untouched FUEL ONLY row.
    rect = np.s_[120:440, 140:685]
    src, dst, bare = from_source(fw, folder, 'fuel', rect)
    offset = [140, 120]
    a = corners('fuel', [1920, 1080]) - offset
    b = np.array([a[3], a[2], [423-140, 288-120], [285-140, 280-120]])
    label = gray(src[55])
    y, x = np.mgrid[:label.shape[0], :label.shape[1]]
    for i, image in enumerate(src):
        shot = gray(image)
        corr = cv.matchTemplate(shot, label[128:189, 125:318], cv.TM_CCOEFF_NORMED)
        _, _, _, (left, top) = cv.minMaxLoc(corr)
        delta = [left-125, top-128]
        initial = np.float32([[1, 0, delta[0]], [0, 1, delta[1]]])
        mask = np.zeros_like(label)
        cv.fillConvexPoly(mask, np.int32((b+delta).round()), 255)
        quality, m = cv.findTransformECC(label, shot, initial, cv.MOTION_EUCLIDEAN,
                                        (cv.TERM_CRITERIA_COUNT | cv.TERM_CRITERIA_EPS, 40, .00001), mask, 3)
        u, v = uv(a @ m[:, :2].T + m[:, 2], x, y)
        s, r = uv(b @ m[:, :2].T + m[:, 2], x, y)
        main = (u > .037) & (u < .963) & (v > .057) & (v < .966)
        lower = (s > .022) & (s < .978) & (r > .092) & (r < .91)
        change = np.any(image != dst[i], axis=2)
        brightness = np.percentile(gray(dst[i])[main], 95)
        yield dict(frame=i+640, ecc=float(quality), lower=int(change[lower].sum()),
                   residue=int((gray(bare[i])[main] > 108).sum()),
                   contrastDelta=float(abs(np.percentile(shot[main], 95) - brightness)))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('exe', type=Path)
    parser.add_argument('results', type=Path)
    args = parser.parse_args()
    for name, run in [('stopwatch', stopwatch), ('stopwatch_scale', stopwatch_scale), ('fuel', fuel)]:
        folder = args.results / name
        if folder.is_dir():
            rows = list(run(args.exe.resolve(), folder))
            (folder / 'detail.json').write_text(json.dumps(rows, indent=2), encoding='utf8')
            print(name, len(rows), 'frames')
            for key in sorted(rows[0].keys() - {'frame'}):
                values = np.array([r[key] for r in rows])
                print(f'{key:14s} mean {values.mean():8.3f}   sum {values.sum():9.2f}   max {values.max():8.3f}')

