"""Reproduce the Greenfield edits using the original WebM, without saved geometry.

Run with fw.exe and the CC0 source in docs/Field.md. The fixed windows below
are only measurement regions. No corners or tracking hints go into the edit.
"""
import hashlib
import json
from pathlib import Path
import sys
from tempfile import mkdtemp

import cv2 as cv
import numpy as np

from edit_controls import CORNERS, ROOT, Run

VIDEO = '576d8c7f1b3c12f82fd2cdfaea4efc115e06e50a66259f8a58cb9f5f6f577fa5'
WINDOWS = {
    1252: [(267, 300), (337, 323), (340, 358), (271, 341)],
    1254: [(315, 294), (384, 316), (388, 353), (319, 335)],
    1257: [(369, 269), (448, 294), (453, 331), (374, 312)],
    1258: [(392, 262), (474, 287), (479, 323), (398, 305)],
    1260: [(451, 248), (535, 274), (540, 310), (457, 292)],
    1264: [(593, 218), (681, 246), (685, 282), (598, 264)],
    1344: [(-2006, -281), (125, 12), (171, 142), (-1828, -17)],
    1345: [(-2239, -239), (45, -12), (104, 115), (-2007, 26)],
}


def prepare(run, video):
    with open(video, 'rb') as file:
        assert hashlib.file_digest(file, 'sha256').hexdigest() == VIDEO, 'Different source'
    src = run.out / 'source.fw'
    run.cli(video).run('from-video', src)
    track = run.project(src)['clips'][0]['id']
    picked = run.cli(src).run('pick', 1290, 1065, 170)
    quad = next(c['quad'] for c in picked['candidates'] if c['role'] == 'text')
    span = run.cli(src).run('text-span', track, 1290, '--quad', json.dumps(quad))
    print('suggested span', span['start'], span['end'])
    assert span['start'] <= 1252 and span['end'] >= 1346
    xs, ys = zip(*quad)
    keep = run.edit(src, 'keep', dict(
        op='patch', id=track, t=1290, start=1245, end=1346, quad=quad,
        original='GREENFIELD', text='GREENFIELD', projected=True, keepOriginal=True,
        rect=[min(xs), min(ys), max(xs)-min(xs), max(ys)-min(ys)],
        fitStyle=True, repair='detail'))
    layer = run.project(keep)['clips'][-1]['id']
    mapping = run.cli(keep).surface_map(layer, dict(
        frame=1245, end=1346, space='surface', points=CORNERS))
    (run.out / 'map.json').write_text(json.dumps(mapping, indent=2), encoding='utf8')
    assert [f['frame'] for f in mapping['frames'] if f.get('points')] == list(range(1249, 1346))

    def change(base, name, text):
        return run.edit(base, name, dict(op='set', id=layer, values=dict(text=text)))

    first = change(keep, 'first', '格林菲尔德')
    return src, change(keep, 'erase', ''), first, change(first, 'second', '格林菲尔德站')


def check(run, projects):
    for p in projects:
        run.cli(p).frames(list(WINDOWS), run.out / p.stem)
    for t, points in WINDOWS.items():
        mask = cv.fillPoly(np.zeros((1080, 1920), np.uint8), [np.int32(points)], 1).astype(bool)

        def sample(p):
            data = np.fromfile(run.out / p.stem / f'{t:08d}.png', np.uint8)
            return cv.imdecode(data, cv.IMREAD_COLOR)[mask, ::-1].astype(np.float32)

        raw, erase, first, second = map(sample, projects)
        y, blank, one, two = [rgb @ [.2126, .7152, .0722] for rgb in (raw, erase, first, second)]
        # Reflections may also be bright. These counts are alarms, not OCR.
        lit = np.count_nonzero((y > 165) & (blank > 165))
        yellow = np.count_nonzero(np.minimum(erase[:, 0], erase[:, 1]) - erase[:, 2] > 40)
        print(t, 'still bright', lit, 'yellow', yellow)
        assert lit <= 8 and yellow <= 8, t
        if t in (1260, 1264):
            def contrast(v):
                return np.ptp(np.percentile(v, [6, 96]))

            assert min(contrast(one), contrast(two)) > .75 * contrast(y), t
            assert not np.array_equal(first, second), t


def check_flashes(run, first):
    # Revert three isolated exposures through the same opacity channel a
    # user can animate. Check both detection and absence of collateral edits.
    layer = run.project(first)['clips'][-1]['id']
    dropped = [1290, 1325, 1334]
    keys = [[t + d, abs(d)] for t in dropped for d in (-1, 0, 1)]
    fault = run.edit(first, 'flashes', dict(
        op='keyframes', id=layer, values=dict(opacity=keys)))
    audit = run.cli(first).audit_range(fault, 1245, 1346)
    (run.out / 'differences.json').write_text(json.dumps(audit, indent=2), encoding='utf8')
    assert audit['total']['spans'] == [[t, t + 1] for t in dropped]
    for p in (first, fault):
        result = run.cli(p).run('continuity', layer)
        (run.out / (p.stem + '-review.json')).write_text(
            json.dumps(result, ensure_ascii=False, indent=2), encoding='utf8')
        found = sorted(f['t'] for f in result['worstFrames'] if f['kind'] == 'flash')
        print(p.stem, 'flashes', found, 'limited', result['limitedTemporalFrames'])
        if p == first:
            assert result['limitedTemporalFrames'] > 0
            assert not found
        else:
            assert found == dropped


if __name__ == '__main__':
    (ROOT / '.ai-work').mkdir(exist_ok=True)
    folder = Path(mkdtemp(prefix='greenfield-', dir=ROOT / '.ai-work'))
    print(folder)
    run = Run(sys.argv[1], folder)
    projects = prepare(run, sys.argv[2])
    check(run, projects)
    check_flashes(run, projects[2])
