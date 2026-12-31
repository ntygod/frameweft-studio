//! Output-timeline quality checks for the editor, automation and export.
//! Measured gaps and a sampled typography warning are different evidence:
//! sampled frames never imply a continuous failure between two observations.
use crate::{
    model::{Clip, Map, Project},
    ranges::{self, Span},
    retime::{Exposure, exposure},
};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub code: &'static str,
    pub level: &'static str,
    pub action: &'static str,
    /// Always selectable in the containing project. The full instance path
    /// identifies the inner member even when a reel is used more than once.
    pub clip: String,
    pub path: Vec<String>,
    pub subject: String,
    pub message: String,
    pub ranges: Vec<Span>,
}
#[derive(Serialize)]
pub struct Report {
    pub revision: String,
    pub frames: i64,
    pub warnings: Vec<String>,
    pub findings: Vec<Finding>,
}

impl Report {
    // Never expose file names, raw decoder diagnostics or arbitrary note
    // strings outside the editor. Each item denotes one continuous visit.
    pub fn page(&self, offset: usize) -> serde_json::Value {
        use serde_json::json;
        let mut items = vec![];
        let mut n = 0;
        for f in &self.findings {
            for i in 0..f.ranges.len().max(1) {
                if n >= offset && items.len() < 64 {
                    let message = if f.level == "error" {
                        ""
                    } else {
                        f.message.as_str()
                    };
                    items.push(
                        json!({"clip":f.clip,"path":f.path,"code":f.code,"level":f.level,
                        "range":f.ranges.get(i),"message":message,"action":f.action}),
                    );
                }
                n += 1;
            }
        }
        json!({"revision":self.revision,"frames":self.frames,"total":n,"offset":offset,"items":items})
    }
}
impl Finding {
    pub fn warning(&self) -> String {
        let count: i64 = self.ranges.iter().map(|[l, r]| r - l).sum();
        let prefix = match self.ranges.first() {
            Some([t, _])
                if matches!(
                    self.code,
                    "track_gap" | "track_weak" | "plate_gap" | "plate_weak"
                ) =>
            {
                let runs = self.ranges.len();
                if runs > 1 {
                    format!("第 {t} 帧起 · {runs} 段共 {count} 帧")
                } else {
                    format!("第 {t} 帧起共 {count} 帧")
                }
            }
            Some([t, _]) => format!("第 {t} 帧 · "),
            None => String::new(),
        };
        let mut s = format!("{prefix}{}", self.message);
        if !self.subject.is_empty() {
            s.push_str(" · ");
            s.push_str(&self.subject)
        }
        s
    }
    pub fn in_window(&self, first: i64, end: i64) -> Option<Self> {
        let mut out = self.clone();
        out.ranges = ranges::intersect(&self.ranges, &[[first, end]]);
        (!out.ranges.is_empty()).then_some(out)
    }
    fn global(
        code: &'static str,
        level: &'static str,
        action: &'static str,
        message: String,
    ) -> Self {
        Self {
            code,
            level,
            action,
            message,
            subject: String::new(),
            clip: String::new(),
            path: vec![],
            ranges: vec![],
        }
    }
}

pub fn inspect(p: &Project) -> Report {
    report(p, vec![])
}

pub fn version(p: &Project, row: &Map) -> Report {
    let (draft, notes) = crate::template::project_version(p, row, true);
    report(&draft, notes)
}

fn report(p: &Project, notes: Vec<String>) -> Report {
    let mut findings: Vec<_> = notes
        .into_iter()
        .map(|s| Finding::global("version", "review", "versions", s))
        .collect();
    match crate::encode::inputs(p) {
        Ok(ids) => {
            for a in &p.assets {
                if ids.contains(&a.id) && (!a.online() || a.preview) {
                    let mut item =
                        Finding::global("offline", "error", "media", "原片离线或已变化".into());
                    item.subject = a.name.clone();
                    if let Some(c) = p.clips.iter().find(|c| !c.hidden && c.uses_asset(&a.id)) {
                        item.clip = c.id.clone();
                        item.path.push(c.id.clone());
                        item.ranges = c.visible_ranges();
                    }
                    findings.push(item)
                }
            }
        }
        Err(e) => findings.push(Finding::global("source", "error", "media", e.to_string())),
    }
    if p.duration() == 0 {
        findings.push(Finding::global(
            "empty",
            "error",
            "media",
            "时间线为空".into(),
        ))
    }
    collect(p, &mut findings);
    findings.sort_by_key(|q| q.ranges.first().map(|r| r[0]).unwrap_or(-1));
    let warnings = findings
        .iter()
        .filter(|q| q.level != "info")
        .map(Finding::warning)
        .collect();
    Report {
        revision: p.revision.clone(),
        frames: p.duration(),
        warnings,
        findings,
    }
}

