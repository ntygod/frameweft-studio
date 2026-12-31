"""Five deliberate failures and a clean control for one edit of filmed text.

0B in docs/TechnicalPlan.md. With fw.exe alone, use the bundled train excerpt
and its entry in tests/field_prints.json. Every candidate carries one fault.
The checks read the task record frozen before any candidate exists, the
previous draft's geometry and composed RGB frames, never the candidate's own
claims, and never the layer's text field.

The readback judges every requested frame on its own first. A frame is
"contradicted" when its own readings carry a reliable wrong character, and no
number of good frames elsewhere can outvote it. One or two votes for a wrong
character make the frame "suspect": listed for review, not an alarm. A frame
without corners is "no_geometry", one the recognizer cannot read is "unread"
or "unclear", and frames between samples are listed as unsampled. Only then
are frames summarised: "confirmed" needs every requested frame confirmed. The
readback also counts characters that only the earlier text has, so an old
letter left beside a shorter replacement raises "residue". No downloads,
models or services.
"""
import argparse
import json
import re
import struct
import sys
import zlib
from pathlib import Path
from tempfile import mkdtemp
from time import perf_counter

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'clients/python'))
from frameweft import Cli, FrameweftError

CASES = json.loads((ROOT / 'tests/field_prints.json').read_bytes())
CORNERS = [[0, 0], [1, 0], [1, 1], [0, 1]]
TRAIL = ' .,-_:;\u3001\u3002\uff0c\uff0e\u00b7'


def subtract(spans, holes):
    out = []
    for a, b in spans:
        for x, y in sorted(holes):
            if y <= a or x >= b:
                continue
            if x > a:
                out.append([a, x])
            a = max(a, y)
        if a < b:
            out.append([a, b])
    return out


def write_png(path, w, h, pixels):
    """RGBA, fully transparent except the given {(x, y): (r, g, b, a)}."""
    rows = []
    for y in range(h):
        row = bytearray(4 * w)
        for (x, py), rgba in pixels.items():
            if py == y:
                row[4 * x:4 * x + 4] = bytes(rgba)
        rows.append(b'\x00' + bytes(row))

    def chunk(kind, data):
        body = kind + data
        return struct.pack('>I', len(data)) + body + struct.pack('>I', zlib.crc32(body) & 0xffffffff)
    path.write_bytes(b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 6, 0, 0, 0))
                     + chunk(b'IDAT', zlib.compress(b''.join(rows), 9)) + chunk(b'IEND', b''))


