//! The provider labels speech. Sample positions, cuts and reflow belong to
//! the project clock. No transcription result authorizes a file or an edit.
#[cfg(test)]
mod tests;

use crate::{captiming::*, model::*, multilingual as ml};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    sync::Arc,
};
#[derive(Default, Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Request {
    pub start: i64,
    pub end: i64,
    pub clip: String,
    pub language: String,
    pub prompt: String,
    pub words: bool,
    pub include_quiet: bool,
    /// End a long page in a nearby pause, never beyond the requested frame.
    pub seek_pause: bool,
}
/// A cursor, never permission to contact a provider. Word times through
/// finished_ms already belong to editable captions, not an API history.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Remainder {
    pub request: Request,
    pub pending: Vec<usize>,
    pub signature: String,
    pub finished_ms: i64,
}
impl Remainder {
    pub fn verify(&self, plan: &Prepared) -> bool {
        self.request == plan.request
            && !self.pending.is_empty()
            && self.pending.last().is_some_and(|&i| i < plan.packets.len())
            && self.pending.windows(2).all(|w| w[0] < w[1])
            && plan.signature() == self.signature
    }
}
pub fn can_listen(p: &Project, c: &Clip) -> bool {
    !c.muted && crate::mixer::is_sound(p, c)
}
impl Request {
    fn source(&self, p: &Project) -> Result<Project> {
        let mut q = p.audio_view(-1);
        ensure!(
            self.start >= 0 && self.end > self.start && self.end <= p.duration(),
            "请设置有效的转写区间"
        );

        ensure!(
            self.prompt.chars().count() <= 560,
            "人名或专名提示请控制在 560 字内"
        );
        if !self.language.is_empty() {
            ml::locale(&self.language)?;
        }
        q.clips.retain(|c| {
            (self.clip.is_empty() || c.id == self.clip)
                && c.end() > self.start
                && c.start < self.end
        });
        ensure!(
            !q.clips.is_empty(),
            "所选范围没有开启的声音，请先解除静音或导入字幕"
        );
        let needed = crate::encode::required(&q, false)?;
        for a in &q.assets {
            if needed.contains(&a.id) {
                a.require_original()?;
            }
        }
        Ok(q)
    }
    pub fn stamp(&self, p: &Project) -> Result<u64> {
        let q = self.source(p)?;
        let mut hasher = DefaultHasher::new();
        json!([q.rate(), self, q.console])
            .to_string()
            .hash(&mut hasher);
        // The same dependency as playback includes nested audio, camera sync,
        // returns and bus automation. Captions and picture edits are irrelevant.
        crate::mixer::identity(&q, self.start, self.end)?.hash(&mut hasher);
        Ok(hasher.finish())
    }
}
#[derive(Clone)]
pub struct Packet {
    pub from: i64,
    pub until: i64,
    pub signal: Arc<[i16]>,
    pub level: Vec<f32>,
    pub key: String,
    offset: usize,
    count: usize,
}
pub struct Prepared {
    pub source_stamp: u64,
    pub stamp: u64,
    pub ticket: String,
    pub request: Request,
    pub packets: Vec<Packet>,
    pub waveform: Vec<u8>,
    pub floor: i64,
    mix: Project,
    blocks: Vec<Block>,
    reused_blocks: usize,
    hot: std::sync::Mutex<std::collections::VecDeque<(usize, Arc<[i16]>)>>,
}
struct Block {
    from: i64,
    until: i64,
    offset: usize,
    count: usize,
}
impl Block {
    // Align analysis cells to the request, not to rounded frame boundaries.
    // Store energy and fingerprints only. A cached block needs no audio buffers.
    fn analysis_key(&self, q: &Project, last: bool) -> Result<String> {
        let guard = q.rate().frames(3) + 2;
        let span = crate::mixer::identity(q, self.from - guard, self.until + guard)?;
        crate::review::object_hash(&(
            "vad-cells-1",
            span,
            self.offset % 320,
            self.count,
            last,
            q.console.get(&-1),
        ))
    }
    fn read(&self, mix: &Project) -> Result<Arc<[i16]>> {
        let mut pcm = mono(&crate::encode::plain_mix(mix, self.from, self.until)?);
        pcm.resize(self.count, 0);
        Ok(pcm.into())
    }
}
fn prints(samples: &[i16]) -> Vec<u64> {
    samples
        .chunks(320)
        .map(|v| {
            let mut h = DefaultHasher::new();
            v.hash(&mut h);
            h.finish()
        })
        .collect()
}
impl Prepared {
    /// Rebuild exactly the approved PCM from the same mixer boundaries. A
    /// packet may straddle blocks, including at non-integer frame rates.
    pub fn packet(&self, i: usize) -> Result<Packet> {
        let mut packet = self.packets.get(i).context("切片不存在")?.clone();
        let l = packet.offset;
        let h = l + packet.count;
        let mut out = Vec::with_capacity(packet.count);
        let mut hot = self.hot.lock().unwrap();
        let start = self.blocks.partition_point(|b| b.offset + b.count <= l);
        for (index, b) in self
            .blocks
            .iter()
            .enumerate()
            .skip(start)
            .take_while(|(_, b)| b.offset < h)
        {
            let pcm = if let Some((_, pcm)) = hot.iter().find(|(k, _)| *k == index) {
                pcm.clone()
            } else {
                let pcm = b.read(&self.mix)?;
                hot.push_back((index, pcm.clone()));
                if hot.len() > 2 {
                    hot.pop_front();
                }
                pcm
            };
            out.extend_from_slice(&pcm[l.saturating_sub(b.offset)..(h - b.offset).min(b.count)]);
        }
        ensure!(
            out.len() == packet.count && crate::review::object_hash(&prints(&out))? == packet.key,
            "录音或混音已变化，已停止发送。请重新确认声音切片"
        );
        packet.signal = out.into();
        Ok(packet)
    }
}
/// This label is a prompt to audition a window, never a speech classifier.
/// Detect steady noise floors and strongly periodic accompaniment without
/// discarding quiet speech on top of them.
fn uncertain(p: &Packet) -> bool {
    let n = p.level.len();
    if n < 85 {
        return false;
    }
    let mut db = p
        .level
        .iter()
        .map(|x| 20. * x.max(0.0001).log10())
        .collect::<Vec<_>>();
    let mut sorted = db.clone();
    sorted.sort_by(f32::total_cmp);
    let range = sorted[n * 9 / 10] - sorted[n / 10];
    if range < 7. {
        return true;
    }
    if n < 190 {
        return false;
    }
    for x in &mut db {
        *x = (*x - sorted[n / 2]).clamp(-14., 14.)
    }
    let corr = |lag: usize| {
        let mut dot = 0.;
        let mut a = 0.;
        let mut b = 0.;
        for (i, &v) in db.iter().enumerate().skip(lag) {
            let y = db[i - lag];
            a += v * v;
            b += y * y;
            dot += v * y
        }
        dot / (a * b).max(0.001).sqrt()
    };
    (15..60).any(|lag| corr(lag) > 0.62 && corr(2 * lag) > 0.52)
}

