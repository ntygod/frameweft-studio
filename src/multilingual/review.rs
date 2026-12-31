//! A review joins text, graphic slots, native findings and actual takes.
//! Composited evidence is only evaluated on request.
use super::*;
use crate::render::Renderer;
use crate::{dub, quality};
use std::{collections::HashSet, sync::atomic::AtomicBool};

fn problem(code: &str, label: &str, range: [i64; 2], action: &str) -> Value {
    json!({"code":code,"label":label,"range":range,"action":action})
}

fn blocked(p: &Project, c: &Clip, lang: &str) -> bool {
    if p.protected(c) {
        return true;
    }
    if let Some(target) = value(p, c, lang) {
        // A hand-edited version field wins over its last machine receipt.
        return c
            .script
            .as_ref()
            .and_then(|s| s.cells.get(lang))
            .is_none_or(|cell| {
                cell.locked
                    || cell.rendered != target
                    || cell.approved && cell.source == c.text && cell.profile == profile(p, c, lang)
            });
    }
    false
}

pub(super) fn protected_fields<'a>(p: &'a Project, lang: &str) -> HashSet<&'a str> {
    p.clips
        .iter()
        .filter(|c| !c.param.is_empty() && (!text_layer(c) || blocked(p, c, lang)))
        .map(|c| c.param.as_str())
        .collect()
}

pub fn inspect(p: &Project, args: &Value) -> Result<Value> {
    query(p, args, 64)
}

pub fn local(p: &Project, args: &Value) -> Result<Value> {
    query(p, args, usize::MAX)
}

fn add_findings(issues: &mut Vec<Value>, findings: Option<&Vec<&quality::Finding>>) {
    for f in findings.into_iter().flatten() {
        let label = if f.level == "error" {
            "请在检查面板核对"
        } else {
            &f.message
        };
        for &r in f.ranges.iter().take(12) {
            if !issues
                .iter()
                .any(|i| i["label"] == label && i["range"] == json!(r))
            {
                issues.push(problem(f.code, label, r, f.action));
            }
        }
    }
}

/// A changed file also invalidates a title composited in front of it.
/// Check the current frame only, sharing image digests with recut.
fn invalid_art<'a>(
    p: &'a Project,
    lang: &str,
    t: i64,
    stop: &AtomicBool,
) -> Result<HashSet<&'a str>> {
    let running = || -> Result<()> {
        ensure!(
            !stop.load(std::sync::atomic::Ordering::Relaxed),
            "核对已取消"
        );
        Ok(())
    };
    let mut verified = HashSet::new();
    let mut invalid = HashSet::new();
    for c in p.clips.iter().filter(|c| c.applies(t)) {
        let Some(slot) = c.slot.as_ref().filter(|s| s.role == "mark") else {
            continue;
        };
        let Ok(key) = value(p, c, lang).map(|v| resolve(p, v)).transpose() else {
            invalid.insert(c.id.as_str());
            continue;
        };
        for id in [slot.replacement.as_str(), key.unwrap_or("")] {
            if id.is_empty() || verified.contains(id) {
                continue;
            }
            let ok = p.asset(id).is_ok_and(|a| {
                !a.preview
                    && !a.digest.is_empty()
                    && crate::memo::file(&a.path, running).is_ok_and(|sum| sum == a.digest)
            });
            running()?;
            if ok {
                verified.insert(id);
            } else {
                invalid.insert(c.id.as_str());
            }
        }
    }
    Ok(invalid)
}

