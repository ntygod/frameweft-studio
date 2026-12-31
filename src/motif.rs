//! Find other placements of a user-framed mark without OCR or a slot name.
//! Sparse signed colour differences ignore constant offsets in exposure.
use super::*;
#[path = "motif/registration.rs"]
mod registration;
pub(crate) use registration::framed;
pub(crate) struct Stencil {
    w: usize,
    h: usize,
    pts: Vec<(usize, usize, i32)>,
}
impl Stencil {
    pub(crate) fn sample(im: &RgbaImage, r: Rect, k: f64) -> Self {
        let (w, h) = (im.width() as usize, im.height() as usize);
        let (x, y) = (
            (r[0] * w as f64).round() as usize,
            (r[1] * h as f64).round() as usize,
        );
        let (dx, dy) = (
            (r[2] * w as f64).round() as usize,
            (r[3] * h as f64).round() as usize,
        );
        let (dx, dy) = (dx.min(w.saturating_sub(x)), dy.min(h.saturating_sub(y)));
        let mut p = vec![];
        let step = (dx * dy / 800).max(1).isqrt();
        let pos = |i: usize, j: usize| {
            ((i as f64 * k).round() as usize + (j as f64 * k).round() as usize * w) * 4
        };
        let data = im.as_raw();
        for j in (0..dy.saturating_sub(3)).step_by(step) {
            for i in (0..dx.saturating_sub(3)).step_by(step) {
                for (u, v) in [(i + 2, j), (i, j + 2)] {
                    let (a, b) = (((y + j) * w + i + x) * 4, ((y + v) * w + u + x) * 4);
                    for ch in [0, 1, 2] {
                        let d = data[a + ch] as i32 - data[b + ch] as i32;
                        if d.abs() >= 16 {
                            p.push((pos(i, j) + ch, pos(u, v) + ch, d))
                        }
                    }
                }
            }
        }
        // Stratify the stencil spatially to avoid one corner deciding the score.
        p.sort_by_key(|q| -q.2.abs());
        p.truncate(750);
        p.sort_by_key(|q| q.0.wrapping_mul(2685821657736338717));
        p.truncate(156);
        Self {
            w: (dx as f64 * k).round() as usize,
            h: (dy as f64 * k).round() as usize,
            pts: p,
        }
    }
    #[inline]
    fn score(&self, data: &[u8], off: usize, len: usize) -> f64 {
        let (mut ab, mut aa, mut bb) = (0, 0, 0);
        for &(l, r, d) in self.pts.iter().take(len) {
            let v = data[off + l] as i32 - data[off + r] as i32;
            aa += v * v;
            bb += d * d;
            ab += v * d;
        }
        if ab <= 0 || aa < bb / 230 {
            return 0.;
        }
        ab as f64 / ((aa as f64 * bb as f64).sqrt() + 0.01)
    }
    // Coarse signatures reject the great majority of locations. Re-evaluate
    // survivors with the complete stencil and a one-pixel neighbourhood.
    fn scan(&self, im: &RgbaImage, window: Option<(Rect, usize)>, mut emit: impl FnMut(f64, Rect)) {
        let (w, h) = (im.width() as usize, im.height() as usize);
        if self.w >= w || self.h >= h || self.pts.len() < 48 {
            return;
        }
        let (x, y, r, b, stride) = if let Some((q, radius)) = window {
            let [u, v] = mid(q);
            let i = (u * w as f64 - self.w as f64 * 0.5).round() as usize;
            let j = (v * h as f64 - self.h as f64 * 0.5).round() as usize;
            (
                i.saturating_sub(radius),
                j.saturating_sub(radius),
                (i + radius + 1).min(w - self.w + 1),
                (j + radius + 1).min(h - self.h + 1),
                if radius > 8 { 2 } else { 1 },
            )
        } else {
            (0, 0, w - self.w + 1, h - self.h + 1, 2)
        };
        let raw = im.as_raw();
        for j in (y..b).step_by(stride) {
            for i in (x..r).step_by(stride) {
                let off = (j * w + i) * 4;
                if self.score(raw, off, 16) < 0.25 {
                    continue;
                }
                let score = self.score(raw, off, 156);
                if score < 0.34 {
                    continue;
                }
                emit(score, norm(i, j, i + self.w, j + self.h, w, h))
            }
        }
    }
    pub(crate) fn search(&self, im: &RgbaImage, prev: Option<Rect>, best: &mut (f64, Rect)) {
        self.scan(im, prev.map(|r| (r, 8)), |s, r| {
            if s > best.0 {
                *best = (s, r)
            }
        });
    }
}

