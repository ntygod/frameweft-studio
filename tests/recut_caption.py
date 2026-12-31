"""Carry the bilingual design of one 流光 pier sign onto a plane rebuilt on a recut.

Every input is generated from the bundled sample in a new output folder: the
old designs, six recut films, the rebuilt planes and the conflict copies.
Requires the release fw.exe with its bin/ffmpeg.exe and Python 3.10+. No
model, key, third-party package or file outside the repository is read.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'clients/python'))
from frameweft import Cli, FrameweftError  # noqa: E402
from pier_recut import FRAME, PIER, recode, trial  # noqa: E402

TITLE, LINE, SECOND = '星河渡口', 'NIGHT PIER', 'BLUE BAY'
# Deliberately placed over the title, as a first draft often is.
CAPTION = dict(key='caption', x=.65, y=.8, width=.4,
               content=dict(kind='text', text=LINE, color='#713a39', font='Arial', bold=True))
# An independent second design: its own word, caption, colour and key.
BAY = '银沙港湾'
BAY_CAPTION = dict(key='bay.en', x=.5, y=.85, width=.4,
                   content=dict(kind='text', text='SILVER BAY', color='#214965', font='Arial', bold=True))
FRAMES = [63, 64, 80, 95]


def sign_area(portrait):
    # The checked sign box of tests/pier_recut.py, in the letterboxed frame for portrait.
    if portrait:
        return [.54, (348 + .39 * 324) / 1024, .46, .6 * 324 / 1024]
    return [.54, .39, .46, .6]


def clips(path):
    return {c['id']: c for c in json.loads(Path(path).read_bytes())['clips']}


def field(path, name='second'):
    return next(c for c in clips(path).values() if c.get('param') == name)


def span(c):
    return [c['start'], c['start'] + c['len']]


def digest(*paths):
    return [hashlib.sha256(Path(p).read_bytes()).hexdigest() for p in paths]


def row(survey, name='second'):
    return next(r for r in survey['rows'] if r.get('field') == name)


def close(a, b, tol=1e-6):
    """Project files print f32 values short; JSON reports print them as f64."""
    if isinstance(a, dict) and isinstance(b, dict):
        return a.keys() == b.keys() and all(close(a[k], b[k], tol) for k in a)
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(close(x, y, tol) for x, y in zip(a, b))
    if isinstance(a, float) or isinstance(b, float):
        return abs(a - b) <= tol
    return a == b


def refused(call, *words):
    try:
        call()
    except FrameweftError as error:
        assert all(w in str(error) for w in words), str(error)
        return str(error)
    raise AssertionError('accepted ' + ' '.join(words))


def own(c):
    """The new film's own plane, track, span and original, without the design."""
    plane = {k: v for k, v in c['plane'].items() if k != 'artwork'}
    return [plane, span(c), c['offset'], c['track'], c['parent'], c['original']]


def changed_keys(a, b):
    return {k for k in set(a) | set(b) if a.get(k) != b.get(k)}


def ask(cli, old, target, **choice):
    """Survey, then one explicit design decision. Returns the request and the row."""
    survey = cli.recut(old)
    key = row(survey)['id']
    request = survey['request']
    if target is not None:
        choice.setdefault('existing', target['id'])
        choice.setdefault('range', span(target))
    request['decisions'] = {key: dict(action='design', **choice)}
    preview = cli.recut(old, request)['preview']
    return request, preview, next(r for r in preview['rows'] if r['id'] == key)


def prepare(exe, out):
    """Old designs: plain text, a raw overlapping caption and the typeset sign."""
    sample = PIER / 'pier.fw'
    sid = field(sample)['id']
    old = out / 'old'
    old.mkdir()
    text, raw, typeset = old / 'text.fw', old / 'caption.fw', old / 'typeset.fw'
    Cli(sample, exe).run('edit', '-', text, data=dict(op='set', id=sid, values=dict(text=TITLE)))
    Cli(text, exe).run('edit', '-', raw, data=dict(op='surfaceArt', id=sid, artwork=[CAPTION]))
    a, b = field(text), field(raw)
    assert [k for k in set(a) | set(b) if a.get(k) != b.get(k)] == ['plane']
    assert [k for k in set(a['plane']) | set(b['plane']) if a['plane'].get(k) != b['plane'].get(k)] == ['artwork']
    view = Cli(raw, exe).surface(sid, 48, old / 'raw-front.png')
    assert view['clipped'] == [] and view['fit'], view['clipped']
    Cli(raw, exe).run('edit', '-', typeset, data=view['fit'])
    front = Cli(typeset, exe).surface(sid, 48, old / 'typeset-front.png')
    assert front['clipped'] == [] and front['primary']['text'] == TITLE
    assert [i['content'] for i in front['artwork']] == [CAPTION['content']]
    subprocess.run([exe, 'preview', typeset, '48', old / 'typeset-48.png'], check=True, stdout=subprocess.DEVNULL)
    return text, raw, typeset


