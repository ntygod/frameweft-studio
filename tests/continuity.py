"""Force a four-frame slip, one disappearing frame and a manual reference.

The test edits only a new copy of the bundled Pier project. Run with a
directory that doesn't exist. Uses numpy and Pillow for the measurements.
"""
import argparse
import json
from pathlib import Path
import sys

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'clients/python'))
from frameweft import Cli, Session, FrameweftError


def run(exe, folder):
    folder.mkdir(parents=True)
    path = ROOT / 'sample/流光/pier.fw'
    original = json.loads(path.read_bytes())
    parent = original['clips'][0]['id']
    layer = next(c['id'] for c in original['clips'] if c.get('plane') and c['start'] == 32)
    scene = folder / 'correct.fw'
    Cli(path, exe).run('edit', '-', scene, data=[
        dict(op='surfaceArt', id=layer, values=dict(text='星河渡口')),
        dict(op='keyframes', id=layer, values={'opacity': [[53, 1], [54, 0], [55, 1]]})
    ])

    def track(name):
        model = json.loads(name.read_bytes())
        return next(c['plane']['frames'] for c in model['clips'] if c['id'] == layer)

    def corners(name):
        return np.array([x['q'] for x in track(name)]) * [960, 540]

    def fixture(name, pinned=False):
        # Deliberately leave the solver's original scores intact. Only
        # independent observation of the source can detect these shifts.
        model = json.loads(scene.read_bytes())
        frames = next(c['plane']['frames'] for c in model['clips'] if c['id'] == layer)
        for pose in frames:
            if 6 <= pose['f'] < 10:
                for point in pose['q']:
                    point[0] += 12 / 960
                    point[1] -= 5 / 540
            if pinned and pose['f'] == 7:
                pose['key'] = True
        name.write_text(json.dumps(model), encoding='utf8')
        return Cli(name, exe)

    request = dict(op='solve', id=layer, t=40, change=dict(task='realign', range=[38, 42]))
    bad = fixture(folder / 'bad.fw')
    report = bad.continuity(layer)
    drift = next(x for x in report['worstFrames'] if x['kind'] == 'drift')
    assert [drift['start'], drift['end']] == [38, 42]
    assert report['reviewFrames'] == 5
    dest = folder / 'fixed.fw'
    effect = bad.run('edit', '-', dest, data=request)['effects'][0]
    assert effect['ranges'] == [[38, 42]]
    result = Cli(dest, exe).continuity(layer)
    assert result['registration']['flagged'] == 0 and result['reviewFrames'] == 1
    assert result['worstFrames'][0]['t'] == 54
    change = bad.audit_range(dest, 0, 96, area=[.6, .45, .34, .37])
    assert change['outside']['pixels'] == 0
    inside = change['inside']
    assert [inside[k] for k in ('first', 'last', 'changedFrames')] == [38, 41, 4]
    error = np.linalg.norm(corners(dest) - corners(scene), axis=-1)
    assert error.max() < .5

    def pixels(project):
        output = folder / project.stem
        frames = list(range(38, 42))
        Cli(project, exe).frames(frames, output)
        return np.stack([np.array(Image.open(output/f'{t:08}.png').convert('RGB'), np.int16)[243:443, 576:903]
                         for t in frames])

    target = pixels(scene)
    before, after = [float(np.abs(pixels(project) - target).mean()) for project in (bad.project, dest)]
    assert after < before * .1
    print('Mean corner error', error[6:10].mean(), 'RGB MAE', before, after, 'peak', drift['t'], flush=True)

    with Session(bad.project, exe) as s:
        assert s.continuity(layer) == report
        base = s.call('project_info')['base']
        draft = s.call('draft_proposal', base=base, ops=[request], intent='仅校正第 38–41 帧上的漂移')
        assert s.continuity(layer, draft['draft']) == result
    with Session(bad.project, exe, window=(32, 64)) as s:
        assert 'continuity' not in [x['name'] for x in s.tools()]
        try:
            s.continuity(layer)
            raise AssertionError('Scoped session returned source observations')
        except FrameweftError:
            pass

    held = folder / 'held.fw'
    pinned = fixture(folder / 'pinned.fw', True)
    fixed = folder / 'pinned-fixed.fw'
    pinned.run('edit', '-', fixed, data=request)
    # Quad coordinates are f32 on disk in the Rust model. The fixture
    # generator above used f64 for the artificial offset.
    a, b = track(pinned.project)[7], track(fixed)[7]
    assert np.array_equal(np.float32(a.pop('q')), np.float32(b.pop('q'))) and a == b
    assert pinned.audit_range(fixed, 39, 40)['same']
    bad.run('edit', '-', held, data=dict(op='retime', id=parent, change=dict(hold=[40, 6])))
    fixed = folder / 'held-fixed.fw'
    held_cli = Cli(held, exe)
    effect = held_cli.run('edit', '-', fixed, data=request)['effects'][0]
    assert effect['ranges'] == [[38, 40]]
    assert held_cli.audit_range(fixed, 40, 48)['same']
    print('CLI / MCP, pin and held-frame boundary OK')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('exe', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    run(args.exe.resolve(), args.output.resolve())
