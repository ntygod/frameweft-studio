"""A known foreground crosses the second pier sign in the opposite direction.

Requires numpy, Pillow and a bundled build. Supply a new output directory.
The four initial corners come from the included example. Both tracks are
solved again on the composite. The pole position is never sent to the
tracker except for one stroke on the middle frame.
"""
import argparse
import json
from pathlib import Path
import subprocess
import sys

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'clients/python'))
from frameweft import Cli

SOURCE = ROOT / 'sample/流光'


def read(path):
    return json.loads(path.read_bytes())


def cx(t):
    return 744 + (t - 16) * 10


def create(exe, dst):
    ff = exe.parent / 'bin/ffmpeg.exe'
    video = dst / 'crossing.mp4'
    raw = subprocess.check_output([ff, '-v', 'error', '-i', SOURCE / 'pier.mp4',
        '-an', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-'])
    scene = np.frombuffer(raw, np.uint8).reshape(-1, 540, 960, 3)[32:64].copy()
    y, x = np.mgrid[0:540, -13:14]
    pole = np.empty((*y.shape, 3), np.uint8)
    pole[:] = np.array([37, 89, 84]) + np.round(11*np.cos(x*.3) + 4*np.sin(y*.8))[:, :, None]
    pole[:, 3:5] = [26, 47, 59]
    pole[298:307] = [246, 132, 73]
    pole[314:317] = [246, 215, 176]
    pole[369:381] = [102, 179, 187]
    for t, frame in enumerate(scene):
        frame[:, cx(t)-13:cx(t)+14] = pole
    subprocess.run([ff, '-v', 'error', '-f', 'rawvideo', '-s', '960x540', '-r', '24',
        '-pix_fmt', 'rgb24', '-i', '-', '-pix_fmt', 'yuv420p', '-c:v', 'libx264',
        '-crf', '16', '-threads', '4', video], input=scene.tobytes(), check=True)
    path = dst / 'source.fw'
    subprocess.run([exe, 'new', path, '960', '540', '24', video],
                   check=True, stdout=subprocess.DEVNULL)
    raw = Cli(path, exe)
    initial = next(c for c in read(SOURCE / 'pier.fw')['clips'] if c.get('param') == 'second')
    seed = dst / 'seed.fw'
    raw.run('edit', '-', seed, data=dict(op='plane', id=read(path)['clips'][0]['id'],
            t=0, start=0, end=32, quad=initial['plane']['frames'][0]['q'],
            text='星河渡口', method='auto', protect=0.))
    sign = read(seed)['clips'][-1]['id']
    tracked = dst / 'tracked.fw'
    Cli(seed, exe).run('planar', sign, '0', tracked)
    return sign, raw, Cli(tracked, exe)


def pixels(path, t):
    with Image.open(path / f'{t:08}.png') as img:
        return np.asarray(img.convert('RGB')).astype(np.int16)


def inspect(dst, raw, before, after, frames, prefix):
    for cli, name in [(raw, 'raw'), (before, 'before'), (after, 'after')]:
        cli.frames(frames, dst / (prefix + name))
    report = dict(before=0, after=0, edited=0, spill=0, frames=0)
    fringe, outside_edge = [], []
    for t in frames:
        src, a, b = [pixels(dst / (prefix + name), t) for name in ['raw', 'before', 'after']]
        delta = np.any(a != b, axis=2)
        if 5 <= t < 28:
            x = cx(t)
            region = np.s_[289:385, x-8:x+9]
            report['before'] += int(np.any(src[region] != a[region], axis=2).sum())
            report['after'] += int(np.any(src[region] != b[region], axis=2).sum())
            report['frames'] += int(delta.any())
            # Last visible column on each side includes YUV chroma mixing.
            fringe.append(np.abs(src[289:385, [x-13, x+13]] - b[289:385, [x-13, x+13]]).mean())
            border = np.s_[289:385, [x-15, x-14, x+14, x+15]]
            outside_edge.append(np.abs(a[border] - b[border]).mean())
            delta[250:416, x-20:x+21] = False
        report['spill'] += int(delta.sum())
        report['edited'] += int(np.any(src != b, axis=2).sum())
    report['boundaryMAE'] = round(float(np.mean(fringe)), 3)
    report['outerChange'] = round(float(np.mean(outside_edge)), 3)
    print(prefix, report, flush=True)
    return report


def run(exe, out):
    out.mkdir(parents=True)
    sign, raw, before = create(exe, out)
    key = dict(id=sign, t=16, action='protect', start=5, end=28,
               points=[[(cx(16)+.5)/960, v/540] for v in (278, 397)],
               radius=17, softness=.18, edges=True, follow='motion')
    path = out / 'protected.fw'
    response = before.run('shield', '-', path, data=key)
    print('id', sign, 'stroke', response.get('applied'), response.get('stops'), flush=True)
    after = Cli(path, exe)
    scan = after.run('shield-scan', sign, '0', '32')
    print('scan', scan['protected'], flush=True)
    after.surface(sign, 16, out / 'mask.png', mode='occlusion')
    after.surface(sign, 16, out / 'front.png')
    report = inspect(out, raw, before, after, list(range(32)), 'base')
    stroke = read(path)['clips'][-1]['shield'][0]
    drift = max(np.hypot(p['shift'][0] - (cx(i) - cx(16)), p['shift'][1])
                for i, p in enumerate(stroke['path'], 5))
    print('Maximum tracking error in pixels', round(float(drift), 4))
    assert len(stroke['path']) == 23 and drift < 1
    assert scan['protected']['meanAfter'] == 0
    assert report['before'] > 1000 and report['after'] == report['spill'] == 0
    assert report['edited'] > 10000 and report['frames'] >= 16
    assert report['boundaryMAE'] < 10 and report['outerChange'] < 6

    # Move and revise the print while leaving the foreground bound to the source.
    # Check the colour-managed monitor before encoding, including range boundaries.
    revised = []
    for source, name in [(raw, 'raw'), (before, 'before'), (after, 'after')]:
        target = out / ('sdr-' + name + '.fw')
        ops = [dict(op='master', profile='sdr10')]
        if source is not raw:
            ops.append(dict(op='surfaceArt', id=sign, values=dict(text='春日集市', x=10, angle=5),
                artwork=[dict(key='line', x=.5, y=.92, width=.80,
                              content=dict(kind='stroke', color='#d34d2f', diameter=3,
                                           points=[[0, 0], [100, 0]]))]))
        source.run('edit', '-', target, data=ops)
        revised.append(Cli(target, exe))
    monitor = inspect(out, *revised, [4, 8, 14, 16, 20, 24, 28], 'sdr')
    assert monitor['before'] > 1000 and monitor['after'] == monitor['spill'] == 0
    assert monitor['edited'] > 1000


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('exe', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    run(args.exe.resolve(), args.output.resolve())
