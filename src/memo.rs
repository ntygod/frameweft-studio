//! Disposable local derivatives. Identity is the content of the encoded
//! source, its interpretation and the algorithm version, never a project
//! revision, a path in a manifest, or a provider identity. User decisions
//! remain in the document. Files are opaque and sealed to this Windows user.
use crate::{model::*, review};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::SystemTime,
};

const LIMIT: u64 = 256 << 20;
const ENTRY: u64 = 32 << 20;
static HIT: AtomicU64 = AtomicU64::new(0);
type Change = (i64, u32, u64);
pub(crate) type Identity = (PathBuf, u64, SystemTime, SystemTime, Option<Change>);
// A first frame, filmstrip, waveform and export can ask for the same cold
// source concurrently. Coalesce reads without serializing unrelated media.
static HASHING: [Mutex<()>; 32] = [const { Mutex::new(()) }; 32];
type List = HashMap<Identity, String>;
static SUMS: LazyLock<Mutex<List>> = LazyLock::new(Default::default);
static BUSY: Mutex<()> = Mutex::new(());
pub(crate) fn identity(path: &Path) -> Result<Identity> {
    identify(path, &fs::File::open(path)?)
}
fn identify(path: &Path, file: &fs::File) -> Result<Identity> {
    let m = file.metadata()?;
    Ok((
        path.into(),
        m.len(),
        m.modified()?,
        m.created().unwrap_or(SystemTime::UNIX_EPOCH),
        change(file),
    ))
}
struct Interrupt<'a, F>(fs::File, &'a mut F);
impl<F: FnMut() -> Result<()>> Read for Interrupt<'_, F> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        (self.1)().map_err(io::Error::other)?;
        self.0.read(b)
    }
}
pub(crate) fn file(path: &Path, mut check: impl FnMut() -> Result<()>) -> Result<String> {
    check()?;
    let source = fs::File::open(path)?;
    let k = identify(path, &source)?;
    if let Some(sum) = SUMS.lock().unwrap().get(&k) {
        return Ok(sum.clone());
    }
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    k.hash(&mut h);
    let _guard = HASHING[h.finish() as usize % HASHING.len()].lock().unwrap();
    check()?;
    if let Some(sum) = SUMS.lock().unwrap().get(&k) {
        return Ok(sum.clone());
    }
    let slot = change_stamp(&k);
    if let Some(s) = slot
        .as_ref()
        .and_then(|tag| get(tag))
        .filter(|b| b.len() == 64)
        .and_then(|b| String::from_utf8(b).ok())
    {
        remember(k, &s);
        return Ok(s);
    }
    let sum = review::sha(Interrupt(source, &mut check), &AtomicBool::new(false))?;
    ensure!(identity(path)? == k, "分析时源片已变更");
    if let Some(tag) = slot {
        put(&tag, sum.as_bytes())
    }
    remember(k, &sum);
    Ok(sum)
}
pub(crate) fn known(path: &Path) -> Option<String> {
    let k = identity(path).ok()?;
    if let Some(s) = SUMS.lock().unwrap().get(&k) {
        return Some(s.clone());
    }
    let tag = change_stamp(&k)?;
    let s = String::from_utf8(get(&tag)?)
        .ok()
        .filter(|s| s.len() == 64)?;
    remember(k, &s);
    Some(s)
}
pub(crate) fn remap(path: &Path, sum: &str) -> Result<()> {
    let k = identity(path)?;
    if let Some(tag) = change_stamp(&k) {
        put(&tag, sum.as_bytes())
    }
    remember(k, sum);
    Ok(())
}
pub(crate) fn remember(k: Identity, s: &str) {
    let mut sums = SUMS.lock().unwrap();
    if sums.len() >= 8192 {
        sums.clear()
    }
    sums.insert(k, s.into());
}
// A last-write timestamp alone can survive a copy-over. Only persist a
// shortcut when the filesystem also supplies an object ID and change time.
fn change_stamp(k: &Identity) -> Option<String> {
    let (modified, volume, index) = k.4?;
    // Keep the existing on-disk identity for previously inspected files.
    let old = (&k.0, k.1, k.2, k.3);
    Some(key(&format!("media-1|{old:?}|{modified}|{volume}|{index}")))
}
fn change(source: &fs::File) -> Option<Change> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::*};
    let handle = HANDLE(source.as_raw_handle());
    let mut meta = FILE_BASIC_INFO::default();
    let mut id = BY_HANDLE_FILE_INFORMATION::default();
    unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileBasicInfo,
            std::ptr::addr_of_mut!(meta).cast(),
            std::mem::size_of_val(&meta) as u32,
        )
        .ok()?;
        GetFileInformationByHandle(handle, &mut id).ok()?;
    }
    let index = ((id.nFileIndexHigh as u64) << 32) | id.nFileIndexLow as u64;
    (meta.ChangeTime > 0 && index != 0).then_some((meta.ChangeTime, id.dwVolumeSerialNumber, index))
}
pub(crate) fn key(s: &str) -> String {
    review::sha(s.as_bytes(), &AtomicBool::new(false)).unwrap_or_default()
}
pub(crate) fn visual(p: &Project, c: &Clip, check: impl FnMut() -> Result<()>) -> Result<String> {
    let a = p.asset(&c.asset)?;
    let sum = file(&a.path, check)?;
    ensure!(
        !a.preview && (a.digest.is_empty() || a.digest == sum),
        "请先重新定位原片 {}",
        a.name
    );
    Ok(key(&format!(
        "ink-4|{sum}|{}|{}x{}|{:?}",
        p.rate(),
        a.w,
        a.h,
        a.display_rotation
    )))
}
fn home() -> PathBuf {
    crate::proxy::home().join("analysis-v2")
}
fn path(k: &str) -> Option<PathBuf> {
    (k.len() == 64 && k.bytes().all(|c| c.is_ascii_hexdigit()))
        .then(|| home().join(format!("{k}.bin")))
}
fn entries() -> Vec<(SystemTime, u64, PathBuf)> {
    fs::read_dir(home())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let p = path(name.strip_suffix(".bin")?)?;
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), p))
        })
        .collect()
}
pub fn status(clear: bool) -> Value {
    let _guard = BUSY.lock().unwrap();
    let mut entries = entries();
    if clear {
        entries.retain(|(_, _, p)| fs::remove_file(p).is_err());
        HIT.store(0, Ordering::Relaxed);
        SUMS.lock().unwrap().clear();
        crate::reading::clear_cache();
        crate::reuse::clear_cache();
    }
    json!({"limit":LIMIT,"bytes":entries.iter().map(|v|v.1).sum::<u64>(),"files":entries.len(),"hits":HIT.load(Ordering::Relaxed)})
}
pub(crate) fn forget(k: &str) {
    if let Some(entry) = path(k) {
        let _guard = BUSY.lock().unwrap();
        let _ = fs::remove_file(entry);
    }
}
pub(crate) fn contains(k: &str) -> bool {
    path(k).is_some_and(|file| file.is_file())
}
pub(crate) fn get(k: &str) -> Option<Vec<u8>> {
    let p = path(k)?;
    if p.metadata().ok()?.len() > ENTRY {
        return None;
    }
    let bytes = crate::assistant::crypt(&fs::read(&p).ok()?, k, false).ok()?;
    HIT.fetch_add(1, Ordering::Relaxed);
    Some(bytes)
}
static WRITTEN: AtomicU64 = AtomicU64::new(LIMIT);
pub(crate) fn put(k: &str, b: &[u8]) {
    let Some(p) = path(k) else { return };
    if b.len() as u64 > ENTRY {
        return;
    }
    let Ok(bytes) = crate::assistant::crypt(b, k, true) else {
        return;
    };
    if bytes.len() as u64 > ENTRY {
        return;
    }
    let _guard = BUSY.lock().unwrap();
    if fs::create_dir_all(home()).is_err() || atomic(&p, &bytes).is_err() {
        return;
    }
    // Keep headroom so that small waveform tiles need no directory walk.
    if WRITTEN.fetch_add(bytes.len() as u64, Ordering::Relaxed) + (bytes.len() as u64) < LIMIT {
        return;
    }
    let mut q = entries();
    let mut n = q.iter().map(|v| v.1).sum::<u64>();
    q.sort_unstable();
    for (_, size, path) in q {
        if n <= LIMIT - ENTRY {
            break;
        }
        if fs::remove_file(path).is_ok() {
            n -= size
        }
    }
    WRITTEN.store(n, Ordering::Relaxed);
}
pub(crate) fn wave(a: &Asset, block: i64) -> Option<String> {
    // Never block the first audible preview on hashing multi-GB footage.
    let k = identity(&a.path).ok()?;
    let sum = SUMS.lock().unwrap().get(&k).cloned();
    let sum = if let Some(v) = sum {
        v
    } else if k.1 <= 16 << 20 {
        file(&a.path, || Ok(())).ok()?
    } else {
        static WORK: AtomicBool = AtomicBool::new(false);
        if !WORK.swap(true, Ordering::AcqRel) {
            std::thread::spawn(move || {
                let _ = file(&k.0, || Ok(()));
                WORK.store(false, Ordering::Release);
            });
        }
        return None;
    };
    Some(key(&format!(
        "peak-48k-48-384000-v1|{sum}|{block}|{:?}",
        a.audio_offset
    )))
}
