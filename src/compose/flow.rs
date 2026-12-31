use super::*;
use write::{Layout, layout};

fn unit(s: &str) -> bool {
    matches!(
        s,
        "%" | "％"
            | "‰"
            | "°"
            | "℃"
            | "℉"
            | "元"
            | "円"
            | "年"
            | "月"
            | "日"
            | "周"
            | "人"
            | "时"
            | "分"
            | "秒"
            | "米"
            | "斤"
            | "克"
            | "万"
            | "亿"
            | "点"
            | "个"
            | "倍"
            | "件"
            | "张"
            | "岁"
            | "号"
            | "章"
            | "条"
            | "页"
            | "次"
            | "折"
            | "场"
            | "项"
            | "台"
    )
}
// Use DirectWrite's language-specific break opportunities as candidates.
// Balance actual advances, not code points. Strongly prefer clause endings
// and keep a number together with its sign, decimal, currency or unit.
fn balanced(c: &Clip, l: &Layout, limit: usize) -> Vec<u32> {
    let n = l.clusters.len();
    if n < 2 || limit < 2 || n > 2800 || l.rows > 1 {
        return Vec::new();
    }
    let mut cuts = vec![0];
    let mut sum = vec![0.];
    let mut ink = vec![0.];
    let chars = c.text.encode_utf16().collect::<Vec<_>>();
    let parts = l
        .clusters
        .iter()
        .map(|k| String::from_utf16_lossy(&chars[k.start as usize..k.end as usize]))
        .collect::<Vec<_>>();
    let space = |s: &str| s.chars().all(char::is_whitespace);
    let number = |s: &str| s.chars().last().is_some_and(char::is_numeric);
    let mut token = "";
    for (i, k) in l.clusters.iter().enumerate() {
        let a = &parts[i];
        let b = parts.get(i + 1).map_or("", String::as_str);
        sum.push(sum[i] + k.width());
        if space(a) {
            ink.push(ink[i])
        } else {
            ink.push(sum[i + 1]);
            token = a
        }
        if !k.can_break || b.is_empty() || space(b) || ink[i + 1] <= 0. {
            continue;
        }
        if "（【《「『“‘([{¥￥$£€#".contains(token)
            || "】）》」』”’)]}。、，？！：；,.!?;:".contains(b)
        {
            continue;
        }
        if number(token)
            && (unit(b)
                || number(b)
                || matches!(b, "." | "," | "/" | ":" | "-")
                || b.as_bytes()[0].is_ascii_alphabetic() && {
                    let suffix = parts[i + 1..]
                        .iter()
                        .take(6)
                        .take_while(|v| v.chars().all(|c| c.is_ascii_alphabetic()))
                        .map(String::as_str)
                        .collect::<String>()
                        .to_ascii_lowercase();
                    matches!(
                        suffix.as_str(),
                        "m" | "km"
                            | "cm"
                            | "kg"
                            | "mg"
                            | "g"
                            | "mm"
                            | "px"
                            | "fps"
                            | "hz"
                            | "khz"
                            | "ml"
                            | "ms"
                            | "gb"
                            | "mb"
                            | "tb"
                            | "mph"
                            | "kmh"
                            | "kw"
                            | "w"
                            | "kwh"
                            | "pm"
                            | "am"
                            | "usd"
                            | "eur"
                    )
                })
        {
            continue;
        }
        cuts.push(i + 1);
    }
    cuts.push(n);
    let m = cuts.len();
    if m <= 2 {
        return vec![];
    }
    let width = c.width as f32;
    let mut best = (width / l.width).min(1.);
    let mut choice = vec![];
    let mut back = vec![vec![0usize; m]; limit + 1];
    for count in 2..=limit.min(m - 1) {
        let target = l.width / count as f32;
        let mut costs = vec![f32::INFINITY; m];
        costs[0] = 0.;
        for level in 1..=count {
            let mut next = vec![f32::INFINITY; m];
            for j in level..m {
                let end = cuts[j];
                let punct = parts[end - 1].trim();
                let clause = if !punct.is_empty() && "。？！、；：，,!;。.".contains(punct)
                {
                    -0.035
                } else {
                    0.
                };
                for i in (level - 1..j).rev() {
                    let size = ink[end] - sum[cuts[i]];
                    if size > target * 2.2 && i + 2 < j {
                        break;
                    }
                    if costs[i].is_finite() && size > 0. {
                        let diff = (size / target - 1.).abs();
                        let score = costs[i]
                            + diff * diff
                            + 3.2 * ((size - width).max(0.) / width).powi(2)
                            + clause;
                        if score < next[j] {
                            next[j] = score;
                            back[level][j] = i
                        }
                    }
                }
            }
            costs = next
        }
        if !costs[m - 1].is_finite() {
            continue;
        }
        let mut path = vec![];
        let mut max = 0f32;
        let mut j = m - 1;
        for lvl in (1..=count).rev() {
            let i = back[lvl][j];
            max = max.max(ink[cuts[j]] - sum[cuts[i]]);
            if i > 0 {
                path.push(l.clusters[cuts[i]].start)
            }
            j = i
        }
        let fee = if c.kind == "caption" { 0.06 } else { 0.115 };
        let score = (width / max).min(1.) - fee * (count - 1) as f32 - 0.045 * costs[m - 1].min(2.);
        if score > best {
            best = score;
            path.reverse();
            choice = path
        }
        if max <= width {
            break;
        }
    }
    choice
}
// A close fit to Latin capitals can make full-width replacements touch.
// Use the same layout adjustment in the caret map and the 2x ink pass.
// An explicit style or a legacy plane keeps its original spacing.
pub(super) fn translated_label(c: &Clip) -> bool {
    c.plane
        .as_ref()
        .is_some_and(|a| !a.atlas.ink_ramp.is_empty() || a.atlas.estimates.is_some())
        && c.original.is_ascii()
        && c.original.chars().any(|v| v.is_ascii_alphabetic())
        && c.text.chars().nth(1).is_some()
        && c.text.chars().all(crate::captiming::cjk)
        && crate::template::observed_ink(c)
}