fn name(p: &Project, c: &Clip) -> String {
    if let Some(a) = c.decal().and_then(|id| p.asset(id).ok()) {
        return a.name.clone();
    }
    if let Some(s) = [&c.text, &c.original, &c.param]
        .into_iter()
        .find(|s| !s.trim().is_empty())
    {
        return s.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    if let Ok(r) = p.content(c) {
        return r.name.clone();
    }
    p.asset(&c.asset)
        .map_or_else(|_| c.id.clone(), |a| a.name.clone())
}

struct Visibility {
    action: &'static str,
    matched: Vec<Span>,
    lost: Vec<Span>,
    weak: Vec<Span>,
}
fn visibility(c: &Clip) -> Visibility {
    fn result<T>(c: &Clip, shown: Exposure<'_, T>, action: &'static str) -> Visibility {
        let active = c.visible_ranges();
        Visibility {
            action,
            matched: ranges::subtract(&active, &shown.lost),
            lost: ranges::intersect(&active, &shown.lost),
            weak: shown.review,
        }
    }
    if let Some(a) = &c.plane {
        result(
            c,
            exposure(c, &a.frames, |h| h.f, |h| h.score < crate::plane::MIN_SCORE),
            "plane",
        )
    } else if let Some(a) = &c.type_track {
        result(
            c,
            exposure(c, a, |h| h.f, |h| h.score < crate::inscription::MIN_SCORE),
            "type",
        )
    } else if let Some(a) = &c.rig {
        result(
            c,
            exposure(
                c,
                &a.frames,
                |h| h.f,
                |h| h.score < crate::motion::MIN_SCORE,
            ),
            "motion",
        )
    } else {
        Visibility {
            action: "",
            matched: c.visible_ranges(),
            lost: vec![],
            weak: vec![],
        }
    }
}

/// Half-open output ranges where a tracked layer can change the picture.
pub fn matched_ranges(c: &Clip) -> Vec<[i64; 2]> {
    visibility(c).matched
}

struct Layer<'a> {
    p: &'a Project,
    c: &'a Clip,
    out: &'a mut Vec<Finding>,
}
impl Layer<'_> {
    fn add(
        &mut self,
        code: &'static str,
        level: &'static str,
        action: &'static str,
        message: impl Into<String>,
        ranges: Vec<Span>,
    ) {
        if ranges.is_empty() {
            return;
        }
        self.out.push(Finding {
            code,
            level,
            action,
            subject: name(self.p, self.c),
            message: message.into(),
            clip: self.c.id.clone(),
            path: vec![self.c.id.clone()],
            ranges,
        });
    }
    fn tracking(&mut self) -> Vec<Span> {
        let c = self.c;
        let Visibility {
            action,
            matched: valid,
            lost,
            weak,
        } = visibility(c);
        let (absent, review) = match action {
            "plane" => ("未改动 · 透视贴合", "需复核 · 透视贴合"),
            "motion" => ("无跟踪，已透明", "建议复核轮廓"),
            _ => ("未改动 · 画面改字", "需复核 · 画面改字"),
        };
        self.add("track_gap", "warning", action, absent, lost);
        self.add("track_weak", "review", action, review, weak);
        if c.shield.is_some() {
            self.add(
                "shield_stale",
                "warning",
                if crate::shield::supported(c) { "shield" } else { "slot" },
                "原片、时间或贴合位置已变化，部分前景保护暂停，请重新核对",
                crate::shield::stale(self.p,c),
            );
        }
        if let Some(s) = c.slot.as_ref()
            && let Some(plate) = s.bottom.as_ref()
            && let Ok(layer) = crate::template::plate_layer(self.p, c)
        {
            self.plate(plate.coverage(&layer), "backgroundPlate", &valid);
        } else if let Some(s) = c.slot.as_ref()
            && let Some(layer) = s.recovered()
            && layer.needs_review()
            && (s.suppressed || !s.replacement.is_empty() || s.dock.is_some()
                || c.x != 0. || c.y != 0. || c.scale != 1. || c.angle != 0.
                || c.opacity != 1. || c.fade_in > 0 || c.fade_out > 0 || !c.keys.is_empty())
        {
            self.add(
                "mark_estimated",
                "review",
                "unmix",
                "图形含难以反推的像素，请对比底图与原片，核对残边",
                valid.clone(),
            );
        } else if let Some(s) = c.slot.as_ref()
            && s.rectangular() == Some(true)
            && (s.suppressed || !s.replacement.is_empty())
            && c.clean_frame.is_none()
            && c.clean_other.is_none()
        {
            self.add(
                "plate_estimated",
                "info",
                "slot",
                "图形下方由周围像素补绘，请对比边缘和背景线条",
                valid.clone(),
            );
        }
        if let Some(l) = &c.lift
            && l.mode != "copy"
        {
            self.plate(l.coverage(c), "lift", &valid);
        }
        valid
    }
    fn plate(&mut self, book: crate::lift::Coverage, action: &'static str, valid: &[Span]) {
        self.add(
            "plate_gap",
            "warning",
            action,
            "缺少可用底图",
            ranges::intersect(valid, &book.lost),
        );
        self.add(
            "plate_weak",
            "review",
            action,
            "底图对齐不稳定",
            book.review,
        );
        if book.painted > 0 {
            let pct = book.painted as f64 * 100. / (book.seen + book.painted) as f64;
            self.add(
                "plate_estimated",
                "info",
                action,
                format!("底图采样区约 {pct:.1}% 由补绘生成"),
                book.applied,
            );
        }
    }
    fn inspect(&mut self) {
        let (p, c) = (self.p, self.c);
        let valid = self.tracking();
        if c.lettering() && c.decal().is_none() && !c.text.is_empty() && !valid.is_empty() {
            if crate::compose::enabled(c) {
                self.typography(&valid);
            } else {
                match crate::letters::fitted(c) {
                    Ok(px) if px < c.size * 0.8 => self.add(
                        "small_type",
                        "review",
                        "text",
                        format!("文字已缩至 {px:.0} px"),
                        valid.clone(),
                    ),
                    Err(e) => self.add("type_error", "error", "text", e.to_string(), valid.clone()),
                    _ => {}
                }
            }
            if c.kind == "caption"
                && crate::captiming::units(&c.text) * p.rate().hz() / c.len as f64 > 9.4
            {
                self.add(
                    "reading_speed",
                    "review",
                    "caption",
                    "字幕阅读时间较短",
                    valid.clone(),
                );
            }
        }
        if c.kind != "patch"
            && c.kind != "audio"
            && (c.x < 0. || c.y < 0. || c.x > p.width as f64 || c.y > p.height as f64)
            && !c.keys.contains_key("x")
            && !c.keys.contains_key("y")
        {
            self.add("offscreen", "review", "position", "图层中心在画外", valid);
        }
    }

    fn typography(&mut self, valid: &[Span]) {
        let (p, c) = (self.p, self.c);
        let mid = c.start + c.len / 2;
        let center = valid
            .iter()
            .map(|[l, r]| mid.clamp(*l, *r - 1))
            .min_by_key(|t| t.abs_diff(mid))
            .unwrap();
        if let Some((size, notes)) = crate::compose::safe_layout(c, (p.width, p.height)) {
            if notes.is_empty() && size < c.size * c.slot.as_ref().map_or(0.8, |s| s.min_scale) {
                self.add(
                    "small_type",
                    "review",
                    "text",
                    format!("文字已缩至 {size:.0} px"),
                    valid.to_vec(),
                );
            }
            for note in notes {
                self.add("layout", "review", "text", note, valid.to_vec())
            }
            return;
        }
        let mut times = vec![center];
        if c.kind == "patch" || !c.keys.is_empty() || c.cue.is_some() {
            times.extend([valid[0][0], valid.last().unwrap()[1] - 1]);
            if c.slot.as_ref().is_some_and(|s| !s.group.is_empty()) {
                if let Some(cue) = &c.cue {
                    times.extend(cue.keys.iter().step_by(cue.keys.len().div_ceil(24).max(1))
                        .map(|k| c.timeline(k.f)));
                }
                for curve in c.keys.values() {
                    times.extend(curve.iter().step_by(curve.len().div_ceil(12).max(1))
                        .map(|k| c.timeline(k.0)));
                }
            }
        }
        times.sort_unstable();
        times.dedup();
        let mut notes = std::collections::BTreeMap::<(_, String), Vec<Span>>::new();
        for t in times.into_iter().filter(|&t| c.applies(t)) {
            let mut note = |code: &'static str, s: String| {
                ranges::push(notes.entry((code, s)).or_default(), [t, t + 1])
            };
            match crate::compose::summary(p, c, t) {
                Ok(info) => {
                    for s in info["notes"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.as_str())
                    {
                        note("layout", s.into());
                    }
                    if let Some(size) = info["size"].as_f64()
                        && size < c.size * c.slot.as_ref().map_or(0.8, |s| s.min_scale)
                        && info["notes"].as_array().is_none_or(Vec::is_empty)
                    {
                        note("small_type", format!("文字已缩至 {size:.0} px"));
                    }
                }
                Err(e) => note("type_error", e.to_string()),
            }
        }
        for ((code, s), ranges) in notes {
            self.add(
                code,
                if code == "type_error" {
                    "error"
                } else {
                    "review"
                },
                "text",
                s,
                ranges,
            );
        }
    }
}

