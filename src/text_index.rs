//! Appearance-indexed text tracks. The cadence bounds the cost of rediscovery,
//! but does not quantise an appearance, disappearance or rolling figure.
use crate::{
    homography::*,
    media::*,
    model::*,
    ocr::{self, Line},
    plane::{Quad, rect},
};
use anyhow::{Result, ensure};
use image::RgbaImage;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet, VecDeque};

struct Thumb {
    w: usize,
    h: usize,
    luma: Vec<u8>,
    edge: Vec<[i16; 2]>,
}
impl Thumb {
    fn new(img: &RgbaImage) -> Self {
        let (x, y) = img.dimensions();
        let k = (960. / x.max(y) as f64).min(1.);
        let (w, h) = (
            ((x as f64 * k).round() as usize).max(2),
            ((y as f64 * k).round() as usize).max(2),
        );
        let mut luma = Vec::with_capacity(w * h);
        let xs = (0..w)
            .map(|i| ((2 * i + 1) * x as usize / (2 * w)) * 4)
            .collect::<Vec<_>>();
        for j in 0..h {
            let r = &img.as_raw()[((2 * j + 1) * y as usize / (2 * h)) * x as usize * 4..];
            for &i in &xs {
                luma.push(
                    ((r[i] as u32 * 77 + r[i + 1] as u32 * 150 + r[i + 2] as u32 * 29) >> 8) as u8,
                )
            }
        }
        let mut edge = vec![[0; 2]; w * h];
        for i in w + 1..(w * h).saturating_sub(w + 1) {
            edge[i] = [
                luma[i + 1] as i16 - luma[i - 1] as i16,
                luma[i + w] as i16 - luma[i - w] as i16,
            ]
        }
        Self { w, h, luma, edge }
    }
    // A change in a single numeral can account for less than one percent
    // of a line. Check coincident high-frequency changes locally.
    fn changed_ink(&self, last: &Thumb, r: [f64; 4]) -> bool {
        let [x, y, w, h] = r;
        let l = (x * self.w as f64) as usize;
        let t = (y * self.h as f64) as usize;
        let b = (((y + h) * self.h as f64) as usize).min(self.h);
        let right = (((x + w) * self.w as f64) as usize).min(self.w);
        let mut n = 0;
        for j in t..b {
            for i in j * self.w + l..j * self.w + right {
                let [a, b] = self.edge[i];
                let [u, v] = last.edge[i];
                if (a - u).abs() + (b - v).abs() > 118 && self.luma[i].abs_diff(last.luma[i]) > 33 {
                    n += 1;
                    if n >= 5 {
                        return true;
                    }
                }
            }
        }
        false
    }
    fn changes(&self, last: &Thumb) -> (bool, bool, Option<[f32; 2]>) {
        let mut peak = [0., 0.];
        let (mut sad, mut pop, mut score) = (0usize, 0usize, 0usize);
        for y in (1..self.h - 1).step_by(20) {
            for x in (1..self.w - 1).step_by(32) {
                let mut n = 0;
                for j in y..(y + 20).min(self.h - 1) {
                    for i in j * self.w + x..j * self.w + (x + 32).min(self.w - 1) {
                        let [a, b] = self.edge[i];
                        let [u, v] = last.edge[i];
                        if a.abs() + b.abs() > 92 && u.abs() + v.abs() < 54 {
                            n += 1
                        }
                        sad += self.luma[i].abs_diff(last.luma[i]) as usize;
                    }
                }
                pop += usize::from(n > 25);
                if n > score {
                    score = n;
                    peak = [
                        (x + 16) as f32 / self.w as f32,
                        (y + 10) as f32 / self.h as f32,
                    ]
                }
            }
        }
        (
            sad > self.h * self.w * 26,
            score >= 58 || pop >= 2,
            (score >= 37 && pop <= 12).then_some(peak),
        )
    }
}
struct Mark {
    v: Vec<(i32, i32, i16, i16, u8)>,
    groups: [u16; 24],
}
impl Mark {
    fn new(img: &Thumb, z: &Line) -> Self {
        let q = sized(z.quad, img.w as f32, img.h as f32);
        let map = H::new(q);
        let [w, h] = size(q);
        let mut v = vec![];
        let mut groups = [0; 24];
        let nx = (w as i32).clamp(12, 380);
        let ny = (h as i32).clamp(5, 100);
        // At most one strong edge per grid cell. Preserve low-contrast text
        // without letting the longest glyph dominate a changed digit.
        let mut cells = vec![(0, 0, 0, 0i16, 0i16, 0u8); 24 * 14];
        for i in 0..nx {
            for j in 0..ny {
                let [x, y] = map.at(
                    (2 * i + 1) as f32 / nx as f32 - 1.,
                    (2 * j + 1) as f32 / ny as f32 - 1.,
                );
                let (x, y) = (x as i32, y as i32);
                if x < 1 || y < 1 || x + 1 >= img.w as i32 || y + 1 >= img.h as i32 {
                    continue;
                }
                let [a, b] = img.edge[y as usize * img.w + x as usize];
                let mag = a.abs() + b.abs();
                let group = i * 24 / nx;
                let k = (group + 24 * (j * 14 / ny)) as usize;
                if mag > 24 && mag > cells[k].0 {
                    cells[k] = (mag, x, y, a, b, group as u8)
                }
            }
        }
        let peak = cells.iter().map(|p| p.0).max().unwrap_or(0);
        for (m, x, y, a, b, g) in cells {
            if m > (peak / 5).max(18) {
                v.push((x, y, a, b, g));
                groups[g as usize] += 1
            }
        }
        Self { v, groups }
    }
    fn score(&self, im: &Thumb, dx: i32, dy: i32, coarse: bool) -> (f32, bool) {
        let mut sum = 0.;
        let mut bins = [0u16; 24];
        let step = if coarse { 3 } else { 1 };
        for &(x, y, a, b, g) in self.v.iter().step_by(step) {
            let (i, j) = (x + dx, y + dy);
            if i < 1 || j < 1 || i + 1 >= im.w as i32 || j + 1 >= im.h as i32 {
                continue;
            }
            let [u, v] = im.edge[j as usize * im.w + i as usize];
            let (a, b, u, v) = (a as f32, b as f32, u as f32, v as f32);
            let s = (2. * (a * u + b * v) / (a * a + b * b + u * u + v * v + 55.)).max(-0.15);
            sum += s;
            if s < 0.34 {
                bins[g as usize] += 1
            }
        }
        let changed = !coarse
            && (0..23).any(|k| {
                let b = bins[k] + bins[k + 1];
                b >= 6 && b * 5 >= (self.groups[k] + self.groups[k + 1]) * 3
            });
        (sum / self.v.len().div_ceil(step).max(1) as f32, changed)
    }
    fn locate(&self, img: &Thumb, [dx, dy]: [i32; 2]) -> (f32, [i32; 2], bool) {
        let (s, changed) = self.score(img, dx, dy, false);
        if s > 0.82 {
            return (s, [dx, dy], changed);
        }
        let mut best = (s, [dx, dy]);
        for j in -4..=4 {
            for i in -10..=10 {
                if i == 0 && j == 0 {
                    continue;
                }
                let v = self.score(img, dx + i, dy + j, true).0;
                if v > best.0 {
                    best = (v, [dx + i, dy + j])
                }
            }
        }
        let (a, b) = self.score(img, best.1[0], best.1[1], false);
        if a > s + 0.035 {
            (a, best.1, b)
        } else {
            (s, [dx, dy], changed)
        }
    }
}

