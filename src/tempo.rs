//! Variable-rate stereo WSOLA. Grain centres are addressed in the uncut
//! curve clock. Playback, audition and export use the same cached blocks.
use crate::{clock::Rate, media, model::*, retime::Curve, soundstage as dsp};
use anyhow::{Context, Result, ensure};
use dsp::{HZ, Samples};
const PACK: i64 = HZ as i64 * 8;
const H: i64 = 576;
const TILE: i64 = H * 160;
const BLEND: i64 = H * 3;
struct Source<'a> {
    a: Option<&'a Asset>,
    bus: Option<&'a Project>,
    key: u64,
    sync: Option<(&'a Asset, &'a crate::sync_audio::Alignment)>,
    lo: i64,
    hi: i64,
}
impl Source<'_> {
    fn pack(&self, n: i64) -> Result<Samples> {
        dsp::cached(dsp::hash(("pcm48", self.key, n)), || {
            let a = self.a.context("缺少音频来源")?;
            if let Ok(mut pcm) = crate::av::pcm::pcm(a, signature(a), n * PACK, PACK) {
                for x in &mut pcm {
                    if !x.is_finite() {
                        *x = 0.
                    } else {
                        *x = x.clamp(-12., 12.)
                    }
                }
                return Ok(pcm);
            }
            let at = n * PACK
                + ((-a.audio_offset.unwrap_or_default()).max(0.) * HZ as f64).round() as i64;
            let pos = (at - 9600).max(0) as f64 / HZ as f64;
            let mut out=media::tool("ffmpeg").args(["-copyts","-start_at_zero","-vn","-sn","-dn","-threads","1","-protocol_whitelist","file,pipe","-ss",&format!("{pos:.9}"),"-i"])
                .arg(&a.path).args(["-map","0:a:0","-af",&format!("aresample=48000:async=1:first_pts={at},aformat=sample_fmts=fltp:channel_layouts=stereo,atrim=end_sample={PACK},asetpts=N/SR/TB"),"-ac","2","-ar","48000","-f","f32le","pipe:1"]).output()?;
            ensure!(out.status.success(), "无法解码变速音轨，请检查源文件");
            out.stdout.resize(PACK as usize * 8, 0);
            Ok(dsp::floats(&out.stdout))
        })
    }
    fn window(&self, left: i64, right: i64, rev: bool) -> Result<Vec<[f32; 2]>> {
        let Some((rec, s)) = self.sync else {
            let mut data = self.unaligned(left, right)?;
            if rev {
                data.reverse()
            }
            return Ok(data);
        };
        let mut data = vec![[0.; 2]; (right - left) as usize];
        let l = left.max(self.lo);
        let r = right.min(self.hi);
        if r <= l {
            return Ok(data);
        }
        let start = s.at(l).floor() as i64 - 14;
        let end = s.at(r).ceil() as i64 + 14;
        let x = native(rec, start, end)?;
        let sign = if s.polarity { -1. } else { 1. };
        let (first, last) = rec.audio_span();
        if s.fallback && (start < first.saturating_add(480) || end > last - 480) {
            data = self.unaligned(left, right)?
        }
        // Fractional delay uses a DC-normalised Blackman sinc polyphase bank.
        // No clock quantisation at frame boundaries or accumulated phase error.
        static BANK: std::sync::LazyLock<Vec<[f32; 24]>> = std::sync::LazyLock::new(|| {
            (0..=1024)
                .map(|i| {
                    let mut a = [0.; 24];
                    for (k, v) in a.iter_mut().enumerate() {
                        let t = (k as f64 - 11. - i as f64 / 1024.) * std::f64::consts::PI;
                        *v = if t == 0. {
                            1.
                        } else {
                            (t.sin() / t * (0.42 + 0.5 * (t / 12.).cos() + 0.08 * (t / 6.).cos()))
                                as f32
                        };
                    }
                    let sum = a.iter().sum::<f32>();
                    for v in &mut a {
                        *v /= sum
                    }
                    a
                })
                .collect()
        });
        for t in l..r {
            let pt = s.at(t);
            if pt < first as f64 || pt >= last as f64 {
                continue;
            }
            let i = (pt as i64 - start) as usize;
            let phase = (pt.fract() * 1024.).round() as usize;
            let v = if phase == 0 {
                x[i]
            } else {
                let mut v = [0.; 2];
                for (&coef, p) in BANK[phase].iter().zip(&x[i - 11..i + 13]) {
                    v[0] += p[0] * coef;
                    v[1] += p[1] * coef
                }
                v
            };
            let fade = ((pt - first as f64).min(last as f64 - pt) / 480.).min(1.) as f32;
            let a = &mut data[(t - left) as usize];
            for ch in 0..2 {
                a[ch] += fade * (v[ch] * sign - a[ch])
            }
        }
        if rev {
            data.reverse()
        }
        Ok(data)
    }
    fn unaligned(&self, left: i64, right: i64) -> Result<Vec<[f32; 2]>> {
        let mut data = vec![[0., 0.]; (right - left) as usize];
        if let Some(q) = self.bus {
            let rate = q.rate();
            let a = left.max(self.lo).max(0);
            let b = right.min(self.hi).min(rate.samples(q.duration()));
            if b <= a {
                return Ok(data);
            }
            // Include one enclosing frame on each side; cut by sample
            // again so 1001-rate boundaries never accumulate rounding.
            let frame = |s: i64| s as f64 * rate.hz() / 48000.;
            let l = (frame(a).floor() as i64 - 1).max(0);
            let r = (frame(b).ceil() as i64 + 1).min(q.duration());
            let src = if crate::dub::has(q) {
                dsp::floats(&crate::encode::mix_block(q, l, r)?)
            } else {
                crate::mixer::bed(q, l, r, -1, true)?
            };
            let i = ((a - rate.samples(l)) * 2) as usize;
            let n = (2 * (b - a) as usize).min(src.len().saturating_sub(i));
            if n > 0 {
                data[(a - left) as usize..].as_flattened_mut()[..n].copy_from_slice(&src[i..i + n])
            }
            return Ok(data);
        }
        if self.a.is_none_or(|a| !a.audio) {
            return Ok(data);
        }
        let mut at = left.max(self.lo);
        while at < right.min(self.hi) {
            let block = self.pack(at / PACK)?;
            let end = right.min(self.hi).min((at / PACK + 1) * PACK);
            let j = 2 * (at % PACK) as usize;
            data[(at - left) as usize..(end - left) as usize]
                .as_flattened_mut()
                .copy_from_slice(&block[j..j + 2 * (end - at) as usize]);
            at = end;
        }
        Ok(data)
    }
}
#[inline]
fn energy(p: [f32; 2]) -> f32 {
    p[0] * p[0] + p[1] * p[1]
}
fn offset(prev: &[[f32; 2]], curr: &[[f32; 2]], pred: usize, range: usize) -> usize {
    let energy_a = prev.iter().step_by(5).map(|&x| energy(x)).sum::<f32>();
    if energy_a < 1e-7 {
        return pred;
    }
    let score = |n: usize| {
        let mut dot = 0.;
        let mut energy_b = 1e-9;
        for (a, b) in prev.iter().zip(&curr[n..]).step_by(5) {
            dot += a[0] * b[0] + a[1] * b[1];
            energy_b += energy(*b)
        }
        dot / (energy_a * energy_b).sqrt()
            - 0.085 * (pred.abs_diff(n) as f32 / range as f32).powi(2)
    };
    let mut best = (score(pred), pred);
    if best.0 > 0.998 {
        return pred;
    }
    for n in (pred - range..=pred + range).step_by(6) {
        let s = score(n);
        if s > best.0 {
            best = (s, n)
        }
    }
    let k = best.1;
    for n in k.saturating_sub(5).max(pred - range)..=(k + 5).min(pred + range) {
        let s = score(n);
        if s > best.0 {
            best = (s, n)
        }
    }
    best.1
}
/// Pin both channels of a sharp attack to its measured sample, once. A
/// normal overlap window can otherwise drag the attack out of the future
/// during a slow section or entirely skip a plosive during a speed-up.
fn attacks(pcm: &[[f32; 2]], lo: i64, hi: i64, curve: &Curve, period: f64) -> Vec<(i64, i64)> {
    let mut anchors = vec![];
    let reverse = curve.backwards();
    const STEP: usize = 48;
    let power = |i: usize| pcm[i..i + STEP].iter().map(|&v| energy(v)).sum::<f32>();
    let mut i = 2 * H as usize;
    while i + 2 * (H as usize) < pcm.len() {
        let now = power(i);
        if now > 0.004 && now > 4. * power(i - STEP) {
            let background = (1..=7).map(|j| power(i - j * STEP)).sum::<f32>() / 7.;
            let next = power(i + STEP);
            if now + next > 26. * background + 0.01 {
                let cutoff =
                    (0.025 * now.max(next) / STEP as f32).max(5. * background / STEP as f32);
                let k = i + pcm[i..i + 2 * STEP]
                    .iter()
                    .position(|&v| energy(v) > cutoff)
                    .unwrap_or(0);
                let source = if reverse {
                    hi - k as i64
                } else {
                    lo + k as i64
                };
                let f = source as f64 / period;
                let t = curve.inverse(f);
                let (seen, rate) = curve.sample(t);
                let out = (t * period).round() as i64;
                if (seen - f).abs() < 1e-5
                    && (rate.abs() - 1.).abs() > 0.005
                    && anchors.last().is_none_or(|&(_, prior)| out > prior + 2 * H)
                {
                    anchors.push((k as i64, out));
                }
                i += 2 * H as usize;
                continue;
            }
        }
        i += STEP;
    }
    anchors
}

