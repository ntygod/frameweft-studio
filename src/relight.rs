//! Source-space plate projection, conservative local flow and cast shadow.
//! The shadow holds attenuation only. No donor RGB travels with the subject.
#[path = "plate_align.rs"]
mod align;
use super::*;
use crate::linear::{Film, local};

// The PNG is evidence (visibility, winning donor and seam correction).
// Follow its per-texel source index, not the current presentation time.
// Reproject one source at a time, retaining only the cropped chart.
fn native_chart(
    cache: &mut Cache,
    p: &Project,
    parent: &Clip,
    scene: &Scene,
    f: &Film,
) -> Result<Arc<local::Chart>> {
    let space = f.space;
    cache.1.get(p, parent, &scene.token, space, 0, |cursor| {
        let chart = scene.chart()?;
        let (w, h) = (chart.width() as usize, chart.height() as usize);
        let mut raw = Vec::with_capacity(w * h);
        let mut lists: Vec<Vec<u32>> = (0..scene.sources.len()).map(|_| Vec::new()).collect();
        for (i, q) in chart.pixels().enumerate() {
            raw.push(color(q));
            let id = (q[3] & 31) as usize;
            if id >= 2 && id - 2 < lists.len() {
                lists[id - 2].push(i as u32)
            }
        }
        let valid = 0..p.frames(p.asset(&parent.asset)?);
        for (indices, &n) in lists.into_iter().zip(&scene.sources) {
            if indices.is_empty() || !valid.contains(&n) {
                continue;
            }
            let Some(pose) = scene.at(n).or_else(|| {
                scene
                    .exterior
                    .as_ref()
                    .filter(|a| a.f == n && a.quality > 0.)
            }) else {
                continue;
            };
            let native = cursor.reference(p, parent, n)?;
            let read = space.donor(&native, indices.len());
            let (iw, ih) = native.dimensions();
            let warp = H(pose.m);
            for idx in indices {
                let i = idx as usize;
                let u = ((i % w) as f32 + scene.origin[0] as f32 + 0.5) / scene.dim[0] as f32;
                let v = ((i / w) as f32 + scene.origin[1] as f32 + 0.5) / scene.dim[1] as f32;
                let [x, y] = warp.at(u, v);
                if !(0.0..=1.).contains(&x) || !(0.0..=1.).contains(&y) {
                    continue;
                }
                let (x, y) = (x * iw as f32 - 0.5, y * ih as f32 - 0.5);
                let source = read(x, y);
                let sample = pose.to_chart(source, u, v);
                // Do not undo a chosen shadow correction or swap a neighbour
                // across a moving edge. A clipped white may still be superwhite.
                let err = length(sub(sample.map(|x| x.clamp(0., 255.)), raw[i]));
                let trust = 1. / (1. + ((err - 1.).max(0.) / 4.).powi(2));
                raw[i] = mix(raw[i], sample, trust);
            }
        }
        Ok(local::Chart { w, h, raw })
    })
}
struct Projector {
    mat: H,
    im: Arc<RgbaImage>,
    precise: Option<Arc<local::Chart>>,
    light: Pose,
    dim: [u32; 2],
    origin: [i32; 2],
}
impl Projector {
    fn new(src: &RgbaImage, s: &Scene, p: &Pose, c: &Clip, t: i64) -> Result<Self> {
        let mut p = p.clone();
        if let Some((lo, hi, k)) = c.blend_at(t)
            && let (Some(a), Some(b)) = (s.at(lo), s.at(hi))
        {
            let mix = |x: f32, y: f32| x + (y - x) * k as f32;
            p.m = std::array::from_fn(|i| std::array::from_fn(|j| mix(a.m[i][j], b.m[i][j])));
            p.light = std::array::from_fn(|i| mix(a.light[i], b.light[i]));
            p.transfer = Pose::blend_transfer(a, b, k as f32);
        }
        let [a, b] = s.dim;
        let pre = H([
            [1. / src.width() as f32, 0., 0.],
            [0., 1. / src.height() as f32, 0.],
            [0., 0., 1.],
        ]);
        let post = H([
            [a as f32, 0., -s.origin[0] as f32 - 0.5],
            [0., b as f32, -s.origin[1] as f32 - 0.5],
            [0., 0., 1.],
        ]);
        Ok(Self {
            im: s.chart()?,
            precise: None,
            mat: post.compose(H(p.m).inverse()).compose(pre),
            light: p,
            dim: s.dim,
            origin: s.origin,
        })
    }
    #[inline]
    fn at(&self, x: f32, y: f32) -> Option<(Col, u8)> {
        let [i, j] = self.mat.at(x + 0.5, y + 0.5);
        if !(i >= 0.
            && i < (self.im.width() - 1) as f32
            && j >= 0.
            && j < (self.im.height() - 1) as f32)
        {
            return None;
        }
        let sample = self.im[(i as u32, j as u32)][3];
        let u = (i + self.origin[0] as f32 + 0.5) / self.dim[0] as f32;
        let v = (j + self.origin[1] as f32 + 0.5) / self.dim[1] as f32;
        let material = self
            .precise
            .as_ref()
            .map_or_else(|| rgb(&self.im, i, j), |q| q.sample(i, j));
        let c = self.light.expose(material, u, v);
        Some((c, sample))
    }
}
const STEP: usize = 28;
#[derive(Copy, Clone, Default)]
struct Adj {
    motion: [f32; 2],
    tint: Col,
}
impl Adj {
    fn mix(self, b: Self, t: f32) -> Self {
        Self {
            motion: std::array::from_fn(|k| self.motion[k] + (b.motion[k] - self.motion[k]) * t),
            tint: mix(self.tint, b.tint, t),
        }
    }
}
struct Grid {
    w: usize,
    field: Vec<Adj>,
}
impl Grid {
    fn fit(
        src: &RgbaImage,
        chart: &Projector,
        mask: &Mask,
        dist: &[f32],
        expand: f32,
        shade: bool,
    ) -> Self {
        let (mw, mh) = mask.map.dimensions();
        let mw = mw as usize;
        let mh = mh as usize;
        let w = mw / STEP + 2;
        let h = mh / STEP + 2;
        let mut field = vec![Adj::default(); w * h];
        let mut weight = vec![0.; w * h];
        field
            .par_iter_mut()
            .zip(weight.par_iter_mut())
            .enumerate()
            .with_min_len(20)
            .for_each(|(i, (out, wt))| {
                let x = i % w * STEP;
                let y = i / w * STEP;
                let mut flow = [0f32; 2];
                for step in 0..2 {
                    let (mut sum, mut total) = ([0.; 3], 0.);
                    let (mut aa, mut bb, mut dd, mut r, mut s) = (220., 0., 220., 0., 0.);
                    for j in (y.saturating_sub(23)..(y + 24).min(mh)).step_by(4) {
                        for k in (x.saturating_sub(23)..(x + 24).min(mw)).step_by(4) {
                            if dist[j * mw + k] < expand + 3. {
                                continue;
                            }
                            let xx = k as u32 + mask.left;
                            let yy = j as u32 + mask.top;
                            let a = xx as f32 + flow[0];
                            let b = yy as f32 + flow[1];
                            let Some((base, key)) = chart.at(a, b) else {
                                continue;
                            };
                            if key <= 1 {
                                continue;
                            }
                            let delta = sub(color(&src[(xx, yy)]), base);
                            let light = lum(delta);
                            let scale = if shade && light < 0. {
                                if key >> 5 >= 6 { 13. } else { 9. }
                            } else {
                                19.
                            };
                            let weight = 1. / (1. + (length(delta) / (3. * scale)).powi(2)).powi(2);
                            sum = add(sum, mul(delta, weight));
                            total += weight;
                            if step == 0 && weight > 0.15 {
                                let sample = |x, y| chart.at(x, y).map_or(lum(base), |v| lum(v.0));
                                let dx = 0.5 * (sample(a + 1., b) - sample(a - 1., b));
                                let dy = 0.5 * (sample(a, b + 1.) - sample(a, b - 1.));
                                aa += weight * dx * dx;
                                bb += weight * dx * dy;
                                dd += weight * dy * dy;
                                r += weight * light * dx;
                                s += weight * light * dy;
                            }
                        }
                    }
                    if total < 5. {
                        return;
                    }
                    if step == 0 {
                        let k = 1. / (aa * dd - bb * bb);
                        flow = [(dd * r - bb * s) * k, (aa * s - bb * r) * k]
                            .map(|x| x.clamp(-1.4, 1.4));
                    } else {
                        out.motion = flow;
                        out.tint =
                            sum.map(|t| (t / total).clamp(if shade { -9. } else { -26. }, 26.));
                        *wt = (total / 56.).min(1.);
                    }
                }
            });
        // Spread exposure and residual displacement, not a blurred image.
        let data = field.clone();
        let mut old = vec![Adj::default(); field.len()];
        for _ in 0..12 {
            std::mem::swap(&mut old, &mut field);
            for j in 0..field.len() {
                let mut a = Adj::default();
                let mut n = 0.;
                for k in [j.saturating_sub(w), j + 1, j.wrapping_sub(1), j + w] {
                    if k < field.len() && (k % w).abs_diff(j % w) <= 1 {
                        n += 1.;
                        a = a.mix(old[k], 1. / n)
                    }
                }
                field[j] = a.mix(data[j], 0.58 * weight[j]);
            }
        }
        Self { w, field }
    }
    #[inline]
    fn at(&self, x: usize, y: usize) -> Adj {
        let i = x / STEP + (y / STEP) * self.w;
        let wx = (x % STEP) as f32 / STEP as f32;
        let row = |j: usize| self.field[j].mix(self.field[j + 1], wx);
        row(i).mix(row(i + self.w), (y % STEP) as f32 / STEP as f32)
    }
}

