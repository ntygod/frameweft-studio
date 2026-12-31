//! Source-locked clone and gradient-domain healing. Texture comes from
//! measured pixels. Only the slowly changing seam residual is inferred.
use super::*;
use crate::linear::{Film, Native, Sources, Space, local};
use rayon::prelude::*;
type C = [f32; 3];
#[inline]
fn lerp(a: C, b: C, k: f32) -> C {
    if k == 1. {
        b
    } else {
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
    }
}
#[inline]
fn diff(a: C, b: C) -> C {
    std::array::from_fn(|i| a[i] - b[i])
}
#[inline]
fn plus(a: C, b: C) -> C {
    std::array::from_fn(|i| a[i] + b[i])
}
#[inline]
fn weight(a: C, k: f32) -> C {
    a.map(|v| v * k)
}
#[inline]
fn norm2(a: C) -> f32 {
    a[0] * a[0] + a[1] * a[1] + a[2] * a[2]
}
enum Picture<'a> {
    Proxy(&'a RgbaImage),
    Frame(local::Frame<'a>),
    Edited(&'a Film),
}
impl Picture<'_> {
    // The gradient solver works in native code units. Clone stamps retain
    // absolute linear light, even for a donor with different primaries.
    fn sample(&self, v: V, code: Option<Space>) -> Option<(C, f32)> {
        if !v.iter().all(|x| (0.0..=1.).contains(x)) {
            return None;
        }
        let size = match self {
            Self::Proxy(q) => q.dimensions(),
            Self::Frame(f) => f.im.dimensions(),
            Self::Edited(f) => f.base.dimensions(),
        };
        let [x, y] = scale(v, [size.0 as f32, size.1 as f32]).map(|v| v - 0.5);
        let sample = match self {
            Self::Proxy(q) => local::sample(size, x, y, |i, j| {
                let p = q[(i, j)];
                [p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32 / 255.]
            }),
            Self::Frame(f) => f.sample(x, y),
            Self::Edited(f) => local::sample(size, x, y, |i, j| f.at(i, j)),
        };
        let rgb = local::rgb(sample);
        (sample[3] > EPS).then(|| (code.map_or(rgb, |s| s.code(rgb)), sample[3]))
    }
}
enum Reference {
    Byte(Arc<RgbaImage>),
    High(Arc<Native>, Space),
}
impl Reference {
    fn image(&self) -> Picture<'_> {
        match self {
            Self::Byte(q) => Picture::Proxy(q),
            Self::High(q, s) => Picture::Frame(s.frame(q)),
        }
    }
}
#[derive(Default)]
pub struct Brush {
    media: Media,
    linear: Sources,
}
impl Brush {
    fn sample(
        &mut self,
        p: &Project,
        c: &Clip,
        s: &Sample,
        high: bool,
    ) -> Result<Option<Reference>> {
        let Some(f) = s.frame else { return Ok(None) };
        let parent = source(p, c)?;
        let mut src = Clip {
            asset: if s.asset.is_empty() {
                parent.asset.clone()
            } else {
                s.asset.clone()
            },
            offset: f,
            kind: "video".into(),
            ..Default::default()
        };
        let a = p.asset(&src.asset)?;
        src.id = format!("reference-{}", a.id);
        src.kind = a.kind.clone();
        if parent.asset == a.id {
            src.grade = parent.grade.clone()
        }
        if high {
            let (im, input) = self.linear.get(p, &src, 0, true)?;
            return Ok(Some(Reference::High(im, Space::new(input))));
        }
        Ok(Some(Reference::Byte(
            self.media.pixels_for_tools(p, &src, 0)?,
        )))
    }
    // origin is the unplaced source pixel at the top left of dst. A cutout
    // has already been unpremultiplied; leave its original alpha untouched.
    pub(crate) fn apply(
        &mut self,
        p: &Project,
        c: &Clip,
        t: i64,
        dst: &mut RgbaImage,
        mut high: Option<&mut Film>,
        origin: [u32; 2],
        full: Option<&RgbaImage>,
        native: Option<&Native>,
    ) -> Result<()> {
        let Some(stack) = &c.touch else { return Ok(()) };
        if !stack.repairs() {
            return Ok(());
        }
        let dim = full.map_or_else(|| dst.dimensions(), |im| im.dimensions());
        let sz = [dim.0 as f32, dim.1 as f32];
        let [ox, oy] = origin;
        let clip = [ox, oy, dst.width(), dst.height()];
        for m in &stack.marks {
            let Some(s) = m.donor.as_ref() else { continue };
            let Some(warp) = m.visible(c, t) else {
                continue;
            };
            let current = m.at(time(c, t));
            let points = current
                .iter()
                .map(|k| [warp.at(k[0]); 3])
                .collect::<Vec<_>>();
            let anchor = m.warp(c, c.timeline(m.base)).unwrap_or_else(Warp::flat);
            let factor = footprint(&warp, &anchor, current[0][0], sz);
            let Some(tile) = raster::raster(m, &points, sz, clip, factor) else {
                continue;
            };
            let x = tile.x;
            let y = tile.y;
            let rw = tile.w as u32;
            let rh = tile.h as u32;
            // Missing tracking data must not turn a restricted repair
            // into an unrestricted one. Intentional trims are respected.
            if stack.marks.iter().any(|q| {
                !q.hidden
                    && !q.mode.paint()
                    && (c.kind != "cutout" || q.mode == Mode::Protect)
                    && (q.lo..q.hi).contains(&c.local(t))
                    && q.follow != Follow::Fixed
                    && q.warp(c, t).is_none()
            }) {
                continue;
            }
            let limits = if c.kind == "cutout" {
                if stack
                    .marks
                    .iter()
                    .any(|v| !v.hidden && v.mode == Mode::Protect)
                {
                    let mut g = c.clone();
                    g.touch = Some(Arc::new(Stack {
                        isolate: None,
                        empty: false,
                        marks: stack
                            .marks
                            .iter()
                            .filter(|q| q.mode == Mode::Protect)
                            .cloned()
                            .collect(),
                    }));
                    mask(&g, t, dim, [x, y, rw, rh], None)
                } else {
                    None
                }
            } else {
                mask(c, t, dim, [x, y, rw, rh], None)
            };
            let guard = if !m.guard.is_empty() {
                let id = source(p, c)?;
                let f = id.local(t);
                let mut missing = false;
                let layer = p
                    .clips
                    .iter()
                    .filter(|q| {
                        q.kind == "cutout" && q.asset == id.asset && q.matte_id() == m.guard
                    })
                    .find_map(|q| {
                        let at = if q.active(t) && q.local(t) == f {
                            t
                        } else {
                            q.timeline(f)
                        };
                        if q.applies(at) && q.local(at) == f {
                            return Some((q, at));
                        }
                        let (l, h) = q.bounds();
                        missing |= (l..h).contains(&f);
                        None
                    });
                if layer.is_none() && missing {
                    continue;
                }
                layer.map(|(g, at)| {
                    let [x, y, _, _] = crate::coords::pixel_rect(dim, g.region(at));
                    (x, y, cut(full.unwrap_or(dst), g, at))
                })
            } else {
                None
            };
            let reference = self.sample(p, c, s, high.is_some())?;
            let target = high.as_deref();
            let seam = (m.mode != Mode::Clone)
                .then(|| target.map(|q| q.space))
                .flatten();
            let donor = if let Some(r) = &reference {
                r.image()
            } else if let (Some(plate), Some(f)) = (native, target) {
                Picture::Frame(f.space.frame(plate))
            } else if let Some(f) = target {
                Picture::Edited(f)
            } else {
                Picture::Proxy(full.unwrap_or(dst))
            };
            let offset = anchor.unwarp(s.point);
            let origin = current[0][0];
            // A frozen donor on the same surface inherits its angle and
            // scale at the actual source instant, including reverse footage.
            let frozen = s.frame.filter(|_| s.asset.is_empty()).and_then(|f| {
                let ref_time = f - source(p, c).ok()?.local(t) + c.local(t);
                let at = c.timeline(ref_time);
                (c.local(at) == ref_time).then(|| m.warp(c, at)).flatten()
            });
            let capture = frozen.as_ref().unwrap_or(&anchor);
            let anchor_point = capture.at(origin);
            let delta = sub(s.point, anchor_point);
            let texel = inv(sz);
            let step = if s.asset.is_empty() {
                [1., 1.]
            } else {
                let a = p.asset(&s.asset)?;
                scale(m.size, inv([a.w as f32, a.h as f32]))
            };
            let pinned = m.base == c.local(t) || m.keys.iter().any(|k| k.f == c.local(t));
            let coord = |u: V| {
                if s.frame.is_none() {
                    warp.at(add(offset, sub(u, origin)))
                } else if s.asset.is_empty() {
                    add(capture.at(u), delta)
                } else {
                    add(s.point, scale(sub(anchor.at(u), anchor_point), step))
                }
            };
            // Keep the donor and destination immutable for the complete stroke.
            // Only covered pixels need an output slot, even on long 4K diagonals.
            let sample = |x: u32, y: u32, a: f32| -> Cell {
                let Some(u) = warp.from(scale([x as f32 + 0.5, y as f32 + 0.5], texel)) else {
                    return Cell::default();
                };
                let conf = if pinned { 1. } else { warp.evidence(u) };
                if conf <= 0. {
                    return Cell::default();
                }
                let v = coord(u);
                let Some((rgb, k)) = donor.sample(v, seam) else {
                    return Cell::default();
                };
                let cover = guard
                    .as_ref()
                    .and_then(|(sx, sy, m)| {
                        m.get_pixel_checked(x.wrapping_sub(*sx), y.wrapping_sub(*sy))
                    })
                    .map_or(0., |q| q[3] as f32 / 255.);
                let gate = limits.as_ref().map_or(1., |q| q.at(x, y));
                Cell {
                    src: rgb,
                    bg: if let Some(f) = target {
                        if seam.is_some() {
                            f.code(x - ox, y - oy)
                        } else {
                            local::rgb(f.at(x - ox, y - oy))
                        }
                    } else {
                        let p = dst[(x - ox, y - oy)];
                        [p[0] as f32, p[1] as f32, p[2] as f32]
                    },
                    weight: ((1. - a * 3.).max(0.) * (1. - cover) * k * conf).clamp(0., 1.),
                    alpha: (a * gate * k * conf * m.opacity * (1. - cover)).clamp(0., 1.),
                }
            };
            let mut rows = tile
                .a
                .par_chunks(tile.w)
                .map(|row| {
                    row.iter()
                        .enumerate()
                        .filter_map(|(i, &a)| {
                            (a > 0.).then_some(Hit {
                                x: x + i as u32,
                                ..Default::default()
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            if m.mode == Mode::Clone {
                rows.par_iter_mut().enumerate().for_each(|(j, line)| {
                    let v = y + j as u32;
                    for hit in line {
                        let d = sample(hit.x, v, tile.at(hit.x, v));
                        if d.alpha > 0. {
                            hit.rgb = lerp(d.bg, d.src, d.alpha);
                            hit.w = 1.;
                        }
                    }
                });
            } else {
                heal(
                    &mut rows,
                    &tile,
                    [ox, oy, ox + dst.width(), oy + dst.height()],
                    m.diameter * factor,
                    sample,
                    seam,
                );
            }
            for (j, row) in rows.into_iter().enumerate() {
                for hit in row {
                    if hit.w <= 0. {
                        continue;
                    }
                    let at = (hit.x - ox, y + j as u32 - oy);
                    let pixel = &mut dst[at];
                    if pixel[3] == 0 {
                        continue;
                    }
                    let out = weight(hit.rgb, 1. / hit.w);
                    if let Some(f) = high.as_deref_mut() {
                        let a = f.at(at.0, at.1)[3];
                        f.put(at.0, at.1, pixel, local::rgba(out, a))
                    } else {
                        for k in 0..3 {
                            pixel[k] = (out[k] + 0.5) as u8
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
pub(super) fn footprint(now: &Warp, base: &Warp, p: V, sz: V) -> f32 {
    let area = |w: &Warp| {
        let point = w.at(p);
        let d = |a| scale(sub(w.at(add(p, a)), point), sz);
        let (x, y) = (d([0.001, 0.]), d([0., 0.001]));
        (x[0] * y[1] - x[1] * y[0]).abs()
    };
    (area(now) / area(base).max(1e-10)).sqrt().clamp(0.2, 6.)
}
#[derive(Default, Clone, Copy)]
struct Cell {
    src: C,
    bg: C,
    weight: f32,
    alpha: f32,
}
#[derive(Default)]
struct Hit {
    x: u32,
    rgb: C,
    w: f32,
}

// Solve the difference field over overlapping windows. Each core has a
// context halo and an independent taper for blending solutions, so a long
// stroke cannot introduce a tile edge or force an image-sized solver.
fn heal(
    rows: &mut [Vec<Hit>],
    tile: &raster::Tile,
    clip: [u32; 4],
    diameter: f32,
    sample: impl Fn(u32, u32, f32) -> Cell + Sync,
    space: Option<Space>,
) {
    let (x, y, w, h) = (tile.x, tile.y, tile.w as u32, tile.h as u32);
    let large = tile.w * tile.h > 560_000;
    let side = if large { 384u32 } else { w.max(h) };
    let fade = if large { 32u32 } else { 0 };
    let halo = if large {
        (diameter * 0.7).clamp(36., 128.) as u32
    } else {
        6
    };
    for v in (y..y + h).step_by(side as usize) {
        let top = v.saturating_sub(fade).max(y);
        let end = (v + side + fade).min(y + h);
        let strip = &mut rows[(top - y) as usize..(end - y) as usize];
        for u in (x..x + w).step_by(side as usize) {
            let left = u.saturating_sub(fade).max(x);
            let right = (u + side + fade).min(x + w);
            let mut lo = [u32::MAX; 2];
            let mut hi = [0u32; 2];
            for (j, row) in strip.iter().enumerate() {
                let a = row.partition_point(|q| q.x < left);
                let b = row.partition_point(|q| q.x < right);
                if a == b {
                    continue;
                }
                lo[0] = lo[0].min(row[a].x);
                hi[0] = hi[0].max(row[b - 1].x + 1);
                lo[1] = lo[1].min(top + j as u32);
                hi[1] = top + j as u32 + 1;
            }
            if hi[0] == 0 {
                continue;
            }
            let [l, t] = std::array::from_fn(|i| lo[i].saturating_sub(halo).max(clip[i]));
            let (cw, ch) = (
                ((hi[0] + halo).min(clip[2]) - l) as usize,
                ((hi[1] + halo).min(clip[3]) - t) as usize,
            );
            let mut cells = vec![Cell::default(); cw * ch];
            cells
                .par_chunks_mut(cw)
                .enumerate()
                .with_min_len(8)
                .for_each(|(j, line)| {
                    let b = t + j as u32;
                    for (i, d) in line.iter_mut().enumerate() {
                        let a = l + i as u32;
                        *d = sample(a, b, tile.at(a, b));
                    }
                });
            let field = seam(&cells, cw, ch);
            let taper = |i: u32, o: u32| {
                if fade == 0 {
                    return 1.;
                }
                let edge = (i as i64 - o as i64).min((o + side) as i64 - i as i64 - 1);
                let z = ((edge as f32 + 0.5) / (2. * fade as f32) + 0.5).clamp(0., 1.);
                z * z * (3. - 2. * z)
            };
            for (j, row) in strip.iter_mut().enumerate() {
                let b = top + j as u32;
                let a = row.partition_point(|q| q.x < left);
                let wy = taper(b, v);
                for hit in row[a..].iter_mut().take_while(|q| q.x < right) {
                    let n = (b - t) as usize * cw + (hit.x - l) as usize;
                    let d = &cells[n];
                    if d.alpha <= 0. {
                        continue;
                    }
                    let r = wy * taper(hit.x, u);
                    hit.rgb = plus(
                        hit.rgb,
                        weight(
                            if let Some(s) = space {
                                lerp(s.light(d.bg), s.light(plus(d.src, field[n])), d.alpha)
                            } else {
                                lerp(d.bg, plus(d.src, field[n]), d.alpha)
                            },
                            r,
                        ),
                    );
                    hit.w += r;
                }
            }
        }
    }
}

// Harmonic extension of a robust boundary difference. A coarse-to-fine
// Jacobi solve transfers the donor gradients instead of blurring texture.
// Downweight foreign edges (passing hands, highlights) on the seam.
fn seam(p: &[Cell], w: usize, h: usize) -> Vec<C> {
    let mut bins = [[0u32; 511]; 3];
    let mut n = 0;
    for q in p.iter().filter(|q| q.weight > 0.6) {
        n += 1;
        let d = diff(q.bg, q.src);
        for k in 0..3 {
            bins[k][(d[k] + 255.).round().clamp(0., 510.) as usize] += 1
        }
    }
    if n == 0 {
        return vec![[0.; 3]; p.len()];
    }
    let center = bins.map(|row| {
        let mut sum = 0;
        let i = row
            .iter()
            .position(|v| {
                sum += v;
                sum * 2 >= n
            })
            .unwrap_or(255);
        i as f32 - 255.
    });
    let mut layers = vec![];
    let mut field = p
        .iter()
        .map(|q| {
            let err = diff(q.bg, q.src);
            let weight = q.weight / (1. + norm2(diff(err, center)) / 1700.);
            (err, weight)
        })
        .collect::<Vec<_>>();
    let (mut a, mut b) = (w, h);
    while a.min(b) > 6 && a.max(b) > 14 {
        let (wa, hb) = (a.div_ceil(2), b.div_ceil(2));
        let mut next = vec![([0.; 3], 0.); wa * hb];
        for (i, &(v, z)) in field.iter().enumerate() {
            let e = &mut next[(i / a / 2) * wa + (i % a / 2)];
            e.0 = plus(e.0, weight(v, z));
            e.1 += z
        }
        for (v, s) in &mut next {
            *v = weight(*v, 1. / s.max(EPS));
            *s *= 0.25
        }
        layers.push((field, a, b));
        field = next;
        a = wa;
        b = hb
    }
    let mut f = vec![center; a * b];
    let mut tmp = vec![];
    loop {
        tmp.resize(f.len(), [0.; 3]);
        for _ in 0..if f.len() < 1024 { 18 } else { 5 } {
            for j in 0..b {
                for i in 0..a {
                    let ix = j * a + i;
                    let v = plus(
                        plus(f[ix - usize::from(i > 0)], f[ix + usize::from(i + 1 < a)]),
                        plus(
                            f[ix - a * usize::from(j > 0)],
                            f[ix + a * usize::from(j + 1 < b)],
                        ),
                    );
                    let (target, z) = field[ix];
                    let lambda = z * 2.7;
                    tmp[ix] = weight(plus(v, weight(target, lambda)), 1. / (4. + lambda))
                }
            }
            std::mem::swap(&mut tmp, &mut f);
        }
        let Some((observed, wa, hb)) = layers.pop() else {
            return f;
        };
        let mut next = Vec::with_capacity(wa * hb);
        for y in 0..hb {
            for x in 0..wa {
                let a0 = y / 2 * a + x / 2;
                let b0 = (y / 2 + 1).min(b - 1) * a + x / 2;
                let r = usize::from(x / 2 + 1 < a);
                next.push(lerp(
                    lerp(f[a0], f[a0 + r], (x % 2) as f32 * 0.5),
                    lerp(f[b0], f[b0 + r], (x % 2) as f32 * 0.5),
                    (y % 2) as f32 * 0.5,
                ))
            }
        }
        field = observed;
        f = next;
        a = wa;
        b = hb;
    }
}
