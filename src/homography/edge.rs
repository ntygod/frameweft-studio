//! Continue a chart through a change of distance or a partial exit.
//! The span suggestion and the edit share the same scale transitions.
use super::*;
use crate::plane::MIN_SCORE;
use anyhow::Result;

pub(crate) fn tracking_size((w, h): (u32, u32)) -> (u32, u32) {
    let k = (1600. / w.max(h) as f32).min(1.);
    ((w as f32 * k).round() as u32, (h as f32 * k).round() as u32)
}

#[derive(Default)]
pub(crate) struct Relay {
    oblique: bool,
    next: Option<Template>,
    good: Option<(i64, Quad)>,
    chain: Option<(i64, Quad)>,
}
impl Relay {
    pub(crate) fn new(oblique: bool) -> Self {
        Self {
            oblique,
            ..Self::default()
        }
    }
    pub(crate) fn follow(
        &mut self,
        template: &mut Template,
        pyr: &Pyramid,
        f: i64,
        margin: f32,
        mut read: impl FnMut(i64) -> Result<Pyramid>,
    ) -> Result<Option<(Quad, f32, u16)>> {
        let mut hit = template.track(pyr);
        if hit.is_some_and(|(_, s, _)| s >= MIN_SCORE) {
            if self.next.is_none()
                && let Some((q, s, _)) = hit
                && s >= 0.6
            {
                self.good = Some((f, q));
            }
            return Ok(hit);
        }
        // Near a change of scale a clear view can be a better template.
        // Relayed matches stay in review: they depend on another pose.
        if self.next.is_none()
            && let Some((g, q)) = self.good
            && template.departed(q)
        {
            self.next = Some(template.relay(&read(g)?, q, margin, (f - g).abs()));
        }
        if let Some(r) = self.next.as_mut()
            && let Some((at, s, cells)) = r.track(pyr)
        {
            if s >= MIN_SCORE {
                hit = Some((at, MIN_SCORE - 0.01, cells));
                if s >= 0.6 {
                    self.chain = Some((f, at));
                }
            } else if let Some((g, q)) = self.chain.take() {
                let mut next = r.relay(&read(g)?, q, margin, (f - g).abs());
                if let Some((at, s, cells)) = next.track(pyr)
                    && s >= MIN_SCORE
                {
                    hit = Some((at, MIN_SCORE - 0.01, cells));
                    *r = next;
                }
            }
        }
        if hit.is_none() && self.oblique {
            hit = template.softened(pyr);
        }
        Ok(hit)
    }
}
/// A short terminal run after three measured poses. The extrapolation
/// proposes where to look and is never accepted without pixel support.
pub(crate) struct Boundary {
    base: [Quad; 3],
    last: [Quad; 2],
    age: u8,
    allow_neighbour: bool,
}
impl Boundary {
    pub(crate) fn new(recent: [(Quad, f32); 3], printed: bool) -> Option<Self> {
        if recent.iter().any(|x| x.1 <= 0.26) {
            return None;
        }
        let base = recent.map(|v| v.0);
        Some(Self {
            base,
            last: [base[0], base[1]],
            age: 0,
            allow_neighbour: printed && recent[0].1 >= 0.45 && crate::plane::inside(base[0]) > 0.95,
        })
    }
    pub(crate) fn observe(
        &mut self,
        context: &Template,
        view: &Pyramid,
        margin: f32,
        previous: impl FnOnce() -> Result<Pyramid>,
    ) -> Result<Option<(Quad, f32, u16)>> {
        if self.age >= 8 {
            return Ok(None);
        }
        self.age += 1;
        let t = self.age as f32;
        let [c, b, a] = self.base;
        let q = std::array::from_fn(|i| {
            std::array::from_fn(|k| {
                let (x0, x1, x2) = (a[i][k], b[i][k], c[i][k]);
                x2 + t * (x2 - x1) + t * (t + 1.) / 2. * (x2 - 2. * x1 + x0)
            })
        });
        if !valid(q) {
            return Ok(None);
        }
        let fraction = crate::plane::inside(q);
        let hit = if fraction <= 0.35 {
            context.exiting(view, q).or_else(|| {
                let cells = if fraction < 0.1 { 1 } else { 2 };
                context.check_cells(view, q, cells).map(|(s, n)| (q, s, n))
            })
        } else if self.allow_neighbour && context.departed(c) {
            let [prev, prior] = self.last;
            let guess =
                std::array::from_fn(|i| std::array::from_fn(|k| 2. * prev[i][k] - prior[i][k]));
            context.adjacent(&previous()?, view, prev, guess, margin)
        } else {
            None
        };
        Ok(hit.map(|(next, score, n)| {
            self.last = [next, self.last[0]];
            (next, score.min(0.47), n)
        }))
    }
}

