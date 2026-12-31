//! A second fit for solid lettering on live backgrounds. Reflections and
//! highlights can have the right hue but lack the body of a letter. Try a
//! tighter mask, and let agreement with the actual transcription decide.
use super::*;

// The colour of a keyline follows the stroke for a few pixels and then
// disappears. A dark window behind the word can have the same median, but
// remains just as common beyond the alleged edge.
pub(super) fn keyline(edges: &[Vec<Color>], ink: Color) -> Option<(usize, Color)> {
    if edges.len() < 5 || edges[2].len() < 24 {
        return None;
    }
    let shade = middle(&edges[2]);
    let thick = band_width(edges, ink, shade, 2);
    if thick.is_some() || edges[1].len() < 24 {
        return thick;
    }
    // The first band mixes antialiasing and stroke. Estimate the latter
    // from its darker half before checking that it falls off immediately.
    let mut first = edges[1].clone();
    let k = first.len() / 2;
    first.select_nth_unstable_by(k, |a, b| luma(*a).total_cmp(&luma(*b)));
    band_width(edges, ink, middle(&first[..k]), 1).filter(|(w, _)| *w == 1)
}

fn band_width(
    edges: &[Vec<Color>],
    ink: Color,
    shade: Color,
    start: usize,
) -> Option<(usize, Color)> {
    if luma(ink) - luma(shade) < 96. {
        return None;
    }
    let support = |band: &[Color]| {
        if band.len() < 16 {
            return 0.;
        }
        let n = band.iter().filter(|&&p| dist(p, shade) < 33.).count();
        n as f32 / band.len() as f32
    };
    let mut inside = support(&edges[start]);
    let mut best = (0., 0);
    for i in start..edges.len() - 1 {
        if inside < (if i == 1 { 0.38 } else { 0.46 }) || edges[i + 1].len() < 16 {
            break;
        }
        let outside = support(&edges[i + 1]);
        if inside - outside > best.0 {
            best = (inside - outside, i);
        }
        inside = outside;
    }
    (best.0 >= 0.20).then_some((best.1, shade))
}

impl Row {
    // A dark keyline can outvote a yellow or white face. Look for another
    // dense colour repeated across the interior, even on a light background.
    pub(super) fn other_faces(&self) -> Vec<Color> {
        let (w, h) = (self.w, self.h);
        let mut hist = vec![(0usize, [0.; 3], 0u32); 4096];
        for (i, &p) in self.raw.iter().enumerate() {
            let (x, y) = (i % w, i / w);
            if x < w / 16
                || x >= w - w / 16
                || y < h / 10
                || y >= h - h / 10
                || dist(p, self.ink) < 72.
            {
                continue;
            }
            let [r, g, b] = p.map(|v| (v as usize / 16).min(15));
            let (n, sum, bits) = &mut hist[(r << 8) + (g << 4) + b];
            *n += 1;
            *bits |= 1 << (x * 24 / w);
            for k in 0..3 {
                sum[k] += p[k];
            }
        }
        hist.retain(|(n, _, bits)| *n >= 24.max(w * h / 64) && bits.count_ones() >= 6);
        hist.sort_by_key(|(n, _, bits)| std::cmp::Reverse(n * bits.count_ones() as usize));
        let mut faces = Vec::new();
        for (n, sum, _) in hist {
            let core = sum.map(|v| v / n as f32);
            if faces.iter().all(|&old| dist(old, core) > 48.) {
                faces.push(core);
                if faces.len() == 2 {
                    break;
                }
            }
        }
        faces
    }

    // A white sky can dominate all the margins of an outlined title.
    // Remove only the connected exterior of the proposed colour. Keep
    // the hypothesis only if it explains the supplied letters better.
    fn enclosed(&self) -> Option<Self> {
        let (w, h) = (self.w, self.h);
        let mut trial = self.clone();
        let mask = trial.mask.as_mut();
        let mut todo = Vec::new();
        for (i, v) in mask.iter_mut().enumerate() {
            let (x, y) = (i % w, i / w);
            if (x == 0 || x + 1 == w || y == 0 || y + 1 == h) && *v >= 64 {
                *v = 0;
                todo.push(i);
            }
        }
        if todo.is_empty() {
            return None;
        }
        while let Some(i) = todo.pop() {
            let (x, y) = (i % w, i / w);
            for j in [
                i - x.min(1),
                i + (w - 1 - x).min(1),
                i - w * y.min(1),
                i + w * (h - 1 - y).min(1),
            ] {
                if mask[j] >= 64 {
                    mask[j] = 0;
                    todo.push(j);
                }
            }
        }
        trial.close_to_ink()
    }

