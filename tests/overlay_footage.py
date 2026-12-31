"""Measure a known graphic over three moving backgrounds. Bring the
three videos listed in docs/Field.md. Only video tracks are used.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
from tempfile import mkdtemp
from time import perf_counter

import cv2 as cv
import numpy as np

ROOT = Path(__file__).resolve().parents[1]
CUTS = {
    'dive': [('fish', 7.4, 48)],
    'return': [('fish', 10.5, 16), ('ice', 1.9, 16), ('butterfly', 35.4, 16)],
    'station': [('butterfly', 28.25, 16), ('fish', 12., 16), ('ice', 4.8, 16)],
}
X, Y, W, H, DEST = 56, 94, 212, 122, 376
FIRST = np.s_[Y:Y+H, X:X+W]
SECOND = np.s_[Y:Y+H, DEST:DEST+W]


def read(path):
    return cv.imdecode(np.frombuffer(path.read_bytes(), np.uint8), -1).astype(float)


def image():
    fg = read(ROOT / 'sample/海岸手记/glass.png')
    fg[..., :3] *= fg[..., 3:] / 255.
    fg = cv.resize(fg, (W, H), interpolation=cv.INTER_AREA)
    fg[..., :3] = fg[..., :3] * 255. / np.maximum(1, fg[..., 3:])
    return np.clip(np.rint(fg), 0, 255)


def over(rgb, fg):
    return rgb + (fg[..., :3] - rgb) * (fg[..., 3:] / 255.)


def measure(args, out):
    def cli(*cmd, op=None):
        r = subprocess.run([args.fw, *cmd], capture_output=True, check=True,
                           input=None if op is None else json.dumps(op).encode())
        return json.loads(r.stdout)

    def segment(name, seconds, count):
        filt = 'fps=24,'
        if name == 'ice':
            filt += 'transpose=1,crop=2112:1188:24:1310,'
        r = subprocess.run([args.ffmpeg, '-v', 'error', '-ss', str(seconds), '-i', getattr(args, name),
                            '-vf', filt + 'scale=640:360', '-frames:v', str(count), '-an',
                            '-pix_fmt', 'bgr24', '-f', 'rawvideo', 'pipe:1'], capture_output=True, check=True)
        return np.frombuffer(r.stdout, np.uint8).reshape(count, 360, 640, 3)

    def error(delta):
        value = np.abs(delta)
        return dict(mae=round(float(value.mean()), 3), p95=round(float(np.percentile(value, 95)), 3))

    fg = image()
    mask = fg[..., 3] > 2
    for name, cuts in CUTS.items():
        folder = out / name
        folder.mkdir()
        raw, layer, moved = (folder / (key + '.fw') for key in ['source', 'layer', 'moved'])
        pristine = np.concatenate([segment(*cut) for cut in cuts])
        baked = pristine.copy()
        for i in range(5, 43):
            baked[i][FIRST] = np.rint(over(pristine[i][FIRST], fg))
        video = folder / 'input.mp4'
        subprocess.run([args.ffmpeg, '-v', 'error', '-f', 'rawvideo', '-pix_fmt', 'bgr24', '-s', '640x360',
                        '-r', '24', '-i', 'pipe:0', '-an', '-c:v', 'libx264', '-pix_fmt', 'yuv420p',
                        '-crf', '18', '-threads', '4', video], input=baked.tobytes(), check=True)
        cli('from-video', video, raw)
        source = json.loads(raw.read_bytes())['clips'][0]['id']
        start = perf_counter()
        report = cli('unmix', raw, '-', layer,
                     op=dict(id=source, t=24, rect=[X/640, Y/360, W/640, H/360], param='brand'))
        elapsed = round(1000 * (perf_counter() - start))
        assert report['range'] == [5, 43]
        cli('layer', layer, report['id'], '24', folder / 'mark.png')
        delta = (read(folder / 'mark.png')[..., 3] - fg[..., 3])[mask]
        cli('edit', layer, '-', moved, op=dict(op='set', id=report['id'], values=dict(x=DEST-X)))
        clean, placed = [], []
        for frame in [8, 18, 24, 32, 40]:
            path = folder / f'frame{frame}.png'
            cli('preview', moved, str(frame), path)
            got = read(path)[..., :3]
            clean.append((got[FIRST] - pristine[frame][FIRST])[mask])
            placed.append((got[SECOND] - over(pristine[frame][SECOND], fg))[mask])
        print(json.dumps(dict(case=name, ms=elapsed, alpha=error(delta),
                              background=error(clean), moved=error(placed)), ensure_ascii=False), flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for label in ('fw', 'fish', 'ice', 'butterfly'):
        parser.add_argument(label, type=Path)
    parser.add_argument('--ffmpeg', type=Path)
    args = parser.parse_args()
    args.ffmpeg = args.ffmpeg or args.fw.resolve().parent / 'bin/ffmpeg.exe'
    work = ROOT / '.ai-work/field'
    work.mkdir(parents=True, exist_ok=True)
    out = Path(mkdtemp(dir=work))
    os.environ.update(FRAMEWEFT_DATA=str(out / 'data'), TEMP=str(out), TMP=str(out))
    measure(args, out)
