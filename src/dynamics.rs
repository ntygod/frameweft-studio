//! Stereo processing at 48 kHz. The signal path is delay compensated: preroll
//! and future samples are read by the graph, never added to the project time.
use crate::{
    mixer::Strip,
    soundstage::{HZ, gain},
};
use std::collections::VecDeque;

#[derive(Default)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    s: [[f64; 2]; 2],
}
impl Biquad {
    fn new(b: [f64; 3], a: [f64; 3]) -> Self {
        Self {
            b: b.map(|v| v / a[0]),
            a: [a[1] / a[0], a[2] / a[0]],
            ..Default::default()
        }
    }
    fn band(f: f32, q: f32, db: f32, hp: bool) -> Self {
        let (s, c) = (std::f64::consts::TAU * f as f64 / HZ as f64).sin_cos();
        let alpha = s / (2. * q as f64);
        if hp {
            return Self::new(
                [(1. + c) * 0.5, -1. - c, (1. + c) * 0.5],
                [1. + alpha, -2. * c, 1. - alpha],
            );
        }
        let a = 10f64.powf(db as f64 / 40.);
        Self::new(
            [1. + alpha * a, -2. * c, 1. - alpha * a],
            [1. + alpha / a, -2. * c, 1. - alpha / a],
        )
    }
    #[inline]
    fn run(&mut self, v: f64, k: usize) -> f64 {
        let y = self.b[0] * v + self.s[k][0];
        self.s[k][0] = self.b[1] * v - self.a[0] * y + self.s[k][1];
        self.s[k][1] = self.b[2] * v - self.a[1] * y;
        y
    }
    fn process(&mut self, x: &mut [f32]) {
        for lr in x.chunks_exact_mut(2) {
            lr[0] = self.run(lr[0] as f64, 0) as f32;
            lr[1] = self.run(lr[1] as f64, 1) as f32
        }
    }
}
fn pole(ms: f32) -> f32 {
    1. - (-1. / (48. * ms)).exp()
}
pub fn dynamics(s: &Strip, x: &mut [f32]) {
    if s.hp > 0. {
        Biquad::band(s.hp, 0.707, 0., true).process(x)
    }
    for (hz, q, db) in [
        (120., 0.62, s.low),
        (s.frequency, s.q, s.mid),
        (8500., 0.61, s.high),
    ] {
        if db != 0. {
            Biquad::band(hz, q, db, false).process(x)
        }
    }
    if s.ratio <= 1. {
        return;
    }
    let (attack, release) = (pole(s.attack), pole(s.release));
    let weight = pole(6.);
    let (mut env, mut g) = (0f32, 1f32);
    let slope = 1. / s.ratio - 1.;
    // Shared detector preserves the position of stereo transients. 6 dB soft knee.
    for lr in x.chunks_exact_mut(2) {
        env += weight * ((lr[0] * lr[0]).max(lr[1] * lr[1]) - env);
        let d = 10. * env.max(1e-12).log10() - s.threshold;
        let over = if d < -3. {
            0.
        } else if d < 3. {
            (d + 3.) * (d + 3.) / 12.
        } else {
            d
        };
        let target = gain(over * slope);
        g += (target - g) * if target < g { attack } else { release };
        lr[0] *= g;
        lr[1] *= g;
    }
}
// Pre-fader detector, 10 ms lookahead and 110 ms hold. Do not create
// feedback when two track strips happen to use each other as sidechains.
pub fn duck(key: &[f32], amount: f32) -> Vec<f32> {
    let mut energy = 0f32;
    let mut hold = 0;
    let mut state = 0.;
    let mut value = 1.;
    let a = pole(16.);
    let r = pole(208.);
    let p = pole(14.);
    let mut env = Vec::with_capacity(key.len() / 2);
    for pair in key.chunks_exact(2) {
        energy += p * (0.5 * (pair[0] * pair[0] + pair[1] * pair[1]) - energy);
        let v = ((10. * energy.max(1e-12).log10() + 47.) / 21.).clamp(0., 1.);
        if v >= state {
            state = v;
            hold = 5280
        } else if hold > 0 {
            hold -= 1
        } else {
            state = v
        }
        let target = gain(-amount * state);
        value += (target - value) * if target < value { a } else { r };
        env.push(value)
    }
    env
}

