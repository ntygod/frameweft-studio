//! Inspect one tracked layer in source space. A high tracking score can
//! survive a misplaced pin, so compare the observed ink to the baked
//! reference independently. The temporal check uses the actual redraw,
//! before parent grading and upper layers, and skips missing observations.
use super::*;
use crate::retouch::temporal;
use serde_json::{Value, json};

const W: usize = 72;
const HGT: usize = 24;
const RX: usize = 6;
const RY: usize = 4;

// Normalized gradients suppress exposure changes, broad reflections and
// the DC component of single-colour backgrounds. Preserve edge direction.
struct Edges(Vec<[f32; 2]>);
impl Edges {
    fn anchor(old: &RgbaImage) -> Self {
        Edges::sample(|[u, v]| {
            gray(
                old,
                u * old.width() as f32 - 0.5,
                v * old.height() as f32 - 0.5,
            )
        })
    }
    fn sample(mut pixel: impl FnMut([f32; 2]) -> f32) -> Self {
        let mut values = [0.; W * HGT];
        for (i, z) in values.iter_mut().enumerate() {
            *z = pixel([
                ((i % W) as f32 + 0.5) / W as f32,
                ((i / W) as f32 + 0.5) / HGT as f32,
            ]);
        }
        let mut edges = vec![[0.; 2]; W * HGT];
        for y in 1..HGT - 1 {
            for i in y * W + 1..(y + 1) * W - 1 {
                let dx = values[i + 1] - values[i - 1];
                let dy = values[i + W] - values[i - W];
                let length = (dx * dx + dy * dy + 20. * 20.).sqrt();
                edges[i] = [dx / length, dy / length];
            }
        }
        Self(edges)
    }

    fn compare(&self, current: &Self) -> Option<Registration> {
        // Same interior support at every shift. Avoid matching a single
        // letter by dropping the opposite end from the comparison.
        let score = |offset: isize| {
            let mut dot = 0.;
            let mut power = 0.;
            for y in RY + 1..HGT - RY - 1 {
                for i in y * W + RX + 1..(y + 1) * W - RX - 1 {
                    let [u, v] = self.0[i];
                    let [x, y] = current.0[i.wrapping_add_signed(offset)];
                    dot += u * x + v * y;
                    power += u * u + v * v + x * x + y * y;
                }
            }
            (power > 45.).then(|| 2. * dot / power)
        };
        let initial = score(0)?;
        let mut best = Registration {
            initial,
            aligned: initial,
            shift: [0, 0],
        };
        // With an already strong match no neighbour can improve enough
        // to suggest a correction.
        if initial < 0.84 {
            for dy in -(RY as isize)..=RY as isize {
                for dx in -(RX as isize)..=RX as isize {
                    let offset = dy * W as isize + dx;
                    if offset != 0
                        && let Some(v) = score(offset)
                        && v > best.aligned
                    {
                        best.aligned = v;
                        best.shift = [dx, dy]
                    }
                }
            }
        }
        Some(best)
    }
}

#[derive(Clone, Copy)]
struct Registration {
    initial: f32,
    aligned: f32,
    shift: [isize; 2],
}
impl Registration {
    fn drift(self) -> bool {
        let [x, y] = self.shift;
        self.aligned > 0.46 && self.aligned - self.initial > 0.16 && x * x + y * y >= 3
    }
    fn gain(self) -> f32 {
        self.aligned - self.initial
    }
    fn detail(self, t: i64, start: i64, end: i64) -> Value {
        json!({"t":t,"start":start,"end":end,"kind":"drift","score":self.gain(),
            "atPose":self.initial,"realigned":self.aligned,
            "offset":[self.shift[0] as f32/W as f32,self.shift[1] as f32/HGT as f32],
            "reason":"原片笔画与参考位置错开"})
    }
}

struct Observation {
    print: passage::Observation,
    method: &'static str,
    status: Option<&'static str>,
    registration: Option<Registration>,
    trace: Vec<u8>,
    strokes: Option<Strokes>,
}

