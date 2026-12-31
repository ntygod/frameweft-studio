"""Render the supplied original back into a flattened movie. Measure
selection, interval, reconstructed glyphs and erased background separately.
No recognition service or original font file is passed to the editor.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
from tempfile import mkdtemp

import cv2 as cv
import numpy as np
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[1]
W, H = 960, 540
# Text, system font, baseline, stem, width, positive polarity, travel, taper.
CASES = {
    'platform': ('Westbrook', 'arial', -.21, -.13, .53, False, 33, .12),
    'sale': ('FALL MARKET', 'segoeui', .15, -.09, .78, True, 18, .12),
    'gallery': ('Cedar Gallery', 'times', -.29, .16, .82, False, 9, .12),
    'level': ('RIVER VIEW', 'arialbd', 0., 0., .98, True, 10, .12),
    'docks': ('Open 08:45', 'calibri', -.17, .11, .67, True, 33, .12),
    'grain': ('BRIDGE 24', 'arial', .29, -.28, .83, False, 6, .12),
    'oak': ('Oak Hill', 'georgia', .11, -.055, .63, True, 24, -.16),
    'harbor': ('NORTH QUAY', 'verdanab', -.17, .18, .71, False, 17, 0.),
    'desk': ('Desk 217', 'tahoma', .24, .11, .87, False, 19, -.10),
    'floor': ('博览中心站', 'msyh', -.27, -.19, .92, True, 13, -.22),
    'coffee': ('OPEN DAILY', 'calibrib', -.02, .04, .61, True, 23, -.15),
    'locker': ('LOCKERS', 'trebuc', .19, -.08, .76, False, 10, .04),
    'metro': ('淮海路站', 'msyh', -.22, -.11, .78, True, 24, -.12),
    'south': ('南城书店', 'msyh', .27, .025, .92, False, 11, .1),
    'east': ('城市图书馆', 'simsun', -.14, .16, .87, False, 12, .07),
    'price': ('站台 12 号', 'msyh', -.22, .09, .89, True, 23, -.08),
    'fair': ('树影美术馆', 'msyhbd', -.095, .16, .91, False, 11, .0),
    'clinic': ('儿童医院', 'msyh', .15, -.18, .68, True, 16, -.17),
    # These six did not enter the original fit or threshold selection.
    'park': ('樱花公园', 'msyh', -.19, .08, .93, False, 19, .14),
    'gate': ('北门入口', 'msyhbd', .12, -.16, .83, True, 18, -.05),
    'exit': ('出口 36', 'msyh', .23, .04, .84, False, 16, -.13),
    'rush': ('Express Line', 'tahoma', -.16, -.13, .79, True, 12, .06),
    'visit': ('WEST END', 'arial', .18, .06, .58, True, 27, -.19),
    'orange': ('Orange Hall', 'georgia', .29, .14, .79, False, 20, .02),
}


# Additional spellings, faces, case, typography and script mixtures for --read.
READ_ONLY_CASES = {
    'bulletin': ('新桥路口', 'simkai', -.12, .15, .91, True, 14, .06),
    'store': ('鲜果自选', 'simhei', .08, -.17, .74, True, 19, -.12),
    'center': ('东湖艺术馆', 'Deng', .24, -.03, .83, False, 12, .12),
    'stand': ('东站 7F', 'msyh', -.16, .12, .73, True, 13, -.05),
    'time': ('起飞 16:20', 'msyhbd', -.07, .20, .68, True, 27, .10),
    'progress': ('进度 80%', 'simsun', .29, .09, .8, False, 13, .17),
    'cabin': ('Lake House', 'georgiai', .13, -.08, .83, False, 24, .09),
    'shop': ('shop 24/7', 'ariali', -.24, .11, .94, True, 26, .1),
    'news': ('DAILYNEWS', 'impact', .09, -.04, .72, True, 22, .17),
    'aisle': ('Aisle 04', 'consola', -.22, -.02, .86, False, 13, .02),
    'fare': ('$12.50', 'verdana', -.09, -.02, .94, True, 14, -.19),
    'row': ('Row B-15', 'calibril', .20, -.14, .78, False, 16, .05),
}


def generate(name, ffmpeg, video):
    text, font, slope, shear, aspect, light, motion, taper = CASES[name]
    system = Path(os.environ.get('WINDIR', 'C:/Windows')) / 'Fonts'
    f = ImageFont.truetype(str(system / (font + ('.ttc' if font in ('msyh', 'msyhbd', 'simsun') else '.ttf'))), 129)
    label = Image.new('L', (1600, 240))
    ImageDraw.Draw(label).text((26, 10), text, fill=255, font=f)
    label = np.array(label.crop(label.getbbox()))
    h, w = label.shape
    y, x = np.mgrid[0:H, 0:W]
    bg = np.array([37., 49., 66.] if light else [202., 210., 214.])
    truth = np.uint8(np.clip(bg + (.013*x + .034*y - 15)[:, :, None], 0, 255))
    ink = np.array([226., 222., 223.] if light else [88., 74., 64.])
    if name == 'grain':
        noise = np.random.default_rng(375).normal(0, 7, (H, W, 1))
        truth = np.uint8(np.clip(truth + noise, 0, 255))
    corners = np.float32([[0, 0], [w, 0], [w, h], [0, h]])
    u, v = (corners - [w/2, h/2]).T
    frames = np.empty((30, H, W, 3), np.uint8)
    for t in range(30):
        k = (t-15)/11
        center = [443 + motion*k*6, 265 + motion*k*slope*10]
        dx = u * aspect * .66 * (1 + k*.16)
        dy = v * .66 * (1 + k*.08) * (1 + taper*u/w)
        q = np.float32(np.stack([dx + dy*shear, dy + dx*slope], axis=-1) + center)
        coverage = np.zeros((H, W), np.uint8)
        if 4 <= t < 27:
            a = cv.warpPerspective(label, cv.getPerspectiveTransform(corners, q), (W, H))
            coverage = cv.GaussianBlur(a, (5, 5), 1.1)
        if t == 15:
            mask = coverage > 64
        plate = truth.copy()
        if name in ('docks', 'platform'):
            cv.circle(plate, np.int32(q[1]+(37, 23)), 19, (57, 99, 190), -1, cv.LINE_AA)
        frames[t] = np.rint(plate + coverage[:, :, None]/255 * (ink-plate))
    subprocess.run([ffmpeg, '-v', 'error', '-f', 'rawvideo', '-s', f'{W}x{H}', '-pix_fmt', 'bgr24',
                    '-r', '24', '-i', 'pipe:0', '-an', '-c:v', 'libx264', '-pix_fmt', 'yuv420p',
                    '-crf', '18', video], input=frames.tobytes(), check=True)
    return mask, truth


def measure(name, output, args):
    def cli(*params, op=None):
        data = json.dumps(op).encode() if op else None
        return json.loads(subprocess.check_output([args.fw, *map(str, params)], input=data))

    def frame(path):
        png = path.with_suffix('.png')
        cli('preview', path, 15, png)
        return cv.imdecode(np.frombuffer(png.read_bytes(), np.uint8), cv.IMREAD_COLOR).astype(float)

    folder = output / name
    folder.mkdir()
    raw, video = folder / 'raw.fw', folder / 'source.mp4'
    mask, clean = generate(name, args.ffmpeg, video)
    cli('new', raw, W, H, 24, video)
    hit = cli('pick', raw, 15, 443, 265)
    first = hit['candidates'][0]
    box = cv.fillConvexPoly(np.zeros((H, W), np.uint8), np.int32(np.rint(first['canvas'])), 1)
    row = dict(case=name, role=first['role'], projected=first.get('projected', False),
               covered=round(float(box[mask].mean()), 3))
    source = hit['source']['id']
    if args.read:
        # The same region before the ink appears is an important negative.
        expected = CASES[name][0]
        row.update(expected=expected, top=False, present=False)
        if first['role'] == 'text':
            quad = json.dumps(first['quad'])
            result = cli('read-line', raw, source, 15, '--quad', quad)
            negative = cli('read-line', raw, source, 0, '--quad', quad)
            texts = [r['text'] for r in result['candidates']]
            row.update(status=result['status'], language=result.get('language'),
                       top=texts[:1] == [expected], present=expected in texts,
                       candidates=texts, negative=len(negative['candidates']))
        return row
    if first['role'] != 'text':
        return row
    span = cli('text-span', raw, source, 15, *first['rect'])
    row['range'] = [span['start'], span['end']]
    text = CASES[name][0]
    edit = dict(op='patch', id=source, rect=first['rect'], t=15, start=15, end=16,
                original=text, fitStyle=True)
    if row['projected']:
        edit.update(projected=True, quad=first['quad'])
    for key, replacement, reference in [('same', text, frame(raw)), ('erase', '', clean)]:
        path = folder / (key + '.fw')
        cli('edit', raw, '-', path, op=dict(edit, text=replacement))
        if key == 'same':
            layer = json.loads(path.read_bytes())['clips'][-1]
            row.update(font=layer['font'], bold=layer['bold'])
        row[key] = round(float(np.mean(np.abs(reference-frame(path))[mask])), 2)
    return row


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('fw', type=Path)
    parser.add_argument('cases', nargs='*')
    parser.add_argument('--ffmpeg', type=Path)
    parser.add_argument('--read', action='store_true',
                        help='Measure optional system OCR and background false positives instead of fitting styles.')
    args = parser.parse_args()
    if args.read:
        CASES.update(READ_ONLY_CASES)
    args.ffmpeg = args.ffmpeg or args.fw.resolve().parent / 'bin/ffmpeg.exe'
    work = ROOT / '.ai-work/perspective'
    work.mkdir(parents=True, exist_ok=True)
    output = Path(mkdtemp(dir=work))
    os.environ.update(FRAMEWEFT_DATA=str(output / 'data'), TEMP=str(output), TMP=str(output))
    for name in args.cases or CASES:
        print(json.dumps(measure(name, output, args), ensure_ascii=False), flush=True)