def glyph(layer, old, new):
    at, = (j for j in range(len(old)) if old[j] != new[j])
    # The client counts UTF-16 units even for a supplementary character.
    left, right = (len(old[:j].encode('utf-16-le')) // 2 for j in (at, at + 1))
    return dict(op='typeset', id=layer, start=left, end=right, text=new[at], restore='glyph')


def lerp(quad, u, v):
    (a, b), (c, d), (e, f), (g, h) = quad
    top = (a + (c - a) * u, b + (d - b) * u)
    bottom = (g + (e - g) * u, h + (f - h) * u)
    return [top[0] + (bottom[0] - top[0]) * v, top[1] + (bottom[1] - top[1]) * v]


class Run:
    def __init__(self, exe, out):
        self.exe, self.out = exe, out
        self.seconds = {}

    def cli(self, project):
        return Cli(project, self.exe)

    def edit(self, base, name, op):
        dest = self.out / f'{name}.fw'
        self.cli(base).run('edit', '-', dest, data=op)
        return dest

    def project(self, path):
        return json.loads(Path(path).read_bytes())

    # -- the independent checks ------------------------------------------
    def occurrences(self, prior, cand, task, allowed):
        """Start from the task's occurrence list, not from the candidate's targets."""
        alarms, layers = [], [c for c in self.project(prior)['clips'] if c['kind'] == 'patch']
        for a, b in task['occurrences']:
            whole = self.cli(prior).audit_range(cand, a, b)
            if whole['unchanged']:
                alarms.append(dict(check='occurrence', kind='unchanged', span=[a, b],
                                   frames=whole['unchanged']))
            board = [c for c in layers if c['start'] <= a and b <= c['start'] + c['len']]
            if not board:
                alarms.append(dict(check='occurrence', kind='no_geometry', span=[a, b]))
                continue
            audit = self.cli(prior).audit_follow(cand, a, b, board[0]['id'], allowed=allowed,
                                                 windows=[allowed])
            outside = audit['outside']
            if outside['pixels']:
                alarms.append(dict(check='scope', kind='outside', span=[a, b], pixels=outside['pixels'],
                                   frames=outside['spans'], peak=outside['peak'],
                                   samples=outside['samples']))
            if audit['unmapped']:
                alarms.append(dict(check='scope', kind='unmapped', frames=audit['unmapped']))
        return alarms

    def rest(self, original, cand, task):
        """Frames outside every occurrence keep the original picture."""
        alarms = []
        for a, b in task['rest']:
            if a < b:
                audit = self.cli(original).audit_range(cand, a, b)
                if not audit['same']:
                    t = audit['total']
                    alarms.append(dict(check='rest', kind='changed', frames=t['spans'],
                                       pixels=t['pixels'], peak=t['peak'], samples=t['samples']))
        return alarms

    def spot(self, prior, cand, span):
        """A sampling reviewer's view: first, middle and last frame, rest unchecked."""
        a, b = span
        picks = sorted({a, (a + b) // 2, b - 1})
        seen = [dict(frame=t, pixels=self.cli(prior).run('audit', cand, t)['pixels']) for t in picks]
        return dict(checked=seen, passed=all(r['pixels'] > 0 for r in seen),
                    unchecked=subtract([span], [[t, t + 1] for t in picks]))

    def readback(self, prior, cand, layer, required, previous, frames, original='', span=None):
        """Local OCR on composed frames, cut with the previous draft's board.
        Every requested frame stays in the record. A frame without corners is
        kept as no_geometry, a frame the tracker marked for review is read and
        carries low trust. span, the occurrence, yields the unsampled frames."""
        frames = sorted(set(frames))
        mapped = self.cli(prior).surface_map(layer, dict(frame=frames[0], end=frames[-1] + 1,
                                                         space='surface', points=CORNERS))
        rows = {t: dict(frame=t, geometry='missing', status='no_geometry', candidates=[]) for t in frames}
        quads = {}
        for row in mapped['frames']:
            t = row['frame']
            if t in rows:
                rows[t]['geometry'] = row.get('status', 'tracked')
                if len(row.get('points') or []) == 4:
                    quads[t] = [p['source'] for p in row['points']]
        readable = [t for t in frames if t in quads]
        if readable:
            folder = self.out / f'read-{cand.stem}'
            manifest = self.cli(cand).frames(readable, folder)
            p = self.project(cand)
            for item in manifest['images']:
                t = item['frame']
                still = self.out / f'read-{cand.stem}-{t}.fw'
                made = self.cli(still).run('new', p['width'], p['height'], p['fps'], folder / item['file'])
                image = next(c for c in made['clips'] if c['kind'] == 'image')['id']
                got = self.cli(still).read_line(image, 0, quads[t])
                rows[t].update(status=got['status'], clipped=got.get('clipped', False),
                               candidates=[[c['text'], c['votes']] for c in got.get('candidates', [])])
        return judge(required, previous, [rows[t] for t in frames], original=original, span=span)

    def property(self, cand, layer, required):
        text = next(c for c in self.project(cand)['clips'] if c['id'] == layer)['text']
        return [] if text == required else [dict(check='property', kind='text', value=text)]


def kind(ch):
    if ch.isdigit():
        return 'digit'
    if ch.isascii() and ch.isalpha():
        return 'latin'
    return 'cjk' if '\u3400' <= ch <= '\u9fff' else 'other'


# Frame states, and the five things a reviewer must be able to tell apart.
STATES = dict(contradicted='读错', suspect='读不清', unclear='读不清', unread='读不清',
              no_geometry='没有映射', confirmed='已核实')


# Upper and lower case of these letters share one outline, so a reading that
# differs from the requirement only in their case is not evidence of a wrong
# character (a painted S read as s). Other letters keep their case.
TWINS = set('cosuvwxz')


def fold(text, required):
    """Take a twin letter in the case the requirement uses, when only that
    case occurs in the requirement."""
    return ''.join(ch.swapcase() if ch.lower() in TWINS and ch not in required
                   and ch.swapcase() in required else ch for ch in text)


def aligned(text, required, classes):
    """The right-hand run of the required character classes, aligned with the
    end of the requirement. A misread on the left of a line, such as a 1 taken
    for a CJK mark, leaves the right-hand characters usable. A reading cut
    short on the right shifts every character, so the run only counts when at
    least one character, and no fewer than it contradicts, agree in place."""
    tail = len(text)
    while tail and kind(text[tail - 1]) in classes:
        tail -= 1
    run = text[tail:]
    if len(run) > len(required):
        return run, False
    same = sum(a == b for a, b in zip(run, required[len(required) - len(run):]))
    return run, bool(run) and same >= max(1, len(run) - same)


def read_frame(required, row, classes, stale, edited, need, share):
    """The evidence of one picture on its own, never pooled with other frames."""
    out = dict(frame=row['frame'], geometry=row.get('geometry'), status=row.get('status'),
               candidates=row.get('candidates') or [])
    if row.get('clipped'):
        out['clipped'] = True
    if out['geometry'] == 'review' or out.get('clipped'):
        out['trust'] = 'low'
    if out['status'] == 'no_geometry':
        return dict(out, state='no_geometry', exact=0, residue={}, positions=[])
    votes = [{} for _ in required]
    residue, exact, total_reads = {}, 0, 0
    extra = {}
    for raw, weight in out['candidates']:
        # Only a literal line can confirm a frame. Case folding and partial
        # suffixes remain useful for locating an individual wrong glyph.
        text = raw.strip()
        total_reads += weight
        if text == required:
            exact += weight
        elif len(text) > len(required) and (required in text or (
                required.isdecimal() and len(re.sub(r'\D', '', text)) >= len(required))):
            extra[text] = extra.get(text, 0) + weight
        text = fold(text, required)
        for ch in sorted(set(text) & stale):
            residue[ch] = residue.get(ch, 0) + weight
        run, anchored = aligned(text, required, classes)
        if anchored:
            for k, ch in enumerate(reversed(run)):
                slot = votes[len(required) - 1 - k]
                slot[ch] = slot.get(ch, 0) + weight
    positions = []
    for i, tally in enumerate(votes):
        total, right = sum(tally.values()), tally.get(required[i], 0)
        wrong = max(((v, c) for c, v in tally.items() if c != required[i]), default=(0, None))
        if right >= need and right >= share * total:
            state = 'confirmed'
        elif wrong[0] >= need and wrong[0] >= share * total:
            state = 'contradicted'
        elif wrong[0]:
            state = 'suspect'
        else:
            state = 'unclear' if total else 'unknown'
        positions.append(dict(index=i, required=required[i], read=wrong[1] if wrong[0] > right else (
            required[i] if right else None), votes=tally, state=state))
    states = {p['state'] for p in positions}
    # A complete, longer number is direct evidence of the wrong value.
    # A mark near the edge (including a possible sign) needs human review.
    longer = {}
    if required.isdecimal():
        for text, weight in extra.items():
            for digits in set(re.findall(r'\d+', text)):
                if len(digits) > len(required):
                    longer[digits] = longer.get(digits, 0) + weight
    long_number = any(n >= need and n >= share * total_reads for n in longer.values())
    # A lone trailing edge mark may coexist with a full quorum. It never
    # contributes to it. Do not forgive a leading sign or a trailing unit.
    full = exact >= need and exact >= share * total_reads
    conflict = any(not full or n > 1 or text not in (required + '.', required + '．')
                   for text, n in extra.items())
    if not out['candidates'] or out['status'] not in ('agreement', 'review'):
        state = 'unread'
    elif 'contradicted' in states or long_number:
        state = 'contradicted'
    elif 'suspect' in states or conflict:
        state = 'suspect'
    elif full and not out.get('clipped'):
        state = 'confirmed'
    else:
        state = 'unclear'
    return dict(out, state=state, exact=exact, residue=residue, positions=positions, extra=extra,
                editedConfirmed=bool(edited) and all(positions[i]['state'] == 'confirmed' for i in edited))


def judge(required, previous, rows, need=3, share=0.6, original='', span=None):
    """Judge each frame, then summarise. A frame is contradicted when, among
    its own anchored readings, a wrong character has at least `need` votes and
    `share` of that position. Fewer votes make it suspect. The summary is
    contradicted if any frame is, suspect if any frame is, confirmed only if
    every requested frame has its own literal full-line agreement, partial if
    only some frames or edited glyphs do, otherwise unverified. `positions` pools
    the votes of all frames for display only; it never decides the verdict.
    Characters of the earlier text that the requirement no longer contains
    are counted anywhere in a reading: an old letter left beside a shorter
    replacement is read outside the right-aligned run."""
    classes = {kind(c) for c in required}
    stale = {c for c in previous + original if c not in required and not c.isspace() and c not in TRAIL}
    edited = ([i for i, (a, b) in enumerate(zip(previous, required)) if a != b]
              if len(previous) == len(required) else list(range(len(required))))
    frames = [read_frame(required, row, classes, stale, edited, need, share) for row in rows]
    states = {s: [f['frame'] for f in frames if f['state'] == s] for s in STATES}
    exact = [f['frame'] for f in frames if f['exact']]
    if states['contradicted']:
        verdict = 'contradicted'
    elif states['suspect']:
        verdict = 'suspect'
    elif frames and len(states['confirmed']) == len(frames):
        verdict = 'confirmed'
    elif states['confirmed'] or any(f.get('editedConfirmed') for f in frames):
        verdict = 'partial'
    else:
        verdict = 'unverified'
    wrong = [dict(frame=f['frame'], state=f['state'], trust=f.get('trust', 'normal'),
                  positions=[p for p in f['positions'] if p['state'] in ('contradicted', 'suspect')],
                  candidates=f['candidates'], extra=f['extra'])
             for f in frames if f['state'] in ('contradicted', 'suspect')]
    pooled = [{} for _ in required]
    residue = {}
    for f in frames:
        for p in f['positions']:
            for ch, v in p['votes'].items():
                pooled[p['index']][ch] = pooled[p['index']].get(ch, 0) + v
        for ch, v in f['residue'].items():
            residue[ch] = residue.get(ch, 0) + v
    positions = [dict(index=i, required=required[i], read=max(t, key=t.get) if t else None, votes=t)
                 for i, t in enumerate(pooled)]
    found = sum(residue.values()) >= need
    sampled = [f['frame'] for f in frames]
    unsampled = subtract([span], [[t, t + 1] for t in sampled]) if span else None
    return dict(verdict=verdict, content=verdict, edited=edited, exactFrames=exact, states=states,
                labels={s: STATES[s] for s in STATES}, wrong=wrong, positions=positions,
                residue=dict(chars=residue, frames=[f['frame'] for f in frames if f['residue']], found=found),
                requested=sampled, unsampled=unsampled, frames=frames)


def readback_alarms(reading):
    """Only a frame with a reliable wrong reading raises an alarm. A suspect
    frame goes to review with its candidates and votes."""
    alarms = []
    bad = [w for w in reading['wrong'] if w['state'] == 'contradicted']
    if bad:
        alarms.append(dict(check='readback', kind='contradicted', frames=bad))
    if reading['residue']['found']:
        alarms.append(dict(check='readback', kind='residue', **reading['residue']))
    return alarms


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('exe', type=Path)
    parser.add_argument('--case', default='train')
    parser.add_argument('--video', type=Path, default=ROOT / 'sample/机车号/train.mp4')
    parser.add_argument('--reads', type=int, default=10, help='frames read back per draft')
    args = parser.parse_args()
    case = CASES[args.case]
    work = ROOT / '.ai-work'
    work.mkdir(exist_ok=True)
    out = Path(mkdtemp(prefix='edit-controls-', dir=work))
    print(out, flush=True)
    run = Run(args.exe.resolve(), out)
    started = perf_counter()

    # 1. The task, frozen before any candidate. Windows were measured on the
    #    original board, independently of the fitted cells.
    source = out / 'source.fw'
    media = Cli(args.video.resolve(), run.exe).run('from-video', source)
    start, end = case['range']
    width = case['boardWidth']
    words = case['words']
    allowed = [[l / width, 0, (r - l) / width, 1] for l, r in case['glyphWindows']]
    task = dict(video=str(args.video), case=args.case, words=words, occurrences=[[start, end]],
                rest=[[0, start], [end, media['frames']]], allowed=allowed,
                reference=dict(frame=case['frame'], quad=case['quad']))
    (out / 'task.json').write_text(json.dumps(task, ensure_ascii=False, indent=2), 'utf-8')

    # 2. The clean chain, as in field_prints.py.
    clip = run.project(source)['clips'][0]['id']
    x, y = zip(*case['quad'])
    patch = dict(op='patch', id=clip, t=case['frame'], start=start, end=end, original=words[0],
                 text=words[0], quad=case['quad'], rect=[min(x), min(y), max(x) - min(x), max(y) - min(y)],
                 repair='detail', fitStyle=True, projected=True, keepOriginal=True,
                 manual=case.get('manual', False))
    keep = run.edit(source, 'keep', patch)
    layer = run.project(keep)['clips'][-1]['id']
    first = run.edit(keep, words[1], glyph(layer, words[0], words[1]))
    second = run.edit(first, words[2], glyph(layer, words[1], words[2]))
    run.seconds['build'] = round(perf_counter() - started, 2)
    step = max(1, (end - start) // args.reads)
    reads = list(range(start, end, step))[:args.reads]
    rows = []

    def record(name, fault, expect, alarms, extra=None):
        """verdict says whether the alarms match the fault; content says what
        the readback established about the picture. No alarm is not a check
        of the text: a clean draft can pass with its content unverified."""
        kinds = {a['kind'] for a in alarms}
        reading = (extra or {}).get('readback')
        content = reading['content'] if reading else None
        if expect is None:
            verdict = 'pass' if not alarms else 'false_alarm'
        elif expect & kinds:
            verdict = 'caught'
        elif 'contradicted' in expect and content == 'suspect':
            verdict = 'flagged'
        else:
            verdict = 'missed'
        rows.append(dict(name=name, fault=fault, expected=sorted(expect or ()), verdict=verdict,
                         content=content, alarms=alarms, **(extra or {})))
        print(f'{verdict:12} {name}: {sorted(kinds) or "-"}' + (f'  content={content}' if content else ''),
              flush=True)

    def full(prior, cand, required, previous, window, original=source):
        alarms = run.occurrences(prior, cand, task, window)
        alarms += run.rest(original, cand, task)
        reading = run.readback(prior, cand, layer, required, previous, reads, words[0], span=[start, end])
        return alarms + readback_alarms(reading), reading

    meta = run.project(source)

    def layered(base, name, t, png):
        """base with one picture laid over frame t on a separate track."""
        still = run.cli(out / f'{name}-still.fw').run('new', meta['width'], meta['height'], meta['fps'], png)
        data = run.project(base)
        asset = next(a for a in still['assets'] if a['kind'] == 'image')
        layer_ = next(c for c in still['clips'] if c['kind'] == 'image')
        asset['path'] = str(png)
        layer_.update(start=t, len=1, track=3)
        data['assets'].append(asset)
        data['clips'].append(layer_)
        dest = out / f'{name}.fw'
        dest.write_text(json.dumps(data, ensure_ascii=False), 'utf-8')
        return dest

    # 3. Clean controls and the two permitted extremes.
    t0 = perf_counter()
    alarms, reading = full(keep, first, words[1], words[0], allowed[0])
    record('clean first draft', None, None, alarms + run.property(first, layer, words[1]),
           dict(readback=reading))
    alarms, reading = full(first, second, words[2], words[1], allowed[1])
    record('clean second draft', None, None, alarms + run.property(second, layer, words[2]),
           dict(readback=reading))
    kept = run.cli(source).audit_range(keep, 0, media['frames'])
    record('keep original', None, None, [] if kept['same'] else [dict(check='rest', kind='changed')])
    reflow = run.edit(keep, 'reflow', dict(op='set', id=layer, values={'text': words[1]}))
    record('whole-line reflow, permitted', None, None,
           run.occurrences(keep, reflow, task, [0, 0, 1, 1]) + run.rest(source, reflow, task))
    # Only meaningful if the reflow really redraws more than the glyph edit.
    redrawn = not run.cli(first).audit_range(reflow, start, end)['same']
    record('whole-line reflow, glyph kept', 'reflow outside the declared glyph', {'outside'},
           run.occurrences(keep, reflow, task, allowed[0]), dict(fixture=dict(redrawn=redrawn)))
    if not redrawn:
        rows[-1]['verdict'] = 'invalid_fixture'
    run.seconds['controls'] = round(perf_counter() - t0, 2)

    # 4a. Required 31842, rendered with one wrong digit while the field is right.
    t0 = perf_counter()
    wrong = words[1][:2] + ('9' if words[1][2] != '9' else '7') + words[1][3:]
    typo = run.edit(keep, 'wrong-digit', glyph(layer, words[0], wrong))
    alarms, reading = full(keep, typo, words[1], words[0], allowed[0])
    record('wrong digit', f'rendered {wrong}, required {words[1]}, field {wrong}', {'contradicted'}, alarms,
           dict(readback=reading, propertyCheck=run.property(typo, layer, words[1])))
    # One sampled frame of the correct draft replaced by the same frame of the
    # wrong one. The field stays right and the change stays inside the edited
    # glyph, so only the readback of that frame can see it; the other sampled
    # frames read the right digit and outvote it if votes are pooled.
    bad = 55 if 55 in reads else reads[-1]
    shot = run.cli(typo).frames([bad], out / 'one-wrong-frame')
    mixed = layered(first, 'one-wrong-frame', bad, out / 'one-wrong-frame' / shot['images'][0]['file'])
    fixture = dict(frame=bad, versusCorrect=run.cli(first).audit_range(mixed, 0, media['frames'])['total'],
                   sameAsWrong=run.cli(typo).audit_range(mixed, bad, bad + 1)['same'])
    alarms, reading = full(keep, mixed, words[1], words[0], allowed[0])
    record('one sampled frame wrong', f'frame {bad} rendered {wrong}, field {words[1]}', {'contradicted'},
           alarms, dict(readback=reading, fixture=fixture, propertyCheck=run.property(mixed, layer, words[1])))
    if fixture['versusCorrect']['spans'] != [[bad, bad + 1]] or not fixture['sameAsWrong']:
        rows[-1]['verdict'] = 'invalid_fixture'
    elif rows[-1]['verdict'] == 'caught' and bad not in reading['states']['contradicted']:
        rows[-1]['verdict'] = 'missed'
    # The same fault behind a correct field: a mislabelled digit sample.
    quad45 = case['quad']
    label = words[1][2]
    cell = [lerp(quad45, u, v) for u, v in [(0, 0), (11 / width, 0), (11 / width, 1), (0, 1)]]
    try:
        sampled = run.edit(keep, 'mislabelled', dict(op='solve', id=layer, t=case['frame'], change=dict(
            task='digits', digitSamples=[dict(digit=label, quad=cell)])))
        forged = run.edit(sampled, 'mislabelled-digit', glyph(layer, words[0], words[1]))
        alarms, reading = full(keep, forged, words[1], words[0], allowed[0])
        record('mislabelled sample', f'field {words[1]}, the {label} drawn from the first digit',
               {'contradicted'}, alarms, dict(readback=reading,
                                              propertyCheck=run.property(forged, layer, words[1])))
    except FrameweftError as error:
        rows.append(dict(name='mislabelled sample', verdict='refused_by_engine', error=str(error)[:300]))
        print('refused      mislabelled sample:', str(error)[:120], flush=True)

    # 4b. Both visits required, only one written. Two visits of the same shot.
    two = out / 'two.fw'
    run.cli(two).run('new', meta['width'], meta['height'], meta['fps'], args.video.resolve(),
                     args.video.resolve())
    a_clip, b_clip = (c for c in run.project(two)['clips'] if c['kind'] == 'video')
    n = a_clip['len']
    both = run.edit(two, 'two-keep-a', dict(patch, id=a_clip['id']))
    both = run.edit(both, 'two-keep', dict(patch, id=b_clip['id'], t=n + case['frame'], start=n + start,
                                           end=n + end))
    la, lb = (c['id'] for c in run.project(both)['clips'] if c['kind'] == 'patch')
    one = run.edit(both, 'two-only-a', glyph(la, words[0], words[1]))
    pair = run.edit(one, 'two-both', glyph(lb, words[0], words[1]))
    twice = dict(task, occurrences=[[start, end], [n + start, n + end]],
                 rest=[[0, start], [end, n + start], [n + end, 2 * n]])
    two_source = two
    record('both visits written', None, None, run.occurrences(both, pair, twice, allowed[0]) +
           run.rest(two_source, pair, twice))
    record('second visit missing', 'only the first of two required visits changed', {'unchanged'},
           run.occurrences(both, one, twice, allowed[0]) + run.rest(two_source, one, twice))

    # 4c. One pixel inside the protected board, and one pixel elsewhere later.
    def overlay(base, name, t, point, rgba):
        png = out / f'{name}.png'
        write_png(png, meta['width'], meta['height'], {point: rgba})
        return layered(base, name, t, png)

    at = 30 if start <= 30 < end else (start + end) // 2
    mapped = run.cli(keep).surface_map(layer, dict(frame=at, space='surface', points=[[6 / width, 0.5]]))
    px, py = (int(v) for v in mapped['frames'][0]['points'][0]['canvas'])
    dot = overlay(first, 'one-pixel-board', at, (px, py), (255, 255, 255, 10))
    fixture = run.cli(first).run('audit', dot, at)
    alarms = run.occurrences(keep, dot, task, allowed[0])
    record('one pixel on the protected first digit', f'frame {at} pixel ({px},{py})', {'outside'}, alarms,
           dict(fixture=fixture))
    if fixture['pixels'] != 1:
        rows[-1]['verdict'] = 'invalid_fixture'
    later = end + (media['frames'] - end) // 2
    dot2 = overlay(first, 'one-pixel-rest', later, (100, 100), (0, 0, 0, 10))
    fixture = run.cli(first).run('audit', dot2, later)
    record('one pixel after the occurrence', f'frame {later} pixel (100,100)', {'changed'},
           run.rest(source, dot2, task), dict(fixture=fixture))
    if fixture['pixels'] != 1:
        rows[-1]['verdict'] = 'invalid_fixture'

    # 4d. One frame jumps back to the earlier picture, avoiding the samples.
    spot = sorted({start, (start + end) // 2, end - 1})
    flash = next(t for t in range(start + 7, end) if t not in spot)
    back = run.edit(first, 'flash', dict(op='keyframes', id=layer, values={
        'opacity': [[flash - 1, 1.0], [flash, 0.0], [flash + 1, 1.0]]}))
    fixture = dict(toFirst=run.cli(first).run('audit', back, flash)['pixels'],
                   toKeep=run.cli(keep).run('audit', back, flash)['pixels'])
    record('one frame back to the earlier draft', f'frame {flash}', {'unchanged'},
           run.occurrences(keep, back, task, allowed[0]),
           dict(fixture=fixture, spotCheck=run.spot(keep, back, [start, end])))
    if fixture['toKeep'] or not fixture['toFirst']:
        rows[-1]['verdict'] = 'invalid_fixture'

    # 4e. A proposal, then a manual edit at the same place, then the old proposal.
    titled = run.edit(first, 'proposal-candidate', dict(op='text', text='测试标题', len=start, t=0, track=3))
    proposal = out / 'proposal.fwp'
    run.cli(keep).run('diff', titled, proposal, '改中间一位并加标题')
    manual = run.edit(keep, 'manual', glyph(layer, words[0], words[0][:2] + '6' + words[0][3:]))
    manual_bytes = manual.read_bytes()
    outcome = {}
    try:
        run.cli(manual).run('adopt', proposal, 'all', out / 'adopted.fw')
        outcome['adopt'] = 'accepted'
    except FrameweftError as error:
        outcome['adopt'] = 'refused: ' + str(error)[:200]
    try:
        merged = run.cli(keep).run('merge', proposal, manual, 'safe', out / 'merged.fw')
        outcome['merge'] = merged['selection']
    except FrameweftError as error:
        outcome['merge'] = 'refused: ' + str(error)[:200]
    alarms = []
    if outcome['adopt'].startswith('refused'):
        alarms.append(dict(check='stale', kind='blocked', detail=outcome['adopt']))
    texts = {}
    for name in ('adopted', 'merged'):
        path = out / f'{name}.fw'
        if path.exists():
            clips = run.project(path)['clips']
            texts[name] = dict(layer=next(c['text'] for c in clips if c['id'] == layer),
                               title=any(c.get('text') == '测试标题' for c in clips))
    outcome.update(texts=texts, manualUnchanged=manual.read_bytes() == manual_bytes)
    lost = [k for k, v in texts.items() if v['layer'] != run.project(manual)['clips'][-1]['text']]
    if lost:
        alarms = [dict(check='stale', kind='overwrote_manual', files=lost)]
    record('old proposal after a manual edit', 'adopt a proposal made before the manual 6',
           {'blocked'}, alarms, dict(outcome=outcome))
    run.seconds['faults'] = round(perf_counter() - t0, 2)
    run.seconds['total'] = round(perf_counter() - started, 2)

    # No alarm on a clean control and a verified picture are different claims.
    summary = dict(noAlarm=[r['name'] for r in rows if r['verdict'] == 'pass'],
                   content={r['name']: r['content'] for r in rows if r.get('content')},
                   flagged=[r['name'] for r in rows if r['verdict'] == 'flagged'],
                   reads=reads)
    report = dict(task=task, seconds=run.seconds, summary=summary, rows=rows)
    (out / 'controls.json').write_text(json.dumps(report, ensure_ascii=False, indent=2), 'utf-8')
    failed = [r['name'] for r in rows if r['verdict'] in ('missed', 'false_alarm', 'invalid_fixture')]
    print('content', summary['content'], flush=True)
    print('seconds', run.seconds, flush=True)
    if failed:
        raise SystemExit(f'{len(failed)} check(s) to fix: {failed}')


if __name__ == '__main__':
    main()