const SCALES: [f64; 11] = [
    0.56, 0.66, 0.75, 0.82, 0.91, 1., 1.11, 1.25, 1.40, 1.60, 1.83,
];
const ANCHOR: usize = 5;
const STEP: i64 = 6;
const MAX_VISIBLE: usize = 8;

// The shot signature already exists for every frame. Between full sweeps,
// use its compact changes to catch short inserts, excluding ordinary motion
// around a placement which the local tracker already found.
fn changed_regions(previous: &Signature, now: &Signature, found: &[Hit]) -> Vec<Rect> {
    const W: usize = 24;
    const H: usize = 14;
    let mut mask = [false; W * H];
    let mut count = 0;
    for (i, (a, b)) in previous
        .0
        .chunks_exact(3)
        .zip(now.0.chunks_exact(3))
        .enumerate()
    {
        if (0..3).all(|k| (a[k] - b[k]).abs() < 22.) {
            continue;
        }
        let x = (i % W) as f64 / W as f64;
        let y = (i / W) as f64 / H as f64;
        if found.iter().any(|h| {
            let [l, t, w, h] = h.rect;
            x <= l + w && x + 1. / W as f64 >= l && y <= t + h && y + 1. / H as f64 >= t
        }) {
            continue;
        }
        mask[i] = true;
        count += 1;
    }
    if !(2..=68).contains(&count) {
        return vec![];
    }
    let mut todo = Vec::new();
    let mut areas = vec![];
    for i in 0..mask.len() {
        if !mask[i] {
            continue;
        }
        todo.push(i);
        mask[i] = false;
        let (mut l, mut t, mut r, mut b, mut n) = (W, H, 0, 0, 0);
        while let Some(k) = todo.pop() {
            let (x, y) = (k % W, k / W);
            l = l.min(x);
            t = t.min(y);
            r = r.max(x + 1);
            b = b.max(y + 1);
            n += 1;
            for v in y.saturating_sub(1)..=(y + 1).min(H - 1) {
                for u in x.saturating_sub(1)..=(x + 1).min(W - 1) {
                    if std::mem::take(&mut mask[v * W + u]) {
                        todo.push(v * W + u);
                    }
                }
            }
        }
        if n >= 2 && n * 3 >= (r - l) * (b - t) {
            areas.push((n, norm(l, t, r, b, W, H)));
        }
    }
    areas.sort_by_key(|p| std::cmp::Reverse(p.0));
    areas.into_iter().take(3).map(|(_, r)| r).collect()
}

#[derive(Clone, Copy)]
struct Hit {
    rect: Rect,
    scale: usize,
    score: f64,
    anchor: bool,
    view: usize,
}
impl Hit {
    fn same(self, r: Rect) -> bool {
        overlap(self.rect, r) > 0.54
    }
}
fn retain(out: &mut Vec<Hit>, h: Hit) {
    if let Some(prev) = out.iter_mut().find(|q| q.same(h.rect)) {
        if !prev.anchor && (h.score > prev.score || h.anchor) {
            *prev = h
        }
    } else if out.len() < MAX_VISIBLE {
        out.push(h);
    } else {
        let worst = out
            .iter_mut()
            .min_by(|a, b| a.score.total_cmp(&b.score))
            .unwrap();
        if !worst.anchor && (h.score > worst.score || h.anchor) {
            *worst = h
        }
    }
}