impl Prepared {
    pub fn signature(&self) -> String {
        // The same speech may occur more than once. Bind a resume cursor to
        // *where* it occurred as well as to the samples of each utterance.
        let mut signature = String::with_capacity(self.packets.len() * 88);
        use std::fmt::Write;
        for p in &self.packets {
            let _ = write!(&mut signature, "{}-{}:{};", p.from, p.until, p.key);
        }
        crate::memo::key(&signature)
    }
    pub fn describe(&self, project: &Project) -> Value {
        let bytes = self.packets.iter().map(|a| 2 * a.count + 44).sum::<usize>();
        let spans = self
            .packets
            .iter()
            .map(|a| [a.from, a.until])
            .collect::<Vec<_>>();
        let mut summary = json!({"ticket":self.ticket,"analysisBlocks":self.blocks.len(),"reusedBlocks":self.reused_blocks,"bytes":bytes,"bytesByPacket":self.packets.iter().map(|p|44+2*p.count).collect::<Vec<_>>(),"uncertain":self.packets.iter().map(uncertain).collect::<Vec<_>>(),"waveform":self.waveform,"spans":spans,"startMs":self.floor,"request":self.request});
        if let Some(r) = project
            .speech_task
            .as_ref()
            .filter(|v| v.request == self.request)
        {
            summary["resume"] = if r.verify(self) {
                json!(r.pending)
            } else {
                json!([])
            };
        }
        summary
    }
}
/// Low-pass before decimation. A silent 48 kHz block must still advance time.
fn mono(data: &[u8]) -> Vec<i16> {
    let mut mono = Vec::with_capacity(data.len() / 8 + 8);
    let (mut pl, mut pr, mut cross) = (0f32, 0f32, 0f32);
    let mut lr = vec![];
    for v in data.chunks_exact(8) {
        let a = f32::from_le_bytes(v[..4].try_into().unwrap());
        let b = f32::from_le_bytes(v[4..].try_into().unwrap());
        pl += a * a;
        pr += b * b;
        cross += a * b;
        lr.push((a, b))
    }
    let cancel = cross < -0.65 * (pl * pr).sqrt();
    mono.extend([0f32; 4]);
    mono.extend(lr.into_iter().map(|(a, b)| {
        if cancel {
            if pl >= pr { a } else { b }
        } else {
            (a + b) * 0.5
        }
    }));
    mono.extend([0f32; 5]);
    mono.windows(9)
        .step_by(3)
        .map(|x| {
            let s = -0.008 * (x[0] + x[8])
                + 0.074 * (x[2] + x[6])
                + 0.25 * (x[3] + x[5])
                + 0.368 * x[4];
            (s * 32767.).round().clamp(-32768., 32767.) as i16
        })
        .collect()
}
fn levels(pcm: &[i16]) -> Vec<f32> {
    pcm.chunks(320)
        .map(|s| {
            let mut last = 0f32;
            let mut hp = 0f32;
            let mut energy = 0f32;
            for &x in s {
                let a = x as f32 / 32768.;
                hp = 0.968 * hp + a - last;
                last = a;
                energy += hp * hp
            }
            (energy / s.len().max(1) as f32).sqrt()
        })
        .collect()
}
/// Relative floor is local to the surrounding 8 seconds, so changes of
/// recording gain don't silence quieter talkers. Conservative on music.
fn intervals(levels: &[f32], quiet: bool) -> Vec<(usize, usize)> {
    let n = levels.len();
    let mut mask = vec![false; n];
    for start in (0..n).step_by(100) {
        let mut v = levels[start.saturating_sub(150)..n.min(start + 250)].to_vec();
        v.sort_by(f32::total_cmp);
        let (floor, top) = (v[v.len() / 8], v[v.len() * 94 / 100]);
        let th = if quiet {
            0.00018
        } else {
            (floor * 2.6).min(top * 0.54).max(top * 0.029).max(0.0012)
        };
        for j in start..n.min(start + 100) {
            mask[j] = levels[j] > th
        }
    }
    let mut ranges = vec![];
    let (mut a, mut z, mut voiced) = (n, 0, 0);
    for i in 0..=n {
        if i < n && mask[i] {
            a = a.min(i);
            z = i;
            voiced += 1
        }
        if a < n && (i == n || i > z + 18) {
            if voiced >= 4 {
                let lo = a.saturating_sub(8);
                let hi = (z + 12).min(n);
                let seg = &levels[lo..hi];
                let mean = seg.iter().sum::<f32>() / seg.len() as f32;
                let dev = seg.iter().map(|x| (x - mean).abs()).sum::<f32>() / seg.len() as f32;
                if quiet || dev > mean * 0.043 {
                    ranges.push((lo, hi))
                }
            }
            a = n;
            voiced = 0
        }
    }
    let mut groups = Vec::<(usize, usize)>::new();
    for (l, h) in ranges {
        if let Some(prev) = groups.last_mut()
            && l <= prev.1 + 47
        {
            prev.1 = h
        } else {
            groups.push((l, h))
        }
    }
    let mut out = vec![];
    for (mut l, h) in groups {
        while h > l + 1350 {
            let mut best = (f32::MAX, 0);
            for at in l + 915..l + 1290 {
                let mut v = levels[at - 4..at + 4].iter().sum::<f32>();
                v *= 1. + (l + 1290 - at) as f32 / 500.;
                if v < best.0 {
                    best = (v, at)
                }
            }
            let overlap = if best.0 < 0.012 { 10 } else { 32 };
            out.push((l, best.1 + overlap));
            l = best.1 - overlap;
        }
        if h > l {
            out.push((l, h))
        }
    }
    out
}
pub fn prepare(
    p: &Project,
    mut r: Request,
    progress: impl Fn(f64, &str) -> Result<()>,
) -> Result<Prepared> {
    let stamp = r.stamp(p)?;
    let q = r.source(p)?;
    let rate = q.rate();
    let floor = rate.ticks(r.start, 1000);
    // Keep a 20 ms series, never project-length PCM. Carry partial cells
    // across decodes so VAD and cuts have no artificial block boundaries.
    let mut energy = Vec::new();
    let mut fingerprints = Vec::new();
    let mut tail = Vec::new();
    let mut hot = std::collections::VecDeque::new();
    let mut blocks = Vec::<Block>::new();
    let mut reused_blocks = 0;
    let mut t = r.start;
    let mut total = 0usize;
    while t < r.end {
        progress(
            (t - r.start) as f64 / (r.end - r.start) as f64,
            &format!(
                "本机分析波形 · {:.0} / {:.0} 秒",
                rate.sec(t - r.start),
                rate.sec(r.end - r.start)
            ),
        )?;
        let end = (t + rate.frames(32).max(1)).min(r.end);
        let next = ((rate.samples(end) - rate.samples(r.start)) / 3) as usize;
        let b = Block {
            from: t,
            until: end,
            offset: total,
            count: next - total,
        };
        let key = b.analysis_key(&q, end == r.end)?;
        let carry = total % 320;
        let n = (if end == r.end {
            next.div_ceil(320)
        } else {
            next / 320
        }) - total / 320;
        if let Some(bytes) = crate::memo::get(&key).filter(|v| v.len() == 12 * n) {
            for cell in bytes.chunks_exact(12) {
                energy.push(f32::from_le_bytes(cell[..4].try_into().unwrap()));
                fingerprints.push(u64::from_le_bytes(cell[4..].try_into().unwrap()));
            }
            tail.clear();
            reused_blocks += 1;
        } else {
            if carry > 0 && tail.is_empty() {
                // A changed edit after a warm prefix needs at most one
                // neighbouring decode, not a replay of the entire prefix.
                let prev = blocks.last().context("缺少相邻声音片段")?.read(&q)?;
                tail.extend_from_slice(&prev[prev.len() - carry..]);
            }
            let audio = b.read(&q)?;
            tail.extend_from_slice(&audio);
            let len = tail.len().min(n * 320);
            let offset = energy.len();
            energy.extend(levels(&tail[..len]));
            fingerprints.extend(prints(&tail[..len]));
            tail.drain(..len);
            let mut bytes = Vec::with_capacity(12 * n);
            for (db, hash) in energy[offset..].iter().zip(&fingerprints[offset..]) {
                bytes.extend(db.to_le_bytes());
                bytes.extend(hash.to_le_bytes());
            }
            crate::memo::put(&key, &bytes);
            hot.push_back((blocks.len(), audio));
            if hot.len() > 2 {
                hot.pop_front();
            }
        }
        blocks.push(b);
        t = end;
        total = next;
        std::thread::yield_now();
    }
    ensure!(stamp == r.stamp(p)?, "音源已更改，请重新分析");
    let source_stamp = stamp;
    if r.seek_pause && energy.len() >= 600 {
        let from = energy.len() - 400;
        if let Some((i, _)) = energy[from..]
            .windows(11)
            .enumerate()
            .map(|(i, w)| {
                (
                    i,
                    w.iter().copied().fold(0f32, f32::max) + 0.000002 * (400 - i) as f32,
                )
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
        {
            r.end = (r.start + rate.frame(((from + i + 5) * 320) as i64, 16000)).min(r.end);
            total = ((rate.samples(r.end) - rate.samples(r.start)) / 3) as usize;
            // A trimmed approval stops on a whole analysis cell.
            total = total / 320 * 320;
            energy.truncate(total / 320);
        }
    }
    let waveform = energy
        .chunks(energy.len().div_ceil(680).max(1))
        .map(|v| {
            let top = v.iter().copied().fold(0f32, f32::max);
            (top.sqrt() * 370.).min(255.) as u8
        })
        .collect();
    let mut packets = vec![];
    for (l, h) in intervals(&energy, r.include_quiet) {
        let from = floor + 20 * l as i64;
        let count = (h * 320).min(total) - l * 320;
        let until = from + (count as i64 + 8) / 16;
        packets.push(Packet {
            from,
            until,
            offset: l * 320,
            count,
            signal: Arc::default(),
            level: energy[l..h].to_vec(),
            key: crate::review::object_hash(&&fingerprints[l..h])?,
        })
    }
    ensure!(
        !packets.is_empty(),
        "未检测到足够的语音变化，可开启「包括弱音」或换一条音轨"
    );
    let stamp = if r.seek_pause { r.stamp(p)? } else { stamp };
    Ok(Prepared {
        source_stamp,
        request: r,
        stamp,
        ticket: uid(),
        floor,
        waveform,
        packets,
        mix: q,
        blocks,
        reused_blocks,
        hot: std::sync::Mutex::new(hot),
    })
}
pub fn wav(p: &Packet) -> Vec<u8> {
    let n = p.signal.len() as u32 * 2;
    let mut file = b"RIFF".to_vec();
    file.extend((36 + n).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes());
    file.extend([1, 0, 1, 0]);
    file.extend(16000u32.to_le_bytes());
    file.extend(32000u32.to_le_bytes());
    file.extend([2, 0, 16, 0]);
    file.extend(b"data");
    file.extend(n.to_le_bytes());
    for x in p.signal.iter() {
        file.extend(x.to_le_bytes())
    }
    file
}
/// Distribute approximate words over voiced energy mass rather than wall
/// time. Snap to a nearby trough, retaining separate evidence labels.
fn locate(p: &Packet, a: i64, b: i64, s: &str, kind: Timing) -> Vec<Word> {
    let pieces = tokens(s);
    let mut words = estimate(&pieces, a, b, kind);
    if words.len() < 2 || b - a < words.len() as i64 * 36 {
        return words;
    }
    let l = ((a - p.from) / 20).max(0) as usize;
    let h = (((b - p.from + 19) / 20) as usize).min(p.level.len());
    if h <= l + 2 {
        return words;
    }
    let levels = &p.level[l..h];
    let peak = levels.iter().copied().fold(0f32, f32::max);
    let mut acc = vec![0f32];
    for x in levels {
        let u = (x / peak.max(0.00001)).sqrt();
        acc.push(acc.last().unwrap() + if u < 0.16 { 0.014 } else { u.min(0.68) + 0.06 })
    }
    for i in 1..words.len() {
        let target = acc.last().unwrap() * (words[i].start - a) as f32 / (b - a) as f32;
        let j = acc.partition_point(|x| *x < target);
        let best = (j.saturating_sub(4)..levels.len().min(j + 5))
            .min_by(|&k, &m| {
                let loss = |n: usize| (acc[n] - target).abs() * 0.30 + levels[n] / peak.max(0.0001);
                loss(k).total_cmp(&loss(m))
            })
            .unwrap_or(j);
        let t = (p.from + 20 * (l + best) as i64)
            .clamp(words[i - 1].start + 22, b - 22 * (words.len() - i) as i64);
        words[i - 1].end = t;
        words[i].start = t;
    }
    words
}
fn span(p: &Packet, v: &Value) -> Option<(i64, i64)> {
    let get = |field: &str| {
        v[field]
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 0. && *n < 60.)
            .map(|x| p.from + (x * 1000.).round() as i64)
    };
    let (a, b) = (get("start")?, get("end")?.min(p.until));
    (b > a).then_some((a, b))
}
pub fn align(p: &Packet, v: &Value) -> Result<Vec<Word>> {
    ensure!(
        v["error"].is_null()
            && (v["text"].is_string() || v["segments"].is_array() || v["words"].is_array()),
        "服务未返回转写文字，请确认转写接口和模型"
    );
    let mut base = vec![];
    let mut ignored = vec![];
    for seg in v["segments"].as_array().into_iter().flatten() {
        let Some((a, b)) = span(p, seg) else { continue };
        if seg["no_speech_prob"].as_f64().is_some_and(|n| n > 0.72)
            && seg["avg_logprob"].as_f64().unwrap_or(-2.) < -0.72
        {
            ignored.push((a, b));
            continue;
        }
        let mut part = locate(p, a, b, seg["text"].as_str().unwrap_or(""), Timing::Segment);
        if let Some(s) = seg["speaker"].as_str() {
            for w in &mut part {
                w.speaker = s.chars().take(64).collect()
            }
        }
        if let Some(x) = seg["avg_logprob"].as_f64() {
            for w in &mut part {
                w.probability = Some(x.exp().min(1.) as f32)
            }
        }
        base.extend(part)
    }
    if base.is_empty() && ignored.is_empty() {
        let t = v["text"].as_str().unwrap_or("");
        let top = p.level.iter().copied().fold(0f32, f32::max);
        let first = p.level.iter().position(|s| *s > top * 0.064).unwrap_or(0);
        let last = p
            .level
            .iter()
            .rposition(|s| *s > top * 0.064)
            .unwrap_or(p.level.len() - 1);
        base = locate(
            p,
            p.from + 20 * first as i64,
            p.until.min(p.from + 20 * (last + 1) as i64),
            t,
            Timing::Estimated,
        );
    }
    let mut stamps = vec![];
    for item in v["words"].as_array().into_iter().flatten() {
        let Some((a, b)) = span(p, item) else {
            continue;
        };
        if ignored.iter().any(|&(l, h)| a < h && b > l) {
            continue;
        }
        let Some(w) = item["word"].as_str().or(item["text"].as_str()) else {
            continue;
        };
        let mut w = Word::new(w.to_owned(), a, b, Timing::Word);
        if let Some(s) = item["speaker"].as_str() {
            w.speaker = s.chars().take(64).collect()
        }
        w.probability = item["probability"].as_f64().map(|x| x as f32);
        stamps.push(w)
    }
    // Match character spans to the punctuated transcript, including CJK
    // tokens where the API gives a single word boundary across several glyphs.
    if base.is_empty() {
        base = stamps
    } else if !stamps.is_empty() {
        let mut i = 0;
        let mut high = 0;
        for word in stamps {
            let key = normalized(&word.text);
            if key.is_empty() {
                continue;
            }
            let Some((l, h)) = (i..base.len().min(i + 6)).find_map(|l| {
                let mut s = String::new();
                for h in l..base.len().min(l + 24) {
                    s.push_str(&normalized(&base[h].text));
                    if s == key {
                        return Some((l, h + 1));
                    }
                    if !key.starts_with(&s) {
                        break;
                    }
                }
                None
            }) else {
                continue;
            };
            let mut text = join(&base[l..h]);
            if base[h - 1].text.ends_with(char::is_whitespace) {
                text.push(' ')
            }
            let speaker = if word.speaker.is_empty() {
                base[l].speaker.clone()
            } else {
                word.speaker.clone()
            };
            base[l] = Word {
                text,
                speaker,
                ..word
            };
            base.drain(l + 1..h);
            i = l + 1;
            high = i
        }
        if high > 0 {
            retime_gaps(p, &mut base)
        }
    }
    base.retain(|w| !w.text.trim().is_empty());
    Ok(base)
}
fn retime_gaps(p: &Packet, base: &mut [Word]) {
    let mut start = p.from;
    let mut i = 0;
    while i < base.len() {
        if base[i].timing == Timing::Word {
            base[i].start = base[i].start.max(start).min(p.until - 1);
            base[i].end = base[i].end.max(base[i].start + 1);
            start = base[i].end;
            i += 1;
            continue;
        }
        let l = i;
        while i < base.len() && base[i].timing != Timing::Word {
            i += 1
        }
        let end = base.get(i).map_or(p.until, |w| w.start);
        if base[l].start < start || base[i - 1].end > end {
            let parts = base[l..i]
                .iter()
                .map(|w| w.text.clone())
                .collect::<Vec<_>>();
            let new = estimate(&parts, start, end, Timing::Estimated);
            for (w, new) in base[l..i].iter_mut().zip(new) {
                *w = new
            }
        }
        start = base[i - 1].end
    }
}

/// Find a common token in the intersection closest to the middle of both
/// observations. Never collapse repeats outside their shared audio.
// Search a short *phrase* at both ends. The recognizer can return one
// timed word on the left and several on the right. Never match 1.05 to 105.
fn phrase(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().flat_map(char::to_lowercase).peekable();
    while let Some(c) = it.next() {
        if c.is_alphanumeric()
            || (".:/-".contains(c)
                && out.ends_with(|v: char| v.is_ascii_digit())
                && it.peek().is_some_and(char::is_ascii_digit))
        {
            out.push(c)
        }
    }
    out
}
pub fn append(left: &mut Vec<Word>, mut right: Vec<Word>, overlap: (i64, i64)) -> Option<i64> {
    let (l, h) = overlap;
    let mut issue = None;
    if !left.is_empty() && !right.is_empty() && l < h {
        let center = (l + h) / 2;
        let mut best = None;
        let start = left
            .partition_point(|w| w.end < l - 170)
            .max(left.len().saturating_sub(48));
        let end = right.partition_point(|w| w.start < h + 170).min(48);
        let suffix = |v: &[Word], i: usize, n: usize| phrase(&join(&v[i.saturating_sub(n)..i]));
        let mut matches = std::collections::HashMap::<String, Vec<(usize, i64)>>::new();
        for b in 1..=end {
            for n in 1..=b.min(7) {
                let s = suffix(&right, b, n);
                if !s.is_empty() {
                    matches.entry(s).or_default().push((b, right[b - n].start));
                }
            }
        }
        for a in start + 1..=left.len() {
            for n in 1..=(a - start).min(7) {
                let key = suffix(left, a, n);
                let Some(options) = matches.get(&key) else {
                    continue;
                };
                for &(b, rs) in options {
                    let la = &left[a - 1];
                    let rb = &right[b - 1];
                    if !la.speaker.is_empty() && !rb.speaker.is_empty() && la.speaker != rb.speaker
                    {
                        continue;
                    }
                    let err = (left[a - n].start - rs).abs() + (la.end - rb.end).abs();
                    if err > 960 || (key.chars().count() == 1 && err > 520) {
                        continue;
                    }
                    let support = key.chars().count().min(7) as i64;
                    let loss = ((la.end + rb.end) / 2 - center).abs() + err - 155 * support;
                    if best.is_none_or(|(v, _, _)| loss < v) {
                        best = Some((loss, a, b))
                    }
                }
            }
        }
        if let Some((_, a, b)) = best {
            left.truncate(a);
            let last = &mut left[a - 1];
            let other = &right[b - 1];
            // A word at the end of a request often loses trailing punctuation.
            if last.text.trim_end().ends_with(char::is_alphanumeric) {
                let punct = other.text.trim_end();
                let extra = &punct[punct
                    .trim_end_matches(|c: char| "，。！？,.!?、…;；".contains(c))
                    .len()..];
                if !extra.is_empty() {
                    last.text = format!("{}{extra}", last.text.trim_end());
                }
            }
            right.drain(..b);
        } else if left.last()?.end > right.first()?.start {
            issue = Some(center);
            // Conflicting wording: splice at a real gap, never slice a token.
            // Prefer the interior of one recognition over two cut word halves.
            let mut seam = (i64::MAX, left.len(), 0);
            for a in start..=left.len() {
                let x = if a == 0 { l } else { left[a - 1].end };
                for b in 0..=end {
                    let y = right.get(b).map_or(h, |w| w.start);
                    let cost = (x - center).abs()
                        + (y - center).abs()
                        + (x - y).max(0) * 6
                        + (x - y).abs() / 2;
                    if cost < seam.0 {
                        seam = (cost, a, b)
                    }
                }
            }
            left.truncate(seam.1);
            right.drain(..seam.2);
        }
    }
    if let (Some(last), Some(next)) = (left.last_mut(), right.first_mut()) {
        if last.end > next.start {
            let mid = ((last.end + next.start) / 2).max(last.start + 1);
            last.end = mid;
            next.start = mid;
            next.end = next.end.max(mid + 1)
        }
        if last.text.ends_with(|v: char| v.is_ascii_alphabetic())
            && next.text.starts_with(|v: char| v.is_ascii_alphabetic())
        {
            last.text.push(' ')
        }
    }
    left.extend(right);
    issue
}
fn match_cue(c: &Clip, a: i64, b: i64, s: &str) -> bool {
    let intersect = c.end().min(b) - c.start.max(a);
    intersect > 0 && intersect * 3 >= c.len.min(b - a) && normalized(&c.text) == s
}

/// Imported dialogue may have different cue boundaries than the recognizer.
/// Match contiguous normalized words *inside that cue*, before segmentation.
/// Only unique matches can donate timings; authored words and text always win.
fn anchor_existing(p: &mut Project, r: &Request, words: &[Word]) -> (Vec<bool>, usize, usize) {
    let rate = p.rate();
    let mut taken = vec![false; words.len()];
    let mut assigned = 0;
    let mut matched = 0;
    let keys = words
        .iter()
        .map(|w| normalized(&w.text))
        .collect::<Vec<_>>();
    for c in p
        .clips
        .iter_mut()
        .filter(|c| c.kind == "caption" && c.start < r.end && c.end() > r.start)
    {
        let left = rate.ticks(c.start, 1000);
        let right = rate.ticks(c.end(), 1000);
        let goal = normalized(&c.text);
        if goal.is_empty() {
            continue;
        }
        let begin = words.partition_point(|w| w.end <= left);
        let end = words.partition_point(|w| w.start < right);
        let mut candidate = None;
        'outer: for i in begin..end {
            if taken[i] || keys[i].is_empty() || !goal.starts_with(&keys[i]) {
                continue;
            }
            let mut current = String::new();
            for j in i..end.min(i + 160) {
                if taken[j] {
                    break;
                }
                current.push_str(&keys[j]);
                if !goal.starts_with(&current) {
                    break;
                }
                if current == goal {
                    if candidate.is_some() {
                        candidate = None;
                        break 'outer;
                    }
                    candidate = Some(i..j + 1);
                    break;
                }
            }
        }
        let Some(span) = candidate else { continue };
        taken[span.clone()].fill(true);
        matched += 1;
        let data = &words[span];
        let existing = aligned(c, rate);
        if existing
            .iter()
            .any(|w| w.timing == Timing::Manual || w.mark)
        {
            continue;
        }
        let score = |line: &[Word]| {
            line.iter()
                .map(|w| match w.timing {
                    Timing::Word => 4,
                    Timing::Segment => 1,
                    _ => 0,
                })
                .sum::<usize>()
                * 100
                / line.len().max(1)
        };
        if score(data) <= score(&existing) {
            continue;
        }
        let mut incoming = data.to_vec();
        for w in &mut incoming {
            if w.start < left || w.end > right {
                w.timing = Timing::Estimated;
                w.start = w.start.clamp(left, right - 1);
                w.end = w.end.clamp(w.start + 1, right);
            }
        }
        attach(c, rate, incoming);
        assigned += 1
    }
    (taken, assigned, matched)
}
fn reflow_unmatched(words: &[Word], used: &[bool], width: f64) -> Vec<std::ops::Range<usize>> {
    let mut blocks = vec![];
    let mut i = 0;
    while i < words.len() {
        if used[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < words.len() && !used[i] {
            i += 1
        }
        for span in partition(&words[start..i], width) {
            blocks.push(span.start + start..span.end + start)
        }
    }
    blocks
}

pub fn install(p: &mut Project, r: &Request, words: &[Word], seams: &[i64]) -> Result<Value> {
    let rate = p.rate();
    let prototype = p.title("caption", "", 0, 1);
    let width = ml::width(&prototype);
    let (taken, anchored, mut duplicate) = anchor_existing(p, r, words);
    let mut blocks = reflow_unmatched(words, &taken, width);
    let stable = p.clips.len();
    let mut times = vec![];
    let mut ids = vec![];
    let mut linked = 0;
    let mut review = 0;
    let track = p.free_track(3, r.start, r.end);
    let mut top = vec![];
    for c in &p.clips {
        if c.start >= r.end || c.end() <= r.start {
            continue;
        }
        if c.catalog.is_some() {
            let rows = crate::text_index::query(p, &c.id, "", None)?;
            for v in rows["ops"].as_array().into_iter().flatten() {
                if v["rect"][1].as_f64().is_some_and(|y| y > 0.68) {
                    top.push((
                        v["start"].as_i64().unwrap_or(0),
                        v["end"].as_i64().unwrap_or(0),
                        normalized(v["original"].as_str().unwrap_or("")),
                    ))
                }
            }
        }
    }
    // Keep a small live set instead of comparing each new sentence to the
    // entire library of titles, subtitle tracks and on-screen text.
    top.sort_unstable_by_key(|row| row.0);
    let mut layers = (0..stable)
        .filter(|&i| ml::text_layer(&p.clips[i]))
        .collect::<Vec<_>>();
    layers.sort_unstable_by_key(|&i| p.clips[i].start);
    let (mut ix, mut ix_top) = (0, 0);
    let mut active = Vec::<usize>::new();
    let mut screen = Vec::new();
    let mut last = r.start;
    let floor = |ms: i64| {
        let t = rate.frame(ms, 1000);
        t - i64::from(rate.ticks(t, 1000) > ms)
    };
    for block in blocks.drain(..) {
        let a = floor(words[block.start].start)
            .clamp(r.start, r.end - 1)
            .max(last);
        let speech_end = words[block.end - 1].end;
        let b = rate
            .frame(speech_end + 130, 1000)
            .min(words.get(block.end).map_or(r.end, |v| floor(v.start)))
            .min(r.end)
            .max(a + 1);
        if b > r.end {
            break;
        }
        last = b;
        times.push((a, b, block))
    }
    for (a, b, range) in times {
        let span = &words[range];
        let text = join(span);
        let clean = normalized(&text);
        if clean.is_empty() {
            continue;
        }
        let mut c = p.title("caption", &text, a, b - a);
        c.track = track;
        while ix < layers.len() && p.clips[layers[ix]].start < b {
            active.push(layers[ix]);
            ix += 1
        }
        active.retain(|&i| p.clips[i].end() > a);
        while ix_top < top.len() && top[ix_top].0 < b {
            screen.push(&top[ix_top]);
            ix_top += 1
        }
        screen.retain(|r| r.1 > a);
        let found = active
            .iter()
            .map(|&i| &p.clips[i])
            .filter(|v| match_cue(v, a, b, &clean))
            .collect::<Vec<_>>();
        if found.iter().any(|c| c.kind == "caption") {
            duplicate += 1;
            continue;
        }
        let on_screen = found.iter().find(|c| c.kind == "patch");
        let same = on_screen.is_some() || screen.iter().any(|r| r.2 == clean);
        let busy = !screen.is_empty()
            || active.iter().map(|&i| &p.clips[i]).any(|v| {
                v.start < b
                    && v.end() > a
                    && ml::text_layer(v)
                    && !v.hidden
                    && (if v.kind == "patch" {
                        v.region(v.start)[1] > 0.65
                    } else {
                        v.y >= p.height as f64 * 0.70
                    })
            });
        if busy && !same {
            c.y = p.height as f64 * 0.14
        }
        c.param = format!("line_{}", c.id);
        let mut warnings = vec![];
        if seams
            .get(seams.partition_point(|&x| x < span[0].start - 160))
            .is_some_and(|&x| x <= span.last().unwrap().end + 160)
        {
            warnings.push("切片交界，核对语句与数字")
        }
        if span.iter().any(|w| w.probability.is_some_and(|x| x < 0.52)) {
            warnings.push("低置信词")
        }
        if units(&text) / rate.sec(b - a) > 9.4 {
            warnings.push("语速较快")
        }
        if active
            .iter()
            .map(|&i| &p.clips[i])
            .any(|v| v.kind == "caption" && !v.hidden && v.end() > a && v.start < b)
        {
            warnings.push("已有字幕，默认隐藏新句");
            c.hidden = true
        }
        let conflict = c.hidden;
        if same {
            linked += 1;
            c.hidden = true
        }
        let hidden = c.hidden;
        let info = script(&mut c);
        info.transcript = hidden;
        info.overlap = conflict;
        info.speaker = span
            .iter()
            .find(|w| !w.speaker.is_empty())
            .map_or_else(String::new, |w| w.speaker.clone());
        info.original = text;
        info.reason = warnings.join(" · ");
        if !warnings.is_empty() {
            review += 1
        }
        attach(&mut c, rate, span.to_vec());
        ids.push(p.push(c))
    }
    Ok(
        json!({"created":ids.len(),"anchored":anchored,"id":ids.first(),"linked":linked,"duplicates":duplicate,"review":review,
 "words":words.len(),"exact":words.iter().filter(|w|w.timing==Timing::Word).count()}),
    )
}
