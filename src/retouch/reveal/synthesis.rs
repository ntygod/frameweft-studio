//! A match is useful only where it beats the stationary camera on nearby
//! visible pixels. Combine independent views; keep spatial fill at gaps.
use super::*;
use crate::retouch::texture::{self, Sum};
use rayon::prelude::*;
pub(super) use texture::error;
mod patches;
mod velocity;

impl Sum {
    fn cost(&self, x: usize, y: usize, r: usize) -> f32 {
        let [count, residual, steady] = self.at(x, y, r);
        let coverage = count / ((2 * r + 1) * (2 * r + 1)) as f32;
        if count < 28. || coverage < 0.04 {
            return 100.;
        }
        let gain = (steady - residual) / count;
        residual / count + 2.5 * (1. - coverage) + 1.4 * (2. - gain).max(0.)
            - (gain * 0.34).clamp(0., 7.)
    }
}

#[derive(Default, Clone, Copy)]
struct Estimate {
    best: f32,
    rank: f32,
    weight: f32,
    sum: Color,
    // Negative and positive steps on each axis. A centred difference
    // would average both sides of a one-pixel window frame. Retain all
    // channels where red paint and glass have similar brightness.
    slope: [Color; 4],
    from_still: bool,
}
impl Estimate {
    fn needs_patch(&self) -> bool {
        self.weight <= 0.2 || self.best > 9.
    }

    fn vote(
        &mut self,
        source: &RgbaImage,
        [u, v]: [f32; 2],
        mask: Option<&View>,
        cost: f32,
        limit: f32,
        proximity: Option<f32>,
    ) {
        // Keep the photometric cost for deciding if a match is credible.
        // With two views of a crossing, prefer shorter transports among
        // credible matches without letting one low residual dominate.
        let rank = cost + proximity.unwrap_or_default();
        let falloff = if proximity.is_some() { 1. / 3. } else { 0.9 };
        if self.weight == 0. || cost < self.best {
            self.best = cost;
        }
        if self.weight == 0. || rank < self.rank {
            let k = ((rank - self.rank) * falloff).min(0.).exp();
            self.weight *= k;
            self.sum = scale(self.sum, k);
            self.slope = self.slope.map(|a| scale(a, k));
            self.rank = rank;
        }
        let k = ((self.rank - rank) * falloff).exp() * ((limit - cost) / 6.).min(1.);
        if k < 0.001 {
            return;
        }
        self.weight += k;
        let pixel = read(source, u, v);
        self.sum = add(self.sum, scale(pixel, k));
        for (pair, (dx, dy)) in self.slope.chunks_exact_mut(2).zip([(1., 0.), (0., 1.)]) {
            let step = |sign: f32| {
                let (x, y) = (u + sign * dx, v + sign * dy);
                if mask.is_some_and(|view| !view.clear(x, y)) {
                    return None;
                }
                Some(scale(sub(read(source, x, y), pixel), sign))
            };
            // Never differentiate through type in the donor. Continue
            // the slope on the visible side when only one step is clear.
            let (lo, hi) = (step(-1.), step(1.));
            pair[0] = add(pair[0], scale(lo.or(hi).unwrap_or_default(), k));
            pair[1] = add(pair[1], scale(hi.or(lo).unwrap_or_default(), k));
        }
    }
}

struct Match {
    i: usize,
    position: [f32; 2],
    cost: f32,
    bias: Option<f32>,
}