/// Single-entry interactive cache. Compare the actual decoded pixels in
/// the sampled footprint, including any earlier repairs, rather than relying
/// on a project revision or a path. Layout, grading and shadow controls are
/// downstream. The sequential exporter bypasses this cache altogether.
#[derive(Default)]
pub struct Cache(Option<Cached>, pub(crate) local::Plates<()>);
struct Cached {
    book: std::sync::Weak<Book>,
    f: i64,
    expand: f32,
    reach: f32,
    local_align: bool,
    dim: (u32, u32),
    mask: Mask,
    guard: Mask,
    before: RgbaImage,
    after: RgbaImage,
    shadow: Option<Shade>,
}
impl Mask {
    fn grab(&self, src: &RgbaImage) -> RgbaImage {
        image::imageops::crop_imm(
            src,
            self.left,
            self.top,
            self.map.width(),
            self.map.height(),
        )
        .to_image()
    }
}
impl Cached {
    fn restore(&self, src: &mut RgbaImage, l: &Lift, f: i64, mask: &Mask, guard: &Mask) -> bool {
        if self.f != f
            || self.dim != src.dimensions()
            || self.expand != l.expand
            || self.reach != l.shade
            || self.local_align != l.local_align
            || !self.book.ptr_eq(&Arc::downgrade(&l.book))
            || &self.mask != mask
            || &self.guard != guard
        {
            return false;
        }
        let stride = src.width() as usize * 4;
        let span = mask.map.width() as usize * 4;
        let off = mask.top as usize * stride + mask.left as usize * 4;
        for (j, line) in self.before.as_raw().chunks_exact(span).enumerate() {
            let k = off + j * stride;
            if &src.as_raw()[k..k + span] != line {
                return false;
            }
        }
        for (j, line) in self.after.as_raw().chunks_exact(span).enumerate() {
            let k = off + j * stride;
            src.as_mut()[k..k + span].copy_from_slice(line)
        }
        true
    }
}

