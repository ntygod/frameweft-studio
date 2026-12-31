//! One volatile edit session per editor. Gestures are evaluated against a
//! persistent Arc snapshot, never accumulated on the last mouse sample.
use super::*;
use crate::coords::pixel_rect;
use image::imageops;
fn warnings(c: &Clip, m: &Mark) -> Vec<i64> {
    let mut out = vec![];
    let path = match m.follow {
        Follow::Fixed => return out,
        Follow::Flow => m.motion.as_ref(),
        Follow::Layer => c.plane.as_ref(),
    };
    let (a, b) = c.bounds();
    let mut next = m.lo.max(a);
    let last = m.hi.min(b);
    let mut observe = |f: i64, score: f32| {
        if f < next || f >= last {
            return;
        }
        if f > next {
            out.push(c.timeline(next))
        }
        if score < 0.5 {
            out.push(c.timeline(f))
        }
        next = f + 1;
    };
    if let Some(path) = path {
        for h in &path.frames {
            let weak = m.mode.paint()
                && !h.key
                && path.mesh.as_ref().is_some_and(|mesh| {
                    let Some(shape) = mesh.at(h.f) else {
                        return false;
                    };
                    m.nodes
                        .iter()
                        .step_by((m.nodes.len() / 10).max(1))
                        .any(|k| {
                            let bend::Basis(idx, b) =
                                mesh.grid.basis(k[0].map(|x| x.clamp(0., 1.)));
                            (0..3)
                                .map(|i| shape.d[idx[i]][2] as f32 * b[i])
                                .sum::<f32>()
                                < 50.
                        })
                });
            observe(h.f, if weak { 0. } else { h.score })
        }
    } else if let Some(r) = &c.rig {
        for h in &r.frames {
            observe(h.f, h.score)
        }
    } else {
        return out;
    }
    if next < last {
        out.push(c.timeline(next))
    }
    out.sort_unstable();
    out.dedup();
    out.truncate(48);
    out
}
pub fn inspect(c: &Clip, t: i64, id: Option<&str>) -> Result<Value> {
    let mut val = summary(c);
    if val.is_null() {
        val = json!({"empty":false,"marks":[]})
    }
    val["t"] = json!(t);
    val["source"] = json!(c.local(t));
    val["present"] = json!(c.applies(t));
    if let Some(stack) = &c.touch
        && let Some(m) = if let Some(id) = id.filter(|q| !q.is_empty()) {
            Some(
                stack
                    .marks
                    .iter()
                    .find(|m| m.id == id)
                    .context("路径或笔画已移除")?,
            )
        } else {
            stack.marks.last()
        }
    {
        let mut detail = geometry(c, t, m);
        let span = m.span(c);
        if let Some(motion) = &m.motion {
            detail["references"] = json!(
                motion
                    .frames
                    .iter()
                    .filter(|h| h.key)
                    .map(|h| c.timeline(h.f))
                    .collect::<Vec<_>>()
            );
            if detail["nodes"].is_null()
                && let Some(h) = motion
                    .frames
                    .iter()
                    .min_by_key(|h| (h.f - c.local(t)).abs())
                && let Some(w) = Warp::view(motion, &Clip::default(), h.f)
            {
                detail["guide"] = json!(m.display(c, t, &w));
            }
        }
        for (k,v) in json!({"mode":m.mode,"hidden":m.hidden,"follow":m.follow,"start":span[0],"end":span[1],"anchor":c.timeline(m.base),"feather":m.feather,"diameter":m.diameter,"hardness":m.hardness,"opacity":m.opacity,"invert":m.invert,"outline":!m.original.is_empty(),"donor":m.donor,"guard":m.guard,"review":warnings(c,m),
 "keys":m.keys.iter().map(|q|json!({"node":q.node,"t":c.timeline(q.f),"f":q.f,"reach":q.reach})).collect::<Vec<_>>()}).as_object().unwrap(){
 detail[k]=v.clone()
 }
        val["current"] = detail
    }
    Ok(val)
}
fn geometry(c: &Clip, t: i64, m: &Mark) -> Value {
    let view = m.warp(c, t);
    let uv = view.as_ref().map(|w| m.display(c, t, w));
    let point = m.donor.as_ref().map(|s| {
        if s.frame.is_some() {
            return s.point;
        }
        let from = m.warp(c, c.timeline(m.base)).unwrap_or_else(Warp::flat);
        view.as_ref()
            .map_or(s.point, |to| to.at(from.unwarp(s.point)))
    });
    json!({"id":m.id,"nodes":uv,"point":point,"score":view.as_ref().map(|w|w.score),"active":c.applies(t)&&view.is_some()&&!m.hidden&&(m.lo..m.hi).contains(&c.local(t))})
}
type State = (Arc<Stack>, String);
#[derive(Default)]
pub struct Desk {
    base: String,
    id: String,
    back: Vec<State>,
    next: Vec<State>,
    state: State,
    media: Media,
    brush: Brush,
    charts: crate::surface::Cache,
    matte: Option<(i64, RgbaImage)>,
    nearby: std::collections::VecDeque<(i64, Arc<RgbaImage>)>,
    last: Option<(i64, Arc<Stack>)>,
}
fn packet(
    meta: Value,
    src: &RgbaImage,
    full: bool,
    origin: [u32; 2],
    tile: RgbaImage,
) -> Result<Vec<u8>> {
    let meta = serde_json::to_vec(&meta)?;
    let mut out =
        Vec::with_capacity(32 + meta.len() + tile.len() + if full { src.len() } else { 0 });
    for n in [
        meta.len() as u32,
        src.width(),
        src.height(),
        origin[0],
        origin[1],
        tile.width(),
        tile.height(),
        u32::from(full),
    ] {
        out.extend(n.to_le_bytes())
    }
    out.extend(meta);
    out.extend(tile.as_raw());
    if full {
        out.extend(src.as_raw())
    }
    Ok(out)
}
// Return the union of dirty support, including the previous transient
// position. Compound masks are evaluated in order inside this tile only.
fn dirty(c: &Clip, t: i64, before: &Stack, after: &Stack, size: V) -> Option<[u32; 4]> {
    if matches!(c.kind.as_str(), "video" | "image") && before.clips() != after.clips() {
        return None;
    }
    let (mut x, mut y, mut r, mut b) = (size[0] as u32, size[1] as u32, 0, 0);
    for (stack, other) in [(before, after), (after, before)] {
        for (i, m) in stack.marks.iter().enumerate() {
            let prev = other.marks.get(i);
            if prev.is_some_and(|v| Arc::ptr_eq(v, m)) {
                continue;
            }
            let local = prev.is_some_and(|v| {
                v.id == m.id
                    && v.mode == m.mode
                    && v.invert == m.invert
                    && v.hidden == m.hidden
                    && v.opacity == m.opacity
                    && v.visible(c, t).is_some()
            });
            if !local
                && (m.invert
                    || matches!(m.mode, Mode::Replace | Mode::Intersect)
                    || m.mode == Mode::Add && c.kind != "cutout")
            {
                return None;
            }
            let Some(warp) = m.visible(c, t) else {
                continue;
            };
            let k = m.display(c, t, &warp);
            let mut extra = 4. + m.feather * 2.;
            if m.mode.paint() {
                let base = m.warp(c, c.timeline(m.base)).unwrap_or_else(Warp::flat);
                extra +=
                    m.diameter * paint::footprint(&warp, &base, m.nodes[0][0], size) * 0.6 + 9.;
            }
            let mut part = vec![];
            if !m.mode.paint()
                && let Some(o) = prev.filter(|v| {
                    v.id == m.id
                        && m.mode == v.mode
                        && m.feather == v.feather
                        && m.opacity == v.opacity
                        && v.invert == m.invert
                        && v.visible(c, t).is_some()
                        && v.nodes.len() == m.nodes.len()
                })
            {
                let old = o.display(c, t, &o.warp(c, t).unwrap());
                for j in 0..k.len() {
                    if k[j] != old[j] {
                        part.extend([k[(j + k.len() - 1) % k.len()], k[j], k[(j + 1) % k.len()]])
                    }
                }
            }
            if m.mode == Mode::Reshape {
                let displacement = m
                    .original
                    .iter()
                    .zip(&k)
                    .flat_map(|(a, v)| {
                        a.iter()
                            .zip(v)
                            .map(|(&p, &q)| length(scale(sub(warp.at(p), q), size)))
                    })
                    .fold(0., f32::max);
                extra += (displacement * 2.4 + 10.).min(224.)
            }
            let [a, d, e, g] = raster::rect(if part.is_empty() { &k } else { &part }, size, extra);
            x = x.min(a);
            y = y.min(d);
            r = r.max(e);
            b = b.max(g)
        }
    }
    Some([x, y, r.saturating_sub(x), b.saturating_sub(y)])
}
impl Desk {
    // A drag owns only the uncommitted tail of the previous preview.
    // Keep the first sample fixed (the clone offset is relative to it).
    // On release, change() evaluates the complete stroke once for history.
    fn extend_stroke(
        &mut self,
        c: &Clip,
        t: i64,
        sz: V,
        n: usize,
        v: &Value,
    ) -> Result<(State, [u32; 4])> {
        let (prev, stack) = self.last.as_mut().context("笔画已中断")?;
        ensure!(
            *prev == t && stack.marks.len() == self.state.0.marks.len() + 1,
            "笔画帧已变化"
        );
        let stroke = Arc::make_mut(
            Arc::make_mut(stack)
                .marks
                .last_mut()
                .context("笔画不存在")?,
        );
        ensure!(
            stroke.mode.paint() && n > 0 && n == stroke.nodes.len(),
            "请重新落笔"
        );
        let pts: Vec<V> = serde_json::from_value(v.clone())?;
        ensure!(
            n + pts.len() <= 8192 && pts.iter().flatten().all(|x| (-2.0..=3.0).contains(x)),
            "笔画超出范围"
        );
        let view = stroke.warp(c, t).context("此帧无法定位笔画")?;
        let mut tail = vec![[view.at(stroke.nodes[n - 1][0]); 3]];
        for q in pts {
            tail.push([q; 3]);
            stroke.nodes.push([view.unwarp(q); 3])
        }
        let radius = stroke.diameter * 0.5 * (sz[0] / stroke.size[0]).min(sz[1] / stroke.size[1]);
        let pad = if stroke.mode == Mode::Heal {
            radius + radius.clamp(14., 80.)
        } else {
            radius + 3.
        };
        let name = stroke.id.clone();
        let [x, y, r, b] = raster::rect(&tail, sz, pad);
        Ok((
            (stack.clone(), name),
            [x, y, r.saturating_sub(x), b.saturating_sub(y)],
        ))
    }
    fn picture(&mut self, p: &Project, c: &Clip, t: i64) -> Result<Arc<RgbaImage>> {
        let src = source(p, c)?;
        let key = src.picture_key(t);
        if let Some(i) = self
            .nearby
            .iter()
            .position(|(f, _)| src.picture_key(*f) == key)
        {
            let (_, pix) = self.nearby.remove(i).unwrap();
            self.nearby.push_front((t, pix.clone()));
            return Ok(pix);
        }
        let pix = self.media.pixels_for_tools(p, src, t)?;
        let max_frames = (80 * 1024 * 1024 / pix.len().max(1)).clamp(1, 10);
        self.nearby.truncate(max_frames - 1);
        self.nearby.push_front((t, pix.clone()));
        Ok(pix)
    }
    fn check(&self, p: &Project, id: &str) -> Result<()> {
        ensure!(
            self.id == id && self.base == p.revision,
            "工程已变化，请重开精修以保留刚才的修改"
        );
        Ok(())
    }
    pub fn finish(
        &self,
        p: &mut Project,
        id: &str,
        t: i64,
        layer: bool,
        progress: impl FnMut(f64) -> Result<()>,
    ) -> Result<String> {
        self.check(p, id)?;
        let s = self.state.0.clone();
        if layer && s.marks.iter().any(|m| m.mode.paint()) {
            // Keep clone work on the footage as well as extracting the editable path.
            let mut parent = (*s).clone();
            parent.isolate = Some(false);
            edit::publish(p, id, t, Arc::new(parent), false, |_| Ok(()))?;
        }
        Ok(edit::publish(p, id, t, s, layer, progress)?.id)
    }
    pub fn update(
        &mut self,
        p: &Project,
        v: &Value,
        progress: impl FnMut(f64) -> Result<()>,
    ) -> Result<Vec<u8>> {
        let id = text(v, "id")?;
        let t = num(v, "t", 0);
        let mut c = p.clip(&id)?.clone();
        ensure!(c.active(t), "请定位到当前片段内");
        let op = v["phase"].as_str().unwrap_or("frame");
        let mark = v["mark"].as_str().unwrap_or("");
        if op == "open" {
            *self = Self {
                base: p.revision.clone(),
                id: id.clone(),
                state: (c.touch.clone().unwrap_or_default(), String::new()),
                ..Default::default()
            }
        }
        self.check(p, &id)?;
        if op == "sample" {
            let q = if let Some(l) = v["layer"].as_str().filter(|x| !x.is_empty()) {
                p.clip(l)?
            } else {
                source(p, &c)?
            };
            let f = num(v, "at", t);
            ensure!(q.visual() && q.active(f), "取样帧超出来源范围");
            let src = self.media.pixels_for_tools(p, q, f)?;
            return packet(
                json!({"sample":true,"frame":q.local(f)}),
                &src,
                true,
                [0; 2],
                Default::default(),
            );
        }
        let mut state = self.state.clone();
        if !mark.is_empty() && state.0.marks.iter().any(|m| m.id == mark) {
            state.1 = mark.into()
        }
        let preview = op == "preview";
        let mut target = None;
        let mut incremental = None;
        let tail = if preview {
            num(v, "tail", 0).max(0) as usize
        } else {
            0
        };
        match op {
            "preview" if tail > 0 => {
                let (next, rect) =
                    self.extend_stroke(&c, t, dims(p, &c)?, tail, &v["cmd"]["points"])?;
                state = next;
                incremental = Some(rect)
            }
            "undo" => state = self.back.last().context("没有可以撤销的操作")?.clone(),
            "redo" => state = self.next.last().context("没有可以重做的操作")?.clone(),
            "apply" | "preview" => {
                c.touch = Some(state.0.clone());
                let mut cmd = v["cmd"].clone();
                cmd["t"] = json!(t);
                let (s, current) = edit::change(
                    p,
                    &c,
                    serde_json::from_value(cmd)?,
                    &mut self.media,
                    progress,
                )?;
                target = Some(state);
                state = (Arc::new(s), current)
            }
            _ => {}
        }
        c.touch = Some(state.0.clone());
        let mut meta = if preview {
            let m = state
                .0
                .marks
                .iter()
                .find(|m| m.id == state.1)
                .context("笔画已变化")?;
            if m.mode.paint() && v["cmd"]["action"] == "create" {
                json!({"preview":true,"current":{},"accepted":m.nodes.len()})
            } else {
                json!({"preview":true,"current":geometry(&c,t,m)})
            }
        } else {
            inspect(&c, t, Some(&state.1))?
        };
        if !preview && let Some(f) = meta["current"]["donor"]["frame"].as_i64() {
            let id = meta["current"]["donor"]["asset"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let current = source(p, &c)?;
            let which = if id.is_empty() {
                Some(current)
            } else {
                p.clips
                    .iter()
                    .filter(|q| q.asset == id && q.visual())
                    .find(|q| {
                        let at = q.timeline(f);
                        q.active(at) && q.local(at) == f
                    })
            };
            if let Some(q) = which {
                meta["current"]["sampleTime"] = json!(q.timeline(f));
                meta["current"]["sampleLayer"] =
                    json!(if id.is_empty() { "" } else { q.id.as_str() })
            }
        }
        let src = self.picture(p, &c, t)?;
        let (w, h) = src.dimensions();
        let full = v["background"] == true || self.last.as_ref().is_none_or(|q| q.0 != t);
        let rect = if full {
            None
        } else if incremental.is_some() {
            incremental
        } else {
            self.last
                .as_ref()
                .and_then(|q| dirty(&c, t, &q.1, &state.0, [w as f32, h as f32]))
        };
        meta["clear"] = json!(rect.is_none());
        let mut bounds = rect.unwrap_or([0, 0, w, h]);
        if rect.is_none() && matches!(c.kind.as_str(), "video" | "image") && !state.0.paths() {
            // A source image is already in the same reply. No second
            // whole-frame readback for a small stroke over plain footage.
            meta["copySource"] = json!(true);
            if let Some(r) = dirty(&c, t, &Stack::default(), &state.0, [w as f32, h as f32]) {
                bounds = r
            }
        }
        let mut tile = RgbaImage::default();
        if bounds[2] > 0 && bounds[3] > 0 && c.applies(t) {
            let mut patch = None;
            if c.kind == "cutout" {
                let size = src.dimensions();
                if rect.is_none() {
                    bounds = pixel_rect(size, c.region(t))
                }
                if self.matte.as_ref().is_none_or(|m| m.0 != t) {
                    self.matte = Some((t, crate::render::uncorrected(&src, &c, t)))
                }
                tile = raster::subset(&src, &c, t, bounds, &self.matte.as_ref().unwrap().1);
            } else {
                if c.plane.is_some() {
                    let q = self.charts.detail(p, &c, &src, t, "")?;
                    patch = Some(q)
                }
                let [x, y, a, b] = bounds;
                tile = imageops::crop_imm(&*src, x, y, a, b).to_image();
                if let Some(q) = patch {
                    imageops::replace(
                        &mut tile,
                        &q.image,
                        q.xy[0] as i64 - x as i64,
                        q.xy[1] as i64 - y as i64,
                    )
                }
            }
            let [x, y, _, _] = bounds;
            self.brush
                .apply(p, &c, t, &mut tile, None, [x, y], Some(&src), None)?;
            if c.kind != "cutout"
                && c.plane.is_none()
                && state.0.clips()
                && let Some(mask) = mask(&c, t, src.dimensions(), bounds, None)
            {
                for (p, &a) in tile.pixels_mut().zip(&mask.tile.a) {
                    p[3] = (a * p[3] as f32 + 0.5) as u8
                }
            }
        }
        if !preview {
            match op {
                "apply" => {
                    self.back.push(target.unwrap());
                    if self.back.len() > 72 {
                        self.back.remove(0);
                    }
                    self.next.clear()
                }
                "undo" => {
                    self.back.pop();
                    self.next.push(self.state.clone())
                }
                "redo" => {
                    self.next.pop();
                    self.back.push(self.state.clone())
                }
                _ => {}
            }
            self.state = state.clone();
            meta["undo"] = json!(!self.back.is_empty());
            meta["redo"] = json!(!self.next.is_empty());
        }
        self.last = Some((t, state.0));
        packet(meta, &src, full, [bounds[0], bounds[1]], tile)
    }
}
