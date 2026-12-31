//! Timed text edits share the project transaction, for both the editor and agents.
use crate::{
    action::{Address, Effect},
    captiming::*,
    model::*,
    multilingual as ml,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Change {
    Dub {
        locale: String,
        #[serde(default)]
        adjust: crate::dub::Adjust,
        #[serde(default)]
        recording: Option<String>,
        #[serde(default)]
        remove: bool,
        #[serde(default)]
        keep: bool,
    },
    Clearance {
        #[serde(default)]
        locale: String,
    },
    Word {
        index: usize,
        start: i64,
        end: i64,
    },
    Mark {
        from: usize,
        to: usize,
        #[serde(default = "yes")]
        on: bool,
    },
    Speaker {
        name: String,
    },
    Split {
        index: usize,
    },
    Merge {
        next: String,
    },
    Translation {
        locale: String,
        text: String,
        #[serde(default)]
        approved: bool,
        #[serde(default = "yes")]
        locked: bool,
    },
}
fn yes() -> bool {
    true
}
pub const HELP: &str = "dialogue: {id,change:{kind:word,index,start,end (absolute ms) | mark,from,to (word indices,exclusive),on | split,index (before word) | merge,next (adjacent id) | speaker,name | clearance,locale | translation,locale,text,approved,locked | dub,locale (source or language tag),recording (optional existing audio clip ID, source stays as is),adjust:{db,delayMs,pauseMs,align,speed,pitch,pan,bed:original|duck|reduce,reduceDb,sourceTrack,muted},keep,remove}}; use set.text for corrections, trim for frame range";

fn glue(a: &str, b: &str) -> String {
    let (a, b) = (a.trim(), b.trim());
    if a.ends_with(cjk)
        || b.starts_with(cjk)
        || a.is_empty()
        || b.is_empty()
        || a.ends_with(['，', '。', '？', '！'])
    {
        format!("{a}{b}")
    } else {
        format!("{a} {b}")
    }
}
fn independent(p: &Project, c: &Clip) -> Result<()> {
    ensure!(
        c.param.is_empty() || p.clips.iter().all(|v| v.id == c.id || v.param != c.param),
        "该字幕绑定共用字段，请先解除绑定"
    );
    if c.param.is_empty() {
        return Ok(());
    }
    for row in p.variants.iter().filter(|row| row.contains_key(&c.param)) {
        let name = row.get("name").context("请先为手填版本命名")?;
        let a = ml::state(p, c, name);
        if a.locked || a.approved {
            ensure!(
                ml::locale(name).is_ok_and(|s| &s == name),
                "版本「{name}」有手填值，分句会改变它。可在多版本中将它改为地区代码，再在语言面板解锁"
            );
            anyhow::bail!("「{name}」有锁定或通过校对的译文，请切到此语言并解锁保存后再分句")
        }
    }
    Ok(())
}
/// Split source and provisional targets together. Leave target receipts stale
/// until a human reviews the new boundary or the translation is refreshed.
fn divide(text: &str, ratio: f64) -> (String, String) {
    let t = tokens(text);
    let n = t.len();
    let i = if n < 2 {
        usize::from(ratio >= 0.5)
    } else {
        (1..n)
            .min_by(|&a, &b| {
                let cost = |j: usize| {
                    (j as f64 / n as f64 - ratio).abs()
                        - if sentence(&t[j - 1]) { 0.12 } else { 0. }
                };
                cost(a).total_cmp(&cost(b))
            })
            .unwrap()
    };
    (t[..i].concat().trim().into(), t[i..].concat().trim().into())
}
fn stale(c: &mut Clip, name: &str, text: &str) {
    let cell = script(c).cells.entry(name.to_owned()).or_default();
    cell.rendered = text.to_string();
    cell.source.clear();
    cell.approved = false;
    cell.locked = false;
}
pub fn split(p: &mut Project, id: &str, index: usize, frame: Option<i64>) -> Result<String> {
    split_for_cut(p, id, index, frame, false)
}
pub(crate) fn protected(p: &Project, c: &Clip) -> bool {
    !c.param.is_empty()
        && p.variants
            .iter()
            .filter(|row| row.contains_key(&c.param))
            .filter_map(|row| row.get("name"))
            .any(|name| {
                let v = ml::state(p, c, name);
                v.locked || v.approved
            })
}
pub(crate) fn split_for_cut(
    p: &mut Project,
    id: &str,
    index: usize,
    frame: Option<i64>,
    allow_reflow: bool,
) -> Result<String> {
    let rate = p.rate();
    let i = p
        .clips
        .iter()
        .position(|c| c.id == id)
        .context("未找到字幕")?;
    let c = &p.clips[i];
    let mut w = aligned(c, rate);
    ensure!(
        c.kind == "caption" && index > 0 && index < w.len() && c.len > 1,
        "请选择第二个词至最后一个词，在它前面分句"
    );
    if allow_reflow {
        ensure!(
            c.param.is_empty() || p.clips.iter().all(|x| x.id == c.id || c.param != x.param),
            "该字幕有共用字段，请先解除绑定"
        );
    } else {
        independent(p, c)?;
    }
    let at = frame.unwrap_or_else(|| {
        rate.frame((w[index - 1].end + w[index].start) / 2, 1000)
            .clamp(c.start + 1, c.end() - 1)
    });
    let ratio = index as f64 / w.len() as f64;
    let original = c
        .script
        .as_ref()
        .map_or_else(|| c.text.clone(), |s| s.original.clone());
    let (a, b) = divide(&original, ratio);
    let second = w.split_off(index);
    let key = c.param.clone();
    let fraction = (at - c.start) as f64 / c.len as f64;
    let outdated = crate::dub::out_of_sync(p, c);
    let rid = p.split(id, at)?;
    let (prefix, suffix) = p.clips.split_at_mut(i + 1);
    let (l, r) = (&mut prefix[i], &mut suffix[0]);
    let rk = format!("line_{rid}");
    if !key.is_empty() {
        r.param = rk.clone()
    }
    for (c, words, original) in [(l as &mut Clip, w, a), (r as &mut Clip, second, b)] {
        let next = join(&words);
        crate::compose::excerpt(c, next, c.id == rid);
        let s = script(c);
        s.original = original;
        s.link.clear();
        attach(c, rate, words)
    }
    for row in &mut p.variants {
        if !key.is_empty()
            && let Some(v) = row.get(&key)
        {
            let (a, b) = divide(v, ratio);
            if let Some(name) = row.get("name") {
                stale(l, name, &a);
                stale(r, name, &b)
            }
            row.insert(key.clone(), a);
            row.insert(rk.clone(), b);
        }
    }
    crate::dub::split(p, i, fraction, &outdated)?;
    Ok(rid)
}
fn merge(p: &mut Project, i: usize, next: &str) -> Result<()> {
    let j = p
        .clips
        .iter()
        .position(|c| c.id == next)
        .context("下一句不存在")?;
    let (l, r) = (&p.clips[i], &p.clips[j]);
    ensure!(
        r.kind == "caption"
            && l.track == r.track
            && l.end() <= r.start
            && r.hidden == l.hidden
            && !p.clips.iter().any(|c| c.kind == "caption"
                && c.track == l.track
                && c.start >= l.end()
                && c.start < r.start),
        "只能合并同轨相邻且无重叠的字幕"
    );
    independent(p, l)?;
    independent(p, r)?;
    let rate = p.rate();
    let mut w = aligned(l, rate);
    w.extend(aligned(r, rate));
    let mut outdated = crate::dub::out_of_sync(p, l);
    outdated.extend(crate::dub::out_of_sync(p, r));
    let mut c = l.clone();
    c.len = r.end() - l.start;
    crate::compose::join_caption(&mut c, r, glue(&l.text, &r.text));
    c.fade_out = r.fade_out;
    let orig = |v: &Clip| {
        v.script
            .as_ref()
            .map_or_else(|| v.text.clone(), |s| s.original.clone())
    };
    let s = script(&mut c);
    s.original = glue(&orig(l), &orig(r));
    s.link.clear();
    if c.param.is_empty() {
        c.param = r.param.clone()
    }
    for row in &mut p.variants {
        let a = row.get(&l.param).map(String::as_str);
        let b = row.get(&r.param).map(String::as_str);
        if a.is_none() && b.is_none() {
            continue;
        }
        let merged = glue(a.unwrap_or(&l.text), b.unwrap_or(&r.text));
        if let Some(name) = row.get("name") {
            stale(&mut c, name, &merged)
        }
        if !r.param.is_empty() {
            row.remove(&r.param);
        }
        row.insert(c.param.clone(), merged);
    }
    attach(&mut c, rate, w);
    crate::dub::merge(p, l, r, &mut c, &outdated)?;
    p.clips[i] = c;
    p.clips.remove(j);
    Ok(())
}
impl Change {
    pub fn apply(self, p: &mut Project, id: String) -> Result<Effect> {
        let mut out = Effect::new("dialogue", id.clone());
        let i = p
            .clips
            .iter()
            .position(|c| c.id == id)
            .context("文字层已更改")?;
        let c = &p.clips[i];
        let r = p.rate();
        if let Self::Translation {
            locale,
            text,
            approved,
            locked,
        } = self
        {
            for x in &p.clips {
                if x.id == id || !c.param.is_empty() && x.param == c.param {
                    out.before.push(Address::of(p, x))
                }
            }
            let (ids, v) = ml::put(
                p,
                ml::Update {
                    id: &id,
                    lang: &locale,
                    text: &text,
                    approved,
                    locked,
                    machine: false,
                },
            )?;
            for k in ids {
                out.after.push(Address::of(p, p.clip(&k)?))
            }
            out.variants.push(v);
            out.fields = vec!["variants".into(), "script".into(), "param".into()];
            return Ok(out);
        }
        ensure!(c.kind == "caption", "请选择独立字幕");
        out.before.push(Address::of(p, c));
        let mut words = aligned(c, r);
        match self {
            Self::Dub {
                locale,
                adjust,
                remove,
                keep,
                recording,
            } => {
                if let Some(clip) = recording {
                    ensure!(!remove && !keep, "不能同时换录音和移除或确认旧录音");
                    crate::dub::use_recording(p, &id, &locale, &clip, adjust)?;
                } else {
                    crate::dub::edit(p, i, &locale, adjust, remove, keep)?
                }
            }
            Self::Clearance { locale } => {
                let y = clearance(p, c, &locale)?;
                p.clips[i].y = y;
                out.fields.push("y".into());
                out.after.push(Address::of(p, &p.clips[i]));
                return Ok(out);
            }
            Self::Speaker { name } => {
                ensure!(name.chars().count() <= 64, "说话人名称过长");
                script(&mut p.clips[i]).speaker = name
            }
            Self::Word { index, start, end } => {
                ensure!(
                    index < words.len()
                        && end > start
                        && start >= r.ticks(c.start, 1000)
                        && end <= r.ticks(c.end(), 1000),
                    "词时间需在该句时间内"
                );
                if index > 0 {
                    let prev = &mut words[index - 1];
                    ensure!(prev.start < start, "请保留上一个词的位置");
                    if prev.end > start {
                        prev.end = start;
                        prev.timing = Timing::Manual
                    }
                }
                if let Some(next) = words.get_mut(index + 1) {
                    ensure!(next.end > end, "请保留下一个词的位置");
                    if next.start < end {
                        next.start = end;
                        next.timing = Timing::Manual
                    }
                }
                let w = &mut words[index];
                w.start = start;
                w.end = end;
                w.timing = Timing::Manual;
                attach(&mut p.clips[i], r, words)
            }
            Self::Mark { from, to, on } => {
                ensure!(from < to && to <= words.len(), "请选择有效字词");
                for w in &mut words[from..to] {
                    w.mark = on
                }
                attach(&mut p.clips[i], r, words)
            }
            Self::Split { index } => {
                out.reflowed(p, &[c]);
                out.id = split(p, &id, index, None)?;
                out.after.push(Address::of(p, p.clip(&out.id)?));
                out.fields.extend(["text".into(), "len".into()]);
            }
            Self::Merge { next } => {
                out.reflowed(p, &[c, p.clip(&next)?]);
                out.before.push(Address::of(p, p.clip(&next)?));
                merge(p, i, &next)?;
                out.fields.extend(["text".into(), "len".into()])
            }
            Self::Translation { .. } => unreachable!(),
        }
        out.fields.push("script".into());
        out.after.push(Address::of(p, p.clip(&id)?));
        Ok(out)
    }
}
pub fn words(p: &Project, c: &Clip) -> Value {
    json!(
        aligned(c, p.rate())
            .into_iter()
            .map(|w| {
                let mut v = json!(w);
                v["frame"] = p
                    .rate()
                    .frame(w.start, 1000)
                    .clamp(c.start, c.end() - 1)
                    .into();
                v
            })
            .collect::<Vec<_>>()
    )
}
pub fn lines(p: &Project, v: &Value) -> Result<Value> {
    let lang = ml::locale(v["locale"].as_str().unwrap_or("en-US"))?;
    let needle = v["query"].as_str().unwrap_or("").to_lowercase();
    let mut rows = vec![];
    for c in &p.clips {
        if !ml::text_layer(c)
            || c.hidden
                && !c
                    .script
                    .as_ref()
                    .is_some_and(|s| s.version_only || s.transcript)
        {
            continue;
        }
        let state = ml::state(p, c, &lang);
        let s = c.script.as_deref();
        let origin = s.map_or(&c.text, |a| &a.original);
        if !needle.is_empty()
            && ![origin, &c.text, &state.text]
                .iter()
                .any(|x| x.to_lowercase().contains(&needle))
        {
            continue;
        }
        let mut q = json!({"id":c.id,"start":c.start,"end":c.end(),"track":c.track,"kind":c.kind,"text":c.text,"param":c.param,"original":origin,"speaker":s.map(|u|&u.speaker),"reason":s.map(|u|&u.reason),"linked":s.is_some_and(|s|s.transcript),"marked":s.is_some_and(|a|a.words.iter().any(|w|w.mark)),"target":state});
        if c.kind == "caption" && (v["words"] == true || v["id"] == c.id) {
            q["words"] = words(p, c)
        }
        rows.push(q)
    }
    let mut found = vec![];
    if v["indexed"] == true {
        for c in p.clips.iter().filter(|c| c.catalog.is_some() && !c.hidden) {
            let cat = crate::text_index::query(p, &c.id, &needle, None)?;
            for line in cat["ops"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| s["existing"] != true)
            {
                found.push(json!({"id":c.id,"param":line["param"],"text":line["original"],"start":line["start"],"end":line["end"]}))
            }
        }
    }
    rows.sort_by_key(|v| v["start"].as_i64());
    Ok(
        json!({"rows":rows,"indexed":found,"locale":lang,"languages":p.language.targets.keys().collect::<Vec<_>>(),"source":p.language.source,"style":ml::style(p,&lang),"version":p.variants.iter().position(|m|m.get("name")==Some(&lang)).map(|n|n+1)}),
    )
}
/// Place a cue once, using the same glyph raster as the compositor. Score
/// collision with existing lettering at several instants. A single constant
/// offset avoids following every moving edge and bobbing between lines.
fn clearance(p: &Project, c: &Clip, lang: &str) -> Result<f64> {
    ensure!(
        !c.hidden && !c.keys.contains_key("y"),
        "请先打开字幕或手调已有纵向关键帧"
    );
    let (mut wide, mut tall) = (0., 0.);
    let mut sample = c.clone();
    for s in std::iter::once(c.text.as_str()).chain(ml::value(p, c, lang)) {
        crate::compose::replace(&mut sample, s.to_owned());
        let label = crate::letters::raster(&sample)?;
        let (w, h) = label.bitmap.dimensions();
        wide = f64::max(wide, w as f64);
        tall = f64::max(tall, h as f64)
    }
    let w = p.width as f64;
    let h = p.height as f64;
    let mut ys = vec![c.y];
    for f in [0.89, 0.82, 0.75, 0.68, 0.12, 0.19, 0.26] {
        if (c.y - h * f).abs() > 2. {
            ys.push(h * f)
        }
    }
    let mut scores = ys
        .iter()
        .map(|y| ((y - c.y) / h).abs() * 1.4 + if *y < h * 0.4 { 0.22 } else { 0. })
        .collect::<Vec<_>>();
    let mut render = crate::render::Renderer::default();
    let mut times = [
        c.start + c.len / 6,
        c.start + c.len / 2,
        c.end() - 1 - c.len / 6,
    ]
    .to_vec();
    times.sort();
    times.dedup();
    for t in times {
        let mut scene = p.frame_view(t);
        scene.clips.retain(|x| x.id != c.id);
        let frame = render.frame(&scene, t, false)?;
        let scale = (1120. / w.max(h)).min(1.);
        let a = ((w * scale).round() as u32).max(1);
        let b = ((h * scale).round() as u32).max(1);
        let pic = if (a, b) == frame.dimensions() {
            frame
        } else {
            image::imageops::resize(&frame, a, b, image::imageops::FilterType::Triangle)
        };
        let luma = pic
            .pixels()
            .map(|p| ((p[0] as u32 * 54 + p[1] as u32 * 183 + p[2] as u32 * 19) >> 8) as u8)
            .collect::<Vec<_>>();
        let bands = crate::reading::ink::detect(&luma, a as usize, b as usize);
        let (sin, cos) = c.val("angle", t).to_radians().sin_cos();
        let zoom = scale * c.val("scale", t).abs();
        let dx = zoom * (wide * cos.abs() + tall * sin.abs()) / 2. + 4.;
        let dy = zoom * (tall * cos.abs() + wide * sin.abs()) / 2. + 4.;
        let x = c.val("x", t) * scale;
        let (left, right) = (
            (x - dx).max(1.) as usize,
            (x + dx).min(a as f64 - 1.) as usize,
        );
        for (j, y) in ys.iter().enumerate() {
            let y = y * scale;
            if y - dy < 0.032 * b as f64 || y + dy > 0.968 * b as f64 {
                scores[j] += 10.;
                continue;
            }
            let mut cost = 0.;
            for line in &bands {
                let overlap = (dx + line.w as f64 / 2. - (x - line.x as f64).abs())
                    .max(0.)
                    .min(line.w as f64);
                let height = (dy + line.h as f64 / 2. + (line.w * line.slope.abs()) as f64 * 0.5
                    - (y - line.y as f64).abs())
                .max(0.);
                if overlap > 0. && height > 0. {
                    cost += (overlap / line.w as f64)
                        .min(height / line.h as f64)
                        .min(1.)
                        * (line.strength as f64 * 0.16).clamp(0.5, 3.);
                }
            }
            let mut grad = 0.;
            let mut count = 0.;
            for v in ((y - dy).max(1.) as usize..(y + dy).min(b as f64 - 1.) as usize).step_by(2) {
                for u in (left..right).step_by(2) {
                    let i = v * a as usize + u;
                    let diff = luma[i]
                        .abs_diff(luma[i - 1])
                        .max(luma[i].abs_diff(luma[i - a as usize]));
                    if diff > 46 {
                        grad += 1.
                    }
                    count += 1.
                }
            }
            scores[j] += cost.min(6.) + 3.6 * grad / (1. + count)
        }
    }
    let best = (0..ys.len())
        .min_by(|&i, &j| scores[i].total_cmp(&scores[j]))
        .unwrap();
    Ok(if scores[best] + 0.15 < scores[0] {
        ys[best].round()
    } else {
        c.y
    })
}

/// Associate imported/spoken captions with an existing lower-third reading
/// only if both the normalized utterance and its time match. The transcript
/// remains available for subtitle export, translation, search and dubbing.
pub fn link_existing(p: &mut Project, first: usize) -> Result<usize> {
    let mut screen = vec![];
    for (i, c) in p.clips.iter().enumerate() {
        if c.kind == "patch"
            && c.decal().is_none()
            && (!c.hidden || c.script.as_ref().is_some_and(|s| s.version_only))
        {
            screen.push((i, c.start, c.end(), normalized(&c.text)));
        }
        if c.catalog.is_some() && !c.hidden {
            let cat = crate::text_index::query(p, &c.id, "", None)?;
            for line in cat["ops"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|l| l["existing"] != true)
            {
                if let (Some(a), Some(b), Some(s)) = (
                    line["start"].as_i64(),
                    line["end"].as_i64(),
                    line["original"].as_str(),
                ) {
                    screen.push((i, a, b, normalized(s)))
                }
            }
        }
    }
    let mut n = 0;
    for (i, c) in p.clips.iter_mut().enumerate() {
        if c.kind != "caption" || c.hidden {
            continue;
        }
        let key = normalized(&c.text);
        if !key.is_empty()
            && screen.iter().any(|(j, l, h, k)| {
                (i >= first || *j >= first)
                    && *k == key
                    && 2 * (c.end().min(*h) - c.start.max(*l)) >= c.len.min(h - l)
            })
        {
            c.hidden = true;
            script(c).transcript = true;
            n += 1
        }
    }
    Ok(n)
}
