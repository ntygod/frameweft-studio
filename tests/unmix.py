"""Compare a baked H.264 overlay with the original shapes and an unseen sky."""
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import mkdtemp

import cv2 as cv
import numpy as np

W, H = (960, 540)
left, t, w, h = (94, 92, 318, 183)
area = np.s_[t:t + h, left:left + w]
target = np.s_[t:t + h, left + 445:left + w + 445]


def graphic():
    v, u = (np.mgrid[:h, :w].astype(float) + 0.5) / 1.5

    def line(x, y, x2, y2, r):
        k = np.clip(((u - x) * (x2 - x) + (v - y) * (y2 - y)) / ((x2 - x) ** 2 + (y2 - y) ** 2), 0, 1)
        d = np.hypot(u - x - (x2 - x) * k, v - y - (y2 - y) * k)
        return np.clip((r - d) * 1.5 + 0.5, 0, 1)
    orange = np.maximum(line(48, 78, 79, 38, 14), line(79, 38, 105, 79, 14))
    cyan = line(103, 79, 134, 41, 14)
    dot = line(165, 42, 165, 43, 15)
    arc = line(142, 79, 165, 79, 5)
    shape = np.maximum.reduce([orange, cyan, dot, arc])
    shadow = cv.GaussianBlur(np.roll(shape, (8, 4), (0, 1)), (0, 0), 5) * 0.33
    grad = np.clip((u - 50) / 58, 0, 1)[..., None]
    paint = np.array([72, 230, 255]) * (1 - grad) + np.array([70, 65, 255]) * grad
    dest = np.zeros((h, w, 4))
    for a, col in [(shadow, [34, 15, 15]), (orange * 0.76, paint), (cyan * 0.57, [226, 216, 36]), (dot * 0.79, [94, 243, 178]), (arc * 0.52, [229, 249, 246])]:
        dest[:, :, :3] = dest[:, :, :3] * (1 - a[..., None]) + a[..., None] * col
        dest[:, :, 3] = dest[:, :, 3] * (1 - a) + a
    dest[:, :, :3] /= np.maximum(dest[:, :, 3:], 1e-07)
    dest[:, :, 3] *= 255
    return np.uint8(np.rint(dest))


def bgr(text):
    return np.float32([int(text[k:k + 2], 16) for k in (4, 2, 0)])


def mix(a, b, f):
    return a + np.clip(f, 0, 1)[..., None] * (b - a)


def held_out_sky():
    i = 48
    s = i // 32
    rng = np.random.default_rng(18 + s)
    sky, light, warm, sun, hill = ('483366', 'a15b76', 'ffb47f', 'fff3c0', '402e50')
    x, y = np.meshgrid(np.arange(W, dtype='f'), np.arange(H, dtype='f'))
    sx, sy = 233, 227
    c = mix(bgr(sky), bgr(light), y / 294)
    c = mix(c, bgr(warm), (y / 338) ** 2.7)
    d = np.hypot(x - sx, y - sy)
    c = mix(c, bgr(sun), 0.37 * np.exp(-(d / 145) ** 2))
    c = mix(c, bgr(sun), 42.5 - d)
    skytexture = rng.normal(0, 1, (110, 190)).astype('f')
    for k in range(4):
        texture = cv.resize(skytexture[:10 + k * 11, :18 + k * 13], (W + 100, H), interpolation=cv.INTER_CUBIC)
        texture = texture[:, 100 - i:100 - i + W]
        c = mix(c, bgr(sun), np.maximum(0, texture - 1.1) * 0.05 * np.clip(y / 200, 0, 1))
    for n in range(58):
        xx = int(rng.uniform(0, W))
        yy = int(rng.uniform(0, 207))
        if np.hypot(xx - sx, yy - sy) > 60 and (xx > left + w + 5 or yy < t - 10):
            k = rng.uniform(0.2, 0.68)
            c[yy, xx] = c[yy, xx] * (1 - k) + bgr(sun) * k
    for n in range(4):
        normx = (x + (0.35 + 0.6 * n) * i + 73 * s) / W
        a = normx * (2.0 + n) * np.pi + 3 * n
        shape = 17.0 * np.sin(a) + 10.0 * np.cos(2.6 * a + 0.4) + 2.5 * np.sin(7 * a) + 1.6 * np.cos(10 * a)
        ridge = 279 + n * 14 - shape + s % 2 * 12
        color = bgr(hill) * (0.4 + n * 0.2) + bgr(warm) * (0.6 - n * 0.2)
        c = mix(c, color, y - ridge + 0.5)
    # Skip the random field for the water below the evaluation area.
    rng.normal(0, 1, (H, 1))
    grain = rng.normal(0, 1.05, (H, W)).astype('f')
    return np.uint8(np.clip(c + grain[..., None], 0, 255))


