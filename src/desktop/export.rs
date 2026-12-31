//! The webview can reopen only the last successful movie, never a supplied path.
use anyhow::{Context, Result, bail, ensure};
use frameweft::model::{ext, uid};
use std::{
    fs::File,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    process::Command,
};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_SHARE_READ, GetFileInformationByHandle,
        },
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{HSTRING, PCWSTR, w},
};

#[derive(PartialEq)]
struct Stamp {
    volume: u32,
    file: [u32; 2],
    written: [u32; 2],
    size: [u32; 2],
}

fn stamp(file: &File) -> Result<Stamp> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The borrowed file stays open throughout the query.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info)? };
    Ok(Stamp {
        volume: info.dwVolumeSerialNumber,
        file: [info.nFileIndexHigh, info.nFileIndexLow],
        written: [
            info.ftLastWriteTime.dwHighDateTime,
            info.ftLastWriteTime.dwLowDateTime,
        ],
        size: [info.nFileSizeHigh, info.nFileSizeLow],
    })
}

pub(super) struct Movie {
    pub token: String,
    path: PathBuf,
    stamp: Stamp,
}

impl Movie {
    pub fn record(path: &Path) -> Option<Self> {
        if ext(path) != "mp4" || !path.is_absolute() {
            return None;
        }
        Some(Self {
            token: uid(),
            path: path.to_owned(),
            stamp: stamp(&File::open(path).ok()?).ok()?,
        })
    }

    pub fn show(&self, action: &str) -> Result<()> {
        // Allow renaming or deleting after export. Pin the file only while
        // checking its identity and passing it to the Windows shell.
        let file = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&self.path)
            .context("找不到刚导出的成片或文件正在被改写")?;
        ensure!(stamp(&file)? == self.stamp, "成片已被替换或修改");
        match action {
            "reveal" => {
                Command::new("explorer.exe")
                    .arg("/select,")
                    .arg(&self.path)
                    .spawn()
                    .context("无法打开成片所在位置")?;
            }
            "play" => {
                let path = HSTRING::from(self.path.as_os_str());
                let result = unsafe {
                    ShellExecuteW(
                        None,
                        w!("open"),
                        &path,
                        PCWSTR::null(),
                        PCWSTR::null(),
                        SW_SHOWNORMAL,
                    )
                };
                ensure!(result.0 as isize > 32, "无法打开成片，请检查默认视频播放器");
            }
            _ => bail!("请选择播放或显示位置"),
        }
        Ok(())
    }
}