/// The reference identifies strokes and adjacent clear substrate. It
/// cannot supply this exposure's brightness or contrast.
struct Ink(Vec<f32>);
impl Ink {
    const WIDTH: usize = 120;
    const HEIGHT: usize = 40;
    fn uv(i: usize) -> [f32; 2] {
        [
            ((i % Self::WIDTH) as f32 + 0.5) / Self::WIDTH as f32,
            ((i / Self::WIDTH) as f32 + 0.5) / Self::HEIGHT as f32,
        ]
    }
    fn new(old: &RgbaImage, paint: &RgbaImage) -> Self {
        let (w, h) = old.dimensions();
        Self(
            (0..Self::WIDTH * Self::HEIGHT)
                .map(|i| {
                    let [u, v] = Self::uv(i);
                    let at = |im| gray(im, u * w as f32 - 0.5, v * h as f32 - 0.5);
                    at(old) - at(paint)
                })
                .collect(),
        )
    }

    fn measure(&self, pixel: impl Fn([f32; 2]) -> Option<(f32, f32)>) -> Option<Strokes> {
        // Reflection, defocus and changing exposure also raise the
        // brightness of the gaps. Compare each stroke with nearby gaps in
        // the same view, before and after. Never sample outside the frame.
        let mut bare = vec![0.; self.0.len()];
        let mut src = bare.clone();
        let mut erased = bare.clone();
        let mut samples = 0;
        let mut same = 0;
        let mut marks = Vec::new();
        for (i, &d) in self.0.iter().enumerate() {
            let Some((before, after)) = pixel(Self::uv(i)) else {
                continue;
            };
            if d.abs() < 6. {
                bare[i] = 1.;
                src[i] = before;
                erased[i] = after;
            } else if d.abs() >= 24. {
                samples += 1;
                if (after - before).abs() < 3. {
                    same += 1;
                }
                marks.push((i, before, after));
            }
        }
        if samples < 40 {
            return None;
        }
        let blur = |v: &[f32]| average(v, Self::WIDTH, 7);
        let (mass, src, erased) = (blur(&bare), blur(&src), blur(&erased));
        // A remnant at one end can be lost in the median of a whole word.
        // Keep the strongest supported section, including a dark negative
        // of a light letter. Very low contrast is not usable evidence.
        let mut sections: [Vec<f32>; 8] = std::array::from_fn(|_| Vec::new());
        for (i, before, after) in marks {
            if mass[i] < 0.04 {
                continue;
            }
            let contrast = before - src[i] / mass[i];
            if contrast * self.0[i].signum() < 18. {
                continue;
            }
            let remaining = after - erased[i] / mass[i];
            let region = (i % Self::WIDTH) * sections.len() / Self::WIDTH;
            sections[region].push(remaining * contrast.signum() / contrast.abs().max(36.));
        }
        let residue = sections
            .into_iter()
            .filter(|s| s.len() >= 20)
            .map(|s| quantile(s, 0.5))
            .max_by(|a, b| a.abs().total_cmp(&b.abs()));
        Some(Strokes {
            kept: same as f32 / samples as f32,
            residue,
            samples,
        })
    }
}

#[derive(Clone, Copy)]
struct Strokes {
    kept: f32,
    residue: Option<f32>,
    samples: u32,
}
impl Strokes {
    const KEPT: f32 = 0.3;
    const RESIDUE: f32 = 0.2;
    fn status(self, drift: bool) -> Option<&'static str> {
        if self.kept >= Self::KEPT {
            Some(if drift {
                "旧笔画大量保留：四角与原字错位，被当作前景"
            } else {
                "旧笔画大量保留：前景保护，请核对是否真有遮挡"
            })
        } else if self.residue.is_some_and(|r| r.abs() >= Self::RESIDUE) {
            Some("局部仍有旧笔画对比，请核对补底和遮挡")
        } else {
            None
        }
    }
}

fn gray(frame: &RgbaImage, x: f32, y: f32) -> f32 {
    lum(rgb4(read(frame, x, y)))
}