struct Track {
    shot: usize,
    first: i64,
    last: i64,
    observed: Vec<(i64, Line)>,
    mark: Mark,
    tail: Quad,
    origin: Quad,
    offset: [i32; 2],
    velocity: [i32; 2],
    change: bool,
    agrees: f32,
    path: Vec<(i64, Quad)>,
}
fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}
// Search folds common full-width forms. Keep the exact reading and
// measured spaces for the style estimator and the editable label.
fn search_key(s: &str) -> String {
    let mut out = String::new();
    for ch in norm(s).chars() {
        match ch {
            '！'..='～' => out.push(char::from_u32(ch as u32 - 0xfee0).unwrap()),
            '℃' => out.push_str("°c"),
            '℉' => out.push_str("°f"),
            '￥' => out.push('¥'),
            c => out.push(c),
        }
    }
    out
}
fn digits(s: &str) -> String {
    s.chars().filter(|c| c.is_numeric()).collect()
}
// A single letter in a long row can be replaced without noticeably
// changing its global overlap or correlation. Require *both* an optical
// discontinuity and two independently confident readings of the changed
// character. Whitespace and punctuation-only jitter are voted as before.
fn revised(a: &Line, b: &Line) -> bool {
    let cells = |v: &Line| {
        v.text
            .chars()
            .zip(v.scores.iter().copied())
            .filter(|(c, _)| c.is_alphanumeric())
            .map(|(c, s)| (c.to_ascii_lowercase(), s))
            .collect::<Vec<_>>()
    };
    let (x, y) = (cells(a), cells(b));
    if x.is_empty() || x.len() != y.len() || a.confidence.min(b.confidence) < 0.89 {
        return false;
    }
    let mut edits = 0;
    for ((c, p), (d, q)) in x.into_iter().zip(y) {
        if c == d {
            continue;
        }
        if p.min(q) < 0.87 {
            return false;
        }
        edits += 1;
    }
    edits > 0 && edits <= 3
}
fn shifted(q: Quad, d: [i32; 2], img: &Thumb) -> Quad {
    q.map(|[x, y]| {
        [
            x + d[0] as f32 / img.w as f32,
            y + d[1] as f32 / img.h as f32,
        ]
    })
}
impl Track {
    fn new(shot: usize, t: i64, z: Line, img: &Thumb, ring: &VecDeque<Thumb>, start: i64) -> Self {
        let mark = Mark::new(img, &z);
        let mut path = vec![(t, z.quad)];
        let mut d = [0; 2];
        for (n, prev) in ring.iter().rev().enumerate() {
            let f = t - 1 - n as i64;
            if f < start {
                break;
            }
            let (s, k, ch) = mark.locate(prev, d);
            if s < 0.66 || ch && s < 0.965 {
                break;
            }
            path.push((f, shifted(z.quad, k, img)));
            d = k;
        }
        path.reverse();
        Self {
            shot,
            first: path[0].0,
            last: t,
            mark,
            tail: z.quad,
            origin: z.quad,
            offset: [0; 2],
            velocity: [0; 2],
            change: false,
            agrees: 1.,
            observed: vec![(t, z)],
            path,
        }
    }
    fn predict(&mut self, img: &Thumb, t: i64) {
        let guess = [
            self.offset[0] + self.velocity[0],
            self.offset[1] + self.velocity[1],
        ];
        let (s, v, changed) = self.mark.locate(img, guess);
        self.change = changed;
        self.agrees = s;
        self.tail = shifted(self.origin, v, img);
        if s > 0.51 {
            self.velocity = [v[0] - self.offset[0], v[1] - self.offset[1]];
            self.offset = v;
            self.last = t;
            self.path.push((t, self.tail));
        }
    }
    fn see(&mut self, t: i64, z: Line, img: &Thumb) {
        if self.agrees < 0.75 {
            self.tail = z.quad;
            self.mark = Mark::new(img, &z);
            self.origin = z.quad;
            self.offset = [0; 2];
            self.velocity = [0; 2];
        }
        if self.last < t {
            self.path.push((t, self.tail));
            self.last = t
        }
        if self.observed.len() >= 12 {
            let low = (1..self.observed.len())
                .min_by(|&a, &b| {
                    quality(&self.observed[a].1).total_cmp(&quality(&self.observed[b].1))
                })
                .unwrap();
            self.observed.remove(low);
        }
        self.observed.push((t, z));
    }
}
// Align CTC sequences (including gaps) to a weighted observed medoid. A
// confident rare reading can win over several uncertain views of a letter.
fn align(a: &[char], b: &[char]) -> (usize, Vec<(Option<usize>, Option<usize>)>) {
    let mut d = vec![vec![0; a.len() + 1]; b.len() + 1];
    for i in 0..=a.len() {
        d[0][i] = i
    }
    for j in 1..=b.len() {
        d[j][0] = j;
        for i in 1..=a.len() {
            d[j][i] = (d[j - 1][i - 1] + usize::from(a[i - 1] != b[j - 1]))
                .min(1 + d[j - 1][i].min(d[j][i - 1]));
        }
    }
    let (mut i, mut j) = (a.len(), b.len());
    let mut pairs = vec![];
    while i > 0 || j > 0 {
        if i > 0 && j > 0 && d[j][i] == d[j - 1][i - 1] + usize::from(a[i - 1] != b[j - 1]) {
            i -= 1;
            j -= 1;
            pairs.push((Some(i), Some(j)))
        } else if i > 0 && d[j][i] == 1 + d[j][i - 1] {
            i -= 1;
            pairs.push((Some(i), None))
        } else {
            j -= 1;
            pairs.push((None, Some(j)))
        }
    }
    pairs.reverse();
    (d[b.len()][a.len()], pairs)
}
fn quality(z: &Line) -> f32 {
    z.confidence.powi(3) * z.detection * (1. + 0.012 * z.sharpness.min(32.))
}
fn consensus(observed: &[(i64, Line)]) -> (usize, String, f32) {
    let chars: Vec<Vec<char>> = observed
        .iter()
        .map(|(_, z)| z.text.chars().collect())
        .collect();
    let mut best = (0, -1.);
    for (i, (_, v)) in observed.iter().enumerate() {
        let vote = observed
            .iter()
            .enumerate()
            .map(|(j, (_, w))| {
                let d = if chars[i] == chars[j] {
                    0
                } else {
                    align(&chars[i], &chars[j]).0
                };
                quality(w) / (1. + d as f32)
            })
            .sum::<f32>()
            + 0.7 * quality(v);
        if vote > best.1 {
            best = (i, vote)
        }
    }
    let base = &chars[best.0];
    let mut bins = vec![BTreeMap::<char, f32>::new(); base.len()];
    for (j, (_, v)) in observed.iter().enumerate() {
        for (a, b) in align(base, &chars[j]).1 {
            if let Some(i) = a {
                let c = b.map_or('\0', |k| chars[j][k]);
                let weight = b.map_or(v.confidence * 0.75, |k| v.scores[k]);
                *bins[i].entry(c).or_default() += quality(v) * weight.powi(2)
            }
        }
    }
    let mut text = String::new();
    let mut support = 0.;
    for votes in bins {
        let (&ch, &score) = votes.iter().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
        support += score / votes.values().sum::<f32>().max(1e-5);
        if ch != '\0' {
            text.push(ch)
        }
    }
    (best.0, text, support / base.len().max(1) as f32)
}