def footage(ff):
    raw = subprocess.check_output([ff, '-v', 'error', '-i', PIER / 'pier.mp4', '-an',
                                   '-pix_fmt', 'yuv420p', '-f', 'rawvideo', '-'])
    assert len(raw) == 96 * FRAME
    return raw


def films(exe, raw, ff, out):
    # Third, first, second. A duplicated second shot. The second shot removed.
    for name, order in [('turned', [2, 0, 1]), ('portrait', [2, 0, 1]),
                        ('twin', [2, 1, 0, 1]), ('cut', [2, 0])]:
        folder = out / name
        folder.mkdir()
        recode(raw, ff, folder / 'new.mp4', order, name == 'portrait')
        Cli(folder / 'new.mp4', exe).run('from-video', folder / 'new.fw')


def frames(exe, path, folder, which=FRAMES):
    Cli(path, exe).frames(which, folder)
    return [str(folder / f'{t:08}.png') for t in which]


def check_write(exe, before, after, target, portrait, label, evidence, window=(64, 96)):
    """All 96 composed frames: only the sign span changes, nothing outside the box."""
    a, b = window
    cli = Cli(before, exe)
    for lo, hi in ((0, a), (b, 96)):
        if lo < hi:
            rest = cli.audit_range(after, lo, hi)
            assert rest['same'], (lo, hi, rest)
    whole = cli.audit_range(after, 0, 96, area=sign_area(portrait))
    total = whole['total']
    assert (total['first'], total['last'], total['changedFrames']) == (a, b - 1, b - a), total
    assert whole['outside']['pixels'] == 0 and whole['outside']['changedFrames'] == 0, whole['outside']
    x, y = clips(before), clips(after)
    assert x.keys() == y.keys()
    for key in x:
        if key != target:
            assert x[key] == y[key], ('another layer changed', key)
    assert own(x[target]) == own(y[target]), 'the new plane, track or span changed'
    evidence[label] = dict(changedFrames=total['changedFrames'], first=total['first'], last=total['last'],
                           pixels=total['pixels'], worstFrame=total['worstFrame'],
                           outsidePixels=whole['outside']['pixels'], otherFramesSame=True)
    return evidence[label]