fn observe(
    cache: &mut Cache,
    p: &Project,
    c: &Clip,
    a: &Plane,
    t: i64,
    src: &RgbaImage,
    hit: crate::plane::Hit,
    reference: &Edges,
    kept: bool,
    ink: &Ink,
) -> Result<Observation> {
    let (w, h) = src.dimensions();
    let warp = H::new(sized(hit.q, w as f32, h as f32));
    let pose = a
        .mesh
        .as_ref()
        .filter(|m| m.enabled)
        .map(|m| crate::bend::Pose::sample(m, a, c, t));
    // Follow the physical material even if the user deliberately moved the
    // design pins. Outer control rows continue the planar motion.
    let point = |uv: [f32; 2]| {
        let st = if (0.0..=1.0).contains(&uv[1]) {
            pose.as_ref().map_or(uv, |m| m.skin.at(uv))
        } else {
            uv
        };
        let [x, y] = crate::bend::project(warp, st);
        [x - 0.5, y - 0.5]
    };
    let current = Edges::sample(|uv| {
        let [x, y] = point(uv);
        gray(src, x, y)
    });
    let registration = reference.compare(&current);
    let mut status = if hit.focus_match {
        Some("失焦后按固定位置匹配，请核对字面与位置")
    } else if hit.score < crate::plane::MIN_SCORE {
        Some("表面跟踪得分偏低")
    } else if pose.as_ref().is_some_and(|m| m.limited) {
        Some("曲面形变已受限")
    } else {
        None
    };
    let mut trace = vec![];
    let mut strokes = None;
    let mut print = passage::Observation::default();
    if !kept {
        let mut render = |view: &str| -> Result<_> {
            let mut tile = Tile::default();
            let observation = cache.paint(
                p,
                c,
                &mut tile.image,
                t,
                view,
                None,
                Target::Detail(src, &mut tile.xy),
            )?;
            if !tile.image.is_empty() {
                cache
                    .brush
                    .apply(p, c, t, &mut tile.image, None, tile.xy, Some(src), None)?;
                crate::shield::preview(p, c, t, src, &mut tile.image, tile.xy, view)?;
            }
            Ok((tile, observation))
        };
        let (tile, result) = render("")?;
        print = result;
        if print.crossing {
            status = Some(if hit.focus_match {
                "细长前景横穿失焦字面，请核对遮挡边缘与位置"
            } else if status.is_some() {
                "细长前景横穿字面，跟踪得分偏低"
            } else {
                "细长前景横穿字面，请核对遮挡边缘"
            });
        }
        if !tile.image.is_empty() {
            let [l, top] = tile.xy;
            let (tw, th) = tile.image.dimensions();
            let changed = tile
                .image
                .as_raw()
                .chunks_exact(4 * tw as usize)
                .enumerate()
                .any(|(row, part)| {
                    let i = 4 * ((top as usize + row) * w as usize + l as usize);
                    part != &src.as_raw()[i..i + part.len()]
                });
            if print.segment_mismatch {
                status = Some("分段字形与参考不符，已保留原字，请核对");
            } else if print.weak_segment {
                status = Some("原片中部分分段笔画对比度偏低，请核对显示内容");
            } else if print.bright_border {
                status = Some("发光笔画贴近选区边缘，请检查是否漏选");
            } else if !changed {
                status = Some("未观察到局部变化，请核对遮挡与内容");
            }
            let visible =
                |[x, y]: [f32; 2]| x >= 0. && y >= 0. && x < w as f32 - 1. && y < h as f32 - 1.;
            trace = temporal::projected(|uv| {
                let [x, y] = point(uv);
                if !visible([x, y]) {
                    return None;
                }
                let before = gray(src, x, y).round() as u8;
                let u = x - l as f32;
                let v = y - top as f32;
                let after = if u >= 0. && v >= 0. && u < tw as f32 && v < th as f32 {
                    gray(&tile.image, u, v).round() as u8
                } else {
                    before
                };
                Some([before, after])
            });
            // The final image above is needed for the temporal trace. A new
            // stroke over an old one cannot establish a failure to erase it.
            // Use the same exposure, repairs and foreground, without new ink.
            let erased = if c.text.is_empty() && a.decal.is_empty() && a.artwork.is_empty() {
                tile
            } else {
                render("erase")?.0
            };
            let inside = |[x, y]: [f32; 2]| {
                let (u, v) = (x - l as f32, y - top as f32);
                (u >= 0. && v >= 0. && u < tw as f32 - 1. && v < th as f32 - 1.).then_some((u, v))
            };
            // An intentional prefix, suffix or neighbouring digit is
            // still on the plate. Use the compositor's exact word bands
            // rather than counting these as old letters left behind.
            let band = crate::compose::band(c);
            let width = a.design_size(w, h)?[0];
            strokes = ink.measure(|uv| {
                if band
                    .as_ref()
                    .is_some_and(|b| b.cover((uv[0] - 0.5) * width, 1.) < 0.5)
                {
                    return None;
                }
                let p = point(uv);
                let (u, v) = visible(p).then(|| inside(p)).flatten()?;
                Some((gray(src, p[0], p[1]), gray(&erased.image, u, v)))
            });
        } else {
            status = Some("当前帧没有可绘制区域");
        }
    }
    if status.is_none()
        && let Some(s) = strokes
    {
        status = s.status(registration.is_some_and(Registration::drift));
    }
    Ok(Observation {
        print,
        method: if kept { "original" } else { "surface" },
        status,
        registration,
        trace,
        strokes,
    })
}

