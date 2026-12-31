//! Dual-system sync. All persistent coordinates are absolute PCM edges (48 kHz)
//! on the reference and recorder clocks, never timeline frames or window offsets.
use crate::{
    media,
    model::*,
    soundstage::{self as dsp, Plan},
    tempo,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
};
const STEP: i64 = 960;
const BANDS: usize = 6;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Alignment {
    pub asset: String,
    pub anchors: Vec<[i64; 2]>,
    pub confidence: f32,
    pub support: u32,
    pub residual: f32,
    pub polarity: bool,
    pub bypass: bool,
    pub fallback: bool,
    pub keep_duplicate: bool,
}
impl Alignment {
    pub fn check(&self, p: &Project) -> Result<()> {
        ensure!(
            p.asset(&self.asset)?.audio,
            "请选择素材库里有声音的录音或视频"
        );
        ensure!(
            (1..=1024).contains(&self.anchors.len())
                && self
                    .anchors
                    .iter()
                    .flatten()
                    .all(|x| x.abs_diff(0) < 1 << 45),
            "需要 1–1024 个有效的原片与录音采样对"
        );
        for ab in self.anchors.windows(2) {
            let dt = ab[1][0] - ab[0][0];
            let dy = ab[1][1] - ab[0][1];
            ensure!(
                dt > 0 && (0.95..=1.05).contains(&(dy as f64 / dt as f64)),
                "同步点须按源时间递增，相邻时钟偏差不能超过 5%。录音有删减时请先切开片段"
            );
        }
        Ok(())
    }
    pub fn at(&self, t: i64) -> f64 {
        let n = self.anchors.len();
        let i = self.anchors.partition_point(|ab| ab[0] <= t);
        if n == 1 {
            return (t - self.anchors[0][0] + self.anchors[0][1]) as f64;
        }
        let j = i.clamp(1, n - 1);
        let [a, b] = self.anchors[j - 1];
        let [c, d] = self.anchors[j];
        b as f64 + (t - a) as f64 * (d - b) as f64 / (c - a) as f64
    }
}
fn check(stop: &AtomicBool) -> Result<()> {
    ensure!(!stop.load(Ordering::Relaxed), "已取消同步");
    Ok(())
}

// Fingerprints are source data and survive all edits. Cache just 1.2 kB/s.
// Use local log-energy changes rather than absolute levels or long silent gaps.
fn features(a: &Asset, stop: &AtomicBool) -> Result<dsp::Samples> {
    let key = dsp::hash(("syncFP", tempo::signature(a)));
    dsp::cached(key, || {
        let at = ((-a.audio_offset.unwrap_or_default()).max(0.) * 8000.).round() as i64;
        let mut child = media::tool("ffmpeg")
            .args([
                "-copyts",
                "-start_at_zero",
                "-vn",
                "-sn",
                "-threads",
                "1",
                "-protocol_whitelist",
                "file,pipe",
                "-i",
            ])
            .arg(&a.path)
            .args([
                "-map",
                "0:a:0",
                "-af",
                &format!("aresample=8000:async=1:first_pts={at}"),
                "-ac",
                "1",
                "-f",
                "s16le",
                "pipe:1",
            ])
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut stream = std::io::BufReader::new(child.stdout.take().context("无法读取波形")?);
        let plan = Plan::new(256);
        let hann: [f32; 256] =
            std::array::from_fn(|j| 1. - (j as f32 * std::f32::consts::TAU / 256.).cos());
        let mut m = [0f32; 256];
        let mut w = [[0.; 2]; 256];
        let mut last = [0f32; BANDS];
        let mut avg = last;
        let mut bytes = [0u8; 320];
        let mut peaks = vec![];
        while stream.read_exact(&mut bytes).is_ok() {
            if stop.load(Ordering::Relaxed) {
                let _ = child.kill();
                break;
            }
            m.copy_within(160.., 0);
            for (sample, q) in m[96..].iter_mut().zip(bytes.chunks_exact(2)) {
                *sample = i16::from_le_bytes([q[0], q[1]]) as f32
            }
            for j in 0..256 {
                w[j] = [m[j] * hann[j], 0.]
            }
            plan.transform(&mut w, false);
            let bins = [3, 8, 15, 26, 44, 76, 120];
            for band in 0..BANDS {
                let power = w[bins[band]..bins[band + 1]]
                    .iter()
                    .map(|[x, y]| x * x + y * y)
                    .sum::<f32>();
                let v = (1. + power * 1e-7).ln();
                if peaks.len() < BANDS {
                    last[band] = v;
                    avg[band] = v
                }
                let z = (v - avg[band]) * 0.49 + (v - last[band]) * 0.51;
                peaks.push(z.clamp(-3., 3.));
                avg[band] += 0.22 * (v - avg[band]);
                last[band] = v;
            }
        }
        let ok = child.wait()?.success();
        check(stop)?;
        ensure!(
            ok && peaks.len() > BANDS * 32,
            "音频太短或波形无法读取，请手动设同步点"
        );
        Ok(peaks)
    })
}