#[derive(Clone)]
pub struct Shade {
    left: u32,
    top: u32,
    dim: (u32, u32),
    alpha: Arc<GrayImage>,
}
// Estimate a shadow as multiplicative loss of light on the same substrate.
// Estimate in log-like ratio units. Reject chromatic outliers, bright regions
// and invalid donors; spatial evidence must reach the vicinity of the cut.
fn shadow(
    src: &RgbaImage,
    mask: &Mask,
    base: &[Rgba<u8>],
    d: &[f32],
    expand: f32,
    reach: f32,
    guard: &Mask,
) -> GrayImage {
    let (w, h) = mask.map.dimensions();
    let (w, h) = (w as usize, h as usize);
    let mut image = GrayImage::new(w as u32, h as u32);
    if reach < 1. {
        return image;
    }
    let mut evidence = vec![0.; w * h];
    let mut weights = vec![0.; w * h];
    let mut losses = vec![0.; w * h];
    weights
        .par_chunks_mut(w)
        .zip(losses.par_chunks_mut(w))
        .zip(evidence.par_chunks_mut(w))
        .enumerate()
        .with_min_len(24)
        .for_each(|(j, ((weight, loss), support))| {
            let y = j as u32 + mask.top;
            for k in 0..w {
                let i = j * w + k;
                if d[i] <= expand + 1. || d[i] >= reach || base[i][3] == 0 {
                    continue;
                }
                let x = k as u32 + mask.left;
                if guard.at(x, y) > 16 {
                    continue;
                }
                let (a, b) = (color(&src[(x, y)]), color(&base[i]));
                let lb = lum(b);
                if lb < 28. {
                    continue;
                }
                let ratio = (lum(a) + 3.) / (lb + 3.);
                let chroma = length(sub(a, mul(b, ratio)));
                let conf = 1. / (1. + (chroma / 20.).powi(2));
                weight[k] = conf;
                if base[i][3] > 1 {
                    support[k] = conf * (1. - (base[i][3] >> 5) as f32 / 7.);
                }
                loss[k] = conf * (1. - ratio).clamp(-0.18, 0.84);
            }
        });
    // Ordered sums retain the reference rounding. Independent fields and
    // scanlines can be filtered at the same time, each in linear space.
    let avg = |field: &mut [f32], r: usize| {
        let mut tmp = vec![0.; w * h];
        tmp.par_chunks_mut(w)
            .zip(field.par_chunks(w))
            .with_min_len(24)
            .for_each(|(out, row)| {
                let mut sum = 0.;
                for x in 0..w + r {
                    if x < w {
                        sum += row[x]
                    }
                    if x > 2 * r {
                        sum -= row[x - 2 * r - 1]
                    }
                    if x >= r {
                        out[x - r] = sum
                    }
                }
            });
        let mut line = vec![0.; w];
        for y in 0..h + r {
            if y < h {
                for (t, v) in line.iter_mut().zip(&tmp[y * w..(y + 1) * w]) {
                    *t += v
                }
            }
            if y > 2 * r {
                let base = (y - 2 * r - 1) * w;
                for (t, v) in line.iter_mut().zip(&tmp[base..base + w]) {
                    *t -= v
                }
            }
            if y >= r {
                field[(y - r) * w..(y - r + 1) * w].copy_from_slice(&line)
            }
        }
    };
    let radius = (reach * 0.038).round().clamp(3., 11.) as usize;
    rayon::join(
        || avg(&mut losses, radius),
        || {
            rayon::join(
                || avg(&mut weights, radius),
                || avg(&mut evidence, radius + 2),
            )
        },
    );
    let alpha = image.as_mut();
    let mut possible = vec![0u8; w * h];
    let full = (2 * radius + 1).pow(2) as f32;
    let mut frontier: Vec<_> = possible
        .par_chunks_mut(w)
        .zip(alpha.par_chunks_mut(w))
        .enumerate()
        .with_min_len(24)
        .fold(Vec::new, |mut seeds, (j, (pot, line))| {
            for x in 0..w {
                let i = j * w + x;
                if d[i] >= reach || weights[i] < full * 0.18 {
                    continue;
                }
                let ratio = losses[i] / weights[i];
                if ratio < 0.026 {
                    continue;
                }
                let support = evidence[i] / (2 * radius + 5).pow(2) as f32;
                let cue = (support * 6.)
                    .clamp(0., 1.)
                    .max(((ratio - 0.08) / 0.09).clamp(0., 1.));
                let k = cue
                    * ((ratio - 0.026) / 0.05).clamp(0., 1.)
                    * ((reach - d[i]) / (reach * 0.18)).clamp(0., 1.);
                pot[x] = (255. * ratio * k).round() as u8;
                if d[i] < expand + reach * 0.24
                    && ratio > 0.085
                    && weights[i] > full * 0.46
                    && (support > 0.19 || ratio > 0.22)
                {
                    if pot[x] != 0 {
                        line[x] = pot[x];
                        seeds.push(i)
                    }
                }
            }
            seeds
        })
        .reduce(Vec::new, |mut a, mut b| {
            a.append(&mut b);
            a
        });
    while let Some(i) = frontier.pop() {
        let mut push = |j: usize| {
            if alpha[j] == 0 && possible[j] > 0 {
                alpha[j] = possible[j];
                frontier.push(j)
            }
        };
        let x = i % w;
        if x + 1 < w {
            push(i + 1)
        }
        if i + w < w * h {
            push(i + w)
        }
        if i >= w {
            push(i - w)
        }
        if x > 0 {
            push(i - 1)
        }
    }
    image
}
// A second, differently coloured moving object can touch the contour.
// Extend only solid colours already supported from *outside* the dilated
// mask. Do not let the expansion eat a foreground occluder at a crossing.
fn holdout(src: &RgbaImage, mask: &Mask, base: &[Rgba<u8>], d: &[f32], pad: f32) -> Vec<u8> {
    let (w, h) = (mask.map.width() as usize, mask.map.height() as usize);
    let mut result = vec![0u8; w * h];
    if pad < 0.5 {
        return result;
    }
    let mut seeds = Vec::new();
    let get = |k: usize| color(&src[(mask.left + (k % w) as u32, mask.top + (k / w) as u32)]);
    for k in 0..w * h {
        if d[k] <= 0. || d[k] > pad + 2.7 || base[k][3] == 0 {
            continue;
        }
        let col = get(k);
        let refc = color(&base[k]);
        let ratio = (lum(col) + 4.) / (lum(refc) + 4.);
        let hue = length(sub(col, mul(refc, ratio)));
        if hue > 38. && length(sub(col, refc)) > 62. {
            result[k] = 1;
            if d[k] >= pad + 1.4 {
                seeds.push(k)
            }
        }
    }
    while let Some(i) = seeds.pop() {
        if result[i] != 1 {
            continue;
        }
        result[i] = 255;
        let c = get(i);
        for j in [i + 1, i.wrapping_sub(1), i + w, i.wrapping_sub(w)] {
            if j < w * h
                && (i % w).abs_diff(j % w) <= 1
                && result[j] == 1
                && length(sub(c, get(j))) < 100.
            {
                seeds.push(j);
            }
        }
    }
    result
}

