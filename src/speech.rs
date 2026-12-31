//! Local speech and translation. Each child has its own workspace and can be
//! cancelled. No user text is placed on the command line or in a network call.
use crate::{encode::*, localize::*, media::*, model::*};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use windows::{
    Media::SpeechSynthesis::SpeechSynthesizer, Storage::Streams::DataReader,
    Win32::System::WinRT::*, core::HSTRING,
};

pub fn runtime() -> PathBuf {
    let dir = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join("bin");
    if dir.exists() {
        dir
    } else {
        root().join("bin")
    }
}
fn whisper() -> PathBuf {
    runtime().join("whisper/whisper-cli.exe")
}
fn turbo_model() -> PathBuf {
    std::env::var_os("FRAMEWEFT_TURBO_MODEL")
        .map(PathBuf::from)
        .unwrap_or_else(|| runtime().join("whisper/ggml-large-v3-turbo-q5_0.bin"))
}
pub fn mask_engines() -> serde_json::Value {
    serde_json::json!({"adaptive":true,"vos":crate::vos::available(),"segment":mask_worker().is_file()&&runtime().join("segment/efficientsam_ti.onnx").is_file()&&runtime().join("segment/onnxruntime.dll").is_file()})
}
pub fn capabilities() -> serde_json::Value {
    let mask = mask_engines();
    serde_json::json!({
        "nativeDecoder":crate::av::available(),
        "d3d11Affine":crate::gpu::available(),
        "adaptive":true,"vos":mask["vos"],
        "lama":crate::inpaint::available(),
        "segment":mask["segment"],
        "base":runtime().join("whisper/base.bin").is_file()&&whisper().is_file(),
        "turbo":whisper().is_file()&&turbo_model().is_file(),
        "local":runtime().join("translator/llama-completion.exe").is_file()&&runtime().join("translator/translate.gguf").is_file(),
        "voices":voices().unwrap_or_default()
    })
}
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Result<Self> {
        let path = std::env::temp_dir().join(format!("Frameweft-{}", uid()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        for name in [
            "frame.rgba",
            "source.wav",
            "words.srt",
            "input.txt",
            "stdout",
            "stderr",
            "model.bin",
            "model.gguf",
        ] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}
/// Use ASCII relative file names with third-party CLIs that use narrow Windows argv.
fn model_file(dir: &Path, path: &Path, alias: &str) -> Result<PathBuf> {
    ensure!(path.is_file(), "找不到本机模型 {}", path.display());
    if path.as_os_str().is_ascii() {
        return Ok(path.into());
    }
    let dst = dir.join(alias);
    if !dst.exists() && fs::hard_link(path, &dst).is_err() {
        fs::copy(path, &dst)?;
    }
    Ok(alias.into())
}
fn run(cmd: &mut Command, dir: &Path, stop: &AtomicBool) -> Result<String> {
    ensure!(!stop.load(Ordering::Relaxed), "已取消");
    let out = dir.join("stdout");
    let log = dir.join("stderr");
    let mut child = cmd
        .current_dir(dir)
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stdout(fs::File::create(&out)?)
        .stderr(fs::File::create(&log)?)
        .spawn()
        .context("本机组件启动失败")?;
    loop {
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("已取消")
        }
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                let msg = fs::read(&log).unwrap_or_default();
                bail!(
                    "本机组件退出 {status} · {}",
                    err(&msg[msg.len().saturating_sub(600)..])
                )
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(70))
    }
    Ok(String::from_utf8_lossy(&fs::read(out)?).trim().to_string())
}
fn mask_worker() -> PathBuf {
    let packaged = runtime().join("segment/fw-mask.exe");
    if packaged.is_file() {
        packaged
    } else {
        root().join("fw-mask.exe")
    }
}
pub fn segment(
    p: &Project,
    id: &str,
    t: i64,
    points: &serde_json::Value,
    stop: &AtomicBool,
) -> Result<serde_json::Value> {
    let c = p.clip(id)?;
    ensure!(
        matches!(c.kind.as_str(), "video" | "image" | "cutout") && c.active(t),
        "请选择当前视频或图像"
    );
    ensure!(
        capabilities()["segment"] == true,
        "缺少本地分割组件，请检查 bin/segment 目录"
    );
    let prompts: Vec<[f32; 3]> = serde_json::from_value(points.clone())?;
    ensure!((1..=6).contains(&prompts.len()), "支持 1 至 6 个提示点");
    let a = p.asset(&c.asset)?;
    let (w, h) = fit(p, a);
    let k = (1024. / w.max(h) as f64).min(1.);
    let (w, h) = ((w as f64 * k).round() as u32, (h as f64 * k).round() as u32);
    ensure!(w >= 4 && h >= 4, "画幅太小");
    let frame = Media::default().get("segment", a, c.local(t), p.rate(), w, h)?;
    let scratch = Scratch::new()?;
    fs::write(scratch.0.join("frame.rgba"), frame.as_raw())?;
    let data = run(
        Command::new(mask_worker())
            .arg(w.to_string())
            .arg(h.to_string())
            .arg(serde_json::to_string(&prompts)?),
        &scratch.0,
        stop,
    )?;
    let mut result: serde_json::Value = serde_json::from_str(&data)?;
    if prompts.len() == 1
        && prompts[0][2] == 1.
        && let Some(items) = result.as_array_mut()
    {
        crate::edges::rank(&frame, items)
    }
    ensure!(
        result.as_array().is_some_and(|a| !a.is_empty()),
        "没有找到合适的轮廓，请换点或框选主体"
    );
    Ok(result)
}
pub fn transcribe(
    p: &mut Project,
    lang: &str,
    turbo: bool,
    english: bool,
    replace: bool,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f64, &str),
) -> Result<usize> {
    ready(p)?;
    ensure!(
        !turbo || !english,
        "Turbo 只用于语音转写，语音译英请选择 Base"
    );
    ensure!(
        lang.chars().all(|c| c.is_ascii_lowercase()) && !lang.is_empty() && lang.len() <= 6,
        "请输入语言代码，例如 zh、en、ja 或 auto"
    );
    let temp = Scratch::new()?;
    let dir = temp.0.as_path();
    let path = if turbo {
        turbo_model()
    } else {
        runtime().join("whisper/base.bin")
    };
    let model = model_file(dir, &path, "model.bin")?;
    let n = p.duration();
    progress(0.08, "提取时间线混音");
    ensure!(dense(p), "时间线没有可听的音轨");
    mix_to_file(p, &dir.join("source.wav"), true, cancel, |x| {
        progress(0.08 + 0.2 * x, "混合时间线音轨")
    })?;
    progress(0.3, "正在本机识别语音");
    let mut cmd = Command::new(whisper());
    cmd.arg("-m").arg(model).args([
        "-t",
        "6",
        "-ng",
        "-l",
        lang,
        "-osrt",
        "-of",
        "words",
        "-ml",
        if lang == "zh" || lang == "ja" {
            "20"
        } else {
            "45"
        },
        "-sow",
        "-f",
        "source.wav",
    ]);
    if english {
        cmd.arg("-tr");
    }
    run(&mut cmd, dir, cancel)?;
    progress(0.94, "创建字幕片段");
    if replace {
        p.clips.retain(|c| c.kind != "caption")
    }
    let old = p.clips.len();
    let _ = captions(p, &dir.join("words.srt")).context("没有识别到可用语音，请确认语言和音轨")?;
    for c in &mut p.clips[old..] {
        c.text = c.text.trim().into();
        c.len = c.len.min(n - c.start);
    }
    p.clips.retain(|c| c.len > 0);
    ensure!(p.clips.len() > old, "没有识别到语音");
    p.check()?;
    Ok(p.clips.len() - old)
}
pub fn offline(
    p: &Project,
    language: &str,
    stop: &AtomicBool,
    mut progress: impl FnMut(f64, &str),
) -> Result<Map> {
    let words: Map = p
        .clips
        .iter()
        .filter(|c| c.lettering() && c.decal().is_none() && !c.param.is_empty())
        .map(|c| (c.param.clone(), c.text.clone()))
        .collect();
    ensure!(!words.is_empty(), "请先为文字设置模板参数");
    ensure!(
        !language.trim().is_empty() && language.len() < 120,
        "需要目标语言"
    );
    let base = runtime().join("translator");
    let temp = Scratch::new()?;
    let dir = temp.0.as_path();
    let model = model_file(dir, &base.join("translate.gguf"), "model.gguf")?;
    let mut result = Map::new();
    let mut cache = Map::new();
    for (i, (key, value)) in words.iter().enumerate() {
        progress(
            i as f64 / words.len() as f64,
            &format!("本机翻译 · {} / {}", i + 1, words.len()),
        );
        if value.trim().is_empty() {
            result.insert(key.clone(), String::new());
            continue;
        }
        ensure!(value.chars().count() <= 550, "文字 {key} 过长，请拆为短句");
        if let Some(s) = cache.get(value) {
            result.insert(key.clone(), s.clone());
            continue;
        }
        let prompt = format!(
            "<|im_start|>system\nYou are a professional subtitle translator. Translate the source text into {}. Return only the translated text.<|im_end|>\n<|im_start|>user\n{}<|im_end|>\n<|im_start|>assistant\n",
            language.replace("<|", ""),
            value.replace("<|", "")
        );
        fs::write(dir.join("input.txt"), prompt)?;
        let mut cmd = Command::new(base.join("llama-completion.exe"));
        cmd.arg("-m").arg(&model).args([
            "-f",
            "input.txt",
            "--offline",
            "--no-display-prompt",
            "--temp",
            "0",
            "-n",
            "256",
            "-c",
            "2048",
            "-t",
            "6",
            "--no-conversation",
            "--color",
            "off",
            "--no-warmup",
        ]);
        let output = run(&mut cmd, dir, stop)?;
        let translation = output
            .trim_end_matches("[end of text]")
            .trim()
            .trim_matches('"')
            .trim()
            .to_string();
        ensure!(!translation.is_empty(), "未生成译文 · {key}");
        cache.insert(value.clone(), translation.clone());
        result.insert(key.clone(), translation);
    }
    result.insert("name".into(), language.into());
    Ok(result)
}
struct Apartment(bool);
impl Apartment {
    fn enter() -> Self {
        Self(unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok())
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { RoUninitialize() }
        }
    }
}
pub fn voices() -> Result<Vec<String>> {
    let _g = Apartment::enter();
    let mut names = vec![];
    for voice in SpeechSynthesizer::AllVoices()? {
        names.push(format!("{} · {}", voice.DisplayName()?, voice.Language()?))
    }
    Ok(names)
}
pub fn system_line(text: &str, label: &str) -> Result<Vec<u8>> {
    let voice = voices()?
        .iter()
        .position(|v| v == label)
        .context("此系统没有选中的朗读音色，请重新选择")?;
    system_wave(text, voice as u32)
}
pub fn narrate(p: &mut Project, script: &str, voice: u32, t: i64, out: &Path) -> Result<String> {
    ensure!(
        !script.trim().is_empty() && script.len() <= 16000,
        "请输入简短的旁白"
    );
    ensure!(
        !out.exists() && ext(out) == "wav",
        "请为配音选择新的 WAV 文件名"
    );
    let data = system_wave(script, voice)?;
    p.protect(out)?;
    atomic(out, &data)?;
    let a = import(p, out, false)?;
    let track = if p.clips.iter().any(|c| c.track == 0 && c.end() > t) {
        p.tracks
    } else {
        0
    };
    p.place(&a, t, track)
}
fn system_wave(script: &str, voice: u32) -> Result<Vec<u8>> {
    let _g = Apartment::enter();
    let synth = SpeechSynthesizer::new()?;
    let voices = SpeechSynthesizer::AllVoices()?;
    synth.SetVoice(&voices.GetAt(voice)?)?;
    let stream = synth
        .SynthesizeTextToStreamAsync(&HSTRING::from(script))?
        .get()?;
    let len = u32::try_from(stream.Size()?)?;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    let n = reader.LoadAsync(len)?.get()?;
    let mut data = vec![0u8; n as usize];
    reader.ReadBytes(&mut data)?;
    ensure!(data.starts_with(b"RIFF"), "未生成有效 WAV 配音");
    Ok(data)
}
