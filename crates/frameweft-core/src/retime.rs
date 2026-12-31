//! Source time is expressed in project-frame units, never in decoder ordinals.
//! A trim moves the window into an immutable curve. It never refits the curve.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Serialize, Deserialize, Default, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Sampling {
    Nearest,
    #[default]
    Flow,
}

/// t, source edge, incoming and outgoing source frames per output frame.
type Knot = (i64, f64, f64, f64);
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Curve {
    pub knots: Vec<Knot>,
    pub sampling: Sampling,
    pub smooth: bool,
}
impl Curve {
    pub fn end(&self) -> i64 {
        self.knots.last().map_or(0, |x| x.0)
    }
    pub fn backwards(&self) -> bool {
        self.knots
            .windows(2)
            .find(|k| (k[1].1 - k[0].1).abs() > 1e-8)
            .is_some_and(|k| k[1].1 < k[0].1)
    }
    pub fn turning(&self) -> bool {
        let mut last = 0;
        for pair in self.knots.windows(2) {
            let sign = Self::dir(pair[0].1, pair[1].1);
            if sign != 0 {
                if last != 0 && last != sign {
                    return true;
                }
                last = sign
            }
        }
        false
    }
    fn dir(x: f64, y: f64) -> i8 {
        if y > x + 1e-8 {
            1
        } else if y < x - 1e-8 {
            -1
        } else {
            0
        }
    }
    pub fn range(&self) -> (f64, f64) {
        self.knots
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, r), k| {
                (l.min(k.1), r.max(k.1))
            })
    }
    pub fn distance(&self) -> f64 {
        self.knots.windows(2).map(|w| (w[1].1 - w[0].1).abs()).sum()
    }
    /// Consecutive same-direction Hermite intervals are a single pass.
    /// Holds stay separate so sound and sample coverage share their exact edges.
    pub fn legs(&self) -> Vec<(i64, i64, i8)> {
        let mut runs: Vec<(i64, i64, i8)> = vec![];
        for pair in self.knots.windows(2) {
            let sign = Self::dir(pair[0].1, pair[1].1);
            if let Some(v) = runs.last_mut()
                && v.2 == sign
            {
                v.1 = pair[1].0
            } else {
                runs.push((pair[0].0, pair[1].0, sign))
            }
        }
        runs
    }
    // An incoming and outgoing pass share an exclusive high edge. A hold
    // at that edge belongs to the last visible frame, not the next shot.
    pub fn instant(&self, x: i64) -> (f64, f64, i8) {
        let j = self
            .knots
            .partition_point(|k| k.0 <= x)
            .clamp(1, self.knots.len() - 1);
        let dir = Self::dir(self.knots[j - 1].1, self.knots[j].1);
        let mut hi = j;
        if dir < 0 {
            hi -= 1;
            while hi > 0 && self.knots[hi - 1].1 >= self.knots[hi].1 {
                hi -= 1;
            }
        } else {
            while hi + 1 < self.knots.len() && self.knots[hi + 1].1 >= self.knots[hi].1 {
                hi += 1
            }
        }
        let mut max = self.knots[hi].1;
        if dir == 0 && max == self.knots[j].1 {
            let mut n = j - 1;
            while n > 0 && self.knots[n - 1].1 == max {
                n -= 1
            }
            if n == 0 && hi + 1 == self.knots.len() || n > 0 && self.knots[n - 1].1 > max {
                // Freeze midway through a reverse leg (or at its minimum)
                // holds the displayed frame, not the frame before it.
                max += 1.;
            }
        }
        let f = self.sample((x + i64::from(dir < 0)) as f64).0;
        (f, max, dir)
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            (2..=2048).contains(&self.knots.len())
                && self.knots[0].0 == 0
                && self.end() <= 20_000_000,
            "时间曲线节点无效"
        );
        for &(t, f, a, b) in &self.knots {
            ensure!(
                (0..=20_000_000).contains(&t)
                    && f.abs() <= 60e6
                    && a.abs() <= 128.
                    && b.abs() <= 128.,
                "时间曲线超出范围"
            )
        }
        for w in self.knots.windows(2) {
            let (x, y) = (w[0], w[1]);
            let dir = if y.1 >= x.1 { 1. } else { -1. };
            let k = dir * (y.1 - x.1) / (y.0 - x.0) as f64;
            ensure!(
                y.0 > x.0
                    && (0.0..=64.0).contains(&k)
                    && [x.3, y.2]
                        .iter()
                        .all(|v| (0.0..=3. * k + 1e-6).contains(&(dir * v))),
                "相邻锚点最大 64 倍速，每一段内的切线需与这一段同向"
            );
        }
        Ok(())
    }
    pub fn fit(points: &[(i64, f64)], smooth: bool, sampling: Sampling) -> Result<Self> {
        ensure!(
            (2..=2048).contains(&points.len())
                && points
                    .windows(2)
                    .all(|w| w[1].0 > w[0].0 && w[0].0 >= 0 && w[1].0 <= 20_000_000),
            "时间点需按输出位置依次排列"
        );
        let mut knots = Vec::with_capacity(points.len());
        let slope =
            |i: usize| (points[i + 1].1 - points[i].1) / (points[i + 1].0 - points[i].0) as f64;
        for (i, &(t, f)) in points.iter().enumerate() {
            let l = i.saturating_sub(1);
            let r = i.min(points.len() - 2);
            let (a, b) = (slope(l), slope(r));
            let (a, b) = if smooth && l != r {
                let dl = (points[i].0 - points[l].0) as f64;
                let dr = (points[i + 1].0 - points[i].0) as f64;
                let m = if a * b <= 0. {
                    0.
                } else {
                    3. * (dl + dr) / ((2. * dr + dl) / a + (dr + 2. * dl) / b)
                };
                (m, m)
            } else {
                (a, b)
            };
            knots.push((t, f, a, b));
        }
        let c = Self {
            knots,
            sampling,
            smooth,
        };
        c.check()?;
        Ok(c)
    }
    pub fn sample(&self, t: f64) -> (f64, f64) {
        let i = self
            .knots
            .partition_point(|k| k.0 as f64 <= t)
            .clamp(1, self.knots.len() - 1);
        let (a, b) = (self.knots[i - 1], self.knots[i]);
        let d = (b.0 - a.0) as f64;
        let u = ((t - a.0 as f64) / d).clamp(0., 1.);
        let m = (b.1 - a.1) / d;
        let (v, w) = (3. * m - 2. * a.3 - b.2, a.3 + b.2 - 2. * m);
        (
            a.1 + d * u * (a.3 + u * (v + u * w)),
            a.3 + u * (2. * v + 3. * u * w),
        )
    }
    /// First crossing on the visible window, including a trim on a hold.
    pub fn invert_window(&self, f: f64, left: i64, right: i64) -> f64 {
        let mut best = (f64::INFINITY, left as f64);
        for (a, b, sign) in self.legs() {
            let (l, r) = (left.max(a), right.min(b));
            if r <= l {
                continue;
            }
            let (mut l, mut r) = (l as f64, r as f64);
            let (x, y) = (self.sample(l).0, self.sample(r).0);
            if f < x.min(y) - 1e-8 || f > x.max(y) + 1e-8 {
                for (value, at) in [(x, l), (y, r)] {
                    if (value - f).abs() < best.0 {
                        best = ((value - f).abs(), at)
                    }
                }
                continue;
            }
            if sign == 0 {
                return l;
            }
            for _ in 0..40 {
                let m = (l + r) * 0.5;
                if (self.sample(m).0 - f) * (sign as f64) < -1e-8 {
                    l = m
                } else {
                    r = m
                }
            }
            return r;
        }
        best.1
    }
    pub fn inverse(&self, f: f64) -> f64 {
        self.invert_window(f, 0, self.end())
    }
    pub fn shifted(&self, df: f64) -> Arc<Self> {
        let mut c = self.clone();
        for k in &mut c.knots {
            k.1 += df
        }
        Arc::new(c)
    }
    pub fn part(&self, l: i64, r: i64) -> Self {
        let knot = |t| {
            let (v, k) = self.sample(t as f64);
            (t - l, v, k, k)
        };
        let mut knots = vec![knot(l)];
        for &(t, f, a, b) in &self.knots {
            if l < t && t < r {
                knots.push((t - l, f, a, b))
            }
        }
        let mut end = knot(r);
        if let Some(k) = self.knots.iter().find(|k| k.0 == r) {
            end.2 = k.2
        }
        knots.push(end);
        Self { knots, ..*self }
    }
    /// Insert a hold on an existing output edge, including the final
    /// edge when the clip is played backwards.
    pub fn freeze(&mut self, t: i64, len: i64) -> Result<()> {
        ensure!(
            self.knots.len() >= 2
                && (0..=self.end()).contains(&t)
                && (1..=20_000_000 - self.end()).contains(&len),
            "定格时段超出范围"
        );
        let i = self.knots.partition_point(|k| k.0 < t);
        ensure!(
            self.knots.len() + 1 + usize::from(self.knots[i].0 != t) <= 2048,
            "时间曲线节点过多"
        );
        if self.knots[i].0 != t {
            let (y, m) = self.sample(t as f64);
            self.knots.insert(i, (t, y, m, m))
        }
        let k = self.knots[i];
        for p in &mut self.knots[i..] {
            p.0 += len
        }
        self.knots[i].2 = 0.;
        self.knots.insert(i, (t, k.1, k.2, 0.));
        Ok(())
    }
}

