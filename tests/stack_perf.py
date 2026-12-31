"""Combine the offline UHD motion chart with a moving, repaired second video."""
from copy import deepcopy
import argparse
import json
import os
from pathlib import Path


def load(path):
    project = json.loads(path.read_bytes())
    for asset in project['assets']:
        asset['path'] = str((path.parent / asset['path']).resolve())
    return project


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path)
    media = Path(os.environ.get('FRAMEWEFT_PERF_ROOT', '.ai-work/deep')) / 'media'
    parser.add_argument('--chart', type=Path, default=media / 'uhd.fw')
    parser.add_argument('--coast', type=Path, default=Path('sample/海岸手记/headlines.fw'))
    parser.add_argument('--loops', type=int, default=1)
    args = parser.parse_args()
    if args.loops < 1:
        parser.error('--loops must be positive')
    scene = load(args.coast)
    chart = load(args.chart)
    movie = chart['clips'][0]
    scene.update(width=3840, height=2160, tracks=8, name='4K · 双路合成', revision='stack-uhd')
    scene['assets'] += chart['assets']
    base = scene['clips']
    scene['clips'] = []
    for i in range(args.loops):
        t = 120*i
        scene['clips'].append(dict(movie, id=f'chart{i}', start=t, len=120, track=1,
                                   x=1920, y=1080, scale=1.12, angle=-3,
                                   keys=dict(scale=[[0, 1.12], [119, 1.29]],
                                             angle=[[0, -3], [119, 6]])))
        for c in deepcopy(base):
            c['id'] += f'-{i}'
            c['track'] += 1
            c['start'] += t
            if c['kind'] == 'video':
                c.update(x=2760, y=1136, scale=.42, angle=-5, opacity=.96,
                         keys=dict(angle=[[0, -5], [60, 4], [119, -5]]))
            elif c.get('parent'):
                c['parent'] += f'-{i}'
                if c['text'] == '晨 光':
                    c['text'] = '晨 雾'
            scene['clips'].append(c)
        scene['clips'].append(dict(id=f'label{i}', kind='text', track=5, start=t,
                                   len=120, x=901, y=420, size=112, width=1560,
                                   text='海岸手记  /  07', shadow=True, color='#fff0ce',
                                   keys=dict(scale=[[0, .96], [119, 1.12]])))
        for j, line in enumerate(['海上日出', '霞光入海', '潮水渐起', '落入夜色']):
            scene['clips'].append(dict(id=f'caption{i}-{j}', kind='caption', track=6, start=t+30*j,
                                       len=29, x=1920, y=1880, size=80, width=1400,
                                       text=line, shadow=True, color='#ffffff'))
    with args.output.open('x', encoding='utf8') as f:
        json.dump(scene, f, ensure_ascii=False)


if __name__ == '__main__':
    main()