def carry(exe, out, name, raw, typeset, text, report):
    portrait = name == 'portrait'
    folder = out / name
    new = folder / 'new.fw'
    fresh = Cli(new, exe)
    # Existing behaviour on the untouched new cut: plain text is suggested,
    # a plane with a caption needs a person and only offers the explicit design.
    survey = fresh.recut(text)
    assert row(survey)['id'] in survey['suggested'] and not row(survey)['bindOnly']
    for old in (raw, typeset):
        survey = fresh.recut(old)
        r = row(survey)
        assert r['id'] not in survey['suggested'] and r['bindOnly'] and r['status'] == 'review'
        assert r['range'] == [64, 96] and r['design']['supported'], r
        assert r['design']['text'] == TITLE and r['design']['caption']['content'] == CAPTION['content']
    # The editor rebuilt every plane on the new cut. Old tracks are not reused.
    kept = trial(fresh, PIER / 'pier.fw', folder, 'kept', expect_art=True)
    assert fresh.audit_range(kept, 0, 96)['same']
    target = field(kept)
    assert span(target) == [64, 96] and not target['plane'].get('artwork')
    assert target['plane']['frames'] != field(typeset)['plane']['frames']
    cli = Cli(kept, exe)
    inputs = [kept, typeset, raw, folder / 'new.mp4', PIER / 'pier.mp4']
    hashes = digest(*inputs)
    entry = report.setdefault(name, {})
    for action, status in (('keep', 'kept'), ('inherit', 'retry')):
        survey = cli.recut(typeset)
        request = survey['request']
        request['decisions'] = {row(survey)['id']: dict(action=action, existing=target['id'], range=span(target))}
        result = cli.recut(typeset, request)['preview']
        r = next(x for x in result['rows'] if x['id'] == row(survey)['id'])
        assert r['status'] == status and not result['changed'], (action, r)
    frames(exe, kept, folder / 'frames-before')
    cli.surface(target['id'], 80, folder / 'front-before.png')

    # Negative case: the clipping list is empty, yet the two lines collide.
    request, preview, r = ask(cli, raw, target)
    sheet = r['design']['report']
    assert r['status'] == 'retry' and not r['design']['placed'] and not preview['changed'], r
    assert sheet['clipped'] == [] and sheet['clearance'] < -0.5 and sheet['source']['clearance'] < -0.5
    assert '重叠' in r['detail'], r['detail']
    # The hint names the automatic layout, which this row offers.
    assert '按新平面自动排版' in r['detail'], r['detail']
    entry['overlap'] = dict(clipped=sheet['clipped'], clearance=sheet['clearance'],
                            sourceClearance=sheet['source']['clearance'], detail=r['detail'])
    refused(lambda: cli.recut(raw, request, output=folder / 'overlap.fw', accept=preview['token']))
    assert not (folder / 'overlap.fw').exists()

    # Keep the typeset relative layout. Preview, cancel, stale and repeated approval.
    request, preview, r = ask(cli, typeset, target)
    sheet = r['design']['report']
    assert r['status'] == 'inherited' and r['design']['placed'] and preview['changed'], r
    assert sheet['clipped'] == [] and sheet['clearance'] > 0.5, sheet
    assert r['targetId'] == target['id'] and r['range'] == [64, 96]
    assert {s['frame'] for s in r['proof']['samples'] if s['expect'] == 'same'} >= {63}
    assert any(s['expect'] == 'changed' and (s.get('pixels') or 0) > 0 for s in r['proof']['samples'])
    assert digest(*inputs) == hashes, 'a preview wrote to disk'
    copy = folder / 'old-copy.fw'
    copy.write_bytes(typeset.read_bytes())
    stale = json.loads(copy.read_bytes())
    for c in stale['clips']:
        if c.get('param') == 'second':
            c['plane']['artwork'][0]['content']['color'] = '#204060'
    stale['revision'] = 'stale-' + stale['revision']
    staged = Cli(kept, exe).recut(copy, request)
    copy.write_text(json.dumps(stale, ensure_ascii=False), encoding='utf-8')
    entry['stale'] = refused(lambda: cli.recut(copy, request, output=folder / 'stale.fw',
                                               accept=staged['preview']['token']))
    # The same for the new cut: a changed target plane invalidates the preview.
    moved = folder / 'new-copy.fw'
    moved.write_bytes(kept.read_bytes())
    mover = Cli(moved, exe)
    pending, staged, r2 = ask(mover, typeset, target)
    assert r2['status'] == 'inherited', r2
    doc = json.loads(moved.read_bytes())
    for c in doc['clips']:
        if c['id'] == target['id']:
            c['color'] = '#102030'
    doc['revision'] = 'moved-' + doc['revision']
    moved.write_text(json.dumps(doc, ensure_ascii=False), encoding='utf-8')
    entry['staleTarget'] = refused(lambda: mover.recut(typeset, pending, output=folder / 'stale-target.fw',
                                                       accept=staged['token']))
    assert not (folder / 'stale-target.fw').exists()
    other = json.loads(json.dumps(request))
    next(iter(other['decisions'].values()))['layout'] = 'fit'
    entry['otherLayout'] = refused(lambda: cli.recut(typeset, other, output=folder / 'other.fw',
                                                     accept=preview['token']))
    assert not (folder / 'stale.fw').exists() and not (folder / 'other.fw').exists()
    assert digest(*inputs) == hashes, 'a refused approval changed an input'
    designed = folder / 'designed.fw'
    adopted = cli.recut(typeset, request, output=designed, accept=preview['token'])
    written = digest(designed)
    entry['repeatSamePath'] = refused(lambda: cli.recut(typeset, request, output=designed,
                                                        accept=preview['token']))
    assert digest(designed) == written and digest(*inputs) == hashes
    after = field(designed)
    assert after['id'] == target['id'] and after['text'] == TITLE and after['original'] == target['original']
    item, = after['plane']['artwork']
    assert item == field(typeset)['plane']['artwork'][0], 'relative layout keeps the caption values'
    numbers = check_write(exe, kept, designed, target['id'], portrait, 'relative', entry)
    front = Cli(designed, exe).surface(target['id'], 80, folder / 'front-relative.png')
    assert front['clipped'] == [] and front['primary']['text'] == TITLE
    assert close(front['artwork'], [item]), front['artwork']
    entry['relativeLayout'] = dict(clearance=sheet['clearance'], inkPx=sheet['inkPx'],
                                   reference=sheet['reference'], proof=r['proof']['status'],
                                   risks=[x['code'] for x in r['proof']['risks']], **numbers)
    frames(exe, designed, folder / 'frames-relative')
    # The next decision binds this plane. Writing again is refused.
    resumed = adopted['resume']['decisions'][next(iter(request['decisions']))]
    assert resumed['action'] == 'keep' and resumed['existing'] == target['id'] and 'layout' not in resumed
    again = Cli(designed, exe)
    _, repeat, r = ask(again, typeset, after)
    assert r['status'] == 'retry' and '已有设计' in r['detail'] and not repeat['changed'], r
    entry['repeatDesign'] = r['detail']

    # The new plane's automatic arrangement, chosen explicitly.
    request, preview, r = ask(cli, raw, target, layout='fit')
    sheet = r['design']['report']
    assert r['status'] == 'inherited' and r['design']['placed'], r
    assert sheet['clipped'] == [] and sheet['clearance'] > 0.5 and sheet['layout'] == 'fit'
    fitted = folder / 'fitted.fw'
    cli.recut(raw, request, output=fitted, accept=preview['token'])
    numbers = check_write(exe, kept, fitted, target['id'], portrait, 'fit', entry)
    Cli(fitted, exe).surface(target['id'], 80, folder / 'front-fit.png')
    entry['fitLayout'] = dict(clearance=sheet['clearance'], inkPx=sheet['inkPx'], **numbers)

    # Saved, closed and reopened from disk: change only the caption by its key.
    reopened = Cli(designed, exe)
    view = reopened.surface(target['id'], 80, folder / 'reopened-front.png')
    artwork = view['artwork']
    next(i for i in artwork if i['key'] == 'caption')['content']['text'] = SECOND
    edition = folder / 'edition.fw'
    reopened.run('edit', '-', edition, data=dict(op='surfaceArt', id=target['id'], artwork=artwork))
    second = field(edition)
    assert second['text'] == TITLE and second['plane']['artwork'][0]['content']['text'] == SECOND
    assert changed_keys(after, second) == {'plane'}
    assert own(after) == own(second)
    numbers = check_write(exe, designed, edition, target['id'], portrait, 'secondEdit', entry)
    Cli(edition, exe).surface(target['id'], 80, folder / 'front-edition.png')
    frames(exe, edition, folder / 'frames-edition')
    entry['secondEdit'] = numbers
    return kept, target, designed


