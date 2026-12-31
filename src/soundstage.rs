//! Local, sample-domain processing shared by the player, isolated audition and exporter.
//! No provider calls, media paths or session state in the spectral solver.
use anyhow::{Context, Result, bail, ensure};
use rayon::prelude::*;
use std::{
    collections::{HashMap, VecDeque},
    f32::consts::PI,
    hash::{DefaultHasher, Hash, Hasher},
    io::Write,
    process::Stdio,
    sync::{Arc, LazyLock, Mutex, OnceLock},
};
pub const HZ: usize = 48000;
pub const MS: usize = 48;
pub fn hash(value: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}
pub type Samples = Arc<[f32]>;
type Entry = Arc<OnceLock<std::result::Result<Samples, String>>>;
#[derive(Default)]
struct AudioCache {
    slots: HashMap<u64, Entry>,
    queue: VecDeque<(u64, usize)>,
    size: usize,
}
static CACHE: LazyLock<Mutex<AudioCache>> = LazyLock::new(Default::default);
/// Concurrent version jobs wait on one analysis, without holding a global
/// decoder or cache lock. Evicted samples still in use live until the last mix.
pub fn cached(key: u64, build: impl FnOnce() -> Result<Vec<f32>>) -> Result<Samples> {
    let slot = CACHE.lock().unwrap().slots.entry(key).or_default().clone();
    let mut owner = false;
    let result = slot.get_or_init(|| {
        owner = true;
        build().map(Arc::from).map_err(|e| e.to_string())
    });
    if owner {
        let mut c = CACHE.lock().unwrap();
        if let Ok(s) = result {
            c.size += s.len();
            c.queue.push_back((key, s.len()));
            while c.size > 48 * 1024 * 1024 || c.queue.len() > 550 {
                if let Some((k, n)) = c.queue.pop_front() {
                    c.size -= n;
                    c.slots.remove(&k);
                }
            }
        } else {
            c.slots.remove(&key);
        }
    }
    result.clone().map_err(anyhow::Error::msg)
}
pub fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
        .map(|v| {
            if v.is_finite() {
                v.clamp(-12., 12.)
            } else {
                0.
            }
        })
        .collect()
}
pub fn bytes(data: &[f32]) -> Vec<u8> {
    data.iter().flat_map(|v| v.to_le_bytes()).collect()
}
pub fn wav(data: &[f32]) -> Vec<u8> {
    let n = data.len() as u32 * 2;
    let mut dst = Vec::with_capacity(n as usize + 44);
    dst.extend(b"RIFF");
    dst.extend((n + 36).to_le_bytes());
    dst.extend(b"WAVEfmt ");
    for k in [16u32, 0x00010001, HZ as u32, HZ as u32 * 2, 0x00100002] {
        dst.extend(k.to_le_bytes())
    }
    dst.extend(b"data");
    dst.extend(n.to_le_bytes());
    dst.extend(
        data.iter()
            .flat_map(|v| ((v * 32767.).round().clamp(-32768., 32767.) as i16).to_le_bytes()),
    );
    dst
}
/// Audio-only pipe. Never pass a provider reply through a path, playlist, or protocol handler.
fn filter(data: &[u8], input: &str, fx: &str) -> Result<Vec<f32>> {
    let mut cmd = crate::media::tool("ffmpeg");
    cmd.args(["-protocol_whitelist", "pipe", "-f", input]);
    if input == "f32le" {
        cmd.args(["-ar", "48000", "-ac", "1"]);
    }
    cmd.args([
        "-i", "pipe:0", "-t", "180", "-vn", "-sn", "-dn", "-ac", "1", "-ar", "48000",
    ]);
    if !fx.is_empty() {
        cmd.args(["-af", fx]);
    }
    let mut child = cmd
        .args(["-f", "f32le", "pipe:1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut w = child.stdin.take().context("音频输入管道打开失败")?;
    let output = std::thread::scope(|scope| {
        scope.spawn(move || {
            let _ = w.write_all(data);
        });
        child.wait_with_output()
    })?;
    ensure!(
        output.status.success() && !output.stdout.is_empty(),
        "音频转换失败，请检查格式或 FFmpeg 的 rubberband 支持"
    );
    Ok(floats(&output.stdout))
}
pub fn speech_reply(data: &[u8]) -> Result<Vec<f32>> {
    let fmt = if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WAVE") {
        "wav"
    } else if data.starts_with(b"ID3")
        || data.first() == Some(&255) && data.get(1).is_some_and(|b| b & 0xe0 == 0xe0)
    {
        "mp3"
    } else {
        bail!("语音接口没有返回 WAV 或 MP3，请核对模型与协议")
    };
    filter(data, fmt, "")
}
/// Detect the active edges, plus the centres of long internal breaths. Leave
/// short consonants and both ends of the phrase in the recording.
pub fn edges(x: &[f32]) -> Result<(usize, usize, Vec<(usize, usize)>)> {
    const W: usize = 5 * MS;
    let rms = x
        .chunks(W)
        .map(|q| (q.iter().map(|v| v * v).sum::<f32>() / q.len() as f32).sqrt())
        .collect::<Vec<_>>();
    let peak = rms.iter().copied().fold(0., f32::max);
    ensure!(peak > 0.0004, "录音几乎无声");
    let t = (peak * 0.016).max(0.00015);
    let a = rms.iter().position(|v| *v > t).unwrap().saturating_sub(4);
    let b = (rms.iter().rposition(|v| *v > t).unwrap() + 7).min(rms.len());
    let mut gaps = vec![];
    let mut i = a;
    while i < b {
        if rms[i] > t * 1.7 {
            i += 1;
            continue;
        }
        let l = i;
        while i < b && rms[i] <= t * 1.7 {
            i += 1
        }
        if l > a && i < b && i - l >= 22 {
            gaps.push(((l + 4) * W, (i - 5) * W))
        }
    }
    Ok((a * W, (b * W).min(x.len()), gaps))
}
/// Shorten real silences before accelerating speech. An explicit pause
/// adjustment supersedes fitting. The layout and renderer share this rule.
pub fn pause_len(n: usize, delta: i64, fit: u16) -> usize {
    if delta != 0 {
        return (n as i64 + delta * 48).max(24 * 48) as usize;
    }
    let spare = (n * 55 / 100).min(n.saturating_sub(80 * MS)).min(320 * MS);
    n - spare * fit as usize / 1000
}
pub fn pauses(
    x: &[f32],
    gaps: &[(usize, usize)],
    delta: i64,
    fit: u16,
    sync: &[(usize, i64)],
) -> Vec<f32> {
    if delta == 0 && fit == 0 && sync.is_empty() {
        return x.to_vec();
    }
    let mut out = vec![];
    let mut last = 0;
    let mut matched = sync.iter().peekable();
    for (index, &(l, r)) in gaps.iter().enumerate() {
        if r > x.len() || r - l < 24 * MS || r <= last {
            continue;
        }
        let add = matched.next_if(|&&(i, _)| i == index).map_or(0, |x| x.1);
        let n = (pause_len(r - l, delta, fit) as i64 + add) as usize;
        if n == r - l {
            continue;
        }
        let middle = (l + r) / 2;
        out.extend_from_slice(&x[last..l]);
        if n < r - l {
            let a = l + n / 2;
            let b = r - n.div_ceil(2);
            let fade = (n / 2).min(4 * MS);
            out.extend_from_slice(&x[l..a - fade]);
            for j in 0..fade {
                let k = j as f32 / fade as f32;
                out.push(x[a - fade + j] * (1. - k) + x[b - fade + j] * k)
            }
            out.extend_from_slice(&x[b..r]);
        } else {
            out.extend_from_slice(&x[l..middle]);
            let tail = out.len();
            for j in 0..MS * 4 {
                out[tail - 1 - j] *= j as f32 / (MS * 4) as f32;
            }
            out.resize(out.len() + n - (r - l), 0.);
            out.extend(
                x[middle..r]
                    .iter()
                    .enumerate()
                    .map(|(i, v)| v * (i as f32 / (MS * 4) as f32).min(1.)),
            );
        }
        last = r;
    }
    out.extend_from_slice(&x[last..]);
    out
}
// Speech WSOLA. Search about the absolute analysis position (not the last
// match) to avoid accumulating drift. Two-pass decimated normalized NCC.
fn wsola(x: &[f32], size: usize) -> Vec<f32> {
    const H: usize = 720;
    const SEEK: usize = 528;
    if size == x.len() {
        return x.to_vec();
    }
    if x.len() < H * 3 || size < H * 3 {
        return linear(x, size);
    }
    let mut y = vec![0.; size];
    y[..H * 2].copy_from_slice(&x[..H * 2]);
    let mut i = H;
    let fade = (0..H)
        .map(|k| 0.5 - 0.5 * (PI * k as f32 / H as f32).cos())
        .collect::<Vec<_>>();
    while i + H < size {
        let n = (size - i).min(2 * H);
        let target = (i * (x.len() - n) / (size - n)).min(x.len() - n);
        let (lo, hi) = (
            target.saturating_sub(SEEK),
            (target + SEEK).min(x.len() - n),
        );
        let mut best = target;
        if i + n < size {
            let score = |off: usize, dec: usize| {
                let (mut aa, mut bb, mut ab) = (1e-9f32, 1e-9f32, 0.);
                for k in (0..H).step_by(dec) {
                    let a = y[i + k];
                    let b = x[off + k];
                    aa += a * a;
                    bb += b * b;
                    ab += a * b;
                }
                ab / (aa * bb).sqrt() - 0.038 * (off.abs_diff(target) as f32 / SEEK as f32).powi(2)
            };
            for (l, h, d, step) in [(lo, hi, 6, 4), (0, 0, 2, 1)] {
                let (l, h) = if step == 1 {
                    (best.saturating_sub(6).max(lo), (best + 6).min(hi))
                } else {
                    (l, h)
                };
                let mut high = score(best, d);
                for j in (l..=h).step_by(step) {
                    let v = score(j, d);
                    if v > high {
                        high = v;
                        best = j
                    }
                }
            }
        }
        for k in 0..H {
            y[i + k] += (x[best + k] - y[i + k]) * fade[k]
        }
        y[i + H..i + n].copy_from_slice(&x[best + H..best + n]);
        if i + n == size {
            break;
        }
        i += H;
    }
    y
}
fn linear(x: &[f32], size: usize) -> Vec<f32> {
    if x.is_empty() {
        return vec![0.; size];
    }
    (0..size)
        .map(|i| {
            let j = i * (x.len() - 1);
            let n = (size - 1).max(1);
            let a = j / n;
            let k = (j % n) as f32 / n as f32;
            x[a] * (1. - k) + x[(a + 1).min(x.len() - 1)] * k
        })
        .collect()
}
pub fn stretch(x: &[f32], size: usize, semitones: f32) -> Result<Vec<f32>> {
    if size == x.len() && semitones == 0. {
        return Ok(x.to_vec());
    }
    let rate = x.len() as f32 / size.max(1) as f32;
    if semitones == 0. && (0.82..1.23).contains(&rate) && size > 2400 {
        return Ok(wsola(x, size));
    }
    let mut padded = vec![0.; HZ / 5];
    padded.extend_from_slice(x);
    padded.resize(padded.len() + HZ / 4, 0.);
    let fx = format!(
        "rubberband=tempo={rate:.8}:pitch={:.8}:pitchq=quality:formant=preserved:transients=mixed",
        2f32.powf(semitones / 12.)
    );
    let y = match filter(&bytes(&padded), "f32le", &fx) {
        Ok(y) => y,
        Err(_) if semitones == 0. => return Ok(wsola(x, size)),
        Err(e) => return Err(e),
    };
    let (a, b, _) = edges(&y)?;
    // Compensate real-time stretcher latency by measuring the active support
    // of the guarded output, not by discarding a preset number of samples.
    Ok(wsola(&y[a..b], size))
}
fn biquad(x: &mut [f32], b: [f32; 3], a: [f32; 2]) {
    let (mut x1, mut x2, mut y1, mut y2) = (0., 0., 0., 0.);
    for v in x {
        let y = b[0] * *v + b[1] * x1 + b[2] * x2 - a[0] * y1 - a[1] * y2;
        x2 = x1;
        x1 = *v;
        y2 = y1;
        y1 = y;
        *v = y;
    }
}
pub fn level(x: &[f32]) -> f32 {
    let mut w = x.to_vec();
    biquad(
        &mut w,
        [1.5351249, -2.6916962, 1.1983929],
        [-1.6906593, 0.73248076],
    );
    biquad(&mut w, [1., -2., 1.], [-1.9900475, 0.99007225]);
    let mut bins = vec![];
    for i in (0..w.len()).step_by(4800) {
        let q = &w[i..(i + 19200).min(w.len())];
        if q.len() < 19200 && i > 0 {
            break;
        }
        let z = q.iter().map(|s| s * s).sum::<f32>() / q.len() as f32;
        if z > 1.2e-7 {
            bins.push(z)
        }
    }
    let avg = bins.iter().sum::<f32>() / bins.len().max(1) as f32;
    let mut count = 0;
    let energy = bins
        .into_iter()
        .filter(|z| *z >= avg * 0.1)
        .inspect(|_| count += 1)
        .sum::<f32>()
        / count.max(1) as f32;
    -0.691 + 10. * energy.max(1e-12).log10()
}
pub fn gain(db: f32) -> f32 {
    10f32.powf(db / 20.)
}
/// Stereo-linked peak limiter, 4 ms attack anticipation. Mix windows supply
/// handles on both sides so seeking to a phrase and exporting share gain.
pub fn limit(x: &mut [f32]) {
    let mut q = VecDeque::<(usize, f32)>::new();
    let mut next = 0;
    let mut applied = 1.;
    for i in 0..x.len() / 2 {
        while next < (i + 192).min(x.len() / 2) {
            let peak = x[next * 2].abs().max(x[next * 2 + 1].abs());
            while q.back().is_some_and(|v| v.1 <= peak) {
                q.pop_back();
            }
            q.push_back((next, peak));
            next += 1;
        }
        while q.front().is_some_and(|v| v.0 < i) {
            q.pop_front();
        }
        let desired = 0.886 / q.front().unwrap().1.max(0.886);
        applied = desired.min(applied + (1. - applied) * 0.00035);
        x[2 * i] *= applied;
        x[2 * i + 1] *= applied;
    }
}

// Mid and side packed into one complex transform. Only the estimated excess
// in the centred component is subtracted: L-R survives exactly.
const N: usize = 2048;
const H: usize = N / 4;
const B: usize = N / 2 + 1;
type C = [f32; 2];
pub(crate) struct Plan {
    twiddle: Vec<C>,
    perm: Vec<usize>,
    window: Vec<f32>,
}
static FFT: LazyLock<Plan> = LazyLock::new(|| Plan::new(N));
impl Plan {
    pub(crate) fn new(size: usize) -> Self {
        debug_assert!(size.is_power_of_two());
        Self {
            twiddle: (0..size / 2)
                .map(|i| {
                    let (s, c) = (-2. * PI * i as f32 / size as f32).sin_cos();
                    [c, s]
                })
                .collect(),
            perm: (0..size)
                .map(|i| i.reverse_bits() >> (usize::BITS - size.ilog2()))
                .collect(),
            window: (0..size)
                .map(|i| (PI * (i as f32 + 0.5) / size as f32).sin())
                .collect(),
        }
    }
    pub(crate) fn transform(&self, x: &mut [C], inverse: bool) {
        fft(self, x, if inverse { -1. } else { 1. })
    }
}
fn fft(plan: &Plan, x: &mut [C], sign: f32) {
    for (i, &j) in plan.perm.iter().enumerate() {
        if i < j {
            x.swap(i, j)
        }
    }
    let mut n = 1;
    while n < x.len() {
        let stride = x.len() / (2 * n);
        for q in x.chunks_exact_mut(2 * n) {
            let (l, r) = q.split_at_mut(n);
            for (i, (a, b)) in l.iter_mut().zip(r).enumerate() {
                let [wr, wi] = plan.twiddle[i * stride];
                let wi = wi * sign;
                let re = wr * b[0] - wi * b[1];
                let im = wr * b[1] + wi * b[0];
                *b = [a[0] - re, a[1] - im];
                a[0] += re;
                a[1] += im;
            }
        }
        n *= 2;
    }
}
const D: usize = 28;
struct Column {
    mid: Vec<C>,
    side: Vec<f32>,
    power: Vec<f32>,
    band: [f32; D],
    reference: bool,
}
fn column(x: &[f32], start: usize, ref_ok: bool) -> Column {
    let p = &*FFT;
    let mut v = vec![[0., 0.]; N];
    for ((q, a), w) in v
        .iter_mut()
        .zip(x[start * 2..].chunks_exact(2))
        .zip(&p.window)
    {
        *q = [(a[0] + a[1]) * w * 0.5, (a[0] - a[1]) * w * 0.5];
    }
    fft(p, &mut v, 1.);
    let mut res = Column {
        mid: vec![[0., 0.]; B],
        side: vec![0.; B],
        power: vec![0.; B],
        band: [0.; D],
        reference: ref_ok,
    };
    for k in 0..B {
        let [ar, ai] = v[k];
        let [br, bi] = v[(N - k) % N];
        let m = [(ar + br) * 0.5, (ai - bi) * 0.5];
        let s = ((ar - br).powi(2) + (ai + bi).powi(2)) * 0.25;
        let e = m[0] * m[0] + m[1] * m[1];
        res.mid[k] = m;
        res.side[k] = s;
        res.power[k] = e;
        let b = (k as f32).sqrt().mul_add(1.27, 0.) as usize;
        res.band[b.min(D - 1)] += (e + 2.5 * s).sqrt();
    }
    let mut norm = 1e-8;
    for v in &mut res.band {
        *v = v.sqrt();
        norm += *v * *v
    }
    for v in &mut res.band {
        *v /= norm.sqrt()
    }
    res
}
/// Search non-adjacent spectra on compact band descriptors. Prefer genuine
/// pauses, but keep a lower quantile for continuous mono speech.
fn neighbours(cols: &[Column], i: usize) -> Vec<usize> {
    let c = &cols[i];
    let mut scores = Vec::new();
    for (j, x) in cols.iter().enumerate().step_by(3) {
        if i.abs_diff(j) < 27 {
            continue;
        }
        let sim = x.band.iter().zip(c.band).map(|(a, b)| a * b).sum::<f32>();
        scores.push((
            sim + if x.reference { 0.21 } else { 0. } - i.abs_diff(j) as f32 * 0.000054,
            j,
        ))
    }
    scores.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    let mut selected = Vec::with_capacity(11);
    for (_, j) in scores {
        if selected.iter().all(|&n| j.abs_diff(n) >= 9) {
            selected.push(j)
        }
        if selected.len() == 11 {
            break;
        }
    }
    selected
}
fn soft(z: f32) -> f32 {
    let u = z.clamp(0., 1.);
    u * u * (3. - 2. * u)
}
/// Return a mono dialogue estimate, not a replacement soundtrack. All time
/// coordinates in this function are sample offsets in the supplied window.
pub fn dialogue(x: &[f32], spoken: &[(usize, usize)]) -> Vec<f32> {
    // Keep STFT work off the picture/flow pool, even during parallel exports.
    static AUDIO: LazyLock<Option<rayon::ThreadPool>> = LazyLock::new(|| {
        let n = std::thread::available_parallelism()
            .map_or(2, usize::from)
            .clamp(1, 4);
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .thread_name(|k| format!("voice-{k}"))
            .build()
            .ok()
    });
    let run = || separate(x, spoken);
    AUDIO.as_ref().map_or_else(run, |pool| pool.install(run))
}
fn separate(x: &[f32], spoken: &[(usize, usize)]) -> Vec<f32> {
    let size = x.len() / 2;
    let p = &*FFT;
    let mut out = vec![0.; size];
    let mut padded = vec![0.; 2 * N];
    padded.extend_from_slice(x);
    padded.resize(size * 2 + 4 * N, 0.);
    let cols = (0..(size + N).div_ceil(H))
        .into_par_iter()
        .with_min_len(8)
        .map(|j| {
            let at = j * H;
            let pos = at.saturating_sub(N / 2);
            column(
                &padded,
                at,
                at >= N / 2
                    && pos + N / 2 < size
                    && !spoken.iter().any(|&(a, b)| pos + N > a && pos < b + N),
            )
        })
        .collect::<Vec<_>>();
    const LIMIT: usize = 305 + 142;
    // The neighbourhood is constant over three windows. Compute its
    // per-bin quantile only once, stopping after the last contributing bin.
    let mut attenuation = vec![[0.; LIMIT + 1]; cols.len()];
    attenuation
        .par_chunks_mut(3)
        .with_min_len(3)
        .enumerate()
        .for_each(|(index, group)| {
            let first = index * 3;
            let matches = neighbours(&cols, first);
            if matches.len() < 3 {
                return;
            }
            let mut q = [0f32; 11];
            let n = matches.len();
            let refs = matches.iter().filter(|&&j| cols[j].reference).count();
            let (index, scale) = if refs >= n / 2 {
                (n / 2, 1.44)
            } else {
                (n / 3, 1.13)
            };
            let mut floor = [0f32; LIMIT + 1];
            for (k, f) in floor.iter_mut().enumerate().skip(1) {
                for (u, &j) in matches.iter().enumerate() {
                    q[u] = cols[j].power[k];
                }
                q[..n].sort_unstable_by(f32::total_cmp);
                *f = q[index] * scale;
            }
            for (row, mask) in group.iter_mut().enumerate() {
                let i = first + row;
                let c = &cols[i];
                let local = &cols[i.saturating_sub(1)..=(i + 1).min(cols.len() - 1)];
                for k in 2..LIMIT {
                    let band_floor = floor[k - 1] + floor[k] + floor[k + 1];
                    let background = floor[k] * 0.71 + band_floor * (0.29 / 3.);
                    let signal = c.power[k] + 1e-10;
                    if signal <= background {
                        continue;
                    }
                    let mut energy = 0.;
                    let mut side = 0.;
                    for z in local {
                        for f in k - 1..=k + 1 {
                            energy += z.power[f];
                            side += z.side[f];
                        }
                    }
                    if energy <= 0.38 * side {
                        continue;
                    }
                    let excess = 1. - (background / signal).powf(0.72);
                    let centre = soft((energy - 0.38 * side) / (energy + 1.45 * side + 1e-9) * 1.4);
                    let speech = soft((k as f32 - 1.) / 3.) * (1. - soft((k as f32 - 305.) / 142.));
                    // Reject isolated stochastic peaks.
                    let snr = energy / (3. * band_floor + 1e-9);
                    let confidence = 0.11 + 0.89 * soft((snr - 1.10) / 2.45);
                    mask[k] = excess * centre * speech * confidence;
                }
            }
        });
    // Two real synthesis windows share one inverse transform. Only the
    // fixed-order overlap/add is serial; no atomic writes to the output.
    let spec = |i: usize, k: usize| {
        if i >= cols.len() {
            return [0., 0.];
        }
        let v = attenuation[i][k];
        let near = (attenuation[i.saturating_sub(1)][k]
            + attenuation[(i + 1).min(cols.len() - 1)][k])
            * 0.5;
        let band = (attenuation[i][k.saturating_sub(1)] + attenuation[i][(k + 1).min(LIMIT)]) * 0.5;
        let m = 0.65 * v + 0.23 * near + 0.12 * band;
        let [x, y] = cols[i].mid[k];
        [x * m, y * m]
    };
    let mut frames = vec![[0.; 2]; cols.len().div_ceil(2) * N];
    frames
        .par_chunks_exact_mut(N)
        .with_min_len(4)
        .enumerate()
        .for_each(|(j, work)| {
            for k in 0..=LIMIT {
                let [a, b] = spec(j * 2, k);
                let [c, d] = spec(j * 2 + 1, k);
                work[k] = [a - d, b + c];
                if k > 0 {
                    work[N - k] = [a + d, c - b]
                }
            }
            fft(p, work, -1.);
        });
    let mut norm = vec![0.; size];
    for i in 0..cols.len() {
        let work = &frames[i / 2 * N..];
        let start = i * H;
        for k in N.saturating_sub(start)..N.min((size + N).saturating_sub(start)) {
            let pos = start + k - N;
            out[pos] += work[k][i % 2] * p.window[k] / N as f32;
            norm[pos] += p.window[k] * p.window[k];
        }
    }
    for (v, w) in out.iter_mut().zip(norm) {
        *v /= w.max(0.001)
    }
    out
}
