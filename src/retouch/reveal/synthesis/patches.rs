use super::*;

// Some small parts of a vehicle expose a wheel or a single window
// corner, too little for a similarity fit. Use the reciprocal matches
// as proposals for short translations. A proposal must also predict
// the appearance *around* the hidden stroke better than no motion.
pub(super) fn project(
    target: &View,
    source: &View,
    hole: &Hole,
    (candidates, hints): (&[crate::flow::Pair], &velocity::Field),
    estimates: &mut [Estimate],
    guide: &[Option<(Color, f32)>],
    age: Option<f32>,
) -> usize {
    const STEP: usize = 10;
    let (w, h) = (hole.w, hole.h);
    let (cols, rows) = (w.div_ceil(STEP), h.div_ceil(STEP));
    let (x0, y0) = ((hole.x - target.left) as i32, (hole.y - target.top) as i32);
    let (sw, sh) = target.dims();
    let mut active = vec![false; cols * rows];
    let cell = |i: usize| i % w / STEP + i / w / STEP * cols;
    for &i in &hole.pixels {
        if estimates[i].needs_patch() {
            active[cell(i)] = true;
        }
    }
    let mut field = vec![None; cols * rows];
    let mut tests = Vec::new();
    let mut offsets = Vec::new();
    for (index, used) in active.into_iter().enumerate() {
        if !used {
            continue;
        }
        let x = x0 + (index % cols * STEP + STEP / 2) as i32;
        let y = y0 + (index / cols * STEP + STEP / 2) as i32;
        offsets.clear();
        for pair in candidates {
            if (pair.u[0] - x as f32).powi(2) + (pair.u[1] - y as f32).powi(2) > 92. * 92. {
                continue;
            }
            let dx = (pair.v[0] - pair.u[0]) as i32;
            let dy = (pair.v[1] - pair.u[1]) as i32;
            if dx * dx + dy * dy > 6 {
                offsets.push((dx, dy));
            }
        }
        hints.shifts(
            ((x - x0) as usize).min(w - 1),
            ((y - y0) as usize).min(h - 1),
            (source.source - target.source) as f32,
            &mut offsets,
        );
        if offsets.is_empty() {
            continue;
        }
        offsets.sort_unstable();
        offsets.dedup();
        tests.clear();
        for j in (y - 21..=y + 21).step_by(3) {
            for i in (x - 21..=x + 21).step_by(3) {
                if target.clear_pixel(i as f32, j as f32) {
                    let k = j as usize * sw + i as usize;
                    let v = target.gray[k];
                    tests.push((i, j, v, v.abs_diff(source.gray[k]).min(58) as i32));
                }
            }
        }
        let mut best = 14.;
        let mut shift = None;
        let mut propose = |dx: i32, dy: i32| {
            if x + dx < 21 || y + dy < 21 || x + dx + 21 >= sw as i32 || y + dy + 21 >= sh as i32 {
                return;
            }
            let (mut count, mut before, mut after) = (0i32, 0i32, 0i32);
            for &(u, v, p, diff) in &tests {
                if !source.clear_pixel((u + dx) as f32, (v + dy) as f32) {
                    continue;
                }
                let k = (v + dy) as usize * sw + (u + dx) as usize;
                count += 1;
                before += diff;
                after += p.abs_diff(source.gray[k]).min(58) as i32;
            }
            if count < 24 || count * 4 < tests.len() as i32 || before - after < count * 4 {
                return;
            }
            let loss = after as f32 / count as f32;
            let gain = (before - after) as f32 / count as f32;
            let cost = (loss - (gain * 0.38).min(10.)).max(0.)
                + 1.5
                + 0.018 * ((dx * dx + dy * dy) as f32).sqrt();
            if cost < best {
                shift = Some((dx, dy, cost));
                best = cost;
            }
        };
        for &(dx, dy) in &offsets {
            propose(dx, dy);
        }
        field[index] = shift.map(|(dx, dy, cost)| {
            let center = [dx as f32, dy as f32];
            let pose = crate::flow::Pose {
                center,
                z: [1., 0.],
            };
            let [sx, sy] = refine::refine(target, source, pose, x as f32, y as f32);
            (center[0] + sx, center[1] + sy, cost)
        });
    }
    let mut count = 0;
    for (&i, &line) in hole.pixels.iter().zip(guide) {
        if !estimates[i].needs_patch() {
            continue;
        }
        let k = cell(i);
        let x = i % w;
        let y = i / w;
        let mut best = 16.;
        let mut hit = None;
        for b in (k / cols).saturating_sub(1)..=(k / cols + 1).min(rows - 1) {
            for a in (k % cols).saturating_sub(1)..=(k % cols + 1).min(cols - 1) {
                let Some((dx, dy, base)) = field[b * cols + a] else {
                    continue;
                };
                let u = (x as i32 + x0) as f32 + dx;
                let v = (y as i32 + y0) as f32 + dy;
                if !source.clear(u, v) {
                    continue;
                }
                let d = (a * STEP + STEP / 2).abs_diff(x) as f32;
                let e = (b * STEP + STEP / 2).abs_diff(y) as f32;
                let mut cost = base + 0.38 * d.hypot(e);
                if cost > best {
                    continue;
                }
                // Verify this shift against narrow strips of the actual
                // visible boundary. Adjacent surfaces sharing a block can
                // move independently of each other.
                let mut error_sum = 0.;
                let mut support = 0.;
                for r in [5., 10., 16.] {
                    for (du, dv) in [(0., r), (0., -r), (r, 0.), (-r, 0.)] {
                        let (tx, ty) = ((x as i32 + x0) as f32 + du, (y as i32 + y0) as f32 + dv);
                        if !target.clear_pixel(tx, ty) || !source.clear(u + du, v + dv) {
                            continue;
                        }
                        let src = read(&source.image, u + du, v + dv);
                        let dst = color(&target.image[(tx as u32, ty as u32)]);
                        error_sum += error(src, dst);
                        support += 1.;
                    }
                }
                if support > 0. {
                    cost += 0.23 * ((error_sum / support) - base - 2.).max(0.);
                }
                if let Some((rgb, confidence)) = line {
                    cost += confidence
                        * 0.15
                        * (error(rgb, read(&source.image, u, v)) - 5.).clamp(0., 18.);
                }
                if cost < best {
                    best = cost;
                    hit = Some((u, v));
                }
            }
        }
        if let Some((u, v)) = hit {
            let px = u - (x as i32 + x0) as f32;
            let py = v - (y as i32 + y0) as f32;
            let bias = age.map(|dt| hints.penalty(x, y, px, py, dt));
            estimates[i].vote(&source.image, [u, v], Some(source), best, 17., bias);
            count += 1;
        }
    }
    count
}
