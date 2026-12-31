//! Private to the desktop. A session only ever writes or clears its own
//! empty-at-start slot. Orphaned files stay in place (including relative media).
use anyhow::{Context, Result, bail, ensure};
use frameweft::{model::Project, proxy::home};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File, TryLockError},
    io::{BufReader, Seek},
    path::PathBuf,
    sync::OnceLock,
    time::UNIX_EPOCH,
};

struct Slot {
    number: u32,
    path: PathBuf,
    lock: File,
}
static CURRENT: OnceLock<Slot> = OnceLock::new();

fn path(number: u32) -> PathBuf {
    home().join(if number == 0 {
        "recovery.autosave".to_owned()
    } else {
        format!("recovery-{number}.autosave")
    })
}
fn lock(number: u32) -> Result<Option<Slot>> {
    let f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(home().join(format!("session-{number}.lock")))?;
    match f.try_lock() {
        Ok(()) => Ok(Some(Slot {
            number,
            path: path(number),
            lock: f,
        })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}
pub fn start() -> Result<()> {
    for n in 0..u32::MAX {
        if path(n).try_exists()? {
            continue;
        }
        if let Some(slot) = lock(n)? {
            // Another process may just have released its lock after a crash.
            if !slot.path.try_exists()? {
                ensure!(CURRENT.set(slot).is_ok(), "恢复会话已启动");
                return Ok(());
            }
        }
    }
    bail!("无法锁定本次会话的恢复文件")
}
#[derive(Serialize, Deserialize)]
pub struct Origin {
    name: String,
    time: u64,
}

impl Origin {
    pub fn from_disk(disk: &frameweft::review::DiskMark) -> Option<Self> {
        Some(Self {
            name: disk.path().file_name()?.to_string_lossy().into_owned(),
            time: disk
                .modified()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_millis() as u64,
        })
    }
}

// Keep the autosave a normal project. The existing private slot file can
// carry a display label, never a path for the recovery code to resolve.
pub fn save(project: &Project, origin: Option<Origin>) -> Result<()> {
    let slot = CURRENT.get().expect("recovery slot");
    project.save(&slot.path)?;
    let mut label = &slot.lock;
    if label.set_len(0).is_ok()
        && let Some(origin) = origin
        && label.rewind().is_ok()
    {
        let _ = serde_json::to_writer(label, &(&project.revision, origin));
    }
    Ok(())
}

pub fn clear() {
    let slot = CURRENT.get().expect("recovery slot");
    let _ = fs::remove_file(&slot.path);
    let _ = slot.lock.set_len(0);
}

#[derive(Deserialize)]
struct Summary {
    #[serde(default)]
    revision: String,
    name: String,
    width: u32,
    height: u32,
}

// No filenames come from the view. Recheck identity and take the same
// exclusive lock as the writer for every open or explicit removal.
fn snapshot(n: u32) -> Result<(Slot, String, u64)> {
    ensure!(
        CURRENT.get().is_some_and(|x| x.number != n),
        "正在编辑此工程"
    );
    let slot = lock(n)?.context("副本正在另一个窗口使用")?;
    let metadata = fs::symlink_metadata(&slot.path)?;
    ensure!(metadata.file_type().is_file(), "恢复副本不可用");
    let age = metadata.modified()?.duration_since(UNIX_EPOCH)?;
    let id = format!("{n}-{}-{}", age.as_nanos(), metadata.len());
    Ok((slot, id, age.as_millis() as u64))
}

pub fn list() -> Result<Vec<Value>> {
    let mut entries = Vec::new();
    for file in fs::read_dir(home())?.flatten() {
        let name = file.file_name();
        let name = name.to_string_lossy();
        let n = if name == "recovery.autosave" {
            0
        } else if let Some(n) = name
            .strip_prefix("recovery-")
            .and_then(|s| s.strip_suffix(".autosave"))
            .and_then(|s| s.parse().ok())
        {
            n
        } else {
            continue;
        };
        if path(n) != file.path() {
            continue;
        }
        let Ok((slot, id, time)) = snapshot(n) else {
            continue;
        };
        // Skip unknown JSON values without constructing masks or resolving
        // media. Only a user-selected file is loaded as a real project.
        let info = File::open(&slot.path)
            .ok()
            .and_then(|f| serde_json::from_reader::<_, Summary>(BufReader::new(f)).ok());
        entries.push(match info {
            Some(s) => {
                let mut item = json!({"id":id,"time":time,"name":s.name,"size":[s.width,s.height]});
                if let Ok((revision, origin)) =
                    serde_json::from_reader::<_, (String, Origin)>(BufReader::new(&slot.lock))
                    && revision == s.revision
                {
                    item["originalName"] = json!(origin.name);
                    item["originalTime"] = json!(origin.time);
                }
                item
            }
            None => json!({"id":id,"time":time,"name":"无法读取工程名称"}),
        });
    }
    entries.sort_by_key(|e| std::cmp::Reverse(e["time"].as_u64()));
    Ok(entries)
}
fn selected(id: &str) -> Result<Slot> {
    let n: u32 = id.split_once('-').context("请选择恢复副本")?.0.parse()?;
    ensure!(path(n).is_file(), "副本已变化，请刷新列表");
    let (slot, actual, _) = snapshot(n)?;
    ensure!(id == actual, "副本已变化，请刷新列表");
    Ok(slot)
}
pub fn open(id: &str) -> Result<Project> {
    let slot = selected(id)?;
    Project::load(&slot.path)
}
pub fn remove(id: &str) -> Result<()> {
    let slot = selected(id)?;
    fs::remove_file(&slot.path)?;
    let _ = slot.lock.set_len(0);
    Ok(())
}
