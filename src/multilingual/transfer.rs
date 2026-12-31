//! Locale carry-over is keyed by a confirmed appearance pair. An exact
//! spelling match alone never authorizes a write to another template cell.
use super::*;
use crate::dub;
#[path = "artwork.rs"]
mod artwork;
pub(crate) use artwork::link_image;

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Options {
    pub locales: Vec<String>,
    pub terms: bool,
    pub voices: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub locale: String,
    pub kind: &'static str,
    pub status: &'static str,
    pub detail: String,
}
impl Entry {
    fn new(
        locale: &str,
        kind: &'static str,
        status: &'static str,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            locale: locale.to_owned(),
            kind,
            status,
            detail: detail.into(),
        }
    }
    pub fn pending(&self) -> bool {
        matches!(self.status, "conflict" | "missing" | "retry")
    }
}

fn words(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Glossaries are project-wide. Keep target terminology and do not invalidate
/// reviews on unrelated rows merely to make a transfer match.
fn glossary(
    p: &mut Project,
    old: &Project,
    lang: &str,
    ids: &BTreeSet<&str>,
) -> Result<Vec<String>> {
    let mut merged = style(p, lang);
    let source = style(old, lang);
    let mut added = vec![];
    let take_tone = merged.tone.is_empty()
        && !source.tone.is_empty()
        && !p.clips.iter().any(|c| value(p, c, lang).is_some());
    if take_tone {
        merged.tone = source.tone;
    }
    for (term, word) in source.terms {
        if merged.terms.contains_key(&term) {
            continue;
        }
        let mut selected = false;
        let affects_other = p
            .clips
            .iter()
            .filter(|c| text_layer(c) && c.text.contains(&term))
            .any(|c| {
                if ids.contains(c.id.as_str()) && !p.protected(c) && value(p, c, lang).is_none() {
                    selected = true;
                    false
                } else {
                    value(p, c, lang).is_some()
                }
            });
        if selected && !affects_other {
            merged.terms.insert(term.clone(), word);
            added.push(term);
        }
    }
    if !added.is_empty() || take_tone {
        prefs(p, &p.language.source.clone(), lang, merged)?;
    }
    Ok(added)
}

fn cell(
    p: &mut Project,
    old: &Project,
    source: &Clip,
    id: &str,
    lang: &str,
    slots: &mut Slots,
    donors: &HashMap<&str, &Clip>,
) -> Result<Entry> {
    let row = |status, msg: &str| Entry::new(lang, "text", status, msg);
    let target = &p.clips[*slots.ids.get(id).context("新位置不能绑定译文")?];
    let prev = state(old, source, lang);
    let curr = state(p, target, lang);
    if curr.locked || curr.approved || curr.status != "new" {
        return Ok(if !curr.stale && curr.text == prev.text {
            row("kept", "保留新片已有的相同译文")
        } else {
            row("conflict", "新片已有译文或手填值，保留现值")
        });
    }
    if p.protected(target) {
        return Ok(row("conflict", "图层受保护"));
    }
    if words(&source.text) != words(&target.text) {
        return Ok(row("conflict", "原文已改，需重新翻译"));
    }
    if prev.text.is_empty() || prev.stale || (!prev.approved && prev.status != "manual") {
        return Ok(row("missing", "旧片没有有效的已校对译文或手填值"));
    }
    if profile(p, target, lang) != profile(old, source, lang) {
        return Ok(row(
            "conflict",
            "原文地区、语气或相关术语不同，保留新片设置",
        ));
    }
    if !target.param.is_empty() {
        let field = &target.param;
        for &i in slots.fields.get(field).into_iter().flatten() {
            let mate = &p.clips[i];
            let Some(&donor) = donors.get(mate.id.as_str()) else {
                return Ok(row("conflict", "模板字段还有未确认的位置"));
            };
            let other = state(old, donor, lang);
            if other.text != prev.text
                || other.stale
                || (!other.approved && other.status != "manual")
                || words(&donor.text) != words(&mate.text)
                || profile(old, donor, lang) != profile(p, mate, lang)
            {
                return Ok(row("conflict", "同字段的原文、译文或术语不一致"));
            }
        }
    }
    // The previous approval is evidence, not approval of the new layout.
    slots.put(
        p,
        Update {
            id,
            lang,
            text: &prev.text,
            machine: true,
            approved: false,
            locked: prev.locked,
        },
    )?;
    Ok(row(
        "inherited",
        if prev.locked {
            "保留手填值与锁定，请核对新排版"
        } else {
            "沿用已校对内容，请核对新排版"
        },
    ))
}

fn recording(
    p: &mut Project,
    old: &Project,
    source: &Clip,
    id: &str,
    lang: &str,
    mut check: impl FnMut() -> Result<()>,
) -> Result<Option<Entry>> {
    let Some(take) = dub::take(source, lang) else {
        return Ok(None);
    };
    let row = |status, msg: &str| Some(Entry::new(lang, "voice", status, msg));
    let target = p.clip(id)?;
    if !dub::cue(target) || p.protected(target) {
        return Ok(row("conflict", "未确认可配音的字幕位置"));
    }
    if dub::take(target, lang).is_some() {
        return Ok(row("kept", "保留新片已有的录音"));
    }
    let line = if lang == dub::MASTER {
        Some(target.text.as_str())
    } else {
        value(p, target, lang)
    };
    if line.map(words).as_deref() != Some(take.text.as_str())
        || words(&source.text) != words(&target.text)
    {
        return Ok(row("conflict", "录音与新字幕不一致，请重配"));
    }
    let speaker = |c: &Clip| {
        c.script
            .as_ref()
            .map(|s| s.speaker.clone())
            .unwrap_or_default()
    };
    if speaker(source) != speaker(target) {
        return Ok(row("conflict", "说话人不同，请确认配音"));
    }
    if take.mix.source_track >= 0 && !matches!(take.mix.bed, dub::Bed::Original) {
        return Ok(row("conflict", "请在新片重新指定原声轨"));
    }
    let mut next = take.clone();
    for part in &mut next.parts {
        let asset = old.asset(&part.asset)?;
        let Some(found) = p.assets.iter().find(|a| {
            a.audio
                && !a.preview
                && (!asset.digest.is_empty() && asset.digest == a.digest)
                && a.online()
        }) else {
            return Ok(row("retry", "在新工程导入同一份录音后重试"));
        };
        if crate::memo::file(&found.path, &mut check)? != asset.digest {
            return Ok(row("retry", "新工程录音文件内容已变更，核对后重试"));
        }
        part.asset = found.id.clone();
    }
    let c = p.clips.iter_mut().find(|c| c.id == id).unwrap();
    script(c).takes.insert(lang.to_owned(), next);
    Ok(row("inherited", "录音已重新绑定，请试听"))
}

pub fn available(p: &Project, c: &Clip) -> Vec<String> {
    let mut tags = BTreeSet::new();
    if let Some(s) = &c.script {
        tags.extend(s.cells.keys().chain(s.takes.keys()).cloned());
    }
    if !c.param.is_empty() {
        for row in &p.variants {
            if row.contains_key(&c.param)
                && let Some(name) = row.get("name")
                && let Ok(lang) = locale(name)
            {
                tags.insert(lang);
            }
        }
    }
    tags.into_iter().collect()
}

/// A failed recording does not roll back a verified translation or force
/// regeneration. All imports are references to audio already in the new project.
pub fn apply(
    p: &mut Project,
    old: &Project,
    links: &BTreeMap<String, String>,
    options: &Options,
    link_images: bool,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<BTreeMap<String, Vec<Entry>>> {
    let mut rows = BTreeMap::<String, Vec<Entry>>::new();
    let tags = options
        .locales
        .iter()
        .map(|v| dub::locale(v))
        .collect::<Result<BTreeSet<_>>>()?;
    if links.is_empty() || tags.is_empty() {
        return Ok(rows);
    }
    for lang in &tags {
        unambiguous(old, lang)?;
        unambiguous(p, lang)?;
    }
    let mut slots = Slots::new(p);
    let targets = links.values().map(String::as_str).collect::<BTreeSet<_>>();
    let old_index = old
        .clips
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect::<HashMap<_, _>>();
    let donors = links
        .iter()
        .map(|(a, b)| {
            Ok((
                b.as_str(),
                *old_index.get(a.as_str()).context("旧片条目已变化")?,
            ))
        })
        .collect::<Result<HashMap<_, _>>>()?;
    ensure!(
        donors.len() == links.len(),
        "多个旧位置不能同时填写同一条新字幕"
    );
    if options.terms
        && p.language.source.is_empty()
        && !old.language.source.is_empty()
        && p.language.targets.is_empty()
        && p.variants.is_empty()
    {
        std::sync::Arc::make_mut(&mut p.language).source = old.language.source.clone();
    }
    for (n, lang) in tags.iter().enumerate() {
        progress(n as f64 / tags.len() as f64)?;
        let added =
            if lang != dub::MASTER && options.terms && old.language.source == p.language.source {
                glossary(p, old, lang, &targets)?
            } else {
                vec![]
            };
        let mut rebound = HashMap::new();
        let mut graphics = HashMap::<String, Entry>::new();
        for (i, (from, to)) in links.iter().enumerate() {
            if i % 12 == 0 {
                progress((n as f64 + i as f64 / links.len() as f64) / tags.len() as f64)?
            }
            let source = old_index[from.as_str()];
            if source.slot.as_ref().is_some_and(|s| s.role == "mark")
                && value(old, source, lang).is_some()
                && lang != dub::MASTER
            {
                let field = p.clip(to)?.param.clone();
                let result = if let Some(done) = graphics.get(&field) {
                    done.clone()
                } else {
                    let event = artwork::carry(
                        p,
                        old,
                        source,
                        to,
                        lang,
                        &slots,
                        &donors,
                        link_images,
                        || progress((n as f64 + i as f64 / links.len() as f64) / tags.len() as f64),
                    )
                    .unwrap_or_else(|e| Entry::new(lang, "graphic", "conflict", e.to_string()));
                    if event.status == "inherited" {
                        graphics.insert(field, event.clone());
                    }
                    event
                };
                rows.entry(from.clone()).or_default().push(result);
                continue;
            }
            if !text_layer(source) || !available(old, source).contains(lang) {
                continue;
            }
            let entries = rows.entry(from.clone()).or_default();
            for term in added.iter().filter(|t| source.text.contains(t.as_str())) {
                entries.push(Entry::new(lang, "term", "inherited", term))
            }
            if lang != dub::MASTER {
                let result = cell(p, old, source, to, lang, &mut slots, &donors)
                    .unwrap_or_else(|e| Entry::new(lang, "text", "conflict", e.to_string()));
                entries.push(result);
            }
            if options.voices && source.kind == "caption" {
                let event = recording(p, old, source, to, lang, || {
                    progress((n as f64 + i as f64 / links.len() as f64) / tags.len() as f64)
                })
                .unwrap_or_else(|e| Some(Entry::new(lang, "voice", "retry", e.to_string())));
                if let Some(v) = event {
                    if v.status == "inherited" {
                        rebound.insert(to.as_str(), (from.as_str(), entries.len()));
                    }
                    entries.push(v)
                }
            }
        }
        if !rebound.is_empty() {
            let mut invalid = vec![];
            for event in dub::layout(p, lang) {
                let Some(&(from, index)) = rebound.get(event.cue.id.as_str()) else {
                    continue;
                };
                let entry = &mut rows.get_mut(from).unwrap()[index];
                if !event.issue.is_empty() {
                    entry.status = "retry";
                    entry.detail = event.issue.into();
                    invalid.push(event.cue.id.clone());
                } else if !event.note.is_empty() {
                    entry.detail = event.note.into()
                }
            }
            for id in invalid {
                script(&mut p.clips[slots.ids[&id]]).takes.remove(lang);
            }
        }
    }
    progress(1.)?;
    Ok(rows)
}
