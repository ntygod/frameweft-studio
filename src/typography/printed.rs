//! Compare small printed words at their actual placement after layout.
//! Only the editable face, weight, spacing and pose are retained.
use super::{Clip, Row, common_faces, installed, luma, registration::Reference};
use rayon::prelude::*;

pub(super) fn refine(c: &mut Clip, row: &Row) -> bool {
    let [l, t, r, b] = row.bounds;
    let (w, h) = (r - l, b - t);
    let Some(fx) = &c.finish else {
        return false;
    };
    // A long row of capitals on a narrow sign magnifies small errors in
    // letter spacing. Compare its placement as well as the silhouette.
    let capitals = c.original.len() >= 5 && c.original.bytes().all(|b| b.is_ascii_uppercase());
    if !(0.50..0.80).contains(&fx.similarity)
        || !(14..=68).contains(&h)
        || !(2 * h..=14 * h).contains(&w)
        || (luma(row.ink) - luma(row.bg)).abs() < 68.
        || c.align != "center"
        || !crate::compose::enabled(c)
        || c.typeset.as_ref().is_some_and(|s| !s.runs.is_empty())
        || c.original.contains(char::is_whitespace)
        || !capitals && c.original.chars().filter(|x| x.is_lowercase()).count() < 4
    {
        return false;
    }
    let target = Reference::new(row, true);
    let start = target.fit(&mut c.clone());
    let faces = common_faces(&c.original)
        .1
        .iter()
        .filter(|&&f| installed(f))
        .flat_map(|&name| [true, false].map(move |bold| (name, bold)))
        .collect::<Vec<_>>();
    let best = faces
        .par_iter()
        .filter_map(|&(name, bold)| {
            let mut trial = c.clone();
            trial.font = name.into();
            trial.bold = bold;
            trial.text.clone_from(&c.original);
            trial.size = 64.;
            let mut style = fx.clone();
            style.weight = None;
            // Spacing is in em units on this common proof grid. Each candidate
            // is then shaped again with the final optical size and blur.
            [-5., -3., -1., 0., 2.]
                .into_iter()
                .filter_map(|tracking| {
                    style.tracking = tracking;
                    let ink = crate::compose::proof(&trial, &style).ok()?;
                    let factor = h as f32 / (ink.height() as f32 * row.scale);
                    let ratio = w as f32 * ink.height() as f32 / (h as f32 * ink.width() as f32);
                    if !(0.47..=1.65).contains(&ratio) {
                        return None;
                    }
                    let mut candidate = c.clone();
                    candidate.font.clone_from(&trial.font);
                    candidate.bold = bold;
                    candidate.size = (64. * factor) as f64;
                    let f = candidate.finish.as_mut()?;
                    f.weight = None;
                    f.height_ratio = ink.height() as f32 / 64.;
                    f.stretch = ratio;
                    f.tracking = tracking * factor;
                    let rank = target.fit(&mut candidate)
                        - 0.015 * (ratio.ln().abs() + tracking.abs() / 64.);
                    Some((rank, candidate))
                })
                .max_by(|a, b| a.0.total_cmp(&b.0))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((rank, best)) = best
        && rank > 0.68f32.max(start + 0.004)
        && best.finish.as_ref().is_some_and(|f| f.similarity >= 0.70)
    {
        *c = best;
        return true;
    }
    false
}

// A tiny change in side bearings should not outweigh differences in the
// terminals. Compare columns under a monotone shift of up to three pixels.
// This is only a ranking cost, never an adjustment of the rendered word.
pub(super) fn distance(points: &[(f32, f32, f32)], raster: &[f32], cols: usize) -> f32 {
    let rows = raster.len() / cols;
    let mut last = [0f32; 9];
    let mut next = [0f32; 9];
    for x in 0..cols {
        last[0] = f32::INFINITY;
        last[8] = f32::INFINITY;
        for j in 0..7 {
            let i = (x + j).saturating_sub(3).min(cols - 1);
            let mut e = 0.;
            for y in 0..rows {
                e += (points[y * cols + x].2 - raster[y * cols + i]).powi(2);
            }
            let turn = last[j].min(last[j + 2]) + 0.006 * rows as f32;
            next[j + 1] = e + last[j + 1].min(turn);
        }
        std::mem::swap(&mut last, &mut next);
    }
    last[1..8].iter().copied().fold(f32::INFINITY, f32::min)
}