def edited_targets(exe, out, kept, target, typeset, report):
    """A rebuilt primary the editor moved, scaled, turned, recoloured or faded keeps its value.

    None of these is a blank: x=0 or scale=1 are not tested for, the recorded
    style of the fitted original word is. Both layouts refuse without a design
    report, so the dialog has no prefilled front-view draft for the row.
    """
    folder = out / 'turned' / 'edited'
    folder.mkdir()
    cli = Cli(kept, exe)
    tid = target['id']
    entry = report.setdefault('editedTargets', {})
    cases = [  # label, edit, visible on the composed frames by itself
        ('x', dict(op='set', id=tid, values=dict(x=6.)), True),
        ('scale', dict(op='set', id=tid, values=dict(scale=.7)), True),
        ('scaleX', dict(op='set', id=tid, values=dict(scale=.7, x=6.)), True),
        ('angle', dict(op='surfaceArt', id=tid, t=80, values=dict(angle=4.)), True),
        ('color', dict(op='set', id=tid, values=dict(color='#be3b66')), True),
        ('opacity', dict(op='set', id=tid, values=dict(opacity=.6)), False),
        ('invisible', dict(op='set', id=tid, values=dict(opacity=0.)), False),
    ]
    for label, op, visible in cases:
        changed = folder / f'{label}.fw'
        cli.run('edit', '-', changed, data=op)
        edited = field(changed)
        for k, v in op['values'].items():
            assert close(edited[k], v), (label, k, edited[k])
        assert edited['text'] == edited['original'] == target['text'], label
        audit = cli.audit_range(changed, 0, 96, area=sign_area(False))
        total = audit['total']
        shown = [total.get('first'), total.get('last'), total['changedFrames'], audit['outside']['pixels']]
        if visible:
            assert shown == [64, 95, 32, 0], (label, shown)
        hashes = digest(changed, typeset)
        work = Cli(changed, exe)
        words = '完全透明' if label == 'invisible' else '已改过'
        details = {}
        for layout in ('relative', 'fit'):
            request, preview, r = ask(work, typeset, edited, layout=layout)
            assert r['status'] == 'retry' and words in r['detail'] and not preview['changed'], (label, layout, r)
            assert 'design' not in r and not r.get('proof') and not r.get('targetId'), (label, layout, r)
            # Without a draft the hint points outside the dialog, to manual editing.
            assert label == 'invisible' or '回到编辑器' in r['detail'], r['detail']
            dest = folder / f'{label}-{layout}.fw'
            refused(lambda: work.recut(typeset, request, output=dest, accept=preview['token']))
            assert not dest.exists(), dest
            details[layout] = r['detail']
        assert details['relative'] == details['fit'], details
        assert digest(changed, typeset) == hashes, 'a refused trial changed an input'
        entry[label] = dict(values=op['values'], editFrames=shown, editPixels=total['pixels'],
                            detail=details['relative'])


