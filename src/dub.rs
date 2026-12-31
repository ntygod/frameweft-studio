//! Timed, non-destructive voice layers. A take refers only to project assets.
//! Generation and audition never happen while loading a project or rendering.
use crate::{captiming as ct, model::*, multilingual as ml, soundstage as dsp};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::Path,
};
pub const MASTER: &str = "source";
pub fn locale(tag: &str) -> Result<String> {
    if tag == MASTER || tag.is_empty() {
        Ok(MASTER.into())
    } else {
        ml::locale(tag)
    }
}
pub fn active(p: &Project) -> &str {
    if p.dub_locale.is_empty() {
        MASTER
    } else {
        &p.dub_locale
    }
}
fn line(p: &Project, c: &Clip, lang: &str) -> Option<String> {
    // Layout may insert newlines in the projected version. Preserve the
    // actual spoken text when the only change was visual wrapping.
    let t = if lang == MASTER {
        &c.text
    } else {
        let value = ml::value(p, c, lang);
        if p.dub_locale == lang {
            value
                .filter(|v| {
                    v.split_whitespace()
                        .flat_map(str::chars)
                        .eq(c.text.split_whitespace().flat_map(str::chars))
                })
                .unwrap_or(&c.text)
        } else {
            value?
        }
    };
    let v = t.split_whitespace().collect::<Vec<_>>().join(" ");
    (!v.is_empty()).then_some(v)
}
pub(crate) fn cue(c: &Clip) -> bool {
    c.kind == "caption"
        && (!c.hidden
            || c.script
                .as_ref()
                .is_some_and(|s| s.transcript && !s.overlap))
}
pub fn take<'a>(c: &'a Clip, lang: &str) -> Option<&'a Take> {
    c.script.as_ref()?.takes.get(lang)
}
pub fn has(p: &Project) -> bool {
    p.clips
        .iter()
        .any(|c| cue(c) && take(c, active(p)).is_some_and(|t| !t.mix.muted))
}
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum Bed {
    #[default]
    Reduce,
    Duck,
    Original,
}
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Mix {
    pub speed: f32,
    pub pitch: f32,
    pub pause_ms: i64,
    pub align: bool,
    pub delay_ms: i64,
    pub db: f32,
    pub pan: f32,
    pub bed: Bed,
    pub reduce_db: f32,
    pub source_track: i64,
    pub muted: bool,
}
impl Default for Mix {
    fn default() -> Self {
        Self {
            speed: 1.,
            pitch: 0.,
            pause_ms: 0,
            align: true,
            delay_ms: 0,
            db: 0.,
            pan: 0.,
            bed: Bed::Reduce,
            reduce_db: 18.,
            source_track: -1,
            muted: false,
        }
    }
}
#[derive(Default, Serialize, Deserialize, Debug, Clone)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Adjust {
    pub speed: Option<f32>,
    pub pitch: Option<f32>,
    pub pause_ms: Option<i64>,
    pub align: Option<bool>,
    pub delay_ms: Option<i64>,
    pub db: Option<f32>,
    pub pan: Option<f32>,
    pub bed: Option<Bed>,
    pub reduce_db: Option<f32>,
    pub source_track: Option<i64>,
    pub muted: Option<bool>,
}
impl Mix {
    fn valid(&self) -> bool {
        (0.65..=1.75).contains(&self.speed)
            && (-6.0..=6.).contains(&self.pitch)
            && (-280..=350).contains(&self.pause_ms)
            && (-3000..=3000).contains(&self.delay_ms)
            && (-36.0..=12.).contains(&self.db)
            && (-1.0..=1.).contains(&self.pan)
            && (0.0..=36.).contains(&self.reduce_db)
            && (-1..64).contains(&self.source_track)
    }
    fn adjust(&mut self, v: &Adjust) -> Result<()> {
        let mut m = self.clone();
        macro_rules! set{($($k:ident),*)=>{$(if let Some(x)=v.$k{m.$k=x;})*}}
        set!(
            speed,
            pitch,
            pause_ms,
            align,
            delay_ms,
            db,
            pan,
            bed,
            reduce_db,
            source_track,
            muted
        );
        ensure!(m.valid(), "配音参数超出可调范围");
        *self = m;
        Ok(())
    }
}
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Part {
    pub asset: String,
    pub first: usize,
    pub len: usize,
    #[serde(default)]
    pub gap: usize,
    #[serde(default)]
    pub rests: Vec<(usize, usize)>,
    /// Input handles before removing silence. Splices fall back to the actual cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_ms: Option<[i64; 2]>,
}
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Take {
    pub text: String,
    pub kind: String,
    pub voice: String,
    pub stamp: String,
    pub parts: Vec<Part>,
    pub mix: Mix,
    #[serde(default)]
    pub spliced: bool,
}
impl Take {
    fn raw_len(&self) -> usize {
        self.parts.iter().map(|a| a.gap + a.len).sum()
    }
    fn playback_len(&self, fit: u16) -> usize {
        self.parts.iter().fold(0, |n, p| {
            let mut len = (p.len + p.gap) as i64;
            for &(l, r) in &p.rests {
                len += dsp::pause_len(r - l, self.mix.pause_ms, fit) as i64 - (r - l) as i64
            }
            n + len.max(1) as usize
        })
    }
    fn valid(&self) -> bool {
        self.mix.valid()
            && !self.parts.is_empty()
            && self.parts.len() <= 128
            && self.parts.iter().all(|a| {
                a.first <= 48000 * 86400
                    && a.len > 0
                    && a.len <= 48000 * 120
                    && a.gap < 48000 * 8
                    && a.rests.len() <= 1200
                    && a.rests
                        .iter()
                        .all(|&(l, r)| l < r && r - l >= 24 * 48 && r <= a.len)
                    && a.rests.windows(2).all(|w| w[0].1 <= w[1].0)
            })
            && self.raw_len() <= 48000 * 120
            && self.playback_len(0) <= 48000 * 150
    }
}
pub fn validate(c: &Clip) -> Result<()> {
    if let Some(s) = &c.script
        && !s.takes.is_empty()
    {
        ensure!(
            c.kind == "caption"
                && s.takes
                    .iter()
                    .all(|(lang, t)| locale(lang).as_ref().is_ok_and(|v| v == lang) && t.valid()),
            "配音层的时长、音量或来源无效"
        )
    }
    Ok(())
}
pub fn edit(
    p: &mut Project,
    index: usize,
    lang: &str,
    v: Adjust,
    remove: bool,
    keep: bool,
) -> Result<()> {
    let lang = locale(lang)?;
    let text = line(p, &p.clips[index], &lang);
    let s = ct::script(&mut p.clips[index]);
    let t = s.takes.get_mut(&lang).context("请先录入或生成本句配音")?;
    if remove {
        s.takes.remove(&lang);
        return Ok(());
    }
    t.mix.adjust(&v)?;
    if keep {
        t.text = text.context("请先填写译文")?;
        t.spliced = true;
    }
    ensure!(t.valid(), "停顿过长，请先分句");
    Ok(())
}
// Check *before* mutating the language rows. A structural edit cannot
// approve recordings whose scripts were already out of date.
pub(crate) fn out_of_sync(p: &Project, c: &Clip) -> HashSet<String> {
    c.script
        .iter()
        .flat_map(|s| &s.takes)
        .filter(|(lang, t)| line(p, c, lang).as_deref() != Some(t.text.as_str()))
        .map(|(lang, _)| lang.clone())
        .collect()
}
fn slice_parts(t: &Take, l: usize, r: usize) -> Vec<Part> {
    let mut pos = 0;
    let mut parts = vec![];
    for a in &t.parts {
        let from = pos + a.gap;
        let to = from + a.len;
        if from < r && to > l {
            let first = from.max(l) - from;
            let end = to.min(r) - from;
            let rests = a
                .rests
                .iter()
                .filter(|&&(a, b)| a >= first && b <= end)
                .map(|&(a, b)| (a - first, b - first))
                .collect();
            parts.push(Part {
                asset: a.asset.clone(),
                first: a.first + first,
                input_ms: None,
                len: end - first,
                gap: from.saturating_sub(pos.max(l)),
                rests,
            });
        }
        pos = to;
    }
    parts
}
/// Keep both original recordings after a structural edit. Move a cut towards
/// the closest detected pause; a visible "spliced" flag requests an ear check.
pub fn split(p: &mut Project, i: usize, fraction: f64, stale: &HashSet<String>) -> Result<()> {
    let Some(s) = &p.clips[i].script else {
        return Ok(());
    };
    let all = s.takes.clone();
    for (lang, t) in all {
        let n = t.raw_len();
        let mut at = (fraction * n as f64).round() as usize;
        let mut best = at;
        let mut pos = 0;
        for a in &t.parts {
            pos += a.gap;
            for &(l, r) in &a.rests {
                let mid = pos + (l + r) / 2;
                if mid.abs_diff(at) < (n / 5).min(14400)
                    && (best == at || mid.abs_diff(at) < best.abs_diff(at))
                {
                    best = mid
                }
            }
            pos += a.len;
        }
        at = best.min(n.saturating_sub(1)).max(1);
        for (j, l, r) in [(i, 0, at), (i + 1, at, n)] {
            let mut left = t.clone();
            left.parts = slice_parts(&t, l, r);
            left.spliced = true;
            left.text = if stale.contains(&lang) {
                String::new()
            } else {
                line(p, &p.clips[j], &lang).unwrap_or_default()
            };
            let s = ct::script(&mut p.clips[j]);
            if left.parts.is_empty() {
                s.takes.remove(&lang);
            } else {
                s.takes.insert(lang.clone(), left);
            }
        }
    }
    Ok(())
}
pub fn merge(p: &Project, l: &Clip, r: &Clip, c: &mut Clip, stale: &HashSet<String>) -> Result<()> {
    let a = l.script.as_ref().map(|s| &s.takes);
    let b = r.script.as_ref().map(|s| &s.takes);
    let langs = a
        .into_iter()
        .chain(b)
        .flat_map(|m| m.keys())
        .collect::<std::collections::BTreeSet<_>>();
    for lang in langs {
        let one = take(l, lang);
        let two = take(r, lang);
        let mut next = one.or(two).unwrap().clone();
        next.spliced = true;
        if let (Some(_), Some(t)) = (one, two) {
            let n = next.parts.len();
            next.parts.extend(t.parts.clone());
            next.parts[n].gap += p.rate().samples(r.start - l.end()).clamp(0, 48000) as usize;
            next.text = if stale.contains(lang) {
                String::new()
            } else {
                line(p, c, lang).unwrap_or_default()
            };
            if t.voice != next.voice {
                next.voice = "多段录音".into()
            }
            ensure!(next.valid(), "合并后的配音过长，请分段编辑");
        } else {
            next.text.clear();
        }
        ct::script(c).takes.insert(lang.to_owned(), next);
    }
    Ok(())
}
#[derive(Clone, Debug)]
pub struct Event<'a> {
    pub cue: &'a Clip,
    pub take: &'a Take,
    pub start: i64,
    pub n: usize,
    pub voiced: Vec<(i64, i64)>,
    pub issue: &'static str,
    pub note: &'static str,
    pub rate: f32,
    pub fit: u16,
    sync: Vec<(usize, i64)>,
}
impl Event<'_> {
    pub fn end(&self) -> i64 {
        self.start + self.n as i64
    }
    pub fn status(&self) -> Value {
        let t = self.take;
        json!({"id":self.cue.id,"voice":t.voice,"kind":t.kind,"issue":self.issue,"note":self.note,"startMs":self.start/48,"durationMs":self.n/48,"inputMs":t.raw_len()/48,"tempo":self.rate,"alignedPauses":self.sync.len(),"pauseSavedMs":(t.playback_len(0)-t.playback_len(self.fit))/48,"mix":t.mix,"spliced":t.spliced})
    }
}
// Reconcile real re-entries (manual or word-level) with measured rests in
// the replacement. Monotone matching never cuts voiced signal. Ambiguous
// or missing matches leave the recording alone.
fn phrase_sync(
    c: &Clip,
    t: &Take,
    voiced: &[(i64, i64)],
    offset: i64,
    slack: i64,
) -> Vec<(usize, i64)> {
    if !t.mix.align || t.mix.pause_ms != 0 || t.parts.len() != 1 || voiced.len() < 2 || slack < 0 {
        return vec![];
    }
    let Some(s) = &c.script else { return vec![] };
    let part = &t.parts[0];
    if part.rests.is_empty() {
        return vec![];
    }
    let anchor = voiced[0].0;
    let duration = (voiced.last().unwrap().1 - anchor).max(1);
    let mut from = 0;
    let mut shift = 0;
    let mut edits = vec![];
    for span in voiced.windows(2) {
        let pause = span[1].0 - span[0].1;
        if pause < 48 * 280
            || !s.words.iter().any(|w| {
                offset + w.start * 48 == span[1].0
                    && matches!(w.timing, ct::Timing::Word | ct::Timing::Manual)
            })
        {
            continue;
        }
        let target = span[1].0 - anchor;
        let mut best = (i64::MAX, 0usize);
        let mut second = i64::MAX;
        for (i, &(l, r)) in part.rests.iter().enumerate().skip(from) {
            if r - l < 48 * 98 {
                continue;
            }
            let onset = (r + 25 * 48 + part.gap) as i64;
            let distance = (target - onset * duration / t.raw_len().max(1) as i64).abs();
            if distance > (duration / 5).min(48 * 600) {
                continue;
            }
            let cost = distance + ((r - l + 45 * 48) as i64 - pause).abs() / 4;
            if cost < best.0 {
                second = best.0;
                best = (cost, i)
            } else {
                second = second.min(cost)
            }
        }
        let (cost, i) = best;
        if cost == i64::MAX || second - cost < 48 * 60 {
            continue;
        }
        from = i + 1;
        let (l, r) = part.rests[i];
        let rest = (r - l) as i64;
        // Protect room both for the release and the following consonant.
        let wanted = (target as f64 * t.mix.speed as f64).round() as i64
            - (r + 25 * 48 + part.gap) as i64
            - shift;
        let diff = wanted.clamp(
            -(rest / 2).min(rest - 75 * 48),
            (slack - shift).min(pause * 3 / 4).min(420 * 48),
        );
        if diff.abs() < 24 * 48 {
            continue;
        }
        shift += diff;
        edits.push((i, diff));
    }
    edits
}
/// Use absolute sample positions. Split gaps between neighbours once, leaving
/// room for existing overlapping speakers. A hard picture cut limits borrowing.
pub fn layout<'a>(p: &'a Project, lang: &str) -> Vec<Event<'a>> {
    let r = p.rate();
    let end = p.duration();
    let last = r.samples(end);
    let mut cuts = p
        .clips
        .iter()
        .filter(|c| c.kind == "video" && !c.hidden)
        .flat_map(|c| [c.start, c.end()])
        .collect::<Vec<_>>();
    cuts.sort_unstable();
    let mut cues = p.clips.iter().filter(|c| cue(c)).collect::<Vec<_>>();
    cues.sort_by_key(|c| c.start);
    // Borrow from the closest silent gap. Binary searches work even with
    // long interleaved captions and multiple speakers on parallel tracks.
    let mut stops: Vec<_> = cues.iter().map(|q| q.end()).collect();
    stops.sort_unstable();
    let mut sources: HashMap<i64, Vec<(i64, i64)>> = HashMap::new();
    if cues
        .iter()
        .any(|c| take(c, lang).is_some_and(|t| t.mix.source_track >= 0))
    {
        for q in &p.clips {
            if !q.asset.is_empty() && crate::listen::can_listen(p, q) {
                sources.entry(q.track).or_default().push((q.start, q.end()))
            }
        }
        for v in sources.values_mut() {
            v.sort_unstable();
            let mut last = 0;
            for (_, until) in v {
                *until = last.max(*until);
                last = *until
            }
        }
    }
    let mut out = vec![];
    for c in cues.iter().copied() {
        let Some(t) = take(c, lang) else { continue };
        let l = r.samples(c.start);
        let h = r.samples(c.end());
        let mut left = 0;
        let mut right = last;
        let prev = stops.partition_point(|&v| v <= c.start);
        if prev > 0 {
            left = (l + r.samples(stops[prev - 1])) / 2
        }
        if let Some(q) = cues.get(cues.partition_point(|v| v.start < c.end())) {
            right = (h + r.samples(q.start)) / 2;
        }
        let j = cuts.partition_point(|&v| v <= c.start);
        if j > 0 {
            left = left.max(r.samples(cuts[j - 1]))
        }
        if let Some(t) = cuts.get(cuts.partition_point(|&v| v < c.end())) {
            right = right.min(r.samples(*t))
        }
        let mut voiced = vec![];
        let off = r.samples(c.timeline(0));
        if let Some(s) = &c.script {
            for w in &s.words {
                // Include corrected words between exact anchors. Otherwise the old voice
                // returns under exactly the words the user had to fix.
                let a = (off + w.start * 48).max(l);
                let b = (off + w.end * 48).min(h);
                if b <= a {
                    continue;
                }
                if let Some((_, prev)) = voiced.last_mut()
                    && a < *prev + 9600
                {
                    *prev = b.max(*prev);
                } else {
                    voiced.push((a, b));
                }
            }
        }
        if voiced.is_empty() {
            voiced.push((l, h))
        }
        let anchor = voiced[0].0;
        let earliest = left.max(l - 10560);
        let latest = right.min(h + 18720);
        let requested = (anchor + t.mix.delay_ms * 48).clamp(earliest, latest - 1);
        let min = if t.mix.delay_ms != 0 {
            requested
        } else {
            earliest.max(anchor - 7680)
        };
        let space = (latest - min).max(1);
        let full = t.playback_len(0);
        let ideal = (space as f64 * t.mix.speed as f64).floor() as usize;
        let fit = if full > ideal && t.mix.pause_ms == 0 {
            let spare = full - t.playback_len(1000);
            if spare > 0 {
                ((full - ideal) * 1000).div_ceil(spare).min(1000) as u16
            } else {
                0
            }
        } else {
            0
        };
        let slack = ((latest - requested) as f64 * t.mix.speed as f64).floor() as i64 - full as i64;
        let sync = phrase_sync(c, t, &voiced, off, slack);
        let actual = (t.playback_len(fit) as i64 + sync.iter().map(|v| v.1).sum::<i64>()) as usize;
        let required = actual as f32 / space as f32;
        let rate = t
            .mix
            .speed
            .max(required)
            .min((t.mix.speed * 1.35).min(1.75));
        let n = ((actual as f64 / rate as f64).round() as usize).max(1);
        let start = requested.min(latest - n as i64).max(min);
        let issue = if t.mix.source_track >= 0
            && !sources.get(&t.mix.source_track).is_some_and(|list| {
                let i = list.partition_point(|v| v.0 < c.end());
                i > 0 && list[i - 1].1 > c.start
            })
            && t.mix.bed != Bed::Original
        {
            "所选原声轨不可用，请更换声轨"
        } else if line(p, c, lang).as_deref() != Some(t.text.as_str()) {
            "文案已改，需重配或保留录音"
        } else if n as i64 > space + 1 {
            "配音过长，请缩句或加速"
        } else {
            ""
        };
        let note = if t.spliced {
            "已剪接，请试听"
        } else if rate > 1.2 {
            "语速较快"
        } else if t.mix.delay_ms != 0 && requested != anchor + t.mix.delay_ms * 48 {
            "移位已限于可用空隙"
        } else {
            ""
        };
        out.push(Event {
            cue: c,
            take: t,
            start,
            n,
            voiced,
            issue,
            note,
            rate,
            fit,
            sync,
        })
    }
    out
}
// A role with mixed casts is intentionally left unassigned. A user-selected
// one-off voice must not silently replace the entire role.
fn casting(p: &Project) -> BTreeMap<(&str, &str, &str), Option<&str>> {
    let mut cast = BTreeMap::new();
    for s in p
        .clips
        .iter()
        .filter(|c| cue(c))
        .filter_map(|c| c.script.as_ref())
    {
        for (lang, t) in &s.takes {
            if t.kind == "file" || t.spliced {
                continue;
            }
            let v = Some(t.voice.as_str());
            let found = cast
                .entry((lang.as_str(), s.speaker.as_str(), t.kind.as_str()))
                .or_insert(v);
            if *found != v {
                *found = None
            }
        }
    }
    cast
}
pub fn status(p: &Project, lang: &str) -> Result<Value> {
    let lang = locale(lang)?;
    let events = layout(p, &lang);
    let mut by_id: HashMap<_, _> = events
        .iter()
        .map(|e| {
            let mut v = e.status();
            if e.take.kind == "file" {
                v["sources"] = json!(e.take.parts.iter().map(|p|{
                let start=p.first as i64/48;
                let end=((p.first+p.len) as i64+47)/48;
                json!({"asset":p.asset,"cut":[start,end],"range":p.input_ms.unwrap_or([start,end])})
            }).collect::<Vec<_>>());
            }
            (&e.cue.id, v)
        })
        .collect();
    let mut rows = vec![];
    for c in p.clips.iter().filter(|c| cue(c)) {
        let speaker = c.script.as_ref().map(|s| &s.speaker);
        let value = line(p, c, &lang).unwrap_or_default();
        rows.push(json!({"id":c.id,"start":c.start,"end":c.end(),"role":speaker,"text":value,"dub":by_id.remove(&c.id)}));
    }
    rows.sort_by_key(|r| r["start"].as_i64());
    let bindings: Vec<_> = casting(p)
        .into_iter()
        .filter_map(|((tag, role, kind), v)| {
            v.map(|voice| json!({"locale":tag,"role":role,"kind":kind,"voice":voice}))
        })
        .collect();
    Ok(
        json!({"locale":lang,"rows":rows,"revision":p.revision,"recorded":events.len(),"bindings":bindings}),
    )
}

