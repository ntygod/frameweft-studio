"""Compare replacement digits to the same physical split-flap board after it changes.

Only the opening 16 frames are given to the editor. See docs/Field.md for
the original CC0 WebM. Needs FFmpeg on PATH, numpy and opencv-python.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
from tempfile import mkdtemp

import cv2 as cv
import numpy as np

from field_prints import CASES, ROOT, Cli


# Center x, y and rise over half of the row. Each box is 24 x 20 px.
# The camera moves. Positions refer to frame 7 of the first exposure.
ROWS = [
    ("26", "26", 458, 131.7, 3.4),
    ("27", "27", 458, 155, 3.2),
    ("16", "15", 458.5, 178.4, 3.1),
    ("26", "11", 459, 202.5, 3),
    ("27", "34", 459, 226.6, 2.8),
    ("15", "12", 459.5, 250.8, 2.6),
    ("11", "25", 459.5, 276, 2.4),
    ("34", "17", 460, 301, 2.2),
    ("12", "12", 460, 326.5, 2),
    ("25", "25", 460, 353, 1.8),
]
# Zero-based source row and column, transcribed before the board turns.
EXAMPLES = {"1": (2, 0), "2": (0, 0), "3": (7, 0), "4": (7, 1), "5": (9, 1), "7": (1, 1)}
FRAMES = list(range(16))
SIZE = [640, 480]


def corners(i):
    _, _, x, y, slope = ROWS[i]
    return np.array([[x-12, y+slope-10], [x+12, y-slope-10],
                     [x+12, y-slope+10], [x-12, y+slope+10]], dtype=float)


def sample(digit):
    row, col = EXAMPLES[digit]
    assert ROWS[row][0][col] == digit
    a, b, c, d = corners(row) / SIZE
    left = .5 + (col-1) * .4
    right = left + .4
    quad = np.array([a + left*(b-a), a + right*(b-a), d + right*(c-d), d + left*(c-d)])
    return dict(digit=digit, quad=quad.tolist())


def shifts(first, other):
    # Register on the two unchanged outer rows. No pixel from the six test
    # rows influences the fit. Rows 2 and 9 are held out as camera controls.
    result = []
    for i in (0, 9):
        x, y = np.rint(corners(i).mean(0)).astype(int)
        templ = first[y-10:y+10, x-13:x+13]
        area = other[y-24:y+54, x-24:x+48]
        corr = cv.matchTemplate(area, templ, cv.TM_CCOEFF_NORMED)
        _, peak, _, (u, v) = cv.minMaxLoc(corr)
        assert peak > .8 and 0 < u < corr.shape[1]-1 and 0 < v < corr.shape[0]-1

        def vertex(a, b):
            d = a+b-2*peak
            return .5*(a-b)/d if d < 0 else 0

        result.append([u-11+vertex(corr[v, u-1], corr[v, u+1]),
                       v-14+vertex(corr[v-1, u], corr[v+1, u])])
    return np.array(result)


def panel(frame, shift, i):
    q = corners(i)
    ratio = (q[:, 1:2] - ROWS[0][3]) / (ROWS[-1][3] - ROWS[0][3])
    q += (1-ratio)*shift[0] + ratio*shift[1]
    ref = np.float32([[0, 0], [24, 0], [24, 20], [0, 20]])
    transform = cv.getPerspectiveTransform(ref, q.astype('float32'))
    y, x = np.mgrid[:20, :24]
    centers = np.stack([x+.5, y+.5], 2).astype('float32')
    uv = cv.perspectiveTransform(centers, transform) - .5
    registered = cv.remap(frame, uv, None, cv.INTER_CUBIC)
    return cv.cvtColor(registered, cv.COLOR_BGR2GRAY)[1:-1, 1:-1]


def grade(render, truth):
    error = np.abs(render.astype('float32') - truth)
    a, b = render > 125, truth > 125
    return dict(mae=float(error.mean()), iou=float(np.sum(a & b) / np.sum(a | b)))


def read_frames(cli, folder):
    cli.frames(FRAMES, folder)
    return [cv.imdecode(np.fromfile(folder / f'{t:08}.png', dtype='uint8'), cv.IMREAD_COLOR)
            for t in FRAMES]


def write(file, data):
    file.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding='utf-8')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('exe', type=Path)
    parser.add_argument('video', type=Path)
    parser.add_argument('--ffmpeg', default='ffmpeg')
    args = parser.parse_args()
    fw, source = args.exe.resolve(), args.video.resolve()
    with source.open('rb') as file:
        if hashlib.file_digest(file, 'sha256').hexdigest() != CASES['platform']['sha256']:
            raise SystemExit('Use the original split-flap WebM in tests/field_prints.json')
    work = ROOT / '.ai-work'
    work.mkdir(exist_ok=True)
    folder = Path(mkdtemp(dir=work, prefix='station-board-'))
    print(folder, flush=True)
    # A physically separate file for the edit. The later display must not
    # be available to tracking, style fitting or automatic gap filling.
    video = folder / 'opening.mkv'
    subprocess.run([args.ffmpeg, '-v', 'error', '-i', source, '-map', '0:v:0', '-an',
                    '-frames:v', '16', '-c:v', 'copy', video], check=True)
    initial = folder / 'opening.fw'
    opened = Cli(video, fw).run('from-video', initial)
    assert opened['frames'] == len(FRAMES)
    before = Cli(initial, fw)
    first = json.loads(initial.read_bytes())['clips'][0]['id']
    shots = {'input': read_frames(before, folder / 'input')}
    trials = {}
    for i, (old, new, *_) in enumerate(ROWS):
        if old == new:
            continue
        dest = folder / f'row-{i+1}'
        dest.mkdir()
        q = corners(i) / SIZE
        rect = [*q.min(0), *(q.max(0)-q.min(0))]
        patch = dict(op='patch', id=first, t=7, start=0, end=16, quad=q.tolist(), rect=rect,
                     repair='detail', fitStyle=True, keepOriginal=True, projected=True,
                     manual=False, original=old, text=old)
        base = dest / 'keep.fw'
        before.run('edit', '-', base, data=patch)
        layer = json.loads(base.read_bytes())['clips'][-1]['id']
        needed = {b for a, b in zip(old, new) if a != b}
        solve = dict(op='solve', id=layer, t=7, change=dict(
            task='digits', digitSamples=[sample(x) for x in sorted(needed)]))
        prepared = dest / 'sampled.fw'
        receipt = Cli(base, fw).run('edit', '-', prepared, data=solve)
        checks = receipt['effects'][0]['observation']['shapeChecks']
        assert {s['digit'] for s in checks} == needed
        write(dest / 'receipt.json', receipt)
        no_change = before.audit_range(prepared, 0, 16)
        assert no_change['same']
        edit = dict(op='typeset', id=layer, start=0, end=2, text=new, restore='glyph')
        write(dest / 'actions.json', [patch, solve, edit])
        trials[i] = {}
        for label, project in [('system', base), ('sampled', prepared)]:
            changed = dest / f'{label}-edit.fw'
            cli = Cli(project, fw)
            cli.run('edit', '-', changed, data=edit)
            allowed = [.5, 0, .5, 1] if old[0] == new[0] else [0, 0, 1, 1]
            audit = cli.audit_follow(changed, 0, 16, layer, allowed=allowed, windows=[allowed])
            write(dest / f'{label}-bounds.json', audit)
            assert not audit['unmapped'] and not audit['partial'] and not audit['outside']['pixels']
            assert audit['total']['changedFrames'] == 16
            after = Cli(changed, fw)
            if label == 'sampled':
                info = after.surface(layer, 7, dest / 'layers.png', mode='layers')
                cells = [j for j, (a, b) in enumerate(zip(old, new)) if a != b]
                assert info['digitSamples']['sampledCells'] == cells
            trials[i][label] = read_frames(after, dest / label)
        if i == 2:
            # Removing a sample must also undo its photographic treatment.
            reverted = dest / 'unmarked.fw'
            after.run('edit', '-', reverted, data=dict(
                op='solve', id=layer, t=7, change=dict(task='digits', remove=True)))
            check = Cli(reverted, fw).audit_range(dest / 'system-edit.fw', 0, 16)
            assert check['same']

    # Read the photographed answer only after all candidate frames exist.
    later = folder / 'later.fw'
    Cli(source, fw).run('from-video', later)
    Cli(later, fw).frames([t+177 for t in FRAMES], folder / 'later')
    shots['later'] = [
        cv.imdecode(np.fromfile(folder / 'later' / f'{t+177:08}.png', dtype='uint8'), cv.IMREAD_COLOR)
        for t in FRAMES
    ]

    def gray(frame):
        return cv.cvtColor(frame, cv.COLOR_BGR2GRAY).astype('float32')

    anchor = gray(shots['input'][7])
    geometry = {k: [shifts(anchor, gray(im)) for im in v] for k, v in shots.items()}
    rows = []
    for i, (old, new, *_) in enumerate(ROWS):
        for label, images in trials.get(i, {'unchanged': shots['input']}).items():
            scores = [grade(panel(images[t], geometry['input'][t], i),
                            panel(shots['later'][t], geometry['later'][t], i)) for t in FRAMES]
            avg = {k: float(np.mean([s[k] for s in scores])) for k in scores[0]}
            print(f'{old} -> {new}  {label:9s}  MAE {avg["mae"]:.3f}  IoU {avg["iou"]:.3f}')
            rows.append(dict(row=i+1, old=old, new=new, mode=label, scores=scores, avg=avg))
    write(folder / 'scores.json', rows)
    paired = {}
    for mode in ('system', 'sampled'):
        group = [s for r in rows if r['mode'] == mode for s in r['scores']]
        paired[mode] = np.array([s['mae'] for s in group])
        avg = paired[mode].mean()
        overlap = np.mean([s['iou'] for s in group])
        print(f'{len(group)} row-frames  {mode:9s}  MAE {avg:.3f}  IoU {overlap:.3f}')
    delta = paired['sampled'] - paired['system']
    print(f'Lower / equal / higher MAE: {(delta < 0).sum()} / {(delta == 0).sum()} / {(delta > 0).sum()}')


if __name__ == '__main__':
    main()