def calibrated(exe, out, kept, target, typeset, report):
    """Correcting the rebuilt track keeps the original word: the design still applies."""
    folder = out / 'turned'
    motion = Cli(kept, exe).run('motion', target['id'])
    t = 70
    hit = next(h for h in motion['frames'] if h['f'] == t)
    assert motion['base'] != t and not hit['key'], (motion['base'], hit)
    quad = [[x + .0012, y] if i == 0 else [x, y] for i, (x, y) in enumerate(hit['q'])]
    fixed = folder / 'calibrated.fw'
    Cli(kept, exe).run('edit', '-', fixed, data=dict(op='planeKey', id=target['id'], t=t, quad=quad))
    after = field(fixed)
    assert after['plane']['frames'] != target['plane']['frames']
    assert changed_keys(after, target) == {'plane'}, changed_keys(after, target)
    assert next(h for h in Cli(fixed, exe).run('motion', target['id'])['frames'] if h['f'] == t)['key']
    hashes = digest(fixed, typeset)
    request, preview, r = ask(Cli(fixed, exe), typeset, after)
    assert r['status'] == 'inherited' and preview['changed'], r
    assert digest(fixed, typeset) == hashes
    dest = folder / 'calibrated-designed.fw'
    Cli(fixed, exe).recut(typeset, request, output=dest, accept=preview['token'])
    written = field(dest)
    assert written['text'] == TITLE and written['plane']['frames'] == after['plane']['frames']
    numbers = check_write(exe, fixed, dest, target['id'], False, 'calibrated', report)
    numbers.update(keyFrame=t, proof=r['proof']['status'])


def unsupported(exe, out, kept, target, typeset, report):
    """Designs outside this round are explained and never written."""
    sid = field(typeset)['id']
    assets = json.loads(typeset.read_bytes())['assets']
    image = next(a['id'] for a in assets if a['kind'] == 'image')
    video = next(a['id'] for a in assets if a['kind'] == 'video')
    item = field(typeset)['plane']['artwork'][0]

    def art(**change):
        return dict(op='surfaceArt', id=sid, **change)
    variants = {
        'twoLayers': (art(artwork=[dict(key='boat', x=.2, y=.5, width=.3, content=dict(kind='image', asset=image)),
                                   item]), '附加图层'),
        'image': (art(artwork=[dict(item, content=dict(kind='image', asset=image))]), '图片'),
        'video': (art(artwork=[dict(item, content=dict(kind='video', asset=video))]), '视频'),
        'stroke': (art(artwork=[dict(item, content=dict(kind='stroke', color='#794052', diameter=1.8,
                                                       points=[[0, 1], [6, 0], [15, 1.7]]))]), '手绘'),
        'aspect': (art(aspect=3.0), '宽高比'),
        # A curved mesh on the old plane, and keyframes on the old primary.
        'mesh': (dict(op='bend', id=sid, t=48, action='enable'), '网格'),
        'keyframes': (dict(op='key', id=sid, t=48), '关键帧'),
        # Two lines of primary text, or an old layer nobody can see.
        'multiline': (dict(op='set', id=sid, values=dict(text='星河\n渡口')), '多行'),
        'invisible': (dict(op='set', id=sid, values=dict(opacity=0.)), '完全透明'),
    }
    cli = Cli(kept, exe)
    hashes = digest(kept)
    entry = report.setdefault('unsupported', {})
    for name, (op, words) in variants.items():
        old = out / 'old' / f'{name}.fw'
        Cli(typeset, exe).run('edit', '-', old, data=op)
        offer = row(cli.recut(old))['design']
        assert not offer['supported'] and words in offer['reason'], (name, offer)
        _, preview, r = ask(cli, old, target)
        assert r['status'] == 'retry' and not preview['changed'], (name, r)
        # The list and the write apply the same check and give the same reason.
        assert r['detail'] == offer['reason'], (name, r['detail'], offer['reason'])
        entry[name] = offer['reason']
    # A caption is one line by construction: the editor refuses a second line.
    entry['captionLines'] = refused(lambda: Cli(typeset, exe).run(
        'edit', '-', out / 'old' / 'caption-lines.fw',
        data=art(artwork=[dict(item, content=dict(item['content'], text='NIGHT\nPIER'))])), '单行')
    assert not (out / 'old' / 'caption-lines.fw').exists()
    assert digest(kept) == hashes