// Transform two real signals in one complex FFT. conj(A)*B places a positive
// peak at d when recorder[t+d] is reference[t].
type C = [f32; 2];
fn spectrum(plan: &Plan, scratch: &mut [C], out: &mut [C], phase: bool) {
    plan.transform(scratch, false);
    let n = scratch.len();
    let mut sum = 0.;
    for k in 1..n / 2 {
        let [a, b] = scratch[k];
        let [c, d] = scratch[n - k];
        let (ar, ai, br, bi) = (a + c, b - d, b + d, c - a);
        let re = ar * br + ai * bi;
        let im = ar * bi - ai * br;
        out[k][0] += re;
        out[k][1] += im;
        if phase {
            sum += re.hypot(im)
        }
    }
    if phase {
        let floor = sum / n as f32 * 0.045 + 1e-9;
        for (i, x) in out[..n / 2].iter_mut().enumerate() {
            let freq = 48000 * i / n;
            if !(140..=14000).contains(&freq) {
                *x = [0., 0.];
                continue;
            }
            let s = 1. / (x[0].hypot(x[1]) + floor);
            x[0] *= s;
            x[1] *= s;
        }
    }
}
fn inverse(plan: &Plan, out: &mut [C]) {
    let n = out.len();
    for i in 1..n / 2 {
        out[n - i] = [out[i][0], -out[i][1]]
    }
    plan.transform(out, true)
}
fn energy(x: &[f32]) -> Vec<f64> {
    let mut s = 0.;
    let mut r = vec![0.];
    for f in x.chunks_exact(BANDS) {
        s += f.iter().map(|z| z * z).sum::<f32>() as f64;
        r.push(s)
    }
    r
}
struct Guess {
    lag: i64,
    score: f32,
    alt: f32,
}
// Long takes: a few hundred ppm can smear a 20 ms lag peak over
// tens of bins. Coarsen the *activity envelope*, not the signed onset
// sequence (which would cancel out). Keep the original grid for all
// subsequent local peaks and sample-clock estimates.
fn activity(src: &[f32], step: usize) -> Vec<f32> {
    let mut bins = Vec::with_capacity(src.len() / step);
    let weight = (step as f32).sqrt().recip();
    for block in src.chunks_exact(step * BANDS) {
        let mut a = [0f32; BANDS];
        for row in block.chunks_exact(BANDS) {
            for (s, &v) in a.iter_mut().zip(row) {
                *s += v.abs() + 0.28 * v;
            }
        }
        bins.extend(a.map(|v| v * weight));
    }
    let mut z = Vec::with_capacity(bins.len());
    for i in 0..bins.len() / BANDS {
        let b = i.saturating_sub(6);
        let e = (i + 7).min(bins.len() / BANDS);
        for k in 0..BANDS {
            let mean = (b..e).map(|j| bins[j * BANDS + k]).sum::<f32>() / (e - b) as f32;
            z.push((bins[i * BANDS + k] - mean).clamp(-5., 5.))
        }
    }
    z
}
fn coarse(x: &[f32], y: &[f32], stop: &AtomicBool) -> Result<Guess> {
    let step = (x.len().min(y.len()) / BANDS).div_ceil(2600).clamp(1, 96);
    if step > 1 {
        let mut g = correlate(&activity(x, step), &activity(y, step), stop)?;
        if g.score > 0.06 && g.score > g.alt * 1.075 {
            g.lag *= step as i64;
            return Ok(g);
        }
        // A steady sound can have little envelope detail but a strong
        // short-term fingerprint when both devices share a clock.
    }
    correlate(x, y, stop)
}
fn correlate(x: &[f32], y: &[f32], stop: &AtomicBool) -> Result<Guess> {
    let (a, b) = (x.len() / BANDS, y.len() / BANDS);
    let n = (a + b).next_power_of_two();
    ensure!(n <= 4194304, "录音过长，请先按场次拆分");
    let plan = Plan::new(n);
    let mut buf = vec![[0., 0.]; n];
    let mut out = buf.clone();
    for k in 0..BANDS {
        check(stop)?;
        buf.fill([0., 0.]);
        for (p, r) in buf.iter_mut().zip(x.chunks_exact(BANDS)) {
            p[0] = r[k]
        }
        for (p, r) in buf.iter_mut().zip(y.chunks_exact(BANDS)) {
            p[1] = r[k]
        }
        spectrum(&plan, &mut buf, &mut out, false)
    }
    inverse(&plan, &mut out);
    let ex = energy(x);
    let ey = energy(y);
    let mut peaks = vec![];
    let need = a.min(b).clamp(25, 125).min(a.min(b) * 2 / 3);
    for d in (need as i64 - a as i64)..=(b - need) as i64 {
        let l = (-d).max(0) as usize;
        let r = a.min((b as i64 - d) as usize);
        let ea = ex[r] - ex[l];
        let eb = ey[(r as i64 + d) as usize] - ey[(l as i64 + d) as usize];
        if ea.min(eb) < 15. {
            continue;
        }
        let z = out[d.rem_euclid(n as i64) as usize][0] / (4. * n as f32);
        let weight = ((ea / ex[a]).max(eb / ey[b])).sqrt().sqrt() as f32;
        let v = z / (ea * eb).sqrt() as f32 * weight;
        peaks.push((d, v))
    }
    let &(lag, score) = peaks
        .iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .context("缺少有效声纹，请跳到有说话或瞬态声的位置设置同步点")?;
    let alt = peaks
        .iter()
        .filter(|q| (q.0 - lag).abs() > 6)
        .map(|q| q.1)
        .fold(0., f32::max);
    Ok(Guess { lag, score, alt })
}
#[derive(Clone, Copy, Debug)]
struct Hit {
    t: i64,
    d: f64,
    w: f32,
    inv: bool,
}
fn mono(p: &[[f32; 2]], i: usize) -> f32 {
    p[i][0] + p[i][1]
}
fn rms_corr(x: &[[f32; 2]], y: &[[f32; 2]], lag: i64) -> f32 {
    let mut sum = 0.;
    let mut xx = 0.;
    let mut yy = 0.;
    for i in x.len() / 4..x.len() * 3 / 4 {
        let j = (i as i64 + lag) as usize;
        let a = mono(x, i) - mono(x, i - 1);
        let b = mono(y, j) - mono(y, j - 1);
        sum += a * b;
        xx += a * a;
        yy += b * b
    }
    sum / ((xx * yy).sqrt() + 1e-10)
}
fn fine(a: &Asset, b: &Asset, t: i64, d: i64, plan: &Plan) -> Result<Option<Hit>> {
    const N: usize = 32768;
    let start = t - N as i64 / 2;
    let x = tempo::native(a, start, start + N as i64)?;
    let y = tempo::native(b, start + d, start + d + N as i64)?;
    let mut buf = vec![[0.; 2]; N];
    let mut out = buf.clone();
    for i in 0..N {
        let u = (i as f32 / N as f32 - 0.5) * 2.;
        let h = (1. - u * u).powi(2);
        buf[i] = [mono(&x, i) * h, mono(&y, i) * h];
    }
    spectrum(plan, &mut buf, &mut out, true);
    inverse(plan, &mut out);
    let at = |k: i64| out[k.rem_euclid(N as i64) as usize][0];
    let mut peak = 0f32;
    let mut best = 0;
    let mut floor = 0.;
    for k in -7000..=7000 {
        let v = at(k).abs();
        floor += v * v;
        if v > peak {
            best = k;
            peak = v
        }
    }
    let snr = peak / ((floor / 14001.).sqrt() + 1e-8);
    if snr < 6.0 {
        return Ok(None);
    }
    let alt = (-7000..=7000)
        .filter(|k| i64::abs(k - best) > 24)
        .map(|k| at(k).abs())
        .fold(0., f32::max);
    let uniqueness = peak / (alt + 1e-8);
    let corr = rms_corr(&x, &y, best);
    if uniqueness < 1.09 || snr < 10. && corr.abs() < 0.12 {
        return Ok(None);
    }
    let (l, m, r) = (at(best - 1), at(best), at(best + 1));
    let frac = ((l - r) / (2. * (l + r - 2. * m))).clamp(-0.5, 0.5);
    Ok(Some(Hit {
        t,
        d: (d + best) as f64 + frac as f64,
        w: (snr / 24.).min(1.) * (uniqueness - 0.6).min(1.),
        inv: m < 0.,
    }))
}