pub fn belongs(base: &Clip, c: &Clip, t: i64) -> bool {
    let Some(l) = &c.lift else { return false };
    let linked = if base.origin.is_empty() {
        &base.id
    } else {
        &base.origin
    };
    l.mode != "copy"
        && *linked == c.origin
        && base.asset == c.asset
        && base.local(t) == c.local(t)
        && l.valid_for(c, t)
        && c.applies(t)
}
pub fn foreground(c: &Clip, t: i64) -> bool {
    c.lift
        .as_ref()
        .is_none_or(|l| l.mode != "remove" && l.valid_for(c, t))
}
pub(crate) fn apply(
    p: &Project,
    c: &Clip,
    t: i64,
    src: &mut RgbaImage,
    view: &str,
    mut cache: Option<&mut Cache>,
    mut managed: Option<(&Clip, &mut Film)>,
) -> Result<Option<Shade>> {
    let Some(l) = &c.lift else { return Ok(None) };
    let f = c.local(t);
    let mut views = l.book.bracket(f);
    let Some((scene, pose)) = views.next() else {
        return Ok(None);
    };
    if !l.active(f) || !c.applies(t) {
        return Ok(None);
    }
    let factor = src.width() as f32 / scene.dim[0] as f32;
    let expand = l.expand * factor;
    let reach = l.shade * factor;
    let margin = (expand + 38.).max(reach + 4.).ceil() as u32;
    let mask = Mask::new(src, c, t, margin);
    let guard = if let Some(g) = guard_at(p, c, t, &l.guard) {
        Mask::new(src, g, t, 0)
    } else {
        Mask::empty()
    };
    let mut projector = Projector::new(src, scene, pose, c, t)?;
    if let (Some(cache), Some((parent, f))) = (cache.as_deref_mut(), &managed) {
        projector.precise = Some(native_chart(cache, p, parent, scene, f)?);
    }
    let second = if let Some((s, p2)) = views.next() {
        let mut v = Projector::new(src, s, p2, c, t)?;
        if let (Some(cache), Some((parent, f))) = (cache.as_deref_mut(), &managed) {
            v.precise = Some(native_chart(cache, p, parent, s, f)?);
        }
        Some((s, v))
    } else {
        None
    };
    let cache = cache.filter(|_| {
        managed.is_none() && mask.map.as_raw().len() * 10 + guard.map.as_raw().len() <= 48 << 20
    });
    if let Some(v) = cache.as_deref().and_then(|c| c.0.as_ref())
        && v.restore(src, l, f, &mask, &guard)
    {
        return Ok(v.shadow.clone());
    }
    let before = cache.as_ref().map(|_| mask.grab(src));
    let d = distance(&mask.map);
    let (w, h) = (mask.map.width() as usize, mask.map.height() as usize);

    if l.local_align {
        projector.align(src, &mask, &guard, &d, expand);
    }
    let grid = Grid::fit(src, &projector, &mask, &d, expand, reach > 0.);
    // Both local grids are fit against the *current* frame; blend only
    // after lighting and local motion have been corrected independently.
    let other = if let Some((s, mut prev)) = second {
        if l.local_align {
            prev.align(src, &mask, &guard, &d, expand);
        }
        let start = scene.poses[0].f as f64;
        let end = s.poses.last().unwrap().f as f64;
        let r = ((c.position(t) - start + 0.5) / (end - start + 1.)).clamp(0., 1.) as f32;
        let w = r * r * (3. - 2. * r);

        let fit = Grid::fit(src, &prev, &mask, &d, expand, reach > 0.);
        Some((prev, fit, w))
    } else {
        None
    };
    let mut target = vec![Rgba([0; 4]); w * h];
    let mut material = managed.as_ref().map(|_| vec![[0.; 3]; w * h]);
    let high_rows: Vec<_> = if let Some(m) = &mut material {
        m.chunks_mut(w).map(Some).collect()
    } else {
        (0..h).map(|_| None).collect()
    };
    target
        .par_chunks_mut(w)
        .zip(high_rows)
        .with_min_len(20)
        .enumerate()
        .for_each(|(j, (row, mut high))| {
            for (i, pix) in row.iter_mut().enumerate() {
                if d[j * w + i] > reach.max(expand + 4.) + 1. {
                    continue;
                }
                let x = (i as u32 + mask.left) as f32;
                let y = (j as u32 + mask.top) as f32;
                let lookup = |chart: &Projector, grid: &Grid| {
                    let a = grid.at(i, j);
                    let (col, key) = chart.at(x + a.motion[0], y + a.motion[1])?;
                    (key > 0).then_some((add(col, a.tint), key))
                };
                let mut best = lookup(&projector, &grid);
                if let Some((prev, fit, w)) = &other
                    && let Some((old, k)) = lookup(prev, fit)
                {
                    best = Some(if let Some((cur, j)) = best {
                        // Prefer observed material over hallucinating a missing
                        // patch. Ease through disagreement instead of flickering.
                        let weight = |id: u8, q: f32| if id == 1 { 0.15 } else { q.max(0.15) };
                        let a = *w * weight(j, pose.quality);
                        let b = (1. - *w) * weight(k, prev.light.quality);
                        let t = a / (a + b);
                        (mix(old, cur, t), if t > 0.5 { j } else { k })
                    } else {
                        (old, k)
                    });
                }
                if let Some((c, key)) = best {
                    if let Some(q) = high.as_deref_mut() {
                        q[i] = c
                    }
                    *pix = Rgba([
                        c[0].round() as u8,
                        c[1].round() as u8,
                        c[2].round() as u8,
                        key,
                    ]);
                }
            }
        });
    if l.book.overlay {
        condition_plate(
            src,
            &mask,
            &mut target,
            &d,
            expand,
            material.as_deref_mut(),
            managed.as_ref().map(|(_, f)| &**f),
        );
    }
    // Printed overlays sit above the scene. Source edges at the mask boundary
    // are not foreground occluders. Respect explicit guards in both modes.
    let protect = if l.book.overlay {
        vec![0; w * h]
    } else {
        holdout(src, &mask, &target, &d, expand)
    };
    let mut shade = shadow(src, &mask, &target, &d, expand, reach, &guard);
    let stride = src.width() as usize * 4;
    let chunk = &mut src.as_mut()[mask.top as usize * stride..(mask.top as usize + h) * stride];
    let (frame, edits) = local::lines(
        managed.take().map(|(_, f)| f),
        mask.top..mask.top + h as u32,
    );
    chunk
        .par_chunks_mut(stride)
        .zip(edits)
        .with_min_len(24)
        .enumerate()
        .for_each(|(j, (row, mut patch))| {
            for i in 0..w {
                let k = i + j * w;
                let source = target[k][3];
                if source == 0 || protect[k] == 255 {
                    continue;
                }
                let x = i as u32 + mask.left;
                let y = j as u32 + mask.top;
                let loc = x as usize * 4;
                let q = &mut row[loc..loc + 4];
                let keep = 1. - guard.at(x, y) as f32 / 255.;
                let a = if l.book.overlay {
                    let q = ((expand + 2. - d[k]) / expand.max(1.)).clamp(0., 1.);
                    q * q * (3. - 2. * q) * keep
                } else {
                    ((expand + 1.8 - d[k]) / 1.8).clamp(0., 1.) * keep
                };
                let opacity = shade.as_raw()[k] as f32 / 255. * keep;
                let soft = ((expand + 0.18 * reach - d[k]) / (0.18 * reach).max(1.)).clamp(0., 1.);
                if a == 0. && opacity == 0. && soft == 0. {
                    continue;
                }
                let raw = [q[0] as f32, q[1] as f32, q[2] as f32];
                let base = color(&target[k]);
                let ratio = (lum(raw) + 2.) / (lum(base) + 2.);
                let hue = length(sub(raw, mul(base, ratio)));
                let aligned = (1. - (hue - 12.) / 39.).clamp(0., 1.);
                let a = a.max(soft * soft * (3. - 2. * soft) * aligned * keep);
                if let (Some(f), Some(line), Some(precise)) =
                    (frame, patch.as_deref_mut(), material.as_ref())
                {
                    let value = line.at(f, x, y);
                    let material = f.space.light(precise[k]);
                    let mut light = local::rgb(value);
                    if opacity > 0. && a < 1. {
                        let recover = mul(line.code(f, x, y), 1. / (1. - opacity.min(0.65)));
                        let chi = length(sub(recover, precise[k]));
                        let flat = mix(
                            light,
                            f.space.light(recover),
                            (1. - (chi - 30.) / 90.).clamp(0., 1.),
                        );
                        light = mix(
                            flat,
                            material,
                            ((opacity - 0.038) / 0.115).clamp(0., 1.) * aligned * keep,
                        );
                    }
                    if a > 0. || opacity > 0. {
                        line.put(
                            f.space,
                            x,
                            q,
                            local::rgba(
                                if a == 1. {
                                    material
                                } else {
                                    mix(light, material, a)
                                },
                                value[3],
                            ),
                        );
                    }
                    continue;
                }
                let out = match view {
                    "shadow" => mix(raw, [185., 119., 252.], (opacity * 3.).min(1.)),
                    "evidence" => {
                        if a > 0. {
                            mix(
                                raw,
                                if source == 1 {
                                    [254., 166., 55.]
                                } else {
                                    [38., 208., 172.]
                                },
                                0.57 * a,
                            )
                        } else {
                            mix(raw, [174., 98., 255.], (opacity * 3.).min(1.))
                        }
                    }
                    _ => {
                        // In the penumbra keep the texture of this instant and
                        // divide out the estimated falloff. Borrow RGB only where
                        // the original exposure is genuinely occluded.
                        let corrected = if opacity > 0. {
                            let recover = mul(raw, 1. / (1. - opacity.min(0.65)));
                            let chi = length(sub(recover, base));
                            let useshape = ((opacity - 0.038) / 0.115).clamp(0., 1.);
                            let flat = mix(raw, recover, (1. - (chi - 30.) / 90.).clamp(0., 1.));
                            mix(flat, base, useshape * aligned * keep)
                        } else {
                            raw
                        };
                        mix(corrected, base, a)
                    }
                };
                for channel in 0..3 {
                    q[channel] = out[channel].round() as u8;
                }
            }
        });
    let light = if reach > 0. && (cache.is_some() || l.strength > 0. && l.mode != "remove") {
        under_subject(&mut shade, &d, expand);
        // Offsetting an image clipped by the sensor must not paint the
        // entire straight frame border across the new background.
        let border = (reach * 0.13).clamp(5., 32.);
        for (x, y, q) in shade.enumerate_pixels_mut() {
            if q[0] == 0 {
                continue;
            }
            let edge = (x.min(w as u32 - 1 - x)).min(y.min(h as u32 - 1 - y)) as f32;
            let t = (edge / border).min(1.);
            q[0] = (q[0] as f32 * t * t * (3. - 2. * t)).round() as u8;
        }
        Some(Shade {
            left: mask.left,
            top: mask.top,
            dim: src.dimensions(),
            alpha: Arc::new(shade),
        })
    } else {
        None
    };
    if let (Some(cache), Some(before)) = (cache, before) {
        let after = mask.grab(src);
        cache.0 = Some(Cached {
            book: Arc::downgrade(&l.book),
            f,
            expand: l.expand,
            reach: l.shade,
            local_align: l.local_align,
            dim: src.dimensions(),
            before,
            after,
            mask,
            guard,
            shadow: light.clone(),
        });
    }
    Ok(light)
}

