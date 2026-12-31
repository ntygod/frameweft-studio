//! Constellation matching in source UV and half-open timeline intervals.
//! Geometry can propose a text location offline but cannot claim to have read it.
use super::*;
use std::{collections::VecDeque, sync::Mutex};

pub(super) struct Candidate {
    pub key: String,
    pub role: String,
    pub name: String,
    pub rect: Rect,
    pub span: [i64; 2],
    pub at: i64,
    pub layer: Option<String>,
    pub operation: Option<Arc<Value>>,
    pub blocked: String,
    pub saved: Option<String>,
    alias: String,
    pub uncertain: bool,
    field: String,
    motion: [f64; 2],
    group: String,
    ink: String,
    edge: Vec<f32>,
}
pub(super) struct Pick {
    pub hit: Option<usize>,
    pub choices: Vec<(usize, f64)>,
    pub problem: String,
    pub fixed: bool,
    pub confidence: f64,
    pub margin: f64,
}
pub(super) struct Plan {
    pub root: String,
    pub range: [i64; 2],
    pub series: String,
    pub choices: Vec<Candidate>,
    pub rows: Vec<Pick>,
    pub display: [i64; 2],
    pub fit: [f64; 4],
    pub issue: String,
}
fn center(r: Rect) -> [f64; 2] {
    [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]
}
pub(super) fn descriptor(im: &image::RgbaImage, r: Rect) -> Vec<f32> {
    // Histograms of gradient direction and edge mass, not a thumbnail. No
    // raw colour samples survive. Contrast-normalisation tolerates relighting.
    let (w, h) = im.dimensions();
    if w < 8 || h < 8 {
        return vec![];
    }
    let mut hist = vec![0f32; 16];
    let luma = |x, y| {
        let [a, b, c, _] = im.get_pixel(x, y).0;
        a as f32 * 0.25 + b as f32 * 0.625 + c as f32 * 0.125
    };
    for j in 0..24 {
        for i in 0..48 {
            let u = (i as f64 + 0.5) / 48.;
            let v = (j as f64 + 0.5) / 24.;
            let x = (((r[0] + r[2] * u) * w as f64) as u32).clamp(1, w - 2);
            let y = (((r[1] + r[3] * v) * h as f64) as u32).clamp(1, h - 2);
            let gx = luma(x + 1, y) - luma(x - 1, y);
            let gy = luma(x, y + 1) - luma(x, y - 1);
            let mag = (gx.hypot(gy) - 14.).max(0.);
            if mag == 0. {
                continue;
            }
            let k = (gy.atan2(gx) * 8. / std::f32::consts::PI).round() as i32;
            hist[k.rem_euclid(8) as usize] += mag;
            hist[8 + i / 12] += mag;
            hist[12 + j / 6] += mag;
        }
    }
    let sum = hist.iter().sum::<f32>();
    if sum < 300. {
        return vec![];
    }
    for x in &mut hist {
        *x = (*x / sum).sqrt()
    }
    hist
}
fn intersect(a: [i64; 2], b: [i64; 2]) -> i64 {
    (a[1].min(b[1]) - a[0].max(b[0])).max(0)
}
fn length(a: [i64; 2]) -> i64 {
    (a[1] - a[0]).max(1)
}
fn mid(a: [i64; 2]) -> f64 {
    (a[0] + a[1]) as f64 * 0.5
}
fn same(a: Rect, b: Rect) -> bool {
    let overlap = (0..2)
        .map(|k| ((a[k] + a[k + 2]).min(b[k] + b[k + 2]) - a[k].max(b[k])).max(0.))
        .product::<f64>();
    overlap > 0.6 * (a[2] * a[3]).min(b[2] * b[3])
}
impl Candidate {
    pub(super) fn block_for(&self, m: &Layer) -> &str {
        // A matte may extend past the edit or be locked. Sampling only its
        // intersection never changes its layer or extends the edited range.
        if m.reference_only && m.role == "subject" && self.layer.is_some() {
            ""
        } else {
            &self.blocked
        }
    }
}
fn piece(p: &Project, c: &Clip) -> String {
    if p.protected(c) {
        "已锁定图层或轨道".into()
    } else if c.lettering()
        && p.variants.iter().filter_map(|v| v.get("name")).any(|name| {
            let state = crate::multilingual::state(p, c, name);
            state.locked || state.approved
        })
    {
        "已有锁定或确认的译文".into()
    } else {
        String::new()
    }
}
pub(super) fn protected(p: &Project, c: &Clip) -> bool {
    !piece(p, c).is_empty()
}
struct Detection {
    key: String,
    // Keep a weak identity for the catalog in the cache key. This prevents
    // pointer reuse after a manual transcription without retaining its data.
    _catalog: Option<std::sync::Weak<crate::text_index::Catalog>>,
    rows: Arc<Vec<Arc<Value>>>,
    bytes: usize,
}
static CACHE: Mutex<VecDeque<Detection>> = Mutex::new(VecDeque::new());
pub(crate) fn clear() {
    CACHE.lock().unwrap().clear();
    EDGES.lock().unwrap().clear();
    REGIONS.lock().unwrap().clear();
}

