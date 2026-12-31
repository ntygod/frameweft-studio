//! Two independently registered clean views. Reject a bad view before
//! blending. A large disagreement is a choice of source, not a dissolve.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, serde::Serialize)]
pub(crate) struct Plan {
    pub frames: [Option<i64>; 2],
    secondary: f32,
}
impl Plan {
    pub(crate) fn new(source: &Clip, c: &Clip, t: i64) -> Self {
        let first = source_frame(source, c, t);
        let mut plan = Self {
            frames: [first, None],
            secondary: 0.,
        };
        // An explicit splice, a single hand-picked plate, and older
        // projects without an observation of the original ink keep their
        // exact single-view behaviour.
        if c.ink_support.is_some()
            && c.clean_switch.is_none()
            && let (Some(a), Some(b)) = (c.clean_frame, c.clean_other)
            && a != b
        {
            let f = source.local(t);
            let nearer = f.abs_diff(a).min(f.abs_diff(b)) as f32;
            let k = nearer / a.abs_diff(b) as f32;
            if f > a.min(b) && f < a.max(b) && k >= 0.08 {
                plan.frames[1] = if first == Some(a) { Some(b) } else { Some(a) };
                plan.secondary = k;
            }
        }
        plan
    }
}

#[derive(Default)]
pub(super) struct Inputs<'a> {
    pub images: [Option<&'a RgbaImage>; 2],
    pub protected: &'a [(u32, u32, f32)],
    pub plan: Plan,
}
pub(crate) struct Images {
    pub first: Option<Arc<RgbaImage>>,
    second: Option<Arc<RgbaImage>>,
    plan: Plan,
}
impl Images {
    pub(super) fn inputs<'a>(&'a self, protected: &'a [(u32, u32, f32)]) -> Inputs<'a> {
        Inputs {
            protected,
            images: [self.first.as_deref(), self.second.as_deref()],
            plan: self.plan,
        }
    }
}

pub(crate) fn load(
    media: &mut Media,
    p: &Project,
    parent: &Clip,
    c: &Clip,
    t: i64,
) -> Result<Images> {
    let plan = Plan::new(parent, c, t);
    let first = plate(media, p, parent, c, t)?;
    let second = if let Some(f) = plan.frames[1]
        && c.repair == "detail"
    {
        let asset = p.asset(&parent.asset)?;
        ensure!(f >= 0 && f < p.frames(asset), "背景帧超出原片，请重新选取");
        let (w, h) = fit(p, asset);
        Some(media.get(&format!("{}:plate:{f}", c.id), asset, f, p.rate(), w, h)?)
    } else {
        None
    };
    Ok(Images {
        first,
        second,
        plan,
    })
}

struct View<'a> {
    alignment: Align,
    flow: Option<Warp>,
    im: &'a RgbaImage,
    native: Option<local::Frame<'a>>,
    index: usize,
    weight: f32,
    guide: Vec<Sums>,
}
impl View<'_> {
    // Refit the exposure on unprinted, native samples without changing the
    // byte-domain registration or the source decision used by diagnostics.
    fn exposure(&mut self, hole: &Hole, dst: &Film) {
        let Some(bg) = self.native else {
            return;
        };
        let a = &mut self.alignment;
        let mut delta = [0.; 3];
        let mut votes = 0.;
        for i in (0..hole.data.len()).step_by((hole.data.len() / 2048).max(1)) {
            if hole.weight[i] > 0. || hole.guided && hole.context[i] != Control::Clear {
                continue;
            }
            let (x, y) = hole.xy(i);
            let (u, v) = (x as f32 + a.dx, y as f32 + a.dy);
            if u < 0.
                || v < 0.
                || u >= (bg.im.width() - 1) as f32
                || v >= (bg.im.height() - 1) as f32
            {
                continue;
            }
            let sample = bg.sample(u, v);
            let e = sub(
                sub(dst.code(x, y), bg.space.code(local::rgb(sample))),
                a.bias,
            );
            let k = sample[3] / (1. + norm(e) / 9.).powi(2);
            delta = add(delta, scale(e, k));
            votes += k;
        }
        if votes > 12. {
            a.bias = add(a.bias, scale(delta, 1. / votes).map(|q| q.clamp(-1., 1.)));
        }
    }

    fn registered(&self, hole: &Hole, i: usize) -> (Color, f32) {
        let r = self.alignment;
        let (x, y) = hole.xy(i);
        let off = self
            .flow
            .as_ref()
            .map(|f| f.sample(i % hole.w, i / hole.w))
            .unwrap_or(Node {
                weight: 1.,
                ..Default::default()
            });
        let (sx, sy) = (x as f32 + r.dx + off.dx, y as f32 + r.dy + off.dy);
        let sample = if let Some(bg) = self.native {
            bg.space.code(local::rgb(bg.sample(sx, sy)))
        } else {
            read(self.im, sx, sy)
        };
        (
            add(sample, add(r.bias, off.delta)),
            self.weight * off.weight,
        )
    }
}

