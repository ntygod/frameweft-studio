"""Replace two linked screens, leave the detached copy and the soundtrack alone.

Run with fw.exe and a new directory. Needs the bundled tools, NumPy and Pillow.
All coordinates refer to the shipped pier example. The synthetic sources differ
in length, rate, aspect ratio and a moving marker. No model or external footage.
"""
import argparse
import json
from pathlib import Path
import subprocess
import sys

import numpy as np
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'clients/python'))
from frameweft import Cli, Session


def movie(ff, dst, short):
    width, height, fps, length = (216, 384, 12, 8) if short else (512, 192, 30, 40)
    data = bytearray()
    for f in range(length):
        rgb = (21, 180, 107) if short else (203, 66, 49)
        bg = Image.new('RGB', (width, height), rgb)
        draw = ImageDraw.Draw(bg)
        # Deliberately different top/middle/bottom, with an independent clock
        # across the centre row. A crop, a hold and a loop can be told apart.
        draw.rectangle((0, 0, width, height//4), fill=(18, 55, 133))
        draw.rectangle((0, height*3//4, width, height), fill=(255, 177, 48))
        x = (f + .5) * width / length
        draw.rectangle((x - 9, 0, x + 9, height), fill=(254, 252, 223))
        data.extend(bg.tobytes())
    subprocess.run([ff, '-v', 'error', '-f', 'rawvideo', '-s', f'{width}x{height}',
        '-pix_fmt', 'rgb24', '-r', str(fps), '-i', '-', '-c:v', 'libx264',
        '-threads', '3', '-crf', '12', '-pix_fmt', 'yuv420p', dst], input=data, check=True)


def read(path):
    return json.loads(path.read_bytes())


def run(exe, folder):
    folder.mkdir(parents=True)
    path = ROOT / 'sample/流光/pier.fw'
    ids = [c['id'] for c in read(path)['clips'] if c.get('plane')]
    raw = Cli(path, exe)
    library = folder / 'library.fw'
    files = [folder / 'landscape.mp4', folder / 'portrait.mp4']
    for short, f in enumerate(files):
        movie(exe.parent / 'bin/ffmpeg.exe', f, short)
    raw.run('edit', '-', library, data=[dict(op='import', path=str(f), append=False) for f in files])
    old, new = [a['id'] for a in read(library)['assets'][-2:]]
    def edit(i, asset=old, shared=True, end=None):
        video = dict(kind='video', asset=asset, end=end or ['loop', 'hold', 'hide'][i],
                     fit='contain' if i == 1 else 'cover')
        if shared:
            video['link'] = '渡口屏幕'
        return dict(op='surfaceArt', id=ids[i], artwork=[
            dict(key='screen', x=.5, y=.5, width=1., content=video)])
    linked, detached, changed = [folder / (n+'.fw') for n in ('linked', 'detached', 'changed')]
    Cli(library, exe).run('edit', '-', linked, data=[edit(i) for i in range(3)])
    Cli(linked, exe).run('edit', '-', detached, data=edit(2, shared=False))
    cli = Cli(detached, exe)
    op = dict(op='screenSource', link='渡口屏幕', asset=new)
    cli.run('edit', '-', changed, data=op)
    after = Cli(changed, exe)
    delta = cli.audit_range(changed, 0, 96)['total']
    print('linked', delta, flush=True)
    assert (delta['first'], delta['last'], delta['changedFrames']) == (0, 63, 64)
    assert read(detached)['clips'][-1] == read(changed)['clips'][-1]

    # Frame indices here are on the project clock. Check actual pixels as
    # well, using a 12 fps video seen through the 24 fps project.
    def board(i, t, client=after, prefix=''):
        dst = folder / f'{prefix}view-{i}-{t}.png'
        info = client.surface(ids[i], i*32+t, dst, bound=480)
        key = info['screens']['screen']
        frame = (t % 16 if i == 0 else min(t, 15)) if not prefix else None
        assert key['frame'] == frame and key['local'] == t, key
        return np.asarray(Image.open(dst).convert('RGB'), dtype=np.int16)
    def location(im):
        h, w, _ = im.shape
        bar = np.mean(im[h//2-5:h//2+6, :, 0], axis=0)
        # Exclude the subpixel edge where the original gold trim shows.
        return (np.where(bar[3:-3] > 180)[0].mean() + 3) / w
    measured = [location(board(0, t)) for t in (0, 1, 2, 15, 16, 31)]
    print('horizontal marker', [round(float(x), 4) for x in measured], flush=True)
    assert np.max(np.abs(np.asarray(measured) - (np.array([0, 0, 1, 7, 0, 7])+.5)/8)) < .04
    for t in [15, 31]:
        im = board(1, t)
        assert np.mean(im[im.shape[0]//2, 15:80]) < 18
        assert abs(location(im) - (.5 + (7.5/8-.5) * (216/384) * im.shape[0]/im.shape[1])) < .035

    hidden = folder / 'hidden.fw'
    cli.run('edit', '-', hidden, data=edit(2, new, shared=False))
    board(2, 16, Cli(hidden, exe), 'hidden')
    untouched = raw.audit_range(hidden, 80, 96)
    assert untouched['total']['changedFrames'] == 0

    with Session(detached, exe, outbox=folder) as session:
        info = session.call('project_info')
        assert {v['id']: v['frames'] for v in info['videos']}[new] == 16
        draft = session.call('draft_proposal', base=info['base'], intent='联动前两处屏幕', ops=[op])['draft']
        for i in range(3):
            t = i*32+19
            meta, png = session.surface(ids[i], t, draft)
            img = folder / f'check-{i}.png'
            report = after.surface(ids[i], t, img, bound=meta['size'][0])
            assert meta['screens'] == report['screens'] and img.read_bytes() == png
    print('MCP and CLI agree in all three shots', flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('exe', type=Path)
    parser.add_argument('out', type=Path)
    args = parser.parse_args()
    run(args.exe.resolve(), args.out.resolve())