fn load(a: &Asset, at: usize, n: usize) -> Result<dsp::Samples> {
    let sig = crate::media::signature(a).context("配音文件不在原位置，请重新定位")?;
    dsp::cached(dsp::hash(("source", &a.path, sig, at, n)), || {
        // Native takes have a canonical 44-byte header, seek them directly. Other
        // WAV layouts and compressed recordings use the same FFmpeg decoder as media.
        use std::io::{Read, Seek, SeekFrom};
        let mut f = fs::File::open(&a.path)?;
        let mut h = [0u8; 44];
        if f.read_exact(&mut h).is_ok()
            && &h[0..4] == b"RIFF"
            && &h[8..36] == &dsp::wav(&[])[8..36]
            && &h[36..40] == b"data"
        {
            let end = (u32::from_le_bytes(h[40..].try_into().unwrap()) as usize / 2)
                .min(sig.0.saturating_sub(44) as usize / 2);
            let mut raw = vec![0u8; n.min(end.saturating_sub(at)) * 2];
            f.seek(SeekFrom::Start((44 + at * 2) as u64))?;
            f.read_exact(&mut raw)?;
            return Ok(raw
                .chunks_exact(2)
                .map(|v| i16::from_le_bytes([v[0], v[1]]) as f32 / 32768.)
                .collect());
        }
        let result = crate::media::tool("ffmpeg")
            .args([
                "-protocol_whitelist",
                "file,pipe",
                "-ss",
                &format!("{:.9}", at as f64 / 48000.),
                "-i",
            ])
            .arg(&a.path)
            .args([
                "-t",
                &format!("{:.9}", n as f64 / 48000.),
                "-vn",
                "-sn",
                "-dn",
                "-ac",
                "1",
                "-ar",
                "48000",
                "-f",
                "f32le",
                "pipe:1",
            ])
            .output()?;
        ensure!(result.status.success(), "无法解码录音，请检查音频格式");
        Ok(dsp::floats(&result.stdout))
    })
}
fn measure(a: &Asset, from_ms: i64, to_ms: i64) -> Result<Part> {
    ensure!(
        a.audio && from_ms >= 0 && from_ms <= 86400000 && to_ms >= 0,
        "请选择有声音的素材和有效区间"
    );
    let until = if to_ms > 0 {
        to_ms
    } else {
        (a.seconds * 1000.).ceil() as i64
    };
    ensure!(
        (20..=120001).contains(&(until - from_ms)),
        "每条录音选择 20 毫秒至 120 秒，可指定入出点"
    );
    let pos = from_ms as usize * 48;
    let n = ((until - from_ms) as usize * 48).min(120 * 48000);
    let x = load(a, pos, n)?;
    let (l, r, gaps) = dsp::edges(&x)?;
    Ok(Part {
        asset: a.id.clone(),
        first: pos + l,
        input_ms: Some([from_ms, until]),
        len: r - l,
        gap: 0,
        rests: gaps.into_iter().map(|(a, b)| (a - l, b - l)).collect(),
    })
}
fn take_key(p: &Project, e: &Event) -> Result<u64> {
    let t = e.take;
    let mut keys = vec![];
    for part in &t.parts {
        let a = p.asset(&part.asset)?;
        keys.push((
            &a.path,
            crate::media::signature(a),
            part.first,
            part.len,
            part.gap,
            &part.rests,
        ))
    }
    let key = dsp::hash((
        "render",
        keys,
        t.mix.pitch.to_bits(),
        t.mix.pause_ms,
        e.fit,
        &e.sync,
        e.n,
    ));
    Ok(key)
}
fn render(p: &Project, e: &Event) -> Result<dsp::Samples> {
    let t = e.take;
    dsp::cached(take_key(p, e)?, || {
        let mut x = Vec::with_capacity(t.raw_len());
        for a in &t.parts {
            let raw = load(p.asset(&a.asset)?, a.first, a.len)?;
            ensure!(
                raw.len() + 48 >= a.len && !raw.is_empty(),
                "录音时长不符，请重新导入"
            );
            x.resize(x.len() + a.gap, 0.);
            let mut part = dsp::pauses(&raw, &a.rests, t.mix.pause_ms, e.fit, &e.sync);
            let n = part.len();
            let length = 192.min(n / 3);
            for j in 0..length {
                let g = (j as f32 / length as f32).powi(2);
                part[j] *= g;
                part[n - j - 1] *= g
            }
            x.extend(part);
        }
        let mut y = dsp::stretch(&x, e.n, t.mix.pitch)?;
        let gain = dsp::gain((-20. - dsp::level(&y)).clamp(-21., 20.));
        for v in &mut y {
            *v *= gain
        }
        Ok(y)
    })
}
fn raw_block(q: &Project, from: i64, to: i64, track: i64) -> Result<(u64, dsp::Samples)> {
    let guard = q.rate().frames(2);
    let k = dsp::hash((
        "dubbed6",
        crate::mixer::identity(q, from - guard, to + guard)?,
        track,
    ));
    let data = dsp::cached(k, || crate::mixer::bed(q, from, to, track, false))?;
    Ok((k, data))
}
fn envelope(env: &mut [f32], pos: i64, a: i64, b: i64, weight: f32, attack: i64, release: i64) {
    let begin = (a - attack - pos).clamp(0, env.len() as i64) as usize;
    let end = (b + release - pos).clamp(0, env.len() as i64) as usize;
    if end <= begin {
        return;
    }
    for (i, v) in env[begin..end].iter_mut().enumerate() {
        let t = (begin + i) as i64 + pos;
        let g = if t < a {
            1. - (a - t) as f32 / attack as f32
        } else if t > b {
            1. - (t - b) as f32 / release as f32
        } else {
            1.
        };
        *v = v.max(weight * g * g * (3. - 2. * g));
    }
}
/// Tile in project time, not relative to the playback seek. The expensive
/// dry mix and source estimate are independent of locale, gain and position.
fn tile(
    p: &Project,
    q: &Project,
    events: &[Event],
    a: i64,
    b: i64,
    mode: &str,
    duration: i64,
) -> Result<Vec<f32>> {
    let r = p.rate();
    let lo = r.samples(a);
    let hi = (r.samples(b) + JOIN as i64).min(r.samples(duration));
    let frm = (a - r.frames(1)).max(0);
    let to = (b + r.frames(1)).min(duration);
    let base = r.samples(frm);
    let end = r.samples(to);
    let (key, x) = if mode == "solo" {
        (
            0,
            std::sync::Arc::<[f32]>::from(vec![0.; ((end - base) * 2) as usize]),
        )
    } else {
        raw_block(q, frm, to, -1)?
    };
    let mut y = x.to_vec();
    let n = y.len() / 2;
    let mut groups = BTreeMap::<i64, Vec<&Event>>::new();
    let mut selected = vec![];
    for e in events {
        let t = r.samples(e.cue.start).min(e.start);
        let u = r.samples(e.cue.end()).max(e.end());
        if t > end + 24000 || u + 24000 < base {
            continue;
        }
        if e.take.mix.bed != Bed::Original && e.take.mix.reduce_db > 0. {
            groups.entry(e.take.mix.source_track).or_default().push(e);
        }
        selected.push(e)
    }
    if !matches!(mode, "original" | "solo") {
        // When two speakers overlap and one is scoped to a single source,
        // process that source only once, at the stronger requested attenuation.
        if groups.len() > 1
            && let Some(global) = groups.remove(&-1)
        {
            let tracks = q
                .clips
                .iter()
                .filter(|c| c.start < to && c.end() > frm)
                .map(|c| c.track)
                .collect::<HashSet<_>>();
            for t in tracks {
                groups.entry(t).or_default().extend(&global)
            }
        }
        for (track, entries) in groups {
            let (k, src) = if track < 0 {
                (key, x.clone())
            } else {
                raw_block(q, frm, to, track)?
            };
            let mut reduce = vec![0f32; n];
            let mut duck = vec![0f32; n];
            let mut intervals = vec![];
            for e in entries {
                let strength = 1. - dsp::gain(-e.take.mix.reduce_db);
                if e.take.mix.bed == Bed::Duck {
                    envelope(&mut duck, base, e.start, e.end(), strength, 6720, 12960);
                    continue;
                }
                for &(l, h) in &e.voiced {
                    envelope(&mut reduce, base, l - 2160, h + 4080, strength, 3984, 8400);
                    let a = (l - base).clamp(0, n as i64) as usize;
                    let b = (h - base).clamp(0, n as i64) as usize;
                    if b > a {
                        intervals.push((a, b))
                    }
                }
            }
            let removed = if reduce.iter().any(|&v| v > 0.) {
                let hash = dsp::hash(("sep", k, &intervals));
                Some(dsp::cached(hash, || Ok(dsp::dialogue(&src, &intervals)))?)
            } else {
                None
            };
            for i in 0..n {
                let drop = removed.as_ref().map_or(0., |s| s[i] * reduce[i]);
                for ch in 0..2 {
                    let j = i * 2 + ch;
                    y[j] -= drop + (src[j] - drop) * duck[i];
                }
            }
        }
    }
    if matches!(mode, "mix" | "solo") {
        for e in selected {
            if e.end() < lo - 24000 || e.start > hi + 192 {
                continue;
            }
            let start = e.start.max(base);
            let until = e.end().min(end);
            if until <= start {
                continue;
            }
            let mono = render(p, e)?;
            let mix = &e.take.mix;
            let g = dsp::gain(mix.db);
            let (l, h) = (g * (1. - mix.pan).sqrt(), g * (1. + mix.pan).sqrt());
            for pos in start..until {
                let v = mono[(pos - e.start) as usize];
                let j = (pos - base) as usize * 2;
                y[j] += l * v;
                y[j + 1] += h * v
            }
        }
        if mode == "mix" {
            crate::mixer::master(p, &mut y, base)?;
            if p.console.get(&-1).is_none_or(|s| s.ceiling.is_none()) {
                dsp::limit(&mut y)
            }
        } else {
            dsp::limit(&mut y)
        }
    }
    Ok(y[((lo - base) * 2) as usize..((hi - base) * 2) as usize].to_vec())
}
// Keep one sparse audio view and interval index for a pass, not one
// project copy and O(cues) layout per five seconds. The previous guard is
// sufficient to crossfade independent estimates even during a random seek.
const JOIN: usize = 48 * 64;
pub(crate) struct Mixdown<'a> {
    p: &'a Project,
    dry: Project,
    events: Vec<Event<'a>>,
    ends: Vec<i64>,
    mode: &'a str,
    duration: i64,
    tail: Option<(i64, Vec<f32>)>,
}
impl<'a> Mixdown<'a> {
    pub(crate) fn new(p: &'a Project, lang: &str, mode: &'a str) -> Self {
        let mut events = if mode == "original" || mode == "mix" && crate::mixer::program_solo(p) {
            Vec::new()
        } else {
            layout(p, lang)
        };
        events.retain(|e| !e.take.mix.muted && e.issue.is_empty());
        let mut last = 0;
        let r = p.rate();
        let ends = events
            .iter()
            .map(|v| {
                last = last.max(r.samples(v.cue.end()).max(v.end()));
                last
            })
            .collect();
        Self {
            p,
            dry: p.audio_view(-1),
            events,
            ends,
            mode,
            duration: p.duration(),
            tail: None,
        }
    }
    fn piece(&self, a: i64, b: i64) -> Result<Vec<f32>> {
        let r = self.p.rate();
        // Guard for source references, borrowing and limiter release.
        let first = self.ends.partition_point(|&t| t < r.samples(a) - 96000);
        let last = self
            .events
            .partition_point(|e| r.samples(e.cue.start) < r.samples(b) + 96000);
        let events = &self.events[first..last];
        // Playback may request any fraction of the same absolute window.
        // Cache only the audible dependencies, never proposal or UI revisions.
        // Source separation above remains reusable across master and dub edits.
        let takes = events
            .iter()
            .map(|e| -> Result<u64> {
                Ok(dsp::hash((
                    take_key(self.p, e)?,
                    e.cue.start,
                    e.cue.len,
                    e.start,
                    &e.voiced,
                    serde_json::to_vec(&e.take.mix)?,
                )))
            })
            .collect::<Result<Vec<_>>>()?;
        let guard = r.frames(3);
        let key = dsp::hash((
            "dubs-post",
            a,
            b,
            self.duration,
            self.mode,
            takes,
            crate::mixer::identity(&self.dry, a - guard, b + guard)?,
            serde_json::to_vec(&self.p.console.get(&-1))?,
        ));
        Ok(dsp::cached(key, || {
            tile(self.p, &self.dry, events, a, b, self.mode, self.duration)
        })?
        .to_vec())
    }
    pub(crate) fn block(&mut self, from: i64, to: i64) -> Result<Vec<f32>> {
        ensure!(
            0 <= from && from < to && to <= self.duration,
            "试听范围不在时间线上"
        );
        let r = self.p.rate();
        let stride = r.frames(5);
        let mut at = from / stride * stride;
        let mut output = Vec::with_capacity(((r.samples(to) - r.samples(from)) * 2) as usize);
        while at < to {
            let h = (at + stride).min(self.duration);
            let mut piece = self.piece(at, h)?;
            let len = ((r.samples(h) - r.samples(at)) * 2) as usize;
            let a = ((r.samples(from.max(at)) - r.samples(at)) * 2) as usize;
            let b = ((r.samples(to.min(h)) - r.samples(at)) * 2) as usize;
            if at > 0 && a < JOIN * 2 && matches!(self.mode, "mix" | "bed") {
                // Same absolute 64 ms splice for playback, stem and export.
                let tail = match self.tail.take() {
                    Some((t, x)) if t == at => x,
                    _ => {
                        let prev = self.piece(at - stride, at)?;
                        prev[((r.samples(at) - r.samples(at - stride)) * 2) as usize..].to_vec()
                    }
                };
                for (j, (pair, previous)) in piece
                    .chunks_exact_mut(2)
                    .zip(tail.chunks_exact(2))
                    .enumerate()
                {
                    let u = j as f32 / JOIN as f32;
                    let fade = u * u * (3. - 2. * u);
                    for ch in 0..2 {
                        pair[ch] = previous[ch] + (pair[ch] - previous[ch]) * fade;
                    }
                }
            }
            if matches!(self.mode, "mix" | "bed") {
                self.tail = Some((h, piece.split_off(len)))
            }
            output.extend_from_slice(&piece[a..b]);
            at = h
        }
        Ok(output)
    }
}
pub fn mix(p: &Project, lang: &str, from: i64, to: i64, mode: &str) -> Result<Vec<u8>> {
    Ok(dsp::bytes(&Mixdown::new(p, lang, mode).block(from, to)?))
}
pub fn lane(p: &Project, lang: &str) -> Value {
    let r = p.rate();
    let from = |n: i64| n as f64 * r.hz() / 48000.;
    json!(layout(p,lang).into_iter().map(|e|json!({"id":e.cue.id,"start":from(e.start),"end":from(e.end()),"label":e.take.text.chars().take(72).collect::<String>(),"voice":e.take.voice,"issue":e.issue,"muted":e.take.mix.muted,"delayMs":e.take.mix.delay_ms})).collect::<Vec<_>>())
}
pub fn audition_project(p: &Project, lang: &str) -> Project {
    if lang != MASTER
        && let Some(row) = p
            .variants
            .iter()
            .find(|m| m.get("name").is_some_and(|v| v == lang))
    {
        crate::template::variant_inner(p, row, false).0
    } else {
        p.clone()
    }
}
pub fn audition(p: &Project, v: &Value) -> Result<Vec<u8>> {
    let lang = locale(&text(v, "locale")?)?;
    let id = text(v, "id")?;
    let mode = text(v, "mode")?;
    let mut q = audition_project(p, &lang);
    if v["adjust"].is_object() && mode != "original" {
        let i = q
            .clips
            .iter()
            .position(|c| c.id == id)
            .context("请重新选择此句")?;
        edit(
            &mut q,
            i,
            &lang,
            serde_json::from_value(v["adjust"].clone())?,
            false,
            false,
        )?;
    }
    let p = &q;
    if mode == "mix" || mode == "bed" {
        if let Some(e) = layout(p, &lang)
            .iter()
            .find(|e| e.cue.id == id && !e.take.mix.muted)
        {
            ensure!(e.issue.is_empty(), "{}，可单独试听原录音", e.issue)
        }
    }
    let c = p.clip(&id)?;
    ensure!(
        c.kind == "caption" && matches!(mode.as_str(), "solo" | "mix" | "bed" | "original"),
        "请先选择一句字幕"
    );
    if mode == "solo" {
        let events = layout(p, &lang);
        let e = events.iter().find(|e| e.cue.id == id).context("请先配音")?;
        let mono = render(p, e)?;
        let gain = dsp::gain(e.take.mix.db);
        let mut y = mono
            .iter()
            .flat_map(|s| {
                [
                    s * gain * (1. - e.take.mix.pan).sqrt(),
                    s * gain * (1. + e.take.mix.pan).sqrt(),
                ]
            })
            .collect::<Vec<_>>();
        dsp::limit(&mut y);
        return Ok(dsp::bytes(&y));
    }
    let r = p.rate();
    let pad = r.frame(490, 1000);
    let a = (c.start - pad).max(0);
    let b = (c.end() + pad).min(p.duration());
    ensure!(r.sec(b - a) <= 125., "请先分句");
    mix(p, &lang, a, b, &mode)
}

