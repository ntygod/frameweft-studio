//! A chart has three independent spaces: flat print UV, observed material
//! UV and source pixels. The residual warp is piecewise affine *before*
//! perspective, so zero residual reproduces the exact four-point solution.
use crate::{
    action::{Address, Effect, Span},
    homography::{H, size, sized},
    model::*,
    plane::Plane,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

pub(crate) type V = [f32; 2];
#[inline]
pub(crate) fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1]]
}
#[inline]
pub(crate) fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1]]
}
#[inline]
pub(crate) fn mul(a: V, k: f32) -> V {
    [a[0] * k, a[1] * k]
}
#[inline]
pub(crate) fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}
#[inline]
fn cross(a: V, b: V) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}
#[inline]
pub(crate) fn mix(a: V, b: V, k: f32) -> V {
    add(a, mul(sub(b, a), k))
}
#[inline]
pub(crate) fn project(h: H, [u, v]: V) -> V {
    h.at(u * 2. - 1., v * 2. - 1.)
}
#[inline]
pub(crate) fn uv(inv: H, [x, y]: V) -> V {
    inv.at(x, y).map(|s| s * 0.5 + 0.5)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Grid {
    pub cols: usize,
    pub rows: usize,
}
#[derive(Clone, Copy)]
pub(crate) struct Basis(pub [usize; 3], pub [f32; 3]);
impl Basis {
    #[inline]
    pub fn at(self, d: &[V]) -> V {
        let Self([i, j, k], [s, t, u]) = self;
        add(mul(d[i], s), add(mul(d[j], t), mul(d[k], u)))
    }
}
impl Grid {
    pub fn new([w, h]: V, n: usize) -> Self {
        let side = |x: f32| (x * n as f32 / w.max(h)).round().clamp(2., 22.) as usize;
        Self {
            cols: side(w),
            rows: side(h),
        }
    }
    pub(crate) fn len(self) -> usize {
        (self.cols + 1) * (self.rows + 1)
    }
    pub(crate) fn vertex(self, i: usize) -> V {
        [
            (i % (self.cols + 1)) as f32 / self.cols as f32,
            (i / (self.cols + 1)) as f32 / self.rows as f32,
        ]
    }
    pub(crate) fn flat(self) -> Vec<V> {
        (0..self.len()).map(|i| self.vertex(i)).collect()
    }
    #[inline]
    pub(crate) fn basis(self, [u, v]: V) -> Basis {
        let n = self.cols + 1;
        let (x, y) = (u * self.cols as f32, v * self.rows as f32);
        let (l, r) = (
            (x as usize).min(self.cols - 1),
            (y as usize).min(self.rows - 1),
        );
        let (x, y) = (x - l as f32, y - r as f32);
        let i = r * n + l;
        if x + y <= 1. {
            Basis([i, i + 1, i + n], [1. - x - y, x, y])
        } else {
            Basis([i + n + 1, i + n, i + 1], [x + y - 1., 1. - x, 1. - y])
        }
    }
    fn tris(self) -> impl Iterator<Item = [usize; 3]> {
        let n = self.cols + 1;
        (0..self.cols * self.rows).flat_map(move |i| {
            let a = i + i / self.cols;
            [[a, a + 1, a + n], [a + n + 1, a + n, a + 1]]
        })
    }
    pub(crate) fn valid(self, d: &[V]) -> bool {
        let area = 0.084 / (self.cols * self.rows) as f32;
        d.iter().flatten().all(|x| (-0.94..=1.94).contains(x))
            && self
                .tris()
                .all(|[a, b, c]| cross(sub(d[b], d[a]), sub(d[c], d[a])) > area)
    }
    // Project a candidate back into the feasible orientation cone. Starting
    // from a safe solution also protects the in-between poses on a speed ramp.
    pub(crate) fn limit(self, safe: &[V], d: &mut [V]) -> bool {
        if self.valid(d) {
            return false;
        }
        for _ in 0..24 {
            for (a, &b) in d.iter_mut().zip(safe) {
                *a = mix(b, *a, 0.83)
            }
            if self.valid(d) {
                return true;
            }
        }
        d.copy_from_slice(safe);
        true
    }
}
// Matrix-free normal equations. Observations live inside triangles;
// edge differences penalize stretch and second differences penalize bends.
// The same stencils solve the live handle tool and subpixel registration.
pub(crate) struct System {
    eq: Vec<(Basis, f32)>,
    rhs: Vec<V>,
    diag: Vec<f32>,
}
impl System {
    pub fn new(g: Grid, stretch: f32, bending: f32) -> Self {
        let mut s = Self {
            eq: Vec::with_capacity(g.len() * 10),
            rhs: vec![[0.; 2]; g.len()],
            diag: vec![0.; g.len()],
        };
        let n = g.cols + 1;
        for i in 0..g.len() {
            for (stride, room) in [(1, g.cols - i % n), (n, g.rows - i / n)] {
                if room > 0 {
                    s.add(Basis([i, i + stride, i], [-1., 1., 0.]), [0.; 2], stretch)
                }
                if room > 1 {
                    s.add(
                        Basis([i, i + stride, i + 2 * stride], [1., -2., 1.]),
                        [0.; 2],
                        bending,
                    )
                }
            }
            if i % n > 0 && i % n < g.cols && i >= n && i + n < g.len() {
                for j in [n - 1, n + 1] {
                    s.add(
                        Basis([i - j, i, i + j], [1., -2., 1.]),
                        [0.; 2],
                        bending * 0.22,
                    )
                }
            }
        }
        s
    }
    pub fn vertex(&mut self, i: usize, to: V, w: f32) {
        self.add(Basis([i; 3], [1., 0., 0.]), to, w)
    }
    pub fn add(&mut self, b: Basis, to: V, w: f32) {
        if w < 1e-7 {
            return;
        }
        self.eq.push((b, w));
        for (i, k) in b.0.into_iter().zip(b.1) {
            self.rhs[i] = add(self.rhs[i], mul(to, k * w));
            self.diag[i] += k * k * w;
        }
    }
    fn product(&self, x: &[V], out: &mut [V]) {
        out.fill([0.; 2]);
        for &(b, w) in &self.eq {
            let v = mul(b.at(x), w);
            for (i, k) in b.0.into_iter().zip(b.1) {
                out[i] = add(out[i], mul(v, k))
            }
        }
    }
    pub fn solve(&self, x: &mut [V], steps: usize) {
        let mut tmp = vec![[0.; 2]; x.len()];
        self.product(x, &mut tmp);
        let mut r = self
            .rhs
            .iter()
            .zip(&tmp)
            .map(|(&a, &b)| sub(a, b))
            .collect::<Vec<_>>();
        let mut p = vec![[0.; 2]; x.len()];
        let mut last = 1.;
        for step in 0..steps {
            let norm: f32 = r.iter().zip(&self.diag).map(|(&a, &w)| dot(a, a) / w).sum();
            if norm < 1e-14 {
                break;
            }
            for i in 0..x.len() {
                p[i] = add(
                    mul(r[i], 1. / self.diag[i]),
                    mul(p[i], if step == 0 { 0. } else { norm / last }),
                )
            }
            self.product(&p, &mut tmp);
            let den: f32 = p.iter().zip(&tmp).map(|(&a, &b)| dot(a, b)).sum();
            if den < 1e-16 {
                break;
            }
            let k = norm / den;
            for i in 0..x.len() {
                x[i] = add(x[i], mul(p[i], k));
                r[i] = sub(r[i], mul(tmp[i], k))
            }
            last = norm;
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Shape {
    pub f: i64,
    // signed Q14 residual UV, vertex support 0..255
    pub d: Vec<[i16; 3]>,
}
impl Shape {
    pub(crate) fn pack(f: i64, g: Grid, d: &[V], conf: &[f32]) -> Self {
        let pack = |x: f32| (x * 16384.).round() as i16;
        Self {
            f,
            d: d.iter()
                .enumerate()
                .map(|(i, &v)| {
                    let [s, t] = sub(v, g.vertex(i));
                    [pack(s), pack(t), (conf[i] * 255.).clamp(0., 255.) as i16]
                })
                .collect(),
        }
    }
    pub(crate) fn decode(&self, g: Grid) -> Vec<V> {
        self.d
            .iter()
            .enumerate()
            .map(|(i, &[x, y, _])| add(g.vertex(i), [x as f32 / 16384., y as f32 / 16384.]))
            .collect()
    }
    pub fn confidence(&self) -> f32 {
        self.d.iter().map(|v| v[2] as f32).sum::<f32>() / (255. * self.d.len() as f32)
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Pin {
    pub f: i64,
    pub node: usize,
    pub art: bool,
    pub goal: V,
    pub reach: i64,
}
#[derive(Clone, Copy)]
struct Curve {
    p: Pin,
    lo: i64,
    hi: i64,
}
impl Curve {
    fn weight(self, f: f64) -> f32 {
        if f <= self.lo as f64 || f >= self.hi as f64 {
            return 0.;
        }
        let d = self.p.f as f64;
        let x = if f < d {
            (f - self.lo as f64) / (d - self.lo as f64)
        } else {
            (self.hi as f64 - f) / (self.hi as f64 - d)
        };
        (x * x * (3. - 2. * x)) as f32
    }
}

// Compare the actual temporal basis functions. Adding a key can shorten
// another key's influence; include that part in review and in the receipt.
fn pin_windows(c: &Clip, base: i64, x: &Mesh, y: &Mesh) -> Vec<[i64; 2]> {
    let table = |m: &Mesh| {
        m.curves(base)
            .into_iter()
            .map(|k| ((k.p.art, k.p.node, k.p.f), k))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let mut old = table(x);
    let mut windows = Vec::new();
    let mut include = |lo, hi| {
        let [a, b] = crate::rotoscope::presented(c, [lo + 1, hi]);
        if a < b {
            windows.push([a, b]);
        }
    };
    for (id, b) in table(y) {
        if let Some(a) = old.remove(&id) {
            let f = a.p.f;
            if a.p.goal != b.p.goal
                || x.offset(a.p) != y.offset(b.p)
                || (a.p.reach == 0) != (b.p.reach == 0)
            {
                include(a.lo.min(b.lo), a.hi.max(b.hi))
            } else {
                if a.lo != b.lo {
                    include(a.lo.min(b.lo), f)
                }
                if a.hi != b.hi {
                    include(f, a.hi.max(b.hi))
                }
            }
        } else {
            include(b.lo, b.hi)
        }
    }
    for a in old.into_values() {
        include(a.lo, a.hi)
    }
    windows
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mesh {
    pub grid: Grid,
    pub enabled: bool,
    #[serde(default)]
    pub guard: String,
    #[serde(default)]
    pub inside: bool,
    pub pins: Vec<Pin>,
    pub frames: Arc<Vec<Shape>>,
}
impl Mesh {
    pub fn new(grid: Grid) -> Self {
        Self {
            grid,
            enabled: true,
            guard: String::new(),
            inside: false,
            pins: vec![],
            frames: Arc::default(),
        }
    }
    pub fn bytes(&self) -> usize {
        self.pins.capacity() * size_of::<Pin>()
            + self.frames.len() * (size_of::<Shape>() + self.grid.len() * 6)
    }
    pub fn at(&self, f: i64) -> Option<&Shape> {
        self.frames
            .binary_search_by_key(&f, |s| s.f)
            .ok()
            .map(|i| &self.frames[i])
    }
    pub fn check(&self, a: &Plane) -> Result<()> {
        ensure!(
            (2..=22).contains(&self.grid.cols)
                && (2..=22).contains(&self.grid.rows)
                && self.frames.len() <= a.frames.len()
                && self.frames.windows(2).all(|x| x[0].f < x[1].f)
                && self
                    .frames
                    .iter()
                    .all(|s| s.d.len() == self.grid.len() && a.at(s.f).is_some())
                && self.pins.len() <= 8000
                && self.pins.iter().all(|k| k.node < self.grid.len()
                    && k.f.unsigned_abs() < 100000000
                    && (0..=1000000).contains(&k.reach)
                    && k.goal.iter().all(|x| (-1.0..=2.).contains(x))),
            "请检查曲面网格与校正点"
        );
        Ok(())
    }
    fn raw(&self, f: i64) -> Vec<V> {
        let g = self.grid;
        if let Some(s) = self.at(f) {
            let mut data = s.decode(g);
            if !g.valid(&data) {
                g.limit(&g.flat(), &mut data);
            }
            data
        } else {
            g.flat()
        }
    }
    // Shape pins store absolute rectified targets (so a re-track retains
    // the correction), art pins store positions in material UV. Interpolate
    // *offsets* between neighbouring keys of the same handle, not positions.
    // Build compact support per node, clipped at neighbouring constraints
    // and at the atlas key. Isolated corrections override a single exposure
    // and must not shorten an existing trajectory on either side.
    fn curves(&self, base: i64) -> Vec<Curve> {
        let mut out = self
            .pins
            .iter()
            .copied()
            .map(|p| {
                let mut lo = p.f - p.reach - 1;
                let mut hi = p.f + p.reach + 1;
                if !p.art {
                    if p.f > base {
                        lo = lo.max(base)
                    } else {
                        hi = hi.min(base)
                    }
                }
                Curve { p, lo, hi }
            })
            .collect::<Vec<_>>();
        out.sort_unstable_by_key(|c| (c.p.reach == 0, c.p.art, c.p.node, c.p.f));
        for j in 1..out.len() {
            let (a, b) = (out[j - 1].p, out[j].p);
            if b.reach > 0 && a.node == b.node && a.art == b.art {
                out[j - 1].hi = out[j - 1].hi.min(b.f);
                out[j].lo = out[j].lo.max(a.f)
            }
        }
        out
    }
    fn offset(&self, p: Pin) -> V {
        let i = p.node;
        let flat = self.grid.vertex(i);
        let orig = if p.art {
            flat
        } else {
            self.at(p.f).map_or(flat, |s| {
                add(flat, mul([s.d[i][0] as f32, s.d[i][1] as f32], 1. / 16384.))
            })
        };
        sub(p.goal, orig)
    }
    fn displace(&self, f: f64, base: i64, art: bool, d: &mut [V]) -> bool {
        if self.pins.is_empty() || !art && f == base as f64 {
            return false;
        }
        let g = self.grid;
        let mut field = vec![([0.; 2], [0.; 2], 0., false); g.len()];
        for key in self.curves(base) {
            let p = key.p;
            if p.art != art {
                continue;
            }
            let w = key.weight(f);
            if w <= 0. {
                continue;
            }
            let (regular, instant, strong, active) = &mut field[p.node];
            let val = mul(self.offset(p), w);
            if p.reach == 0 {
                *instant = add(*instant, val);
                *strong += w;
            } else {
                *regular = add(*regular, val)
            }
            *active = true
        }
        let rhs = field
            .into_iter()
            .enumerate()
            .filter_map(|(i, (reg, cur, w, active))| {
                active.then_some((i, add(cur, mul(reg, 1. - w))))
            })
            .collect::<Vec<_>>();
        if rhs.is_empty() {
            return false;
        }
        let mut sys = System::new(g, 0.19, 1.);
        for i in 0..g.len() {
            sys.vertex(i, [0.; 2], 0.092)
        }
        for &(i, v) in &rhs {
            sys.vertex(i, v, 5000.)
        }
        let mut offset = vec![[0.; 2]; g.len()];
        sys.solve(&mut offset, 50);
        for &(i, v) in &rhs {
            offset[i] = v
        }
        let safe = d.to_vec();
        for (v, x) in d.iter_mut().zip(offset) {
            *v = add(*v, x)
        }
        g.limit(&safe, d)
    }
}

// Bucket triangles in the rectified domain once. Raster scans reuse the
// previous triangle, so the inverse is two dot products inside a cell.
struct Face {
    a: V,
    r: V,
    s: V,
    base: V,
    x: V,
    y: V,
}
impl Face {
    #[inline]
    fn inverse(&self, v: V) -> Option<V> {
        self.query(v, 0.00001)
    }
    #[inline]
    fn query(&self, v: V, margin: f32) -> Option<V> {
        let z = sub(v, self.a);
        let (s, t) = (dot(self.r, z), dot(self.s, z));
        if s >= -margin && t >= -margin && s + t <= 1. + margin {
            Some(add(self.base, add(mul(self.x, s), mul(self.y, t))))
        } else {
            None
        }
    }
}
pub(crate) struct Map {
    pub grid: Grid,
    pub points: Vec<V>,
    pub bounds: [V; 2],
    faces: Vec<Face>,
    bins: Vec<Vec<usize>>,
    scale: V,
}
impl Map {
    pub fn new(grid: Grid, points: Vec<V>) -> Self {
        let mut lo = [5f32; 2];
        let mut hi = [-5f32; 2];
        for p in &points {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k])
            }
        }
        let mut map = Self {
            grid,
            points,
            bounds: [lo, hi],
            faces: vec![],
            bins: vec![vec![]; grid.rows * grid.cols],
            scale: [
                grid.cols as f32 / (hi[0] - lo[0]),
                grid.rows as f32 / (hi[1] - lo[1]),
            ],
        };
        for ids in grid.tris() {
            let [a, b, c] = ids.map(|i| map.points[i]);
            let [base, x, y] = ids.map(|i| grid.vertex(i));
            let (l, t) = (sub(b, a), sub(c, a));
            let den = 1. / cross(l, t);
            let id = map.faces.len();
            let p = map.cell([a[0].min(b[0]).min(c[0]), a[1].min(b[1]).min(c[1])]);
            let q = map.cell([a[0].max(b[0]).max(c[0]), a[1].max(b[1]).max(c[1])]);
            for j in p[1]..=q[1] {
                for i in p[0]..=q[0] {
                    map.bins[j * grid.cols + i].push(id)
                }
            }
            map.faces.push(Face {
                a,
                r: mul([t[1], -t[0]], den),
                s: mul([-l[1], l[0]], den),
                base,
                x: sub(x, base),
                y: sub(y, base),
            });
        }
        map
    }
    #[inline]
    fn cell(&self, v: V) -> [usize; 2] {
        let z = sub(v, self.bounds[0]);
        [
            ((z[0] * self.scale[0]) as usize).min(self.grid.cols - 1),
            ((z[1] * self.scale[1]) as usize).min(self.grid.rows - 1),
        ]
    }
    #[inline]
    pub fn inverse(&self, v: V, last: &mut usize) -> Option<V> {
        let [l, h] = self.bounds;
        if v[0] < l[0] || v[0] > h[0] || v[1] < l[1] || v[1] > h[1] {
            return None;
        }
        if let Some(p) = self.faces[*last].inverse(v) {
            return Some(p);
        }
        let [x, y] = self.cell(v);
        for &i in &self.bins[y * self.grid.cols + x] {
            if let Some(p) = self.faces[i].inverse(v) {
                *last = i;
                return Some(p);
            }
        }
        None
    }
    #[inline]
    /// Sample a mathematical point on a boundary. The round trip through
    /// the homography can move it a few ulps past the outer triangle.
    /// Raster coverage still uses the tighter half-open geometry above.
    pub fn probe(&self, v: V) -> Option<V> {
        self.inverse(v, &mut 0).or_else(|| {
            let [x, y] = self.cell(v);
            let margin = 1e-5 * self.grid.cols.max(self.grid.rows) as f32;
            self.bins[y * self.grid.cols + x]
                .iter()
                .find_map(|&i| self.faces[i].query(v, margin))
        })
    }
    pub fn at(&self, p: V) -> V {
        self.grid.basis(p).at(&self.points)
    }
}
pub(crate) struct Pose {
    pub skin: Map,
    pub art: Option<Map>,
    pub limited: bool,
    pub support: Vec<f32>,
}
impl Pose {
    pub fn sample(mesh: &Mesh, a: &Plane, c: &Clip, t: i64) -> Self {
        let f = c.local(t);
        let g = mesh.grid;
        let mut skin = mesh.raw(f);
        let measured = |f| {
            mesh.at(f).map_or_else(
                || vec![1.; g.len()],
                |s| s.d.iter().map(|k| k[2] as f32 / 255.).collect::<Vec<_>>(),
            )
        };
        let mut support = measured(f);
        let mut time = f as f64;
        let mut limited = false;
        if let Some((l, r, k)) = c.blend_at(t)
            && a.at(l).is_some()
            && a.at(r).is_some()
        {
            time = l as f64 + k;
            let safe = skin.clone();
            for ((v, x), y) in skin.iter_mut().zip(mesh.raw(l)).zip(mesh.raw(r)) {
                *v = mix(x, y, k as f32)
            }
            for ((v, x), y) in support.iter_mut().zip(measured(l)).zip(measured(r)) {
                *v = x + (y - x) * k as f32
            }
            limited = g.limit(&safe, &mut skin);
        }
        limited |= mesh.displace(time, a.base, false, &mut skin);
        let art = if mesh.pins.iter().any(|p| p.art) {
            let mut p = g.flat();
            limited |= mesh.displace(time, a.base, true, &mut p);
            Some(Map::new(g, p))
        } else {
            None
        };
        Self {
            support,
            skin: Map::new(g, skin),
            art,
            limited,
        }
    }
}

// Convert measured source-frame displacement to a shutter vector in
// material UV through the local inverse Jacobian. Retiming holds and
// reversals must keep the camera blur of the original exposure.
pub(crate) fn shutter(
    a: &Plane,
    mesh: &Mesh,
    f: i64,
    q: crate::plane::Quad,
    amount: f32,
) -> Option<Vec<V>> {
    if amount < 0.065 {
        return None;
    }
    let g = mesh.grid;
    let sample = |i| -> Option<Vec<V>> {
        let h = H::new(a.at(i)?.q);
        Some(mesh.raw(i).into_iter().map(|p| project(h, p)).collect())
    };
    let prev = sample(f - 1);
    let next = sample(f + 1);
    let h = H::new(q);
    let current = mesh
        .raw(f)
        .into_iter()
        .map(|p| project(h, p))
        .collect::<Vec<_>>();
    if prev.is_none() && next.is_none() {
        return None;
    }
    let mut vectors = vec![[0.; 2]; g.len()];
    let n = g.cols + 1;
    for i in 0..g.len() {
        let (x, y) = (i % n, i / n);
        let dx = if x < g.cols {
            sub(current[i + 1], current[i])
        } else {
            sub(current[i], current[i - 1])
        };
        let dy = if y < g.rows {
            sub(current[i + n], current[i])
        } else {
            sub(current[i], current[i - n])
        };
        let det = cross(dx, dy);
        if det <= 1e-10 {
            continue;
        }
        let travel = match (&prev, &next) {
            (Some(p), Some(r)) => mul(sub(r[i], p[i]), 0.5),
            (Some(p), _) => sub(current[i], p[i]),
            (_, Some(r)) => sub(r[i], current[i]),
            _ => [0.; 2],
        };
        vectors[i] = mul(
            [
                cross(travel, dy) / (det * g.cols as f32),
                cross(dx, travel) / (det * g.rows as f32),
            ],
            amount.min(1.) * 0.22,
        )
    }
    Some(vectors)
}

pub fn summary(a: &Plane, c: &Clip) -> Value {
    let Some(m) = &a.mesh else { return Value::Null };
    let mut keys = m
        .pins
        .iter()
        .map(|k| c.timeline(k.f))
        .filter(|&t| c.active(t))
        .collect::<Vec<_>>();
    keys.sort_unstable();
    keys.dedup();
    let worst = m
        .frames
        .iter()
        .filter(|s| {
            c.active(c.timeline(s.f))
                && (s.confidence() < 0.48
                    || s.d.iter().filter(|a| a[2] < 66).count() * 7 > s.d.len())
        })
        .min_by(|a, b| a.confidence().total_cmp(&b.confidence()))
        .map(|s| c.timeline(s.f));
    json!({"enabled":m.enabled,"grid":m.grid,"pins":m.pins.len(),"keys":keys,"guard":m.guard,"inside":m.inside,"weakest":worst,"solved":m.frames.len()})
}
pub fn state(p: &Project, c: &Clip, t: i64) -> Result<Value> {
    let a = c.plane.as_deref().context("请先选取表面")?;
    let m = a.mesh.as_ref().context("请先启用曲面")?;
    details(p, c, t, a, m)
}
fn details(p: &Project, c: &Clip, t: i64, a: &Plane, m: &Mesh) -> Result<Value> {
    ensure!(c.active(t), "所选帧不在图层范围内");
    let f = c.local(t);
    let Some(hit) = a.sample(c, t) else {
        return Ok(json!({"missing":true,"t":t,"f":f}));
    };
    let pose = Pose::sample(m, a, c, t);
    let h = H::new(hit.q);
    let points = pose
        .skin
        .points
        .iter()
        .map(|&p| project(h, p))
        .collect::<Vec<_>>();
    let art = pose.art.as_ref().map(|mark| {
        mark.points
            .iter()
            .map(|&p| project(h, pose.skin.at(p)))
            .collect::<Vec<_>>()
    });
    let keys = m.pins.iter().filter(|k| k.f == f).collect::<Vec<_>>();
    let conf = m
        .at(f)
        .map(|s| s.d.iter().map(|p| p[2]).collect::<Vec<_>>());
    let weak = conf.as_ref().and_then(|v| {
        v.iter()
            .enumerate()
            .filter(|(_, x)| **x < 66)
            .min_by_key(|(_, x)| **x)
            .map(|(i, _)| i)
    });
    Ok(
        json!({"t":t,"f":f,"guardIssue":guard_issue(p,c,t,m),"grid":m.grid,"points":points,"art":art,"confidence":conf,"weak":weak,"limited":pose.limited,"base":f==a.base,"pins":keys,"score":hit.score}),
    )
}
pub const ARGS: &str = "id t action quad rect start end text param decal method density node to art reach between guard inside artwork aspect";
#[derive(Deserialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
enum Mode {
    Track,
    Enable,
    Disable,
    Pin,
    Unpin,
    Guard,
}
#[derive(Deserialize)]
struct Command {
    id: String,
    t: i64,
    action: Mode,
    density: Option<usize>,
    node: Option<usize>,
    to: Option<V>,
    reach: Option<i64>,
    #[serde(default)]
    art: bool,
    #[serde(default)]
    between: bool,
    guard: Option<String>,
    #[serde(default)]
    inside: bool,
}
pub(crate) fn enable(a: &mut Plane, dims: V, density: Option<usize>) -> Result<()> {
    let n = density.unwrap_or(((dims[0].max(dims[1]) / 32.).round() as usize).clamp(6, 16));
    ensure!((3..=22).contains(&n), "网格长边分段数为 3 至 22");
    if let Some(m) = a.mesh.as_mut() {
        ensure!(
            density.is_none() || m.grid == Grid::new(dims, n),
            "已有网格保留原分辨率，以免移动手工钉点"
        );
        m.enabled = true;
    } else {
        a.mesh = Some(Mesh::new(Grid::new(dims, n)))
    }
    Ok(())
}
fn tweak(p: &Project, c: &Clip, a: &Plane, mesh: &mut Mesh, cmd: &Command) -> Result<()> {
    if let Some(guard) = &cmd.guard {
        if !guard.is_empty() {
            let g = p.clip(guard)?;
            ensure!(
                g.kind == "cutout" && g.asset == p.clip(&c.parent)?.asset,
                "请选择同一原片的独立前景"
            );
        }
        mesh.guard = if guard.is_empty() {
            String::new()
        } else {
            p.clip(guard)?.matte_id().to_owned()
        };
        mesh.inside = cmd.inside && !guard.is_empty();
    }
    if !matches!(cmd.action, Mode::Pin | Mode::Unpin) {
        return Ok(());
    }
    let t = cmd.t;
    ensure!(c.active(t), "请在图层时段内校正");
    let f = c.local(t);
    let node = cmd.node.context("请选择一个网格点")?;
    ensure!(node < mesh.grid.len(), "网格点超出范围");
    let at = |k: &Pin| k.f == f && k.art == cmd.art && k.node == node;
    let old = mesh.pins.iter().position(at);
    if cmd.action == Mode::Unpin {
        mesh.pins.remove(old.context("此处没有手工钉点")?);
        return Ok(());
    }
    ensure!(
        cmd.art || f != a.base,
        "底图参考帧定义默认形状，请切换到图案变形或调整四角"
    );
    let point = cmd.to.context("请指定原片坐标 to")?;
    let hit = a.sample(c, t).context("此帧无定位，请校正四角")?;
    let dest = uv(H::new(hit.q).inverse(), point);
    let goal = if cmd.art {
        let map = Pose::sample(mesh, a, c, t).skin;
        map.inverse(dest, &mut 0)
            .or_else(|| {
                // Accept an existing boundary vertex (float round trips can
                // put an edge a few ulps outside the final triangle).
                let delta = sub(map.points[node], dest);
                (dot(delta, delta) < 1e-10).then_some(mesh.grid.vertex(node))
            })
            .context("图案控制点应在表面范围内")?
    } else {
        dest
    };
    let reach = cmd.reach.unwrap_or(8);
    ensure!((0..=1000000).contains(&reach), "影响帧数越界");
    if let Some(i) = old {
        mesh.pins.swap_remove(i);
    }
    ensure!(mesh.pins.len() < 8000, "请分段校正");
    mesh.pins.push(Pin {
        f,
        node,
        art: cmd.art,
        goal,
        reach,
    });
    let mut pose = Pose::sample(mesh, a, c, t);
    // The playhead can be between two exposures on a speed ramp. Convert
    // the dragged position to the corresponding *source* constraint so the
    // handle remains at the cursor after resampling the pose.
    if let Some((l, r, k)) = c.blend_at(t)
        && a.at(l).is_some()
        && a.at(r).is_some()
        && !pose.limited
    {
        let q = if cmd.art {
            pose.art.as_ref().unwrap().points[node]
        } else {
            pose.skin.points[node]
        };
        let time = l as f64 + k;
        let mut w = 1.;
        let mut override_w = 0.;
        for key in mesh
            .curves(a.base)
            .iter()
            .filter(|j| j.p.node == node && j.p.art == cmd.art)
        {
            if at(&key.p) {
                w = key.weight(time)
            } else if key.p.reach == 0 {
                override_w += key.weight(time)
            }
        }
        let w = w * (1. - override_w);
        ensure!(w > 0.04, "当前帧处于插帧边界，请移至最近的源帧");
        mesh.pins.last_mut().unwrap().goal = add(goal, mul(sub(goal, q), 1. / w));
        pose = Pose::sample(mesh, a, c, t);
    }
    ensure!(
        mesh.pins
            .last()
            .unwrap()
            .goal
            .iter()
            .all(|x| (-0.9..=1.9).contains(x)),
        "目标距离表面太远"
    );
    ensure!(!pose.limited, "钉点会挤折网格，请缩短距离或先移动相邻点");
    Ok(())
}

/// One entry point for the local dialog draft, editable project, assistant
/// and proposals. Coordinates are normalized source edges, times timeline.
pub fn execute(
    p: &mut Project,
    v: &Value,
    progress: impl FnMut(f64) -> Result<()>,
) -> Result<Effect> {
    let cmd: Command = serde_json::from_value(v.clone())?;
    let mode = cmd.action;
    let source = p.clip(&cmd.id)?;
    let make = source.plane.is_none();
    ensure!(make || (v.get("artwork").is_none() && v.get("aspect").is_none()), "请用正视编辑修改已有平面的图层和宽高比");
    let id = if make {
        ensure!(
            matches!(mode, Mode::Track | Mode::Enable)
                && matches!(source.kind.as_str(), "video" | "image"),
            "请选择原片或已有的四角图层"
        );
        let mut op = v.clone();
        op["op"] = json!("plane");
        if op.get("rect").is_some() {
            let [x, y, w, h]: [f32; 4] = serde_json::from_value(op["rect"].take())?;
            op.as_object_mut().unwrap().remove("rect");
            op["quad"] = json!([[x, y], [x + w, y], [x + w, y + h], [x, y + h]]);
        }
        if op.get("method").is_none() {
            op["method"] = json!("none")
        }
        crate::plane::edit(p, &op)?
    } else {
        cmd.id.clone()
    };
    let c = p.clip(&id)?;
    let address = Address::of(p, c);
    let plane = c.plane.as_deref().context("请选择表面")?;
    let t = cmd.t;
    let mut affected = None;
    let prior =
        (mode == Mode::Track && cmd.between && !make).then(|| c.plane.as_ref().unwrap().clone());
    if matches!(mode, Mode::Pin | Mode::Unpin | Mode::Guard)
        && let Some(original) = plane.mesh.as_ref().filter(|m| m.enabled)
    {
        let mut mesh = original.clone();
        tweak(p, c, plane, &mut mesh, &cmd)?;
        if cmd.guard.is_none() {
            let windows = pin_windows(c, plane.base, original, &mesh);
            affected = extent(&windows);
        }
        let layer = p
            .clips
            .iter_mut()
            .find(|x| x.id == id)
            .unwrap()
            .plane
            .as_mut()
            .unwrap();
        Arc::make_mut(layer).mesh = Some(mesh);
    } else {
        let mut a = plane.clone();
        if mode != Mode::Disable {
            let parent = p.clip(&c.parent)?;
            let dims = crate::media::fit(p, p.asset(&parent.asset)?);
            let base = a.at(a.base).context("缺少参考帧")?.q;
            enable(
                &mut a,
                size(sized(base, dims.0 as f32, dims.1 as f32)),
                cmd.density,
            )?
        }
        let m = a.mesh.as_mut().context("未启用网格")?;
        tweak(p, c, plane, m, &cmd)?;
        if mode == Mode::Disable {
            m.enabled = false
        }
        a.check(p, c)?;
        p.clips.iter_mut().find(|x| x.id == id).unwrap().plane = Some(Arc::new(a));
    }
    if mode == Mode::Track && p.clip(&p.clip(&id)?.parent)?.kind == "video" {
        crate::plane::follow(p, &id, t, cmd.between, progress)?;
        if let Some(before) = prior {
            let clip = p.clip(&id)?;
            affected = changes(&before, clip).and_then(|ranges| extent(&ranges));
        }
    }
    let mut effect = Effect::created(p, "bend", id);
    if !make {
        effect.before.push(address)
    }
    effect.fields.push("plane".into());
    if affected.is_some() {
        effect.affected = affected
    }
    Ok(effect)
}
fn extent(windows: &[[i64; 2]]) -> Option<Span> {
    Some(Span(
        windows.iter().map(|v| v[0]).min()?,
        windows.iter().map(|v| v[1]).max()?,
    ))
}
// Use actual changed source poses for partial retracks. Only the
// neighbouring exposures can use these poses to compute shutter blur.
pub fn edited_windows(a: &Clip, b: &Clip) -> Option<Vec<[i64; 2]>> {
    changes(a.plane.as_ref()?, b)
}
fn changes(a0: &Plane, b: &Clip) -> Option<Vec<[i64; 2]>> {
    let b0 = b.plane.as_ref()?;
    let (x, y) = (a0.mesh.as_ref()?, b0.mesh.as_ref()?);
    if x.grid != y.grid
        || x.enabled != y.enabled
        || x.guard != y.guard
        || x.inside != y.inside
        || a0.base != b0.base
        || a0.atlas.data != b0.atlas.data
        || a0.decal != b0.decal
        || a0.aspect != b0.aspect
        || a0.artwork != b0.artwork
        || a0.protect != b0.protect
        || a0.method != b0.method
        || a0.halo != b0.halo
    {
        return None;
    }
    let mut result = pin_windows(b, a0.base, x, y);
    if a0.frames != b0.frames || x.frames != y.frames {
        let mut changed = a0
            .frames
            .iter()
            .chain(b0.frames.iter())
            .map(|h| h.f)
            .collect::<Vec<_>>();
        changed.sort_unstable();
        changed.dedup();
        let mut spans: Vec<[i64; 2]> = Vec::new();
        for f in changed {
            if a0.at(f) == b0.at(f) && x.at(f) == y.at(f) {
                continue;
            }
            if let Some(last) = spans.last_mut()
                && last[1] >= f - 1
            {
                last[1] = f + 2;
            } else {
                spans.push([f - 1, f + 2]);
            }
        }
        for span in spans {
            let [lo, hi] = crate::rotoscope::presented(b, span);
            if hi > lo {
                result.push([lo, hi])
            }
        }
    }
    (!result.is_empty()).then_some(result)
}

// An unfinished gesture only changes the small list of constraints. Keep
// an immutable prefix per document, never clone the project or replay other
// gestures on a pointer move. No frame buffers live in the draft.
#[derive(Default)]
pub struct Draft {
    base: std::sync::Weak<Plane>,
    revision: String,
    id: String,
    prefix: Vec<Value>,
    mesh: Option<Mesh>,
}
impl Draft {
    fn solve(&mut self, p: &Project, c: &Clip, request: &Value) -> Result<Mesh> {
        if let Some(revision) = request.get("base") {
            ensure!(revision == &p.revision, "工程已改变，请重新打开网格")
        }
        let a = c.plane.as_ref().context("请先选取表面")?;
        let ops = request["pins"].as_array().context("缺少钉点列表")?;
        let reuse = self.revision == p.revision
            && self.id == c.id
            && self.base.as_ptr() == Arc::as_ptr(a)
            && ops.starts_with(&self.prefix);
        let mut mesh = if reuse { self.mesh.clone() } else { None }
            .or_else(|| a.mesh.clone())
            .context("先启用曲面")?;
        ensure!(mesh.enabled, "请先启用曲面");
        for v in &ops[if reuse { self.prefix.len() } else { 0 }..] {
            let cmd: Command = serde_json::from_value(v.clone())?;
            ensure!(
                v["op"] == "bend"
                    && cmd.id == c.id
                    && matches!(cmd.action, Mode::Pin | Mode::Unpin | Mode::Guard),
                "请选择当前表面的钉点"
            );
            tweak(p, c, a, &mut mesh, &cmd)?;
        }
        if request["gesture"] != true && (!reuse || ops.len() != self.prefix.len()) {
            self.revision = p.revision.clone();
            self.base = Arc::downgrade(a);
            self.id = c.id.clone();
            self.prefix.clone_from(ops);
            self.mesh = Some(mesh.clone());
        }
        Ok(mesh)
    }
    pub fn observe(&mut self, p: &Project, c: &Clip, t: i64, request: &Value) -> Result<Value> {
        let mesh = self.solve(p, c, request)?;
        details(p, c, t, c.plane.as_ref().unwrap(), &mesh)
    }
    pub fn preview(&mut self, p: &Project, c: &Clip, request: &Value) -> Result<Clip> {
        let mesh = self.solve(p, c, request)?;
        let mut result = c.clone();
        if request["pins"].as_array().is_none_or(Vec::is_empty) {
            return Ok(result);
        }
        Arc::make_mut(result.plane.as_mut().unwrap()).mesh = Some(mesh);
        Ok(result)
    }
}
/// A linked cutout receives the print on its unplaced pixels. The source
/// clip still owns timing and registration. Split mattes share an origin.
pub fn attachment(c: &Clip) -> Option<&str> {
    let m = c.plane.as_ref()?.mesh.as_ref()?;
    (m.enabled && m.inside && !m.guard.is_empty()).then_some(m.guard.as_str())
}
pub fn receiver<'a>(p: &'a Project, c: &Clip, t: i64) -> Option<&'a Clip> {
    matte_at(p, c, t, attachment(c)?)
}
fn guard_issue(p: &Project, c: &Clip, t: i64, m: &Mesh) -> Option<&'static str> {
    if !m.enabled || m.guard.is_empty() {
        return None;
    }
    match matte_at(p, c, t, &m.guard) {
        Some(g) if m.inside && g.hidden => Some("hidden"),
        Some(_) => None,
        None if m.inside => Some("no_subject"),
        None => Some("no_guard"),
    }
}
pub(crate) fn matte_at<'a>(p: &'a Project, c: &Clip, t: i64, id: &str) -> Option<&'a Clip> {
    let source = p.clip(&c.parent).ok()?;
    p.clips.iter().find(|g| {
        g.kind == "cutout"
            && (g.id == id || g.matte_id() == id)
            && g.asset == source.asset
            && g.applies(t)
            && g.local(t) == source.local(t)
    })
}