struct Detector {
    view: usize,
    t: i64,
    rect: Rect,
    filters: [Stencil; SCALES.len()],
    reference: registration::Patch,
    interior: Option<registration::Interior>,
}
impl Detector {
    fn nearby(&self, im: &RgbaImage, hit: Hit) -> Option<Hit> {
        let mut best = None;
        for index in hit.scale.saturating_sub(1)..=(hit.scale + 1).min(self.filters.len() - 1) {
            let mut located = (0., hit.rect);
            self.filters[index].search(im, Some(hit.rect), &mut located);
            if located.0 >= 0.53 && best.is_none_or(|old: Hit| old.score < located.0) {
                best = Some(Hit {
                    rect: located.1,
                    score: located.0,
                    scale: index,
                    anchor: false,
                    view: self.view,
                })
            }
        }
        let mut hit = best?;
        hit.rect = self.reference.refine(im, hit.rect);
        self.interior
            .as_ref()
            .is_none_or(|inside| inside.agrees(im, hit.rect))
            .then_some(hit)
    }
    fn sweep(&self, im: &RgbaImage, regions: Option<&[Rect]>, found: &mut Vec<Hit>) {
        let raw = self
            .filters
            .par_iter()
            .enumerate()
            .map(|(scale, filter)| {
                let mut hits = vec![];
                let mut emit = |score, rect| {
                    if score > 0.41 {
                        retain(
                            &mut hits,
                            Hit {
                                scale,
                                score,
                                rect,
                                anchor: false,
                                view: self.view,
                            },
                        )
                    }
                };
                if let Some(regions) = regions {
                    for &r in regions {
                        let extent = (r[2] * im.width() as f64).max(r[3] * im.height() as f64);
                        let side = filter.w.max(filter.h) as f64;
                        if extent >= 0.43 * side && extent <= 2.25 * side + 12. {
                            let radius = (side * 0.22 + 8.).clamp(12., 30.) as usize;
                            filter.scan(im, Some((r, radius)), &mut emit);
                        }
                    }
                } else {
                    filter.scan(im, None, emit);
                }
                hits
            })
            .collect::<Vec<_>>();
        let mut peaks = vec![];
        for h in raw.into_iter().flatten() {
            retain(&mut peaks, h)
        }
        for peak in peaks {
            if let Some(h) = self.nearby(im, peak)
                && h.score >= 0.605
            {
                retain(found, h)
            }
        }
    }
}