// A short physical inscription can cross the whole frame between OCR
// checks. Use a second, explicitly bounded local solve only where two
// readings suggest this. A string match never authorises a join: the
// same exemplar must survive the gap and land on the other observation.
fn verify(
    p: &Project,
    c: &Clip,
    rows: &mut Vec<Value>,
    start: i64,
    end: i64,
    cuts: &[i64],
    mut update: impl FnMut(f64) -> Result<()>,
) -> Result<usize> {
    let fps = p.rate().frames(1);
    let mut budget = (end - start).clamp(fps, 8 * fps);
    let limit = budget;
    let (sw, sh) = fit(p, p.asset(&c.asset)?);
    let k = (1600. / sw.max(sh) as f32).min(1.);
    let (w, h) = (
        (sw as f32 * k).round() as u32,
        (sh as f32 * k).round() as u32,
    );
    let mut media = Media::default();
    let mut removed = vec![false; rows.len()];
    let mut groups = BTreeMap::<(i64, String), Vec<usize>>::new();
    for (i, a) in rows.iter().enumerate() {
        let s = norm(a["original"].as_str().unwrap_or(""));
        let n = s.chars().count();
        if !(2..=10).contains(&n)
            || a["confidence"].as_f64().unwrap_or_default() < 0.87
            || a["rect"][2].as_f64().unwrap_or(1.) > 0.29
        {
            continue;
        }
        groups.entry((num(a, "shot", 1), s)).or_default().push(i);
    }
    let range = |v: &Value| (num(v, "start", 0), num(v, "end", 0));
    let bbox = |v: &Value| serde_json::from_value::<[f64; 4]>(v["rect"].clone()).unwrap();
    let mut joined = 0;
    for ((shot, _), mut group) in groups {
        // A fleeting close-up is often the only sharp sample of a distant
        // moving sign. Keep the *other*, longer observation as a geometric
        // seed whenever the group contains a disconnected reading.
        if group.len() < 2
            || budget <= 0
            || group
                .iter()
                .all(|&i| rows[i]["projected"] == true && num(&rows[i], "observations", 1) > 1)
        {
            continue;
        }
        group.sort_by_key(|&i| {
            std::cmp::Reverse((
                num(&rows[i], "observations", 1),
                num(&rows[i], "end", 0) - num(&rows[i], "start", 0),
            ))
        });
        for &i in &group {
            if removed[i] || budget <= 0 {
                continue;
            }
            let (a, b) = range(&rows[i]);
            let r = bbox(&rows[i]);
            let candidates = group
                .iter()
                .copied()
                .filter(|&j| {
                    if removed[j] || j == i {
                        return false;
                    }
                    let (u, v) = range(&rows[j]);
                    let gap = (u - b).max(a - v);
                    let s = bbox(&rows[j]);
                    gap >= 0
                        && gap < fps
                        && (0.38..2.64).contains(&(s[3] / r[3]))
                        && ocr::overlap(r, s) < 0.35
                        && (s[0] - r[0]).hypot(s[1] - r[1]) < 0.08 * (gap as f64 + 3.)
                })
                .collect::<Vec<_>>();
            if candidates.is_empty() {
                continue;
            }
            let t = num(&rows[i], "t", a);
            let low = if shot == 1 {
                start
            } else {
                cuts[shot as usize - 2]
            };
            let high = cuts.get(shot as usize - 1).copied().unwrap_or(end);
            let pin: Quad = serde_json::from_value(rows[i]["quad"].clone())?;
            let refim = media.get("verify", p.asset(&c.asset)?, c.local(t), p.rate(), w, h)?;
            let panel = crate::typography::ruled(&refim, pin);
            let q = panel.unwrap_or(pin);
            let margin = if panel.is_some() { 0.76 } else { 0.52 };
            let reference = pyramid(&refim);
            let mut hits = vec![crate::plane::Hit {
                focus_match: false,
                q,
                f: t,
                key: true,
                score: 1.,
                support: 0,
            }];
            for dir in [1, -1] {
                let mut tracker = Template::new(&reference, q, margin);
                let mut prev = rect(q);
                let mut delta = [0.; 2];
                for j in 1..=2 * fps.max(1) + fps / 2 {
                    let f = t + dir * j;
                    if f < low || f >= high || budget <= 0 {
                        break;
                    }
                    budget -= 1;
                    update(0.96 + 0.039 * (1. - budget as f64 / limit as f64))?;
                    let frame =
                        media.get("verify", p.asset(&c.asset)?, c.local(f), p.rate(), w, h)?;
                    let Some((q, score, support)) = tracker.track(&pyramid(&frame)) else {
                        break;
                    };
                    let r = rect(q);
                    let motion = [0, 1].map(|k| r[k] - prev[k] + 0.5 * (r[k + 2] - prev[k + 2]));
                    let accel = (motion[0] - delta[0]).hypot(motion[1] - delta[1]);
                    if score < 0.26
                        || r[2] < 0.67 * prev[2]
                        || r[3] < 0.67 * prev[3]
                        || r[2] > prev[2] * 1.34
                        || r[3] > prev[3] * 1.34
                        || j > 1 && accel > (if score > 0.6 { 0.92 } else { 0.36 }) * r[2].max(r[3])
                    {
                        break;
                    }
                    hits.push(crate::plane::Hit {
                        focus_match: false,
                        q,
                        f,
                        key: false,
                        score,
                        support,
                    });
                    prev = r;
                    delta = motion;
                }
            }
            hits.sort_by_key(|e| e.f);
            let (l, r) = (hits[0].f, hits.last().unwrap().f + 1);
            if l > a || r < b {
                continue;
            }
            let peers = candidates
                .into_iter()
                .filter(|&j| {
                    let (a, b) = range(&rows[j]);
                    let f = num(&rows[j], "t", a);
                    a >= l
                        && b <= r
                        && hits.iter().any(|e| {
                            e.f == f
                                && e.score >= 0.43
                                && ocr::overlap(rect(e.q), bbox(&rows[j])) > 0.54
                        })
                })
                .collect::<Vec<_>>();
            if peers.is_empty() {
                continue;
            }
            let mut evidence = rows[i]["evidence"].as_array().unwrap().clone();
            for j in peers {
                removed[j] = true;
                joined += 1;
                evidence.extend_from_slice(rows[j]["evidence"].as_array().unwrap());
            }
            evidence.sort_by_key(|v| num(v, "frame", 0));
            // Use the middle-distance template for trajectory, the sharpest
            // large observation for typography. Re-register its measured
            // keyline *once* in the old chart, never refit each output frame.
            let mut primary = t;
            if panel.is_some() {
                let mut ranked = Vec::new();
                for e in &evidence {
                    let f = num(e, "frame", t);
                    if !(l..r).contains(&f) {
                        continue;
                    }
                    let hit = &hits[(f - l) as usize];
                    if hit.score < 0.50 {
                        continue;
                    }
                    let [a, b] = size(sized(hit.q, w as f32, h as f32));
                    let merit = a * b * e["sharpness"].as_f64().unwrap_or(1.).max(1.) as f32;
                    ranked.push((merit, f, e));
                }
                ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
                for (_, f, e) in ranked.into_iter().take(3) {
                    if t == f {
                        break;
                    }
                    let cur =
                        media.get("verify", p.asset(&c.asset)?, c.local(f), p.rate(), w, h)?;
                    let pin = serde_json::from_value(e["quad"].clone())?;
                    if let Some(q) = crate::typography::ruled(&cur, pin) {
                        let rel = H::new(hits[(f - l) as usize].q)
                            .inverse()
                            .compose(H::new(q));
                        if rel
                            .quad()
                            .iter()
                            .zip(CORNERS)
                            .any(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]) > 0.52)
                        {
                            continue;
                        }
                        if !hits
                            .iter()
                            .all(|hit| crate::plane::valid(H::new(hit.q).compose(rel).quad()))
                        {
                            continue;
                        }
                        for hit in &mut hits {
                            hit.q = H::new(hit.q).compose(rel).quad();
                            hit.key = hit.f == f;
                        }
                        primary = f;
                        break;
                    }
                }
            }
            crate::plane::stabilize(&mut hits, l, r, w as f32, h as f32);
            let row = &mut rows[i];
            let q = hits[(primary - l) as usize].q;
            row["t"] = primary.into();
            row["start"] = l.into();
            row["end"] = r.into();
            row["quad"] = json!(q);
            row["rect"] = json!(rect(q));
            row["moving"] = true.into();
            row["projected"] = true.into();
            row["needsReview"] = true.into();
            row["observations"] = evidence.len().into();
            row["evidence"] = evidence.into();
            row["neighbors"] = json!([]);
            row["margin"] = json!(margin);
            if panel.is_some() {
                row["method"] = "panel".into();
            }
            row["path"] = json!(
                hits.iter()
                    .step_by(3)
                    .map(|h| (h.f, h.q))
                    .collect::<Vec<_>>()
            );
            row["verified"] = json!(hits);
        }
    }
    let mut k = 0;
    rows.retain(|_| {
        k += 1;
        !removed[k - 1]
    });
    rows.sort_by_key(|v| num(v, "start", 0));
    Ok(joined)
}