/// The range authored on the source survives trimming the parent. A zero
/// duration denotes a parked layer, never a one-frame placeholder on screen.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub video: String,
    pub first: f64,
    pub last: f64,
    pub bias: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cuts: Option<[Option<PassCut>; 2]>,
}

/// A source edge alone is ambiguous on a return trip. Keep its ordinal
/// among direction changes, plus the position inside a possible hold.
/// Inserting a hold does not renumber later passes.
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug)]
pub struct PassCut {
    pub run: u16,
    pub source: f64,
    pub hold: f64,
}
impl Curve {
    fn turns(&self) -> Vec<i64> {
        let mut boundaries = vec![0];
        let mut previous = 0;
        for (l, _, d) in self.legs() {
            if d != 0 {
                if previous != 0 && d != previous {
                    boundaries.push(l)
                }
                previous = d;
            }
        }
        boundaries.push(self.end());
        boundaries
    }
    pub fn fence(&self, at: i64, bias: f64) -> PassCut {
        let turns = self.turns();
        let run = turns
            .partition_point(|&x| x <= at)
            .saturating_sub(1)
            .min(turns.len() - 2);
        let hold = self
            .legs()
            .into_iter()
            .find(|&(a, b, d)| d == 0 && a <= at && at <= b)
            .map_or(0., |(a, b, _)| (at - a) as f64 / (b - a) as f64);
        PassCut {
            run: run as u16,
            source: self.sample(at as f64).0 - bias,
            hold,
        }
    }
    pub fn crossing(&self, cut: PassCut) -> i64 {
        let turns = self.turns();
        let n = cut.run as usize;
        if n + 1 >= turns.len() {
            return self.end();
        }
        let (l, r) = (turns[n], turns[n + 1]);
        for (a, b, d) in self.legs() {
            if d == 0 && a >= l && b <= r && (self.sample(a as f64).0 - cut.source).abs() < 1e-6 {
                return a + ((b - a) as f64 * cut.hold.clamp(0., 1.)).round() as i64;
            }
        }
        self.invert_window(cut.source, l, r).round() as i64
    }
}
impl Binding {
    pub fn divide(&mut self, other: &mut Self, w: &Curve, at: i64) {
        let cut = Some(w.fence(at, self.bias));
        self.cuts.get_or_insert([None; 2])[1] = cut;
        other.cuts.get_or_insert([None; 2])[0] = cut;
    }
    pub fn flip_cuts(&mut self, w: &Curve) {
        if let Some(cuts) = &mut self.cuts {
            let n = w.turns().len() - 2;
            cuts.reverse();
            for c in cuts.iter_mut().flatten() {
                c.run = n.saturating_sub(c.run as usize) as u16;
                c.hold = 1. - c.hold;
            }
        }
    }
}