def kept_word(exe, out, kept, target, report):
    """The old primary still shows the original word: never move or redraw it."""
    sample = PIER / 'pier.fw'
    sid = field(sample)['id']
    old = out / 'old' / 'kept-word.fw'
    Cli(sample, exe).run('edit', '-', old, data=dict(op='surfaceArt', id=sid, artwork=[CAPTION]))
    cli = Cli(kept, exe)
    offer = row(cli.recut(old))['design']
    assert offer['supported'] and offer['kept'] and offer['text'] == '晚风码头', offer
    hashes = digest(kept)
    _, preview, r = ask(cli, old, target, layout='fit')
    assert r['status'] == 'retry' and '原片印字' in r['detail'] and not preview['changed'], r
    # The relative layout writes the caption only: no text, position or scale
    # for the primary. This draft's caption sits on the word, so it stops too.
    # The dialog hides the automatic layout for a kept word; so does the hint.
    _, preview, near = ask(cli, old, target)
    sheet = near['design']['report']
    assert sheet['source']['kept'] and 'values' not in sheet['write'], sheet['write']
    assert [i['content'] for i in sheet['write']['artwork']] == [CAPTION['content']]
    assert near['status'] == 'retry' and '重叠' in near['detail'] and not preview['changed'], near
    assert '自动排版' not in near['detail'] and '正视编辑' in near['detail'], near['detail']
    assert digest(kept) == hashes
    # Placed clear of the word, the caption is written alone. Every field of
    # the primary stays exactly as the rebuild left it.
    clear = out / 'old' / 'kept-word-clear.fw'
    Cli(sample, exe).run('edit', '-', clear, data=dict(op='surfaceArt', id=sid,
                                                         artwork=[dict(CAPTION, x=.48, y=.03, width=.2)]))
    request, preview, alone = ask(cli, clear, target)
    written = alone['design']['report']
    assert alone['status'] == 'inherited' and preview['changed'], alone
    assert written['source']['kept'] and 'values' not in written['write'], written['write']
    dest = out / 'turned' / 'kept-word-caption.fw'
    cli.recut(clear, request, output=dest, accept=preview['token'])
    a, b = field(kept), field(dest)
    assert changed_keys(a, b) == {'plane'}, changed_keys(a, b)
    assert changed_keys(a['plane'], b['plane']) == {'artwork'}
    assert [i['content'] for i in b['plane']['artwork']] == [CAPTION['content']]
    entry = report.setdefault('keptWord', {})
    numbers = check_write(exe, kept, dest, target['id'], False, 'captionOnly', entry)
    Cli(dest, exe).surface(target['id'], 80, out / 'turned' / 'front-kept-word.png')
    frames(exe, dest, out / 'turned' / 'frames-kept-word')
    numbers.update(clearance=written['clearance'], inkPx=written['inkPx'], proof=alone['proof']['status'],
                   risks=[x['code'] for x in alone['proof']['risks']])
    entry.update(kept=offer['kept'], fit=r['detail'], relative=near['detail'], written=sorted(sheet['write']))


def conflicts(exe, out, kept, target, designed, typeset, report):
    """Wrong, protected, missing, ambiguous or deleted targets keep their values."""
    entry = report.setdefault('conflicts', {})
    folder = out / 'turned'
    cli = Cli(kept, exe)
    guarded = json.loads(kept.read_bytes())
    for c in guarded['clips']:
        if c['id'] == target['id']:
            c['manualOnly'] = True
    guarded['revision'] = 'guarded-' + guarded['revision']
    protected = folder / 'protected.fw'
    protected.write_text(json.dumps(guarded, ensure_ascii=False), encoding='utf-8')
    first = field(kept, 'first')
    symbol = field(kept, 'symbol')
    cases = [
        ('protected', Cli(protected, exe), target, {}, '受保护'),
        ('otherSign', cli, first, {}, ''),
        ('notPlane', cli, symbol, {'range': span(target)}, ''),
        ('missing', cli, None, {'existing': 'no-such-layer', 'range': span(target)}, ''),
        ('designed', Cli(designed, exe), target, {}, '已有设计'),
    ]
    # The rebuilt plane itself carries a curved mesh or keyframes.
    for label, op, words in (('targetMesh', dict(op='bend', id=target['id'], t=80, action='enable'), '网格'),
                             ('targetKeys', dict(op='key', id=target['id'], t=80), '关键帧')):
        changed = folder / f'{label}.fw'
        cli.run('edit', '-', changed, data=op)
        cases.append((label, Cli(changed, exe), target, {}, words))
    for label, client, aim, choice, words in cases:
        _, preview, r = ask(client, typeset, aim, **choice)
        assert r['status'] == 'retry' and not preview['changed'], (label, r)
        assert words in r['detail'], (label, r['detail'])
        entry[label] = r['detail']
    # A trial never writes; its kept source and the guarded copy are unchanged.
    assert field(protected)['manualOnly'] and not field(protected)['plane'].get('artwork')