// The shadow is unobservable through the opaque foreground. Extend its
// attenuation field inward, otherwise moving the shadow by a few pixels
// reveals an artificial bright ring. No scene colour enters this solve.
fn under_subject(image: &mut GrayImage, distance: &[f32], expand: f32) {
    const S: usize = 4;
    let (a, b) = (image.width() as usize, image.height() as usize);
    let (w, h) = (a.div_ceil(S), b.div_ceil(S));
    let mut cells = vec![0f32; w * h + 1];
    let mut counts = vec![0u8; w * h];
    for (y, line) in image.as_raw().chunks_exact(a).enumerate() {
        for (x, &q) in line.iter().enumerate() {
            if distance[y * a + x] < expand + 2. {
                continue;
            }
            let j = y / S * w + x / S;
            counts[j] += 1;
            cells[j] += q as f32;
        }
    }
    let mut unknown = vec![];
    let nil = w * h;
    for (i, &count) in counts.iter().enumerate() {
        if count > 0 {
            cells[i] /= count as f32
        } else {
            let ids = [i.wrapping_sub(w), i + w, i.wrapping_sub(1), i + 1].map(|j| {
                if j < nil && (i % w).abs_diff(j % w) <= 1 {
                    j
                } else {
                    nil
                }
            });
            let n = ids.iter().filter(|&&j| j != nil).count();
            if n > 0 {
                unknown.push((i, ids, n as f32))
            }
        }
    }
    for pass in 0..24 {
        for k in 0..unknown.len() {
            let (i, [t, b, l, r], n) = unknown[if pass % 2 == 0 {
                k
            } else {
                unknown.len() - 1 - k
            }];
            let s = cells[t] + cells[b] + cells[l] + cells[r];
            cells[i] += 1.42 * (s / n - cells[i]);
        }
    }
    image
        .as_mut()
        .par_chunks_mut(a)
        .enumerate()
        .with_min_len(24)
        .for_each(|(j, line)| {
            let y = (((j as f32 + 0.5) / S as f32) - 0.5).max(0.);
            for (x, q) in line.iter_mut().enumerate() {
                let d = distance[j * a + x];
                if d > expand + 5. {
                    continue;
                }
                let x = (((x as f32 + 0.5) / S as f32) - 0.5).max(0.);
                let row = |y: usize| {
                    let i = y * w + x as usize;
                    cells[i] + (cells[(i + 1).min(y * w + w - 1)] - cells[i]) * x.fract()
                };
                let value = row(y as usize)
                    + (row((y as usize + 1).min(h - 1)) - row(y as usize)) * y.fract();
                let weight = ((expand + 5. - d) / 4.).clamp(0., 1.);
                *q = (*q as f32 * (1. - weight) + value * weight).round() as u8;
            }
        });
}

