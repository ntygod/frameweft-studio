"""One moving, blurred, tightly printed registration. Use the original
CC0 footage linked in docs/Field.md. No downloads or video encoding.
Append --digits for the three successive, single-digit edits only.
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

# Measured on the original frames before the detection and paint fixes.
# Centre, slope and offset of the lower edge of the dark trim, then
# horizontal and vertical extents of the digits relative to that edge.
BANDS = {
    390: (1134, 637, 0.2642, -19.59, -25, 25, 3.1, 35.32),
    405: (1167, 650, 0.2662, -20.29, -27, 24, 3.33, 35.85),
    420: (1195, 644, 0.2663, -21.08, -26, 26, 3.73, 36.97),
    435: (1233, 654, 0.2679, -21.72, -28, 27, 3.87, 37.58),
    449: (1284, 681, 0.2693, -21.83, -28, 28, 3.83, 38.18),
    450: (1290, 694, 0.2692, -23.33, -30, 27, 3.79, 37.95),
    451: (1295, 697, 0.2687, -21.35, -30, 28, 3.89, 38.17),
    465: (1429, 743, 0.2693, -22.02, -29, 30, 4.21, 38.9),
    480: (1513, 750, 0.2714, -22.24, -32, 30, 4.3, 39.81),
    495: (1564, 777, 0.2725, -22.53, -32, 33, 4.54, 40.81),
}


# Top seam of the diagonal foreground, from the unchanged video. Leave
# four rows of clearance for chroma subsampling and seam thickness.
ROOF = (832, 835, 838, 840, 848, 848, 849, 858, 868, 874, 881, 883,
        887, 890, 892, 896, 899, 903, 902, 899, 900, 899, 898)


def crossing(cli, fw, out, op):
    dst = out / 'crossing.fw'
    cli.run('edit', '-', dst, data=dict(op, start=346, end=533, text='58214'))
    frames = list(range(510, 533))
    cli.frames(frames, out / 'original')
    Cli(dst, fw).frames(frames, out / 'crossing')
    y, x = np.ogrid[765:1005, 1660:1920]

    def region(t, key):
        data = np.fromfile(out / key / f'{t:08d}.png', dtype=np.uint8)
        return cv.imdecode(data, cv.IMREAD_COLOR)[765:1005, 1660:1920]

    roof, edge, visible = 0, 0, 0
    for t, band in zip(frames, ROOF):
        delta = np.any(region(t, 'crossing') != region(t, 'original'), axis=-1)
        v = y + .691*(x - 1800) - band
        roof += int((delta & (v >= 4)).sum())
        edge += int((delta & (v >= -2) & (v < 4)).sum())
        visible += int((delta & (v < -2)).any())
    return roof, edge, visible


def measure(folder, t, band):
    x, y, slope, b, left, right, top, bottom = band

    def read(key):
        data = np.fromfile(folder / key / f'{t:08d}.png', dtype=np.uint8)
        raw = cv.imdecode(data, cv.IMREAD_COLOR)
        return raw[y-72:y+72, x-106:x+106].astype(float)

    raw, redraw, erase, edit = map(read, ('raw', 'redraw', 'erase', 'edit'))
    yy, xx = np.mgrid[-72:72, -106:106]
    v = yy - slope*xx - b
    target = (v > top-1) & (v <= bottom+1) & (xx >= left-1) & (xx <= right+1)
    lower = (v > bottom+1.4) & (v < bottom+7) & (xx > left-6) & (xx < right+6)
    gutter = (v < -0.5) & (v >= -10) & (abs(xx) < 77)
    changed = np.any(raw != edit, axis=-1)
    # Only a proxy for the unknown background. Interpolate each scan
    # line from two separate strips outside the original lettering.
    bins = np.rint(v).astype(int)
    bg = np.zeros_like(raw)
    for j in np.unique(bins[target]):
        row = bins == j
        a = np.mean(raw[row & (xx < left-6) & (xx >= left-22)], axis=0)
        z = np.mean(raw[row & (xx > right+6) & (xx <= right+22)], axis=0)
        bg[row] = a + ((xx[row]-left+14) / (right-left+28))[:, None] * (z-a)
    return [np.mean(np.abs(redraw-raw)[target]), np.mean(np.abs(erase-bg)[target]),
            int((changed & gutter).sum()), int((changed & target).sum()),
            int((lower & np.any(erase != raw, axis=-1)).sum())]


def readings(src, fw):
    found = first = 0
    with Session(src, fw) as session:
        for t, (x, y, *_) in BANDS.items():
            hit = session.call('pick_object', frame=t, point=[x, y])
            guess = hit['candidates'][0]
            if guess['role'] == 'text':
                found += 1
                read = session.call('read_line', id=hit['source']['id'], frame=t, quad=guess['quad'])
                texts = [v['text'] for v in read['candidates']]
                first += int(texts[:1] == ['23762'])
    return found, first


def digits(fw, out, layer):
    # Fix these boxes on the original board, before measuring the changes.
    # Each window samples the core of one digit, excluding the gap and halo.
    windows = [[.06 + .18*i, .11, .12, .79] for i in range(5)]
    previous = out / 'keep.fw'
    reports = {}
    for word, at in [('23262', 2), ('23862', 2), ('23832', 3)]:
        cli = Cli(previous, fw)
        dest = out / (word + '.fw')
        cli.run('edit', '-', dest, data=dict(op='typeset', id=layer, start=at, end=at+1,
                                            text=word[at], restore='glyph'))
        report = cli.audit_follow(dest, 390, 496, layer, windows=windows,
                                  allowed=[.02 + .18*at, 0, .22, 1])
        reports[word] = report
        (out / (word + '.json')).write_text(json.dumps(report, indent=2), encoding='utf8')
        assert not report['partial'] and not report['unmapped']
        assert report['total']['changedFrames'] == 106 and not report['outside']['pixels']
        assert [i for i, w in enumerate(report['windows']) if w['pixels']] == [at]
        previous = dest
    print(json.dumps(dict(folder=str(out), windows={
        word: [w['pixels'] for w in r['windows']] for word, r in reports.items()})))


def run(fw, video, mode=None):
    (ROOT / '.ai-work').mkdir(exist_ok=True)
    out = Path(mkdtemp(prefix='number-', dir=ROOT / '.ai-work'))
    src = out / 'source.fw'
    media = json.loads(subprocess.check_output([fw, 'from-video', video, src]))
    assert (media['width'], media['height'], media['frames']) == (1920, 1080, 573)
    cli = Cli(src, fw)
    first = cli.run('pick', 450, 1290, 694)['candidates'][0]
    assert first['role'] == 'text' and first['projected']
    clip = media['clip']
    # OCR is a suggestion only. Use the confirmed original for every run.
    suggestion = cli.read_line(clip, 450, first['quad'])
    op = dict(op='patch', id=clip, t=450, start=390, end=496, original='23762',
              projected=True, quad=first['quad'], rect=first['rect'], fitStyle=True, repair='detail')
    if mode == '--digits':
        keep = out / 'keep.fw'
        cli.run('edit', '-', keep, data=dict(op, text='23762', keepOriginal=True))
        assert cli.audit_range(keep, 390, 496)['same']
        return digits(fw, out, json.loads(keep.read_bytes())['clips'][-1]['id'])
    span = cli.run('text-span', clip, 450, '--quad', json.dumps(first['quad']))
    cli.frames(list(BANDS), out / 'raw')
    for key, word in [('keep', '23762'), ('redraw', '23762'), ('erase', ''), ('edit', '58214')]:
        dest = out / (key + '.fw')
        cli.run('edit', '-', dest, data=dict(op, text=word, keepOriginal=key == 'keep'))
        if key == 'keep':
            assert cli.audit_range(dest, 390, 496)['same']
            continue
        Cli(dest, fw).frames(list(BANDS), out / key)
    delta = cli.audit_range(dest, 389, 497)['total']
    assert (delta['changedFrames'], delta['first'], delta['last']) == (106, 390, 495)
    roof, edge, visible = crossing(cli, fw, out, op)
    rows = np.array([measure(out, t, v) for t, v in BANDS.items()])
    found, best = readings(src, fw)
    print(json.dumps(dict(folder=str(out), picks=found, correct=best, reading=suggestion,
                          suggested=[span['start'], span['end']],
                          redraw=round(rows[:, 0].mean(), 3), eraseEstimate=round(rows[:, 1].mean(), 3),
                          roof=roof, seam=edge, visible=visible, below=int(rows[:, 4].sum()),
                          trim=int(rows[:, 2].sum()), active=int(np.count_nonzero(rows[:, 3])))))
    assert roof == 0 and visible == len(ROOF)
    assert not rows[:, 2].any() and rows[:, 3].all()


if __name__ == '__main__':
    run(*sys.argv[1:])