#[derive(Default)]
struct Run {
    start: i64,
    scene: usize,
    hits: Vec<Hit>,
    multiple: bool,
}
impl Run {
    fn end(&self) -> i64 {
        self.start + self.hits.len() as i64
    }
    fn reference(&self) -> bool {
        self.hits.iter().any(|h| h.anchor)
    }
    fn best(&self) -> (i64, Hit) {
        let (i, &h) = self
            .hits
            .iter()
            .enumerate()
            .max_by(|a, b| {
                a.1.anchor
                    .cmp(&b.1.anchor)
                    .then_with(|| (a.1.anchor && a.1.view == 0).cmp(&(b.1.anchor && b.1.view == 0)))
                    .then_with(|| a.1.score.total_cmp(&b.1.score))
            })
            .unwrap();
        (self.start + i as i64, h)
    }
    // Exposure changes perturb the two edges in opposite directions.
    // Test each edge against the run mean, not width against a single frame.
    fn stationary(&self, w: u32, h: u32) -> Option<Rect> {
        let n = self.hits.len() as f64;
        let mean: Rect =
            std::array::from_fn(|i| self.hits.iter().map(|q| q.rect[i]).sum::<f64>() / n);
        let edges = |[x, y, a, b]: Rect| [x, y, x + a, y + b];
        let center = edges(mean);
        let mut sum = [0.; 4];
        for sample in &self.hits {
            let sides = edges(sample.rect);
            for i in 0..4 {
                let delta = (sides[i] - center[i]) * [w, h, w, h][i] as f64;
                if delta.abs() > 1.1 {
                    return None;
                }
                sum[i] += delta * delta;
            }
        }
        sum.iter().all(|&v| v <= n * 0.42 * 0.42).then_some(mean)
    }
    // Suppress subpixel edge jitter on a moving solid rim. Only use two
    // real neighbours from the same view. Preserve anchors, endpoints,
    // turns and scale changes that depart from a straight path.
    fn stable_rim(&self, i: usize, size: [u32; 2]) -> Rect {
        let hit = self.hits[i];
        let r = hit.rect;
        if hit.anchor || i == 0 || i + 1 == self.hits.len() {
            return r;
        }
        let (a, b) = (self.hits[i - 1], self.hits[i + 1]);
        if a.view != hit.view || b.view != hit.view {
            return r;
        }
        let delta: Rect = std::array::from_fn(|k| (a.rect[k] + b.rect[k]) * 0.5 - r[k]);
        for k in 0..2 {
            let edge = delta[k].abs().max((delta[k] + delta[k + 2]).abs());
            if edge * size[k] as f64 > 1. {
                return r;
            }
        }
        std::array::from_fn(|k| r[k] + 0.5 * delta[k])
    }
    fn predict(&self) -> Rect {
        let last = self.hits.len() - 1;
        let r = self.hits[last].rect;
        if last == 0 {
            return r;
        }
        let prev = self.hits[last - 1].rect;
        [
            r[0] + (r[0] - prev[0]).clamp(-r[2] * 0.26, r[2] * 0.26),
            r[1] + (r[1] - prev[1]).clamp(-r[3] * 0.26, r[3] * 0.26),
            r[2],
            r[3],
        ]
    }

    fn extrapolate(&self, forward: bool, frames: i64) -> Rect {
        let last = self.hits.len() - 1;
        let n = last.min(5);
        let mut r = self.hits[if forward { last } else { 0 }].rect;
        let prev = self.hits[if forward { last - n } else { n }].rect;
        for i in 0..2 {
            r[i] += (r[i] - prev[i]) * frames as f64 / n.max(1) as f64;
        }
        r
    }
}

// Mutual, unique agreement across a short hole is a hint for a reviewer.
// Never merge runs, fill the gap or infer a persistent object identity.
fn continuations(runs: &[Run], max_gap: i64) -> Vec<Option<[i64; 2]>> {
    let mut pairs = vec![];
    let mut incoming = vec![0; runs.len()];
    let mut outgoing = vec![0; runs.len()];
    for (i, a) in runs.iter().enumerate() {
        if a.multiple || a.hits.len() < 3 {
            continue;
        }
        let first = runs.partition_point(|r| r.start <= a.end());
        for (j, b) in runs.iter().enumerate().skip(first) {
            let gap = b.start - a.end();
            if gap > max_gap || a.scene != b.scene {
                break;
            }
            let old = a.hits.last().unwrap();
            let new = b.hits[0];
            if b.multiple
                || b.hits.len() < 3
                || old.view != new.view
                || !(0.68..=1.47).contains(&(area(old.rect) / area(new.rect)))
                || overlap(a.extrapolate(true, gap + 1), new.rect) < 0.62
                || overlap(b.extrapolate(false, gap + 1), old.rect) < 0.62
            {
                continue;
            }
            outgoing[i] += 1;
            incoming[j] += 1;
            pairs.push((i, j));
        }
    }
    let mut previous = vec![None; runs.len()];
    for (i, j) in pairs {
        if outgoing[i] == 1 && incoming[j] == 1 {
            previous[j] = Some([runs[i].start, runs[i].end()]);
        }
    }
    previous
}