    // Preserve the antialiased rim of each stroke. Requiring only the core
    // colour everywhere would make the estimated type thinner.
    fn close_to_ink(&self) -> Option<Self> {
        let (w, h) = (self.w, self.h);
        let distances: Vec<_> = self
            .raw
            .iter()
            .zip(self.mask.iter())
            .map(|(&p, &a)| if a == 0 { f32::MAX } else { dist(p, self.ink) })
            .collect();
        let mass = self.mask.iter().filter(|&&v| v >= 128).count();
        let concentrated = distances.iter().filter(|&&d| d < 6.).count();
        let limit = if concentrated >= 20 && concentrated * 3 >= mass {
            6.
        } else {
            24.
        };
        let mut cols = vec![0; w];
        let mut rows = vec![0; h];
        let mut count = 0;
        for (i, &d) in distances.iter().enumerate() {
            if d < limit {
                cols[i % w] += 1;
                rows[i / w] += 1;
                count += 1;
            }
        }
        if count < 20 || count * 3 < mass {
            return None;
        }
        let extent = |bins: &[usize], divisor: usize| {
            let min = (*bins.iter().max().unwrap() / divisor).max(2);
            let lo = bins.iter().position(|&n| n >= min)?;
            let hi = bins.iter().rposition(|&n| n >= min)?;
            Some((lo.saturating_sub(1), (hi + 2).min(bins.len())))
        };
        let (left, right) = extent(&cols, 4)?;
        let (top, bottom) = extent(&rows, 9)?;
        let mut trial = self.clone();
        let [mut l, mut t, mut r, mut b] = [w, h, 0, 0];
        for (i, v) in trial.mask.as_mut().iter_mut().enumerate() {
            if *v == 0 {
                continue;
            }
            let (x, y) = (i % w, i / w);
            let col = x.saturating_sub(1)..(x + 2).min(w);
            let touches = (left..right).contains(&x)
                && (top..bottom).contains(&y)
                && (y.saturating_sub(1)..(y + 2).min(h)).any(|j| {
                    distances[j * w + col.start..j * w + col.end]
                        .iter()
                        .any(|&d| d < limit)
                });
            if !touches {
                *v = 0;
            } else if *v >= 128 {
                l = l.min(x);
                t = t.min(y);
                r = r.max(x + 1);
                b = b.max(y + 1);
            }
        }
        if r <= l + 2 || b <= t + 3 {
            return None;
        }
        trial.bounds = [l, t, r, b];
        Some(trial)
    }

    pub(super) fn solid(
        &self,
        text: &str,
        p: &Project,
        c: &Clip,
        previous: f32,
    ) -> Option<(Self, Fit)> {
        if self.h < 10 || self.w < 16 {
            return None;
        }
        let test = |trial: Row| {
            // A counter or a reflection can be very clear in isolation.
            // It cannot explain a whole line spanning several characters.
            let [l, t, r, b] = trial.bounds;
            let letters = text.chars().filter(|c| c.is_alphanumeric()).count();
            if letters > 1
                && ((r - l) * 3 < self.bounds[2] - self.bounds[0]
                    || (r - l) * 5 < letters * (b - t))
            {
                return None;
            }
            let candidate = match_face(text, &trial, p, c).ok()?;
            (candidate.value > 0.58_f32.max(previous + 0.045)).then_some((trial, candidate))
        };
        if let Some(trial) = self.close_to_ink()
            && trial.bounds != self.bounds
            && let Some(fit) = test(trial)
        {
            return Some(fit);
        }
        if previous >= 0.66 {
            return None;
        }
        if let Some(trial) = self.enclosed().and_then(test) {
            return Some(trial);
        }
        for core in self.other_faces() {
            if let Ok(alt) = Self::segment(
                self.raw.clone(),
                self.w,
                self.h,
                self.bg,
                core,
                self.scale,
                self.views,
                None,
            ) && let Some(fit) = alt
                .enclosed()
                .and_then(test)
                .or_else(|| test(alt.close_to_ink().unwrap_or(alt)))
            {
                return Some(fit);
            }
        }
        None
    }
}
