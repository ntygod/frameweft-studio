"""Edit only the second pier sign. Produce a review, a portable copy and a second edition."""
import argparse
import json
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'clients/python'))
from frameweft import Cli, Session


def check_range(before, after):
    delta = before.audit_range(after, 0, 96, area=[.55, .39, .45, .60])
    changed = delta['total']
    if (changed['first'], changed['last'], changed['changedFrames']) != (32, 63, 32) or delta['outside']['pixels']:
        raise RuntimeError(delta)
    return changed


def redesign(project, out, exe):
    # This is the bundled fixture, whose second tracked appearance and
    # media are known. A general agent should inspect each match first.
    data = json.loads(project.read_text(encoding='utf-8'))
    sign = next(c['id'] for c in data['clips'] if c.get('param') == 'second')
    image = next(a['id'] for a in data['assets'] if a['kind'] == 'image')
    cli = Cli(project, exe)
    with Session(project, exe, outbox=out) as session:
        info = session.call('project_info')
        def draft(edit):
            return session.call('draft_proposal', base=info['base'], intent='只改第二块招牌的图文', ops=[edit])['draft']

        edit = dict(op='surfaceArt', id=sign, t=48, values=dict(text='星河渡口'), artwork=[
            dict(key='boat', x=.20, y=.50, width=.32, content=dict(kind='image', asset=image)),
            dict(key='caption', x=.65, y=.8, width=.4,
                 content=dict(kind='text', text='NIGHT PIER', color='#713a39', font='Arial', bold=True)),
        ])
        front, _ = session.surface(sign, 48, draft(edit))
        suggestion = front['fit']
        if suggestion is None:
            raise RuntimeError('请在正视编辑里检查图层和主文字的关键帧')
        suggestion['values'].update(edit['values'])
        # The freehand detail is an independent path in its own layer.
        suggestion['artwork'].append(dict(
            key='wave', x=.215, y=.805, width=.21, opacity=.82,
            content=dict(kind='stroke', color='#794052', diameter=1.8,
                         points=[[0, 1], [6, 0], [15, 1.7], [22, 0], [30, 1.8], [38, 0], [44, 1]])))
        ticket = draft(suggestion)
        fitted, view = session.surface(sign, 48, ticket)
        (out / 'sign.png').write_bytes(view)
        (out / 'shot.png').write_bytes(session.frame(48, ticket))
        receipt = session.submit(ticket)

    # This sample explicitly adopts its own proposal to a NEW file.
    # Normal review integrations return the pending proposal to a person.
    accepted = out / 'first.fw'
    cli.run('adopt', out / receipt['submitted'], 'all', accepted)
    first = check_range(cli, accepted)
    portable = out / 'handoff'
    Cli(accepted, exe).run('collect', portable)
    report = Cli(portable, exe).run('verify-collection')
    if report['status'] != 'ready':
        raise RuntimeError(report)
    again = Cli(portable / 'project.fw', exe)
    reopened = again.surface(sign, 48, out / 'reopened.png')
    if view != (out / 'reopened.png').read_bytes() or fitted['artwork'] != reopened['artwork']:
        raise RuntimeError('交接前后正视图或图层发生变化')

    # Change one item by stable key. Keep the image, hand-drawn path,
    # original tracking and main lettering from the first pass.
    items = reopened['artwork']
    next(item for item in items if item['key'] == 'caption')['content']['text'] = 'BLUE BAY'
    second = portable / 'edition.fw'
    again.run('edit', '-', second, data=dict(op='surfaceArt', id=sign, artwork=items))
    changed = check_range(again, second)
    Cli(second, exe).frames([32, 48, 63], out / 'edition')
    return dict(first=first, second=changed, editable=str(second), receipt=receipt,
                collection=report['status'], sameFrontView=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path, help='新文件夹')
    parser.add_argument('--exe', help='fw.exe 的路径')
    args = parser.parse_args()
    root = args.output.resolve()
    root.mkdir(parents=True)
    print(json.dumps(redesign(ROOT / 'sample/流光/pier.fw', root, args.exe), ensure_ascii=False, indent=2))