def over(bg, fg):
    return bg + (fg[..., :3].astype(float) - bg) * (fg[..., 3:] / 255)


def check(exe):
    root = Path(__file__).resolve().parents[1]
    src = root / 'sample' / '流光'
    run_dir = root / '.ai-work' / 'unmix'
    run_dir.mkdir(parents=True, exist_ok=True)
    out = Path(mkdtemp(dir=run_dir))
    os.environ.update(FRAMEWEFT_DATA=str(out / 'profile'), TEMP=str(out), TMP=str(out))

    def run(*args, data=None):
        result = subprocess.run([exe, *args], input=data, capture_output=True, check=True)
        return json.loads(result.stdout)

    def image(name, *args):
        file = out / name
        run(*args, file)
        return cv.imdecode(np.frombuffer(file.read_bytes(), np.uint8), -1).astype(float)

    scene = src / 'scene.fw'
    layer, edited = out / 'layer.fw', out / 'moved.fw'
    request = json.loads((src / 'move.json').read_bytes())['ops'][0]
    report = run('unmix', scene, '-', layer, data=json.dumps(request).encode())
    assert report['range'] == [12, 84]
    assert [r['source'] for r in report['references']] == [[12, 11], [83, 84]]
    assert report['densePixels'] > 0 and report['needsReview']
    run('edit', scene, src / 'move.json', edited)
    art = image('art.png', 'layer', layer, report['id'], '48')
    before = image('source.png', 'preview', scene, '48')
    unchanged = image('unchanged.png', 'preview', layer, '48')
    after = image('after.png', 'preview', edited, '48')
    assert np.array_equal(before, unchanged)
    outside = np.ones((H, W), bool)
    outside[area] = outside[target] = False
    assert np.array_equal(before[outside], after[outside])

    fg, sky = graphic(), held_out_sky()
    clear = fg[..., 3] == 0
    # Suppress detached compression specks without erasing soft shadows.
    assert np.mean(art[..., 3][clear]) < 0.05
    mask = fg[..., 3] > 2
    for name, delta, limit in [
        ('alpha', art[..., 3] - fg[..., 3], 3),
        ('background', after[area][..., :3] - sky[area], 5),
        ('moved', after[target][..., :3] - over(sky[target], fg), 4),
    ]:
        error = np.abs(delta[mask])
        print(f'{name} MAE {error.mean():.3f} p95 {np.percentile(error, 95):.2f} max {error.max():.2f}')
        assert error.mean() < limit

    # Local matte edits survive a reopen, affect both positions and are reversible.
    mark_id = json.loads(edited.read_bytes())['clips'][-1]['id']
    cut, reset = out / 'cut.fw', out / 'reset.fw'
    brush = dict(mode='erase', points=[[165 / 212, 42 / 122]], radius=28, softness=0)
    run('unmix', edited, '-', cut, data=json.dumps(dict(id=mark_id, trim=[brush])).encode())
    spot = np.s_[55:71, 240:256]
    painted = image('painted.png', 'preview', cut, '48')
    v, u = np.mgrid[:h, :w] + 0.5
    untouched = np.hypot(u - 165 * w / 212, v - 42 * h / 122) > brush['radius'] + 0.5
    for rect in (area, target):
        assert np.array_equal(after[rect][untouched], painted[rect][untouched])
        assert np.array_equal(painted[rect][spot], before[rect][spot])
        assert not np.array_equal(after[rect][spot], before[rect][spot])
    run('unmix', cut, '-', reset, data=json.dumps(dict(id=mark_id, trim=[dict(mode='reset')])).encode())
    assert np.array_equal(after, image('reset.png', 'preview', reset, '48'))

    # One edited shot, three strokes, only one manually painted frame.
    sail = out / 'sail.fw'
    run('edit', scene, src / 'sail.json', sail)
    mark = json.loads(sail.read_bytes())['clips'][-1]
    assert [mark['start'], mark['len']] == [32, 32]
    proof = run('shield-scan', sail, mark['id'], '32', '64')['protected']
    assert proof['frames'] == 32 and proof['meanBefore'] > 40 and proof['meanAfter'] < 0.01
    for frame in ('31', '64'):
        outside = image(frame + 'raw.png', 'preview', scene, frame)
        assert np.array_equal(outside, image(frame + 'shot.png', 'preview', sail, frame))
    reverse = out / 'reverse.fw'
    request = dict(op='retime', id=request['id'], change=dict(reverse=True))
    run('edit', sail, '-', reverse, data=json.dumps(request).encode())
    stale = run('shield-scan', reverse, mark['id'], '32', '64')
    assert stale['shield']['stale'] == 96 and not stale['protected']['pixels']
    print('sail', proof, 'reverse inactive', stale['shield']['stale'])


if __name__ == '__main__':
    check(Path(sys.argv[1]).resolve())