#[derive(Default, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Job {
    pub locale: String,
    pub ids: Vec<String>,
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub role: Option<String>,
    pub kind: String,
    pub voice: String,
    pub voices: Map,
    pub asset: String,
    pub from_ms: i64,
    pub to_ms: i64,
    pub force: bool,
    pub replace: bool,
    pub adjust: Adjust,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub jobs: Vec<Job>,
}
/// A proposal can use an existing, already trimmed audio clip, but cannot
/// name a file, choose a service or initiate synthesis.
pub(crate) fn use_recording(
    p: &mut Project,
    cue: &str,
    lang: &str,
    donor: &str,
    adjust: Adjust,
) -> Result<()> {
    let c = p.clip(donor)?;
    ensure!(
        c.kind == "audio" && p.asset(&c.asset)?.audio,
        "请引用工程里的音频片段"
    );
    let r = p.rate();
    let req = Request {
        jobs: vec![Job {
            kind: "file".into(),
            locale: lang.into(),
            ids: vec![cue.into()],
            asset: c.asset.clone(),
            from_ms: r.ticks(c.offset, 1000),
            to_ms: r.ticks(c.offset + c.len, 1000),
            force: true,
            adjust,
            ..Default::default()
        }],
    };
    let plan = plan(p, &req, "")?;
    ensure!(plan.items.len() == 1, "请先填写此版本的台词");
    build(
        p,
        plan,
        Path::new(""),
        |_, _| anyhow::bail!("提案不允许请求合成"),
        |_, _| Ok(()),
    )?;
    Ok(())
}
struct Item {
    index: usize,
    lang: String,
    words: String,
    stamp: String,
    mix: Mix,
    voice: String,
    kind: String,
    asset: String,
    from_ms: i64,
    to_ms: i64,
    reuse: Option<Part>,
    force: bool,
}
pub struct Plan {
    items: Vec<Item>,
    skip: usize,
    missing: usize,
}
impl Plan {
    pub fn need_api(&self) -> bool {
        self.items
            .iter()
            .any(|i| i.kind == "api" && i.reuse.is_none())
    }
    pub fn generated(&self) -> bool {
        self.items
            .iter()
            .any(|i| i.kind != "file" && i.reuse.is_none())
    }
    pub fn summary(&self, p: &Project) -> Value {
        let mut unique = HashSet::new();
        let mut cloud = vec![];
        let mut chars = 0;
        for i in &self.items {
            if i.kind == "api" && i.reuse.is_none() && unique.insert(&i.stamp) {
                chars += i.words.chars().count();
                cloud.push(json!({"voice":i.voice,"input":i.words}));
            }
        }
        json!({"sent":cloud,"characters":chars,"requests":cloud.len(),"total":self.items.len(),"skipped":self.skip,"missing":self.missing,"generated":self.generated(),"revision":p.revision})
    }
}
pub fn plan(p: &Project, r: &Request, provider: &str) -> Result<Plan> {
    let mut result = Plan {
        items: vec![],
        skip: 0,
        missing: 0,
    };
    let mut chosen = HashSet::new();
    let mut refs = HashMap::new();
    let assets: HashMap<_, _> = p.assets.iter().map(|a| (&a.id, a)).collect();
    for c in &p.clips {
        if let Some(s) = &c.script {
            for t in s.takes.values() {
                if !t.spliced
                    && t.parts.len() == 1
                    && !t.stamp.is_empty()
                    && assets.get(&t.parts[0].asset).is_some_and(|a| a.online())
                {
                    refs.insert(&t.stamp, &t.parts[0]);
                }
            }
        }
    }
    let cast = casting(p);
    for j in &r.jobs {
        let lang = locale(&j.locale)?;
        ensure!(
            matches!(j.kind.as_str(), "system" | "api" | "file"),
            "请选择 API、系统朗读或导入录音"
        );
        let ids: HashSet<_> = j.ids.iter().collect();
        if j.kind == "file" {
            ensure!(
                ids.len() == 1 && p.asset(&j.asset)?.audio,
                "请为一条字幕选取一份录音"
            );
        }
        let mut matches = 0;
        for (i, c) in p.clips.iter().enumerate() {
            if !cue(c)
                || !ids.is_empty() && !ids.contains(&c.id)
                || c.end() <= j.start.unwrap_or(0)
                || c.start >= j.end.unwrap_or(i64::MAX)
            {
                continue;
            }
            let speaker = c.script.as_ref().map_or("", |s| s.speaker.as_str());
            if j.role.as_ref().is_some_and(|s| s != speaker) {
                continue;
            }
            matches += 1;
            if p.protected(c) && j.kind != "file" {
                result.skip += 1;
                continue;
            }
            ensure!(
                chosen.insert((i, lang.clone())),
                "多次分配了同一语言的同一句"
            );
            let Some(words) = line(p, c, &lang) else {
                result.missing += 1;
                continue;
            };
            ensure!(
                words.chars().count() <= 900,
                "{} 帧的句子太长，请先分句",
                c.start
            );
            let prev = take(c, &lang);
            let online = prev.is_some_and(|t| {
                t.parts
                    .iter()
                    .all(|a| assets.get(&a.asset).is_some_and(|v| v.online()))
            });
            if !j.force
                && online
                && !j.replace
                && j.kind != "file"
                && prev.is_some_and(|t| t.kind == "file" || t.text == words)
            {
                result.skip += 1;
                continue;
            }
            let voice = if j.kind == "file" {
                "导入录音".into()
            } else {
                let assigned = j.voices.get(speaker).unwrap_or(&j.voice).trim();
                if !assigned.is_empty() {
                    assigned.to_string()
                } else {
                    prev.filter(|t| t.kind == j.kind && !t.spliced)
                        .map(|t| t.voice.as_str())
                        .or_else(|| {
                            cast.get(&(lang.as_str(), speaker, j.kind.as_str()))
                                .copied()
                                .flatten()
                        })
                        .unwrap_or_default()
                        .to_string()
                }
            };
            ensure!(
                !voice.is_empty()
                    && voice.len() <= 220
                    && !voice.chars().any(char::is_control)
                    && !voice.starts_with("sk-"),
                "请给当前角色选择声音"
            );
            let stamp = format!(
                "{:016x}",
                dsp::hash((
                    "dub2",
                    &j.kind,
                    if j.kind == "api" { provider } else { "" },
                    &voice,
                    &words,
                    &j.asset,
                    j.from_ms,
                    j.to_ms
                ))
            );
            if !j.force
                && let Some(t) = prev
            {
                if online && t.stamp == stamp && !t.spliced {
                    result.skip += 1;
                    continue;
                }
            }
            let mut mix = prev.map_or_else(Mix::default, |t| t.mix.clone());
            mix.adjust(&j.adjust)?;
            let reuse = if j.force || j.kind == "file" {
                None
            } else {
                refs.get(&stamp).copied().cloned()
            };
            result.items.push(Item {
                index: i,
                lang: lang.clone(),
                words,
                stamp,
                mix,
                voice,
                kind: j.kind.clone(),
                asset: j.asset.clone(),
                from_ms: j.from_ms,
                to_ms: j.to_ms,
                reuse,
                force: j.force,
            })
        }
        ensure!(matches > 0, "所选区间没有可配音字幕");
    }
    Ok(result)
}
fn material(
    p: &mut Project,
    dir: &Path,
    i: &Item,
    make: impl FnOnce() -> Result<Vec<f32>>,
) -> Result<Part> {
    if i.kind == "file" {
        return measure(p.asset(&i.asset)?, i.from_ms, i.to_ms);
    }
    fs::create_dir_all(dir)?;
    let mut file = dir.join(format!("voice-{}.wav", i.stamp));
    if i.force {
        file = dir.join(format!("voice-{}-{}.wav", i.stamp, uid()))
    }
    if !file.is_file() {
        let samples = make()?;
        ensure!(samples.len() <= 120 * dsp::HZ, "生成超过 120 秒，请先分句");
        dsp::edges(&samples)?;
        p.protect(&file)?;
        // Publish under a content key. Earlier successful phrases survive cancellation.
        let tmp = dir.join(format!(".fw-{}.wav", uid()));
        atomic(&tmp, &dsp::wav(&samples))?;
        let saved = fs::hard_link(&tmp, &file).or_else(|_| {
            use std::io::Write;
            fs::File::create_new(&file)?.write_all(&dsp::wav(&samples))
        });
        let _ = fs::remove_file(tmp);
        saved.context("未能保存配音素材")?;
    }
    let file = canonical(&file)?;
    if let Some(a) = p.assets.iter().find(|a| a.path == file) {
        return measure(a, 0, 0);
    }
    let len = file.metadata()?.len();
    ensure!(
        (45..=120 * 96000 + 44).contains(&len),
        "配音缓存长度异常，请重新生成本句"
    );
    let a = Asset {
        digest: crate::memo::file(&file, || Ok(()))?,
        preview: false,
        id: uid(),
        path: file,
        name: format!(
            "{} · {} · {}",
            if i.kind == "api" {
                "AI 配音"
            } else {
                "系统朗读"
            },
            i.voice,
            i.words.chars().take(20).collect::<String>()
        ),
        kind: "audio".into(),
        signal: None,
        audio_offset: None,
        audio_duration: None,
        display_rotation: None,
        w: 0,
        h: 0,
        rate: 0.,
        seconds: (len - 44) as f64 / 96000.,
        audio: true,
    };
    let part = measure(&a, 0, 0)?;
    p.assets.push(a);
    Ok(part)
}
pub fn build(
    p: &mut Project,
    plan: Plan,
    dir: &Path,
    mut synth: impl FnMut(&str, &str) -> Result<Vec<f32>>,
    progress: impl Fn(f64, &str) -> Result<()>,
) -> Result<Value> {
    let n = plan.items.len();
    let mut made = HashMap::new();
    let mut written = 0;
    let mut requests = 0usize;
    let mut chars = 0;
    let mut errors = vec![];
    let mut langs = HashSet::new();
    let mut created = 0;
    let mut imported = 0;
    let mut reused = 0;
    let mut last = String::new();
    let mut pending = plan.items.iter().map(|i|
        json!({"locale":i.lang,"id":p.clips[i.index].id,"at":p.clips[i.index].start})
    ).collect::<Vec<_>>();
    for (idx, i) in plan.items.into_iter().enumerate() {
        if let Err(e) = progress(
            idx as f64 / n as f64,
            &format!("{} · 第 {} / {} 句", i.lang, idx + 1, n),
        ) {
            errors.push(e.to_string());
            break;
        }
        let part = if let Some(part) = i.reuse.clone().or_else(|| made.get(&i.stamp).cloned()) {
            reused += 1;
            part
        } else {
            let before = created;
            let result = material(p, dir, &i, || {
                created += 1;
                if i.kind == "api" {
                    requests += 1;
                    chars += i.words.chars().count();
                    synth(&i.voice, &i.words)
                } else {
                    let wave = crate::speech::system_line(&i.words, &i.voice)?;
                    dsp::speech_reply(&wave)
                }
            });
            match result {
                Ok(part) => {
                    if i.kind == "file" {
                        imported += 1
                    } else if created == before {
                        reused += 1
                    }
                    made.insert(i.stamp.clone(), part.clone());
                    part
                }
                Err(e) => {
                    errors.push(format!("{} 第 {} 帧 · {e}", i.lang, p.clips[i.index].start));
                    if i.kind == "api" || errors.len() >= 5 {
                        break;
                    } else {
                        continue;
                    }
                }
            }
        };
        let t = Take {
            kind: i.kind,
            voice: i.voice,
            parts: vec![part],
            mix: i.mix,
            stamp: i.stamp,
            text: i.words,
            spliced: false,
        };
        ensure!(t.valid(), "录音或停顿过长");
        last = p.clips[i.index].id.clone();
        let c = &mut p.clips[i.index];
        ct::script(c).takes.insert(i.lang.clone(), t);
        langs.insert(i.lang);
        pending[idx] = Value::Null;
        written += 1;
    }
    ensure!(
        written > 0 || errors.is_empty(),
        "{}",
        errors.first().cloned().unwrap_or_default()
    );
    let mut issues = vec![];
    for lang in langs {
        for e in layout(p, &lang) {
            if !e.issue.is_empty() && !e.take.mix.muted {
                issues
                    .push(json!({"locale":lang,"id":e.cue.id,"frame":e.cue.start,"issue":e.issue}));
            }
        }
    }
    Ok(
        json!({"pending":pending.into_iter().filter(|v|!v.is_null()).collect::<Vec<_>>(),"id":last,"written":written,"created":created,"skipped":plan.skip,"reused":reused,"imported":imported,"missing":plan.missing,"requests":requests,"characters":chars,"issues":issues,"errors":errors}),
    )
}
pub fn stem(
    p: &Project,
    tag: &str,
    mode: &str,
    dest: &Path,
    progress: impl Fn(f64) -> Result<()>,
) -> Result<()> {
    use std::io::Write;
    let lang = locale(tag)?;
    let draft = audition_project(p, &lang);
    let p = &draft;
    ensure!(
        matches!(mode, "original" | "mix" | "solo" | "bed") && ext(dest) == "wav",
        "请选择混音、原声、配音或底声 WAV"
    );
    p.protect(dest)?;
    if mode != "original" {
        let mut heard = false;
        for e in layout(p, &lang).iter().filter(|e| !e.take.mix.muted) {
            ensure!(
                e.issue.is_empty(),
                "第 {} 帧 · {}，可手动静音后继续",
                e.cue.start,
                e.issue
            );
            heard = true;
        }
        ensure!(heard, "此版本没有可用的配音")
    }
    let rate = p.rate();
    let end = p.duration();
    let bytes = rate.samples(end) * 4;
    ensure!(
        bytes > 0 && bytes <= u32::MAX as i64 - 36,
        "时长超出 WAV 容量"
    );
    let tmp = dest.with_file_name(format!(".fw-{}.partial", uid()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = (|| -> Result<()> {
        let mut head = dsp::wav(&[]);
        head[4..8].copy_from_slice(&((bytes + 36) as u32).to_le_bytes());
        head[22] = 2;
        head[28..32].copy_from_slice(&192000u32.to_le_bytes());
        head[32] = 4;
        head[40..44].copy_from_slice(&(bytes as u32).to_le_bytes());
        file.write_all(&head)?;
        let mut pass = Mixdown::new(p, &lang, mode);
        let mut t = 0;
        while t < end {
            progress(t as f64 / end as f64)?;
            let next = (t + rate.frames(5)).min(end);
            let y = pass.block(t, next)?;
            let raw = y
                .into_iter()
                .flat_map(|s| ((s * 32767.).round().clamp(-32768., 32767.) as i16).to_le_bytes())
                .collect::<Vec<_>>();
            file.write_all(&raw)?;
            t = next
        }
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, dest)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
