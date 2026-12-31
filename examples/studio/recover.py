"""Recover the bundled pier.mp4 and hand an editable draft to Studio. No API key."""
import argparse
import json
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'clients/python'))
from frameweft import Cli, Session

# Human observations for this movie. The engine estimates the shapes and
# motion. Supplying text explicitly lets this example run without OCR.
SIGNS = [
    (16, [759, 374], '晚风码头', 'first'),
    (48, [733, 339], '晚风码头', 'second'),
    (80, [766, 394], '晚风港口', 'third'),
]
LOGO = [94/960, 92/540, 318/960, 183/540]


def sign_ops(raw, source, exe):
    ops = []
    with Session(raw, exe) as session:
        for frame, point, word, name in SIGNS:
            hits = session.call('pick_object', id=source, frame=frame, point=point)
            line = next(hit for hit in hits['candidates'] if hit['role'] == 'text')
            query = dict(id=source, rect=line['rect'], quad=line['quad'])
            visit = session.call('text_span', frame=frame, **query)
            if [visit['start'], visit['end']] != [frame - 16, frame + 16]:
                raise ValueError(f'请核对 {name} 的文字范围')
            ops.append(dict(op='patch', t=frame, original=word, text=word,
                            keepOriginal=True, fitStyle=True, projected=True, param=name,
                            start=visit['start'], end=visit['end'], **query))
    return ops


def prepare(video, art, out, exe):
    raw = out / 'source.fw'
    info = Cli(video, exe).run('from-video', raw, '--library', art)
    source = info['clip']
    cli = Cli(raw, exe)
    ops = sign_ops(raw, source, exe)
    symbol = dict(id=source, t=48, rect=LOGO, param='symbol')
    span = cli.run('unmix', '-', '--range', data=symbol)['range']
    if span != [12, 84]:
        raise ValueError(f'请核对图形范围 {span}')
    ops.append(dict(op='unmix', start=span[0], end=span[1], **symbol))
    layers = out / 'pier.fw'
    edit = cli.run('edit', '-', layers, data=dict(intent='给三块招牌和一处图形建层，保留原片', ops=ops))
    return raw, layers, edit, info['library'][0]


def request(edit, replacement):
    first, second, third, artwork = [e['id'] for e in edit['effects']]
    task = dict(
        version=1, base=edit['revision'], source='list', scope=[0, 96],
        intent='把第二块招牌的晚风码头改成星河渡口。左上图形换成帆船，保留首尾两块招牌。',
        targets=[
            dict(id=second, scope='appearance', range=[32, 64],
                 before=dict(text='晚风码头'), values=dict(text='星河渡口')),
            dict(id=artwork, scope='appearance', range=[12, 84],
                 before=dict(replacement=''), values=dict(replacement=replacement)),
        ],
        preserve=[first, third], exclude=[], uncertain=[],
        checks=[dict(frame=t, expect='changed' if 12 <= t < 84 else 'same')
                for t in (0, 11, 12, 16, 31, 32, 48, 63, 64, 80, 83, 84, 95)],
        foreground=[dict(id=k, range=r, area=[0.54, 0.39, 0.46, 0.6])
                    for k, r in ((first, [0, 32]), (third, [64, 96]))],
    )
    return dict(schema='frameweft.workflow/2', requirements=task, budget=24)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path, help='新文件夹')
    parser.add_argument('--exe', help='fw.exe 的路径')
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True)
    scene = ROOT / 'sample/流光'
    raw, layers, edit, artwork = prepare(scene / 'pier.mp4', scene / 'sails.png', out, args.exe)

    # Keep unused replacement art in the package. The receiving workstation
    # needs only this directory. Check all 96 frames against the raw project.
    folder = out / 'handoff'
    Cli(layers, args.exe).run('collect', folder, '--library')
    check = Cli(folder, args.exe).run('verify-collection')
    if check['status'] != 'ready':
        raise RuntimeError(check)
    project = folder / 'project.fw'
    audit = Cli(raw, args.exe).audit_range(project, 0, 96)
    if not audit['same']:
        raise RuntimeError(audit)

    task = request(edit, artwork)
    target = folder / 'task.json'
    target.write_text(json.dumps(task, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
    client = Cli(project, args.exe)
    draft = folder / 'draft.fwp'
    report = client.workflow(task, draft, for_review=True)
    if report['status'] == 'blocked' or not report.get('file'):
        raise RuntimeError(report['issues'])
    print(f"建层后 {audit['frames']} 帧一致。提案状态 {report['status']}，抽查 {report['uniqueFrames']} 帧。")
    for risk in report['risks']:
        print(risk['code'], risk.get('range'))
    print(f'Frameweft.exe "{project}" --task "{target}" --proposal "{draft}"')
    print('将 handoff 整个目录交给下一位编辑。当前工程仍保留原片画面。')


if __name__ == '__main__':
    main()