fn project(
    target: &View,
    source: &View,
    motion: &align::Motion,
    hints: &velocity::Field,
    hole: &Hole,
    candidates: &mut Vec<Match>,
    guide: &[Option<(Color, f32)>],
    age: Option<f32>,
) {
    let (w, h) = (hole.w, hole.h);
    let dx = (hole.x - target.left) as f32;
    let dy = (hole.y - target.top) as f32;
    let pose = motion.pose;
    let field = refine::Field::new(target, source, motion, hole);
    let sums = Sum::new(w, h, |x, y| {
        let [du, dv, extra] = field.at(x, y);
        if extra > 23. {
            return [0.; 3];
        }
        let (x, y) = (x as f32 + dx, y as f32 + dy);
        let [u, v] = pose.apply([x, y]);
        let (u, v) = (u + du, v + dv);
        if !target.clear_pixel(x, y) || !source.clear(u, v) {
            return [0.; 3];
        }
        let current = color(&target.image[(x as u32, y as u32)]);
        let steady = color(&source.image[(x as u32, y as u32)]);
        [
            1.,
            error(current, read(&source.image, u, v)),
            error(current, steady),
        ]
    });
    for (&i, &line) in hole.pixels.iter().zip(guide) {
        let (x, y) = (i % w, i / w);
        let [u, v] = pose.apply([x as f32 + dx, y as f32 + dy]);
        let [du, dv, extra] = field.at(x, y);
        let (u, v) = (u + du, v + dv);
        if !source.clear(u, v) {
            continue;
        }
        // A door pillar and the road beyond it need not agree on motion.
        // Prefer a supported local fit; widen only when the lettering
        // obscures most of that neighbourhood.
        let wide = sums.cost(x, y, 51);
        let mid = sums.cost(x, y, 26).min(wide + 4.);
        let local = sums.cost(x, y, 16).min(mid + 4.);
        let near = sums.cost(x, y, 9).min(local + 3.);
        let mut cost =
            0.81 * near + 0.14 * mid.min(near + 6.) + 0.05 * wide.min(mid + 6.) + 0.55 * extra;
        if cost < 17.
            && let Some((rgb, confidence)) = line
        {
            let diff = error(read(&source.image, u, v), rgb);
            cost += (diff - 6.).clamp(0., 18.) * 0.15 * confidence;
        }
        if cost < 17. {
            let px = u - (x as f32 + dx);
            let py = v - (y as f32 + dy);
            let bias = age.map(|dt| hints.penalty(x, y, px, py, dt));
            candidates.push(Match {
                i,
                position: [u, v],
                cost,
                bias,
            });
        }
    }
}

// A moving foreground can make a perfectly good view of the road fail
// whole-patch registration. Keep the stationary and moving regions separate.
fn clean_view(
    target: &View,
    still: &Still,
    hole: &Hole,
    estimates: &mut [Estimate],
) -> (usize, usize) {
    let motion = (still.source.abs_diff(target.source) <= still.local_limit)
        .then(|| blocks::Blocks::new(target, still, hole));
    let (dx, dy) = (hole.x - target.left, hole.y - target.top);
    let position = |x: usize, y: usize| (x as u32 + dx, y as u32 + dy);
    let sums = Sum::new(hole.w, hole.h, |x, y| {
        let (u, v) = position(x, y);
        if !target.clear_pixel(u as f32, v as f32) {
            return [0.; 3];
        }
        let e = error(color(&target.image[(u, v)]), color(&still.image[(u, v)]));
        [1., e.min(48.), if e > 18. { 1. } else { 0. }]
    });
    let (mut count, mut aligned) = (0, 0);
    for &i in &hole.pixels {
        let (x, y) = (i % hole.w, i / hole.w);
        let score = |r| {
            let [n, sum, bad] = sums.at(x, y, r);
            let coverage = n / ((2 * r + 1) * (2 * r + 1)) as f32;
            if coverage < 0.025 {
                return 100.;
            }
            (sum + 18. * bad) / n + (0.16 - coverage).max(0.) * 26.
        };
        let outer = score(48);
        let middle = score(32).min(outer + 3.);
        let inner = score(16).min(middle + 3.);
        let fixed = 0.4 * (inner + middle) + 0.2 * outer;
        let (u, v) = position(x, y);
        let shifted = motion
            .as_ref()
            .and_then(|m| m.sample(x, y, u, v, still, target))
            .filter(|(_, cost)| *cost < fixed);
        let ((sx, sy), cost) = shifted.unwrap_or(((u, v), fixed));
        let estimate = &mut estimates[i];
        if cost < 13. && (estimate.weight <= 0.20 || cost < estimate.best) {
            let weight = ((13. - cost) / 6.).min(1.);
            if weight > 0.20 {
                *estimate = Estimate::default();
                estimate.vote(&still.image, [sx as f32, sy as f32], None, cost, 13., None);
                estimate.from_still = true;
                count += 1;
                aligned += usize::from(shifted.is_some());
            }
        }
    }
    (count, aligned)
}