/// Protect a foreground already composited at the destination. Use the
/// original plate transform, never the moved object's transform. Save only
/// its footprint so that the GPU and CPU draw paths share the same holdout.
pub struct Shield(Vec<(u32, [u8; 4], u8)>);
impl Shield {
    pub fn capture(
        p: &Project,
        c: &Clip,
        t: i64,
        src: &RgbaImage,
        out: &RgbaImage,
    ) -> Option<Self> {
        Self::read(p, c, t, src, out.dimensions(), Some(out))
    }
    pub(crate) fn holdout(p: &Project, c: &Clip, t: i64, src: &RgbaImage) -> Option<GrayImage> {
        let guard = Self::read(p, c, t, src, (p.width, p.height), None)?;
        let mut plane = GrayImage::new(p.width, p.height);
        for (i, _, a) in guard.0 {
            plane.as_mut()[i as usize] = a
        }
        Some(plane)
    }
    fn read(
        p: &Project,
        c: &Clip,
        t: i64,
        src: &RgbaImage,
        (width, height): (u32, u32),
        out: Option<&RgbaImage>,
    ) -> Option<Self> {
        let l = c.lift.as_ref()?;
        if l.guard.is_empty() || l.mode == "copy" {
            return None;
        }
        let g = guard_at(p, c, t, &l.guard)?;
        let base = p.clips.iter().find(|v| {
            !v.hidden
                && v.active(t)
                && matches!(v.kind.as_str(), "video" | "image")
                && belongs(v, c, t)
        })?;
        let hold = Mask::new(src, g, t, 1);
        if hold.map.is_empty() {
            return None;
        }
        let theta = base.val("angle", t).to_radians();
        let (sn, cs) = theta.sin_cos();
        let s = base.val("scale", t);
        let cx = base.val("x", t);
        let cy = base.val("y", t);
        let (w, h) = (hold.map.width() as f64, hold.map.height() as f64);
        let ox = src.width() as f64 * 0.5 - hold.left as f64;
        let oy = src.height() as f64 * 0.5 - hold.top as f64;
        let mx = cx + s * ((w * 0.5 - ox) * cs - (h * 0.5 - oy) * sn);
        let my = cy + s * ((w * 0.5 - ox) * sn + (h * 0.5 - oy) * cs);
        let rx = s * 0.5 * (w * cs.abs() + h * sn.abs()) + 1.;
        let ry = s * 0.5 * (w * sn.abs() + h * cs.abs()) + 1.;
        let mut frozen = Vec::new();
        for y in (my - ry) as u32..((my + ry) as u32).min(height) {
            for x in (mx - rx) as u32..((mx + rx) as u32).min(width) {
                let u = (x as f64 + 0.5 - cx) / s;
                let v = (y as f64 + 0.5 - cy) / s;
                let (i, j) = (u * cs + v * sn + ox - 0.5, v * cs - u * sn + oy - 0.5);
                let (i, j, w, h) = (i as f32, j as f32, w as f32, h as f32);
                if i >= -0.5 && j >= -0.5 && i < w - 0.5 && j < h - 0.5 {
                    let a = if i >= 0. && j >= 0. && i < w - 1. && j < h - 1. {
                        crate::flow::sample(&hold.map, i, j).round() as u8
                    } else {
                        hold.map[(i.round() as u32, j.round() as u32)][0]
                    };
                    if a > 0 {
                        frozen.push((x + y * width, out.map_or([0; 4], |img| img[(x, y)].0), a))
                    }
                }
            }
        }
        Some(Self(frozen))
    }
    pub fn restore(self, out: &mut RgbaImage) {
        let data = out.as_mut();
        for (k, col, a) in self.0 {
            for (c, t) in col.into_iter().enumerate() {
                let q = &mut data[k as usize * 4 + c];
                *q = ((t as u16 * a as u16 + *q as u16 * (255 - a as u16) + 127) / 255) as u8;
            }
        }
    }
}