pub(super) const PAINT_GAP: f32 = 0.055;

pub(super) fn translated_paint(c: &Clip) -> bool {
    c.plane
        .as_ref()
        .is_some_and(|a| a.atlas.estimates.is_some())
        && c.typeset.as_deref().is_none_or(|s| s.adapt == Adapt::Auto)
        && translated_label(c)
}

pub(super) fn choose(c: &Clip) -> Result<(Layout, Vec<u32>)> {
    validate(c)?;
    let default = Typeset::default();
    let spec = c.typeset.as_deref().unwrap_or(&default);
    let mut l = layout(c, &[], 0., 1.)?;
    let w = c.width as f32;
    let adaptive = match spec.adapt {
        Adapt::Auto => c.kind == "caption" || c.slot.as_ref().is_some_and(|s| s.wrap),
        Adapt::Balance => true,
        _ => false,
    };
    let mut breaks = vec![];
    let limit = spec.lines as usize;
    // For recovered single lines, the measured width excludes side bearings.
    // Let the stamp pass constrain actual ink once. Very long replacements
    // still use the bounded pre-fit before allocating the glyph surfaces.
    if !adaptive
        && l.rows == 1
        && l.width <= w * if translated_paint(c) { 2. } else { 1.5 }
        && c.finish.as_ref().is_some_and(|f| f.ink_box)
        && spec.adapt != Adapt::Locked
    {
        if translated_label(c)
            && let Some(f) = &c.finish
        {
            let em = c.size as f32;
            let free = (w - l.width) / (l.clusters.len().max(1) as f32 * l.stretch * em);
            let tracking = if translated_paint(c) {
                PAINT_GAP
            } else {
                f.tracking / em
            };
            let extra = free.min(0.115 - tracking);
            if extra > 0.015 {
                l = layout(c, &[], extra, 1.)?;
            }
        }
        return Ok((l, breaks));
    }
    if adaptive && l.width > w && l.rows < limit {
        breaks = balanced(c, &l, limit);
        if !breaks.is_empty() {
            l = layout(c, &breaks, 0., 1.)?
        }
    }
    if spec.adapt != Adapt::Locked && l.width > w {
        if !c
            .text
            .chars()
            .any(|v| matches!(v as u32,0x590..=0xaff|0x1f000..=0x1ffff))
            && l.clusters.len() > 2
            && c.finish.as_ref().is_none_or(|f| f.tracking >= 0.)
        {
            let desired =
                -((l.width - w) * l.rows as f32 / c.size as f32 / l.clusters.len() as f32)
                    .min(0.028);
            if desired < -0.002 {
                let alt = layout(c, &breaks, desired, 1.)?;
                if alt.width < l.width {
                    l = alt
                }
            }
        }
        if l.width > w {
            let ratio = (w / l.width).clamp(0.03, 1.);
            l = layout(c, &breaks, l.track, ratio)?
        }
    }
    if l.width > w + 0.9 {
        l.warnings.push("超出文字框，可换行或减小字号".into())
    }
    if l.rows > limit && c.kind == "caption" {
        l.warnings
            .push(format!("已排成 {} 行，检查字幕安全区", l.rows))
    }
    if l.scale < 0.76 {
        l.warnings
            .push(format!("已缩至 {:.0}%，可换行或精简", l.scale * 100.))
    }
    Ok((l, breaks))
}
pub fn wrap(c: &Clip, text: &str) -> String {
    if text.contains('\n') || text.trim().is_empty() {
        return text.into();
    }
    let mut probe = c.clone();
    replace(&mut probe, text.into());
    let Ok((_, cuts)) = choose(&probe) else {
        return text.into();
    };
    if cuts.is_empty() {
        return text.into();
    }
    let mut result = vec![];
    let mut i = 0;
    for j in cuts
        .into_iter()
        .chain(std::iter::once(text.encode_utf16().count() as u32))
    {
        result.push(slice(text, i..j).trim_end());
        i = j;
    }
    result.join("\n")
}