def twin(exe, out, typeset, report):
    """A repeated second shot: no batch choice, one explicit plane only."""
    folder = out / 'twin'
    cli = Cli(folder / 'new.fw', exe)
    survey = cli.recut(PIER / 'pier.fw')
    rows = {r['field']: r for r in survey['rows']}
    second = rows['second']
    shots = [o['newRange'] for o in second['options'] if o['timeStatus'] == 'aligned']
    assert second['id'] not in survey['suggested'] and sorted(shots) == [[32, 64], [96, 128]], second['options']
    # Rebuild both copies of the second sign, one explicit candidate at a time.
    current = folder / 'new.fw'
    for shot in shots:
        work = Cli(current, exe)
        survey = work.recut(PIER / 'pier.fw')
        index = next(i for i, o in enumerate(row(survey)['options']) if o['newRange'] == shot)
        request = survey['request']
        request['decisions'] = {row(survey)['id']: dict(action='inherit', candidate=index)}
        preview = work.recut(PIER / 'pier.fw', request)['preview']
        assert preview['summary']['applied'] == 1, preview['summary']
        nxt = folder / f'kept-{shot[0]}.fw'
        work.recut(PIER / 'pier.fw', request, output=nxt, accept=preview['token'])
        current = nxt
    planes = sorted((c for c in clips(current).values() if c.get('plane')), key=lambda c: c['start'])
    assert [span(c) for c in planes] == [[32, 64], [96, 128]], [span(c) for c in planes]
    work = Cli(current, exe)
    survey = work.recut(typeset)
    r = row(survey)
    assert r['id'] not in survey['suggested'] and r['bindOnly'] and r['design']['supported']
    # Binding a plane is not enough while two shots look the same.
    _, preview, waiting = ask(work, typeset, planes[1])
    assert waiting['status'] == 'retry' and '相似镜头' in waiting['detail'] and not preview['changed'], waiting
    wanted = next(i for i, o in enumerate(r['options']) if o['newRange'] == [96, 128])
    _, preview, wrong = ask(work, typeset, planes[0], candidate=wanted)
    assert wrong['status'] == 'retry' and not preview['changed'], wrong
    # The first sign's shot is only a look-alike: its timing is not matched.
    alike = next(i for i, o in enumerate(r['options']) if o['timeStatus'] != 'aligned')
    _, preview, unclear = ask(work, typeset, planes[1], candidate=alike)
    assert unclear['status'] == 'retry' and not preview['changed'], unclear
    request, preview, result = ask(work, typeset, planes[1], candidate=wanted)
    assert result['status'] == 'inherited' and result['targetId'] == planes[1]['id'], result
    dest = folder / 'designed.fw'
    work.recut(typeset, request, output=dest, accept=preview['token'])
    after = clips(dest)
    assert after[planes[0]['id']] == clips(current)[planes[0]['id']], 'the other copy changed'
    audit = work.audit_range(dest, 0, 128)
    total = audit['total']
    assert (total['first'], total['last'], total['changedFrames']) == (96, 127, 32), total
    report['twin'] = dict(waiting=waiting['detail'], wrongShot=wrong['detail'], lookAlike=unclear['detail'],
                          changed=[total['first'], total['last'], total['changedFrames']],
                          untouchedCopy=span(planes[0]))


def cut(exe, out, typeset, report):
    """The second shot is gone. No plane on the new cut may receive its design."""
    folder = out / 'cut'
    cli = Cli(folder / 'new.fw', exe)
    survey = cli.recut(PIER / 'pier.fw')
    rows = {r['field']: r for r in survey['rows']}
    assert rows['second']['status'] == 'deleted' and rows['second']['id'] not in survey['suggested']
    request = survey['request']
    request['decisions'] = {uid: dict(action='inherit') for uid in survey['suggested']}
    preview = cli.recut(PIER / 'pier.fw', request)['preview']
    kept = folder / 'kept.fw'
    cli.recut(PIER / 'pier.fw', request, output=kept, accept=preview['token'])
    work = Cli(kept, exe)
    survey = work.recut(typeset)
    r = row(survey)
    assert r['status'] == 'deleted' and r['id'] not in survey['suggested'] and r['range'] is None
    hashes = digest(kept)
    for other in (c for c in clips(kept).values() if c.get('plane')):
        _, preview, result = ask(work, typeset, other)
        assert result['status'] == 'retry' and not preview['changed'], result
    _, preview, result = ask(work, typeset, None, existing=field(kept, 'first')['id'], range=[32, 64])
    assert result['status'] == 'retry' and '已删除' in result['detail'], result
    assert digest(kept) == hashes
    report['cut'] = dict(status=r['status'], detail=result['detail'])


