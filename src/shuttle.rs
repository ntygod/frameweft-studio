//! Opportunistic, lossless seek history for the interactive decoder.
//! Keep exact native planes, never an RGB proxy. Uniform areas of screen
//! recordings, titles and animation are cheap. On camera noise retain the
//! ordinary decoder run instead of consuming CPU trying to pack it.
use super::*;
use rayon::prelude::*;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

const BLOCK: usize = 32;
const BAND: usize = 512;
const IN_FLIGHT: usize = 4;
struct Layout {
    format: i32,
    width: i32,
    height: i32,
    range: i32,
    space: i32,
    planes: [(usize, usize); 3],
}
impl Layout {
    fn read(p: &Picture) -> Option<Self> {
        unsafe {
            let width = field::<i32>(p.raw, 104);
            let height = field::<i32>(p.raw, 108);
            let format = field::<i32>(p.raw, 116);
            let name = (p.api.name)(format);
            if name.is_null() {
                return None;
            }
            let s = std::ffi::CStr::from_ptr(name).to_str().ok()?;
            let (sampling, depth) = s
                .strip_prefix("yuvj")
                .or_else(|| s.strip_prefix("yuv"))?
                .split_once('p')?;
            let (dx, dy) = match sampling {
                "420" => (2, 2),
                "422" => (2, 1),
                "444" => (1, 1),
                _ => return None,
            };
            let n = match depth {
                "" => 1,
                "9le" | "10le" | "12le" | "14le" | "16le" => 2,
                _ => return None,
            };
            let (w, h) = (width as usize, height as usize);
            let uv = (w.div_ceil(dx) * n, h.div_ceil(dy));
            let planes = [(w * n, h), uv, uv];
            let step = field::<[i32; 8]>(p.raw, 64);
            let data = field::<[P; 8]>(p.raw, 0);
            if planes
                .iter()
                .enumerate()
                .any(|(i, &(len, _))| data[i].is_null() || step[i] < len as i32)
            {
                return None;
            }
            Some(Self {
                width,
                height,
                format,
                range: field(p.raw, 280),
                space: field(p.raw, 292),
                planes,
            })
        }
    }
    // Row slices exclude padding, including the last line. All pointers
    // refer to one owned software AVFrame, never a device mapping.
    fn row<'a>(&self, p: &'a Picture, i: usize, j: usize) -> &'a [u8] {
        let (n, h) = self.planes[i];
        debug_assert!(j < h);
        unsafe {
            let step = field::<[i32; 8]>(p.raw, 64)[i] as usize;
            let ptr = field::<[P; 8]>(p.raw, 0)[i] as *const u8;
            std::slice::from_raw_parts(ptr.add(j * step), n)
        }
    }
    fn worthwhile(&self, p: &Picture) -> bool {
        let (line, h) = self.planes[0];
        if line < BLOCK || h < 16 {
            return false;
        }
        let mut matches = 0;
        for i in 0..32 {
            let a = ((i * 13 + 3) % (line / BLOCK)) * BLOCK;
            let y = 1 + i * (h - 1) / 32;
            if self.row(p, 0, y)[a..a + BLOCK] == self.row(p, 0, y - 1)[a..a + BLOCK] {
                matches += 1
            }
        }
        // Packing small planes is cheap and lets us release the long
        // raw run earlier, even if fewer of the sampled blocks repeat.
        let threshold = if p.size < 2 << 20 { 12 } else { 16 };
        matches >= threshold
    }
}
// Each frame is self-contained. Evicting a stop cannot orphan another.
// In a changed 32-byte block most vertical deltas are still tiny. Four
// independent groups fit one selector byte. Arithmetic wraps per byte,
// so this also preserves arbitrary high-bit-depth and chroma planes.
// In a photographed scene, most neighbouring pixels differ by more than
// two bits. The independent reader uses six-bit deltas instead. Fold
// adjacent lanes from bytes to pairs, then quads, then a 48-bit word.
const FOLD: [(u64, u32); 3] = [
    (0x003f_003f_003f_003f, 2),
    (0x0000_0fff_0000_0fff, 4),
    (0x00ff_ffff, 8),
];
fn emit(row: &[u8; BLOCK], prev: &[u8; BLOCK], data: &mut Vec<u8>, dense: bool) {
    let tag = data.len();
    data.push(0);
    let mut modes = 0;
    for i in 0..4 {
        let at = i * 8;
        let (x, y) = (&row[at..at + 8], &prev[at..at + 8]);
        if x == y {
            continue;
        }
        let delta: [u8; 8] = std::array::from_fn(|j| x[j].wrapping_sub(y[j]));
        let two = u64::from_le_bytes(delta.map(|v| v.wrapping_add(2)));
        let four = u64::from_le_bytes(delta.map(|v| v.wrapping_add(8)));
        let mut six = u64::from_le_bytes(delta.map(|v| v.wrapping_add(32)));
        // Keep bytes in two or four bit lanes, folding the high bytes
        // into the empty bits between the first two or four.
        let mode = if !dense && two & !0x0303_0303_0303_0303 == 0 {
            let v = two | (two >> 14) | (two >> 28) | (two >> 42);
            data.extend_from_slice(&(v as u16).to_le_bytes());
            1
        } else if four & !0x0f0f_0f0f_0f0f_0f0f == 0 {
            data.extend_from_slice(&((four | (four >> 28)) as u32).to_le_bytes());
            2
        } else if dense && six & !0x3f3f_3f3f_3f3f_3f3f == 0 {
            for (mask, shift) in FOLD {
                six = (six & mask) | ((six & !mask) >> shift);
            }
            data.extend_from_slice(&six.to_le_bytes()[..6]);
            1
        } else {
            data.extend_from_slice(x);
            3
        };
        modes |= mode << (i * 2);
    }
    data[tag] = modes;
}
fn expand(dst: &mut [u8; BLOCK], rest: &mut &[u8], dense: bool) {
    let modes = rest[0];
    *rest = &rest[1..];
    for i in 0..4 {
        let off = i * 8;

        let out = &mut dst[off..off + 8];
        match (modes >> (i * 2)) & 3 {
            0 => {}
            3 => {
                out.copy_from_slice(&rest[..8]);
                *rest = &rest[8..];
            }
            mode => {
                let (bias, code) = if mode == 1 && dense {
                    let mut bytes = [0; 8];
                    bytes[..6].copy_from_slice(&rest[..6]);
                    *rest = &rest[6..];
                    let mut v = u64::from_le_bytes(bytes);
                    for (mask, shift) in FOLD.into_iter().rev() {
                        v = (v & mask) | ((v & !mask) << shift);
                    }
                    (32, v)
                } else if mode == 1 {
                    let v = u16::from_le_bytes(rest[..2].try_into().unwrap()) as u64;
                    *rest = &rest[2..];
                    (
                        2,
                        (v | (v << 14) | (v << 28) | (v << 42)) & 0x0303_0303_0303_0303,
                    )
                } else {
                    let v = u32::from_le_bytes(rest[..4].try_into().unwrap()) as u64;
                    *rest = &rest[4..];
                    (8, (v | (v << 28)) & 0x0f0f_0f0f_0f0f_0f0f)
                };
                let diff = code.to_le_bytes();
                for j in 0..8 {
                    out[j] = out[j].wrapping_add(diff[j]).wrapping_sub(bias)
                }
            }
        }
    }
}
pub(super) struct Packed {
    desc: Layout,
    dense: bool,
    pts: i64,
    until: i64,
    size: usize,
    offsets: Vec<(usize, usize)>,
    changes: Vec<u16>,
    data: Vec<u8>,
}
impl Packed {
    fn cost(&self) -> usize {
        self.data.capacity()
            + self.changes.capacity() * 2
            + self.offsets.capacity() * std::mem::size_of::<(usize, usize)>()
    }
    fn build(p: &Picture, desc: Layout, until: i64) -> Option<Self> {
        Self::pack(p, desc, until, false)
    }
    pub(super) fn for_window(p: &Picture, until: i64) -> Option<Self> {
        // An independent reader need not meet the live rewind path's
        // compression ratio. Require an actual saving including indexes.
        let pic = Self::pack(p, Layout::read(p)?, until, true)?;
        (pic.cost() < p.size * 9 / 10).then_some(pic)
    }
    fn pack(p: &Picture, desc: Layout, until: i64, dense: bool) -> Option<Self> {
        let (slots, bytes, limit) = if dense {
            (0, p.size * 3 / 4, p.size * 9 / 10)
        } else {
            (p.size / 320, p.size / 16, p.size * 2 / 5)
        };
        let mut changes = Vec::with_capacity(slots);
        let mut data = Vec::with_capacity(bytes);

        let mut offsets =
            Vec::with_capacity(desc.planes.iter().map(|&(_, h)| h.div_ceil(BAND)).sum());
        for (i, (_, h)) in desc.planes.into_iter().enumerate() {
            for j in 0..h {
                // Give each band one complete first line. Seeking backwards
                // can then reconstruct independent rows on the render pool.
                if j % BAND == 0 {
                    offsets.push((changes.len(), data.len()));
                    data.extend_from_slice(desc.row(p, i, j));
                    continue;
                }
                if data.len() > limit {
                    return None;
                }
                let line = desc.row(p, i, j);
                let prev = desc.row(p, i, j - 1);
                if dense {
                    // Store every block in order. No sparse index or
                    // per-line count on high-entropy camera footage.
                    for (l, r) in line.chunks(BLOCK).zip(prev.chunks(BLOCK)) {
                        if let Some(block) = l.first_chunk::<BLOCK>() {
                            emit(block, r.try_into().unwrap(), &mut data, true);
                        } else {
                            data.extend_from_slice(l);
                        }
                    }
                    continue;
                }
                // Each row starts with the count of changed blocks. Even
                // a 32768-wide 16-bit plane uses just 2048 block indexes.
                let n = changes.len();
                changes.push(0);
                for (slot, (l, r)) in line.chunks(BLOCK).zip(prev.chunks(BLOCK)).enumerate() {
                    if l != r {
                        changes.push(slot as u16);
                        if l.len() == BLOCK {
                            emit(
                                l.try_into().unwrap(),
                                r.try_into().unwrap(),
                                &mut data,
                                false,
                            )
                        } else {
                            data.extend_from_slice(l)
                        }
                    }
                }
                changes[n] = (changes.len() - 1 - n) as u16;
            }
        }
        data.shrink_to_fit();
        changes.shrink_to_fit();
        Some(Self {
            desc,
            dense,
            pts: p.pts,
            until,
            size: p.size,
            offsets,
            changes,
            data,
        })
    }
    fn restore_band(&self, index: usize, part: &mut [MaybeUninit<u8>], pitch: usize, n: usize) {
        let (a, b) = self.offsets[index];
        let mut changes = &self.changes[a..];
        let mut rest = &self.data[b..];
        let mut rows = part.chunks_mut(pitch);
        let mut prev = rows.next().unwrap()[..n].write_copy_of_slice(&rest[..n]);
        rest = &rest[n..];
        for row in rows {
            let line = row[..n].write_copy_of_slice(prev);
            if self.dense {
                for chunk in line.chunks_mut(BLOCK) {
                    if let Some(block) = chunk.first_chunk_mut::<BLOCK>() {
                        expand(block, &mut rest, true);
                    } else {
                        let (bytes, next) = rest.split_at(chunk.len());
                        chunk.copy_from_slice(bytes);
                        rest = next;
                    }
                }
                prev = line;
                continue;
            }
            let (cols, next) = changes[1..].split_at(changes[0] as usize);
            changes = next;
            for &slot in cols {
                let out = &mut line[slot as usize * BLOCK..];
                if let Some(block) = out.first_chunk_mut::<BLOCK>() {
                    expand(block, &mut rest, false);
                } else {
                    let (bytes, next) = rest.split_at(out.len());
                    out.copy_from_slice(bytes);
                    rest = next;
                }
            }
            prev = line;
        }
    }
    pub(super) fn restore(&self, api: &'static Api) -> Option<Picture> {
        let d = &self.desc;
        unsafe {
            let raw = (api.frame)();
            if raw.is_null() {
                return None;
            }
            let pic = Picture {
                api,
                raw,
                size: self.size,
                pts: self.pts,
            };
            for (at, v) in [
                (104, d.width),
                (108, d.height),
                (116, d.format),
                (280, d.range),
                (292, d.space),
            ] {
                raw.cast::<u8>().add(at).cast::<i32>().write_unaligned(v);
            }
            if (api.frame_buffer)(raw, 64) < 0 {
                return None;
            }
            let planes = field::<[P; 8]>(raw, 0);
            let strides = field::<[i32; 8]>(raw, 64);
            let mut jobs = Vec::with_capacity(self.offsets.len());
            for (i, (n, h)) in d.planes.into_iter().enumerate() {
                let pitch = strides[i] as usize;
                if planes[i].is_null() || strides[i] < n as i32 {
                    return None;
                }
                // The new AVFrame owns disjoint, uninitialized planes. Split
                // at complete lines and leave row padding untouched.
                let plane = std::slice::from_raw_parts_mut(
                    planes[i].cast::<MaybeUninit<u8>>(),
                    (h - 1) * pitch + n,
                );
                for part in plane.chunks_mut(BAND * pitch) {
                    jobs.push((jobs.len(), part, pitch, n));
                }
            }
            let restore = |(index, part, pitch, n)| self.restore_band(index, part, pitch, n);
            if self.size >= 4 << 20 || self.dense && self.size >= 1 << 20 {
                jobs.into_par_iter().for_each(restore);
            } else {
                jobs.into_iter().for_each(restore);
            }
            Some(pic)
        }
    }
}
#[derive(Default)]
struct Run {
    items: VecDeque<Packed>,
    stops: VecDeque<i64>,
    lead: VecDeque<i64>,
    bytes: usize,
    cap: usize,
}
impl Run {
    fn limit(&mut self, cap: usize) {
        self.cap = cap;
        while self.bytes > cap || self.items.len() > 360 {
            // A seek can traverse hundreds of unused frames. Evict
            // speculative entries before a stop the editor actually visited.
            let cold = self
                .items
                .iter()
                .rposition(|v| !self.stops.contains(&v.pts) && !self.lead.contains(&v.pts))
                .or_else(|| {
                    self.items
                        .iter()
                        .rposition(|v| !self.stops.contains(&v.pts))
                });
            let i = cold.unwrap_or(self.items.len() - 1);
            self.bytes -= self.items.remove(i).unwrap().cost()
        }
    }
}
// Only refcounted *software* frames duplicated via av_frame_clone can
// leave the decode thread. The decoder, hardware frames and converters stay
// single-owner. Bound the number of spare frame references in flight.
pub(super) struct Pending(Picture);
unsafe impl Send for Pending {}
impl Pending {
    pub fn copy(p: &Picture) -> Option<Self> {
        let raw = unsafe { (p.api.frame_clone)(p.raw) };
        (!raw.is_null()).then(|| Self(Picture {
            api: p.api,
            raw,
            pts: p.pts,
            size: p.size,
        }))
    }
    pub fn picture(&self) -> Option<Picture> {
        Self::copy(&self.0).map(|copy| copy.0)
    }
    fn encode(self, d: Layout, until: i64) -> Option<Packed> {
        Packed::build(&self.0, d, until)
    }
}
#[derive(Default)]
pub(super) struct History {
    run: Arc<Mutex<Run>>,
    busy: Arc<AtomicUsize>,
    skip: u8,
    pub hits: u64,
    pub uses: bool,
}
impl History {
    // Use more of the existing rewind allowance for *proven* compact planes.
    // Give it back on noisy footage, uncompressed stops or narrow buffers.
    pub fn budget(&self, cap: usize, raw: usize, frame: usize) -> usize {
        let mut run = self.run.lock().unwrap();
        let compact = self.skip == 0
            && run.items.len() >= 8
            && frame > 0
            && run.bytes / run.items.len() <= frame / 4;
        let lent = if compact {
            (raw / 2).min(raw.saturating_sub(7 * frame))
        } else {
            0
        };
        run.limit(cap + lent);
        lent
    }
    // Keep headroom for upcoming user-selected stops. Never prime sparse
    // regions while compression is disabled or while jobs are backing up.
    pub fn headroom(&self) -> bool {
        if self.skip != 0 || self.busy.load(Relaxed) >= IN_FLIGHT {
            return false;
        }
        let run = self.run.lock().unwrap();
        run.bytes < run.cap * 4 / 5
    }
    // A real adjacent display timestamp supersedes the conservative
    // single-tick interval used during sparse decode. Remember the PTS
    // even if its worker is still packing the planes.
    pub fn lead(&self, pts: i64, end: i64) -> bool {
        if !self.uses {
            return false;
        }
        let mut r = self.run.lock().unwrap();
        r.lead.retain(|&t| t != pts);
        r.lead.push_front(pts);
        r.lead.truncate(32);
        if let Some(p) = r.items.iter_mut().find(|v| v.pts == pts) {
            p.until = p.until.max(end);
            return true;
        }
        false
    }
    pub fn covers(&self, pts: i64, end: i64) -> bool {
        self.uses && self.start(end - 1) == Some(pts)
    }
    pub fn start(&self, t: i64) -> Option<i64> {
        self.run
            .lock()
            .unwrap()
            .items
            .iter()
            .find(|p| p.pts <= t && t < p.until)
            .map(|p| p.pts)
    }
    pub fn get(&mut self, t: i64, f: &'static Api) -> Option<Picture> {
        let mut r = self.run.lock().unwrap();
        let i = r.items.iter().position(|p| p.pts <= t && t < p.until)?;
        let mut p = r.items.remove(i)?;
        // Do not block the decode workers during the native allocation/copy.
        r.bytes -= p.cost();
        drop(r);
        let pic = p.restore(f);
        let mut r = self.run.lock().unwrap();
        if let Some(other) = r.items.iter().position(|v| v.pts == p.pts) {
            let next = r.items.remove(other).unwrap();
            p.until = p.until.max(next.until);
            r.bytes -= next.cost();
        }
        r.bytes += p.cost();
        r.items.push_front(p);
        let cap = r.cap;
        r.limit(cap);
        if pic.is_some() {
            self.hits += 1
        }
        pic
    }
    // The background workers can be busy when a dense run arrives in a
    // burst. Fill only its missing neighbours at eviction, while we still
    // own the original. These are not user-selected stops.
    pub fn complete(&mut self, p: &Picture, until: i64) {
        if self.skip == 0 && until > p.pts && !self.lead(p.pts, until) {
            self.store(p, until, false);
        }
    }
    // Prioritize completed requests independently from pre-roll, including
    // fractional-rate requests between this PTS and the next presentation.
    pub fn protect(&mut self, p: &Picture, t: i64) -> bool {
        self.store(p, t.saturating_add(1), true)
    }
    fn store(&mut self, p: &Picture, until: i64, stop: bool) -> bool {
        if !self.uses || until <= p.pts {
            return false;
        }
        let mut run = self.run.lock().unwrap();
        if run.cap == 0 {
            return false;
        }
        let mut item = if let Some(i) = run.items.iter().position(|q| q.pts == p.pts) {
            let v = run.items.remove(i).unwrap();
            run.bytes -= v.cost();
            v
        } else {
            let Some(desc) = Layout::read(p) else {
                return false;
            };
            if !desc.worthwhile(p) {
                return false;
            }
            drop(run);
            let Some(mut packed) = Packed::build(p, desc, until) else {
                return false;
            };
            run = self.run.lock().unwrap();
            if let Some(i) = run.items.iter().position(|q| q.pts == p.pts) {
                let other = run.items.remove(i).unwrap();
                run.bytes -= other.cost();
                packed.until = packed.until.max(other.until);
            }
            packed
        };
        item.until = item.until.max(until);
        let cap = run.cap;
        if item.cost() > cap / 4 {
            return false;
        }
        if stop {
            run.stops.retain(|s| *s != p.pts);
            run.stops.push_front(p.pts);
            run.stops.truncate(14);
        }
        run.bytes += item.cost();
        run.items.push_front(item);
        run.limit(cap);
        true
    }
    pub fn offer(&mut self, p: &Picture, until: i64) {
        if self.skip > 0 {
            self.skip -= 1;
            return;
        }
        let slots = if p.size <= 14 << 20 { IN_FLIGHT } else { 2 };
        if p.size > 28 << 20 || self.busy.load(Relaxed) >= slots || self.covers(p.pts, until) {
            return;
        }
        let Some(desc) = Layout::read(p) else {
            self.skip = 48;
            return;
        };
        if !desc.worthwhile(p) {
            self.skip = 14;
            return;
        }
        let Some(task) = Pending::copy(p) else {
            return;
        };
        self.uses = true;
        let (run, busy) = (Arc::downgrade(&self.run), self.busy.clone());
        busy.fetch_add(1, Relaxed);
        rayon::spawn_fifo(move || {
            if let Some(packed) = task.encode(desc, until)
                && let Some(r) = run.upgrade()
            {
                let mut r = r.lock().unwrap();
                if let Some(prev) = r.items.iter_mut().find(|x| x.pts == packed.pts) {
                    prev.until = prev.until.max(packed.until)
                } else {
                    r.bytes += packed.cost();
                    r.items.push_front(packed);
                    let cap = r.cap;
                    r.limit(cap)
                }
            }
            busy.fetch_sub(1, Relaxed);
        });
    }
}
#[test]
fn unchanged_deltas_and_literals_round_trip() {
    let top = std::array::from_fn(|i| (i * 41) as u8);
    let mut current = top;
    for i in 8..BLOCK {
        let delta = match i / 8 {
            1 => (i as i8 & 3) - 2,
            2 => 2 * (i as i8 & 7) - 7,
            _ => 93,
        };
        current[i] = top[i].wrapping_add_signed(delta);
    }
    let mut bytes = vec![];
    emit(&current, &top, &mut bytes, false);
    assert_eq!(bytes.len(), 1 + 2 + 4 + 8);
    let mut rest = bytes.as_slice();
    let mut output = top;
    expand(&mut output, &mut rest, false);
    assert_eq!(output, current);
    assert!(rest.is_empty());
    current[8..16].copy_from_slice(&std::array::from_fn::<_, 8, _>(|i| {
        top[8 + i].wrapping_add_signed([-32, -23, -16, -9, 8, 15, 24, 31][i])
    }));
    bytes.clear();
    emit(&current, &top, &mut bytes, true);
    assert_eq!(bytes.len(), 1 + 6 + 4 + 8);
    let mut rest = bytes.as_slice();
    let mut output = top;
    expand(&mut output, &mut rest, true);
    assert_eq!(output, current);
    assert!(rest.is_empty());
}