fn detect(
    p: &Project,
    c: &Clip,
    [l, r]: [i64; 2],
    graphics: bool,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Arc<Vec<Arc<Value>>>> {
    let digest = crate::memo::visual(p, c, || progress(0.))?;
    let signature = object_hash(&(
        &digest,
        &c.id,
        c.catalog.as_ref().map(|v| Arc::as_ptr(v) as usize),
        c.start,
        c.len,
        c.offset,
        &c.warp,
        l,
        r,
        graphics,
        p.rate().hz(),
        p.width,
        p.height,
    ))?;
    if let Some(v) = CACHE.lock().unwrap().iter().find(|v| v.key == signature) {
        return Ok(v.rows.clone());
    }
    let mut cat = crate::reading::prepare(p, &c.id, l, r, false, |x| {
        progress(x * if graphics { 0.45 } else { 1. })
    })?;
    let mut list = Vec::new();
    for row in cat["ops"].as_array_mut().context("未找到图文候选")? {
        row["role"] = "text".into();
        row.as_object_mut().unwrap().remove("pending");
        list.push(Arc::new(row.clone()));
    }
    if graphics {
        let mut local = p.layer_view(&c.id);
        // This is a transient geometry pass, not a finished reader catalog.
        cat["reader"] = "geometry".into();
        cat["base"] = local.revision.clone().into();
        crate::text_index::attach(&mut local, &c.id, &cat)?;
        let mut scan =
            crate::blueprint::indexed(&local, &c.id, l, r, |x| progress(0.45 + x * 0.55))?;
        for row in scan["layers"].as_array_mut().context("未找到图形")? {
            if row["role"] != "text" {
                list.push(Arc::new(row.take()))
            }
        }
    }
    let bytes = serde_json::to_vec(&list)?.len() * 4;
    let rows = Arc::new(list);
    if bytes <= 32 << 20 {
        let mut cache = CACHE.lock().unwrap();
        while cache.len() >= 6 || cache.iter().map(|v| v.bytes).sum::<usize>() + bytes > 32 << 20 {
            cache.pop_front();
        }
        cache.push_back(Detection {
            _catalog: c.catalog.as_ref().map(Arc::downgrade),
            key: signature,
            rows: rows.clone(),
            bytes,
        });
    }
    Ok(rows)
}

fn add_row(
    all: &mut Vec<Candidate>,
    v: Arc<Value>,
    range: [i64; 2],
    from_index: bool,
) -> Result<()> {
    let span = [num(&v, "start", 0), num(&v, "end", 0)];
    if intersect(span, range) == 0 {
        return Ok(());
    }
    let role = match v["role"].as_str() {
        None | Some("text") => "print",
        Some(a) => a,
    };
    let rect: Rect = serde_json::from_value(v["rect"].clone())?;
    if !valid_rect(rect) {
        return Ok(());
    }
    let at = num(&v, "t", mid(span) as i64).clamp(span[0], span[1] - 1);
    let name = v["original"].as_str().unwrap_or("").to_owned();
    let key = format!("hit-{}", token(&object_hash(&(role, span, rect, &name))?));
    if all.iter().any(|q| {
        q.alias == key
            || q.role == role
                && intersect(q.span, span) * 2 >= length(q.span).min(length(span))
                && same(q.rect, rect)
    }) {
        return Ok(());
    }
    let ink = serde_json::from_value::<[u8; 3]>(v["ink"].clone())
        .map(|[a, b, c]| format!("#{a:02x}{b:02x}{c:02x}"))
        .unwrap_or_default();
    let motion = v["motion"]
        .as_array()
        .and_then(|a| {
            let first = serde_json::from_value::<Rect>(a.first()?[1].clone()).ok()?;
            let last = serde_json::from_value::<Rect>(a.last()?[1].clone()).ok()?;
            Some([last[0] - first[0], last[1] - first[1]])
        })
        .unwrap_or_default();
    all.push(Candidate {
        key,
        role: role.into(),
        uncertain: v["needsReview"] == true || role == "print" && name.is_empty(),
        field: if from_index {
            v["param"].as_str().unwrap_or("").into()
        } else {
            String::new()
        },
        name,
        at,
        rect,
        span,
        layer: None,
        saved: None,
        alias: String::new(),
        blocked: if span[0] < range[0] || span[1] > range[1] {
            "跨越所选时段".into()
        } else {
            String::new()
        },
        motion,
        group: v["group"].as_str().map_or(String::new(), token),
        ink,
        edge: vec![],
        operation: Some(v),
    });
    Ok(())
}

// A local box is an observation on the receiving shot. Only the short receipt
// travels to the binder. The rectangle, pixels and visit never enter Design.
static REGIONS: Mutex<VecDeque<(String, Arc<Value>)>> = Mutex::new(VecDeque::new());
fn reference_region(
    p: &Project,
    root: &Clip,
    shot: [i64; 2],
    role: &str,
    seed: &Region,
    mut check: impl FnMut() -> Result<()>,
) -> Result<Arc<Value>> {
    let (t, rect) = (seed.t, seed.rect);
    ensure!(
        matches!(role, "print" | "inset" | "mark")
            && valid_rect(rect)
            && t >= shot[0]
            && t < shot[1]
            && root.active(t),
        "请在所选原片和帧段内框选文字、画中画或图标"
    );
    let asset = p.asset(&root.asset)?;
    ensure!(
        rect[2] * asset.w as f64 >= 3. && rect[3] * asset.h as f64 >= 3.,
        "请把有效区域框得稍大些"
    );
    let digest = crate::memo::visual(p, root, &mut check)?;
    let key = object_hash(&(
        &root.id,
        digest,
        root.start,
        root.len,
        root.offset,
        &root.warp,
        p.rate().hz(),
        shot,
        t,
        rect,
        role,
    ))?;
    if let Some(v) = REGIONS.lock().unwrap().iter().find(|a| a.0 == key) {
        return Ok(v.1.clone());
    }
    let extent = if root.kind == "video" {
        let w = crate::locate::Window::scan(p, root, t, &mut check)?;
        w.resolve(p, root, (role != "inset").then_some(rect), &mut check)?
    } else {
        shot
    };
    let (a, b) = (extent[0].max(shot[0]), extent[1].min(shot[1]));
    ensure!(a <= t && t < b, "该处时段不明确，请调整取样帧");
    let [x, y, w, h] = rect;
    let mut row = json!({"start":a,"end":b,"role":role,"t":t,"rect":rect,"repair":"detail",
        "quad":[[x,y],[x+w,y],[x+w,y+h],[x,y+h]],"original":"","text":"","observations":1});
    if role == "mark" {
        // Contrast against the ring outside the mark, rather than taking the
        // central pixel, which is often transparent on badges and logos.
        let im = Media::default().source(p, root, t)?;
        let (iw, ih) = (im.width() as f64, im.height() as f64);
        let mut bins = BTreeMap::<[u8; 3], [u32; 5]>::new();
        for v in -8..56 {
            for u in -8..56 {
                let (i, j) = (
                    (x + w * (u as f64 + 0.5) / 48.) * iw,
                    (y + h * (v as f64 + 0.5) / 48.) * ih,
                );
                if i < 0. || j < 0. || i >= iw || j >= ih {
                    continue;
                }
                let [r, g, b, _] = im.get_pixel(i as u32, j as u32).0;
                let bin = bins.entry([r >> 4, g >> 4, b >> 4]).or_default();
                if (0..48).contains(&u) && (0..48).contains(&v) {
                    bin[0] += 1;
                    bin[2] += r as u32;
                    bin[3] += g as u32;
                    bin[4] += b as u32;
                } else {
                    bin[1] += 1
                }
            }
        }
        let best = bins
            .values()
            .filter(|v| v[0] > 0)
            .max_by_key(|v| v[0] as i64 - 2 * v[1] as i64)
            .context("未找到可用图标颜色")?;
        row["ink"] = json!([best[2] / best[0], best[3] / best[0], best[4] / best[0]]);
        row["fit"] = "inside".into();
    }
    let row = Arc::new(row);
    let mut lock = REGIONS.lock().unwrap();
    if lock.len() >= 256 {
        lock.pop_front();
    }
    lock.push_back((key, row.clone()));
    Ok(row)
}

fn regional_picks(
    p: &Project,
    root: &Clip,
    range: [i64; 2],
    d: &Design,
    ch: &Change,
    all: &mut Vec<Candidate>,
    mut check: impl FnMut() -> Result<()>,
) -> Result<BTreeMap<usize, String>> {
    let mut manual = BTreeMap::new();
    for (&index, seed) in &ch.regions {
        if ch.omit.contains(&index) {
            continue;
        }
        let m = d.layers.get(index).context("组合已变化，请重新选取")?;
        let row = reference_region(p, root, range, &m.role, seed, &mut check)?;
        let mut proposed = vec![];
        add_row(&mut proposed, row, range, false)?;
        let hit = proposed.pop().context("框选处未覆盖当前片段")?;
        // Never bypass a protected layer by drawing another box on top of it.
        let matching = all.iter().position(|q| {
            q.role == hit.role
                && (q.alias == hit.key
                    || q.key == hit.key
                    || (q.span[0] <= seed.t
                        && seed.t < q.span[1]
                        && same(q.rect, hit.rect)
                        && (q.layer.is_some()
                            || ratio(q.rect[2] * q.rect[3], hit.rect[2] * hit.rect[3]) < 0.6)))
        });
        let j = if let Some(j) = matching {
            // An editable layer or an indexed transcription wins over a bare
            // rectangle. Allow correcting an unrecognised geometry candidate.
            if all[j].layer.is_none()
                && all[j].name.is_empty()
                && !manual.values().any(|k| k == &all[j].key)
            {
                all[j] = hit;
            }
            j
        } else {
            all.push(hit);
            all.len() - 1
        };
        manual.insert(index, all[j].key.clone());
    }
    Ok(manual)
}
fn candidates(
    p: &Project,
    root: &Clip,
    range: [i64; 2],
    series: &str,
    d: &Design,
    ch: &Change,
    manual: &mut BTreeMap<usize, String>,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Vec<Candidate>> {
    let mut all = Vec::new();
    let wants = |r: &str| d.layers.iter().any(|q| q.role == r);
    for c in &p.clips {
        if !driven(c) || !wants(role(c)) || footage(p, c).is_none_or(|v| v.id != root.id) {
            continue;
        }
        for [mut start, mut end] in c.visible_ranges() {
            if ch.scope == Scope::Pass {
                start = start.max(range[0]);
                end = end.min(range[1]);
            }
            let span = [start, end];
            if intersect(span, range) == 0 {
                continue;
            }
            let at = (start + end) / 2;
            let mut blocked = piece(p, c);
            if start < range[0]
                || end > range[1]
                || (c.start < range[0] || c.end() > range[1]) && ch.scope != Scope::Pass
            {
                blocked = "图层超出指定范围".into()
            }
            let saved = c
                .placed
                .as_ref()
                .filter(|q| q.series == series)
                .map(|q| q.row.clone());
            let name = if c.original.is_empty() {
                &c.text
            } else {
                &c.original
            };
            all.push(Candidate {
                key: format!("layer-{}-{}", c.id, start),
                role: role(c).into(),
                name: name.clone(),
                rect: c.region(at),
                span,
                at,
                layer: Some(c.id.clone()),
                operation: None,
                blocked,
                saved,
                alias: c
                    .placed
                    .as_ref()
                    .map(|r| r.evidence.clone())
                    .unwrap_or_default(),
                uncertain: false,
                field: c.param.clone(),
                group: group(c),
                motion: movement(c),
                ink: c.ink_color.clone(),
                edge: vec![],
            });
        }
    }
    // Prefer the actual authored layer over an overlapping catalog row.
    if wants("print") && root.catalog.is_some() {
        let index = crate::text_index::query(p, &root.id, "", None)?;
        for row in index["ops"].as_array().into_iter().flatten() {
            add_row(&mut all, Arc::new(row.clone()), range, true)?;
        }
    }
    let search = d.layers.iter().enumerate().any(|(i, m)| {
        if ch.omit.contains(&i) || !m.needs_match() || ch.regions.contains_key(&i) {
            return false;
        }
        !ch.anchors.get(&i).is_some_and(|k| {
            !k.is_empty()
                && all
                    .iter()
                    .any(|c| c.role == m.role && (c.key == *k || c.alias == *k))
        })
    });
    if ch.discover && root.kind == "video" && search {
        let graphics = wants("inset") || wants("mark") || wants("shot");
        for v in detect(p, root, range, graphics, |f| progress(f * 0.87))?.iter() {
            if wants(match v["role"].as_str() {
                Some("text") => "print",
                Some(k) => k,
                None => "",
            }) {
                add_row(&mut all, v.clone(), range, false)?;
            }
        }
    }
    *manual = regional_picks(p, root, range, d, ch, &mut all, || progress(0.875))?;
    // Content descriptors only for plausible finalists. Reuse decoded frames
    // between layers, never run a full source scan in response to a click.
    let mut rank = BTreeSet::new();
    for m in d
        .layers
        .iter()
        .filter(|l| l.needs_match() && !l.edge.is_empty())
    {
        let mut tmp = all
            .iter()
            .enumerate()
            .filter(|(_, c)| c.role == m.role)
            .map(|(j, c)| (j, unary(m, c)))
            .collect::<Vec<_>>();
        tmp.sort_by(|a, b| b.1.total_cmp(&a.1));
        rank.extend(tmp.iter().take(8).map(|(j, _)| (all[*j].at, *j)));
    }
    let digest = if rank.is_empty() {
        String::new()
    } else {
        crate::memo::visual(p, root, || progress(0.88))?
    };
    let mut media = Media::default();
    for (at, j) in rank.into_iter().take(48) {
        progress(0.88)?;
        let item = &mut all[j];
        let key = object_hash(&(
            &root.asset,
            &root.id,
            root.local(at),
            item.rect,
            p.width,
            p.height,
            p.rate().hz(),
            &digest,
        ))?;
        if let Some(e) = EDGES
            .lock()
            .unwrap()
            .iter()
            .find(|e| e.0 == key)
            .map(|e| e.1.clone())
        {
            item.edge = e;
            continue;
        }
        if let Ok(frame) = media.source(p, root, at) {
            item.edge = descriptor(&frame, item.rect);
            let mut cache = EDGES.lock().unwrap();
            if cache.len() >= 1024 {
                cache.pop_front();
            }
            cache.push_back((key, item.edge.clone()))
        }
    }
    Ok(all)
}
static EDGES: Mutex<VecDeque<(String, Vec<f32>)>> = Mutex::new(VecDeque::new());
fn normalized(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}
fn ratio(a: f64, b: f64) -> f64 {
    (a.max(0.00001) / b.max(0.00001)).ln().abs()
}
fn unary(m: &Layer, c: &Candidate) -> f64 {
    if m.role != c.role {
        return -10.;
    }
    let r = m.region;
    let aspect = ratio(r[2] / r[3].max(0.00001), c.rect[2] / c.rect[3].max(0.00001));
    let shape = 1. / (1. + 2. * aspect * aspect);
    let mlen = m.motion[0].hypot(m.motion[1]);
    let clen = c.motion[0].hypot(c.motion[1]);
    let speed = 1. / (1. + 12. * (mlen - clen).abs());
    let contour = if m.edge.len() == 16 && c.edge.len() == 16 {
        let z = m
            .edge
            .iter()
            .zip(&c.edge)
            .map(|(u, v)| (u - v).powi(2))
            .sum::<f32>() as f64;
        (1. - 3.6 * z).clamp(-0.7, 1.)
    } else {
        0.25
    };
    let mut quality = 0.34 + 0.13 * shape + 0.04 * speed + 0.115 * contour;
    if m.role == "print" {
        let a = normalized(&m.original);
        let b = normalized(&c.name);
        quality += if !a.is_empty() && a == b {
            0.28
        } else if a.is_empty() || b.is_empty() {
            0.07
        } else if a.chars().all(char::is_numeric) && b.chars().all(char::is_numeric) {
            0.1
        } else if a.chars().count() >= 3
            && b.chars().count() >= 3
            && (a.contains(&b) || b.contains(&a))
        {
            0.145
        } else {
            0.
        };
    } else {
        quality += 0.17
    }
    if !m.field.is_empty() && c.field == m.field {
        quality += 0.012
    }
    if !c.ink.is_empty() && m.ink.eq_ignore_ascii_case(&c.ink) {
        quality += 0.023
    }
    quality
}

#[derive(Clone, Copy)]
struct Model {
    sx: f64,
    sy: f64,
    x: f64,
    y: f64,
    rate: f64,
    start: f64,
    prior: f64,
}
impl Model {
    fn seed(self, m: &Layer, c: &Candidate, hard: bool) -> Self {
        let a = center(m.region);
        let b = center(c.rect);
        let sy = (c.rect[3] / m.region[3].max(0.002)).clamp(0.28, 3.8);
        let sx = if m.role == "print" {
            sy
        } else {
            (c.rect[2] / m.region[2].max(0.002)).clamp(0.28, 3.8)
        };
        let rate = (length(c.span) as f64 / length(m.time) as f64)
            .clamp(self.rate * 0.22, self.rate * 4.5);
        let start = mid(c.span) - mid(m.time) * rate;
        let dev = (a[0] - b[0]).hypot(a[1] - b[1]);
        Self {
            sx,
            sy,
            x: b[0] - sx * a[0],
            y: b[1] - sy * a[1],
            rate,
            start,
            prior: if hard {
                0.
            } else {
                (dev * 0.145).min(0.091) + (sy.ln().abs() * 0.029).min(0.047)
            },
        }
    }
    fn compare(self, m: &Layer, c: &Candidate, span: i64) -> f64 {
        let a = center(m.region);
        let b = center(c.rect);
        let dx = (a[0] * self.sx + self.x - b[0]).abs() / (0.048 + 0.24 * c.rect[2]);
        let dy = (a[1] * self.sy + self.y - b[1]).abs() / (0.036 + 0.19 * c.rect[3]);
        let dt = (mid(m.time) * self.rate + self.start - mid(c.span)).abs()
            / (2. + 0.095 * self.rate * span as f64 + 0.16 * length(c.span) as f64);
        let ds = ratio(m.region[3] * self.sy, c.rect[3]);
        let dw = ratio(length(m.time) as f64 * self.rate, length(c.span) as f64);
        0.186 / (1. + dx * dx + dy * dy)
            + 0.118 / (1. + dt * dt)
            + 0.038 / (1. + 4. * ds * ds)
            + 0.033 / (1. + 3. * dw * dw)
    }
}
// Rectangular Hungarian assignment. Each row has its own null destination.
// A missing graphic must not steal another row's only plausible match.
const MISS: f64 = 0.568;
fn assign(matrix: &[Vec<f64>]) -> (Vec<usize>, f64) {
    let n = matrix.len();
    let m = matrix[0].len() + n;
    let (mut u, mut v) = (vec![0.; n + 1], vec![0.; m + 1]);
    let mut owner = vec![0usize; m + 1];
    let mut prev = vec![0usize; m + 1];
    for i in 1..=n {
        owner[0] = i;
        let mut j = 0;
        let mut costs = vec![f64::INFINITY; m + 1];
        let mut seen = vec![false; m + 1];
        while owner[j] != 0 {
            seen[j] = true;
            let r = owner[j];
            let mut next = 0;
            let mut dist = f64::INFINITY;
            for l in 1..=m {
                if seen[l] {
                    continue;
                }
                let cost = 1. - matrix[r - 1].get(l - 1).copied().unwrap_or(MISS) - u[r] - v[l];
                if cost < costs[l] {
                    costs[l] = cost;
                    prev[l] = j
                }
                if costs[l] < dist {
                    dist = costs[l];
                    next = l
                }
            }
            for k in 0..=m {
                if seen[k] {
                    u[owner[k]] += dist;
                    v[k] -= dist
                } else {
                    costs[k] -= dist
                }
            }
            j = next;
        }
        while j != 0 {
            let k = prev[j];
            owner[j] = owner[k];
            j = k;
        }
    }
    let mut picks = vec![usize::MAX; n];
    let mut total = 0.;
    for (j, &i) in owner.iter().enumerate().skip(1) {
        if i == 0 {
            continue;
        }
        if let Some(q) = matrix[i - 1].get(j - 1) {
            picks[i - 1] = j - 1;
            total += *q - MISS;
        }
    }
    (picks, total)
}
fn consensus(
    d: &Design,
    c: &[Candidate],
    chosen: &[usize],
    rows: &[usize],
    fixed: &[Option<usize>],
    seed: Model,
) -> Model {
    // Robust separable regression on centres, entry and exit. An explicit
    // correction wins over a collection of similar, unpinned titles.
    let mut out = seed;
    for axis in 0..3 {
        let mut scale = [out.sx, out.sy, out.rate][axis];
        let mut offset = [out.x, out.y, out.start][axis];
        let tol = if axis == 2 {
            (d.span as f64 * out.rate * 0.12).max(2.)
        } else {
            0.075
        };
        for _ in 0..3 {
            let (mut w, mut x, mut y, mut xx, mut xy) = (0., 0., 0., 0., 0.);
            for (k, &j) in chosen.iter().enumerate() {
                if j >= c.len() {
                    continue;
                }
                let m = &d.layers[rows[k]];
                let target = &c[j];
                let mut add = |a: f64, b: f64| {
                    let r = (scale * a + offset - b) / tol;
                    let wt = if fixed[k].is_some() {
                        11.
                    } else {
                        1. / (1. + r * r)
                    };
                    w += wt;
                    x += wt * a;
                    y += wt * b;
                    xx += wt * a * a;
                    xy += wt * a * b;
                };
                if axis == 2 {
                    for z in 0..2 {
                        add(m.time[z] as f64, target.span[z] as f64)
                    }
                } else {
                    add(center(m.region)[axis], center(target.rect)[axis])
                }
            }
            if w < 1e-6 {
                break;
            }
            let prior = 0.36 * (tol / scale).powi(2);
            let cur = (xy - x * y / w + prior * scale) / (xx - x * x / w + prior).max(1e-12);
            scale = cur.clamp(scale * 0.7, scale * 1.45);
            offset = (y - x * scale) / w;
        }
        match axis {
            0 => {
                out.sx = scale;
                out.x = offset
            }
            1 => {
                out.sy = scale;
                out.y = offset
            }
            _ => {
                out.rate = scale;
                out.start = offset
            }
        }
    }
    out
}
fn solve(
    d: &Design,
    ch: &Change,
    all: &[Candidate],
    range: [i64; 2],
    selected: &[String],
    manual: &BTreeMap<usize, String>,
) -> Result<(Vec<Pick>, Model)> {
    let mut out = d
        .layers
        .iter()
        .map(|_| Pick {
            hit: None,
            choices: vec![],
            fixed: false,
            problem: String::new(),
            confidence: 0.,
            margin: 0.,
        })
        .collect::<Vec<_>>();
    let rows = (0..d.layers.len())
        .filter(|&i| d.layers[i].needs_match() && !ch.omit.contains(&i))
        .collect::<Vec<_>>();
    let length = length(range) as f64;
    let mut base = Model {
        sx: 1.,
        sy: 1.,
        x: 0.,
        y: 0.,
        rate: length / d.span as f64,
        start: range[0] as f64,
        prior: 0.,
    };
    if rows.is_empty() {
        return Ok((out, base));
    }
    if ch.range.is_none() && ch.scope != Scope::Pass {
        base.start += length * d.interval[0];
        base.rate *= (d.interval[1] - d.interval[0]).max(0.005);
    }
    let mut keep = BTreeSet::new();
    let mut required = BTreeSet::new();
    let mut fixed = vec![];
    for &i in &rows {
        let m = &d.layers[i];
        let mut list = all
            .iter()
            .enumerate()
            .filter(|(_, v)| m.role == v.role)
            .map(|(j, c)| (j, unary(m, c) + base.compare(m, c, d.span) * 0.55))
            .collect::<Vec<_>>();
        list.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut hits = list
            .iter()
            .filter(|(j, _)| all[*j].saved.as_ref() == Some(&m.key));
        let prev = hits.next().map(|q| q.0);
        let unique = prev.filter(|_| hits.next().is_none());
        let anchor = if let Some(a) = manual.get(&i).or_else(|| ch.anchors.get(&i)) {
            Some(
                list.iter()
                    .find(|(j, _)| all[*j].key == *a || !a.is_empty() && all[*j].alias == *a)
                    .context("指定候选已变化，请重新点选")?
                    .0,
            )
        } else {
            let mut set = list
                .iter()
                .filter(|(j, _)| all[*j].layer.as_ref().is_some_and(|k| selected.contains(k)));
            let sel = set.next().map(|q| q.0);
            unique.or_else(|| {
                sel.filter(|_| {
                    set.next().is_none()
                        && rows.iter().filter(|&&k| d.layers[k].role == m.role).count() == 1
                })
            })
        };
        if let Some(j) = anchor {
            ensure!(required.insert(j), "同一候选不能同时用于两个图层");
            keep.insert(j);
        }
        fixed.push(anchor);
        keep.extend(list.iter().take(28).map(|v| v.0));
    }
    let pool: Vec<_> = keep.into_iter().collect();
    let mut votes = vec![];
    let mut seeds = vec![];
    let pinned = fixed.iter().any(Option::is_some);
    for (a, &i) in rows.iter().enumerate() {
        let m = &d.layers[i];
        let row = pool
            .iter()
            .map(|&j| {
                if fixed[a].is_some_and(|b| b != j)
                    || fixed[a].is_none()
                        && (required.contains(&j)
                            || all[j].saved.as_ref().is_some_and(|k| *k != m.key))
                {
                    return -10.;
                }
                let score = unary(m, &all[j]);
                if fixed[a] == Some(j) || !pinned && score > 0.4 {
                    seeds.push((
                        score + base.compare(m, &all[j], d.span) * 0.24,
                        base.seed(m, &all[j], pinned),
                    ))
                }
                score * 0.665
            })
            .collect::<Vec<_>>();
        votes.push(row);
    }
    seeds.sort_by(|a, b| b.0.total_cmp(&a.0));
    seeds.truncate((160 / rows.len()).clamp(6, 30));
    seeds.push((0., base));
    let scores = |model: Model, prev: Option<&[usize]>| {
        rows.iter()
            .enumerate()
            .map(|(a, &i)| {
                let m = &d.layers[i];
                pool.iter()
                    .enumerate()
                    .map(|(b, &j)| {
                        if votes[a][b] < 0. {
                            return -10.;
                        }
                        if fixed[a] == Some(j) {
                            return 2.;
                        }
                        let cand = &all[j];
                        let mut score = votes[a][b] + model.compare(m, cand, d.span);
                        if let Some(match_set) = prev {
                            let mut together = 0.;
                            let mut count = 0.;
                            for (z, &idx) in match_set.iter().enumerate() {
                                if z == a || idx >= all.len() {
                                    continue;
                                }
                                let rel = &d.layers[rows[z]];
                                let peer = &all[idx];
                                if !rel.group.is_empty()
                                    && rel.group == m.group
                                    && !peer.group.is_empty()
                                    && !cand.group.is_empty()
                                {
                                    together += if peer.group == cand.group {
                                        0.055
                                    } else {
                                        -0.072
                                    };
                                    count += 1.;
                                }
                                if intersect(m.time, rel.time) > 0
                                    && intersect(cand.span, peer.span) == 0
                                {
                                    together -= 0.14;
                                    count += 1.;
                                } else if m.time[1] <= rel.time[0]
                                    && mid(cand.span) >= mid(peer.span)
                                    || m.time[0] >= rel.time[1] && mid(cand.span) <= mid(peer.span)
                                {
                                    together -= 0.075;
                                    count += 1.;
                                }
                            }
                            if count > 0. {
                                score += together / count
                            }
                        }
                        score
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    let mut solutions = vec![];
    for (_, mut fit) in seeds {
        let mut prev: Option<Vec<usize>> = None;
        for round in 0..3 {
            let matrix = scores(fit, prev.as_deref());
            let (mut chosen, total) = assign(&matrix);
            for x in &mut chosen {
                if *x < pool.len() {
                    *x = pool[*x]
                }
            }
            if round == 2 {
                let changed = chosen.iter().filter(|&&q| q < all.len()).count().max(1) as f64;
                let total = total - fit.prior * changed.sqrt();
                solutions.push((total, chosen, fit));
                break;
            }
            fit = consensus(d, all, &chosen, &rows, &fixed, fit);
            prev = Some(chosen);
        }
    }
    solutions.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (best, chosen, fit) = &solutions[0];
    let matrix = scores(*fit, Some(chosen));
    for (a, &i) in rows.iter().enumerate() {
        let mut options = pool
            .iter()
            .enumerate()
            .filter(|(_, j)| all[**j].role == d.layers[i].role)
            .map(|(b, &j)| {
                let value = if matrix[a][b] > 1.0 || matrix[a][b] < 0. {
                    unary(&d.layers[i], &all[j]) * 0.665
                        + fit.compare(&d.layers[i], &all[j], d.span)
                } else {
                    matrix[a][b]
                };
                (j, value)
            })
            .collect::<Vec<_>>();
        let pick = &mut out[i];
        let hit = chosen[a];
        pick.fixed = fixed[a].is_some();
        options.sort_by(|a, b| (b.0 == hit).cmp(&(a.0 == hit)).then(b.1.total_cmp(&a.1)));
        pick.choices = options;
        if hit >= all.len() {
            pick.problem = if pick.choices.is_empty() {
                "新片没有对应层"
            } else {
                "匹配依据不足，请点选"
            }
            .into();
            continue;
        }
        let cand = &all[hit];
        pick.hit = Some(hit);
        pick.confidence = pick.choices[0].1;
        let rival = pick
            .choices
            .iter()
            .skip(1)
            .filter(|(q, _)| !required.contains(q))
            .map(|q| q.1)
            .fold(0., f64::max);
        let gap = solutions
            .iter()
            .filter(|s| s.1[a] != hit && s.1[a] < all.len())
            .map(|s| best - s.0)
            .fold(1., f64::min);
        pick.margin = (pick.confidence - rival).min(gap);
        if !cand.block_for(&d.layers[i]).is_empty() {
            pick.problem = cand.block_for(&d.layers[i]).into()
        } else if !pick.fixed {
            if cand.role == "subject" && cand.saved.is_none() {
                pick.problem = "请在画面点选对应主体".into();
            } else if cand.uncertain {
                pick.problem = "请在画面核对候选".into()
            } else if cand.role == "print"
                && !d.layers[i].original.is_empty()
                && normalized(&cand.name) != normalized(&d.layers[i].original)
            {
                pick.problem = "原文不同，请点选确认".into()
            } else if pick.confidence < 0.695 || pick.margin < 0.055 {
                pick.problem = if pick.margin < 0.055 {
                    "有相似目标，请确认"
                } else {
                    "相符度偏低，请点选"
                }
                .into()
            }
        }
    }
    Ok((out, *fit))
}
pub(super) fn plan(
    p: &Project,
    d: &Design,
    ch: &Change,
    ids: &[String],
    t: i64,
    progress: impl FnMut(f64) -> Result<()>,
) -> Result<Plan> {
    ensure!(
        !d.layers.is_empty()
            && d.layers.len() <= 128
            && d.span > 0
            && d.span <= 20000000
            && d.canvas.iter().all(|v| *v > 0 && *v <= 32768)
            && (0.1..=1000.).contains(&d.rate)
            && d.interval.iter().all(|x| x.abs() < 100.)
            && d.layers.iter().all(|v| v.time[0] >= 0
                && v.time[1] <= d.span
                && v.time[0] < v.time[1]
                && v.region.iter().all(|x| x.abs() < 100.)
                && v.size.iter().all(|&x| x > 0)
                && v.edge.iter().all(|x| x.is_finite() && x.abs() <= 2.)),
        "图层组合的时基或布局无效"
    );
    ensure!(
        ch.scope != Scope::Shared,
        "组合只写入当前实例。若要同步，请进入共享内容后复用"
    );
    let mut roots = BTreeSet::new();
    for id in ids {
        let c = p.clip(id)?;
        if let Some(v) = footage(p, c) {
            roots.insert(v.id.clone());
        } else if matches!(c.kind.as_str(), "video" | "image") {
            roots.insert(c.id.clone());
        }
    }
    if roots.is_empty() {
        roots.extend(
            p.clips
                .iter()
                .filter(|c| c.applies(t) && c.kind == "video" && !c.hidden)
                .map(|c| c.id.clone()),
        )
    }
    ensure!(
        roots.len() == 1,
        "请只选一条目标原片，或在其上选中一个对应图层"
    );
    let root = p.clip(roots.first().unwrap())?;
    let mut range = ch.range.unwrap_or([root.start, root.end()]);
    if ch.scope == Scope::Pass {
        let (l, h, _) = root
            .passes()
            .into_iter()
            .find(|(l, h, _)| *l <= t && t < *h)
            .context("播放头不在所选原片内")?;
        range = [range[0].max(l), range[1].min(h)];
    }
    ensure!(
        range[0] >= root.start && range[1] <= root.end() && range[0] < range[1],
        "指定区间超出目标片段"
    );
    let series = object_hash(&(
        &d.key,
        &root.id,
        ch.range,
        (ch.scope == Scope::Pass).then_some(range[0] - root.start),
    ))?;
    let mut manual = BTreeMap::new();
    let choices = candidates(p, root, range, &series, d, ch, &mut manual, progress)?;
    let (mut rows, fit) = solve(d, ch, &choices, range, ids, &manual)?;
    let mut display = [
        fit.start.round() as i64,
        (fit.start + fit.rate * d.span as f64).round() as i64,
    ];
    if !ch.stretch {
        display[1] = display[0] + (d.span as f64 * p.rate().hz() / d.rate).round() as i64;
    }
    display[0] = display[0].clamp(range[0], range[1] - 1);
    display[1] = display[1].clamp(display[0] + 1, range[1]);
    for (i, m) in d.layers.iter().enumerate() {
        if ch.omit.contains(&i) {
            continue;
        }
        let pick = &mut rows[i];
        if let Some(j) = pick.hit
            && choices[j].role == "print"
            && choices[j].name.is_empty()
            && m.replacement.is_none()
            && !ch.words.contains_key(&i)
        {
            pick.problem = "请输入新文字，或先识读新片".into();
        }
        if !m.needs_match() {
            let mut found = p.clips.iter().filter(|c| {
                c.placed
                    .as_ref()
                    .is_some_and(|v| v.series == series && v.row == m.key)
            });
            if let Some(c) = found.next() {
                if protected(p, c) {
                    pick.problem = piece(p, c)
                }
                if found.next().is_some() {
                    pick.problem = "此处已拆分，请保留手调或单独处理".into()
                }
            } else if m.required() && !ch.media.contains_key(&i) {
                pick.problem = "请选择项目内的素材".into()
            }
        }
    }
    Ok(Plan {
        root: root.id.clone(),
        range,
        series,
        choices,
        rows,
        display,
        fit: [fit.sx, fit.sy, fit.x, fit.y],
        issue: if p.protected(root) {
            "目标原片已锁定".into()
        } else {
            String::new()
        },
    })
}