/// Attribute visible pixels to individual cells using the same full-size
/// compositor as strict tasks. Keep the page and frame boundaries explicit.
pub fn frame(
    p: &Project,
    lang: &str,
    time: i64,
    ids: &[&str],
    draw: &mut Renderer,
    stop: &AtomicBool,
) -> Result<Value> {
    ensure!((0..p.duration()).contains(&time), "请选择工程内的一帧");
    unambiguous(p, lang)?;
    let i = row(p, lang).context("尚未建立这个语言版本")?;
    let active = ids
        .iter()
        .copied()
        .filter(|id| p.clip(id).is_ok_and(|c| c.applies(time)))
        .collect::<Vec<_>>();
    if active.is_empty() {
        return Ok(json!({"frame":time,"targets":[]}));
    }
    let invalid = invalid_art(p, lang, time, stop)?;
    if !invalid.is_empty() {
        let targets = active
            .iter()
            .map(|&id| {
                let state = if invalid.contains(id) {
                    "unavailable"
                } else {
                    "unknown"
                };
                json!({"id":id,"state":state,"reason":"image_unverified"})
            })
            .collect::<Vec<_>>();
        return Ok(json!({"frame":time,"targets":targets,"comparisons":0,"reused":false}));
    }
    let version = crate::template::variant_inner(p, &p.variants[i], false).0;
    let seen = crate::audit::inspect_targets(p, &version, time, draw, &[], &active, stop)?;
    let mut targets = Vec::with_capacity(seen.targets.len());
    for proof in seen.targets {
        let state = if matches!(proof.reason, Some("unchanged_text" | "unchanged_graphic")) {
            "same"
        } else {
            match proof.pixels {
                Some(0) => "unseen",
                Some(_) => "visible",
                None => "unknown",
            }
        };
        let mut item = json!(proof);
        item["state"] = json!(state);
        targets.push(item);
    }
    Ok(json!({"frame":time,"targets":targets,"reused":seen.reused,"comparisons":seen.comparisons}))
}

pub fn inspect_with_frame(p: &Project, args: &Value, stop: &AtomicBool) -> Result<Value> {
    let mut result = inspect(p, args)?;
    if let Some(t) = args.get("frame") {
        let ids = result["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["role"] != "index")
            .filter_map(|x| x["id"].as_str())
            .collect::<Vec<_>>();
        result["evidence"] = frame(
            p,
            result["locale"].as_str().unwrap(),
            t.as_i64().context("请指定帧号")?,
            &ids,
            &mut Renderer::default(),
            stop,
        )?;
    }
    Ok(result)
}

fn resolve<'a>(p: &'a Project, key: &str) -> Result<&'a str> {
    if key.is_empty() {
        return Ok("");
    }
    let a = artwork(p, key)?;
    ensure!(a.online(), "版本图形已离线");
    Ok(&a.id)
}

