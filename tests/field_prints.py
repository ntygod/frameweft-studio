"""Two successive edits of text filmed in the scene. See docs/Field.md.
With fw.exe alone, use the bundled train excerpt. Optionally pass original
WebM files. No downloads. The timing, text and corners are supplied by hand.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
from tempfile import mkdtemp

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'clients/python'))
from frameweft import Cli

CASES = json.loads(Path(__file__).with_suffix('.json').read_bytes())


def compare(fw, video, case, out):
    source = out / 'source.fw'
    media = json.loads(subprocess.check_output([fw, 'from-video', video, source]))
    original = Cli(source, fw)
    start, end = case['range']
    words, quad = case['words'], case['quad']
    x, y = zip(*quad)
    rect = [min(x), min(y), max(x) - min(x), max(y) - min(y)]
    prior = out / 'keep.fw'
    original.run('edit', '-', prior, data=dict(
        op='patch', id=json.loads(source.read_bytes())['clips'][0]['id'], t=case['frame'],
        start=start, end=end, original=words[0], text=words[0], quad=quad, rect=rect,
        repair='detail', fitStyle=True, projected=True, keepOriginal=True,
        manual=case.get('manual', False)))
    layer = json.loads(prior.read_bytes())['clips'][-1]['id']
    assert original.audit_range(prior, start, end)['same'], 'Materialization changed the footage'
    report = {}
    for i, (old, new) in enumerate(zip(words, words[1:])):
        cli = Cli(prior, fw)
        dest = out / (new + '.fw')
        allowed = [0, 0, 1, 1]
        if case.get('wholeWord'):
            op = dict(op='set', id=layer, values={'text': new})
            if 'prefixEnd' in case:
                allowed[2] = case['prefixEnd'] / case['boardWidth']
        else:
            at, = (j for j in range(len(old)) if old[j] != new[j])
            # The client uses UTF-16 positions even for a supplementary character.
            left, right = (len(old[:j].encode('utf-16-le')) // 2 for j in (at, at+1))
            op = dict(op='typeset', id=layer, start=left, end=right, text=new[at], restore='glyph')
        if 'glyphWindows' in case:
            # Windows are measured on the original, independently of the
            # fitted cells. Some shots combine two cap heights on one row.
            left, right = case['glyphWindows'][i]
            width = case['boardWidth']
            allowed = [left / width, 0, (right - left) / width, 1]
        cli.run('edit', '-', dest, data=op)
        audit = cli.audit_follow(dest, start, end, layer, allowed=allowed, windows=[allowed])
        report[new] = audit
        (out / 'measurements.json').write_text(json.dumps(report, indent=2), 'utf-8')
        # The yellow car leaves the frame. The audit must disclose the exact
        # cropped interval while still checking every visible pixel there.
        assert not audit['unmapped'] and audit['partial'] == case.get('expectedPartial', []), (
            new, audit['unmapped'], audit['partial'])
        assert audit['total']['changedFrames'] == end - start and not audit['outside']['pixels'], audit
        prior = dest
    if case.get('checkRest'):
        # Inspect every other frame, including any later copy of the same number.
        for label, a, b in [('before', 0, start), ('after', end, media['frames'])]:
            report[label] = original.audit_range(prior, a, b)
            assert report[label]['same'], report[label]
        (out / 'measurements.json').write_text(json.dumps(report, indent=2), 'utf-8')
    print(' -> '.join(words), [report[w]['total']['pixels'] for w in words[1:]], flush=True)


def search(fw, video, case, out, extra):
    """No saved tracking. Evaluate the first sample on either side of the manual example."""
    source = out / 'raw.fw'
    subprocess.check_output([fw, 'from-video', video, source])
    original = source.read_bytes()
    clip = json.loads(original)['clips'][0]['id']
    t = case['frame']
    a, b = case['range']
    expected = case['words'][0]
    client = Cli(source, fw)
    for tag, span in [('before', [a, t]), ('later', [t + 1, b])]:
        request = dict(query=expected, evidence=True, example=dict(
            clip=clip, t=t, quad=case['quad'], search=span, read=True, extraReads=extra))
        result = client.candidates(**request)
        for suffix, value in [('request', request), ('result', result)]:
            (out / f'{tag}-{suffix}.json').write_text(
                json.dumps(value, ensure_ascii=False, indent=2), encoding='utf8')
        events = [event for item in result['items'] for event in item['events']]
        reader = result['context']['reader']
        answers = [(event['frame'], (event['reading'] or {}).get('text'), event['status'])
                   for event in events]
        print(out.name, expected, tag, reader['backend'], answers, reader['error'] or '', flush=True)
    assert source.read_bytes() == original


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('exe', type=Path)
    parser.add_argument('original', type=Path, nargs='*')
    parser.add_argument('--search', action='store_true', help='look for the same label on other frames')
    parser.add_argument('--extra-reads', type=int, default=0, help='optional extra samples for --search')
    args = parser.parse_args()
    work = ROOT / '.ai-work'
    work.mkdir(exist_ok=True)
    folder = Path(mkdtemp(prefix='field-prints-', dir=work))
    print(folder, flush=True)
    for video in args.original or [ROOT / 'sample' / '机车号' / 'train.mp4']:
        with video.open('rb') as stream:
            digest = hashlib.file_digest(stream, 'sha256').hexdigest()
        matches = [(k, c) for k, c in CASES.items() if c['sha256'] == digest]
        if not matches:
            raise SystemExit(f'{video}: use the bundled train.mp4 or an original WebM in docs/Field.md')
        for name, case in matches:
            out = folder / name
            out.mkdir()
            if args.search:
                search(args.exe.resolve(), video.resolve(), case, out, args.extra_reads)
            else:
                compare(args.exe.resolve(), video.resolve(), case, out)