// ITU-R BS.1770-5 Annex 2, 48 tap / 4 phase example interpolator.
// Two symmetric pairs, exact Q13 coefficients. Include original sample peaks.
#[inline]
fn peak(x: &[f32]) -> f32 {
    const A: [f32; 12] = [
        14., 90., -161., 272., -487., 1125., 7964., -838., 390., -218., 122., -68.,
    ];
    const B: [f32; 12] = [
        -239., 240., -424., 730., -1364., 3810., 6388., -1641., 832., -477., 271., -155.,
    ];
    let mut z = [0f32; 8];
    for j in 0..12 {
        let (l, r) = (x[2 * j], x[2 * j + 1]);
        z[0] += l * A[j];
        z[1] += r * A[j];
        z[2] += l * B[j];
        z[3] += r * B[j];
        z[4] += l * A[11 - j];
        z[5] += r * A[11 - j];
        z[6] += l * B[11 - j];
        z[7] += r * B[11 - j];
    }
    (z.iter().fold(0f32, |p, q| p.max(q.abs())) / 8192.)
        .max(x[10].abs())
        .max(x[11].abs())
}
fn peaks(x: &[f32]) -> Vec<f32> {
    let mut v = Vec::with_capacity(x.len() / 2);
    for n in 0..x.len() / 2 {
        if n >= 5 && n + 7 <= x.len() / 2 {
            v.push(peak(&x[2 * n - 10..2 * n + 14]))
        } else {
            let mut padded = [0.; 24];
            let a = n.saturating_sub(5) * 2;
            let b = x.len().min(n * 2 + 14);
            let i = 10 + a - 2 * n;
            padded[i..i + b - a].copy_from_slice(&x[a..b]);
            v.push(peak(&padded))
        }
    }
    v
}
pub fn protect(x: &mut [f32], ceiling: f32) {
    let pts = peaks(x);
    let cap = gain(ceiling - 0.035);
    if !pts.iter().any(|&v| v > cap) {
        return;
    }
    // Hold the strictest attenuation through the actual peak then release.
    // A short moving average within the lookahead avoids sudden gain steps.
    const SM: usize = 144;
    let mut q: VecDeque<usize> = VecDeque::new();
    let mut history = [1.; SM];
    let mut state = 1f32;
    let mut next = 0;
    let release = pole(80.);
    let mut sum = SM as f64;
    for (i, lr) in x.chunks_exact_mut(2).enumerate() {
        while next < (i + 224).min(pts.len()) {
            while q.back().is_some_and(|&k| pts[k] <= pts[next]) {
                q.pop_back();
            }
            q.push_back(next);
            next += 1;
        }
        while q.front().is_some_and(|&j| j + 20 < i) {
            q.pop_front();
        }
        let target = cap / pts[q[0]].max(cap);
        state = target.min(state + release * (1. - state));
        if i == 0 {
            history.fill(state);
            sum = state as f64 * SM as f64
        }
        sum += state as f64 - history[i % SM] as f64;
        history[i % SM] = state;
        let g = (sum / SM as f64) as f32;
        lr[0] *= g;
        lr[1] *= g
    }
}

pub struct Meter {
    shelf: Biquad,
    cut: Biquad,
    hops: Vec<f64>,
    pending: f64,
    count: usize,
    tail: Vec<f32>,
    pub sample: [f32; 2],
    pub peak: f32,
}
impl Default for Meter {
    fn default() -> Self {
        Self {
            shelf: Biquad::new(
                [1.53512485958697, -2.69169618940638, 1.19839281085285],
                [1., -1.69065929318241, 0.73248077421585],
            ),
            cut: Biquad::new([1., -2., 1.], [1., -1.99004745483398, 0.99007225036621]),
            hops: vec![],
            pending: 0.,
            count: 0,
            tail: vec![0.; 10],
            sample: [0.; 2],
            peak: 0.,
        }
    }
}
pub fn db(v: f32) -> f32 {
    20. * v.max(1e-6).log10()
}
impl Meter {
    pub fn push(&mut self, x: &[f32]) {
        for pair in x.chunks_exact(2) {
            for ch in 0..2 {
                self.sample[ch] = self.sample[ch].max(pair[ch].abs());
                let y = self.cut.run(self.shelf.run(pair[ch] as f64, ch), ch);
                self.pending += y * y;
            }
            self.count += 1;
            if self.count % 4800 == 0 {
                self.hops.push(self.pending / 4800.);
                self.pending = 0.
            }
        }
        self.tail.extend_from_slice(x);
        self.scan()
    }
    fn scan(&mut self) {
        let n = (self.tail.len() / 2).saturating_sub(11);
        for i in 0..n {
            self.peak = self.peak.max(peak(&self.tail[2 * i..2 * i + 24]))
        }
        self.tail.drain(..n * 2);
    }
    pub fn finish(&mut self) -> Option<f32> {
        self.tail.extend_from_slice(&[0.; 12]);
        self.scan();
        if self.count < 19200 {
            return None;
        }
        let bins = self
            .hops
            .windows(4)
            .map(|v| v.iter().sum::<f64>() * 0.25)
            .filter(|v| *v > 1.1724653e-7)
            .collect::<Vec<_>>();
        let gate = bins.iter().sum::<f64>() / (bins.len().max(1) * 10) as f64;
        let mut sum = 0.;
        let mut n = 0;
        for v in bins {
            if v > gate {
                sum += v;
                n += 1
            }
        }
        (n > 0).then(|| (-0.691 + 10. * (sum / n as f64).log10()) as f32)
    }
}