pub fn index(
    p: &Project,
    id: &str,
    start: i64,
    end: i64,
    step: i64,
    mut update: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let c = p.clip(id)?;
    ensure!(
        matches!(c.kind.as_str(), "video" | "image")
            && start >= c.start
            && start < end
            && end <= c.end(),
        "请选择片段内的分析范围"
    );
    ensure!(
        step >= 1 && step <= p.rate().frames(3),
        "分析间隔不超过 3 秒"
    );
    let asset = p.asset(&c.asset)?;
    let k = (2880. / asset.w.max(asset.h) as f64).min(1.);
    let (w, h) = (
        ((asset.w as f64 * k).round() as u32).max(2),
        ((asset.h as f64 * k).round() as u32).max(2),
    );
    let started = std::time::Instant::now();
    let mut timings = [std::time::Duration::ZERO; 5];
    let mut state = ocr::acquire()?;
    let reader = state.as_mut().unwrap();
    let (count, det) = (reader.read, reader.detected);
    let mut tracks: Vec<Track> = vec![];
    let mut active: Vec<usize> = vec![];
    let mut cuts = vec![];
    let mut ring = VecDeque::<Thumb>::new();
    let mut samples = 0;
    let mut last = start - step;
    let mut detail_at = start;
    let mut last_pass = start - step;
    timings[0] = started.elapsed();
    // Decode + prepare the next thumbnail concurrently with detection. At
    // most two extra full-frame buffers, cancelled by dropping the receiver.
    std::thread::scope(|scope| -> Result<()> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let fps = p.rate();
        scope.spawn(move || {
            let mut media = Media::linear();
            for t in start..end {
                let m = media.observation(c, asset, t, fps, w, h).map(|frame| {
                    let thumb = Thumb::new(&frame);
                    (frame, thumb)
                });
                let bad = m.is_err();
                if tx.send(m).is_err() || bad {
                    break;
                }
            }
        });
        for t in start..end {
            update(0.96 * (t - start) as f64 / (end - start) as f64)?;
            let tick = std::time::Instant::now();
            let (frame, img) = rx.recv().map_err(|_| anyhow::anyhow!("视频流提前结束"))??;
            timings[1] += tick.elapsed();
            let (cut, pop, peak) = ring
                .back()
                .map_or((false, true, None), |prev| img.changes(prev));
            let small = peak.filter(|_| w.max(h) >= 2300 && t - last_pass >= 2);
            if cut {
                cuts.push(t);
                ring.clear();
                for i in active.drain(..) {
                    tracks[i].mark.v = vec![];
                }
            }
            let mut refresh = small.is_some()
                || t - last >= step
                || cut
                || pop && t - last_pass >= step.clamp(1, 4);
            for &ix in &active {
                let tr: &mut Track = &mut tracks[ix];
                tr.predict(&img, t);
                let static_text = tr.offset == [0; 2] && tr.agrees > 0.81;
                let numeric = tr
                    .observed
                    .last()
                    .unwrap()
                    .1
                    .text
                    .chars()
                    .any(|v| v.is_numeric());
                tr.change = if static_text {
                    (numeric || tr.change)
                        && ring
                            .back()
                            .is_some_and(|last| img.changed_ink(last, rect(tr.tail)))
                } else {
                    tr.change
                };
                if tr.change
                    && (static_text
                        || tr.agrees > 0.81 && tr.velocity != [0; 2] && t - last_pass >= 2)
                    || tr.agrees < 0.51 && t - last_pass >= step.clamp(1, 3)
                {
                    refresh = true
                }
            }
            if refresh {
                // A refresh may detect many stationary lines but only changed ones
                // and a bounded selection of corroborating reads are sent to CTC.
                let detail = t >= detail_at || cut;
                if detail {
                    detail_at = t + step.max(6) * 3
                }
                let tick = std::time::Instant::now();
                let mut candidates = reader.boxes(&frame, [0, 0, w, h], detail)?;
                if let Some([x, y]) = small
                    && !detail
                {
                    // A short corner caption can be <8 px at whole-frame scale.
                    // Verify only the region of newly appearing edge activity.
                    let (a, b) = (w.min(980), h.min(550));
                    let u = ((x * w as f32) as u32).saturating_sub(a / 2).min(w - a);
                    let v = ((y * h as f32) as u32).saturating_sub(b / 2).min(h - b);
                    for z in reader.detect(&frame, [u, v, a, b])? {
                        if !candidates
                            .iter()
                            .any(|v| ocr::overlap(z.rect, v.rect) > 0.50)
                            && (z.rect[0] + z.rect[2] * 0.5 - x as f64).abs() < 0.11
                            && (z.rect[1] + z.rect[3] * 0.5 - y as f64).abs() < 0.07
                        {
                            candidates.push(z)
                        }
                    }
                }
                timings[2] += tick.elapsed();
                let periodic = t - last >= step;
                if periodic || cut {
                    last = t
                }
                last_pass = t;
                samples += 1;
                candidates.retain(|z| {
                    !active.iter().any(|&ix| {
                        let tr = &tracks[ix];
                        if tr.agrees < 0.72 || tr.change {
                            return false;
                        }
                        let tail = rect(tr.tail);
                        if ocr::overlap(z.rect, tail) < 0.68 {
                            return false;
                        }
                        let needs_vote = tr.observed.len() < 3
                            || tr.observed.len() < 7
                                && tr.observed.last().unwrap().1.confidence < 0.96;
                        !periodic || !needs_vote
                    })
                });
                if !candidates.is_empty() {
                    let tick = std::time::Instant::now();
                    reader.recognize(&frame, &mut candidates)?;
                    timings[3] += tick.elapsed();
                }
                let mut seen = HashSet::new();
                for z in candidates.into_iter().filter(ocr::useful) {
                    let mut best = None;
                    let mut score = 0.;
                    let mut conflict = None;
                    for &ix in &active {
                        if seen.contains(&ix) {
                            continue;
                        }
                        let tr = &tracks[ix];
                        let old = &tr.observed.last().unwrap().1;
                        let tail = rect(tr.tail);
                        let hit = ocr::overlap(tail, z.rect);
                        if hit < 0.29 {
                            continue;
                        }
                        let a = norm(&old.text);
                        let b = norm(&z.text);
                        let similar = a == b;
                        let width = z.rect[2] / tail[2];
                        if !similar && !(0.67..1.48).contains(&width) && tr.agrees > 0.5 {
                            continue;
                        }
                        let changed = digits(&a) != digits(&b)
                            && old.confidence > 0.79
                            && z.confidence > 0.79;
                        if !similar
                            && (tr.change
                                && (changed || tr.agrees > 0.67 && hit > 0.64 && revised(old, &z))
                                || tr.agrees < 0.5
                                || tr.change && tr.agrees < 0.72)
                        {
                            if hit > 0.6 {
                                conflict = Some(ix)
                            }
                            continue;
                        }
                        let merit = hit + if similar { 0.55 } else { 0. };
                        if merit > score {
                            best = Some(ix);
                            score = merit
                        }
                    }
                    if let Some(ix) = best {
                        seen.insert(ix);
                        tracks[ix].see(t, z, &img)
                    } else {
                        let mut lower = t - ring.len() as i64;
                        if let Some(ix) = conflict {
                            seen.insert(ix);
                            let prev = &mut tracks[ix];
                            prev.last = prev.last.min(t - 1);
                            prev.path.retain(|(f, _)| *f < t);
                            lower = t;
                        }
                        let ix = tracks.len();
                        let tr = Track::new(cuts.len(), t, z, &img, &ring, lower);
                        active.push(ix);
                        seen.insert(ix);
                        tracks.push(tr);
                    }
                }
                active.retain(|&i| {
                    let follow = tracks[i].last == t
                        || !seen.contains(&i)
                            && t - tracks[i].last < 3
                            && tracks[i].velocity != [0; 2];
                    if !follow {
                        tracks[i].mark.v = vec![];
                    }
                    follow
                })
            }
            ring.push_back(img);
            if ring.len() > step.min(16) as usize {
                ring.pop_front();
            }
        }
        Ok(())
    })?;
    let backend = if reader.gpu { "DirectML" } else { "CPU" };
    let (calls, boxes) = (reader.read - count, reader.detected - det);
    drop(state);
    let mut used: HashSet<_> = p.clips.iter().map(|v| v.param.clone()).collect();
    let mut index = 1;
    let mut ops = vec![];
    let mut tracks = stitch(tracks, p.rate().frames(1));
    tracks.sort_by_key(|tr| tr.first);
    for tr in tracks {
        let n = tr.observed.len();
        let (mut i, mut text, agreement) = consensus(&tr.observed);
        // Prefer large, legible views. One foreshortened read might have
        // excellent CTC probability but too few pixels for a style estimate.
        let q = |z: &Line| {
            let [a, b] = size(z.quad);
            quality(z)
                * (a * b).max(1e-6).powf(0.34)
                * (if z.text.contains(' ') { 1.08 } else { 1. })
        };
        for (j, (_, z)) in tr.observed.iter().enumerate() {
            if norm(&z.text) == norm(&text) && q(z) > q(&tr.observed[i].1) {
                i = j
            }
        }
        if !text.contains(' ')
            && let Some((_, z)) = tr.observed.iter().find(|(_, z)| {
                z.text.contains(' ') && norm(&z.text) == norm(&text) && z.confidence > 0.94
            })
        {
            text = z.text.clone()
        }
        let (t, z) = &tr.observed[i];
        let duration = tr.last + 1 - tr.first;
        if duration <= 0
            || (n == 1 && text.chars().count() <= 1 && step > 1)
            || (n == 1 && z.confidence < 0.89 && text.chars().count() <= 4)
            || text.is_empty()
            || n == 1 && (z.confidence < 0.76 || duration == 1 && z.confidence < 0.96)
        {
            continue;
        }
        let key = loop {
            let k = format!("screen_{index:03}");
            index += 1;
            if used.insert(k.clone()) {
                break k;
            }
        };
        let existing = p.clips.iter().any(|a| {
            a.parent == id
                && a.start <= tr.last
                && a.end() > tr.first
                && ocr::overlap(a.region(*t), z.rect) > 0.54
        });
        let mut path = vec![];
        let mut travel = 0f32;
        let mut tilt = 0f32;
        for (j, &(f, q)) in tr.path.iter().enumerate() {
            let [a, b, _, _] = sized(q, w as f32, h as f32);
            tilt = tilt.max((b[1] - a[1]).atan2(b[0] - a[0]).abs());
            travel = travel.max(
                ((q[0][0] - tr.path[0].1[0][0]) * w as f32)
                    .hypot((q[0][1] - tr.path[0].1[0][1]) * h as f32),
            );
            if j % 4 == 0 || f == tr.last || f == *t {
                path.push((f, q))
            }
        }
        let moving = travel > 4.;
        let projected = tilt > 0.044
            || tr.path.first().is_some_and(|(f, _)| *f > tr.first)
            || tr.path.last().is_some_and(|(f, _)| *f < tr.last);
        // Only offer neighbours inside the same shot and outside the
        // observed interval. The renderer must still register and test them.
        let mut nearby = vec![];
        if !moving && !projected && duration <= p.rate().frames(5) {
            let left = tr.shot.checked_sub(1).map_or(start, |i| cuts[i]);
            let right = cuts.get(tr.shot).copied().unwrap_or(end);
            for f in [tr.first - 1, tr.last + 1] {
                if f >= left && f < right {
                    nearby.push(f)
                }
            }
            nearby.sort_by_key(|f| (f - *t).abs());
        }
        let evidence=tr.observed.iter().map(|(f,l)|json!({"frame":f,"text":l.text,"quad":l.quad,"score":l.confidence,"sharpness":l.sharpness})).collect::<Vec<_>>();
        let uncertain = z.confidence < 0.91
            || agreement < 0.94
            || duration <= 2
            || text.chars().count() < 2
            || z.scores.iter().any(|&s| s < 0.6)
            || moving
            || projected;
        ops.push(json!({"op":"patch","id":id,"t":t,"start":tr.first,"end":tr.last+1,"rect":z.rect,
         "quad":z.quad,"text":text,"original":text,"param":key,"observations":n,"shot":tr.shot+1,"existing":existing,
         "neighbors":nearby,"confidence":z.confidence,"agreement":agreement,"scores":z.scores,"evidence":evidence,
         "needsReview":uncertain,"moving":moving,"projected":projected,"path":if moving{path}else{vec![]},
         "fitStyle":true,"repair":"detail"}));
    }
    let tick = std::time::Instant::now();
    let linked = verify(p, c, &mut ops, start, end, &cuts, &mut update)?;
    layout(&mut ops);
    timings[4] = tick.elapsed();
    if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
        eprintln!(
            "OCR total/init/decode_wait/detect/recognize/join(ms) {} {:?}",
            started.elapsed().as_millis(),
            timings.map(|v| v.as_millis())
        );
    }
    update(1.)?;
    Ok(
        json!({"base":p.revision,"clip":id,"start":start,"end":end,"ops":ops,"step":step,"samples":samples,"cuts":cuts,
 "linked":linked,"engine":"PP-OCRv6","backend":backend,"detections":boxes,"recognitions":calls}),
    )
}