// Keep the local gradients of the borrowed exposure, not the step between
// two different exposures. A small screened Poisson solve anchors the
// reconstruction to the original pixels at the boundary of each stroke.
fn settle(hole: &Hole, samples: &[Estimate], filled: &mut [Color]) {
    let w = hole.w;
    let constraints: Vec<_> = hole
        .pixels
        .iter()
        .filter_map(|&i| {
            if i < w || i + w >= filled.len() || i % w == 0 || i % w == w - 1 {
                return None;
            }
            let observation = |j: usize| samples[j].weight > 0.2;
            let gradient = |j: usize, axis: usize| {
                let e = &samples[j];
                scale(e.slope[axis], 1. / e.weight.max(0.2))
            };
            let mut divergence = [0.; 3];
            for (step, axis) in [(1, 0), (w, 1)] {
                let difference = |j, dir: f32| {
                    let change = sub(filled[i], filled[j]);
                    // Use the two measurements that straddle this exact
                    // edge, even when they come from different exposures.
                    let a = 2 * axis + usize::from(dir < 0.);
                    let b = 2 * axis + usize::from(dir > 0.);
                    let slope = match (observation(i), observation(j)) {
                        (true, true) => scale(add(gradient(i, a), gradient(j, b)), 0.5),
                        (true, false) => gradient(i, a),
                        (false, true) => gradient(j, b),
                        (false, false) => return scale(change, 0.49),
                    };
                    add(scale(change, 0.05), scale(slope, 0.95 * dir))
                };
                divergence = add(
                    divergence,
                    add(difference(i - step, 1.), difference(i + step, -1.)),
                );
            }
            let anchor = if observation(i) {
                (0.21 - 0.014 * samples[i].best).clamp(0.03, 0.2)
            } else {
                0.08
            };
            Some((
                i,
                add(scale(filled[i], anchor), divergence),
                1. / (4. + anchor),
            ))
        })
        .collect();
    for pass in 0..18 {
        let visit = |&(i, target, k): &(usize, Color, f32)| {
            let sum = add(
                add(filled[i - 1], filled[i + 1]),
                add(filled[i - w], filled[i + w]),
            );
            filled[i] = scale(add(sum, target), k);
        };
        if pass % 2 == 0 {
            constraints.iter().for_each(visit);
        } else {
            constraints.iter().rev().for_each(visit);
        }
    }
}