struct Drift {
    start: i64,
    end: i64,
    peak: i64,
    evidence: Registration,
}

#[derive(Default)]
struct Summary {
    spans: Vec<Value>,
    counts: std::collections::BTreeMap<&'static str, i64>,
    review: i64,
    aligned: i64,
    drifting: i64,
    drift: Vec<Drift>,
    temporal: temporal::Monitor,
    limited: i64,
    strokes: Vec<Value>,
    measured: i64,
    contrast_measured: i64,
}
impl Summary {
    fn add(&mut self, t: i64, row: &Observation, left: &[u8], right: &[u8]) {
        *self.counts.entry(row.method).or_default() += 1;
        if let Some(s) = row.strokes {
            self.measured += 1;
            self.contrast_measured += i64::from(s.residue.is_some());
            let drift = row.registration.is_some_and(Registration::drift);
            if let Some(cause) = s.status(drift) {
                self.strokes
                    .push(json!({"t":t,"kept":s.kept,"residue":s.residue,
                    "samples":s.samples,"registrationOffset":drift,"reason":cause}));
            }
        }
        let mut reason = row.status;
        if let Some(found) = row.registration {
            self.aligned += 1;
            if found.drift() {
                self.drifting += 1;
                reason = reason.or(Some("原片笔画与参考位置错开"));
                if let Some(last) = self.drift.last_mut()
                    && last.end == t
                {
                    last.end = t + 1;
                    if found.gain() > last.evidence.gain() {
                        last.peak = t;
                        last.evidence = found;
                    }
                } else {
                    self.drift.push(Drift {
                        start: t,
                        end: t + 1,
                        peak: t,
                        evidence: found,
                    })
                }
            }
        }
        match self.temporal.observe(t, left, &row.trace, right) {
            Some(true) => reason = reason.or(Some("表面相对周围出现瞬时亮度变化")),
            None if !left.is_empty() && !right.is_empty() && temporal::clipped(&row.trace) => {
                self.limited += 1;
                reason = reason.or(Some("出画时相邻帧的共同可见区域不足，请核对亮度与遮挡"));
            }
            _ => {}
        }
        self.review += i64::from(reason.is_some());
        let reason = json!(reason);
        if let Some(last) = self.spans.last_mut()
            && last["method"] == row.method
            && last["reason"] == reason
            && last["slenderForeground"] == row.print.crossing
            && last["softFocus"] == row.print.defocus
        {
            last["end"] = (t + 1).into();
        } else {
            self.spans
                .push(json!({"start":t,"end":t+1,"method":row.method,
                "slenderForeground":row.print.crossing,"softFocus":row.print.defocus,
                "needsReview":!reason.is_null(),"reason":reason}));
        }
    }
    fn finish(mut self, c: &Clip) -> Value {
        self.drift
            .sort_by(|a, b| b.evidence.gain().total_cmp(&a.evidence.gain()));
        self.drift.truncate(6);
        let mut points = self
            .drift
            .iter()
            .map(|d| d.evidence.detail(d.peak, d.start, d.end))
            .collect::<Vec<_>>();
        for mut s in self.temporal.worst() {
            let t = s["t"].as_i64().unwrap();
            if let Some(i) = self
                .drift
                .iter()
                .position(|d| (d.start..d.end).contains(&t))
            {
                points[i]["flashAt"] = t.into();
            } else {
                s["kind"] = "flash".into();
                s["reason"] = "表面相对周围出现瞬时亮度变化".into();
                points.push(s);
            }
        }
        let gaps = self.counts.get("gap").copied().unwrap_or(0);
        json!({"id":c.id,"scope":"surface","total":c.len,"observed":c.len-gaps,
            "counts":self.counts,"spans":self.spans,"reviewFrames":self.review,
            "registration":{"samples":self.aligned,"flagged":self.drifting},
            "oldStrokes":{"view":"erase","measured":self.measured,"contrastMeasured":self.contrast_measured,"flagged":self.strokes},
            "temporal":self.temporal.summary(),"limitedTemporalFrames":self.limited,"worstFrames":points})
    }
}