// Match only adjacent observations in the same shot. A missing frame
// terminates an appearance; it never becomes an interpolated edit. Keep a
// second instance separate even when both have the same visual identity.
fn assemble(rows: Vec<Vec<Hit>>, cuts: &[i64]) -> Vec<Run> {
    let mut runs: Vec<Run> = vec![];
    let mut active: Vec<usize> = vec![];
    let mut scene = 1;
    for (i, row) in rows.into_iter().enumerate() {
        let t = cuts[0] + i as i64;
        if t == cuts[scene] {
            scene += 1;
            active.clear()
        }
        let mut pairs = vec![];
        for &k in &active {
            let guess = runs[k].predict();
            for (j, h) in row.iter().enumerate() {
                let s = overlap(guess, h.rect) * area(guess).min(area(h.rect))
                    / area(guess).max(area(h.rect));
                if s > 0.36 {
                    pairs.push((s, k, j))
                }
            }
        }
        pairs.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let mut used = vec![false; row.len()];
        active.clear();
        let multiple = row.len() > 1;
        for (s, k, j) in pairs.iter().copied() {
            if used[j] || runs[k].end() != t {
                continue;
            }
            if pairs
                .iter()
                .any(|&(q, b, u)| (k == b) != (u == j) && q > s - 0.09)
            {
                runs[k].multiple = true;
                continue;
            }
            used[j] = true;
            runs[k].hits.push(row[j]);
            runs[k].multiple |= multiple;
            active.push(k);
        }
        for (j, h) in row.into_iter().enumerate() {
            if used[j] {
                continue;
            }
            active.push(runs.len());
            runs.push(Run {
                scene,
                start: t,
                hits: vec![h],
                multiple,
            })
        }
    }
    runs.retain(|r| {
        r.reference() || r.hits.len() >= 3 || r.hits.len() >= 2 && r.best().1.score > 0.82
    });
    runs
}

impl Signature {
    // Remove the best constant and linear light ramp independently for each
    // channel. The coordinates of this regular lattice are orthogonal.
    fn texture_after_ramp(&self) -> Vec<[f32; 3]> {
        let mut plane = [[0.; 3]; 3];
        let point = |i: usize| [(i % 24) as f32 - 11.5, (i / 24) as f32 - 6.5];
        for (i, p) in self.0.chunks_exact(3).enumerate() {
            let [x, y] = point(i);
            for k in 0..3 {
                plane[0][k] += p[k];
                plane[1][k] += p[k] * x;
                plane[2][k] += p[k] * y;
            }
        }
        let n = 24. * 14.;
        let mean = plane[0].map(|s| s / n);
        let dx = plane[1].map(|s| s * 12. / (n * (24. * 24. - 1.)));
        let dy = plane[2].map(|s| s * 12. / (n * (14. * 14. - 1.)));
        self.0
            .chunks_exact(3)
            .enumerate()
            .map(|(i, p)| {
                let [x, y] = point(i);
                std::array::from_fn(|k| p[k] - mean[k] - x * dx[k] - y * dy[k])
            })
            .collect()
    }

