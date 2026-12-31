"""Read the physical LCD segments and amber luminance after field_prints.py.

Run with fw.exe and the resulting field-prints-* directory. Only the
registration of the LED sampling window uses the saved quad. LCD registration
and the stroke probes never see the engine's grid, mask or tracking output.
"""
import argparse
import json
from pathlib import Path

import cv2 as cv
import numpy as np

from field_detail import CASES, Cli, uv


def load(file):
    return cv.imdecode(np.fromfile(file, np.uint8), cv.IMREAD_COLOR)


def lcd(stages, times, _folder):
    # Reference on the original glass. The two final probes measure the
    # clear interior either side of the middle bar.
    glass = load(stages[0] / '00000715.png')[245:435, 785:1091, 1].copy()
    centres = np.float32([[95, 55], [119, 77], [117, 122], [93, 147], [74, 125],
                          [75, 78], [96, 102], [96, 79], [95, 126]])

    def read(image, warp):
        target = cv.warpAffine(image[:, :, 1], warp, (306, 190),
                               flags=cv.INTER_LINEAR | cv.WARP_INVERSE_MAP)
        letters, levels = [], []
        for i in range(3):
            patches = []
            points = centres + [i*65, i*-2.5]
            for j, (x, y) in enumerate(points.round().astype(int)):
                u, v = (11, 2) if j in [0, 3, 6] else (2, 10)
                patches.append(np.median(target[y-v:y+v+1, x-u:x+u+1]))
            bars = np.median(patches[-2:]) - np.array(patches[:7])
            levels.append(bars.tolist())
            letters.append(sum(1 << j for j, a in enumerate(bars) if a > 30))
        return letters, levels

    for t in times:
        images = [load(stage / f'{t:08}.png')[195:473, 731:1163].copy() for stage in stages]
        gray = images[0][:, :, 1].copy()
        _, _, _, (x, y) = cv.minMaxLoc(cv.matchTemplate(gray, glass, cv.TM_CCOEFF_NORMED))
        ecc, warp = cv.findTransformECC(glass, gray, np.float32([[1, 0, x], [0, 1, y]]),
                                        cv.MOTION_AFFINE, (cv.TERM_CRITERIA_COUNT | cv.TERM_CRITERIA_EPS,
                                                           30, .00001), None, 3)
        fixed = np.float32([[55, 41], [127, 37], [124, 162], [50, 164]]) @ warp[:, :2].T + warp[:, 2]
        mask = np.zeros_like(gray)
        cv.fillConvexPoly(mask, fixed.round().astype('int32'), 1)
        a, b, c = [im[mask > 0] for im in images]
        (old, _), (first, one), (last, two) = [read(im, warp) for im in images]
        # The original A has low contrast in two frames. Report all three
        # decoded strings separately, even if the two edited slots agree.
        yield dict(frame=t, ecc=float(ecc), original=old, first=first, second=last,
                   rawOK=old == [119, 115, 113], firstOK=first == [119, 115, 121],
                   secondOK=last == [119, 57, 121], slotsOK=first[1:] == [115, 121] and last[1:] == [57, 121],
                   protected=int(np.any((a != b) | (a != c), 1).sum()),
                   firstDelta=abs(one[2][3] - one[2][0]), secondDelta=abs(two[2][3] - two[2][0]))


def route(stages, times, folder):
    tracking = json.loads((folder / 'keep.fw').read_bytes())['clips'][-1]['plane']['frames']
    y, x = np.mgrid[195:502, 422:1203]
    for t, hit in zip(times, tracking, strict=True):
        u, v = uv(np.float32(hit['q']) * [1920, 1080], x, y)
        digit = folder.name == 'foehrich'
        target = (u > 0) & (u < 1) & (v > 0) & (v < 1)
        area = target & (u >= .52) if digit else target
        images = [load(f / f'{t:08}.png')[195:502, 422:1203].copy() for f in stages]
        values = []
        for im in images:
            blue, green, red = cv.split(im.astype('float32'))
            amber = np.maximum(0., np.minimum(red-blue, 1.56*(green-blue)))
            high = (amber > 70) & area
            residual = abs(amber - cv.GaussianBlur(amber, (9, 9), 1.15))
            values.append([float(np.percentile(amber[area], 90)), float(high.sum()/area.sum()),
                           float(np.percentile(green[area], 92)), float(residual[high].mean()) if high.any() else 0.])
        a, b, c = images
        fixed = target & (u < .40) if digit else np.zeros_like(target)
        seam = []
        if digit:
            # A dark cut between the lit U and the new digit is visible
            # even when the average colour of the display looks right.
            q = np.float32(hit['q']) * [1920, 1080] - [422.5, 195.5]
            rect = np.float32([[0, 0], [60, 0], [60, 40], [0, 40]]) - .5
            warp = cv.getPerspectiveTransform(np.float32(q), rect)
            for image in images:
                band = cv.warpPerspective(image, warp, (60, 40))[10:31, 28:36]
                seam.append(float(abs(np.diff(band.astype('float32'), axis=1)).mean()))
        yield dict(frame=t, original=values[0], first=values[1], second=values[2],
                   seam=seam,
                   protected=int(np.any((a != b) | (a != c), 2)[fixed].sum()))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('exe', type=Path)
    parser.add_argument('results', type=Path)
    args = parser.parse_args()
    for name, probe in [('meter', lcd), ('foehrich', route), ('city-wide', route)]:
        folder = args.results / name
        if not folder.is_dir():
            continue
        frames = list(range(*CASES[name]['range']))
        stages = []
        for label in ['source', *CASES[name]['words'][1:]]:
            target = folder / ('display-' + label)
            Cli(folder / (label + '.fw'), args.exe.resolve()).frames(frames, target)
            stages.append(target)
        rows = list(probe(stages, frames, folder))
        (folder / 'display.json').write_text(json.dumps(rows, indent=2), encoding='utf8')
        print(name, len(rows), 'frames, protected changes', sum(row['protected'] for row in rows))
        if name == 'meter':
            for key in ['rawOK', 'firstOK', 'secondOK', 'slotsOK']:
                print(key, 'misses', [r['frame'] for r in rows if not r[key]])
            print('mean bar contrast difference', np.mean([r['firstDelta'] for r in rows]))
        else:
            if name == 'foehrich':
                print('seam contrast, original and both edits',
                      np.mean([r['seam'] for r in rows], axis=0).round(3))
            print('amber p90, lit fraction, green p92, local detail')
            raw = np.array([r['original'] for r in rows])
            for key in ['first', 'second']:
                print(key, 'MAE', abs(raw - np.array([r[key] for r in rows])).mean(0).round(3))