impl Template {
    // On a low-contrast print a short exposure may no longer have five
    // sharp corners. Compare the coarse pattern in each quarter of the
    // original line. Do not continue through a block of missing letters.
    fn softened(&mut self, pyr: &Pyramid) -> Option<(Quad, f32, u16)> {
        let [w, h] = size(self.prior);
        if self.missing > 3 || w < 66. || h < 22. || w < 1.5 * h {
            return None;
        }
        let seed = self.search(pyr, self.prior, [20, 16], 0.3)?;
        let (q, score, support) = self.refine(pyr, seed, 1)?;
        if score < 0.05 || support < 2 {
            return None;
        }
        let [nw, nh] = size(q);
        if !(0.85..1.17).contains(&(nw / w)) || !(0.85..1.17).contains(&(nh / h)) {
            return None;
        }
        let q = sized(q, 1. / self.dims[0], 1. / self.dims[1]);
        let agreement = self.print_agreement(pyr, q)?;
        self.seed(q);
        // Half-resolution evidence alone can only justify review.
        Some((q, agreement * 0.5, support))
    }
    pub(crate) fn print_agreement(&self, pyr: &Pyramid, q: Quad) -> Option<f32> {
        let map = H::new(sized(q, self.dims[0], self.dims[1])).shrink(2.);
        let mut parts = [Contrast::default(); 4];
        for j in 0..20 {
            for i in 0..48 {
                let u = (i as f32 + 0.5) / 24. - 1.;
                let v = (j as f32 + 0.5) / 10. - 1.;
                parts[i / 12].add(
                    sample(&self.reference, self.reference_map.at(u, v))?,
                    sample(&pyr.0[1], map.at(u, v))?,
                );
            }
        }
        let mut total = 0.;
        for zone in parts {
            let (a, b, c) = zone.covariance();
            if a.min(b) < 240. * 12. || a > 240. * 900. || b > 3. * a {
                return None;
            }
            let r = c / (a * b).sqrt();
            if r < 0.4 {
                return None;
            }
            total += r;
        }
        let mean = 0.25 * total;
        (mean >= 0.51).then_some(mean)
    }

    // Recover a short fast pan at the end of a track. Measure the next
    // exposure against its neighbour at the same scale, then require
    // independent agreement with the original chart as well.
    fn adjacent(
        &self,
        previous: &Pyramid,
        current: &Pyramid,
        q: Quad,
        guess: Quad,
        margin: f32,
    ) -> Option<(Quad, f32, u16)> {
        let [w, h] = self.dims;
        let near = Self::new(previous, q, margin);
        let seed = sized(guess, w, h);
        let range = [(w * 0.06).min(112.) as i32, (h * 0.06).min(76.) as i32];
        let found = near.search(current, seed, range, 0.44)?;
        let (hit, score, support) = near.refine(current, found, 1)?;
        if score < 0.28 || support < 12 {
            return None;
        }
        let hit = sized(hit, 1. / w, 1. / h);
        let (anchor, n) = self.check(current, hit)?;
        // A blurred exposure must have support from several parts of
        // both references. Never continue an unverified prediction.
        (score >= 0.50 || anchor >= 0.10 && n >= 6 && support >= 18).then_some((
            hit,
            score.min(0.47),
            n,
        ))
    }

    // Receding lettering can lose a whole stem to a one-pixel shift
    // even with a good outline match. Compare the interior at like
    // resolution. Change only translation, row scale and shear, never
    // the perspective implied by the surrounding plane.
    pub(crate) fn register(&self, pyr: &Pyramid, q: Quad) -> Option<Quad> {
        let [w, h] = self.dims;
        let seed = sized(q, w, h);
        let [width, height] = size(seed);
        let [rw, rh] = self.scales[0].dims;
        if width < 35.
            || height < 16.
            || width > rw * 0.49
            || height > rh * 0.88
            || height > 55.
            || width < 1.3 * height
        {
            return None;
        }
        let at = H::new(seed);
        let mut samples = Vec::new();
        for j in 0..20 {
            for i in 0..48 {
                let u = (i as f32 + 0.5) / 24. - 1.;
                let v = (j as f32 + 0.5) / 10. - 1.;
                let [x, y] = at.at(u, v);
                if x < 5. || x > w - 5. || y < 5. || y > h - 5. {
                    continue;
                }
                let a = sample(&self.reference, self.reference_map.at(u, v))?;
                samples.push((u, v, x, y, a));
            }
        }
        if samples.len() < 480 {
            return None;
        }
        let agree = |[dx, dy, ax, ay, bx, by]: [f32; 6]| {
            let mut c = Contrast::default();
            for &(u, v, x, y, a) in &samples {
                let Some(b) = sample(
                    &pyr.0[0],
                    [x + dx + ax * u + bx * v, y + dy + ay * u + by * v],
                ) else {
                    return 0.;
                };
                c.add(a, b);
            }
            let (a, b, ab) = c.covariance();
            if a.min(b) < 160. * samples.len() as f32 {
                return 0.;
            }
            ab / (a * b).sqrt()
        };
        let mut params = [0.; 6];
        let start = agree(params);
        if !(0.22..0.92).contains(&start) {
            return None;
        }
        let mut best = start;
        for step in [1., 1., 0.5, 0.25, 0.125] {
            for k in 0..6 {
                let base = params;
                for s in [-step, step] {
                    let mut v = base;
                    v[k] += s;
                    let score = agree(v);
                    if score > best {
                        best = score;
                        params = v;
                    }
                }
            }
        }
        let [dx, dy, ax, ay, bx, by] = params;
        let fit = std::array::from_fn(|i| {
            let [u, v] = CORNERS[i];
            [
                q[i][0] + (dx + ax * u + bx * v) / w,
                q[i][1] + (dy + ay * u + by * v) / h,
            ]
        });
        // A good raw pose is also useful: the temporal fit may move
        // it by a full pixel near a change of direction.
        if best <= 0.49 || (best <= start + 0.018 && best <= 0.74) || !valid(fit) {
            return None;
        }
        Some(fit)
    }