fn synthesize(source: &Source, curve: &Curve, rate: Rate, block: i64) -> Result<Vec<f32>> {
    let mut out = vec![0.; (TILE + BLEND) as usize * 2];
    let period = HZ as f64 / rate.hz();
    let start = block * TILE;
    let end = rate.samples(curve.end());
    let edge = |s: i64| curve.sample(s.clamp(0, end) as f64 / period).0 * period;
    let rev = curve.backwards();
    let sign = if rev { -1 } else { 1 };
    let u = edge(start - 4 * H);
    let v = edge(start + TILE + BLEND + 2 * H);
    if (u - v).abs() < 0.1 {
        return Ok(out);
    }
    let lo = u.min(v).round() as i64 - 5 * H;
    let hi = u.max(v).round() as i64 + 5 * H;
    let pcm = source.window(lo, hi, rev)?;
    let transients = attacks(&pcm, lo, hi, curve, period);
    let mut last = None;
    let ramp: Vec<_> = (0..H)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::PI * i as f32 / H as f32).cos())
        .collect();
    let h = H as usize;
    for j in -3..=(TILE + BLEND + H - 1) / H {
        let s = start + j * H;
        let at = edge(s).round() as i64;
        let pred = if rev { hi - at } else { at - lo };
        let (before, after) = (edge(s - H / 2), edge(s + H / 2));
        let frozen = (before - after).abs() < 0.01;
        let skip = s < 0 || s > end || frozen;
        let mut n = (pred - H) as usize;
        if let Some(k) = last
            && !skip
            && s > H
            && s + H < end
        {
            if ((after - before) * sign as f64 - H as f64).abs() > 0.01 {
                n = offset(&pcm[k + h..k + 2 * h], &pcm, n, 372);
            }
        }
        if skip {
            last = None;
            continue;
        }
        // Straddling grains must agree on the sample of the attack.
        // Preceding/following grains cannot borrow it through correlation.
        let i = transients.partition_point(|a| a.1 < s);
        for &(src, t) in &transients[i.saturating_sub(1)..(i + 1).min(transients.len())] {
            if (s - t).abs() < H {
                n = (src + s - t - H) as usize;
                break;
            }
            if s < t {
                n = n.min((src - 2 * H) as usize)
            } else {
                n = n.max(src as usize)
            }
        }
        last = Some(n);
        for i in 0..2 * h {
            let dest = j * H - H + i as i64;
            if !(0..TILE + BLEND).contains(&dest) {
                continue;
            }
            let g = if i < h { ramp[i] } else { 1. - ramp[i - h] };
            for k in 0..2 {
                out[2 * dest as usize + k] += g * pcm[n + i][k]
            }
        }
    }
    // Exact unit-tempo spans, including reverse and very short edits.
    for w in curve.knots.windows(2) {
        if (w[0].3 - sign as f64).abs() > 1e-8
            || (w[1].2 - sign as f64).abs() > 1e-8
            || ((w[1].1 - w[0].1).abs() - (w[1].0 - w[0].0) as f64).abs() > 1e-8
        {
            continue;
        }
        let (l, r) = (rate.samples(w[0].0), rate.samples(w[1].0));
        for s in start.max(l)..(start + TILE + BLEND).min(r) {
            let x = (w[0].1 * period).round() as i64 + sign * (s - l);
            let i = if rev { hi - x } else { x - lo } as usize;
            let fade = if l > 0 && s - l < H {
                (s - l) as f32 / H as f32
            } else if r < end && r - s < H {
                (r - s) as f32 / H as f32
            } else {
                1.
            };
            for k in 0..2 {
                let d = &mut out[2 * (s - start) as usize + k];
                *d += fade * (pcm[i][k] - *d);
            }
        }
    }
    // No WSOLA window may leak into a freeze. Taper on the moving side
    // of each boundary, with absolute sample positions shared by both tiles.
    for pair in curve.knots.windows(2) {
        if (pair[1].1 - pair[0].1).abs() > 1e-8 {
            continue;
        }
        let (l, r) = (rate.samples(pair[0].0), rate.samples(pair[1].0));
        let tail = HZ as i64 / 200;
        for t in start.max(l - tail)..(start + TILE + BLEND).min(r + tail) {
            let gain = ((l - t).max(t - r).max(0) as f32 / tail as f32).min(1.);
            let i = (t - start) as usize * 2;
            out[i] *= gain;
            out[i + 1] *= gain;
        }
    }
    Ok(out)
}
pub(crate) fn signature(a: &Asset) -> u64 {
    dsp::hash((
        &a.path,
        &a.digest,
        crate::memo::identity(&a.path).ok(),
        a.audio_offset.map(f64::to_bits),
        a.audio_duration.map(f64::to_bits),
        a.seconds.to_bits(),
    ))
}
fn raw(a: &Asset) -> Source<'_> {
    Source {
        a: Some(a),
        bus: None,
        key: signature(a),
        sync: None,
        lo: 0,
        hi: (a.seconds * HZ as f64).ceil() as i64,
    }
}
pub(crate) fn native(a: &Asset, l: i64, r: i64) -> Result<Vec<[f32; 2]>> {
    raw(a).unaligned(l, r)
}
/// Preserve the virtual camera clock across a ripple cut. Delay shifts audio
/// within picture handles. A sync map is applied *before* pitch-preserving retime.
pub(crate) fn extract(p: &Project, c: &Clip, base: i64, end: i64) -> Result<Vec<f32>> {
    let r = p.rate();
    let view = c.nested().then(|| p.materialize(c, None)).transpose()?;
    let asset = if c.nested() {
        None
    } else {
        Some(p.asset(&c.asset)?)
    };
    let key = if let Some(q) = &view {
        crate::mixer::sub_key(q)?
    } else {
        signature(asset.unwrap())
    };
    let mut out = vec![0.; (end - base) as usize * 2];
    let sync = if let Some(s) = c.alignment.as_deref().filter(|s| !s.bypass) {
        Some((p.asset(&s.asset)?, s))
    } else {
        None
    };
    let key = if let Some((rec, _)) = sync {
        dsp::hash((key, signature(rec)))
    } else {
        key
    };
    let zero = r.samples(c.start - c.offset) + c.strip.as_deref().map_or(0, |s| s.delay);
    let mut source = Source {
        a: asset,
        bus: view.as_ref(),
        key,
        sync,
        lo: 0,
        hi: asset.map_or_else(
            || r.samples(view.as_ref().unwrap().duration()),
            |a| (a.seconds * HZ as f64).ceil() as i64,
        ),
    };
    let Some(curve) = c.warp.as_deref() else {
        let data = source.window(base - zero, end - zero, false)?;
        out.copy_from_slice(data.as_flattened());
        return Ok(out);
    };
    if !curve.turning() {
        render_pass(&mut source, curve, r, zero, base, end, &mut out)?;
    } else {
        // Every grain and transient search is local to one monotone
        // pass. A zero-speed section contributes silence. Use the original
        // untrimmed clock, even after splitting in the middle of a return.
        for (l, rgt, dir) in curve.legs() {
            if dir == 0 {
                continue;
            }
            let (a, b) = (zero + r.samples(l), zero + r.samples(rgt));
            if b <= base || a >= end {
                continue;
            }
            let pass = curve.part(l, rgt);
            render_pass(&mut source, &pass, r, a, base, b.min(end), &mut out)?;
            let fade = ((b - a) / 4).clamp(1, 216);
            for (at, enabled) in [(a, l != 0), (b - fade, rgt != curve.end())] {
                if !enabled {
                    continue;
                }
                for s in at.max(base)..(at + fade).min(end) {
                    let k = (s - a).min(b - 1 - s) as f32 / fade as f32;
                    let g = k * k * (3. - 2. * k);
                    let i = ((s - base) * 2) as usize;
                    out[i] *= g;
                    out[i + 1] *= g;
                }
            }
        }
    }
    Ok(out)
}
fn render_pass(
    source: &mut Source,
    curve: &Curve,
    r: Rate,
    zero: i64,
    base: i64,
    end: i64,
    out: &mut [f32],
) -> Result<()> {
    let (a, b) = (curve.knots[0].1, curve.knots.last().unwrap().1);
    let per = HZ as f64 / r.hz();
    source.lo = (a.min(b) * per).round().max(0.) as i64;
    source.hi = (a.max(b) * per).round() as i64;
    let sync = source.sync;
    let key = source.key;
    // Picture sampling and timeline placement do not affect synthesized PCM.
    let fingerprint = dsp::hash((
        "tempo4",
        sync.map(|(_, s)| (&s.anchors, s.polarity, s.fallback)),
        r,
        key,
        curve
            .knots
            .iter()
            .map(|k| (k.0, k.1.to_bits(), k.2.to_bits(), k.3.to_bits()))
            .collect::<Vec<_>>(),
    ));
    let block = |n| {
        dsp::cached(dsp::hash((fingerprint, n)), || {
            synthesize(source, curve, r, n)
        })
    };

    let mut at = base.max(zero);
    let u = zero + r.samples(curve.end());
    while at < u.min(end) {
        let n = (at - zero) / TILE;
        let audio = block(n)?;
        let prior = if n > 0 && at - zero - n * TILE < BLEND {
            Some(block(n - 1)?)
        } else {
            None
        };
        let until = (zero + (n + 1) * TILE).min(u).min(end);

        for t in at..until {
            let i = t - zero - n * TILE;
            for k in 0..2 {
                let j = (2 * i + k) as usize;
                let mut v = audio[j];
                if i < BLEND
                    && let Some(prev) = &prior
                {
                    v += (1. - i as f32 / BLEND as f32) * (prev[j + 2 * TILE as usize] - v)
                }

                out[((t - base) * 2 + k) as usize] = v;
            }
        }
        at = until;
    }
    Ok(())
}