pub(crate) fn audit(
    p: &Project,
    c: &Clip,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let a = c.plane.as_ref().context("请选择表面图层")?;
    ensure!(
        crate::bend::attachment(c).is_none(),
        "附着于主体内部的表面请在合成画面核对"
    );
    let parent = p.clip(&c.parent)?;
    let layers = a.atlas.layers()?;
    let old = &layers.old;
    let reference = Edges::anchor(old);
    let ink = Ink::new(old, &layers.paint);
    let stale = crate::shield::stale(p, c);
    let kept = crate::template::uses_original(c);
    let mut cache = Cache::default();
    let mut media = Media::default();
    let mut report = Summary::default();
    let mut pending: Option<Observation> = None;
    let mut prior = Vec::new();
    for t in c.start..c.end() {
        progress((t - c.start) as f64 / c.len as f64)?;
        let mut row = if let Some(hit) = a.sample(c, t) {
            let src = media.source(p, parent, t)?;
            observe(&mut cache, p, c, a, t, &src, hit, &reference, kept, &ink)?
        } else {
            Observation {
                print: Default::default(),
                method: "gap",
                status: Some("无跟踪，保留原片"),
                registration: None,
                trace: vec![],
                strokes: None,
            }
        };
        if stale.iter().any(|&[l, r]| (l..r).contains(&t)) {
            row.status = Some("前景保护已失效");
        }
        if let Some(center) = pending.take() {
            report.add(t - 1, &center, &prior, &row.trace);
            prior = center.trace;
        }
        pending = Some(row);
    }
    if let Some(center) = pending {
        report.add(c.end() - 1, &center, &prior, &[])
    }
    progress(1.)?;
    Ok(report.finish(c))
}

// A discrete slip is a search seed, never a replacement pose. Refine it
// on decoded pixels, then repeat the independent edge test at the new pose.
fn recover(
    reference: &Edges,
    exemplar: &image::GrayImage,
    src: &RgbaImage,
    q: Quad,
) -> Option<(Quad, f32)> {
    let (w, h) = (src.width() as f32, src.height() as f32);
    let corners = sized(q, w, h);
    let warp = H::new(corners);
    let check = |map: H| {
        reference.compare(&Edges::sample(|uv| {
            let [x, y] = crate::bend::project(map, uv);
            gray(src, x - 0.5, y - 0.5)
        }))
    };
    let slip = check(warp)?;
    if !slip.drift() {
        return None;
    }
    let shift = [
        2. * slip.shift[0] as f32 / W as f32,
        2. * slip.shift[1] as f32 / HGT as f32,
    ];
    let seed = CORNERS.map(|[u, v]| warp.at(u + shift[0], v + shift[1]));
    let bounds = |i: usize, extent: f32| {
        let l = seed.iter().map(|p| p[i]).fold(f32::INFINITY, f32::min);
        let r = seed.iter().map(|p| p[i]).fold(f32::NEG_INFINITY, f32::max);
        let pad = 8. + (r - l) * 0.08;
        ((l - pad).max(0.) as u32, (r + pad).min(extent) as u32)
    };
    let (x, r) = bounds(0, w);
    let (y, b) = bounds(1, h);
    if r <= x + 12 || b <= y + 12 {
        return None;
    }
    let crop = image::imageops::crop_imm(src, x, y, r - x, b - y).to_image();
    let guess = H::new(seed.map(|[u, v]| [u - x as f32, v - y as f32]));
    let (fit, score) = fit_ink(exemplar.clone(), &pyramid(&crop), guess)?;
    let pixels = fit.quad().map(|[u, v]| [u + x as f32, v + y as f32]);
    let next = sized(pixels, 1. / w, 1. / h);
    if !crate::plane::valid(next) {
        return None;
    }
    // A different stroke or repeated glyph can attract a good photometric
    // fit. Stay in the same cell neighbourhood at all four corners.
    let inverse = warp.inverse();
    for (prior, point) in seed.into_iter().zip(pixels) {
        let a = inverse.at(prior[0], prior[1]);
        let b = inverse.at(point[0], point[1]);
        if (a[0] - b[0]).abs() > 4. / W as f32 || (a[1] - b[1]).abs() > 4. / HGT as f32 {
            return None;
        }
    }
    let after = check(H::new(pixels))?;
    (after.initial > 0.57
        && after.initial > slip.initial + 0.16
        && after.initial + 0.04 >= slip.aligned
        && !after.drift())
    .then_some((next, score))
}

