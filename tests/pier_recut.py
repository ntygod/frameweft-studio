"""Follow the same four observations through an independent recut of 流光.

All edits stay in a new output directory. Requires the release fw and FFmpeg,
the bundled sample and Python 3.10+. No model, key or original vector source.
"""
import argparse
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'clients/python'))
from frameweft import Cli

PIER = ROOT / 'sample/流光'
FRAME = 960 * 540 * 3 // 2


def recode(raw, ff, path, order, portrait):
    filters = ['-vf', 'scale=576:324,pad=576:1024:0:348:color=black'] if portrait else []
    args = [ff, '-v', 'error', '-f', 'rawvideo', '-pix_fmt', 'yuv420p',
            '-s', '960x540', '-r', '24', '-i', '-', '-an', *filters,
            '-c:v', 'libx264', '-crf', '18', '-preset', 'veryfast', '-g', '48',
            '-threads', '4', path]
    with subprocess.Popen(args, stdin=subprocess.PIPE) as proc:
        for i in order:
            proc.stdin.write(memoryview(raw)[FRAME * i * 32:FRAME * (i + 1) * 32])
        proc.stdin.close()
        if proc.wait():
            raise subprocess.CalledProcessError(proc.returncode, args)


def trial(cli, old, out, name, *, expect_art):
    survey = cli.recut(old)
    rows = {x['field']: x for x in survey['rows']}
    chosen = {k for k, row in rows.items() if row['id'] in survey['suggested']}
    (out / f'{name}-survey.json').write_text(json.dumps(survey, ensure_ascii=False, indent=2), 'utf-8')
    if not expect_art:
        # The second sign has two identical rivals or the first sign is gone.
        # Withhold the mark too, because it spans the unconfirmed shot.
        expected = {'first', 'third'} if name == 'twin' else {'second', 'third'}
        assert chosen == expected and rows['symbol']['bindOnly'], (name, chosen)
        print(name, 'eligible', sorted(chosen))
        return
    assert chosen == {'first', 'second', 'third', 'symbol'}, (name, chosen)
    assert [rows[k]['range'] for k in ['third', 'first', 'second']] == [[0, 32], [32, 64], [64, 96]]
    assert rows['symbol']['recovery']['visits'] == [[0, 20], [44, 96]]
    req = survey['request']
    req.update(linkImages=True, decisions={uid: {'action': 'inherit'} for uid in survey['suggested']})
    proof = cli.recut(old, req)['preview']
    (out / f'{name}-trial.json').write_text(json.dumps(proof, ensure_ascii=False, indent=2), 'utf-8')
    assert proof['summary']['applied'] == 4, proof['summary']
    witness = next(r['proof'] for r in proof['rows'] if r.get('field') == 'symbol')
    assert {s['frame'] for s in witness['samples'] if s['expect'] == 'same'} >= {20, 43}
    target = out / f'{name}.fw'
    cli.recut(old, req, output=target, accept=proof['token'])
    print(name, 'alpha overlap', round(witness['region']['score'], 4), proof['summary'])
    return target


def verify(cli, target, exe, portrait):
    # Signs and the upper-left mark are spatially disjoint. Check all gaps
    # and untouched regions, even between sparsely sampled review frames.
    area = [.54, .39, .46, .6]
    if portrait:
        area = [.54, (348 + .39 * 324) / 1024, .46, .6 * 324 / 1024]
    for a, b, sign, mark in [(0, 20, 0, 20), (20, 44, 0, 0), (44, 64, 0, 20), (64, 96, 32, 32)]:
        audit = cli.audit_range(target, a, b, area=area)
        assert audit['inside']['changedFrames'] == sign, audit
        assert audit['outside']['changedFrames'] == mark, audit
    layers = {x.get('param'): x for x in json.loads(target.read_bytes())['clips']}
    assert layers['symbol']['coverage'] == [[0, 20], [44, 96]]
    assert layers['second']['text'] == '星河渡口'
    undo = [dict(op='set', id=layers[k]['id'], values=value) for k, value in (
        ('second', {'text': '晚风码头'}), ('symbol', {'replacement': ''}))]
    restored = target.with_name('restored.fw')
    Cli(target, exe).run('edit', '-', restored, data=dict(ops=undo))
    assert cli.audit_range(restored, 0, 96)['same']
    print('sign 32/32, mark 72/72, gap 24/24, restored 96/96')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('exe', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--ffmpeg', type=Path)
    args = parser.parse_args()
    exe, out = args.exe.resolve(), args.output.resolve()
    out.mkdir(parents=True)
    ff = args.ffmpeg or exe.parent / 'bin/ffmpeg.exe'
    video = PIER / 'pier.mp4'
    raw = subprocess.check_output([ff, '-v', 'error', '-i', video, '-an',
                                   '-pix_fmt', 'yuv420p', '-f', 'rawvideo', '-'])
    assert len(raw) == 96 * FRAME
    source = PIER / 'pier.fw'
    edited = out / 'edited.fw'
    task = json.loads((ROOT / 'examples/studio/pier-task.json').read_bytes())
    ops = [dict(op='set', id=t['id'], values=t['values']) for t in task['requirements']['targets']]
    Cli(source, exe).run('edit', '-', edited, data=dict(ops=ops))
    for name, order in [('turned', [2, 0, 1]), ('portrait', [2, 0, 1]),
                        ('twin', [2, 1, 0, 1]), ('jump', [2, 1])]:
        folder = out / name
        folder.mkdir()
        film, new = folder / 'new.mp4', folder / 'new.fw'
        portrait = name == 'portrait'
        recode(raw, ff, film, order, portrait)
        Cli(film, exe).run('from-video', new)
        cli = Cli(new, exe)
        if name == 'turned':
            kept = trial(cli, source, folder, 'kept', expect_art=True)
            assert cli.audit_range(kept, 0, 96)['same']
        result = trial(cli, edited, folder, name, expect_art=name in ('turned', 'portrait'))
        if result:
            verify(cli, result, exe, portrait)


if __name__ == '__main__':
    main()
