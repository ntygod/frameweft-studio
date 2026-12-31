"""Local field check with L. Shyamal's CC0 'Train street 20220807 1205.webm'.
Supply the unchanged video. No download, OCR or account is required.
"""
import json
from pathlib import Path
import subprocess
import sys
from tempfile import mkdtemp

import cv2 as cv
import numpy as np

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'clients/python'))
from frameweft import Cli, Session

# Slope and intercept measured on the unedited horizontal trim. Keep a
# wider band on both sides. These coordinates do not follow the solution.
TRIM = [
    (.3465, 864.1), (.3486, 869.6), (.3505, 875.6), (.3516, 883.0),
    (.3508, 892.0), (.3483, 902.7), (.3467, 913.2), (.3439, 924.8),
    (.3452, 933.2), (.3449, 942.8), (.3434, 953.3), (.3416, 964.5),
    (.3393, 977.7), (.3403, 986.2),
]


def run(exe, video):
    (ROOT / '.ai-work').mkdir(exist_ok=True)
    out = Path(mkdtemp(prefix='train-', dir=ROOT / '.ai-work'))
    project = out / 'source.fw'
    source = json.loads(subprocess.check_output([exe, 'from-video', video, project]))
    assert (source['width'], source['height'], source['frames']) == (1080, 1920, 216)
    cli = Cli(project, exe)
    hit = cli.run('pick', 33, 846, 1197)
    title = hit['candidates'][0]
    assert title['role'] == 'text' and title['projected']
    clip = source['clip']
    span = cli.run('text-span', clip, 33, '--quad', json.dumps(title['quad']))
    with Session(project, exe) as session:
        other = session.call('text_span', id=clip, frame=33, rect=title['rect'], quad=title['quad'])
    assert other['path'] == span['path']
    start, end = span['start'], span['end']
    assert start <= 33 < end and span['needsReview']
    frames = list(range(20, 36))
    cli.frames(frames, out / 'original')
    op = dict(op='patch', id=clip, t=33, start=start, end=end,
              original='HARACO', fitStyle=True, repair='detail',
              rect=title['rect'], projected=True, quad=title['quad'])
    for mode, word in [('keep', 'HARACO'), ('self', 'HARACO'), ('erase', ''), ('edit', 'MARINO')]:
        file = out / (mode + '.fw')
        cli.run('edit', '-', file, data=dict(op, text=word, keepOriginal=mode == 'keep'))
        if mode == 'keep':
            assert cli.audit_range(file, start, end)['same']
        else:
            Cli(file, exe).frames(frames if mode == 'edit' else [33], out / mode)

    def read(mode, t):
        data = np.fromfile(out / mode / f'{t:08d}.png', dtype=np.uint8)
        return cv.imdecode(data, cv.IMREAD_COLOR)

    y, x = np.ogrid[950:1440, 600:1080]
    protected, active = {}, []
    for t in frames:
        changed = np.any(read('original', t) != read('edit', t), axis=2)
        if changed.any():
            active.append(t)
        if 21 <= t < 35:
            m, b = TRIM[t - 21]
            protected[t] = int((changed[950:1440, 600:1080] & (abs(y - (m*x+b)) <= 11)).sum())
        if not start <= t < end:
            assert not changed.any()
    region = np.int32([[743, 1133], [955, 1179], [961, 1278], [748, 1215]])
    area = cv.fillConvexPoly(np.zeros((1920, 1080), np.uint8), region, 1).astype(bool)
    raw = read('original', 33)
    mae = float(cv.absdiff(raw, read('self', 33))[area].mean())
    # Signed horizontal edge projection. This can expose residual original
    # stems but does not measure realism or recover a ground-truth clean plate.
    def edges(im):
        lum = cv.cvtColor(im, cv.COLOR_BGR2GRAY).astype(np.float32)
        return (lum[:, 4:] - lum[:, :-4])[area[:, 2:-2]]
    before = edges(raw)
    residual = float(before @ edges(read('erase', 33)) / (before @ before))
    print(json.dumps(dict(folder=str(out), interval=[start, end], changed=active,
                          trim=protected, redraw=round(mae, 3), residual=round(residual, 4))))
    assert 33 in active and 35 not in active and len(active) >= 12
    assert not any(protected.values()) and mae < 5 and abs(residual) < 0.15


if __name__ == '__main__':
    run(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