    /// A lighting ramp can satisfy the temporal test for a dissolve.
    /// Require the same textured layout after allowing a small camera pan.
    pub(super) fn same_under_light(&self, after: &Self) -> bool {
        let (a, b) = (self.texture_after_ramp(), after.texture_after_ramp());
        for dy in -2i32..=2 {
            for dx in -3i32..=3 {
                let (mut aa, mut bb, mut ab, mut total) = ([0.; 3], [0.; 3], 0., 0.);
                for y in (-dy).max(0)..(14 - dy).min(14) {
                    for x in (-dx).max(0)..(24 - dx).min(24) {
                        let p = a[(y * 24 + x) as usize];
                        let q = b[((y + dy) * 24 + x + dx) as usize];
                        let d = (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f32>();
                        let weight = 1. / (1. + d / (3. * 18. * 18.));
                        total += weight;
                        for k in 0..3 {
                            aa[k] += weight * p[k] * p[k];
                            bb[k] += weight * q[k] * q[k];
                            ab += weight * p[k] * q[k];
                        }
                    }
                }
                let power = (0..3).map(|k| (aa[k] * bb[k]).sqrt()).sum::<f32>();
                let (from, to) = (aa.iter().sum::<f32>(), bb.iter().sum::<f32>());
                if total > 150.
                    && from.min(to) > total * 3. * 8. * 8.
                    && from.min(to) > 0.24 * from.max(to)
                    && power > 0.75 * (from * to).sqrt()
                    && ab > 0.89 * power
                {
                    return true;
                }
            }
        }
        false
    }
}

// Retain context for dissolves and flash rejection at chunk boundaries.
fn detect_cuts(signatures: &mut Vec<Signature>, origin: &mut i64, into: &mut Vec<i64>, last: bool) {
    let end = *origin + signatures.len() as i64;
    let (mut cuts, _) = shots(signatures, *origin);
    Signature::layout_cuts(signatures, *origin, &mut cuts);
    let first = if *origin == into[0] {
        *origin + 1
    } else {
        *origin + 48
    };
    into.extend(
        cuts.into_iter()
            .filter(|&t| t >= first && t < if last { end } else { end - 48 }),
    );
    if !last {
        signatures.drain(..signatures.len() - 96);
        *origin = end - 96;
    }
}

pub fn search(p: &Project, v: &Value, cb: impl FnMut(f64) -> Result<()>) -> Result<Value> {
    let (a, b) = range(v);
    let t = key(v);
    ensure!(a <= t && t < b, "参考帧不在分析区间内");
    let id = text(v, "id")?;
    let mut matcher = Matcher::new(p, p.clip(&id)?, t, rect(v))?;
    if let Some(rows) = v.get("references") {
        let Some(rows) = rows.as_array() else {
            anyhow::bail!("补充参考应为帧和选框的列表");
        };
        ensure!(rows.len() <= 3, "一次最多补充三个参考视角");
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Reference {
            t: i64,
            rect: Rect,
        }
        for row in rows {
            let Reference { t, rect } = serde_json::from_value(row.clone())?;
            ensure!((a..b).contains(&t), "补充参考帧不在分析区间内");
            matcher.add_reference(t, rect)?;
        }
    }
    let (layers, cuts) = matcher.scan(a, b, cb)?;
    Ok(
        json!({"op":"reconstruct","id":id,"base":p.revision,"start":a,"end":b,"reference":t,"layers":layers,"cuts":cuts}),
    )
}

/// Several explicit views share the frame decoder, but have independent
/// immutable stencils. Disjoint shots always have separate histories.
pub(crate) struct Matcher<'a> {
    p: &'a Project,
    c: &'a Clip,
    dim: (u32, u32),
    views: Vec<Detector>,
    media: Media,
    param: String,
}
impl<'a> Matcher<'a> {
    pub(crate) fn new(p: &'a Project, c: &'a Clip, t: i64, r: Rect) -> Result<Self> {
        let asset = p.asset(&c.asset)?;
        let scale = 448. / asset.w.max(asset.h) as f64;
        let (w, h) = (
            (asset.w as f64 * scale).round().max(16.) as u32,
            (asset.h as f64 * scale).round().max(16.) as u32,
        );
        let fields = crate::template::fields(p);
        let param = (1..)
            .map(|i| {
                if i == 1 {
                    "motif".to_owned()
                } else {
                    format!("motif_{i}")
                }
            })
            .find(|n| !fields.contains_key(n))
            .unwrap();
        let mut matcher = Self {
            p,
            c,
            dim: (w, h),
            views: vec![],
            media: Media::linear(),
            param,
        };
        matcher.add_reference(t, r)?;
        Ok(matcher)
    }
    fn add_reference(&mut self, t: i64, r: Rect) -> Result<()> {
        let (p, c, media) = (self.p, self.c, &mut self.media);
        ensure!(
            c.kind == "video" && c.active(t) && valid_rect(r) && area(r) < 0.38,
            "请选择片段内的小图形"
        );
        ensure!(
            !self
                .views
                .iter()
                .any(|v| v.t == t && overlap(v.rect, r) > 0.54),
            "请勿重复添加同一处参考"
        );
        let asset = p.asset(&c.asset)?;
        let (w, h) = self.dim;
        // A thin rim can disappear entirely at the 448 px search resolution.
        // Check it only on the reference, at the same resolution as point picking.
        let (pw, ph) = crate::media::fit(p, asset);
        let ratio = (1152. / pw.max(ph) as f64).min(1.);
        let pw = (pw as f64 * ratio).round().max(1.) as u32;
        let ph = (ph as f64 * ratio).round().max(1.) as u32;
        let reference = media.source_at_size(c, asset, t, p.rate(), pw, ph)?;
        let solid = framed(&reference, r).is_some_and(|bounds| {
            bounds
                .iter()
                .zip(r)
                .zip([pw, ph, pw, ph])
                .all(|((&a, b), d)| (a - b).abs() * (d as f64) < 1.5)
        });
        drop(reference);
        let anchor = media.observation(c, asset, t, p.rate(), w, h)?;
        let detector = Detector {
            view: self.views.len(),
            t,
            rect: r,
            filters: SCALES.map(|s| Stencil::sample(&anchor, r, s)),
            reference: registration::Patch::new(&anchor, r),
            interior: solid.then(|| registration::Interior::sample(&anchor, r)),
        };
        ensure!(
            detector.filters[ANCHOR].pts.len() >= 48,
            "请扩大选框并包含图形边缘"
        );
        self.views.push(detector);
        Ok(())
    }
    pub(crate) fn scan(
        &mut self,
        a: i64,
        b: i64,
        mut cb: impl FnMut(f64) -> Result<()>,
    ) -> Result<(Vec<Value>, Vec<i64>)> {
        let (p, c) = (self.p, self.c);
        let (w, h) = self.dim;
        let asset = p.asset(&c.asset)?;
        let (param, views, media) = (&self.param, &self.views, &mut self.media);
        ensure!(
            c.start <= a && a < b && b <= c.end(),
            "分析区间必须位于原片内"
        );
        crate::evidence::track_budget(b - a, std::mem::size_of::<Hit>() * MAX_VISIBLE)?;
        let mut rows: Vec<Vec<Hit>> = Vec::with_capacity((b - a) as usize);
        let mut recent: std::collections::VecDeque<std::sync::Arc<RgbaImage>> = Default::default();
        let mut signatures: Vec<Signature> = vec![];
        let mut origin = a;
        let mut cuts = vec![a];
        for f in a..b {
            cb((f - a) as f64 / (b - a) as f64 * 0.85)?;
            let im = media.observation(c, asset, f, p.rate(), w, h)?;
            let sig = Signature::new(&im);
            let cut = signatures.last().is_some_and(|s| s.distance(&sig) > 14.);
            signatures.push(sig);
            if signatures.len() == 2048 {
                detect_cuts(&mut signatures, &mut origin, &mut cuts, false)
            }
            let mut found = vec![];
            if !cut
                && c.active(f)
                && let Some(last) = rows.last()
            {
                for &prev in last {
                    if let Some(h) = views[prev.view].nearby(&im, prev) {
                        retain(&mut found, h)
                    }
                }
            }
            let sweep = views.iter().any(|v| v.t == f) || cut || f + 1 == b || (f - a) % STEP == 0;
            let regions = if !sweep && c.active(f) {
                let n = signatures.len();
                changed_regions(&signatures[n - 2], &signatures[n - 1], &found)
            } else {
                vec![]
            };
            if (sweep || !regions.is_empty()) && c.active(f) {
                for detector in views {
                    detector.sweep(&im, (!sweep).then_some(regions.as_slice()), &mut found);
                }
                for detector in views.iter().filter(|v| v.t == f) {
                    retain(
                        &mut found,
                        Hit {
                            rect: detector.rect,
                            score: 1.,
                            scale: ANCHOR,
                            anchor: true,
                            view: detector.view,
                        },
                    )
                }
                // Backfill a newly encountered object using real intervening
                // frames, not the cadence of the full-frame template search.
                for mut h in found.iter().copied() {
                    for (k, prev) in recent.iter().rev().enumerate() {
                        let n = rows.len() - 1 - k;
                        if !c.active(a + n as i64) || rows[n].iter().any(|v| v.same(h.rect)) {
                            break;
                        }
                        let Some(before) = views[h.view].nearby(prev, h) else {
                            break;
                        };
                        retain(&mut rows[n], before);
                        h = before;
                    }
                }
            }
            recent.push_back(im);
            if recent.len() >= STEP as usize {
                recent.pop_front();
            }
            rows.push(found)
        }
        detect_cuts(&mut signatures, &mut origin, &mut cuts, true);
        cuts.push(b);
        let runs = assemble(rows, &cuts);
        let previous = continuations(&runs, p.rate().frame(650, 1000).clamp(6, 36));
        let mut layers = vec![];
        for (i, run) in runs.iter().enumerate() {
            cb(0.85 + 0.09 * i as f64 / runs.len() as f64)?;
            let (f, best) = run.best();
            let fixed = run.stationary(w, h);
            let rect = if best.anchor {
                best.rect
            } else {
                fixed.unwrap_or(best.rect)
            };
            let image = media.observation(c, asset, f, p.rate(), w, h)?;
            let shapes = shapes(&image);
            let shape = shapes
                .iter()
                .filter(|q| {
                    !q.frame
                        && overlap(rect, q.r) > 0.8
                        && (0.38..1.85).contains(&(area(q.r) / area(rect)))
                })
                .min_by(|a, b| {
                    (area(a.r) - area(rect))
                        .abs()
                        .total_cmp(&(area(b.r) - area(rect)).abs())
                });
            let (role, fit, ink, mask) = shape.map_or(("inset", "contain", [0u8; 3], 0u128), |s| {
                ("mark", "inside", s.ink, s.mask)
            });
            let detector = &views[best.view];
            let solid = detector.interior.is_some() && role == "mark";
            let motion = if fixed.is_some() {
                vec![(f, rect)]
            } else {
                run.hits
                    .iter()
                    .enumerate()
                    .map(|(n, hit)| {
                        let r = if solid && !run.multiple && hit.view == best.view {
                            run.stable_rim(n, [asset.w, asset.h])
                        } else {
                            hit.rect
                        };
                        (run.start + n as i64, r)
                    })
                    .collect()
            };
            let rect = if fixed.is_some() {
                rect
            } else {
                motion[(f - run.start) as usize].1
            };
            let average = run.hits.iter().map(|h| h.score).sum::<f64>() / run.hits.len() as f64;
            let scene = run.scene;
            let primary = run.hits.iter().any(|h| h.anchor && h.view == 0);
            // A shared replacement field does not imply a shared layout. Two
            // instances in one shot can be resized or moved independently.
            let mut row = json!({"scene":scene,"role":role,"param":param,
            "enabled":primary,"reference":best.anchor,"ambiguous":run.multiple,"needsReview":!primary||run.multiple,
            "referenceFrame":detector.t,"view":best.view+1,
            "t":f,"rect":rect,"start":run.start,"end":run.end(),"motion":motion,"fit":fit,"ink":ink,
            "solid":solid,
            "matchedRange":[run.start,run.end()],
            "silhouette":format!("{mask:x}"),"confidence":average,"peak":best.score,"samples":run.hits.len()});
            if let Some(range) = previous[i] {
                row["previousRange"] = json!(range);
                row["gap"] = json!([range[1], run.start]);
            }
            layers.push(row);
        }
        aperture::refine(p, c, (w, h), &cuts, &mut layers, || cb(0.95))?;
        cb(1.)?;
        Ok((layers, cuts))
    }
}
