//! A single background reader for nearby timeline stops. Keep the native
//! planes and their presentation intervals. A miss uses the live decoder.
use super::*;
use std::ops::Range;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, SystemTime};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

struct Entry {
    start: i64,
    end: i64,
    picture: Stored,
}
enum Stored {
    Native(shuttle::Pending),
    Packed(Arc<shuttle::Packed>),
}

type Shelf = Mutex<Vec<Entry>>;

pub(super) struct Window {
    shelf: Arc<Shelf>,
    pub(super) whole: bool,
    requested: Range<i64>,
    requests: mpsc::Sender<Range<i64>>,
}

impl Window {
    fn find(run: &[Entry], t: i64) -> Option<&Entry> {
        let slot = run.partition_point(|p| p.end <= t);
        run.get(slot).filter(|p| p.start <= t)
    }
    pub fn get(&self, t: i64, f: &'static Api) -> Option<Picture> {
        let run = self.shelf.lock().ok()?;
        let stored = match &Self::find(&run, t)?.picture {
            Stored::Native(frame) => return frame.picture(),
            Stored::Packed(packed) => Arc::clone(packed),
        };
        drop(run);
        stored.restore(f)
    }
    pub fn has(&self, t: i64) -> bool {
        self.shelf
            .lock()
            .is_ok_and(|run| Self::find(&run, t).is_some())
    }
    pub fn active(&self) -> bool {
        self.shelf.lock().is_ok_and(|run| !run.is_empty())
    }
    pub fn near_end(&self, at: i64, margin: i64) -> bool {
        self.shelf.lock().is_ok_and(|run| {
            run.last()
                .is_some_and(|last| at < last.end && last.end - at <= margin)
        })
    }
}

fn allowance() -> usize {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() {
        return 0;
    }
    let mib = std::env::var("FRAMEWEFT_SEEK_MIB")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(288);
    (mib.min(288) << 20).min(status.ullAvailPhys as usize / 16)
}

impl Stream {
    pub(crate) fn clear_scrub(&mut self) {
        self.window = None;
    }
    pub(crate) fn prime(&mut self, a: &Asset, t: i64, rate: Rate, signature: (u64, SystemTime)) {
        if self.gpu()
            || !self.h264
            || a.preview
            || !(1.0..=60.).contains(&a.rate)
            || a.seconds < 0.5
            || !matches!(a.w.max(a.h), 960..=2048)
        {
            return;
        }
        let at = self.presentation(t, rate);
        let hz = self.time.d as f64 / self.time.n as f64;
        let tail = self.start.saturating_add((a.seconds * hz) as i64);
        let span = |length: i64| {
            let start = (at - length / 2).min(tail - length).max(self.start);
            start..start.saturating_add(length)
        };
        if let Some(w) = &mut self.window {
            if !w.requested.contains(&at) {
                w.requested = span(w.requested.end - w.requested.start);
                let _ = w.requests.send(w.requested.clone());
            }
            return;
        }
        let Some(pic) = self.pictures.back() else {
            return;
        };
        let cap = allowance();
        if cap < 64 << 20
            || pic.size == 0
            || pic.size > 4 << 20
            || unsafe { field::<i32>(pic.raw, 116) } != 0
        {
            return;
        }
        let frames = (cap / pic.size).min(180);
        let length = ((frames as f64 / a.rate).min(5.) * hz) as i64;
        let requested = span(length);
        let shelf = Arc::new(Mutex::new(Vec::new()));
        let target = Arc::clone(&shelf);
        let (requests, rx) = mpsc::channel();
        let asset = a.clone();
        let whole = tail - self.start <= length;
        if std::thread::Builder::new()
            .name("frameweft-seek".into())
            .spawn(move || read(rx, target, asset, signature, cap, whole))
            .is_ok()
        {
            let _ = requests.send(requested.clone());
            self.window = Some(Window {
                shelf,
                whole,
                requested,
                requests,
            });
        }
    }
}

// Keep the previous run when the user crosses a boundary and immediately
// comes back. Let repeated far seeks settle before spending CPU on them.
fn read(
    rx: mpsc::Receiver<Range<i64>>,
    shelf: Arc<Shelf>,
    asset: Asset,
    signature: (u64, SystemTime),
    cap: usize,
    whole: bool,
) {
    let Ok(mut wanted) = rx.recv() else { return };
    loop {
        if !whole {
            match rx.recv_timeout(Duration::from_millis(145)) {
                Ok(next) => {
                    wanted = next;
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        let mut next = None;
        let _ = fill(&shelf, &asset, signature, &wanted, cap, || {
            match rx.try_recv() {
                Ok(job) => {
                    next = Some(job);
                    true
                }
                Err(e) => e == mpsc::TryRecvError::Disconnected,
            }
        });
        if whole {
            break;
        }
        let Some(new) = next.or_else(|| rx.recv().ok()) else {
            break;
        };
        wanted = new;
    }
}

fn fill(
    shelf: &Shelf,
    a: &Asset,
    signature: (u64, SystemTime),
    span: &Range<i64>,
    cap: usize,
    mut cancelled: impl FnMut() -> bool,
) -> Result<()> {
    let mut src = Stream::open(a, false, 0, false)?;
    if crate::media::signature(a) != Some(signature) || !src.h264 {
        return Ok(());
    }
    if span.start > src.start {
        src.seek(span.start)?;
    }
    let mut bytes = 0;
    let mut count = 0;
    let mut last: Option<Picture> = None;
    while !cancelled() {
        let next = src.next()?;
        if let Some(prev) = last.take() {
            let bound = next.as_ref().map_or(prev.pts.saturating_add(1), |p| p.pts);
            if bound <= prev.pts || prev.pts >= span.end {
                break;
            }
            if bound > span.start {
                bytes += prev.size;
                if bytes > cap || count >= 180 {
                    break;
                }
                let picture = if let Some(packed) = shuttle::Packed::for_window(&prev, bound) {
                    Stored::Packed(Arc::new(packed))
                } else if let Some(native) = shuttle::Pending::copy(&prev) {
                    Stored::Native(native)
                } else {
                    break;
                };
                let mut run = shelf.lock().unwrap();
                let old = (count == 0).then(|| std::mem::take(&mut *run));
                run.push(Entry {
                    start: prev.pts.max(span.start),
                    end: bound.min(span.end),
                    picture,
                });
                drop(run);
                drop(old);
                count += 1;
            }
        }
        if next.is_none() {
            break;
        }
        last = next;
    }
    Ok(())
}