def independent(exe, raw, ff, out, report):
    """Second, third, first shot: another word, caption and key land on [0, 32) only."""
    sample = PIER / 'pier.fw'
    sid = field(sample)['id']
    draft, bay = out / 'old' / 'bay-draft.fw', out / 'old' / 'bay.fw'
    Cli(sample, exe).run('edit', '-', draft, data=dict(op='surfaceArt', id=sid, values=dict(text=BAY),
                                                         artwork=[BAY_CAPTION]))
    view = Cli(draft, exe).surface(sid, 48, out / 'old' / 'bay-draft-front.png')
    assert view['clipped'] == [] and view['fit'], view['clipped']
    Cli(draft, exe).run('edit', '-', bay, data=view['fit'])
    front = Cli(bay, exe).surface(sid, 48, out / 'old' / 'bay-front.png')
    assert front['clipped'] == [] and front['primary']['text'] == BAY
    entry = report.setdefault('independent', {})
    for name, portrait in (('bay', False), ('bay-portrait', True)):
        folder = out / name
        folder.mkdir()
        recode(raw, ff, folder / 'new.mp4', [1, 2, 0], portrait)
        Cli(folder / 'new.mp4', exe).run('from-video', folder / 'new.fw')
        fresh = Cli(folder / 'new.fw', exe)
        survey = fresh.recut(sample)
        first = row(survey)
        assert first['range'] == [0, 32] and first['id'] in survey['suggested'], first
        request = survey['request']
        request['decisions'] = {first['id']: dict(action='inherit')}
        preview = fresh.recut(sample, request)['preview']
        kept = folder / 'kept.fw'
        fresh.recut(sample, request, output=kept, accept=preview['token'])
        assert fresh.audit_range(kept, 0, 96)['same']
        target = field(kept)
        assert span(target) == [0, 32] and not target['plane'].get('artwork')
        cli = Cli(kept, exe)
        offer = row(cli.recut(bay))['design']
        assert offer['supported'] and not offer['kept'] and offer['text'] == BAY, offer
        assert offer['caption']['key'] == 'bay.en', offer
        request, preview, r = ask(cli, bay, target)
        sheet = r['design']['report']
        assert r['status'] == 'inherited' and preview['changed'] and sheet['clipped'] == [], r
        designed = folder / 'designed.fw'
        cli.recut(bay, request, output=designed, accept=preview['token'])
        after = field(designed)
        assert after['text'] == BAY and after['original'] == target['original']
        assert after['plane']['artwork'] == field(bay)['plane']['artwork']
        numbers = check_write(exe, kept, designed, target['id'], portrait, name, entry, window=(0, 32))
        numbers.update(clearance=sheet['clearance'], inkPx=sheet['inkPx'], proof=r['proof']['status'])
        Cli(designed, exe).surface(target['id'], 16, folder / 'front-designed.png')
        frames(exe, designed, folder / 'frames-designed', [0, 16, 31, 32])
        # Saved, closed and reopened from disk: change only the caption by its key.
        reopened = Cli(designed, exe)
        artwork = reopened.surface(target['id'], 16, folder / 'reopened-front.png')['artwork']
        next(i for i in artwork if i['key'] == 'bay.en')['content']['text'] = 'SILVER COVE'
        edition = folder / 'edition.fw'
        reopened.run('edit', '-', edition, data=dict(op='surfaceArt', id=target['id'], artwork=artwork))
        second = field(edition)
        assert second['text'] == BAY
        assert [(i['key'], i['content']['text']) for i in second['plane']['artwork']] == [('bay.en', 'SILVER COVE')]
        assert changed_keys(after, second) == {'plane'} and own(after) == own(second)
        check_write(exe, designed, edition, target['id'], portrait, name + 'Edit', entry, window=(0, 32))
        frames(exe, edition, folder / 'frames-edition', [0, 16, 31, 32])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('exe', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--ffmpeg', type=Path)
    args = parser.parse_args()
    exe, out = args.exe.resolve(), args.output.resolve()
    out.mkdir(parents=True)
    ff = args.ffmpeg or exe.parent / 'bin/ffmpeg.exe'
    text, raw, typeset = prepare(exe, out)
    decoded = footage(ff)
    films(exe, decoded, ff, out)
    report = {}
    kept, target, designed = carry(exe, out, 'turned', raw, typeset, text, report)
    carry(exe, out, 'portrait', raw, typeset, text, report)
    kept_word(exe, out, kept, target, report)
    edited_targets(exe, out, kept, target, typeset, report)
    calibrated(exe, out, kept, target, typeset, report)
    unsupported(exe, out, kept, target, typeset, report)
    conflicts(exe, out, kept, target, designed, typeset, report)
    twin(exe, out, typeset, report)
    cut(exe, out, typeset, report)
    independent(exe, decoded, ff, out, report)
    # Inputs for the desktop checks in tests/studio_ui.cjs (sample "caption").
    session = dict(project=str(kept), previous=str(typeset), raw=str(raw), keptWord=str(out / 'old' / 'kept-word.fw'),
                   target=target['id'], row=field(typeset)['id'], first=field(typeset, 'first')['id'],
                   designed=str(designed))
    (out / 'session.json').write_text(json.dumps(session, ensure_ascii=False, indent=2), encoding='utf-8')
    (out / 'report.json').write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding='utf-8')
    for name in ('turned', 'portrait'):
        e = report[name]
        print(name, 'relative', e['relativeLayout'], 'fit', e['fitLayout'], 'edition', e['secondEdit'])
    print('independent', report['independent'])
    print('editedTargets', report['editedTargets'])
    print('calibrated', report['calibrated'], 'keptWord', report['keptWord'])
    print('conflicts', report['conflicts'])
    print('unsupported', report['unsupported'])
    print('twin', report['twin'], 'cut', report['cut'])
    print('PASS', out)


if __name__ == '__main__':
    main()
