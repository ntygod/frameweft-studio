use super::*;

// When a fast object invalidates the adjacent exposures, compare the
// centre of each stroke with the first clear patch on either side, in
// this frame. Test all directions separately. One bright boundary must
// not decide the opacity of a whole line of type.
pub(super) fn measure(fade: &ink::Fade, view: &View, hole: &Hole) -> Option<(f32, f32)> {
    let edge = fade.edge.as_ref()?;
    let luma = edge.luma.as_ref()?;
    let [left, top, width, height] = view.lettering;
    let w = width as usize;
    if edge.alpha.len() != fade.alpha.len() {
        return None;
    }
    let sample = |i: usize| {
        let x = left + (i % w) as u32 - view.left;
        let y = top + (i / w) as u32 - view.top;
        color(&view.image[(x, y)])
    };
    let mut colors = Vec::new();
    let ink = luma.value(hole.ink);
    let mut sides: [Vec<f32>; 4] = Default::default();
    // Only the opacity fit subsamples very large captions. Repair
    // still processes the full footprint.
    let stride = hole.pixels.len().div_ceil(24_000).max(1);
    for &i in hole.pixels.iter().step_by(stride) {
        let (x, y) = hole.xy(i);
        if x < left + 10 || y < top + 10 || x + 10 >= left + width || y + 10 >= top + height {
            continue;
        }
        let k = ((y - top) * width + x - left) as usize;
        if fade.alpha[k] < 250
            || edge.alpha[k] < 246
            || [k - 1, k + 1, k - w, k + w]
                .iter()
                .any(|&j| fade.alpha[j] < 232)
        {
            continue;
        }
        let lit = sample(k);
        for (side, step) in sides.iter_mut().zip([1, -1, w as isize, -(w as isize)]) {
            let Some(j) = (3..10)
                .map(|r| k.wrapping_add_signed(step * r))
                .find(|&j| edge.alpha[j] < 10 && fade.alpha[j] < 20)
            else {
                continue;
            };
            let base = sample(j);
            let clear = luma.value(base);
            if (ink - clear).abs() > 60.
                && (clear - luma.value(sample(j.wrapping_add_signed(step)))).abs() < 14.
            {
                side.push((luma.value(lit) - clear) / (ink - clear));
                colors.push((sub(lit, base), sub(hole.ink, base)));
            }
        }
    }
    let (mut low, mut high) = (1.0f32, 0.0f32);
    for side in &mut sides {
        if side.len() < 50 {
            return None;
        }
        let mid = side.len() / 2;
        let m = *side.select_nth_unstable_by(mid, f32::total_cmp).1;
        low = low.min(m);
        high = high.max(m);
    }
    let mut samples = sides.into_iter().flatten().collect::<Vec<_>>();
    let mid = samples.len() / 2;
    let a = *samples.select_nth_unstable_by(mid, f32::total_cmp).1;
    if !(0.04..0.62).contains(&a) || high - low > 0.08 {
        return None;
    }
    let fraction =
        samples.iter().filter(|v| (**v - a).abs() < 0.04).count() as f32 / samples.len() as f32;
    let agree = ((0.08 - (high - low)) / 0.055).clamp(0., 1.);
    // A gamma-encoded fade or coloured glow can match luma while
    // leaving the old letter in chroma. Require independent RGB support.
    let inliers = colors
        .iter()
        .filter(|&&(measured, axis)| norm(sub(measured, scale(axis, a))) < 64.)
        .count();
    let color_agreement = ((inliers as f32 / colors.len() as f32 - 0.36) / 0.11).clamp(0., 1.);
    let trust = (((fraction - 0.34) / 0.26).clamp(0., 1.) * agree).min(color_agreement);
    // Above roughly half strength, one level of measurement error
    // is magnified more than twice by the inverse.
    let trust = trust * ((0.62 - a) / 0.10).clamp(0., 1.);
    (trust > 0.).then_some((a, trust))
}