    // The optical spread of a stroke stays several camera pixels wide
    // as the letter recedes. If the measured fringe crosses a short
    // side, include it in the observed chart, never outside the edit.
    pub(crate) fn shoulders(&self, image: &GrayImage, q: Quad) -> Quad {
        let [w, h] = self.dims;
        let mut p = sized(q, w, h);
        let [width, height] = size(p);
        if width >= 0.49 * self.scales[0].dims[0]
            || height > 55.
            || width < 1.3 * height
            || width < 35.
            || height < 16.
        {
            return q;
        }
        let mut moved = false;
        for (i, j, sign) in [(0, 3, 1.), (1, 2, -1.)] {
            let mut support = 0.;
            for step in 0..24 {
                let v = (step as f32 + 0.5) / 24.;
                let [x, y] = std::array::from_fn(|k| p[i][k] + v * (p[j][k] - p[i][k]));
                let read = |d: f32| sample(image, [x + sign * d, y]);
                if let (Some(outside), Some(edge), Some(inside)) = (read(-3.5), read(0.), read(2.))
                {
                    let contrast = inside - outside;
                    let rise = (edge - outside) * contrast.signum();
                    if contrast.abs() > 55. && rise > 14. && rise < contrast.abs() {
                        support += (rise / contrast.abs()).min(0.7);
                    }
                }
            }
            if support > 0.65 {
                let reach = (support * 0.40).clamp(0.9, 2.);
                p[i][0] -= sign * reach;
                p[j][0] -= sign * reach;
                moved = true;
            }
        }
        let expanded = sized(p, 1. / w, 1. / h);
        if moved && valid(expanded) {
            expanded
        } else {
            q
        }
    }

    // Only a sliver of the print remains in shot. The off-screen corners
    // cannot constrain a new homography. Refine just the camera offset
    // using visible interior gradients and a fixed set of samples.
    fn exiting(&self, pyr: &Pyramid, q: Quad) -> Option<(Quad, f32, u16)> {
        let [w, h] = self.dims;
        let warp = H::new(sized(q, w, h));
        let radius = (size(warp.quad())[1] * 0.16).clamp(4., 21.) as i32;
        let inset = radius as f32 + 1.;
        let points: Vec<_> = self.scales[0]
            .points
            .iter()
            .filter_map(|p| {
                let [u, v] = p.uv;
                if u.abs().max(v.abs()) > 1. {
                    return None;
                }
                let [x, y] = warp.at(u, v);
                (x >= inset && x < w - inset && y >= inset && y < h - inset)
                    .then_some((x, y, p.lum))
            })
            .collect();
        if points.len() < 28 {
            return None;
        }
        let mut best = (0., 0., 0.);
        for step in [3, 1] {
            let [a, b] = [best.0 as i32, best.1 as i32];
            let r = if step == 1 { 2 } else { radius };
            for dy in ((b - r).max(-radius)..=(b + r).min(radius)).step_by(step) {
                for dx in ((a - r).max(-radius)..=(a + r).min(radius)).step_by(step) {
                    let mut stat = Contrast::default();
                    for &(x, y, reference) in &points {
                        stat.add(
                            reference,
                            sample(&pyr.0[0], [x + dx as f32, y + dy as f32])?,
                        );
                    }
                    if let Some(score) = stat.agreement()
                        && score > best.2
                    {
                        best = (dx as f32, dy as f32, score);
                    }
                }
            }
        }
        let hit = q.map(|[x, y]| [x + best.0 / w, y + best.1 / h]);
        (best.2 > 0.76 && valid(hit)).then_some((hit, 0.47, 1))
    }
}