pub(super) fn recover(
    target: &View,
    donors: &[&View],
    background: Option<&Still>,
    hole: &mut Hole,
    c: &Clip,
    t: i64,
    (anchor, opposite): (i64, Option<i64>),
) -> Option<Exposure> {
    let (w, h) = (hole.w, hole.h);
    let mut estimates = vec![Estimate::default(); w * h];
    let mut sources = vec![];
    // Registration is independent. Preserve frame order when voting so
    // the same observations yield the same saved correction.
    let views: Vec<_> = donors
        .par_iter()
        .map(|&source| (source, align::moving(target, source)))
        .collect();
    let guide = texture::guide(w, h, &hole.data, &hole.weight, &hole.pixels);
    let hints = velocity::Field::new(
        target,
        hole,
        views
            .iter()
            .map(|(source, (_, pairs))| (source.source, pairs.as_slice())),
    );
    // Bound the working set. The integral image is proportional to the
    // patch area; each motion contributes at most one vote per masked pixel.
    let bytes = 12 * w * h + 4 * std::mem::size_of::<Match>() * hole.pixels.len();
    let batch = ((48 << 20) / bytes.max(1)).clamp(1, 12);
    for group in views.chunks(batch) {
        let found: Vec<_> = group
            .par_iter()
            .map(|(source, (motions, _))| {
                let age = opposite.map(|_| (source.source - target.source) as f32);
                let mut candidates = Vec::new();
                for motion in motions {
                    project(
                        target,
                        source,
                        motion,
                        &hints,
                        hole,
                        &mut candidates,
                        &guide,
                        age,
                    );
                }
                (age, candidates)
            })
            .collect();
        for ((source, (_, pairs)), (age, candidates)) in group.iter().zip(found) {
            let mut votes = candidates.len();
            for m in candidates {
                estimates[m.i].vote(&source.image, m.position, Some(source), m.cost, 18., m.bias);
            }
            votes += patches::project(
                target,
                source,
                hole,
                (pairs, &hints),
                &mut estimates,
                &guide,
                age,
            );
            if votes > 0 {
                sources.push(source.source)
            }
        }
    }
    let still = background.and_then(|frame| {
        let (pixels, aligned) = clean_view(target, frame, hole, &mut estimates);
        if pixels == 0 {
            return None;
        }
        sources.push(frame.source);
        Some(StillSample {
            frame: frame.frame,
            pixels,
            aligned,
        })
    });
    let mut observed = 0;
    for &i in &hole.pixels {
        let e = &estimates[i];
        if e.weight > 0.20 {
            hole.data[i] = scale(e.sum, 1. / e.weight);
            hole.weight[i] = 0.;
            observed += 1;
        }
    }
    if observed < 32 {
        return None;
    }
    let density = Sum::new(w, h, |x, y| [estimates[y * w + x].weight.min(1.), 0., 0.]);
    let mut filled = hole.harmonic(false);
    // Blend in a spatial texture estimate as the fraction of gaps
    // increases. Do not count its pixels as temporal observations.
    let gaps = 1. - observed as f32 / hole.pixels.len() as f32;
    let mix = ((gaps - 0.28) * 3.).clamp(0., 0.84);
    if mix > 0. {
        let known: Vec<_> = hole.weight.iter().map(|&v| v == 0.).collect();
        let mut textured = filled.clone();
        crate::exemplar::extend(w, h, &mut textured, &known);
        for &i in &hole.pixels {
            if !known[i] {
                filled[i] = add(filled[i], scale(sub(textured[i], filled[i]), mix));
            }
        }
    }
    let mut inferred = continuation::bridge(hole, &mut filled);
    let mut rgba = vec![0; w * h * 4];
    for (&i, line) in hole.pixels.iter().zip(guide) {
        let mut strength = inferred[i].max(mix);
        if estimates[i].weight <= 0.20
            && let Some((rgb, confidence)) = line
        {
            let coverage = (density.at(i % w, i / w, 9)[0] / 120.).min(1.);
            filled[i] = add(
                filled[i],
                scale(sub(rgb, filled[i]), confidence * (1. - 0.85 * coverage)),
            );
            strength = strength.max(confidence);
        }
        inferred[i] = strength;
    }
    settle(hole, &estimates, &mut filled);
    let through = crate::template::ink_at(c, t)
        .and_then(|mask| mask.fade.as_ref())
        .and_then(|fade| {
            fading::recover(
                fade,
                c.local(t),
                target,
                hole,
                &mut filled,
                &mut inferred,
                |i| estimates[i].weight > 0.20,
            )
        });
    for &i in &hole.pixels {
        let nearby = density.at(i % w, i / w, 6)[0];
        let a = (nearby * (2. / 169.))
            .clamp(0., 1.)
            .max(inferred[i])
            .max(estimates[i].weight.min(1.));
        if a < 0.02 {
            continue;
        }
        let [r, g, b] = filled[i].map(|k| k.round() as u8);
        rgba[i * 4..][..4].copy_from_slice(&[r, g, b, (a * 255.).round() as u8]);
    }
    Some(Exposure {
        f: c.local(t),
        reference: c.local(anchor),
        opposite: opposite.map(|v| c.local(v)),
        sources,
        observed,
        footprint: Some(samples::Footprint::capture(hole, |i| {
            let e = &estimates[i];
            (e.weight > 0.20, e.from_still)
        })),
        still,
        through,
        rect: c.rect,
        area: [hole.x, hole.y, w as u32, h as u32],
        rgba: Matte::new(rgba),
    })
}