/// A grouped trial checks only the affected layers, including sampled cue
/// keys. Its warnings are local to the editor and link back to actual frames.
pub fn layout_checks(p: &Project, id: &str) -> Vec<serde_json::Value> {
    let Ok(anchor) = p.clip(id) else { return vec![] };
    let Some(ref slot) = anchor.slot else { return vec![] };
    let mut out = vec![];
    for c in p.clips.iter().filter(|c| c.parent == anchor.parent && !c.hidden &&
        c.slot.as_ref().is_some_and(|s| !s.suppressed && s.group == slot.group)) {
        Layer {p,c,out:&mut out}.inspect();
    }
    out.iter().filter(|f| f.level != "info").flat_map(|f| f.ranges.iter()
        .map(move |r| serde_json::json!({"at":r[0],"label":format!("{} · {}",f.subject,f.message)})))
        .take(48).collect()
}

pub(crate) fn selected(p: &Project, ids: &std::collections::BTreeSet<&str>) -> Vec<Finding> {
    let mut out = vec![];
    for c in p.clips.iter().filter(|c| ids.contains(c.id.as_str())) {
        Layer { p, c, out: &mut out }.inspect()
    }
    out
}

pub(crate) fn tracking(p: &Project, c: &Clip) -> Vec<Finding> {
    let mut out = vec![];
    Layer {
        p,
        c,
        out: &mut out,
    }
    .tracking();
    out
}