// First find a consensus line. Fit residual clock motion only where at
// least two independent, high-quality landmarks support the deviation.
fn fit(mut hits: Vec<Hit>, attempts: usize, guess: &Guess, id: &str) -> Result<Alignment> {
    let mut best = 0.;
    let mut line = (0., 0.);
    let low = "声音重合不足或偏移不唯一。请换一段共同录音，或用两处清晰的声音手动校准";
    ensure!(hits.len() >= 2, "{low}");
    for (i, a) in hits.iter().enumerate() {
        for b in &hits[i + 1..] {
            if b.t - a.t < 9600 {
                continue;
            }
            let slope = (b.d - a.d) / (b.t - a.t) as f64;
            if slope.abs() > 0.005 {
                continue;
            }
            let intercept = a.d - slope * a.t as f64;
            let score = hits
                .iter()
                .map(|h| {
                    let e = (h.d - intercept - slope * h.t as f64).abs();
                    h.w / (1. + (e as f32 / 64.).powi(2))
                })
                .sum::<f32>();
            if score > best {
                best = score;
                line = (intercept, slope)
            }
        }
    }
    ensure!(best > 0.52, "{low}");
    let tol = if hits.len() >= 8 { 420. } else { 56. };
    hits.retain(|h| (h.d - line.0 - line.1 * h.t as f64).abs() < tol);
    let required = if attempts < 5 { 2 } else { 3 };
    ensure!(
        hits.len() >= required && (hits.len() * 5 >= attempts || hits.len() >= 6),
        "{low}"
    );
    let first = hits.first().unwrap().t;
    let last = hits.last().unwrap().t;
    ensure!(last - first >= 15840, "{low}");
    for _ in 0..4 {
        let (mut w, mut x, mut y, mut xy, mut xx) = (0., 0., 0., 0., 0.);
        for h in &hits {
            let t = (h.t - first) as f64;
            let e = h.d - line.0 - line.1 * h.t as f64;
            let v = h.w as f64 / (1. + (e / 28.).powi(2));
            w += v;
            x += v * t;
            y += v * h.d;
            xy += v * t * h.d;
            xx += v * t * t
        }
        let slope = (xy * w - x * y) / (xx * w - x * x).max(0.001);
        line = ((y - slope * x) / w - slope * first as f64, slope)
    }
    if (line.1 * (last - first) as f64).abs() < 0.45 {
        line.0 += line.1 * (last + first) as f64 * 0.5;
        line.1 = 0.
    }
    let sample = |t: i64| [t, t + (line.0 + line.1 * t as f64).round() as i64];
    let mut anchors = vec![sample(first), sample(last)];
    let residual = |h: &Hit| h.d - line.0 - line.1 * h.t as f64;
    let mut errors = hits.iter().map(|h| residual(h).abs()).collect::<Vec<_>>();
    errors.sort_by(f64::total_cmp);
    if hits.len() >= 8 && errors[errors.len() * 3 / 4] > 12. {
        let mut better = vec![];
        for h in hits.windows(3) {
            let mut local = h.iter().map(residual).collect::<Vec<_>>();
            local.sort_by(f64::total_cmp);
            let m = local[1];
            let t = h[1].t;
            if (m - residual(&h[1])).abs() > 48. {
                continue;
            }
            let a = sample(t);
            let y = a[1] + m.round() as i64;
            if better
                .last()
                .is_none_or(|&[p, q]: &[i64; 2]| ((y - q) - (t - p)).abs() * 200 < t - p)
            {
                better.push([t, y])
            }
        }
        if better.len() >= 4 {
            anchors = better
        }
    }
    let mut lock = Alignment {
        asset: id.to_owned(),
        anchors,
        fallback: true,
        confidence: ((best / hits.len() as f32).sqrt()
            * (hits.len() as f32 / attempts as f32).sqrt()
            * (1. - 0.26 * guess.alt / guess.score.max(0.01)))
        .clamp(0., 1.),
        support: hits.len() as u32,
        polarity: hits.iter().filter(|h| h.inv).count() * 2 > hits.len(),
        ..Default::default()
    };
    let mut err = hits
        .iter()
        .map(|h| (lock.at(h.t) - h.t as f64 - h.d).abs())
        .collect::<Vec<_>>();
    err.sort_by(f64::total_cmp);
    lock.residual = err[err.len() * 3 / 4] as f32;
    ensure!(lock.residual < 144. && lock.confidence > 0.25, "{low}");
    Ok(lock)
}
fn around(x: &[f32], y: &[f32], t: i64, d: i64, span: i64) -> i64 {
    let a = (t - 63).max(0);
    let b = (t + 63).min((x.len() / BANDS) as i64);
    let mut best = 0.;
    let mut result = d;
    let band = BANDS as i64;
    for delta in (d - span).max(-a)..=(d + span).min(y.len() as i64 / band - b) {
        let y = &y[((a + delta) * band) as usize..((b + delta) * band) as usize];
        let x = &x[(a * band) as usize..(b * band) as usize];
        let mut sum = 0.;
        let mut yy = 0.;
        for (&l, &r) in x.iter().zip(y) {
            sum += l * r;
            yy += r * r
        }
        let score = sum / (yy + 1e-6).sqrt();
        if score > best {
            best = score;
            result = delta
        }
    }
    result
}
pub fn analyze(
    p: &Project,
    c: &Clip,
    asset: &str,
    stop: &AtomicBool,
    mut progress: impl FnMut(f64, &str),
) -> Result<Alignment> {
    let a = p.asset(&c.asset)?;
    let b = p.asset(asset)?;
    ensure!(
        a.audio && b.audio && a.id != b.id && matches!(c.kind.as_str(), "audio" | "video"),
        "请选择有参考声的片段与另一条录音"
    );
    progress(0.02, "读取两路声音特征");
    let (x, y) = rayon::join(|| features(a, stop), || features(b, stop));
    let (x, y) = (x?, y?);
    progress(0.32, "对比多频段变化和重复片段");
    let guess = coarse(&x, &y, stop)?;
    let lag = guess.lag;
    let l = 0.max(-lag);
    let r = ((x.len() / BANDS) as i64).min((y.len() / BANDS) as i64 - lag);
    ensure!(
        guess.score > 0.032 && guess.score > guess.alt * 1.075,
        "缺少唯一的声音匹配，可能是重复对白、静音或不同场次。请用同步点对齐"
    );
    let ex = energy(&x);
    let n = ((r - l) / 40).clamp(3, 31);
    let plan = Plan::new(32768);
    let mut hits = vec![];
    let mut attempts = 0;
    // Spread observations across the overlap, preferring pronounced onsets.
    for i in 0..n {
        check(stop)?;
        progress(0.45 + 0.54 * i as f64 / n as f64, "核对采样偏差和时钟漂移");
        let lo = l + (r - l) * i / n;
        let hi = l + (r - l) * (i + 1) / n;
        let score = |t: i64| {
            (ex[(t + 7).min(r) as usize] - ex[(t - 7).max(l) as usize])
                * (1. - 0.35 * ((2 * t - lo - hi) as f64 / (hi - lo) as f64).abs())
        };
        let Some(t) = (lo..hi).max_by(|&i, &j| score(i).total_cmp(&score(j))) else {
            continue;
        };
        if score(t) < 1.0 {
            continue;
        }
        let local = around(&x, &y, t, lag, ((r - l) / 200 + 4).min(2200));
        attempts += 1;
        if let Some(h) = fine(a, b, t * STEP, local * STEP, &plan)? {
            hits.push(h)
        }
    }
    let lock = fit(hits, attempts, &guess, asset)?;
    lock.check(p)?;
    let a = c.edge(c.start);
    let b = c.edge(c.end());
    let step = 48000. / p.rate().hz();
    let (first, last) = p.asset(asset)?.audio_span();
    ensure!(
        lock.at((a.min(b) * step) as i64) < last as f64
            && lock.at((a.max(b) * step) as i64) > first as f64,
        "找到相同素材，但录音没有覆盖所选片段"
    );
    Ok(lock)
}