// Keep the donor's texture where its visible neighbourhood fits. Near
// parallax or a newly exposed edge, propagate the local colour error and
// gradually prefer surrounding real samples. Never feed a repaired pixel
// or a protected foreground sample back into this fit.
type Sums = [f32; 8];

fn diffuse(map: &mut [Sums], width: usize) {
    // Separable exponential kernel. Both passes carry the normalizer as
    // the last component, so missing pixels contribute no black border.
    #[inline]
    fn accumulate(row: &mut Sums, previous: Sums) {
        for (v, x) in row.iter_mut().zip(previous) {
            *v += 0.776 * x;
        }
    }
    for row in map.chunks_exact_mut(width) {
        for i in 1..width {
            let p = row[i - 1];
            accumulate(&mut row[i], p);
        }
        for i in (0..width - 1).rev() {
            let p = row[i + 1];
            accumulate(&mut row[i], p);
        }
    }
    for i in width..map.len() {
        let p = map[i - width];
        accumulate(&mut map[i], p);
    }
    for i in (0..map.len() - width).rev() {
        let p = map[i + width];
        accumulate(&mut map[i], p);
    }
}

struct Sample {
    raw: Color,
    colour: Color,
    weight: f32,
    estimated: f32,
}

impl View<'_> {
    fn guide(&mut self, hole: &Hole, native: Option<&Film>) {
        // The warp grid already has a size limit. Flat, well registered
        // views need neither a second traversal nor these working planes.
        if !hole.guided || self.flow.is_none() {
            return;
        }
        let mut map = vec![[0.; 8]; hole.data.len()];
        for (i, cell) in map.iter_mut().enumerate() {
            if hole.weight[i] > 0. || hole.context[i] == Control::Excluded {
                continue;
            }
            let dst = if let Some(film) = native {
                let (x, y) = hole.xy(i);
                film.code(x, y)
            } else {
                hole.data[i]
            };
            let error = sub(dst, self.registered(hole, i).0);
            let chroma = sub(error, [lum(error); 3]);
            let influence = 1. / (1. + norm(chroma) / 2600.);
            *cell = [
                dst[0],
                dst[1],
                dst[2],
                error[0],
                error[1],
                error[2],
                (norm(error) / 3.).sqrt(),
                1.,
            ]
            .map(|x| x * influence);
        }
        diffuse(&mut map, hole.w);
        self.guide = map;
    }

    fn sample(&self, hole: &Hole, i: usize) -> Sample {
        let (raw, weight) = self.registered(hole, i);
        let mut s = Sample {
            raw,
            colour: raw,
            weight,
            estimated: 0.,
        };
        if let Some(&[r, g, b, du, dv, dw, error, total]) = self.guide.get(i)
            && total > 0.001
        {
            let residual = error / total;
            let trust = 1. / (1. + (residual / 33.).powi(2));
            let corrected = add(raw, scale([du, dv, dw], 0.72 / total));
            s.estimated = 1. - trust;
            s.colour = add(
                scale(corrected, trust),
                scale([r, g, b], s.estimated / total),
            );
            s.weight /= 1. + (residual / 10.).powi(2);
        }
        s
    }
}

// Break a disagreement using real colours immediately outside the old
// print. A near plate can contain a new object entirely inside the hole,
// in which case its registration residual alone cannot reject it.
fn local_vote(hole: &Hole, i: usize, a: Color, b: Color) -> Option<bool> {
    let (x, y) = (i % hole.w, i / hole.w);
    let mut support = [0.; 2];
    let mut seen = 0;
    for (step, limit) in [
        (1, hole.w - 1 - x),
        (-1, x),
        (hole.w as isize, hole.h - 1 - y),
        (-(hole.w as isize), y),
    ] {
        let mut j = i;
        for distance in 1..=limit.min(36) {
            j = j.wrapping_add_signed(step);
            if hole.weight[j] > 0.
                || (!hole.context.is_empty() && hole.context[j] != Control::Clear)
            {
                continue;
            }
            let k = 1. / (2. + distance as f32);
            for (sample, score) in [a, b].into_iter().zip(&mut support) {
                *score += k / (1. + norm(sub(hole.data[j], sample)) / 675.);
            }
            seen += 1;
            break;
        }
    }
    if seen >= 2
        && support[0].max(support[1]) > 0.03
        && (support[0] - support[1]).abs() > 0.26 * (support[0] + support[1])
    {
        return Some(support[1] > support[0]);
    }
    None
}

