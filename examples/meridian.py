"""Retitle a shot from Netflix's Meridian and keep the printed year.
Usage: python examples/meridian.py fw.exe Meridian.mp4 NEW_DIRECTORY
Input is the 192-frame SDR excerpt described in docs/Field.md. No downloads.
The text, time boundaries and rectangle are supplied by the editor.
"""
import hashlib
import json
from pathlib import Path
import sys
from time import perf_counter

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'clients/python'))
from frameweft import Cli


def retitle(fw: Path, movie: Path, out: Path) -> None:
    out.mkdir(parents=True)
    raw = out / 'original.fw'
    meta = Cli(movie, fw).run('from-video', raw)
    if (meta['width'], meta['height'], meta['frames']) != (1920, 1080, 192):
        raise ValueError('Use the eight-second 1080p24 Meridian excerpt')
    source = Cli(raw, fw)
    operations = []

    def save(name, obj):
        (out / name).write_text(json.dumps(obj, ensure_ascii=False, indent=2), 'utf-8')

    def edit(before, name, **op):
        target = out / (name + '.fw')
        started = perf_counter()
        effect = Cli(before, fw).run('edit', '-', target, data=op, timeout=600)
        seconds = round(perf_counter() - started, 3)
        print(f'{name}  {seconds}s', flush=True)
        operations.append(dict(action=op, result=effect, seconds=seconds))
        save('operations.json', operations)
        return target

    printed = 'Los Angeles 1947'
    layer = edit(raw, 'layer', op='patch', id=meta['clip'], t=66, start=36, end=125,
                 rect=[0.3124583412806193, 0.7681481608417299,
                       0.37608331743876144, 0.1337036783165403],
                 text=printed, original=printed, keepOriginal=True, fitStyle=True, param='city')
    ident = json.loads(layer.read_bytes())['clips'][-1]['id']
    detail = edit(layer, 'detail', op='set', id=ident, values={'halo': 2.4})
    localized = edit(detail, 'city', op='typeset', id=ident, find='Los Angeles', text='洛杉矶',
                     style=dict(font='Microsoft YaHei UI', weight=500, spacing=18, size=105,
                                italic=False), restore='word')
    curve = edit(localized, 'curve', op='solve', id=ident, t=45, change=dict(
        task='ink', range=[36, 55], reference=66, matchFade=True))
    # Keep the measured fade-in. Compare the stationary strokes over the
    # entire shot so a moving white roof cannot turn into a printed stroke.
    strokes = edit(curve, 'strokes', op='solve', id=ident, t=66, change=dict(
        task='ink', range=[36, 125], reference=66, matchFade=False))
    faded = edit(strokes, 'fade', op='solve', id=ident, t=45, change=dict(
        task='reveal', range=[36, 55], reference=65, still=33))
    final = edit(faded, 'streetcar', op='solve', id=ident, t=124, change=dict(
        task='reveal', range=[55, 125], reference=54, still=33))

    # The protected part starts before the first digit of 1947. Define it
    # from the original footage, independently of what the renderer changed.
    city = [570 / 1920, 790 / 1080, 535 / 1920, 218 / 1080]
    edited = Cli(final, fw)
    before = Cli(faded, fw)
    for t in (45, 66, 95, 124):
        edited.run('preview', t, out / f'final-{t}.png')
        edited.run('repair', ident, t, out / f'printed-{t}.png', '--original')
        spatial = Cli(strokes, fw) if t < 55 else before
        for name, cli in [('spatial', spatial), ('recovered', edited)]:
            report = cli.run('repair', ident, t, out / f'{name}-{t}.png')
            save(f'{name}-{t}.json', report)
    with movie.open('rb') as stream:
        digest = hashlib.file_digest(stream, 'sha256').hexdigest()
    checks = dict(
        media=digest,
        before=source.audit_range(final, 0, 36),
        city=source.audit_range(final, 36, 125, area=city),
        cut=source.audit_range(final, 125, 192),
        fade=before.audit_range(final, 36, 55),
        correction=before.audit_range(final, 55, 125, area=city))
    save('boundaries.json', checks)
    for k in ('before', 'cut', 'fade'):
        if not checks[k]['same']:
            raise ValueError(f'Unexpected change in {k}')
    for k in ('city', 'correction'):
        if checks[k]['outside']['pixels'] or not checks[k]['total']['pixels']:
            raise ValueError(f'Check the selected word and its boundaries in {k}')
    print('The year, unselected frames and earlier fade are unchanged.')
    print('Review the window edges, lane markings and frame 125 in', final)


if __name__ == '__main__':
    if len(sys.argv) != 4:
        raise SystemExit(__doc__)
    retitle(*(Path(a).resolve() for a in sys.argv[1:]))