pub(crate) fn realign(
    p: &mut Project,
    id: &str,
    [start, end]: [i64; 2],
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let c = p.clip(id)?;
    let a = c.plane.as_ref().context("请选择表面图层")?;
    ensure!(
        start >= c.start && start < end && end <= c.end(),
        "校正范围超出图层"
    );
    ensure!(a.mesh.is_none(), "带网格的表面请用网格钉点校正");
    let parent = p.clip(&c.parent)?;
    let asset = p.asset(&parent.asset)?;
    let (w, h) = fit(p, asset);
    let origin = parent.local(c.start) - c.local(c.start);
    let old = &a.atlas.layers()?.old;
    let reference = Edges::anchor(old);
    let exemplar = monochrome(old);
    let mut media = Media::default();
    // Mirror Plane::sample: a fractional display time can depend on two
    // source poses. A repeated exposure must never move outside the request.
    let inputs = |t| {
        if let Some((l, r, _)) = c.blend_at(t)
            && a.at(l).is_some()
            && a.at(r).is_some()
        {
            return l..=r;
        }
        let f = c.local(t);
        f..=f
    };
    let mut requested = (start..end)
        .flat_map(inputs)
        .collect::<std::collections::BTreeSet<_>>();
    if c.warp.is_some() {
        for t in (c.start..start).chain(end..c.end()) {
            if t % 2048 == 0 {
                progress(0.)?
            }
            for f in inputs(t) {
                requested.remove(&f);
            }
        }
    }
    let mut changes = std::collections::BTreeMap::new();
    let n = requested.len();
    for (i, f) in requested.into_iter().enumerate() {
        progress(i as f64 / n as f64)?;
        let Some(hit) = a.at(f) else { continue };
        if hit.key || f == a.base {
            continue;
        }
        // Always measure the native exposure, never a blend of two frames.
        let src = media.measured(asset, origin + f, p.rate(), w, h, false)?;
        if let Some(fit) = recover(&reference, &exemplar, &src, hit.q) {
            changes.insert(f, fit);
        }
    }
    ensure!(
        !changes.is_empty(),
        "没有找到足够证据。请核对手工参考、重复时段或调整四角"
    );
    let visits = crate::ranges::union(
        (start..end)
            .filter(|&t| inputs(t).any(|f| changes.contains_key(&f)))
            .map(|t| [t, t + 1])
            .collect(),
    );
    let changed: i64 = visits.iter().map(|[l, r]| r - l).sum();
    let layer = p.clips.iter_mut().find(|c| c.id == id).unwrap();
    let a = Arc::make_mut(layer.plane.as_mut().unwrap());
    for (f, (q, score)) in changes {
        let i = a.frames.binary_search_by_key(&f, |h| h.f).unwrap();
        let hit = &mut a.frames[i];
        hit.q = q;
        hit.score = score;
        hit.support = 0;
    }
    progress(1.)?;
    Ok(
        json!({"method":"realign","visits":visits,"tracked":changed,"total":end-start,"skipped":end-start-changed}),
    )
}