// Only claim a non-centred anchor if nearby rows with different
// lengths give independent evidence of a shared left or right rule.
pub(crate) fn layout(rows: &mut [Value]) {
    let boxes = rows
        .iter()
        .map(|v| serde_json::from_value::<[f64; 4]>(v["rect"].clone()).unwrap())
        .collect::<Vec<_>>();
    for i in 0..rows.len() {
        let mut costs = [0.; 3];
        let [x, y, w, h] = boxes[i];
        for j in i.saturating_sub(28)..rows.len().min(i + 29) {
            if rows[i]["shot"] != rows[j]["shot"] || rows[j]["moving"] == true {
                continue;
            }
            let [a, b, u, v] = boxes[j];
            if (y + h * 0.5 - b - v * 0.5).abs() > h.max(v) * 2.45 || (w - u).abs() < 0.012 {
                continue;
            }
            let d = [0., 0.5, 1.].map(|k| (x - a + k * (w - u)).abs());
            for k in 0..3 {
                costs[k] += 1. / (1. + (d[k] / (0.002 + h.min(v) * 0.065)).powi(2));
            }
        }
        rows[i]["align"] = if rows[i]["moving"] == true {
            "center"
        } else if costs[0] > 0.61 + costs[1].max(costs[2]) {
            "left"
        } else if costs[2] > 0.61 + costs[1].max(costs[0]) {
            "right"
        } else {
            "center"
        }
        .into()
    }
}
// Partial sightings behind an occluder are useful for scheduling a plane
// solve, but not for typesetting. Never collapse simultaneous copies or
// silently interpolate the result across a missing interval.
fn stitch(mut rows: Vec<Track>, fps: i64) -> Vec<Track> {
    fn key(s: &str) -> String {
        norm(s).chars().filter(|c| c.is_alphanumeric()).collect()
    }
    fn near(a: &Track, b: &Track) -> bool {
        let mut best = (i64::MAX, 0.);
        let mut pos = 0;
        for (t, q) in &a.path {
            while pos + 1 < b.path.len()
                && (b.path[pos + 1].0 - t).abs() <= (b.path[pos].0 - t).abs()
            {
                pos += 1
            }
            let err = (b.path[pos].0 - t).abs();
            let hit = ocr::overlap(rect(*q), rect(b.path[pos].1));
            if err < best.0 || err == best.0 && hit > best.1 {
                best = (err, hit)
            }
            if err == 0 && hit > 0.56 {
                return true;
            }
        }
        if best.1 > 0.3 {
            return true;
        }
        let r = rect(a.path.last().unwrap().1);
        let s = rect(b.path[0].1);
        ocr::overlap(r, s) > 0.22
            || ((r[0] + r[2] * 0.5 - s[0] - s[2] * 0.5).abs() < r[2].max(s[2]) * 0.55
                && (r[1] + r[3] * 0.5 - s[1] - s[3] * 0.5).abs() < r[3].max(s[3]) * 0.65)
    }
    // Predict the part of a complete reading that would still be visible
    // behind a moving foreground. Require an in-shot, temporally enclosed
    // fragment with corroborating geometry, not just a substring.
    fn partial(a: &Track, b: &Track, s: &str, v: &str, fps: i64) -> bool {
        if a.first > b.first
            || a.last < b.last
            || b.observed.len() > 2
            || a.observed.len() < 3
            || v.chars().count() < 2
            || s.chars().count() <= v.chars().count()
        {
            return false;
        }
        // A partly covered edge character may decode as a spurious stroke.
        let v = if s.contains(v) {
            v
        } else if v.chars().count() >= 7 && digits(v).is_empty() {
            let head = &v[v.chars().next().unwrap().len_utf8()..];
            let tail = &v[..v.len() - v.chars().next_back().unwrap().len_utf8()];
            if s.ends_with(head) {
                head
            } else if s.starts_with(tail) {
                tail
            } else {
                return false;
            }
        } else {
            return false;
        };
        let length = s.chars().count() as f32;
        let x = (s[..s.find(v).unwrap()].chars().count() as f32 * 2. + v.chars().count() as f32)
            / length
            - 1.;
        let (t, z) = &b.observed[0];
        let [i, j, w, h] = z.rect;
        let err = |[u, v]: [f32; 2]| {
            ((i + 0.5 * w - u as f64) / w.max(0.026)).hypot((j + 0.5 * h - v as f64) / h.max(0.026))
        };
        let mut points = vec![];
        for (f, l) in &a.observed {
            if (f - t).abs() > fps || key(&l.text) != s {
                continue;
            }
            let p = H::new(l.quad).at(x, 0.);
            points.push((*f, p));
        }
        if points.len() < 2 {
            return false;
        }
        if points.iter().filter(|(_, p)| err(*p) < 1.32).count() >= 2 {
            return true;
        }
        points.sort_by_key(|(f, _)| (f - t).abs());
        let (f, p) = points[0];
        if (f - t).abs() > fps / 2 || err(p) > 1.75 {
            return false;
        }
        // Short extrapolation, never past a cut. This rejects a duplicate
        // word elsewhere on the screen, even with identical content.
        let Some(&(g, q)) = points[1..].iter().find(|(g, _)| (g - f).abs() >= 2) else {
            return false;
        };
        let k = (t - f) as f32 / (g - f) as f32;
        k.abs() <= 2.1 && err([p[0] + k * (q[0] - p[0]), p[1] + k * (q[1] - p[1])]) < 0.58
    }
    fn continuous(a: &Track, b: &Track, gap: i64, fps: i64) -> bool {
        if gap > fps / 3
            || a.observed.len() < 2
            || b.observed.len() < 2
            || a.path.len() < 4
            || b.path.len() < 4
        {
            return false;
        }
        let (a, b) = if a.first < b.first { (a, b) } else { (b, a) };
        let sample = |(f, q): &(i64, Quad)| {
            let [x, y, w, h] = rect(*q);
            (*f, [x + 0.5 * w, y + 0.5 * h], [w, h])
        };
        let n = a.path.len();
        let (f, p, u) = sample(&a.path[n - 1]);
        let (g, q, v) = sample(&b.path[0]);
        let (r, left, _) = sample(&a.path[n - 4]);
        let (s, right, _) = sample(&b.path[3]);
        if g - f != gap + 1 || f <= r || s <= g {
            return false;
        }
        let mut err = 0.;
        let mut motion = 0.;
        for i in 0..2 {
            if !(0.6..1.67).contains(&(u[i] / v[i])) {
                return false;
            }
            let step =
                ((p[i] - left[i]) / (f - r) as f64 + (right[i] - q[i]) / (s - g) as f64) * 0.5;
            let extent = (u[i] + v[i]) * 0.5;
            motion += ((right[i] - left[i]) / extent).powi(2);
            err += ((p[i] + step * (g - f) as f64 - q[i]) / extent).powi(2);
        }
        motion > 0.04 && err < 0.22
    }
    let mut info = rows
        .iter()
        .map(|r| {
            let (_, s, _) = consensus(&r.observed);
            let tilted = r
                .path
                .iter()
                .any(|(_, q)| (q[1][1] - q[0][1]).abs() > 0.064 * (q[1][0] - q[0][0]).abs());
            (key(&s), tilted)
        })
        .collect::<Vec<_>>();
    let mut order = (0..rows.len()).collect::<Vec<_>>();
    order.sort_by_key(|&i| std::cmp::Reverse((info[i].0.chars().count(), rows[i].observed.len())));
    let mut removed = vec![false; rows.len()];
    for &i in &order {
        if removed[i] || info[i].0.is_empty() {
            continue;
        }
        // A complete, redundantly read long row can exhibit one or more
        // independently detected words. Include fragments only in the same shot,
        // with compatible spatial support and an overlapping temporal envelope.
        for pass in 0..3 {
            let mut changed = false;
            for j in 0..rows.len() {
                if i == j || removed[j] || rows[j].shot != rows[i].shot || !(info[i].1 || info[j].1)
                {
                    continue;
                }
                let gap = (rows[i].first - rows[j].last).max(rows[j].first - rows[i].last) - 1;
                let (s, v) = (&info[i].0, &info[j].0);
                let same = s == v;
                let inside = !same && pass > 0 && partial(&rows[i], &rows[j], s, v, fps);
                if v.is_empty()
                    || s.len() < v.len()
                    || gap > if same { fps * 3 / 2 } else { fps / 2 }
                    || !inside && !near(&rows[i], &rows[j])
                {
                    continue;
                }
                if !same {
                    if pass == 0
                        || s.chars().count() < 4
                        || rows[i].observed.len() < 2
                        || !digits(s).is_empty() && !digits(v).is_empty()
                    {
                        continue;
                    }
                    let tail = if v.chars().count() > 4 {
                        align(
                            &s.chars().collect::<Vec<_>>(),
                            &v.chars().collect::<Vec<_>>(),
                        )
                        .0 <= 1
                    } else {
                        false
                    };
                    if tail && gap >= 0 && revised(&rows[i].observed[0].1, &rows[j].observed[0].1) {
                        continue;
                    }
                    if !inside && !s.contains(v) && !tail {
                        continue;
                    }
                    if gap > 0
                        && rows[j].last - rows[j].first > fps
                        && rows[i].last - rows[i].first < fps
                    {
                        continue;
                    }
                } else if gap > 3
                    && !continuous(&rows[i], &rows[j], gap, fps)
                    && !rows.iter().enumerate().any(|(k, r)| {
                        let f = rows[i].last.min(rows[j].last);
                        let b = rows[i].first.max(rows[j].first);
                        !info[k].0.is_empty()
                            && s.contains(&info[k].0)
                            && r.first < b
                            && r.last > f
                            && r.shot == rows[i].shot
                            && (near(&rows[i], r) || near(&rows[j], r))
                    })
                {
                    continue;
                }
                if same {
                    let read = std::mem::take(&mut rows[j].observed);
                    rows[i].observed.extend(read);
                    rows[i]
                        .observed
                        .sort_by(|a, b| quality(&b.1).total_cmp(&quality(&a.1)));
                    rows[i].observed.truncate(24);
                    rows[i].observed.sort_by_key(|e| e.0);
                    let more = std::mem::take(&mut rows[j].path);
                    rows[i].path.extend(more);
                    rows[i].path.sort_by_key(|v| v.0);
                    rows[i].path.dedup_by_key(|v| v.0);
                }
                info[i].1 |= info[j].1;
                rows[i].first = rows[i].first.min(rows[j].first);
                rows[i].last = rows[i].last.max(rows[j].last);
                removed[j] = true;
                changed = true;
            }
            if pass >= 1 && !changed {
                break;
            }
        }
    }
    rows.into_iter()
        .enumerate()
        .filter_map(|(i, t)| (!removed[i]).then_some(t))
        .collect()
}

