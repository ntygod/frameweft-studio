"""Railway footage from docs/OverlaySeparation.md. Supply the three original WebMs.

Read by presentation order, strictly video only. The timestamp test uses the
original file. The opacity test adds an independently drawn graphic to moving
shots with no identical clean plates, then edits its last appearance only.
"""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
from tempfile import mkdtemp

import cv2 as cv
import numpy as np

from overlay_spaces import ROOT, H, W, SIZE, read, measure

DIGESTS = {
    'city': '796ba07c8d79e25a366080e16b8785ac77a112e3e35fdce75a33002ac4e11cdd',
    'mala': 'bb55f0f4fe4b0b9afa29bb1e6f7135139cd3ec091ab81dc59cef1e428ec9edac',
    'drg': '98a12417175880585b7b578d9d1867b6d5e4f9efdd72daddb930fbdb68c0a815',
}
SHOTS = [('mala', 64), ('city', 460), ('drg', 86), ('city', 60), ('drg', 99), ('mala', 105)]
LENGTH = 34
START = 3 * LENGTH + 6
SHOW = [(i * LENGTH + 6, (i + 1) * LENGTH - 6) for i in range(3)] + [(START, 6 * LENGTH)]
OBSERVED = [START + i for i in (5, 16, 24)] + [140, 148, 160, 172, 178, 185, 194, 200]


def label():
    tile = np.zeros((H, W, 4), 'f')
    source = read(ROOT / 'sample/海岸手记/mark.png').astype('uint8')
    logo = cv.resize(source, (52, 52), interpolation=cv.INTER_AREA).astype('f')
    for y in range(25, 96):
        tint = np.arange(W-26)[:, None] / W * np.array([8, 36, 5])
        tile[y, 13:W-13, :3] = np.array([54, 39, 26]) + tint
        tile[y, 13:W-13, 3] = 130. + (y - 25) * .5
    base = tile[33:85, 20:72]
    base[..., :3] = logo[..., :3] * logo[..., 3:] / 255. + base[..., :3] * (1 - logo[..., 3:] / 255.)
    base[..., 3] = np.maximum(base[..., 3], logo[..., 3] * .77)
    cv.line(tile, (13, 92), (W-14, 92), (140, 236, 100, 210), 2)
    for text, xy, height, width, color in [
        ('RAIL  29', (84, 55), .72, 2, [247, 249, 233]),
        ('WEST   LINE', (86, 77), .42, 1, [140, 233, 125]),
    ]:
        mask = np.zeros((H, W), 'uint8')
        cv.putText(mask, text, xy, cv.FONT_HERSHEY_SIMPLEX, height, 255, width, cv.LINE_AA)
        a = mask[..., None].astype('f') / 255.
        tile[..., :3] = tile[..., :3] * (1. - a) + np.array(color) * a
        tile[..., 3:] = tile[..., 3:] * (1. - a) + 222. * a
    return np.rint(tile)


def shot(path, start, count):
    video = cv.VideoCapture(str(path))
    for i in range(start + count):
        if not video.grab():
            raise RuntimeError(f'{path} stopped at {i}')
        if i >= start:
            yield video.retrieve()[1]
    video.release()


def timeline(fw, path, out):
    scene, samples = out / 'turn.fw', out / 'decoded'
    report = json.loads(subprocess.check_output([fw, 'from-video', path, scene]))
    assert report['frames'] == 240 and report['frameRate'] == dict(num=30000, den=1001)
    request = dict(frames=list(range(240)), width=480)
    subprocess.check_output([fw, 'frames', scene, '-', samples], input=json.dumps(request).encode())

    def key(img):
        gray = cv.cvtColor(img[..., :3].astype('uint8'), cv.COLOR_BGR2GRAY)
        small = cv.resize(gray, (192, 108), interpolation=cv.INTER_AREA)
        return cv.GaussianBlur(small, (3, 3), .6).astype('int16')

    references = np.stack([key(pic) for pic in shot(path, 0, 240)])
    for i in range(240):
        actual = key(read(samples / f'{i:08}.png'))
        left = max(i-3, 0)
        error = np.abs(references[left:i+4] - actual).mean((1, 2))
        assert left + error.argmin() == i, (i, error)
    print('DRG: 240/240 at 30000/1001 fps', flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ('fw', *DIGESTS):
        parser.add_argument(key, type=Path)
    parser.add_argument('--ffmpeg', type=Path)
    parser.add_argument('--models', nargs='+', choices=('signal', 'srgb', 'bt709', 'gamma24'),
                        default=['signal', 'srgb', 'bt709'])
    parser.add_argument('--blend', choices=('auto', 'signal', 'srgb', 'bt709', 'gamma24'))
    parser.add_argument('--clock', action='store_true', help='also verify all turntable frames')
    parser.add_argument('--all-frames', action='store_true', help='measure all 96 frames of the last appearance')
    args = parser.parse_args()
    args.ffmpeg = args.ffmpeg or args.fw.resolve().parent / 'bin/ffmpeg.exe'
    for name, digest in DIGESTS.items():
        assert sha256(getattr(args, name).read_bytes()).hexdigest() == digest, name
    work = ROOT / '.ai-work'
    work.mkdir(exist_ok=True)
    folder = Path(mkdtemp(dir=work, prefix='field-rail-'))
    print(folder, flush=True)
    os.environ.update(FRAMEWEFT_DATA=str(folder / 'data'), TEMP=str(folder), TMP=str(folder))
    if args.clock:
        timeline(args.fw, args.drg, folder)
    videos = np.stack([cv.resize(frame, SIZE, interpolation=cv.INTER_AREA)
                       for key, pos in SHOTS for frame in shot(getattr(args, key), pos, LENGTH)])
    fg = label()
    frames = range(*SHOW[-1]) if args.all_frames else OBSERVED
    for model in args.models:
        case = measure(args, folder / model, model, '420', videos, fg, SHOW, frames)
        print(json.dumps(case), flush=True)


if __name__ == '__main__':
    main()