pub(super) struct Registered<'a> {
    main: View<'a>,
    alternate: Option<View<'a>>,
    plan: Plan,
    conflicts: usize,
    estimated: usize,
    consensus: Option<bool>,
    used: [bool; 2],
}
impl<'a> Registered<'a> {
    pub fn fit(
        inputs: Inputs<'a>,
        hole: &Hole,
        inferred: bool,
        fine: Option<&Fine<'a>>,
    ) -> Result<Self, &'static str> {
        let fit = |index: usize| -> Result<View<'a>, &'static str> {
            let im = inputs.images[index].ok_or("未采用干净背景帧")?;
            let alignment = hole.align(im, hole.guided)?;
            let flow = if inferred && alignment.mae > 3.8 {
                hole.refine(im, &alignment)
            } else {
                None
            };
            if alignment.mae >= 6.5 && flow.is_none() {
                return Err("局部配准没有足够支持");
            }
            let phase = if index == 0 {
                1. - inputs.plan.secondary
            } else {
                inputs.plan.secondary
            };
            let mut view = View {
                alignment,
                flow,
                im,
                native: fine.and_then(|f| f.plates[index]),
                index,
                guide: vec![],
                weight: phase / (3. + alignment.mae).powi(2),
            };
            if let Some(f) = fine {
                view.exposure(hole, f.dst);
            }
            view.guide(hole, fine.map(|f| &*f.dst));
            Ok(view)
        };
        let mut alt = if inputs.images[1].is_some() {
            fit(1).ok()
        } else {
            None
        };
        let main = match fit(0) {
            Ok(v) => v,
            Err(reason) => alt.take().ok_or(reason)?,
        };
        // Interior pixels of a wide glyph have no reliable visible
        // neighbours. A consistent vote along its border can break ties.
        let consensus = alt.as_ref().and_then(|other| {
            let mut votes = [0usize; 2];
            for &i in hole
                .pixels
                .iter()
                .step_by(hole.pixels.len().div_ceil(384).max(1))
            {
                let a = main.sample(hole, i).colour;
                let b = other.sample(hole, i).colour;
                if norm(sub(a, b)) > 3. * 14. * 14.
                    && let Some(second) = local_vote(hole, i, a, b)
                {
                    votes[usize::from(second)] += 1;
                }
            }
            let total = votes[0] + votes[1];
            (total >= 12 && votes[0].max(votes[1]) * 5 >= total * 4).then_some(votes[1] > votes[0])
        });
        let mut used = [false; 2];
        if alt.is_none() {
            used[main.index] = true;
        }
        Ok(Self {
            main,
            alternate: alt,
            plan: inputs.plan,
            conflicts: 0,
            estimated: 0,
            consensus,
            used,
        })
    }

    pub fn colour(&mut self, hole: &Hole, i: usize, mask: bool) -> Color {
        let marker = [255., 57., 100.];
        let left = self.main.sample(hole, i);
        let Some(alt) = &self.alternate else {
            self.estimated += usize::from(left.estimated >= 0.5);
            return if mask { marker } else { left.colour };
        };
        let right = alt.sample(hole, i);
        let (a, b) = (left.colour, right.colour);
        let (aw, bw) = (left.weight, right.weight);
        let clash = norm(sub(a, b)) > 3. * 14. * 14.;
        // Correcting the seam must not conceal disagreement in the plates.
        self.conflicts += usize::from(clash || norm(sub(left.raw, right.raw)) > 3. * 14. * 14.);
        // Discontinuities between two equally good registrations often
        // indicate an occluder or a moving edge hidden by the old letters.
        // Never smear a plausible edge into its competing position.
        let k = if clash {
            let decisive =
                (left.estimated > 0. || right.estimated > 0.) && aw.max(bw) > 3. * aw.min(bw);
            if decisive
                .then_some(bw > aw)
                .or_else(|| local_vote(hole, i, a, b))
                .or(self.consensus)
                .unwrap_or(bw > aw)
            {
                1.
            } else {
                0.
            }
        } else {
            bw / (aw + bw).max(f32::MIN_POSITIVE)
        };
        self.estimated += usize::from(left.estimated * (1. - k) + right.estimated * k >= 0.5);
        self.used[self.main.index] |= k < 1.;
        self.used[alt.index] |= k > 0.;
        if mask {
            marker
        } else {
            add(a, scale(sub(b, a), k))
        }
    }
    pub fn report(&self, n: usize) -> Value {
        let frames = (0..2)
            .filter(|&i| self.used[i])
            .filter_map(|i| self.plan.frames[i])
            .collect::<Vec<_>>();
        let r = self.main.alignment;
        json!({"method":"plate","localFlow":self.main.flow.is_some() || self.alternate.as_ref().is_some_and(|s|s.flow.is_some()),
            "pixels":n,"dx":r.dx,"dy":r.dy,"mae":r.mae,"bias":r.bias,"sourceFrames":frames,"conflictPixels":self.conflicts,"estimatedPixels":self.estimated})
    }
}