// Luma and chroma see different footprints in 4:2:0. Approximate the
// colour footprint with a separable binomial kernel. The original alpha
// still determines how much detail is available in luma.
pub(super) fn recover(
    fade: &ink::Fade,
    view: &View,
    hole: &Hole,
    filled: &mut [Color],
    strength: &mut [f32],
    opacity: f32,
    trust: f32,
    observed: impl Fn(usize) -> bool,
) -> usize {
    let Some(edge) = &fade.edge else { return 0 };
    let Some(luma) = &edge.luma else { return 0 };
    let [x, y, w, h] = view.lettering;
    let w = w as usize;
    let index = |i: usize| {
        let (u, v) = hole.xy(i);
        let (u, v) = (u.checked_sub(x)? as usize, v.checked_sub(y)? as usize);
        if u < 2 || u + 2 >= w || v < 2 || v + 2 >= h as usize {
            return None;
        }
        Some(u + v * w)
    };
    // The solver has already written aligned neighbours into
    // hole.data. Read the unmodified current exposure for the inverse.
    let mut ground = hole.data.clone();
    let dye = luma.value(hole.ink);
    for &i in &hole.pixels {
        let Some(k) = index(i) else { continue };
        let axis = [1, 4, 6, 4, 1];
        let mut average = 0u32;
        for (j, &wy) in axis.iter().enumerate() {
            let row = k + (j * w) - 2 * w - 2;
            for (z, &wx) in axis.iter().enumerate() {
                average += wy * wx * edge.alpha[row + z] as u32;
            }
        }
        let a = opacity * edge.alpha[k] as f32 / 255.;
        let b = opacity * average as f32 / (256. * 255.);
        let (px, py) = hole.xy(i);
        let pixel = color(&view.image[(px - view.left, py - view.top)]);
        // A bright specular spot can be learned as part of the stroke.
        // If an aligned neighbour predicts the source WITHOUT the ink,
        // a strong subtraction here would cut a dark notch in the shot.
        if observed(i) {
            let base = hole.data[i];
            let actual = norm(sub(pixel, base));
            let expected = norm(sub(hole.ink, base)) * a * a;
            if expected > 42. * 42. && actual < expected * 0.10 && actual < 25. * 25. {
                ground[i] = pixel;
                filled[i] = pixel;
                continue;
            }
        }
        let value = (luma.value(pixel) - a * dye) / (1. - a);
        let color = scale(sub(pixel, scale(hole.ink, b)), 1. / (1. - b));
        ground[i] = add(color, [value - luma.value(color); 3]).map(|p| p.clamp(0., 255.));
    }
    let mut count = 0;
    for &i in &hole.pixels {
        let Some(k) = index(i) else { continue };
        let width = hole.w;
        if i % width < 2 || i % width + 2 >= width || i < 2 * width || i + 2 * width >= ground.len()
        {
            continue;
        }
        // A mismatched antialiased edge can leave thin dark dots. Remove
        // only isolated responses in smooth regions, retaining corners and
        // lines whose neighbours have substantial variation.
        let mut nearby = [[0.; 25]; 3];
        for row in 0..5 {
            let start = i + row * width - 2 * width - 2;
            for col in 0..5 {
                for c in 0..3 {
                    nearby[c][row * 5 + col] = ground[start + col][c];
                }
            }
        }
        let mut range = 0.0f32;
        let mut clipped = ground[i];
        let center = std::array::from_fn(|c| {
            let values = &mut nearby[c];
            values.sort_unstable_by(f32::total_cmp);
            range = range.max(values[19] - values[5]);
            clipped[c] = clipped[c].clamp(values[5] - 3., values[19] + 3.);
            values[7..18].iter().sum::<f32>() / 11.
        });
        let flat = ((32. - range) / 23.).clamp(0., 1.);
        let core = fade.alpha[k] >= 250 && edge.alpha[k] >= 250;
        let amount = trust * if core { 0.96 } else { 0.58 + 0.40 * flat };
        let mut direct = add(clipped, scale(sub(center, clipped), flat * 0.97));
        // A slight error in the matte can cut a dark line into a
        // bright moving detail. Only bridge the rim across a stroke
        // boundary if the recovered colours on both sides agree.
        for r in [2, 3] {
            if r == 3
                && (k % w < r
                    || k % w + r >= w
                    || k < r * w
                    || k + r * w >= w * h as usize
                    || i % width < r
                    || i % width + r >= width
                    || i < r * width
                    || i + r * width >= ground.len())
            {
                continue;
            }
            for (delta, step) in [(r, r), (r * width, r * w)] {
                if edge.alpha[k - step].abs_diff(edge.alpha[k + step]) < 180 {
                    continue;
                }
                let (a, b) = (ground[i - delta], ground[i + delta]);
                let gap = luma.value(a).min(luma.value(b)) - luma.value(direct);
                if gap <= 12. {
                    continue;
                }
                let agree = ((36. - norm(sub(a, b)).sqrt()) / 20.).clamp(0., 1.);
                let weight = agree * ((gap - 12.) / 13.).clamp(0., 1.);
                direct = add(direct, scale(sub(scale(add(a, b), 0.5), direct), weight));
            }
        }
        filled[i] = add(filled[i], scale(sub(direct, filled[i]), amount));
        strength[i] = strength[i].max(amount);
        count += 1;
    }
    count
}