fn collect(p: &Project, out: &mut Vec<Finding>) {
    let mut captions = vec![];
    let hidden: std::collections::HashSet<_> = p
        .clips
        .iter()
        .filter(|c| c.hidden)
        .map(|c| c.id.as_str())
        .collect();
    for c in &p.clips {
        if c.hidden || c.len < 1 || hidden.contains(c.parent.as_str()) {
            continue;
        }
        let mut layer = Layer { p, c, out };
        layer.inspect();
        if c.kind == "caption" && !c.text.is_empty() {
            captions.extend(c.visible_ranges().into_iter().map(|span| (span, c)));
        }
        if c.nested() {
            match p.materialize(c, None) {
                Ok(inner) => {
                    let mut nested = vec![];
                    collect(&inner, &mut nested);
                    let visible = c.visible_ranges();
                    for mut item in nested {
                        let spans = ranges::union(
                            item.ranges
                                .iter()
                                .flat_map(|[l, r]| c.visits(*l as f64 - 0.5, *r as f64 - 0.5))
                                .collect(),
                        );
                        item.ranges = ranges::intersect(&spans, &visible);
                        if item.ranges.is_empty() {
                            continue;
                        }
                        item.clip = c.id.clone();
                        item.path.insert(0, c.id.clone());
                        item.subject = format!("{} / {}", name(p, c), item.subject);
                        item.action = "sequence";
                        out.push(item);
                    }
                }
                Err(e) => layer.add(
                    "sequence",
                    "error",
                    "sequence",
                    e.to_string(),
                    c.visible_ranges(),
                ),
            }
        }
    }
    // Of all previously started cues the furthest end covers the full
    // intersection with this cue. No pairwise caption comparisons.
    captions.sort_by_key(|(span, _)| span[0]);
    let mut until = 0;
    for ([l, r], c) in captions {
        if l < until {
            Layer { p, c, out }.add(
                "overlap",
                "warning",
                "caption",
                "字幕重叠",
                vec![[l, r.min(until)]],
            );
        }
        until = until.max(r);
    }
    for event in crate::dub::layout(p, crate::dub::active(p)) {
        if event.take.mix.muted {
            continue;
        }
        for (s, level) in [(event.issue, "warning"), (event.note, "review")] {
            if !s.is_empty() {
                Layer {
                    p,
                    c: event.cue,
                    out,
                }
                .add(
                    "dub",
                    level,
                    "dub",
                    format!("配音 · {s}"),
                    event.cue.visible_ranges(),
                );
            }
        }
    }
}
