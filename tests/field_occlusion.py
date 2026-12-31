"""Check both the original four corners and a new click on the Choiseul sign.

Run with fw.exe and the Commons 480p VP9 transcode described in docs/Field.md.
The windows cover parts of the pedestrian, not the whole silhouette. The
unobstructed frame must show separate contributions from repair and new ink.
"""
import hashlib
from pathlib import Path
import sys
from tempfile import mkdtemp

import cv2 as cv
import numpy as np

from edit_controls import ROOT, Run

VIDEO = '834e27e545989a37a9e63d3dea2c895d1140b23724a47f789b02cc92e535700e'
CORNERS = [[.0468, .1625], [.2026, .4104], [.1838, .4729], [.0211, .2563]]
# Half-open samples on the source, independent of any tracking result.
WINDOWS = {
    1297: [(200, 296, 218, 310)],
    1298: [(184, 271, 203, 301)],
    1299: [(171, 253, 197, 293)],
    1300: [(145, 245, 201, 303)],
    1301: [(122, 230, 175, 282)],
    1302: [(85, 194, 140, 247)],
    1303: [(82, 246, 143, 297), (130, 244, 165, 274)],
    1304: [(65, 257, 106, 299)],
}


def read(folder, t):
    data = np.fromfile(folder / f'{t:08d}.png', np.uint8)
    return cv.imdecode(data, cv.IMREAD_COLOR)


def check(r, src, quad, name):
    xs, ys = zip(*quad)
    keep = r.edit(src, name, dict(
        op='patch', id=r.project(src)['clips'][0]['id'], t=1320, start=1245, end=1350,
        original='Zen Bar', text='Zen Bar', projected=True, quad=quad,
        rect=[min(xs), min(ys), max(xs)-min(xs), max(ys)-min(ys)],
        fitStyle=True, keepOriginal=True, repair='detail'))
    layer = r.project(keep)['clips'][-1]
    control = [read(r.out / 'raw', 1320)]
    for mode, text in [('erase', ''), ('edit', 'Zen Tea')]:
        label = f'{name}-{mode}'
        doc = r.edit(keep, label, dict(op='set', id=layer['id'], values=dict(text=text)))
        r.cli(doc).frames([*WINDOWS, 1320], r.out / label)
        for t, boxes in WINDOWS.items():
            diff = read(r.out / 'raw', t) != read(r.out / label, t)
            for x, y, right, bottom in boxes:
                assert not diff[y:bottom, x:right].any(), (label, t, x, y)
        control.append(read(r.out / label, 1320))
    raw, blank, edit = [a[120:225, 82:174] for a in control]
    assert (raw != blank).any() and (edit != blank).any() and (edit != raw).any(), name
    print(name, 'foreground unchanged, clear control repaired and redrawn')


def main(exe, video):
    with open(video, 'rb') as file:
        assert hashlib.file_digest(file, 'sha256').hexdigest() == VIDEO, 'Different source'
    (ROOT / '.ai-work').mkdir(exist_ok=True)
    out = Path(mkdtemp(prefix='choiseul-', dir=ROOT / '.ai-work'))
    r = Run(exe, out)
    src = out / 'source.fw'
    r.cli(video).run('from-video', src)
    r.cli(src).frames([*WINDOWS, 1320], out / 'raw')
    print(out)
    check(r, src, CORNERS, 'manual')
    choices = r.cli(src).run('pick', 1320, 78, 155)['candidates']
    check(r, src, next(c['quad'] for c in choices if c['role'] == 'text'), 'click')


if __name__ == '__main__':
    main(*sys.argv[1:])
