//! Editable typography. Style ranges on the wire are UTF-16 (as in DirectWrite
//! and the Windows IME). Internally all edits snap out to grapheme boundaries.
use crate::model::Clip;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;
pub(crate) mod digits;
mod interact;
pub use interact::{hit_box, inspect, resize, scale_runs, summary, validate_edit};
mod flow;
mod paint;
mod write;
pub(crate) use flow::balance;
pub use flow::{language, measure, wrap};
pub use paint::{Aperture, Page, band, compose, key, shift};
pub(crate) use paint::{bake as specimen, canvas, canvas_key, plane_ink, proof, room, safe_layout};
pub use write::Cluster;
pub(crate) use write::{bundled_font, matching_families, other_weights};

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Style {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spacing: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rise: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
}
impl Style {
    fn check(&self) -> Result<()> {
        let valid = |s: &String| {
            s.len() == 7
                && s.starts_with('#')
                && s.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
        };
        ensure!(
            self.font
                .as_ref()
                .is_none_or(|v| !v.trim().is_empty() && v.len() < 256 && !v.contains('\0'))
                && self.size.is_none_or(|v| (1.0..=4096.).contains(&v))
                && self.weight.is_none_or(|v| (1..=999).contains(&v))
                && self.outline.is_none_or(|v| (0.0..=32.).contains(&v))
                && self.color.as_ref().is_none_or(valid)
                && self.stroke.as_ref().is_none_or(valid)
                && self.spacing.is_none_or(|v| (-128.0..=512.).contains(&v))
                && self.rise.is_none_or(|v| (-2048.0..=2048.).contains(&v))
                && self.opacity.is_none_or(|v| (0.0..=1.).contains(&v)),
            "字形属性超出范围"
        );
        Ok(())
    }
    fn overlay(&mut self, s: &Self) {
        macro_rules! fields{($($x:ident),*)=>{$(if s.$x.is_some(){self.$x=s.$x.clone()})*}}
        fields!(
            font, size, weight, italic, color, outline, stroke, spacing, rise, opacity
        );
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub start: u32,
    pub end: u32,
    pub style: Style,
}
#[derive(Default, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Adapt {
    #[default]
    Auto,
    One,
    Balance,
    Locked,
}
#[derive(Default, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Restoration {
    #[default]
    Auto,
    Line,
    Word,
    /// Fit each changed grapheme independently to its original advance.
    Glyph,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Typeset {
    pub runs: Vec<Run>,
    pub adapt: Adapt,
    pub restore: Restoration,
    pub lines: u8,
    pub leading: f32,
    pub locale: String,
}
impl Default for Typeset {
    fn default() -> Self {
        Self {
            runs: Vec::new(),
            adapt: Adapt::Auto,
            restore: Restoration::Auto,
            lines: 2,
            leading: 1.,
            locale: String::new(),
        }
    }
}
pub fn stops(s: &str) -> Vec<u32> {
    let mut out = vec![0];
    let mut at = 0;
    for ch in s.graphemes(true) {
        at += ch.encode_utf16().count() as u32;
        out.push(at)
    }
    out
}
fn snap(s: &str, start: u32, end: u32) -> Result<Range<u32>> {
    let a = stops(s);
    ensure!(
        start <= end && end <= *a.last().unwrap(),
        "选字范围已经改变"
    );
    let i = a.partition_point(|v| *v <= start) - 1;
    let j = if start == end {
        i
    } else {
        a.partition_point(|v| *v < end)
    };
    Ok(a[i]..a[j])
}
pub fn slice(s: &str, r: Range<u32>) -> &str {
    fn ix(s: &str, target: u32) -> usize {
        let mut off = 0;
        for (i, c) in s.char_indices() {
            if off >= target {
                return i;
            }
            off += c.len_utf16() as u32;
        }
        s.len()
    }
    &s[ix(s, r.start)..ix(s, r.end)]
}
pub fn validate(c: &Clip) -> Result<()> {
    if let Some(s) = &c.typeset {
        ensure!(
            s.lines >= 1
                && s.lines <= 12
                && (0.55..=3.).contains(&s.leading)
                && s.locale.len() <= 48
                && s.locale
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                && s.runs.len() <= 3072,
            "无效的排版参数"
        );
        if !s.runs.is_empty() {
            let bounds = stops(&c.text);
            let mut last = 0;
            for r in &s.runs {
                ensure!(
                    last <= r.start
                        && r.start < r.end
                        && bounds.binary_search(&r.start).is_ok()
                        && bounds.binary_search(&r.end).is_ok(),
                    "样式需要对齐完整字符"
                );
                r.style.check()?;
                last = r.end
            }
        }
    }
    Ok(())
}
fn add(out: &mut Vec<Run>, start: u32, end: u32, style: &Style) {
    if style == &Style::default() || start >= end {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.end == start
        && last.style == *style
    {
        last.end = end;
        return;
    }
    out.push(Run {
        start,
        end,
        style: style.clone(),
    })
}
fn lookup(runs: &[Run], i: u32) -> Option<&Style> {
    runs.get(runs.partition_point(|r| r.end <= i))
        .filter(|r| r.start <= i)
        .map(|r| &r.style)
}
// Anchor matches in order, then inherit the local style on inserted or
// translated clusters. Exact edit ranges take precedence in repeated text.
fn match_indices(a: &[&str], b: &[&str]) -> Vec<usize> {
    let (n, m) = (a.len(), b.len());
    if n == 0 {
        return vec![0; m];
    }
    let mut links = Vec::new();
    let mut l = 0;
    let mut z = 0;
    while l < n.min(m) && a[l] == b[l] {
        links.push((l, l));
        l += 1
    }
    while z < n.min(m) - l && a[n - 1 - z] == b[m - 1 - z] {
        z += 1
    }
    let (w, h) = (n - l - z, m - l - z);
    if w > 0 && h > 0 && w * h <= 400000 {
        let mut dp = vec![0u32; (w + 1) * (h + 1)];
        for i in (0..w).rev() {
            for j in (0..h).rev() {
                let p = i * (h + 1) + j;
                dp[p] = if a[i + l] == b[j + l] {
                    dp[p + h + 2]
                        + if a[i + l].chars().any(char::is_numeric) {
                            4
                        } else {
                            1
                        }
                } else {
                    dp[p + 1].max(dp[p + h + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < w && j < h {
            let p = i * (h + 1) + j;
            if a[i + l] == b[j + l] {
                links.push((i + l, j + l));
                i += 1;
                j += 1
            } else if dp[p + 1] > dp[p + h + 1] {
                j += 1
            } else {
                i += 1
            }
        }
    }
    for i in 0..z {
        links.push((n - z + i, m - z + i))
    }
    links.push((n, m));
    let mut map = vec![0; m];
    let (mut x, mut y) = (0, 0);
    for (i, j) in links {
        for k in y..j {
            map[k] = if i == x {
                x.saturating_sub(1)
            } else {
                x + (k - y) * (i - x) / (j - y)
            }
        }
        if j < m {
            map[j] = i
        }
        x = i + 1;
        y = j + 1;
    }
    map
}
pub fn replace(c: &mut Clip, text: String) {
    if c.text != text {
        c.typeset.get_or_insert_with(Default::default);
    }
    if c.text == text {
        return;
    }
    if let Some(s) = &mut c.typeset
        && !s.runs.is_empty()
    {
        let a = stops(&c.text);
        let b = stops(&text);
        let src = c.text.graphemes(true).collect::<Vec<_>>();
        let dst = text.graphemes(true).collect::<Vec<_>>();
        let mut out = vec![];
        for (j, i) in match_indices(&src, &dst).into_iter().enumerate() {
            if let Some(style) = lookup(&s.runs, a[i]) {
                add(&mut out, b[j], b[j + 1], style)
            }
        }
        Arc::make_mut(s).runs = out;
    }
    c.text = text;
}

// Caption trim/split can repeat an identical word with a different style.
// Preserve the known side instead of matching the first occurrence twice.
pub(crate) fn excerpt(c: &mut Clip, part: String, right: bool) {
    let pos = if right {
        c.text.rfind(&part)
    } else {
        c.text.find(&part)
    };
    if let Some(at) = pos
        && let Some(spec) = &mut c.typeset
    {
        let from = c.text[..at].encode_utf16().count() as u32;
        let to = from + part.encode_utf16().count() as u32;
        let mut out = vec![];
        for r in &spec.runs {
            if r.start < to && r.end > from {
                add(
                    &mut out,
                    r.start.max(from) - from,
                    r.end.min(to) - from,
                    &r.style,
                )
            }
        }
        Arc::make_mut(spec).runs = out;
        c.text = part
    } else {
        replace(c, part)
    }
}
pub(crate) fn join_caption(c: &mut Clip, r: &Clip, value: String) {
    let left = c.text.trim();
    let right = r.text.trim();
    let split = value.encode_utf16().count() as u32 - right.encode_utf16().count() as u32;
    let mut out = vec![];
    for (part, text, base) in [(&*c, left, 0), (r, right, split)] {
        let shift = part.text[..part.text.find(text).unwrap_or(0)]
            .encode_utf16()
            .count() as u32;
        let mut fallback = Style::default();
        if part.font != c.font {
            fallback.font = Some(part.font.clone())
        }
        if part.size != c.size {
            fallback.size = Some(part.size as f32)
        }
        if part.color != c.color {
            fallback.color = Some(part.color.clone())
        }
        if part.font_weight() != c.font_weight() {
            fallback.weight = Some(part.font_weight())
        }
        if part.outline != c.outline {
            fallback.outline = Some(part.outline as f32)
        }
        if let Some(f) = &part.finish {
            fallback.italic = Some(f.italic);
            fallback.spacing = Some(f.tracking);
            fallback.stroke = Some(f.stroke_color.clone());
        }
        for pair in stops(text).windows(2) {
            let mut style = fallback.clone();
            if let Some(v) = part
                .typeset
                .as_ref()
                .and_then(|t| lookup(&t.runs, pair[0] + shift))
            {
                style.overlay(v)
            }
            add(&mut out, base + pair[0], base + pair[1], &style)
        }
    }
    Arc::make_mut(c.typeset.get_or_insert_with(Default::default)).runs = out;
    c.text = value
}

pub fn enabled(c: &Clip) -> bool {
    c.typeset.is_some()
        || bundled_font(&c.font)
        || c.text.chars().any(
            |ch| matches!(ch as u32,0x590..=0xaff | 0x1f000..=0x1ffff | 0x300..=0x36f | 0x200d),
        )
}
pub fn steps(v: &Value) -> Result<Vec<Edit>> {
    if let Some(s) = v.get("steps") {
        let a = s.as_array().context("缺少文字操作")?;
        if a.is_empty() && v["transform"].is_object() {
            return Ok(Vec::new());
        }
        ensure!((1..=8192).contains(&a.len()), "请分次完成排版");
        Ok(serde_json::from_value(s.clone())?)
    } else {
        Ok(vec![serde_json::from_value(v.clone())?])
    }
}
#[derive(Deserialize, Default, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct Edit {
    pub start: Option<u32>,
    pub end: Option<u32>,
    pub find: Option<String>,
    pub occurrence: Option<usize>,
    pub text: Option<String>,
    pub style: Option<Style>,
    pub clear: bool,
    pub adapt: Option<Adapt>,
    pub restore: Option<Restoration>,
    pub lines: Option<u8>,
    pub leading: Option<f32>,
    pub locale: Option<String>,
}
impl Edit {
    pub fn apply(self, c: &mut Clip) -> Result<Range<u32>> {
        ensure!(c.lettering() && c.decal().is_none(), "请选择可编辑文字");
        let n = c.text.encode_utf16().count() as u32;
        let r = if let Some(needle) = self.find {
            ensure!(self.occurrence != Some(0), "出现序号从 1 开始");
            ensure!(!needle.is_empty(), "请指定需要修改的字词");
            let mut hits = c.text.match_indices(needle.as_str());
            let (i, k) = hits
                .nth(self.occurrence.unwrap_or(1).saturating_sub(1))
                .context("未找到原词")?;
            ensure!(
                self.occurrence.is_some() || hits.next().is_none(),
                "同一行出现多次，请指定从 1 开始的 occurrence"
            );
            let from = c.text[..i].encode_utf16().count() as u32;
            snap(&c.text, from, from + k.encode_utf16().count() as u32)?
        } else {
            snap(&c.text, self.start.unwrap_or(0), self.end.unwrap_or(n))?
        };
        if c.kind == "caption" && self.text.is_some() && c.script.is_none() {
            crate::captiming::script(c);
        }
        let old = slice(&c.text, r.clone());
        let input = self.text.as_deref().unwrap_or(old);
        ensure!(input.len() < 100000, "输入太长，请分成多个图层");
        let k = input.encode_utf16().count() as u32;
        let b = r.start + k;
        let changed = input != old;
        let paragraph = c.typeset.get_or_insert_with(Default::default);
        let s = Arc::make_mut(paragraph);
        if let Some(x) = self.adapt {
            s.adapt = x
        }
        if let Some(x) = self.restore {
            s.restore = x
        }
        if let Some(x) = self.leading {
            s.leading = x
        }
        if let Some(x) = self.lines {
            s.lines = x
        }
        if let Some(x) = self.locale {
            s.locale = x
        }
        if let Some(x) = &self.style {
            x.check()?
        }
        if changed || self.style.is_some() || self.clear {
            let mut out = vec![];
            for q in &s.runs {
                add(&mut out, q.start, q.end.min(r.start), &q.style)
            }
            let src = stops(old);
            let dst = stops(input);
            let indices = match_indices(
                &old.graphemes(true).collect::<Vec<_>>(),
                &input.graphemes(true).collect::<Vec<_>>(),
            );
            for (j, i) in indices.into_iter().enumerate() {
                let at = if r.start == r.end {
                    r.start.saturating_sub(1)
                } else {
                    r.start + src[i]
                };
                let mut st = if self.clear {
                    Style::default()
                } else {
                    lookup(&s.runs, at).cloned().unwrap_or_default()
                };
                if let Some(style) = &self.style {
                    st.overlay(style)
                }
                add(&mut out, r.start + dst[j], r.start + dst[j + 1], &st)
            }
            for q in &s.runs {
                if q.end > r.end {
                    add(
                        &mut out,
                        b + q.start.max(r.end) - r.end,
                        b + q.end - r.end,
                        &q.style,
                    )
                }
            }
            if changed {
                let next = format!(
                    "{}{}{}",
                    slice(&c.text, 0..r.start),
                    input,
                    slice(&c.text, r.end..n)
                );
                // Inserting a combining mark can join across an edit boundary.
                let mut normalized = vec![];
                for pair in stops(&next).windows(2) {
                    if let Some(st) = lookup(&out, pair[0]) {
                        add(&mut normalized, pair[0], pair[1], st)
                    }
                }
                out = normalized;
                c.text = next;
            }
            s.runs = out;
        }
        validate(c)?;
        Ok(r.start..b)
    }
}