#[derive(Clone, Copy)]
struct Metrics {
    scale: f32,
    rows: usize,
    height: f32,
    width: f32,
}
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};
static MEASURES: LazyLock<Mutex<HashMap<String, Metrics>>> = LazyLock::new(Default::default);
// The language sheet opens and rechecks many more strings than it paints.
// Cache only the small metrics; don't allocate whole paragraph textures.
fn metrics(c: &Clip) -> Result<Metrics> {
    let k = super::key(c);
    if let Some(m) = MEASURES.lock().unwrap().get(&k).copied() {
        return Ok(m);
    }
    let (l, _) = choose(c)?;
    let m = Metrics {
        scale: l.scale,
        height: l.height,
        rows: l.rows,
        width: l.width,
    };
    if k.len() <= 2048 {
        let mut cache = MEASURES.lock().unwrap();
        if cache.len() > 4096 {
            cache.clear()
        }
        cache.insert(k, m);
    }
    Ok(m)
}
pub fn measure(c: &Clip, text: &str) -> Result<(f32, usize)> {
    let mut probe = c.clone();
    replace(&mut probe, text.into());
    let m = metrics(&probe)?;
    Ok((
        if m.width > probe.width as f32 + 1. {
            0.
        } else {
            m.scale
        },
        m.rows,
    ))
}

pub fn language(c: &mut Clip, lang: &str) {
    if !lang.is_empty()
        && let Some(t) = c.typeset.as_mut()
        && t.locale.is_empty()
    {
        Arc::make_mut(t).locale = lang.to_string()
    }
}
// Respect hard line breaks, all authored positions, explicit point sizes
// and spans. Within a subtitle track, let repeated modest reductions set a
// common type size. A single unusually long translation can't shrink a film.
pub(crate) fn balance(
    p: &mut crate::model::Project,
    locale: &str,
    row: &crate::model::Map,
    notes: &mut Vec<String>,
    qc: bool,
) {
    let (w, h) = (p.width as f64, p.height as f64);
    let mut groups = HashMap::<_, Vec<(usize, f64)>>::new();
    for (i, c) in p.clips.iter_mut().enumerate() {
        if !row.contains_key(&c.param)
            || c.hidden
            || c.kind != "caption"
            || c.param.is_empty()
            || c.text.trim().is_empty()
            || !c.keys.is_empty()
            || c.scale != 1.
            || c.angle != 0.
            || c.align != "center"
            || c.typeset
                .as_ref()
                .is_none_or(|s| s.adapt != Adapt::Auto || !s.runs.is_empty())
        {
            continue;
        }
        if c.x < 0.24 * w || c.x > 0.76 * w {
            continue;
        }
        let safe = (2. * (c.x.min(w - c.x) - 0.035 * w) - 0.5 * c.size).max(0.45 * c.width);
        c.width = c.width.min(safe);
        if let Ok(m) = metrics(c) {
            let room = 2. * (c.y.min(h - c.y) - 0.035 * h);
            let extent = m.height as f64 + if c.backdrop { c.size * 0.48 } else { 0. };
            let height_fit = if room > 0. {
                (room / extent).min(1.)
            } else {
                1.
            };
            let fit = (height_fit * m.scale as f64).clamp(0.7, 1.);
            groups
                .entry((c.track, c.font.clone(), c.size.to_bits(), c.font_weight()))
                .or_default()
                .push((i, fit))
        }
    }
    for group in groups.into_values() {
        let mut fits = group.iter().map(|&(_, s)| s).collect::<Vec<_>>();
        fits.sort_by(f64::total_cmp);
        let common = if fits.len() >= 3 {
            fits[(fits.len() / 4).max(1)].max(0.88)
        } else {
            1.
        };
        for (i, fit) in group {
            let c = &mut p.clips[i];
            let scale = common.min(fit);
            if scale < 0.993 {
                if qc && fit < 0.8 {
                    notes.push(format!(
                        "{} · {} 第 {} 帧字幕缩至 {:.0}%，建议精简",
                        locale,
                        c.param,
                        c.start,
                        fit * 100.
                    ))
                }
                c.size = (c.size * scale).max(1.);
            }
        }
    }
}