fn query(p: &Project, args: &Value, limit: usize) -> Result<Value> {
    ensure!(
        args.get("base").is_none_or(|v| *v == p.revision),
        "工程已更新，请重新检查"
    );
    let lang = locale(&text(args, "locale")?)?;
    unambiguous(p, &lang)?;
    let index = row(p, &lang);
    let voice = args["voice"] == true || p.clips.iter().any(|c| dub::take(c, &lang).is_some());
    let report = if let Some(i) = index {
        quality::version(p, &p.variants[i])
    } else {
        quality::inspect(p)
    };
    let mut findings = HashMap::<_, Vec<_>>::new();
    let mut other = vec![];
    for f in &report.findings {
        if f.level == "info" {
            continue;
        }
        if !f.clip.is_empty() && f.path.len() <= 1 {
            findings.entry(f.clip.as_str()).or_default().push(f);
        }
        if f.clip.is_empty() || f.path.len() > 1 {
            other.push(json!({"code":f.code,"level":f.level,"clip":f.clip,"count":f.ranges.len()}))
        }
    }
    let events = if voice { dub::layout(p, &lang) } else { vec![] };
    let takes: HashMap<_, _> = events.iter().map(|e| (e.cue.id.as_str(), e)).collect();
    let fields = protected_fields(p, &lang);
    let mut items = vec![];
    let mut missing = 0;
    let mut stale = 0;
    let mut captions = 0;
    let mut dub_pending = 0;
    let mut pending = 0;
    let mut indexed = 0;
    let mut checks = 0;
    let mut manual = 0;
    for c in cells(p) {
        let range = [c.start, c.end()];
        let target = state(p, c, &lang);
        let empty = target.text.trim().is_empty();
        let locked =
            target.locked || target.approved || fields.contains(c.param.as_str()) || p.protected(c);
        let caption = c.kind == "caption";
        let mut issues = vec![];
        if caption {
            captions += 1
        }
        if empty {
            missing += 1;
            let (code, msg) = if target.status == "new" {
                ("missing", "没有译文，版本仍显示原文")
            } else {
                ("empty", "版本字段为空，请确认是否有意留空")
            };
            issues.push(problem(code, msg, range, "text"))
        }
        if target.stale {
            stale += 1;
            issues.push(problem("stale", "原文或术语已更新", range, "text"));
        }
        for s in &target.issues {
            if !matches!(
                s.as_str(),
                "手填版本值已保护" | "译文为空" | "原文或相关术语已改"
            ) {
                issues.push(problem("translation", s, range, "text"))
            }
        }
        if target.status == "manual" {
            manual += 1
        }
        if target.status == "review" && issues.is_empty() {
            issues.push(problem("proof", "译文待校对", range, "text"))
        }
        add_findings(&mut issues, findings.get(c.id.as_str()));
        let retry = !locked && (empty || target.stale) && p.language.source != lang;
        pending += usize::from(retry);
        let mut voice_state = "";
        if voice && dub::cue(c) {
            if let Some(e) = takes.get(c.id.as_str()) {
                let offline = e
                    .take
                    .parts
                    .iter()
                    .any(|q| !p.asset(&q.asset).is_ok_and(|a| a.online()));
                let note = if offline {
                    "录音离线，请重新定位"
                } else if e.take.mix.muted {
                    "录音已静音，请确认"
                } else if !e.issue.is_empty() {
                    e.issue
                } else {
                    e.note
                };
                voice_state = if note.is_empty() { "ready" } else { "review" };
                if !note.is_empty() {
                    issues.push(problem("voice", note, range, "dub"))
                }
            } else {
                voice_state = if empty { "waiting" } else { "missing" };
                issues.push(problem(
                    "voice_missing",
                    if empty {
                        "待译文完成后配音"
                    } else {
                        "缺少配音"
                    },
                    range,
                    "dub",
                ));
            }
            if voice_state != "ready" {
                dub_pending += 1
            }
        }
        checks += usize::from(!issues.is_empty());
        items.push(
            json!({"id":c.id,"role":role(c),"range":range,"field":c.param,"source":c.text,
            "text":target.text,"state":target.status,"locked":locked,"retry":retry,
            "manualOnly":p.protected(c),"voice":voice_state,"issues":issues}),
        );
    }
    // An indexed reading isn't a layer, so do not send it to translation
    // until the author selects the exact reading in the language panel.
    for c in p.clips.iter().filter(|c| c.catalog.is_some() && !c.hidden) {
        let cat = crate::text_index::query(p, &c.id, "", None)?;
        for item in cat["ops"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["existing"] != true)
        {
            let range = [num(item, "start", c.start), num(item, "end", c.end())];
            items.push(json!({"id":c.id,"role":"index","field":item["param"],"range":range,
                "source":item["original"],"text":"","state":"indexed","locked":true,"voice":"",
                "retry":false,"issues":[problem("indexed","已识读，还未加入语言列表",range,"index")]}));
            indexed += 1;
            checks += 1;
        }
    }
    let mut graphics = 0;
    for c in &p.clips {
        let Some(slot) = c.slot.as_ref().filter(|s| s.role == "mark" && c.len > 0) else {
            continue;
        };
        let Some(key) = value(p, c, &lang) else {
            continue;
        };
        let range = [c.start, c.end()];
        let mut issues = Vec::new();
        let after = match resolve(p, key) {
            Ok(id) => Some(id),
            Err(e) => {
                issues.push(problem("image_missing", &e.to_string(), range, "graphic"));
                None
            }
        };
        if c.hidden || slot.suppressed || c.val("opacity", c.start) == 0. {
            issues.push(problem(
                "image_hidden",
                "请检查图形的可见范围",
                range,
                "graphic",
            ));
        }
        add_findings(&mut issues, findings.get(c.id.as_str()));
        graphics += 1;
        checks += usize::from(!issues.is_empty());
        items.push(
            json!({"id":c.id,"role":"graphic","range":range,"field":c.param,
            "sourceAsset":slot.replacement,"asset":after,
            "source":if slot.replacement.is_empty() {"原片图形"}else{"主版本图片"},
            "text":match after {Some("")=>"原片图形",Some(_)=>"版本图片",None=>"素材不可用"},
            "state":if after.is_some() {"assigned"}else{"unavailable"},
            "locked":true,"retry":false,"manualOnly":p.protected(c),"voice":"","issues":issues}),
        );
    }
    items.sort_by_key(|r| r["range"][0].as_i64());
    let all = items.len();
    let filter = args["filter"].as_str().unwrap_or("all");
    ensure!(
        matches!(
            filter,
            "all" | "issues" | "retry" | "voice" | "screen" | "speech" | "graphic"
        ),
        "请选择审阅范围"
    );
    items.retain(|x| match filter {
        "issues" => x["issues"].as_array().is_some_and(|v| !v.is_empty()),
        "retry" => x["retry"] == true,
        "voice" => matches!(x["voice"].as_str(), Some("waiting" | "review" | "missing")),
        "speech" => x["role"] == "speech",
        "graphic" => x["role"] == "graphic",
        "screen" => x["role"] != "speech" && x["role"] != "graphic",
        _ => true,
    });
    let total = items.len();
    let offset = args
        .get("offset")
        .map_or(Ok(0), |v| v.as_u64().context("请输入非负位置"))? as usize;
    let items = items
        .into_iter()
        .skip(offset)
        .take(limit)
        .collect::<Vec<_>>();
    Ok(
        json!({"base":p.revision,"locale":lang,"version":index.map(|i|i+1),"voice":voice,
        "summary":{"all":all,"issues":checks,"missing":missing,"stale":stale,"captions":captions,
            "manual":manual,"retry":pending,"indexed":indexed,"voice":dub_pending,"graphics":graphics},
        "offset":offset,"total":total,"items":items,"other":other,
        "scope":"current_timeline","nested":!p.reels.is_empty()}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_translation_and_voice_only_retry_the_unfinished_rows() -> Result<()> {
        let mut p = Project::new("coast", 640, 360, 24);
        let a = p.push(p.title("caption", "等一等", 0, 48));
        let b = p.push(p.title("caption", "潮来了", 52, 48));
        let locale = "en-US";
        let req = Request {
            locale: locale.into(),
            ..Default::default()
        };
        let sheet = plan(&p, &req)?;
        let (results, errors) = sheet.decode(0, r#"{"rows":[[1,"Wait."]]}"#)?;
        assert_eq!((results.len(), errors.len()), (1, 1));
        let mut done = BTreeSet::new();
        for (id, s) in results {
            let (ids, _) = put(
                &mut p,
                Update {
                    id: &id,
                    lang: locale,
                    text: &s,
                    machine: true,
                    locked: false,
                    approved: false,
                },
            )?;
            done.extend(ids);
        }
        assert_eq!(sheet.remaining(&done), [b.as_str()]);
        let retry = plan(
            &p,
            &Request {
                ids: vec![b.clone()],
                retry: true,
                ..req
            },
        )?;
        assert_eq!(retry.total, 1);
        assert!(!retry.summary().to_string().contains("等一等"));
        put(
            &mut p,
            Update {
                id: &b,
                lang: locale,
                text: "The tide.",
                machine: true,
                locked: false,
                approved: false,
            },
        )?;

        // Use a local recording as the audio test signal; no TTS provider.
        let audio = crate::media::probe(std::path::Path::new("sample/潮声.wav"))?;
        let asset = audio.id.clone();
        p.assets.push(audio);
        let job = |id: &str, to_ms: i64| dub::Job {
            locale: locale.into(),
            ids: vec![id.into()],
            kind: "file".into(),
            asset: asset.clone(),
            to_ms,
            ..Default::default()
        };
        let apply = |p: &mut Project, jobs| -> Result<Value> {
            let entries = dub::plan(p, &dub::Request { jobs }, "")?;
            dub::build(
                p,
                entries,
                std::path::Path::new(".ai-work/studio-tests/dub"),
                |_, _| panic!("offline sample"),
                |_, _| Ok(()),
            )
        };
        let first = apply(&mut p, vec![job(&a, 900), job(&b, 8)])?;
        assert_eq!(first["written"], 1);
        assert_eq!(first["pending"][0]["id"], b);
        let original = dub::take(p.clip(&a)?, locale).unwrap().stamp.clone();
        let again = apply(&mut p, vec![job(&b, 800)])?;
        assert_eq!(again["pending"], json!([]));
        assert_eq!(dub::take(p.clip(&a)?, locale).unwrap().stamp, original);
        assert_eq!(dub::layout(&p, locale).len(), 2);
        put(
            &mut p,
            Update {
                id: &b,
                lang: locale,
                text: "Waves.",
                machine: false,
                locked: true,
                approved: true,
            },
        )?;
        let audit = inspect(&p, &json!({"locale":locale,"filter":"voice"}))?;
        assert!(
            audit["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["id"] == b && i["voice"] == "review")
        );
        Ok(())
    }
    #[test]
    fn review_finds_unbound_screen_and_missing_voice_without_unlocking_a_shared_field() -> Result<()>
    {
        let mut p = Project::load(std::path::Path::new("sample/海岸手记/headlines.fw"))?;
        let name = "en-US";
        let mut cap = p.title("caption", "Who saw the tide?", 24, 12);
        cap.param = "line".into();
        let id = p.push(cap);
        let mut protected = p.title("caption", "PRIVATE", 62, 11);
        protected.manual_only = true;
        protected.param = "frozen".into();
        p.push(protected);
        let mut peer = p.title("caption", "PUBLIC", 76, 11);
        peer.param = "frozen".into();
        p.push(peer);
        let index = row(&p, name).unwrap();
        p.variants[index].remove("title_1");
        let args = json!({"locale":name,"voice":true});
        let a = inspect(&p, &args)?;
        assert_eq!(a["summary"]["manual"], 3);
        assert_eq!(a["summary"]["missing"], 4);
        assert_eq!(a["summary"]["retry"], 2);
        assert_eq!(a["summary"]["voice"], 3);
        let request = Request {
            locale: name.into(),
            retry: true,
            ..Default::default()
        };
        let plan = plan(&p, &request)?;
        assert_eq!(plan.total, 2);
        assert!(!plan.summary().to_string().contains("PRIVATE"));
        put(
            &mut p,
            Update {
                id: &id,
                lang: name,
                text: "Who?",
                machine: false,
                locked: true,
                approved: true,
            },
        )?;
        let b = inspect(&p, &args)?;
        assert_eq!(b["summary"]["retry"], 1);
        let line = b["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .unwrap();
        assert_eq!(line["state"], "approved");
        assert_eq!(line["voice"], "missing");
        assert_eq!(line["locked"], true);
        let version = row(&p, name).unwrap();
        p.variants[version].insert("line".into(), "a very long subtitle ".repeat(32));
        let result = inspect(&p, &args)?;
        assert!(result["items"].as_array().unwrap().iter().any(|r| {
            r["id"] == id
                && r["issues"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s["code"] == "translation")
        }));
        Ok(())
    }
}