impl Shade {
    pub fn cast(&self, out: &mut RgbaImage, c: &Clip, t: i64) {
        let Some(l) = &c.lift else { return };
        if l.strength <= 0. {
            return;
        }
        let (si, co) = c.val("angle", t).to_radians().sin_cos();
        let (cx, cy) = (
            c.val("x", t) + l.shift[0] as f64,
            c.val("y", t) + l.shift[1] as f64,
        );
        let s = c.val("scale", t);
        let k = (c.val("opacity", t) * c.fade(t)) as f32 * l.strength / 255.;
        let dx = ((c.rect[0] + c.rect[2] * 0.5) * self.dim.0 as f64) - self.left as f64;
        let dy = ((c.rect[1] + c.rect[3] * 0.5) * self.dim.1 as f64) - self.top as f64;
        let w = self.alpha.width() as f64;
        let h = self.alpha.height() as f64;
        let mx = cx + ((w / 2. - dx) * co - (h / 2. - dy) * si) * s;
        let my = cy + ((w / 2. - dx) * si + (h / 2. - dy) * co) * s;
        let rx = (w * co.abs() + h * si.abs()) * s / 2. + 1.;
        let ry = (w * si.abs() + h * co.abs()) * s / 2. + 1.;
        let width = out.width() as usize;
        out.as_mut()
            .par_chunks_mut(width * 4)
            .enumerate()
            .with_min_len(42)
            .for_each(|(y, line)| {
                if (y as f64 - my).abs() > ry {
                    return;
                }
                for x in (mx - rx) as usize..((mx + rx) as usize).min(width) {
                    let u = (x as f64 + 0.5 - cx) / s;
                    let v = (y as f64 + 0.5 - cy) / s;
                    let (a, b) = (u * co + v * si + dx - 0.5, v * co - u * si + dy - 0.5);
                    // Test the very same rounded coordinates used by bilinear
                    // sampling. A sub-ulp rotation may round onto the last row.
                    let (a, b) = (a as f32, b as f32);
                    if a >= 0. && b >= 0. && a < w as f32 - 1. && b < h as f32 - 1. {
                        let strength = crate::flow::sample(&self.alpha, a, b) * k;
                        if strength > 0. {
                            for q in &mut line[x * 4..x * 4 + 3] {
                                *q = (*q as f32 * (1. - strength).max(0.) + 0.5) as u8;
                            }
                        }
                    }
                }
            });
    }
}
// Decode a stable mip for the entire take. Resizing to a new bounding box
// inside Media::get on every frame used to invalidate the image decoder.
pub fn substitute(
    p: &Project,
    c: &Clip,
    t: i64,
    im: &mut RgbaImage,
    media: &mut Media,
) -> Result<()> {
    replace(p, c, t, im, media, None)
}
pub(crate) fn replace_native(
    p: &Project,
    c: &Clip,
    t: i64,
    im: &mut RgbaImage,
    media: &mut Media,
    f: &mut crate::linear::Film,
    sources: &mut crate::linear::Sources,
) -> Result<()> {
    let Some(l) = c.lift.as_ref().filter(|v| v.mode == "replace") else {
        return Ok(());
    };
    let a = p.asset(&l.replace)?;
    let layer = Clip {
        asset: l.replace.clone(),
        kind: a.kind.clone(),
        ..Clip::default()
    };
    let (native, input) = sources.get(p, &layer, 0, true)?;
    replace(
        p,
        c,
        t,
        im,
        media,
        Some((f, crate::linear::Space::new(input).frame(&native))),
    )
}
fn replace(
    p: &Project,
    c: &Clip,
    t: i64,
    im: &mut RgbaImage,
    media: &mut Media,
    managed: Option<(&mut crate::linear::Film, crate::linear::local::Frame)>,
) -> Result<()> {
    let Some(l) = c.lift.as_ref().filter(|v| v.mode == "replace") else {
        return Ok(());
    };
    let a = p.asset(&l.replace)?;
    let (w, h) = im.dimensions();
    let (dw, dh) = fit(p, p.asset(&c.asset)?);
    let (mut cx, mut cy) = (w as f32 * 0.5, h as f32 * 0.5);
    let (mut rw, mut rh) = (w as f32, h as f32);
    let mut grid = &[][..];
    let (mut si, mut co) = (0., 1.);
    if let Some(rig) = &c.rig
        && let Some(hit) = rig.at(c.local(t))
    {
        cx = hit.center[0] * dw as f32 - (dw as f64 * hit.rect[0]).round() as f32;
        cy = hit.center[1] * dh as f32 - (dh as f64 * hit.rect[1]).round() as f32;
        if hit.soft.is_none()
            && let Some(s) = rig.shapes.iter().find(|s| s.id == hit.key)
        {
            // Use the same inverse map as the geometric matte. A pattern
            // follows the selected surface rather than its axis-aligned box.
            rw = s.rect[2] as f32 * dw as f32 * hit.scale;
            rh = s.rect[3] as f32 * dh as f32 * hit.scale;
            (si, co) = hit.angle.to_radians().sin_cos();
            if hit.grid.len() == 9 {
                grid = &hit.grid
            }
        } else {
            let r = hit.selection(c.raw_motion);
            rw = r[2] as f32 * dw as f32;
            rh = r[3] as f32 * dh as f32;
        }
    }
    let fit_x = (c.rect[2] * dw as f64 / a.w as f64).max(0.001);
    let fit_y = (c.rect[3] * dh as f64 / a.h as f64).max(0.001);
    let scale = (fit_x.max(fit_y) * 1.5)
        .min(1.)
        .min(4096. / a.w.max(a.h) as f64);
    let sw = (a.w as f64 * scale).ceil() as u32;
    let sh = (a.h as f64 * scale).ceil() as u32;
    let (tile, sw, sh, film, field) = if let Some((f, s)) = managed {
        (None, s.im.width(), s.im.height(), Some(f), Some(s))
    } else {
        (
            Some(media.get(&l.replace, a, 0, p.rate(), sw, sh)?),
            sw,
            sh,
            None,
            None,
        )
    };
    let (target, rows) = crate::linear::local::lines(film, 0..h);
    let scale = 1. / (rw / sw as f32).max(rh / sh as f32).max(0.0001);
    im.as_mut()
        .par_chunks_mut(w as usize * 4)
        .zip(rows)
        .with_min_len(24)
        .enumerate()
        .for_each(|(j, (line, mut row))| {
            let y = j as f32 + 0.5 - cy;
            for (i, q) in line.chunks_exact_mut(4).enumerate() {
                if q[3] == 0 {
                    continue;
                }
                let x = i as f32 + 0.5 - cx;
                let (mut u, mut v) = (x * co + y * si, y * co - x * si);
                if !grid.is_empty() {
                    let [du, dv] = crate::motion::residual(grid, u / rw + 0.5, v / rh + 0.5);
                    u -= du * rw;
                    v -= dv * rh;
                }
                let u = (u * scale + sw as f32 * 0.5 - 0.5).clamp(0., (sw - 1) as f32);
                let v = (v * scale + sh as f32 * 0.5 - 0.5).clamp(0., (sh - 1) as f32);
                if let (Some(d), Some(s), Some(row)) = (target, field, row.as_deref_mut()) {
                    let mut p = s.sample(u, v);
                    p[3] *= row.at(d, i as u32, j as u32)[3];
                    row.put(d.space, i as u32, q, p);
                    continue;
                }
                let tile = tile.as_ref().unwrap();
                let (x, y) = (u as u32, v as u32);
                let (r, b) = ((x + 1).min(sw - 1), (y + 1).min(sh - 1));
                let (du, dv) = (u.fract(), v.fract());
                let mut sum = [0.; 3];
                let mut alpha = 0.;
                for (x, y, k) in [
                    (x, y, (1. - du) * (1. - dv)),
                    (r, y, du * (1. - dv)),
                    (x, b, (1. - du) * dv),
                    (r, b, du * dv),
                ] {
                    let pix = tile[(x, y)];
                    let amount = k * pix[3] as f32;
                    sum = add(sum, mul(color(&pix), amount));
                    alpha += amount;
                }
                for k in 0..3 {
                    q[k] = (sum[k] / alpha.max(0.0001)).round() as u8
                }
                q[3] = (q[3] as f32 * alpha / 255.).round() as u8;
            }
        });
    Ok(())
}
pub fn inspect(p: &Project, c: &Clip, t: i64, view: &str, media: &mut Media) -> Result<RgbaImage> {
    let target = crate::template::plate_layer(p, c)?;
    let c = target.as_ref();
    ensure!(
        c.kind == "cutout" && c.active(t),
        "请定位到主体或图形片段内"
    );
    ensure!(
        matches!(view, "clean" | "evidence" | "source" | "shadow"),
        "请选择 source / clean / evidence / shadow，最终合成请用 preview"
    );
    ensure!(view == "source" || c.lift.is_some(), "请先生成底图");
    let mut im = media.take_source(p, c, t)?;
    if view != "source" {
        apply(p, c, t, &mut im, view, None, None)?;
    }
    Ok(im)
}
/// Extend the *difference* between the projected plate and the current
/// surrounding background. Two-pixel grid with a screened Dirichlet solve:
/// a soft seam without copying any encoded logo colours from the interior.
fn condition_plate(
    src: &RgbaImage,
    mask: &Mask,
    target: &mut [Rgba<u8>],
    distance: &[f32],
    expand: f32,
    mut high: Option<&mut [Col]>,
    film: Option<&Film>,
) {
    let (w, h) = (mask.map.width() as usize, mask.map.height() as usize);
    if w.min(h) < 12 || w * h > 450_000 {
        return;
    }
    let (a, b) = (w / 2, h / 2);
    let mut cells = vec![[0f32; 3]; a * b];
    let mut solve = vec![];
    let boundary = (0.60 * expand).clamp(2.7, 4.5);
    for y in 0..b {
        for x in 0..a {
            let i = x + y * a;
            let j = 2 * x + 2 * y * w;
            if distance[j] > boundary + 5. {
                continue;
            }
            let mut total = 0.;
            for k in [j, j + 1, j + w, j + w + 1] {
                if distance[k] < boundary || target[k][3] == 0 {
                    continue;
                }
                let p = color(&src[(mask.left + (k % w) as u32, mask.top + (k / w) as u32)]);
                let q = if let (Some(f), Some(tex)) = (film, high.as_deref()) {
                    sub(
                        f.code(mask.left + (k % w) as u32, mask.top + (k / w) as u32),
                        tex[k],
                    )
                } else {
                    sub(p, color(&target[k]))
                };
                cells[i] = add(cells[i], q);
                total += 1.;
            }
            if total > 0. {
                cells[i] = mul(cells[i], 1. / total);
            } else if target[j][3] > 0 {
                solve.push(i)
            }
        }
    }
    for _ in 0..22 {
        for &i in &solve {
            let x = i % a;
            let mut sum = [0.; 3];
            let mut n = 0.042;
            for j in [i.wrapping_sub(1), i + 1, i.wrapping_sub(a), i + a] {
                if j < cells.len() && (j % a).abs_diff(x) <= 1 {
                    sum = add(sum, cells[j]);
                    n += 1.;
                }
            }
            cells[i] = mix(cells[i], mul(sum, 1. / n), 1.48)
        }
    }
    for (i, q) in target.iter_mut().enumerate() {
        if q[3] == 0 || distance[i] > expand + 2. {
            continue;
        }
        let x = ((i % w) as f32 * 0.5 - 0.25).clamp(0., (a - 1) as f32);
        let y = ((i / w) as f32 * 0.5 - 0.25).clamp(0., (b - 1) as f32);
        let line = |j: usize| {
            mix(
                cells[j * a + x as usize],
                cells[j * a + (x as usize + 1).min(a - 1)],
                x.fract(),
            )
        };
        let delta = mix(
            line(y as usize),
            line((y as usize + 1).min(b - 1)),
            y.fract(),
        );
        if let Some(tex) = high.as_deref_mut() {
            tex[i] = add(tex[i], mul(delta, 0.9))
        }
        for k in 0..3 {
            q[k] = (q[k] as f32 + delta[k] * 0.9).round() as u8
        }
    }
}
