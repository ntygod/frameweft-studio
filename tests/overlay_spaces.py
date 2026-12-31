"""Measure removal and relocation on withheld photographic backgrounds.

The input graphic has known opacity. Reference frames are exact pairs before
encoding. Two moving shots never used for fitting test the forward and inverse
renderers. Read docs/Field.md for materials and setup.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
from tempfile import mkdtemp

import cv2 as cv
import numpy as np

from overlay_footage import ROOT, W, H, read


X, Y, TO = 40, 110, 388
SIZE = (640, 360)
SOURCE = np.s_[Y:Y + H, X:X + W]
DESTINATION = np.s_[Y:Y + H, TO:TO + W]
SAMPLE = tuple(range(8, 32, 3))


def graphic():
    fg = read(ROOT / 'sample/海岸手记/glass.png').astype('f') / 255.
    fg[..., :3] *= fg[..., 3:]
    fg = cv.resize(fg, (W, H), interpolation=cv.INTER_AREA)
    fg[..., :3] /= np.maximum(fg[..., 3:], 1e-6)
    return np.rint(fg * 255.)


def decode(model, rgb):
    v = rgb.astype('f') / 255.
    if model == 'srgb':
        return np.where(v <= .04045, v / 12.92, ((v + .055) / 1.055)**2.4)
    if model == 'bt709':
        return np.where(v <= .081, v / 4.5, ((v + .099) / 1.099)**(1 / .45))
    if model == 'gamma24':
        return v**2.4
    return v


def over(model, background, fg):
    a = fg[..., 3:] / 255.
    light = decode(model, background) * (1. - a) + decode(model, fg[..., :3]) * a
    v = np.clip(light, 0., 1.)
    if model == 'srgb':
        v = np.where(v <= .0031308, v * 12.92, 1.055 * v**(1 / 2.4) - .055)
    elif model == 'bt709':
        v = np.where(v <= .018, v * 4.5, 1.099 * v**.45 - .099)
    elif model == 'gamma24':
        v = v**(1 / 2.4)
    return v * 255.


def frames(path, start, count=1):
    camera = cv.VideoCapture(str(path))
    camera.set(cv.CAP_PROP_POS_FRAMES, start)
    for _ in range(count):
        ok, frame = camera.read()
        if not ok:
            raise RuntimeError(f'{path} requires frames {start}..{start + count - 1}')
        yield cv.resize(frame, SIZE, interpolation=cv.INTER_AREA)
    camera.release()


def sources(args):
    filename = json.loads(args.cuts.read_bytes())['source']
    base = args.cuts.parent / filename
    reference = [next(frames(base, i)) for i in (17, 72, 115)]
    reference += list(frames(args.fish, 160))
    test = [*frames(args.butterfly, 838, 12), *frames(args.ice, 75, 12)]
    return np.stack(reference * 2 + test)


def error(delta):
    value = np.abs(delta)
    return [round(float(value.mean()), 3), round(float(np.percentile(value, 95)), 3)]


def measure(args, folder, model, codec, videos, fg, appearances=(), samples=SAMPLE):
    folder.mkdir()
    lossless = codec == 'rgb'
    video = folder / ('input.mkv' if lossless else 'input.mp4')
    options = (['-c:v', 'ffv1', '-level', '3', '-pix_fmt', 'bgr0', '-g', '1'] if lossless else
               ['-c:v', 'libx264', '-crf', '18', '-pix_fmt', 'yuv420p', '-threads', '4'])
    baked = videos.copy()
    for start, end in appearances or [(4, len(videos))]:
        for i in range(start, end):
            baked[i][SOURCE] = np.rint(over(model, videos[i][SOURCE], fg))
    subprocess.run([args.ffmpeg, '-v', 'error', '-f', 'rawvideo', '-video_size', '640x360',
                    '-pix_fmt', 'bgr24', '-r', '24', '-i', 'pipe:0', '-an', *options, video],
                   input=baked.tobytes(), check=True)

    def cli(*command, data=None):
        result = subprocess.run([args.fw, *command], capture_output=True,
                                input=json.dumps(data).encode() if data else None)
        if result.returncode:
            raise RuntimeError((result.stdout + result.stderr).decode(errors='replace'))
        return json.loads(result.stdout)

    scene, layer, moved = (folder / f'{s}.fw' for s in ('source', 'layer', 'move'))
    cli('from-video', video, scene)
    start = json.loads(scene.read_bytes())['clips'][0]['id']
    request = dict(id=start, t=6, rect=[X/640, Y/360, W/640, H/360], start=4, end=len(videos),
                   pairs=[[i+4, i] for i in range(4)], param='mark')
    if appearances:
        first, last = appearances[-1]
        request.update(t=first, start=first, end=last, pairs=[[a, a-1] for a, _ in appearances])
    if args.blend:
        request['blend'] = args.blend
    report = cli('unmix', scene, '-', layer, data=request)
    (folder / 'measure.json').write_text(json.dumps(report, indent=2), encoding='utf-8')
    cli('layer', layer, report['id'], str(request['t']), folder / 'alpha.png')
    cli('edit', layer, '-', moved, data=dict(op='set', id=report['id'], values=dict(x=TO-X)))

    # One frame immediately outside the edit, then the held-out frames.
    prior = request['start'] - 1
    for name, path in [('input', scene), ('output', moved)]:
        cli('frames', path, '-', folder / name, data={'frames': [prior, *samples]})
    recovered = read(folder / 'alpha.png')
    mask = fg[..., 3] > 2
    blank = fg[..., 3] == 0
    outside = np.ones(videos.shape[1:3], bool)
    outside[SOURCE] = outside[DESTINATION] = False
    old, new, noise, changed = [], [], [], 0
    for i in (prior, *samples):
        name = f'{i:08}.png'
        raw, rendered = (read(folder / place / name)[..., :3] for place in ['input', 'output'])
        if i == prior:
            assert np.array_equal(raw, rendered)
            continue
        changed += int(np.any(raw != rendered, axis=-1)[outside].sum())
        old.append((rendered[SOURCE] - videos[i][SOURCE])[mask])
        new.append((rendered[DESTINATION] - over(model, videos[i][DESTINATION], fg))[mask])
        noise.append((raw[SOURCE] - over(model, videos[i][SOURCE], fg))[mask])
    assert changed == 0
    held = []
    for value in [[0, 0, 0], [255, 255, 255], [44, 24, 197], [242, 217, 38]]:
        backing = np.full(fg.shape[:2] + (3,), value, 'f')
        held.append((over(model, backing, recovered) - over(model, backing, fg))[mask])
    choice = report.get('blend') or {}
    return dict(test=folder.name, selected=choice.get('selected', 'signal'),
                review=report['needsReview'], ambiguous=choice.get('review'),
                alpha=error((recovered[..., 3] - fg[..., 3])[mask]),
                exteriorAlpha=error(recovered[..., 3][blank]), old=error(old), moved=error(new),
                held=error(held), input=error(noise), outside=changed)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for label in ('fw', 'fish', 'ice', 'butterfly'):
        parser.add_argument(label, type=Path)
    parser.add_argument('--cuts', required=True, type=Path, help='cuts.json from the recut examples')
    parser.add_argument('--ffmpeg', type=Path)
    curves = ('signal', 'srgb', 'bt709', 'gamma24')
    parser.add_argument('--models', nargs='+', choices=curves, default=curves[:3])
    parser.add_argument('--blend', choices=('auto', *curves))
    args = parser.parse_args()
    args.ffmpeg = args.ffmpeg or args.fw.resolve().parent / 'bin/ffmpeg.exe'
    work = ROOT / '.ai-work'
    work.mkdir(exist_ok=True)
    out = Path(mkdtemp(dir=work, prefix='overlay-spaces-'))
    os.environ.update(FRAMEWEFT_DATA=str(out / 'data'), TEMP=str(out), TMP=str(out))
    print(out, flush=True)
    clips, fg = sources(args), graphic()
    for model in args.models:
        for codec in ('rgb', '420'):
            data = measure(args, out / f'{model}-{codec}', model, codec, clips, fg)
            print(json.dumps(data), flush=True)


if __name__ == '__main__':
    main()