pub fn handles(p: &Project, c: &Clip, t: i64) -> Result<Value> {
    use crate::coords::{Placement, SourceUv};
    let a = c.plane.as_deref().context("请选择曲面")?;
    let m = a.mesh.as_ref().context("曲面未启用")?;
    let Some(hit) = a.sample(c, t) else {
        return Ok(Value::Null);
    };
    let parent = p.clip(&c.parent)?;
    let frame = Placement::displayed(p, receiver(p, c, t).unwrap_or(parent), t)?;
    let pose = Pose::sample(m, a, c, t);
    let h = H::new(hit.q);
    let canvas = |p: V| frame.canvas(SourceUv(project(h, p).map(f64::from))).0;
    let (w, l) = crate::media::fit(p, p.asset(&parent.asset)?);
    let dims = a.design_size(w, l)?;
    let v = [
        c.val("x", t) as f32 / dims[0] + 0.5,
        c.val("y", t) as f32 / dims[1] + 0.5,
    ];
    let centre = canvas(pose.skin.at(pose.art.as_ref().map_or(v, |a| a.at(v))));
    let (x, y) = (m.grid.cols, m.grid.rows);
    let n = x + 1;
    let ring = (0..x)
        .chain((0..y).map(|i| i * n + x))
        .chain((1..=x).rev().map(|j| y * n + j))
        .chain((1..=y).rev().map(|i| i * n))
        .map(|i| canvas(pose.skin.points[i]))
        .collect::<Vec<_>>();
    Ok(json!({"outline":ring,"center":centre}))
}
