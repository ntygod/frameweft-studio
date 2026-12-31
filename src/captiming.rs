//! Dialogue anchors are in milliseconds on the caption's local clock. A split,
//! trim or timeline move reuses the same mapping as animation keys.
use crate::{clock::Rate, model::*};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Timing {
    Word,
    Segment,
    Estimated,
    Manual,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    pub start: i64,
    pub end: i64,
    pub timing: Timing,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub speaker: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probability: Option<f32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mark: bool,
}
impl Word {
    pub fn new(text: String, start: i64, end: i64, timing: Timing) -> Self {
        Self {
            text,
            start,
            end: end.max(start + 1),
            timing,
            speaker: String::new(),
            mark: false,
            probability: None,
        }
    }
    pub fn shift(&mut self, ms: i64) {
        self.start += ms;
        self.end += ms
    }
}
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Script {
    pub original: String,
    pub speaker: String,
    pub words: Vec<Word>,
    pub cells: BTreeMap<String, crate::multilingual::Cell>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub takes: BTreeMap<String, crate::dub::Take>,
    pub version_only: bool,
    pub transcript: bool,
    pub overlap: bool,
    pub link: String,
    pub reason: String,
}
pub fn script(c: &mut Clip) -> &mut Script {
    let s = c.script.get_or_insert_with(|| {
        std::sync::Arc::new(Script {
            original: c.text.clone(),
            ..Default::default()
        })
    });
    std::sync::Arc::make_mut(s)
}
pub fn cjk(ch: char) -> bool {
    matches!(ch as u32,0x3040..=0x30ff|0x3400..=0x9fff|0xac00..=0xd7a3|0xf900..=0xfaff|0x20000..=0x323af)
}
fn is_mark(ch: char) -> bool {
    matches!(ch as u32,0x0300..=0x036f|0x1ab0..=0x1aff|0xfe00..=0xfe0f|0x0e31..=0x0e4e|0x093e..=0x094f)
}
pub fn normalized(s: &str) -> String {
    s.chars()
        .filter(|x| x.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
/// Tokens retain punctuation and whitespace; joining is lossless. Keep 12:05,
/// contractions, mixed identifiers, currency and format fields atomic.
pub fn tokens(s: &str) -> Vec<String> {
    let chars = s.chars().collect::<Vec<_>>();
    let mut list = Vec::<String>::new();
    let mut lead = String::new();
    let mut i = 0;
    while i < chars.len() {
        let x = chars[i];
        if x.is_whitespace()
            || is_mark(x)
            || "，。！？、；：.,!?:;…%％）》」』】)]’”.—°".contains(x)
        {
            if let Some(last) = list.last_mut() {
                last.push(x)
            } else {
                lead.push(x)
            }
            i += 1;
            continue;
        }
        if "（([“‘〈《「『￥$¥€£#".contains(x) {
            lead.push(x);
            i += 1;
            continue;
        }
        let mut a = std::mem::take(&mut lead);
        a.push(x);
        i += 1;
        if x == '{'
            && let Some(n) = chars[i..].iter().take(70).position(|c| *c == '}')
        {
            a.extend(chars[i..=i + n].iter());
            i += n + 1;
        } else if !cjk(x) && x.is_alphanumeric() {
            while i < chars.len() {
                let y = chars[i];
                if !((!cjk(y) && y.is_alphanumeric())
                    || is_mark(y)
                    || (i + 1 < chars.len()
                        && (("_-'’".contains(y)
                            && chars[i + 1].is_alphanumeric()
                            && !cjk(chars[i + 1]))
                            || (".,:/".contains(y)
                                && chars[i - 1].is_ascii_digit()
                                && chars[i + 1].is_ascii_digit()))))
                {
                    break;
                }
                a.push(y);
                i += 1;
            }
            if a.chars().last().is_some_and(|v| v.is_ascii_digit())
                && i < chars.len()
                && "元米点岁年月日时秒分克吨次台度倍个万亿".contains(chars[i])
            {
                a.push(chars[i]);
                i += 1
            }
        }
        list.push(a)
    }
    if !lead.is_empty() {
        if let Some(x) = list.last_mut() {
            x.push_str(&lead)
        } else {
            list.push(lead)
        }
    }
    list
}
pub fn units(text: &str) -> f64 {
    text.chars()
        .map(|c| {
            if is_mark(c) {
                0.
            } else if c.is_whitespace() {
                0.29
            } else if c.is_ascii() {
                if "iIljft.,:!|'".contains(c) {
                    0.3
                } else if "MW@".contains(c) {
                    0.88
                } else {
                    0.56
                }
            } else if cjk(c) || c as u32 >= 0x2e00 {
                1.
            } else {
                0.61
            }
        })
        .sum()
}
fn weight(text: &str) -> f64 {
    let n = text.chars().filter(|v| v.is_alphanumeric()).count() as f64;
    if text.chars().any(|v| v.is_ascii_digit()) {
        n.max(1.)
    } else if text.chars().any(cjk) {
        1.
    } else {
        (n * 0.38).clamp(0.8, 4.5)
    }
}
pub fn estimate(words: &[String], l: i64, r: i64, kind: Timing) -> Vec<Word> {
    let total = words.iter().map(|s| weight(s)).sum::<f64>().max(0.1);
    let mut sum = 0.;
    let mut from = l;
    words
        .iter()
        .map(|s| {
            sum += weight(s);
            let end = l + ((r - l) as f64 * sum / total).round() as i64;
            let w = Word::new(s.clone(), from, end, kind);
            from = end;
            w
        })
        .collect()
}
pub fn join(w: &[Word]) -> String {
    w.iter()
        .map(|x| x.text.as_str())
        .collect::<String>()
        .trim()
        .to_owned()
}
pub fn at_ms(rate: Rate, c: &Clip, n: i64) -> i64 {
    rate.ticks(c.timeline(0), 1000) + n
}
/// A provider can group multiple ideographs into a single timed word. Keep
/// those boundaries when the editor adds a line break or corrects its neighbour.
fn regroup(plain: Vec<String>, old: &[Word]) -> Vec<String> {
    if plain.len() > 2048 || old.len() > 2048 {
        return plain;
    }
    let words = old
        .iter()
        .filter(|w| w.text.chars().any(cjk))
        .map(|w| normalized(&w.text))
        .filter(|s| s.chars().count() > 1)
        .collect::<std::collections::HashSet<_>>();
    if words.is_empty() {
        return plain;
    }
    let mut out = vec![];
    let mut i = 0;
    while i < plain.len() {
        let mut end = i + 1;
        if plain[i].chars().any(cjk) {
            let mut s = normalized(&plain[i]);
            for j in i + 1..plain.len().min(i + 18) {
                s.push_str(&normalized(&plain[j]));
                if words.contains(&s) {
                    end = j + 1
                }
            }
        }
        out.push(plain[i..end].concat());
        i = end
    }
    out
}
// Trimming a cue changes its display window, not its stored word anchors.
// Repair only the crowded edges. Never present a clamped word as provider time.
fn fit_window(words: &mut [Word], left: i64, right: i64) {
    if words.is_empty()
        || (words[0].start >= left
            && words.last().unwrap().end <= right
            && words.iter().all(|w| w.end > w.start)
            && words.windows(2).all(|w| w[0].end <= w[1].start))
    {
        return;
    }
    let n = words.len() as i64;
    let step = ((right - left) / (2 * n)).min(45);
    let mut cursor = left;
    for (i, w) in words.iter_mut().enumerate() {
        let reserve = (n - i as i64 - 1) * step;
        let hi = right - reserve;
        let duration = (w.end - w.start).clamp(1, step.max(1));
        let a = w.start.clamp(cursor.min(hi - duration), hi - duration);
        let b = w.end.clamp(a + duration, hi);
        if (w.start, w.end) != (a, b) {
            w.timing = Timing::Estimated;
            w.probability = None;
            w.start = a;
            w.end = b;
        }
        cursor = b;
    }
}
/// Map corrections back to the longest unchanged word subsequence.
pub fn aligned(c: &Clip, r: Rate) -> Vec<Word> {
    let left = r.ticks(c.start, 1000);
    let right = r.ticks(c.end(), 1000);
    let tokens = tokens(&c.text);
    let Some(s) = c.script.as_ref().filter(|s| !s.words.is_empty()) else {
        return estimate(&tokens, left, right, Timing::Estimated);
    };
    let mut old = s.words.clone();
    let offset = at_ms(r, c, 0);
    for x in &mut old {
        x.shift(offset);
    }
    fit_window(&mut old, left, right);
    if join(&old) == c.text.trim() {
        return old;
    }
    let tokens = regroup(tokens, &old);
    let (m, n) = (old.len(), tokens.len());
    if m * n > 240000 {
        return estimate(&tokens, left, right, Timing::Estimated);
    }
    let a = old.iter().map(|w| normalized(&w.text)).collect::<Vec<_>>();
    let b = tokens.iter().map(|w| normalized(w)).collect::<Vec<_>>();
    let mut costs = vec![vec![0u16; n + 1]; m + 1];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            costs[i][j] = if a[i] == b[j] {
                costs[i + 1][j + 1] + 1
            } else {
                costs[i + 1][j].max(costs[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut start, mut k) = (0, 0, left, 0);
    let mut result = Vec::new();
    while i < m && j < n {
        if a[i] == b[j] {
            let mut word = old[i].clone();
            let until = word.start;
            result.extend(estimate(&tokens[k..j], start, until, Timing::Estimated));
            word.text = tokens[j].clone();
            start = word.end;
            result.push(word);
            i += 1;
            j += 1;
            k = j;
        } else if costs[i + 1][j] > costs[i][j + 1] {
            i += 1
        } else {
            j += 1
        }
    }
    result.extend(estimate(&tokens[k..], start, right, Timing::Estimated));
    // A new word inserted between back-to-back words needs positive time.
    if result.windows(2).any(|q| q[0].end > q[1].start)
        || result.last().is_some_and(|w| w.end > right)
    {
        let mut i = 0;
        while i < result.len() {
            if result[i].timing != Timing::Estimated {
                i += 1;
                continue;
            }
            let a = i.saturating_sub(1);
            while i < result.len() && result[i].timing == Timing::Estimated {
                i += 1
            }
            let b = (i + 1).min(result.len());
            let l = result[a].start;
            let h = if b == result.len() {
                right
            } else {
                result[b - 1].end
            };
            let sub = estimate(&tokens[a..b], l, h, Timing::Estimated);
            for (w, mut q) in result[a..b].iter_mut().zip(sub) {
                q.mark = w.mark;
                *w = q
            }
            i = b
        }
    }
    fit_window(&mut result, left, right);
    result
}
pub fn attach(c: &mut Clip, rate: Rate, mut words: Vec<Word>) {
    let base = at_ms(rate, c, 0);
    for w in &mut words {
        w.shift(-base)
    }
    script(c).words = words;
}
pub fn sentence(s: &str) -> bool {
    s.trim_end()
        .trim_end_matches(['”', '’', '」', '』', '"'])
        .ends_with(['.', '?', '!', '。', '？', '！', '…'])
}
fn clause(s: &str) -> bool {
    s.trim_end()
        .ends_with([',', '，', '；', ';', '、', '：', ':'])
}
fn break_cost(prev: &str, next: &str) -> f64 {
    let a = prev.trim();
    let b = next.trim();
    if sentence(a) {
        return -4.;
    }
    if clause(a) {
        return -2.;
    }
    if b.starts_with([
        '，', '。', '！', '？', '、', '）', '”', '的', '了', '吗', '吧', '着', '过', '们',
    ]) || a.ends_with([
        '“', '‘', '（', '很', '把', '在', '与', '是', '但', '第', '就', '不', '为', '从',
    ]) {
        return 4.;
    }
    if [
        "the", "a", "an", "to", "of", "in", "at", "on", "and", "is", "are", "my", "your",
    ]
    .contains(&a.to_ascii_lowercase().as_str())
    {
        return 2.;
    }
    if a.chars().last().is_some_and(|v| v.is_ascii_digit())
        && b.starts_with(|c: char| c.is_ascii_alphabetic())
    {
        return 5.;
    }
    if prev.ends_with(' ') {
        return 0.;
    }
    0.8
}
pub fn wrap(text: &str, width: f64) -> String {
    let s = text.replace('\n', " ");
    if units(&s) <= width {
        return s.trim().into();
    }
    let pieces = tokens(&s);
    if pieces.len() < 2 {
        return s;
    }
    let sum = units(&s);
    let (mut best, mut at, mut used) = (f64::MAX, 0, 0.);
    for j in 1..pieces.len() {
        used += units(&pieces[j - 1]);
        let cost = (used - sum * 0.5).abs() * 0.48
            + (used.max(sum - used) - width).max(0.) * 6.
            + break_cost(&pieces[j - 1], &pieces[j]);
        if cost < best {
            best = cost;
            at = j
        }
    }
    format!(
        "{}\n{}",
        pieces[..at].concat().trim(),
        pieces[at..].concat().trim()
    )
}
/// Dynamic programming over real pauses, punctuation, reading speed and line capacity.
pub fn partition(words: &[Word], width: f64) -> Vec<std::ops::Range<usize>> {
    let n = words.len();
    let mut best = vec![0.; n + 1];
    let mut cut = vec![0; n];
    for i in (0..n).rev() {
        let mut w = 0.;
        let mut internal = 0.;
        let mut score = f64::MAX;
        for j in i..n.min(i + 52) {
            w += units(&words[j].text);
            let duration = (words[j].end - words[i].start) as f64 / 1000.;
            if j > i {
                let gap = words[j].start - words[j - 1].end;
                if (!words[j].speaker.is_empty()
                    && !words[j - 1].speaker.is_empty()
                    && words[j].speaker != words[j - 1].speaker)
                    || gap > 850
                    || duration > 6.6
                    || w > width * 2. + 1.
                {
                    break;
                }
                internal += ((gap - 200).max(0) as f64 / 110.).min(6.)
                    + if sentence(&words[j - 1].text) { 3. } else { 0. };
            }
            let pause = if j + 1 == n {
                0.
            } else {
                break_cost(&words[j].text, &words[j + 1].text)
                    - ((words[j + 1].start - 80 - words[j].end).max(0) as f64 / 110.).min(4.)
            };
            let cost = best[j + 1]
                + internal
                + pause
                + 4.5
                + (duration - 3.1).abs() * 0.45
                + (0.94 - duration).max(0.) * 8.
                + (w / (duration + 0.24) - 8.8).max(0.) * 0.6
                + (w - width).max(0.) * 0.18
                + (w - width * 1.8).max(0.) * 1.4;
            if cost < score {
                score = cost;
                cut[i] = j + 1
            }
        }
        best[i] = score
    }
    let mut i = 0;
    let mut out = vec![];
    while i < n {
        out.push(i..cut[i]);
        i = cut[i]
    }
    out
}
