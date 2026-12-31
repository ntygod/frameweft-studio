//! Windowed source waveform for the timeline and the two-clock editor.
//! At high zoom read actual samples. Further out query a compact max pyramid
//! in source coordinates. Gain curves remain separate from source peaks.
use crate::{media, model::*, soundstage as dsp, tempo};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Arc, LazyLock, Mutex},
};
const SPAN: i64 = 384000;
const STEP: i64 = 48;
struct Pyramid {
    levels: Vec<Vec<f32>>,
}
type Key = (u64, i64);
static STORE: LazyLock<Mutex<VecDeque<(Key, Arc<Pyramid>)>>> = LazyLock::new(Default::default);
fn build(key: Key, a: &Asset) -> Result<Arc<Pyramid>> {
    {
        let mut store = STORE.lock().unwrap();
        if let Some(i) = store.iter().position(|(k, _)| *k == key) {
            let x = store.remove(i).unwrap();
            let result = x.1.clone();
            store.push_back(x);
            return Ok(result);
        }
    }
    let id = crate::memo::wave(a, key.1);
    let values = if let Some(b) = id.as_deref().and_then(crate::memo::get) {
        b.chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect::<Vec<_>>()
    } else {
        let x = tempo::native(a, key.1 * SPAN, (key.1 + 1) * SPAN)?;
        let values = x.chunks(STEP as usize).map(sample_peak).collect::<Vec<_>>();
        if let Some(id) = id {
            crate::memo::put(
                &id,
                &values
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect::<Vec<_>>(),
            )
        }
        values
    };
    let mut levels = vec![values];
    while levels.last().unwrap().len() > 1 {
        let next = levels
            .last()
            .unwrap()
            .chunks(8)
            .map(|q| q.iter().copied().fold(0f32, f32::max))
            .collect::<Vec<_>>();
        levels.push(next)
    }
    let z = Arc::new(Pyramid { levels });
    let mut store = STORE.lock().unwrap();
    if store.len() >= 640 {
        store.pop_front();
    }
    store.push_back((key, z.clone()));
    Ok(z)
}
fn sample_peak(x: &[[f32; 2]]) -> f32 {
    x.iter()
        .fold(0f32, |m, v| m.max(v[0].abs()).max(v[1].abs()))
}
struct Peaks<'a> {
    asset: &'a Asset,
    key: u64,
    last: Option<(i64, Arc<Pyramid>)>,
    raw: Option<(i64, Vec<[f32; 2]>)>,
    overview: Option<dsp::Samples>,
}
impl<'a> Peaks<'a> {
    fn new(a: &'a Asset) -> Self {
        Self {
            asset: a,
            key: tempo::signature(a),
            raw: None,
            last: None,
            overview: None,
        }
    }
    fn read(&mut self, x: i64, y: i64, wide: bool) -> Result<f32> {
        if !self.asset.audio {
            return Ok(0.);
        }
        let len = (self.asset.seconds * 48000.).round() as i64;
        let (mut a, b) = (x.min(y).max(0), x.max(y).min(len));
        if a >= b {
            return Ok(0.);
        }
        if wide {
            if self.overview.is_none() {
                self.overview = Some(dsp::cached(dsp::hash(("wide-dec", self.key)), || {
                    Ok(media::waveform(self.asset)?
                        .iter()
                        .map(|&v| v as f32 / 255.)
                        .collect())
                })?);
            }
            let v = self.overview.as_ref().unwrap();
            return Ok(
                v[(a * 1600 / len) as usize..((b * 1600 + len - 1) / len) as usize]
                    .iter()
                    .copied()
                    .fold(0., f32::max),
            );
        }
        if b - a < STEP * 2 {
            if self
                .raw
                .as_ref()
                .is_none_or(|(i, v)| *i > a || *i + (v.len() as i64) < b)
            {
                let at = a - 12000;
                self.raw = Some((at, tempo::native(self.asset, at, b + 12000)?))
            }
            let (i, v) = self.raw.as_ref().unwrap();
            return Ok(sample_peak(&v[(a - i) as usize..(b - i) as usize]));
        }
        let mut z = 0f32;
        while a < b {
            let at = a / SPAN;
            let end = b.min((at + 1) * SPAN);
            if self.last.as_ref().is_none_or(|v| v.0 != at) {
                self.last = Some((at, build((self.key, at), self.asset)?))
            }
            let data = &self.last.as_ref().unwrap().1.levels;
            let (mut l, r) = ((a % SPAN) / STEP, (end - at * SPAN + STEP - 1) / STEP);
            while l < r {
                let (mut i, mut stride) = (0, 1);
                while i + 1 < data.len() && l % (stride * 8) == 0 && l + stride * 8 <= r {
                    i += 1;
                    stride *= 8
                }
                z = z.max(data[i][(l / stride) as usize]);
                l += stride
            }
            a = end
        }
        Ok(z)
    }
}
pub(crate) fn source(c: &Clip, zero: i64, sample: i64, per: f64) -> i64 {
    let t = sample - zero - c.strip.as_ref().map_or(0, |s| s.delay);
    c.warp
        .as_ref()
        .map_or(t, |w| (w.sample(t as f64 / per).0 * per).round() as i64)
}
pub fn peaks(p: &Project, c: &Clip, v: &Value) -> Result<Vec<u8>> {
    let rate = p.rate();
    let per = 48000. / rate.hz();
    let first = rate.samples(c.start);
    let end = rate.samples(c.end());
    let zero = rate.samples(c.start - c.offset);
    let l = num(v, "from", first).max(first);
    let r = num(v, "until", end).min(end);
    ensure!(l < r, "可见区间已变化");
    let n = num(v, "width", 600).clamp(1, 4096);
    let mut peaks = vec![0; n as usize];
    let mut a = Peaks::new(p.asset(&c.asset)?);
    let sync = c
        .alignment
        .as_deref()
        .filter(|s| !s.bypass && v["camera"] != true);
    let mut other = sync
        .map(|s| p.asset(&s.asset).map(Peaks::new))
        .transpose()?;
    let wide = source(c, zero, r, per).abs_diff(source(c, zero, l, per)) > 48000 * 240;
    let mut i = source(c, zero, l, per);
    for j in 0..n {
        let k = source(c, zero, l + (r - l) * (j + 1) / n, per);
        let val = if let (Some(s), Some(b)) = (sync, other.as_mut()) {
            let u = s.at(i).round() as i64;
            let w = s.at(k).round() as i64;
            let (first, last) = b.asset.audio_span();
            if s.fallback && (u.max(w) <= first || u.min(w) >= last) {
                a.read(i, k, wide)?
            } else {
                b.read(u, w, wide)?
            }
        } else {
            a.read(i, k, wide)?
        };
        peaks[j as usize] = (val.sqrt() * 255.).round() as u8;
        i = k;
    }
    Ok(peaks)
}
pub fn sync_view(p: &Project, c: &Clip, t: i64, v: &Value) -> Result<Value> {
    let rate = p.rate();
    let t = t.clamp(c.start, c.end() - 1);
    let per = 48000. / rate.hz();
    let at = source(c, rate.samples(c.start - c.offset), rate.samples(t), per);
    let other = p.asset(v["asset"].as_str().unwrap_or_default())?;
    let s = c.alignment.as_deref().filter(|s| s.asset == other.id);
    let point = num(v, "sample", s.map_or(at, |a| a.at(at).round() as i64));
    anyhow::ensure!(point.abs_diff(0) < 1 << 45, "请填写有效的外录位置");
    let half = num(v, "half", 12000).clamp(240, 144000);
    let peaks = |a: &Asset, t: i64| -> Result<Vec<u8>> {
        let pcm = tempo::native(a, t - half, t + half)?;
        let max = sample_peak(&pcm).max(0.0003);
        Ok((0..360)
            .map(|j| {
                let (a, b) = (j * pcm.len() / 360, (j + 1) * pcm.len() / 360);
                (255. * (sample_peak(&pcm[a..b]) / max).sqrt()) as u8
            })
            .collect())
    };
    let rec = peaks(other, point)?;
    let cam = peaks(p.asset(&c.asset)?, at)?;
    let ppm = s.map_or(0., |s| (s.at(at + 1) - s.at(at) - 1.) * 1e6);
    Ok(
        json!({"sample":at,"target":point,"camera":cam,"recording":rec,"ppm":ppm,"half":half,"frame":t}),
    )
}
/// Audition a location in the recorder before an alignment exists.
pub fn cue(p: &Project, v: &Value) -> Result<Vec<u8>> {
    let a = p.asset(&text(v, "asset")?)?;
    let s = num(v, "sample", 0);
    ensure!(
        a.audio && s >= 0 && s <= (a.seconds * 48000.) as i64,
        "请选择录音中可试听的位置"
    );
    let start = (s - 12000).max(0);
    let data = tempo::native(a, start, (s + 60000).min((a.seconds * 48000.) as i64))?;
    Ok(dsp::bytes(data.as_flattened()))
}
pub fn clear() {
    STORE.lock().unwrap().clear()
}