// Indices belong to source time. A move or split changes the visible
// window and clip ID, not the readings. Replacing the underlying file does.
#[derive(Clone, serde::Serialize, serde::Deserialize, Debug)]
pub struct Catalog {
    asset: String,
    origin: i64,
    stamp: String,
    rate: String,
    rows: Value,
}
pub(crate) fn relocated(c: &mut Clip, a: &Asset) {
    if let Some(index) = c.catalog.as_mut() {
        std::sync::Arc::make_mut(index).stamp = stamp(a)
    }
}
fn stamp(a: &Asset) -> String {
    a.path
        .metadata()
        .map(|m| {
            format!(
                "{}:{:?}",
                m.len(),
                m.modified()
                    .ok()
                    .and_then(|s| s.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis())
            )
        })
        .unwrap_or_default()
}
pub fn attach(p: &mut Project, id: &str, value: &Value) -> Result<()> {
    let c = p.clip(id)?;
    ensure!(
        value["base"] == p.revision && value["clip"] == id && value["ops"].is_array(),
        "请重新分析当前片段"
    );
    let mut rows = value.clone();
    if let Some(items) = rows["ops"].as_array_mut() {
        for row in items {
            if let Some(obj) = row.as_object_mut() {
                obj.remove("targetId");
                obj.remove("overlapIds");
                obj.remove("currentText");
            }
        }
    }
    rows["analysisClock"] = json!(c.warp);
    let item = Catalog {
        asset: c.asset.clone(),
        stamp: stamp(p.asset(&c.asset)?),
        rate: format!("{:?}", p.rate()),
        origin: c.start - c.offset,
        rows,
    };
    p.clips.iter_mut().find(|c| c.id == id).unwrap().catalog = Some(std::sync::Arc::new(item));
    Ok(())
}
pub fn query(p: &Project, id: &str, query: &str, at: Option<i64>) -> Result<Value> {
    let c = p.clip(id)?;
    let cat = c
        .catalog
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("尚未保存文字索引，请先分析片段"))?;
    ensure!(
        cat.asset == c.asset
            && !cat.stamp.is_empty()
            && match cat.rows["sourceDigest"].as_str() {
                Some(sum) => crate::memo::visual(p, c, || Ok(()))? == sum,
                None => cat.stamp == stamp(p.asset(&c.asset)?),
            }
            && format!("{:?}", p.rate()) == cat.rate,
        "素材或帧率已变，请重新分析"
    );
    remap(p, c, cat.origin, cat.rows.clone(), query, at)
}
pub(crate) fn remap(
    p: &Project,
    c: &Clip,
    origin: i64,
    mut data: Value,
    query: &str,
    at: Option<i64>,
) -> Result<Value> {
    let id = c.id.as_str();
    let mut source = Clip::default();
    source.start = origin;
    source.warp = serde_json::from_value(data["analysisClock"].take())?;
    if let Some(w) = &source.warp {
        w.check()?
    }
    let mut origin = origin;
    if source.warp != c.warp {
        crate::evidence::project(&source, c, &mut data)?;
        origin = c.start - c.offset;
    }
    data["analysisClock"] = json!(c.warp);
    let tick = |v: &Value| v.as_i64().unwrap_or(0);
    let x = |v: &Value| tick(v) - origin + c.start - c.offset;
    let interval = |v: &Value| (x(&v["start"]).max(c.start), x(&v["end"]).min(c.end()));
    let (start, end) = interval(&data);
    ensure!(start < end, "索引在裁剪范围之外，请重新分析");
    data["base"] = json!(p.revision);
    data["clip"] = json!(id);
    data["start"] = json!(start);
    data["end"] = json!(end);
    if let Some(cuts) = data["cuts"].as_array_mut() {
        for t in cuts.iter_mut() {
            *t = x(t).into()
        }
        cuts.retain(|t| t.as_i64().is_some_and(|n| n > start && n < end));
        cuts.sort_by_key(tick);
        cuts.dedup();
    }
    let mut used: HashSet<_> = p.clips.iter().map(|c| c.param.clone()).collect();
    let mut i = 1;
    let q = search_key(query);
    // Apply one source-to-timeline map to both finished and pending
    // readings. A split must not leave a proof pointing at the old clip.
    let reading = data["reader"] == "sheets-1";
    let pending = if reading {
        data["sourceOrigin"] = (c.start - c.offset).into();
        let Value::Array(mut rest) = data["pendingRows"].take() else {
            anyhow::bail!("缺少待识读列表")
        };
        for x in &mut rest {
            x["pending"] = true.into()
        }
        rest
    } else {
        vec![]
    };
    let Some(ops) = data["ops"].as_array_mut() else {
        anyhow::bail!("索引损坏，请重新分析")
    };
    ops.extend(pending);
    // A title can remain on screen through a hold and a reversal. The
    // observations share one readId, the editable occurrences do not.
    let passes = c.passes();
    if passes.len() > 1 {
        let shift = origin - c.start + c.offset;
        let mut split = vec![];
        for row in ops.iter_mut() {
            let (a, b) = interval(row);
            if a >= b {
                continue;
            }
            let turns = passes.partition_point(|&(_, end, _)| end <= a);
            let mut legs = passes[turns..]
                .iter()
                .take_while(|&&(start, _, _)| start < b);
            let Some(&(_, first_end, _)) = legs.next() else {
                continue;
            };
            if first_end >= b {
                continue;
            }
            // Respect authored patches that deliberately span the turn.
            if p.clips.iter().any(|k| {
                k.parent == id
                    && k.kind == "patch"
                    && k.start == a
                    && k.end() == b
                    && row["original"] == k.original
                    && serde_json::from_value::<[f64; 4]>(row["rect"].clone())
                        .is_ok_and(|q| crate::ocr::overlap(k.region(k.handle(a)), q) > 0.54)
            }) {
                continue;
            }
            for &(start, end, _) in legs {
                let mut part = row.clone();
                part["start"] = (start + shift).into();
                part["end"] = (end.min(b) + shift).into();
                split.push(part);
            }
            row["end"] = (first_end + shift).into();
        }
        if !split.is_empty() {
            ops.append(&mut split);
            ops.sort_by_key(|row| tick(&row["start"]));
        }
    }
    let mut assigned = HashSet::<String>::new();
    ops.retain_mut(|row| {
        let (a, b) = interval(row);
        if a >= b {
            return false;
        }
        row["op"] = json!("patch");
        row["id"] = json!(id);
        row["start"] = a.into();
        row["end"] = b.into();
        let t = x(&row["t"]);
        for k in ["path", "anim"] {
            if let Some(list) = row.get_mut(k).and_then(Value::as_array_mut) {
                for v in list.iter_mut() {
                    v[0] = x(&v[0]).into()
                }
                list.retain(|v| v[0].as_i64().is_some_and(|n| n >= a && n < b));
                list.sort_by_key(|v| tick(&v[0]));
                list.dedup_by_key(|v| tick(&v[0]));
            }
        }
        if let Some(list) = row["verified"].as_array_mut() {
            for hit in list.iter_mut() {
                hit["f"] = x(&hit["f"]).into()
            }
            list.retain(|h| h["f"].as_i64().is_some_and(|n| n >= a && n < b));
            list.sort_by_key(|v| tick(&v["f"]));
            list.dedup_by_key(|v| tick(&v["f"]));
        }
        let mut amend = None;
        if let Some(list) = row["neighbors"].as_array_mut() {
            for f in list.iter_mut() {
                *f = x(f).into();
            }
            list.retain(|v| {
                v.as_i64()
                    .is_some_and(|f| c.active(f) && !(a..b).contains(&f))
            });
        }
        if let Some(list) = row["evidence"].as_array_mut() {
            for v in list.iter_mut() {
                v["frame"] = x(&v["frame"]).into()
            }
            list.retain(|v| v["frame"].as_i64().is_some_and(|n| n >= a && n < b));
            if !(a..b).contains(&t) {
                amend = list
                    .iter()
                    .max_by(|a, b| {
                        a["sharpness"]
                            .as_f64()
                            .partial_cmp(&b["sharpness"].as_f64())
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map(|v| (v["frame"].clone(), v["quad"].clone()))
            }
        }
        row["t"] = t.clamp(a, b - 1).into();
        if !(a..b).contains(&t) {
            row["needsReview"] = true.into();
            let anchor = row["verified"]
                .as_array()
                .and_then(|hits| {
                    hits.iter()
                        .max_by_key(|h| (h["score"].as_f64().unwrap_or(0.) * 1000.) as i64)
                })
                .map(|h| (h["f"].clone(), h["q"].clone()));
            if let Some((f, v)) = anchor.or(amend).or_else(|| {
                row["path"]
                    .as_array()?
                    .first()
                    .map(|p| (p[0].clone(), p[1].clone()))
            }) {
                row["t"] = f;
                row["quad"] = v.clone();
                if let Ok(q) = serde_json::from_value::<Quad>(v) {
                    row["rect"] = json!(rect(q))
                }
            }
        }
        if serde_json::from_value::<[f64; 4]>(row["rect"].clone()).is_err() {
            return false;
        }
        if row["pending"] != true {
            crate::reading::describe(p, row)
        }
        // A linked patch can be a later appearance of the same reading.
        // Its field is the one saved on the patch, not the source row's.
        let linked = row["targetId"]
            .as_str()
            .and_then(|id| p.clip(id).ok())
            .map(|c| c.param.as_str())
            .filter(|s| !s.is_empty() && assigned.insert(s.to_string()));
        if let Some(name) = linked {
            row["param"] = name.into();
        } else if !used.insert(row["param"].as_str().unwrap_or("").to_string()) {
            loop {
                let k = format!("screen_{i:03}");
                i += 1;
                if used.insert(k.clone()) {
                    row["param"] = k.into();
                    break;
                }
            }
        }
        // Allocate against the full clip before filtering. Otherwise the
        // second visit can alias the first when selected by playhead.
        at.is_none_or(|f| a <= f && f < b)
            && (q.is_empty() || search_key(row["original"].as_str().unwrap_or("")).contains(&q))
    });
    if reading {
        let mut rest = Vec::new();
        ops.retain_mut(|row| {
            if row["pending"] == true {
                row.as_object_mut().unwrap().remove("pending");
                rest.push(row.take());
                false
            } else {
                true
            }
        });
        data["pendingRows"] = Value::Array(rest)
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read(s: &str) -> Line {
        Line {
            text: s.into(),
            scores: vec![0.98; s.chars().count()],
            confidence: 0.98,
            detection: 0.92,
            sharpness: 9.,
            ..Line::default()
        }
    }
    #[test]
    fn isolated_glyph_changes_and_uncertain_ctc_error() {
        let a = read("Channel WA");
        let mut b = read("Channel WB");
        assert!(revised(&a, &b));
        assert!(revised(&read("終点 北"), &read("終点 西")));
        *b.scores.last_mut().unwrap() = 0.47;
        assert!(!revised(&a, &b));
        assert!(!revised(&read("T.  2"), &read("T 2")));
        let (_, value, support) = consensus(&[(0, a.clone()), (1, b), (2, a)]);
        assert_eq!(value, "Channel WA");
        assert!(support > 0.95);
    }
    #[test]
    fn query_unifies_common_width_variants_only_for_lookup() {
        assert_eq!(search_key("ＵＶ／遮光  ３８℃"), search_key("uv/遮光 38 °C"));
        assert_ne!(search_key("1.70"), search_key("170"));
    }
}
