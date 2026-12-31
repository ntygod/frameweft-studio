use anyhow::{Context, Result, bail, ensure};
use frameweft::{
    api::*, encode::*, localize::*, media::*, model::*, queue::queue, speech::*, vision::*,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

fn private_line() -> Result<String> {
    use std::io::IsTerminal;
    let mut line = String::new();
    if std::io::stdin().is_terminal() {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetStdHandle(k: u32) -> isize;
            fn GetConsoleMode(h: isize, mode: *mut u32) -> i32;
            fn SetConsoleMode(h: isize, mode: u32) -> i32;
        }
        unsafe {
            let h = GetStdHandle((-10i32) as u32);
            let mut mode = 0;
            ensure!(
                GetConsoleMode(h, &mut mode) != 0 && SetConsoleMode(h, (mode | 2) & !4) != 0,
                "无法关闭按键回显，请使用标准输入管道"
            );
            let mut check = 0;
            let res = (|| -> Result<()> {
                ensure!(
                    GetConsoleMode(h, &mut check) != 0 && check & 4 == 0,
                    "终端无法隐藏输入"
                );
                println!("API Key · 不回显 READY_HIDDEN");
                std::io::stdout().flush()?;
                std::io::stdin().read_line(&mut line)?;
                Ok(())
            })();
            SetConsoleMode(h, mode);
            res?;
        }
    } else {
        std::io::stdin().read_line(&mut line)?;
    }
    ensure!(!line.trim().is_empty(), "未输入 API Key");
    Ok(line)
}

// A first interrupt lets the current batch close the muxer and save its
// partial report. Leave the default handler available for a second one.
fn batch_cancel() -> &'static AtomicBool {
    static STOP: AtomicBool = AtomicBool::new(false);
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(handler: extern "system" fn(u32) -> i32, add: i32) -> i32;
    }
    extern "system" fn interrupt(event: u32) -> i32 {
        i32::from(event <= 1 && !STOP.swap(true, std::sync::atomic::Ordering::Relaxed))
    }
    // The handler only accesses a process-lifetime atomic. A detached
    // caller may not have a console on which to install it.
    unsafe { SetConsoleCtrlHandler(interrupt, 1) };
    &STOP
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        let args = std::env::args().skip(1).collect::<Vec<_>>();
        if let Err(e) = frameweft::mcp::serve(&args) {
            eprintln!("Frameweft MCP: {e}");
            std::process::exit(1)
        }
        return;
    }
    if let Err(e) = run() {
        println!("{}", json!({"error":format!("{e:#}")}));
        std::process::exit(1)
    }
}
fn run() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let arg = |i: usize| {
        args.get(i)
            .map(|s| s.as_str())
            .context("缺少参数，请运行 fw help")
    };
    let op = args.first().map(String::as_str).unwrap_or("help");
    if matches!(op, "--version" | "-V" | "version") {
        println!("Frameweft {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if matches!(op, "help" | "-h" | "--help") {
        println!(
            "Frameweft {} · video editor and MCP
fw locate FILE.fw TEXT [--frame N] [--offset N]
fw candidates FILE.fw REQUEST.json|- [--sheet NEW.jpg | --sequence NEW.mp4] [--reply RECORDED.json]
fw workflow-schema [--range]
fw workflow BASE.fw PLAN.json|- [NEW.fwp] [--repair] [--for-review] [--all-frames]
fw workflow-check BASE.fw PLAN.json|- PROPOSAL.fwp [all|g1,g2] [--all-frames]
  --all-frames checks a workflow/2 scope of up to 512 frames. Review risks still apply.
fw propose BASE.fw REQUEST.json|- NEW.fwp
fw diff BASE.fw CANDIDATE.fw NEW.fwp [INTENT]
fw merge BASE.fw PROPOSAL.fwp CURRENT.fw [safe|g1,g2 NEW.fw]
fw review BASE.fw PROPOSAL.fwp
fw review-frame BASE.fw PROPOSAL.fwp all|g1,g2 FRAME NEW.png
fw adopt BASE.fw PROPOSAL.fwp all|g1,g2 NEW.fw
fw mcp BASE.fw [--range FIRST END | --task TASK.json --proposal FILE.fwp] [--outbox EXISTING_FOLDER]
Review commands never overwrite an existing file.
fw new OUT.fw WIDTH HEIGHT FPS [MEDIA ...]  (24, 24000/1001, 30000/1001, 60000/1001 ...)
fw probe MEDIA
fw object-pair FILE.fw FIRST_ID SECOND_ID
fw objects FILE.fw [--offset N | ID appearance|object|field [OFFSET]] [--frame N]
fw engines
fw proxy FILE.fw [ASSET_ID|all]
fw proxy-frame FILE.fw FRAME OUT.png
fw reuse-language FILE.fw LOCALE REVIEWED.fw OUT.fw
fw dialogue FILE.fw [LOCALE] [QUERY]
fw dub-status FILE.fw [LOCALE|source]
fw dub-audio FILE.fw LOCALE|source mix|solo|bed|original OUT.wav
fw dub-plan FILE.fw CONFIG.json
fw dub FILE.fw CONFIG.json OUT.fw [--key-stdin] [--batch FOLDER]
  CONFIG: {{\"base\":\"https://host/v1\",\"model\":\"tts\",\"request\":{{\"jobs\":[{{\"locale\":\"en-US\",\"kind\":\"api\",\"voice\":\"alloy\"}}]}}}}
  kind=system uses a voice label from engines. kind=file uses ids:[cue], asset:audioID or file:path. Optional voices maps roles to voices.
  start and end select a range. force regenerates, replace changes voice, adjust applies local tuning.
fw translation-plan|speech-plan FILE.fw CONFIG.json
fw translate-api|transcribe-api FILE.fw CONFIG.json NEW.fw --key-stdin
CONFIG = {{base,model,protocol?,request:{{locale,ids?,retry?}} or {{start,end,clip?,language?,prompt?,words?}}}}. Never store a key in the config.
fw transcribe FILE.fw LANGUAGE OUT.fw [--turbo] [--english] [--replace]
fw voice FILE.fw SCRIPT.txt VOICE_INDEX FRAME AUDIO.wav OUT.fw
fw translate FILE.fw LANGUAGE OUT.fw
fw queue JOBS.json FOLDER
fw audit FILE.fw EDIT.fw FRAME [X Y W H]
fw audit FILE.fw EDIT.fw --range START END [X Y W H]   All RGB frames before encoding
fw audit FILE.fw EDIT.fw --range START END --follow LAYER WINDOWS.json|-
fw scenes FILE.fw FIRST END [contact.jpg] [OFFSET] [LIMIT]
fw inspect FILE.fw
fw from-video MEDIA NEW.fw [--library MEDIA ...]  Keep the source grid. Optional assets stay off the timeline.
fw collect FILE.fw [NEW_DIR] [--library] [--render]   Omit NEW_DIR for a read-only inventory
fw verify-collection DIR               Check media, fonts and sampled frames
fw pick FILE.fw FRAME X Y [CLIP_ID]  (canvas pixels, read only)
fw text-span FILE.fw CLIP FRAME X Y W H  (normalized source rect, no OCR)
fw text-span FILE.fw CLIP FRAME --quad JSON  (source quad returned by pick)
fw read-line FILE.fw CLIP FRAME --quad JSON   Local Windows OCR suggestions for a source line
fw scan FILE.fw CLIP FRAME
fw discover FILE.fw CLIP FIRST END STEP
fw motif FILE.fw CLIP FIRST END FRAME X Y W H [--references VIEWS.json|-]   (normalized source coordinates)
fw blueprint FILE.fw CLIP FIRST END [--geometry|--legacy-ocr]  (default uses a saved text index from read or read-fill)
fw read-plan FILE.fw CLIP FIRST END [sheet.jpg [PAGE]] [--detail] [--overview]
fw read FILE.fw CLIP FIRST END OUT.fw --send PAGES [--detail] [--overview] [--refresh]
fw read-fill FILE.fw CLIP FIRST END OUT.fw TRANSCRIPT.json
fw index FILE.fw CLIP FIRST END STEP OUT.fw
fw find FILE.fw CLIP QUERY [FRAME]
fw masks FILE.fw CLIP FRAME POINTS.json [--adaptive|--video] [--cpu]
fw segment FILE.fw CLIP FRAME POINTS.json OUT.fw [INDEX] [--adaptive|--video] [--cpu]
fw follow FILE.fw CUTOUT FRAME OUT.fw [--between|--adjacent|--nearby|--range FIRST END] [--adaptive|--video|--geometry] [--cpu]
fw anchor FILE.fw CUTOUT FRAME POINTS.json OUT.fw [INDEX] [--adaptive|--video] [--cpu]
fw motion FILE.fw CUTOUT_OR_PATCH
fw planar FILE.fw PATCH FRAME OUT.fw [--between]
fw animation FILE.fw ID FRAME         Show key positions, easing, path and source visibility.
fw typeset FILE.fw ID FRAME           Inspect shaped clusters, baselines, layout and canvas positions.
fw retouch FILE.fw ID FRAME [MARK]    Inspect editable paths, stroke sources and tracking gaps.
fw mesh FILE.fw PATCH FRAME
fw lettering FILE.fw PATCH FRAME OUT.fw [--between]
fw audit FILE.fw PATCH
fw continuity FILE.fw PATCH           Check source-space drift and transient changes
fw inspect-result FILE.fw PATCH [FIRST END]  Compare without layer, erased plate and final pixels. END excluded.
fw solve-plan FILE.fw EDIT.json|-    Show local subject or reveal limits without running the solve.
fw repair FILE.fw PATCH FRAME [OUT.png] [--original|--mask|--occlusion|--samples]
fw lift FILE.fw CUTOUT OPTIONS.json|- OUT.fw
fw lift-info FILE.fw CUTOUT_OR_SLOT
fw lift-view FILE.fw CUTOUT_OR_SLOT FRAME OUT.png [source|clean|evidence|shadow]
fw mask-at FILE.fw CUTOUT FRAME
fw sequence FILE.fw CUTOUT NEW_FOLDER [FIRST END]
fw unmix FILE.fw REQUEST.json|- [OUT.fw | --range]  Recover a fixed multi-colour graphic
fw layer FILE.fw CUTOUT_OR_RECOVERED_MARK FRAME OUT.png
fw shield FILE.fw REQUEST.json|- [OUT.fw]   Preserve a passing foreground on a patch
fw shield-scan FILE.fw PATCH START END      Inspect isolated edits and temporal peaks
fw check FILE.fw [CSV]
fw version-review FILE.fw LOCALE [--voice] [--filter all|issues|retry|speech|screen|voice|graphic] [--offset N] [--frame N]
fw compounds FILE.fw [ID FRAME [X Y]] Linked definitions, or inspect / hit-test an instance in canvas pixels.
fw timing FILE.fw ID [FRAME]          Source clock, active curve, speed and handles.
fw actions FILE.fw                     List common edits, argument names, units and bounds.
fw steps FILE.fw [--layout] ID [ID...]          Capture portable appearance. Use > file.fwsteps
fw steps BASE.fw --proposal EDIT.fwp [all|g1,g2]   Capture selected approved changes
fw resolve FILE.fw EDIT.json          Inspect reuse targets / protected cells before applying
fw cache [--clear]                    Per-user disposable analysis capacity, usage and release
fw recut NEW.fw PREVIOUS.fw REBIND.json|- [OUT.fw --accept PREVIEW_TOKEN]   Local two-project handoff.
fw recut EDITED.fw PREVIOUS.fw RECEIPT.json|- --after ACCEPTED.fw   Read-only. Rebind existing targets after hand edits.
fw span-review FILE.fw SET_TEXT_SPAN.json|- [NEW.fw]   Check one visit or interval before saving.
fw edit FILE.fw OPS.json|- OUT.fw      Returns affected objects, frames and version numbers.
fw track FILE.fw PATCH_OR_CUTOUT FRAME OUT.fw
fw surface-map FILE.fw ID REQUEST.json|-    Map points between material, source and canvas
fw surface-view FILE.fw ID FRAME OUT.png [result|source|layers|erase|mask|occlusion|shotOcclusion|estimates] [LONG_EDGE]
fw preview FILE.fw FRAME OUT.png [original]
fw frames FILE.fw REQUEST.json|- NEW_FOLDER   (ordered PNG list, renders each frame once)
fw color FILE.fw FRAME
fw mix-info FILE.fw [CLIP FRAME]           Inspect channel strips and source clocks
fw loudness FILE.fw [CLIP [TARGET_LUFS]]   Stereo LUFS-I / dBTP, whole mix by default
fw sync-audio FILE.fw CLIP RECORDING_ASSET [OUT.fw]
fw mix-audio FILE.fw OUT.wav             48 kHz stereo float master
fw lut FILE.fw ID LOOK.cube OUT.fw
fw grade-mask FILE.fw LAYER FRAME OUT.png
fw still16 FILE.fw FRAME OUT.png   (16-bit sRGB display transform)
fw framing FILE.fw VIDEO_ID FRAME
fw formats FILE.fw FOLDER 1080x1920 1080x1080 [--discover] [--render | --versions]   (resume by layout + version)
fw export FILE.fw OUT.mp4 [CRF] [--fast] [--range FIRST END]   END excluded (0 CRF for lossless HEVC 4:4:4 after 10-bit delivery transform)
fw batch FILE.fw CSV|JSON|- FOLDER [--fast] [--quality 18] [--editable] [--rows 2,4 | --retry REPORT.json]
         --rows starts a new subfolder, --retry checks completed files then retries only errors
fw subtitles FILE.fw OUT.srt|OUT.vtt [LOCALE]
fw template FILE.fw OUT.csv|OUT.json
Append --overwrite to replace an existing output. Frames start at 0.", env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    if op=="workflow-schema" {
        let limited=args.iter().any(|s|s=="--range");
        ensure!(args.len()==1+usize::from(limited),"请使用 fw workflow-schema [--range]");
        println!("{}",frameweft::review::workflow::task::schema(limited));
        return Ok(());
    }
    if matches!(op, "workflow" | "workflow-check") {
        let result = frameweft::review::workflow::run(&args)?;
        println!("{result}");
        if result["ok"] != true {
            std::process::exit(2)
        }
        return Ok(());
    }
    if matches!(
        op,
        "propose" | "diff" | "merge" | "review" | "review-frame" | "adopt"
    ) {
        println!("{}", frameweft::review::run(&args)?);
        return Ok(());
    }
    let dest = |i: usize| -> Result<PathBuf> {
        let path = canonical(Path::new(arg(i)?))?;
        ensure!(
            args.iter().any(|a| a == "--overwrite") || !path.exists(),
            "文件已存在，使用 --overwrite 明确替换"
        );
        Ok(path)
    };
    if op == "cache" {
        println!(
            "{}",
            frameweft::memo::status(args.iter().any(|s| s == "--clear"))
        );
        return Ok(());
    }
    if op == "engines" {
        println!("{}", capabilities());
        return Ok(());
    }
    let path = Path::new(arg(1)?);
    if matches!(op, "collect" | "verify-collection") {
        use frameweft::collect;
        let stop = &AtomicBool::new(false);
        let result = if op == "collect" {
            let p = Project::load(path)?;
            let mut opt = collect::Options::default();
            let mut out = None;
            for flag in &args[2..] {
                match flag.as_str() {
                    "--library" => opt.library = true,
                    "--render" => opt.render = true,
                    name if !name.starts_with("--") && out.is_none() => out = Some(Path::new(name)),
                    _ => bail!("请使用 fw collect FILE.fw [NEW_DIR] [--library] [--render]"),
                }
            }
            match out {
                Some(dir) => collect::collect(&p, dir, opt, stop, |_, _| {})?,
                None => collect::plan(&p, opt.library),
            }
        } else {
            ensure!(args.len() == 2, "请使用 fw verify-collection DIR");
            collect::verify(path, stop, |_, _| {})?
        };
        println!("{result}");
        if result["ok"] == false || result["unavailable"].as_u64().is_some_and(|n| n > 0) {
            std::process::exit(2);
        }
        return Ok(());
    }
    if op == "queue" {
        let results = queue(path, Path::new(arg(2)?), &AtomicBool::new(false), |_, _| {})?;
        println!("{results}");
        if results
            .as_array()
            .unwrap()
            .iter()
            .any(|row| !row["error"].is_null())
        {
            std::process::exit(2)
        }
        return Ok(());
    }
    if op == "probe" {
        println!("{}", json!(probe(path)?));
        return Ok(());
    }
    if op == "from-video" {
        let args = &args[..args.len() - usize::from(args.last().is_some_and(|a| a == "--overwrite"))];
        ensure!(
            args.len() == 3 || args.len() >= 5 && args[3] == "--library",
            "请使用 fw from-video MEDIA NEW.fw [--library MEDIA ...]"
        );
        let out = dest(2)?;
        let mut p = from_video(path, || Ok(()))?;
        let library = args.iter().skip(4)
            .map(|file| import(&mut p, Path::new(file), false))
            .collect::<Result<Vec<_>>>()?;
        p.save(&out)?;
        println!(
            "{}",
            json!({"project":out,"clip":p.clips[0].id,"width":p.width,"height":p.height,
            "frameRate":p.rate(),"frames":p.duration(),"base":p.revision,"library":library})
        );
        return Ok(());
    }
    if op == "new" {
        let mut p = Project::new(
            path.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .as_ref(),
            arg(2)?.parse()?,
            arg(3)?.parse()?,
            30,
        )
        .with_rate(arg(4)?.parse()?);
        p.check()?;
        for f in args.iter().skip(5).filter(|s| s.as_str() != "--overwrite") {
            import(&mut p, Path::new(f), true)?;
        }
        p.save(&dest(1)?)?;
        println!("{}", json!(p));
        return Ok(());
    }
    let mut p = Project::load(path)?;
    // The existing two-argument form inspects one repair layer.
    if op == "audit" && args.get(3).is_some() {
        let q = Project::load(Path::new(arg(2)?))?;
        let range = arg(3)? == "--range";
        if range && args.get(6).is_some_and(|s| s == "--follow") {
            ensure!(args.len() == 9, "请提供上稿图层和检查区域文件");
            let areas = frameweft::review::read_json(arg(8)?)?;
            let result = frameweft::audit::compare_follow(
                &p,
                &q,
                [arg(4)?.parse()?, arg(5)?.parse()?],
                arg(7)?,
                areas,
            )?;
            println!("{}", result);
            return Ok(());
        }
        let pos = if range { 6 } else { 4 };
        ensure!(args.len() == pos || args.len() == pos + 4, "请提供帧或 --range START END，可加区域 X Y W H");
        let area = if args.len() > pos {
            Some([
                arg(pos)?.parse()?,
                arg(pos + 1)?.parse()?,
                arg(pos + 2)?.parse()?,
                arg(pos + 3)?.parse()?,
            ])
        } else {
            None
        };
        let audit = if range {
            let interval = [arg(4)?.parse()?, arg(5)?.parse()?];
            frameweft::audit::compare_range(&p, &q, interval, area)?
        } else {
            frameweft::audit::compare(&p, &q, arg(3)?.parse()?, &mut Default::default(), area)?
        };
        println!("{}", audit);
        return Ok(());
    }
    if op == "scenes" {
        let start = arg(2)?.parse::<i64>()?;
        let end = arg(3)?.parse::<i64>()?;
        let (list, cached) = frameweft::scenes::index(&p, start, end, |_| Ok(()))?;
        if args.get(4).is_some() {
            let offset = args.get(5).and_then(|x| x.parse().ok()).unwrap_or(0);
            let count = args
                .get(6)
                .and_then(|x| x.parse::<usize>().ok())
                .unwrap_or(8)
                .min(12);
            let page = list
                .iter()
                .skip(offset)
                .take(count)
                .cloned()
                .collect::<Vec<_>>();
            let img = frameweft::scenes::board(&p, &page)?;
            frameweft::review::write_new(Path::new(arg(4)?), &jpeg(&img, 90)?, "jpg")?;
        }
        println!("{}", json!({"cached":cached,"shots":list.as_ref()}));
        return Ok(());
    }
    let cancel = AtomicBool::new(false);
    let value = match op {
        "inspect" => json!(p),
        "candidates" => {
            let mut opts = frameweft::review::read_json(arg(2)?)?;
            ensure!(opts.is_object(), "请提供查找条件");
            opts["context"] = true.into();
            let mut result = frameweft::review::workflow::local_search(&p, &opts)?;
            let (mut sheet, mut sequence, mut reply) = (None, None, None);
            for n in (3..args.len()).step_by(2) {
                match arg(n)? {
                    "--sheet" => sheet = Some(Path::new(arg(n + 1)?)),
                    "--sequence" => sequence = Some(Path::new(arg(n + 1)?)),
                    "--reply" => reply = Some(frameweft::review::read_json(arg(n + 1)?)?),
                    _ => anyhow::bail!(
                        "请使用 --sheet 新文件.jpg、--sequence 新文件.mp4 或 --reply 已录回应.json"
                    ),
                }
            }
            ensure!(
                sheet.is_none() || sequence.is_none(),
                "一次只生成拼图或短片"
            );
            if opts["evidence"] == true
                || opts.get("motion").is_some()
                || sheet.is_some()
                || sequence.is_some()
                || reply.is_some()
            {
                opts["evidence"] = true.into();
                frameweft::review::workflow::evidence(
                    &p,
                    &opts,
                    &mut result,
                    sheet,
                    sequence,
                    reply,
                )?;
            }
            result
        }
        "locate" => {
            let mut opts = json!({"query":arg(2)?});
            let mut n = 3;
            while n < args.len() {
                ensure!(matches!(arg(n)?, "--frame" | "--offset"), "请使用 --frame 或 --offset");
                opts[&arg(n)?[2..]] = json!(arg(n+1)?.parse::<usize>()?);
                n+=2;
            }
            frameweft::review::workflow::locate(&p, &opts, |_,_|true)?
        }
        "version-review" => {
            let mut query = json!({"locale":arg(2)?});
            let mut i = 3;
            while i < args.len() {
                match arg(i)? {
                    "--offset" => {i+=1; query["offset"]=json!(arg(i)?.parse::<usize>()?);}
                    "--filter" => {i+=1; query["filter"]=json!(arg(i)?);}
                    "--frame" => {i+=1; query["frame"]=json!(arg(i)?.parse::<i64>()?);}
                    "--voice" => query["voice"]=json!(true),
                    _ => anyhow::bail!("未知版本审阅参数"),
                }
                i+=1;
            }
            frameweft::multilingual::review::inspect_with_frame(&p, &query, &cancel)?
        }
        "object-pair" => frameweft::api::objects::pair(&p, arg(2)?, arg(3)?)?,
        "objects" => {
            let mut query = json!({});
            let mut rest = &args[2..];
            if let [id, scope, tail @ ..] = rest
                && !id.starts_with("--") {
                query["id"] = json!(id);
                query["scope"] = json!(scope);
                rest = tail;
                if let [offset, tail @ ..] = rest && !offset.starts_with("--") {
                    query["offset"] = json!(offset.parse::<usize>()?);
                    rest = tail;
                }
            }
            while let [flag, value, tail @ ..] = rest {
                match flag.as_str() {
                    "--frame" => query["frame"] = json!(value.parse::<i64>()?),
                    "--offset" => query["offset"] = json!(value.parse::<usize>()?),
                    _ => anyhow::bail!("未知的对象查询选项"),
                }
                rest = tail;
            }
            ensure!(rest.is_empty(), "请指定图层和查询范围，或使用 --frame 帧号");
            frameweft::api::objects::page(&p, &query)?
        }
        "mix-info" => frameweft::mixer::inspect(
            &p,
            args.get(2).map_or("", String::as_str),
            args.get(3).and_then(|x| x.parse().ok()).unwrap_or(0),
        )?,
        "loudness" => {
            let id = args.get(2).map_or("", String::as_str);
            frameweft::mixer::measure(
                &p,
                id,
                &json!({"scope":if id.is_empty(){"master"}else{"clip"},"target":args.get(3).and_then(|x|x.parse::<f64>().ok())}),
                &cancel,
                |_, _| {},
            )?
        }
        "mix-audio" => {
            let out = dest(2)?;
            p.protect(&out)?;
            ensure!(ext(&out) == "wav", "请选择 WAV 格式");
            frameweft::encode::mix_to_file(&p, &out, false, &cancel, |_| {})?;
            json!({"audio":out,"samples":p.rate().samples(p.duration())})
        }
        "sync-audio" => {
            let sync = frameweft::mixer::align(&p, arg(2)?, arg(3)?, &cancel, |_, _| {})?;
            let cmd = json!({"op":"mix","id":arg(2)?,"change":{"sync":sync}});
            if args.get(4).is_some_and(|s| s != "--overwrite") {
                p.edit(&cmd)?;
                p.check()?;
                p.revision = uid();
                p.save(&dest(4)?)?;
            }
            cmd
        }
        "color" => frameweft::grade::status(&p, arg(2)?.parse()?)?,
        "lut" => {
            let lut = frameweft::grade::Cube::read(Path::new(arg(3)?))?;
            let effect = frameweft::action::Edit::Grade(
                arg(2)?.into(),
                0,
                Box::new(frameweft::grade::Change {
                    cube: Some(lut),
                    ..Default::default()
                }),
            )
            .apply(&mut p)?;
            p.check()?;
            p.revision = uid();
            p.save(&dest(4)?)?;
            json!(effect)
        }
        "proxy" => {
            if let Some(id) = args.get(2) {
                if id == "all" {
                    let items = p
                        .assets
                        .iter()
                        .filter(|a| a.kind == "video")
                        .map(|a| {
                            frameweft::proxy::make(a, &cancel, |_| {})
                                .unwrap_or_else(|e| json!({"id":a.id,"error":e.to_string()}))
                        })
                        .collect::<Vec<_>>();
                    json!({"items":items})
                } else {
                    frameweft::proxy::make(p.asset(id)?, &cancel, |_| {})?
                }
            } else {
                json!({"ready":frameweft::proxy::ready_ids(&p)})
            }
        }
        "proxy-frame" => {
            let t = arg(2)?.parse::<i64>()?;
            let out = dest(3)?;
            ensure!(ext(&out) == "png", "快照只支持 PNG");
            ensure!((0..p.duration()).contains(&t), "超出时间线");
            p.protect(&out)?;
            let mut view = p.frame_view(t);
            // Check the original inputs before substituting a display-only proxy.
            // The normal export path must continue to reject proxy assets.
            ready(&view)?;
            let used = frameweft::proxy::use_cached(&mut view);
            let png = frameweft::review::view_png(&view, t, view.width.max(view.height))?;
            atomic(&out, &png)?;
            json!({"frame":t,"proxy":used})
        }
        "transcribe" => {
            let target = dest(3)?;
            let n = transcribe(
                &mut p,
                arg(2)?,
                args.iter().any(|s| s == "--turbo"),
                args.iter().any(|s| s == "--english"),
                args.iter().any(|s| s == "--replace"),
                &cancel,
                |_, _| {},
            )?;
            p.revision = uid();
            p.save(&target)?;
            json!({"count":n,"file":target})
        }
        "voice" => {
            let target = dest(6)?;
            let id = narrate(
                &mut p,
                fs::read_to_string(arg(2)?)?.trim_start_matches('\u{feff}'),
                arg(3)?.parse()?,
                arg(4)?.parse()?,
                &dest(5)?,
            )?;
            p.revision = uid();
            p.save(&target)?;
            json!({"id":id,"file":target})
        }
        "translate" => {
            let target = dest(3)?;
            let row = offline(&p, arg(2)?, &cancel, |_, _| {})?;
            p.variants.push(row.clone());
            p = variant(&p, &row).0;
            p.revision = uid();
            p.save(&target)?;
            json!(row)
        }
        "check" => {
            let report = frameweft::quality::inspect(&p);
            if let Some(f) = args.get(2) {
                frameweft::template::load_table(&mut p, Path::new(f))?
            }
            let versions = p.variants.iter().map(|r|frameweft::quality::version(&p,r)).collect::<Vec<_>>();
            json!({"revision":p.revision,"frames":p.duration(),"warnings":report.warnings,"findings":report.findings,
                "params":params(&p),"versions":versions.iter().map(|v|&v.warnings).collect::<Vec<_>>(),
                "versionFindings":versions.iter().map(|v|&v.findings).collect::<Vec<_>>()})
        }
        "pick" => frameweft::pick::pick(
            &p, arg(2)?.parse()?, [arg(3)?.parse()?,arg(4)?.parse()?], args.get(5).map(String::as_str)
        )?,
        "read-line" => {
            ensure!(args.len()==6 && arg(4)?=="--quad", "请指定原片、帧号和 --quad 四角坐标");
            frameweft::vision::line::read(&p,arg(2)?,arg(3)?.parse()?,serde_json::from_str(arg(5)?)?)?
        }
        "text-span" if arg(4)? == "--quad" => {
            let q: frameweft::plane::Quad = serde_json::from_str(arg(5)?)?;
            ensure!(args.len() == 6 && frameweft::plane::valid(q), "请提供点选得到的四角坐标");
            frameweft::pick::picked_span(
                &p, arg(2)?, arg(3)?.parse()?, frameweft::plane::rect(q), Some(q), false, || Ok(()),
            )?
        }
        "text-span" => frameweft::pick::text_span(
            &p, arg(2)?, arg(3)?.parse()?,
            [arg(4)?.parse()?, arg(5)?.parse()?, arg(6)?.parse()?, arg(7)?.parse()?],
            || Ok(()),
        )?,
        "motif" => {
            let mut request=json!({"id":arg(2)?,"start":arg(3)?.parse::<i64>()?,"end":arg(4)?.parse::<i64>()?,
                "t":arg(5)?.parse::<i64>()?,"rect":[arg(6)?.parse::<f64>()?,arg(7)?.parse::<f64>()?,
                    arg(8)?.parse::<f64>()?,arg(9)?.parse::<f64>()?]});
            if args.len()>10 {
                ensure!(args.len()==12 && arg(10)?=="--references","请用 --references 提供补充外观");
                request["references"]=frameweft::review::read_json(arg(11)?)?;
            }
            frameweft::blueprint::search(&p,&request,|_|Ok(()))?
        }
        "blueprint" => {
            let (id, a, b) = (arg(2)?, arg(3)?.parse::<i64>()?, arg(4)?.parse::<i64>()?);
            if args.iter().any(|x| x == "--geometry") {
                let index = json!({"base":p.revision,"clip":id,"start":a,"end":b,"cuts":[],"ops":[],"engine":"仅图形"});
                frameweft::text_index::attach(&mut p, id, &index)?;
            } else if !args.iter().any(|x| x == "--legacy-ocr") {
                anyhow::ensure!(
                    frameweft::text_index::query(&p, id, "", None)
                        .is_ok_and(|v| v["start"] == a && v["end"] == b),
                    "请先用 read 或 read-fill 保存所选范围的索引。仅提取镜头与图形请加 --geometry，已安装的旧识别扩展需显式加 --legacy-ocr"
                );
            }
            frameweft::blueprint::analyze(&p, id, a, b, |_| Ok(()))?
        }
        "read" | "read-fill" => {
            use frameweft::reading as rc;
            let clip = arg(2)?;
            let target = dest(5)?;
            let option = |flag: &str| args.iter().any(|x| x == flag);
            let mut plan = rc::prepare(
                &p,
                clip,
                arg(3)?.parse()?,
                arg(4)?.parse()?,
                option("--refresh"),
                |_| Ok(()),
            )?;
            let mut successful = Vec::new();
            let mut error = None::<String>;
            if op == "read" {
                let budget = args
                    .iter()
                    .position(|x| x == "--send")
                    .and_then(|i| args.get(i + 1))
                    .and_then(|s| s.parse::<u32>().ok())
                    .filter(|n| *n <= 64)
                    .context(
                        "用 read-plan 离线检查图片后指定 --send 页数 (0–64)，使用助手当前配置",
                    )?;
                let agent = frameweft::assistant::Assistant::default();
                let approved = agent.manage("agentConfig", &json!({}))?["config"].clone();
                for i in 0..budget {
                    let scene = i == 0
                        && option("--overview")
                        && plan["restored"] != true
                        && num(&plan, "reusedReads", 0) == 0;
                    if rc::pending(&plan) == 0 && !scene {
                        break;
                    }
                    let page = (|| -> Result<Value> {
                        let pack = rc::sheet(&p, &plan, 0, option("--detail"), scene, || Ok(()))?;
                        let result = agent.read_sheet(&pack, &approved, || Ok(()))?;
                        rc::feed(&p, &mut plan, &result, || Ok(()))?;
                        Ok(result)
                    })();
                    match page {
                        Ok(page) => {
                            let missing = num(&page, "missing", 0) > 0;
                            successful.push(page);
                            if missing {
                                error = Some("回复缺少编号，可继续补读".to_owned());
                                break;
                            }
                        }
                        Err(e) => {
                            if successful.is_empty() {
                                return Err(e);
                            }
                            error = Some(e.to_string());
                            break;
                        }
                    }
                }
            } else {
                let input: Value = serde_json::from_slice(&fs::read(arg(6)?)?)?;
                if let Some(batch) = input["requests"].as_array() {
                    for page in batch {
                        rc::feed(&p, &mut plan, page, || Ok(()))?
                    }
                } else {
                    rc::feed(&p, &mut plan, &input, || Ok(()))?
                }
            }
            let catalog = rc::catalog(&p, &plan)?;
            frameweft::text_index::attach(&mut p, clip, &catalog)?;
            p.revision = uid();
            p.save(&target)?;
            json!({"requests":successful,"error":error,"pending":rc::pending(&plan),"cached":plan["cached"],"ms":plan["ms"],"lines":catalog["ops"].as_array().map(Vec::len)})
        }
        "read-plan" => {
            let overview = frameweft::reading::prepare(
                &p,
                arg(2)?,
                arg(3)?.parse()?,
                arg(4)?.parse()?,
                args.iter().any(|a| a == "--refresh"),
                |_| Ok(()),
            )?;
            if let Some(file) = args.get(5).filter(|s| !s.starts_with("--")) {
                let pg = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(0);
                let pack = frameweft::reading::sheet(
                    &p,
                    &overview,
                    pg,
                    args.iter().any(|x| x == "--detail"),
                    args.iter().any(|x| x == "--overview"),
                    || Ok(()),
                )?;
                frameweft::review::write_new(Path::new(file), &jpeg(&pack.image, 89)?, "jpg")?;
            }
            overview
        }
        "index" => {
            let id = arg(2)?;
            let v = frameweft::spans::discover(
                &p,
                id,
                arg(3)?.parse()?,
                arg(4)?.parse()?,
                arg(5)?.parse()?,
                |_| Ok(()),
            )?;
            frameweft::text_index::attach(&mut p, id, &v)?;
            p.revision = uid();
            p.save(&dest(6)?)?;
            json!({"clip":id,"rows":v["ops"].as_array().map(Vec::len),"engine":v["engine"],"backend":v["backend"]})
        }
        "find" => frameweft::text_index::query(
            &p,
            arg(2)?,
            args.get(3).map_or("", String::as_str),
            args.get(4)
                .filter(|a| !a.starts_with("--"))
                .map(|a| a.parse())
                .transpose()?,
        )?,
        "discover" => frameweft::spans::discover(
            &p,
            arg(2)?,
            arg(3)?.parse()?,
            arg(4)?.parse()?,
            arg(5)?.parse()?,
            |_| Ok(()),
        )?,
        "masks" | "segment" | "anchor" => {
            let id = arg(2)?;
            let t = arg(3)?.parse()?;
            let pts =
                serde_json::from_str(fs::read_to_string(arg(4)?)?.trim_start_matches('\u{feff}'))?;
            let adaptive = args.iter().any(|s| s == "--adaptive")
                || (!args.iter().any(|s| s == "--video")
                    && frameweft::speech::mask_engines()["segment"] != true);
            let mut masks = if adaptive {
                frameweft::rotoscope::segment(&p, id, t, &pts)?
            } else if args.iter().any(|s| s == "--video") {
                frameweft::vos::segment(&p, id, t, &pts, args.iter().any(|s| s == "--cpu"))?
            } else {
                segment(&p, id, t, &pts, &cancel)?
            };
            if op == "masks" {
                masks
            } else {
                let index: usize = args
                    .get(6)
                    .filter(|v| !v.starts_with("--"))
                    .map(|s| s.parse())
                    .transpose()?
                    .unwrap_or(0);
                let item = masks.get_mut(index).context("候选编号超出范围")?;
                item["op"] = json!(if op == "anchor" { "anchor" } else { "cutout" });
                item["mask"] = json!("subject");
                item["id"] = json!(id);
                item["t"] = json!(t);
                let id = command(&mut p, item)?;
                if adaptive && p.asset(&p.clip(&id)?.asset)?.kind == "video" {
                    // Box-only and point-assisted selections must use the
                    // same tracker on a subsequent plain 'follow'.
                    if op == "segment" {
                        item["id"] = json!(id);
                        item["op"] = "anchor".into();
                        frameweft::motion::anchor(&mut p, item)?;
                    }
                    let layer = p.clips.iter_mut().find(|c| c.id == id).unwrap();
                    std::sync::Arc::make_mut(layer.rig.as_mut().unwrap()).roto = true;
                }
                p.revision = uid();
                p.save(&dest(5)?)?;
                json!({"id":id,"rect":item["rect"],"score":item["score"]})
            }
        }
        "framing" => frameweft::framing::brief(p.clip(arg(2)?)?, arg(3)?.parse()?),
        "formats" => {
            let dims = args
                .iter()
                .skip(3)
                .filter(|s| !s.starts_with("--"))
                .map(|v| -> Result<[u32; 2]> {
                    let (w, h) = v
                        .split_once('x')
                        .context("请使用 宽x高（例如 1080x1920）")?;
                    Ok([w.parse()?, h.parse()?])
                })
                .collect::<Result<Vec<_>>>()?;
            frameweft::framing::formats(
                &p,
                Path::new(arg(2)?),
                &dims,
                serde_json::from_value(json!({"discover":args.iter().any(|v|v=="--discover")}))?,
                args.iter().any(|v| v == "--render"),
                args.iter().any(|v| v == "--versions"),
                &cancel,
                |_, _| {},
            )?
        }
        "animation" => frameweft::cue::info(&p, p.clip(arg(2)?)?, arg(3)?.parse()?)?,
        "typeset" => frameweft::compose::inspect(&p, p.clip(arg(2)?)?, arg(3)?.parse()?)?,
        "retouch" => frameweft::touch::inspect(
            p.clip(arg(2)?)?,
            arg(3)?.parse()?,
            args.get(4).map(String::as_str),
        )?,
        "mesh" => frameweft::bend::state(&p, p.clip(arg(2)?)?, arg(3)?.parse()?)?,
        "motion" if p.clip(arg(2)?)?.plane.is_some() => {
            frameweft::plane::report(p.clip(arg(2)?)?, true)?
        }
        "planar" => {
            let dst = dest(4)?;
            let info = frameweft::solve::follow(
                &mut p,
                arg(2)?,
                arg(3)?.parse()?,
                frameweft::solve::Task::Plane,
                frameweft::solve::reach(args.iter().any(|s| s == "--between")),
                |_| Ok(()),
            )?;
            p.revision = uid();
            p.save(&dst)?;
            info
        }
        "motion" if p.clip(arg(2)?)?.kind == "patch" => {
            frameweft::inscription::report(p.clip(arg(2)?)?, true)?
        }
        "lettering" => {
            let dst = dest(4)?;
            let data = frameweft::solve::follow(
                &mut p,
                arg(2)?,
                arg(3)?.parse()?,
                frameweft::solve::Task::Letters,
                frameweft::solve::reach(args.iter().any(|s| s == "--between")),
                |_| Ok(()),
            )?;
            p.revision = uid();
            p.save(&dst)?;
            data
        }
        "continuity" => frameweft::retouch::audit(&p, arg(2)?, |_| Ok(()))?,
        "solve-plan" => frameweft::solve::plan(&p,&frameweft::review::read_json(arg(2)?)?)?,
        "inspect-result" => {
            let range = if args.len() > 3 {
                Some([arg(3)?.parse()?, arg(4)?.parse()?])
            } else {
                None
            };
            frameweft::retouch::inspect_result(&p, arg(2)?, range, |_| Ok(()))?
        }
        "audit" if p.clip(arg(2)?)?.plane.is_some() => {
            frameweft::plane::report(p.clip(arg(2)?)?, false)?
        }
        "audit" => frameweft::retouch::audit(&p, arg(2)?, |_| Ok(()))?,
        "surface-map" => {
            let request = frameweft::review::read_json(arg(3)?)?;
            frameweft::surface::mapping::map(&p, p.clip(arg(2)?)?, serde_json::from_value(request)?)?
        }
        "surface-view" => {
            ensure!((5..=7).contains(&args.len()), "请指定工程、平面、帧、PNG 和可选的查看模式、长边");
            let path = dest(4)?;
            p.protect(&path)?;
            ensure!(ext(&path) == "png", "请使用 PNG");
            let view = frameweft::render::Renderer::default().artboard(
                &p, p.clip(arg(2)?)?, arg(3)?.parse()?,
                args.get(5).map(String::as_str).unwrap_or("result"),
                args.get(6).map(|s| s.parse()).transpose()?.unwrap_or(960),
            )?;
            atomic(&path, &view.png()?)?;
            view.info
        }
        "repair" => {
            let mode = if args.iter().any(|s| s == "--samples") {
                "samples"
            } else if args.iter().any(|s| s == "--original") {
                "original"
            } else if args.iter().any(|s| s == "--mask") {
                "mask"
            } else {
                "erase"
            };
            let c = p.clip(arg(2)?)?;
            let (data, im) = if c.plane.is_some() {
                ensure!(mode != "samples", "平面层没有邻帧取样图");
                let mode = if args.iter().any(|x| x == "--occlusion") {
                    "occlusion"
                } else {
                    mode
                };
                (
                    frameweft::plane::report(c, false)?,
                    frameweft::surface::inspect(&p, c, arg(3)?.parse()?, mode)?,
                )
            } else {
                frameweft::retouch::inspect(&p, arg(2)?, arg(3)?.parse()?, mode)?
            };
            if args.get(4).is_some_and(|s| !s.starts_with("--")) {
                let path = dest(4)?;
                p.protect(&path)?;
                ensure!(ext(&path) == "png", "请使用 PNG");
                let mut buf = std::io::Cursor::new(vec![]);
                im.write_to(&mut buf, image::ImageFormat::Png)?;
                atomic(&path, &buf.into_inner())?;
            }
            data
        }
        "motion" => frameweft::motion::report(p.clip(arg(2)?)?, true)?,
        "lift-view" => {
            let path = dest(4)?;
            p.protect(&path)?;
            ensure!(ext(&path) == "png", "请输出 PNG");
            let c = p.clip(arg(2)?)?;
            let t = arg(3)?.parse()?;
            let view = args.get(5).map(String::as_str).unwrap_or("clean");
            let im = frameweft::lift::inspect(&p, c, t, view, &mut Media::default())?;
            im.save(&path)?;
            json!({"path":path,"frame":t,"view":view})
        }
        "lift-info" => {
            let layer = frameweft::template::plate_layer(&p, p.clip(arg(2)?)?)?;
            frameweft::lift::report(&layer)?
        }
        "lift" => {
            let dst = dest(4)?;
            let s = if arg(3)? == "-" {
                let mut data = String::new();
                std::io::stdin().read_to_string(&mut data)?;
                data
            } else {
                fs::read_to_string(arg(3)?)?
            };
            let v = serde_json::from_str(s.trim_start_matches('\u{feff}'))?;
            let info = frameweft::solve::plate(&mut p, arg(2)?, &v, |_, _| Ok(()))?;
            p.revision = uid();
            p.save(&dst)?;
            info
        }
        "mask-at" => frameweft::motion::mask_at(&p, arg(2)?, arg(3)?.parse()?)?,
        "follow" => {
            let between = args.iter().any(|s| s == "--between");
            let range = args.iter().position(|s| s == "--range");
            let info = if args
                .iter()
                .any(|s| s == "--adaptive" || s == "--nearby" || s == "--adjacent")
                || range.is_some()
                || (p.clip(arg(2)?)?.rig.as_ref().is_some_and(|r| r.roto)
                    && !args.iter().any(|s| s == "--video" || s == "--geometry"))
            {
                use frameweft::solve::{Reach as Scope, follow};
                let scope = if let Some(i) = range {
                    ensure!(
                        !args.iter().any(|s| matches!(
                            s.as_str(),
                            "--video" | "--geometry" | "--between" | "--nearby" | "--adjacent"
                        )),
                        "指定范围时只使用自适应主体传播"
                    );
                    Scope::Range([arg(i + 1)?.parse()?, arg(i + 2)?.parse()?])
                } else if between {
                    Scope::Between
                } else if args.iter().any(|s| s == "--nearby") {
                    Scope::Nearby
                } else if args.iter().any(|s| s == "--adjacent") {
                    Scope::Adjacent
                } else {
                    Scope::All
                };
                follow(
                    &mut p,
                    arg(2)?,
                    arg(3)?.parse()?,
                    frameweft::solve::Task::Subject,
                    scope,
                    |_| Ok(()),
                )?
            } else if args.iter().any(|s| s == "--video") {
                frameweft::vos::follow(
                    &mut p,
                    arg(2)?,
                    arg(3)?.parse()?,
                    between,
                    args.iter().any(|s| s == "--cpu"),
                    |_| Ok(()),
                )?
            } else {
                frameweft::solve::follow(
                    &mut p,
                    arg(2)?,
                    arg(3)?.parse()?,
                    frameweft::solve::Task::Geometry,
                    frameweft::solve::reach(between),
                    |_| Ok(()),
                )?
            };
            p.revision = uid();
            p.save(&dest(4)?)?;
            info
        }
        "sequence" => {
            let range = if args.get(4).is_some_and(|s| !s.starts_with("--")) {
                Some([arg(4)?.parse()?, arg(5)?.parse()?])
            } else {
                None
            };
            frameweft::render::sequence(&p, arg(2)?, range, &dest(3)?, |_| Ok(()))?
        }
        "layer" => {
            frameweft::render::layer_png(&p, arg(2)?, arg(3)?.parse()?, &dest(4)?)?;
            json!({"file":arg(4)?})
        }
        "scan" => {
            let c = p.clip(arg(2)?)?;
            let t = arg(3)?.parse()?;
            ensure!(c.active(t), "超出片段范围");
            let frame = Media::default().source(&p, c, t)?;
            json!(scan(&frame, [0., 0., 1., 1.])?)
        }
        "compounds" => {
            if let Some(id) = args.get(2) {
                let point = if args.len() > 4 {
                    Some([arg(4)?.parse()?, arg(5)?.parse()?])
                } else {
                    None
                };
                p.inspect_reel(id, arg(3)?.parse()?, point)?
            } else {
                p.reel_index()
            }
        }
        "timing" => frameweft::sequence::describe(
            &p,
            arg(2)?,
            args.get(3).and_then(|v| v.parse().ok()).unwrap_or(0),
        )?,
        "actions" => frameweft::action::describe(&p, false),
        "reuse-language" => {
            let source = Project::load(Path::new(arg(3)?))?;
            let report =
                frameweft::multilingual::Memory::approved(&source, arg(2)?)?.reuse(&mut p)?;
            let out = dest(4)?;
            ensure!(
                canonical(Path::new(arg(3)?))? != out,
                "不可覆盖已校对的来源工程"
            );
            p.revision = uid();
            p.save(&out)?;
            report
        }
        "dialogue" => frameweft::dialogue::lines(
            &p,
            &json!({"locale":args.get(2).map_or("en-US",String::as_str),"query":args.get(3),"words":true,"indexed":true}),
        )?,
        "dub-audio" => {
            let out = dest(4)?;
            frameweft::dub::stem(&p, arg(2)?, arg(3)?, &out, |_| Ok(()))?;
            json!({"audio":out,"samples":p.rate().samples(p.duration())})
        }
        "dub-status" => frameweft::dub::status(&p, args.get(2).map_or("source", String::as_str))?,
        "dub-plan" | "dub" => {
            let conf = canonical(Path::new(arg(2)?))?;
            let mut v: Value =
                serde_json::from_str(fs::read_to_string(&conf)?.trim_start_matches('\u{feff}'))?;
            for j in v["request"]["jobs"]
                .as_array_mut()
                .context("需要配音任务 jobs")?
            {
                if let Some(file) = j.as_object_mut().and_then(|m| m.remove("file")) {
                    ensure!(j["kind"] == "file", "录音文件需要 file 来源");
                    let f = conf
                        .parent()
                        .unwrap()
                        .join(file.as_str().context("需要音频路径")?);
                    j["asset"] = json!(import(&mut p, &f, false)?);
                }
            }
            let out = if op == "dub" { Some(dest(3)?) } else { None };
            if let Some(f) = &out {
                ensure!(canonical(path)? != *f && *f != conf, "请将配音另存为新工程")
            }
            let mut report = frameweft::assistant::language::dub_cli(
                &mut p,
                &v,
                out.as_ref().map(|f| f.with_extension("audio")).as_deref(),
                || {
                    ensure!(
                        args.iter().any(|s| s == "--key-stdin"),
                        "先用 dub-plan 确认所选文字范围，再明确使用 --key-stdin"
                    );
                    private_line()
                },
            )?;
            if let Some(out) = out {
                p.revision = uid();
                p.check()?;
                p.save(&out)?;
                if let Some(n) = args.iter().position(|s| s == "--batch") {
                    let langs = v["request"]["jobs"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|v| {
                            frameweft::dub::locale(v["locale"].as_str().unwrap_or("source")).ok()
                        })
                        .collect::<Vec<_>>();
                    p.variants.retain(|m| {
                        m.get("name")
                            .is_some_and(|s| s != "source" && langs.contains(s))
                    });
                    if langs.iter().any(|s| s == "source") {
                        p.variants
                            .insert(0, Map::from([("name".into(), "source".into())]));
                    }
                    if report["errors"].as_array().is_some_and(|v| !v.is_empty())
                        || report["missing"].as_u64().is_some_and(|n| n > 0)
                    {
                        report["batch"] =
                            json!({"error":"已保存进度，请先补齐缺失译文或失败的录音"});
                    } else {
                        report["batch"] = batch(
                            &p,
                            Path::new(arg(n + 1)?),
                            &AtomicBool::new(false),
                            |_, _| {},
                        )?;
                    }
                }
            }
            report
        }
        "translation-plan" | "speech-plan" | "translate-api" | "transcribe-api" => {
            let v: Value =
                serde_json::from_str(fs::read_to_string(arg(2)?)?.trim_start_matches('\u{feff}'))?;
            let req = v["request"].clone();
            match op {
                "translation-plan" => {
                    frameweft::multilingual::plan(&p, &serde_json::from_value(req)?)?.summary()
                }
                "speech-plan" => {
                    frameweft::listen::prepare(&p, serde_json::from_value(req)?, |_, _| Ok(()))?
                        .describe(&p)
                }
                _ => {
                    let out = dest(3)?;
                    ensure!(
                        args.get(4).is_some_and(|k| k == "--key-stdin"),
                        "仅从标准输入读取密钥。先用 translation-plan 或 speech-plan 查看范围，再明确使用 --key-stdin"
                    );
                    ensure!(
                        v.get("secret").is_none() && v.get("key").is_none(),
                        "配置文件中请勿填写密钥"
                    );
                    let key = private_line()?;
                    let result = frameweft::assistant::language::cli(
                        &mut p,
                        &v,
                        key.trim(),
                        op == "transcribe-api",
                    );
                    drop(key);
                    let report = result?;
                    p.revision = uid();
                    p.check()?;
                    p.save(&out)?;
                    report
                }
            }
        }
        "steps" if args.get(2).is_some_and(|s| s == "--proposal") => {
            let proposed = frameweft::review::Proposal::open(
                &p,
                frameweft::review::read_json(arg(3)?)?,
                &cancel,
            )?;
            let parts = args
                .get(4)
                .filter(|s| *s != "all")
                .map(|s| s.split(',').map(String::from).collect::<Vec<_>>());
            let view = proposed.select(&p, parts.as_deref())?;
            json!(frameweft::reuse::capture(&view, Some(&p), &[])?)
        }
        "steps" if args.get(2).is_some_and(|v| v == "--layout") => {
            json!(frameweft::reuse::capture_layout(&p, &args[3..])?)
        }
        "steps" => json!(frameweft::reuse::capture(&p, None, &args[2..])?),
        "resolve" => {
            let v: Value = serde_json::from_slice(&fs::read(arg(2)?)?)?;
            let Some(frameweft::action::Edit::Reuse(ids, t, change)) =
                frameweft::action::Edit::from_wire(&p, &v)?
            else {
                anyhow::bail!("请提供 reuse 操作")
            };
            change.inspect(&p, &ids, t)?
        }
        "recut" => frameweft::reuse::recut::cli(&p,&args,&cancel)?,
        "shield-scan" => {
            ensure!(args.len()==5,"请指定图层、起始帧与结束帧");
            let span=frameweft::action::Span::new(arg(3)?.parse()?,arg(4)?.parse()?)?;
            frameweft::shield::scan(&p,arg(2)?,span,|_|Ok(()))?
        }
        "shield" => {
            ensure!((3..=4).contains(&args.len()), "请使用 fw shield FILE.fw REQUEST.json|- [OUT.fw]");
            let request = frameweft::review::read_json(arg(2)?)?;
            let mut result = frameweft::shield::execute(&mut p,&request,|_|Ok(()))?.observation.unwrap();
            if args.len()==4 {
                p.revision=uid();
                p.save(&dest(3)?)?;
                result["revision"]=json!(p.revision);
            }
            result
        }
        "unmix" => {
            ensure!((3..=4).contains(&args.len()), "请使用 fw unmix FILE.fw REQUEST.json|- [OUT.fw]");
            let request = frameweft::review::read_json(arg(2)?)?;
            if args.get(3).is_some_and(|s| s == "--range") {
                println!("{}",frameweft::template::unmix::suggest(&p,&request,|_,_|Ok(()))?);
                return Ok(());
            }
            let id = frameweft::template::unmix::apply(&mut p, &request, |_, _| Ok(()))?;
            let layer = p.clip(&id)?;
            let mut result = layer.slot.as_ref().and_then(|s| s.recovered()).unwrap().report();
            result["range"] = json!([layer.start,layer.end()]);
            result["id"] = json!(id);
            if args.len() == 4 {
                p.revision = uid();
                p.save(&dest(3)?)?;
                result["revision"] = json!(p.revision);
            }
            result
        }
        "span-review" => {
            use frameweft::review::{canvas,read_json};
            ensure!((3..=4).contains(&args.len()),"请提供一次 setTextSpan 事务和可选的新工程路径");
            let command=read_json(arg(2)?)?;
            let (selection,mut draft,out)=canvas::segment(&p,&command)?;
            draft.revision=uid();
            let mut result=selection.inspect(&p,&draft,&out.id,&mut Default::default(),&cancel)?;
            result["effects"]=json!(out.effects);
            if args.len()==4 && result["status"]=="ready"{
                draft.save(&dest(3)?)?;
                result["revision"]=json!(draft.revision);
            }
            result
        }
        "edit" => {
            let mut data = String::new();
            if arg(2)? == "-" {
                std::io::stdin().read_to_string(&mut data)?;
            } else {
                data = fs::read_to_string(arg(2)?)?
            }
            let cmd: Value = serde_json::from_str(data.trim_start_matches('\u{feff}'))?;
            let (mut draft, outcome) = frameweft::api::run(&p, &cmd)?;
            draft.revision = uid();
            draft.save(&dest(3)?)?;
            json!({"revision":draft.revision,"id":outcome.id,"effects":outcome.effects,"unmatched":outcome.unmatched})
        }
        "track" => {
            let msg = track(&mut p, arg(2)?, arg(3)?.parse()?, |_| Ok(()))?;
            p.revision = uid();
            p.save(&dest(4)?)?;
            json!({"message":msg})
        }
        "grade-mask" => {
            let path = dest(4)?;
            p.protect(&path)?;
            let im = frameweft::render::Renderer::default().grade_matte(
                &p,
                arg(3)?.parse()?,
                arg(2)?,
            )?;
            let mut bytes = std::io::Cursor::new(vec![]);
            im.write_to(&mut bytes, image::ImageFormat::Png)?;
            anyhow::ensure!(frameweft::model::ext(&path) == "png", "请使用 PNG 格式");
            frameweft::model::atomic(&path, &bytes.into_inner())?;
            json!({"id":arg(2)?,"frame":arg(3)?})
        }
        "still16" => {
            snapshot16(&p, arg(2)?.parse()?, &dest(3)?)?;
            json!({"space":"sRGB","depth":16})
        }
        "frames" => {
            ensure!(args.len() == 4, "用法为 fw frames 工程 请求.json|- 新目录");
            let request: frameweft::frames::Request =
                serde_json::from_value(frameweft::review::read_json(arg(2)?)?)?;
            frameweft::frames::Batch::new(&p, &request)?
                .save(Path::new(arg(3)?), |_| Ok(()))?
        }
        "preview" => {
            snapshot(
                &p,
                arg(2)?.parse()?,
                &dest(3)?,
                args.iter().any(|v| v == "original"),
            )?;
            json!({"frame":arg(2)?})
        }
        "export" => {
            let mut pct = 0;
            let path = dest(2)?;
            let encoding = Encoding::select(
                &p,
                args.get(3)
                    .filter(|x| !x.starts_with("--"))
                    .map(|s| s.parse())
                    .transpose()?
                    .unwrap_or(18),
                args.iter().any(|s| s == "--fast"),
            );
            let range = if let Some(i) = args.iter().position(|x| x == "--range") {
                [arg(i + 1)?.parse()?, arg(i + 2)?.parse()?]
            } else {
                [0, p.duration()]
            };
            let delivery = Delivery {
                range,
                replace: args.iter().any(|x| x == "--overwrite"),
            };
            let output = export_with_report(&p, &path, encoding, delivery, &cancel, |r| {
                let k = (r * 100.) as usize;
                if k != pct {
                    pct = k;
                    let _ = writeln!(std::io::stderr(), "{k}%");
                }
            })?;
            json!({"frames":range[1]-range[0],"file":arg(2)?,"encoder":encoding.name(&p),"output":output})
        }
        "batch" => {
            if arg(2)? != "-" {
                frameweft::template::load_table(&mut p, Path::new(arg(2)?))?
            }
            let mut dir = PathBuf::from(arg(3)?);
            let rows = if let Some(n) = args.iter().position(|s| s == "--rows") {
                let indexes = arg(n + 1)?
                    .split(',')
                    .map(|s| {
                        s.parse::<usize>()?
                            .checked_sub(1)
                            .context("版本编号从 1 开始")
                    })
                    .collect::<Result<Vec<_>>>()?;
                dir.push(format!("重试-{}", uid()));
                Some(indexes)
            } else {
                None
            };
            let retry = args
                .iter()
                .position(|s| s == "--retry")
                .map(|n| frameweft::review::read_json(arg(n + 1)?))
                .transpose()?;
            let quality = if let Some(n) = args.iter().position(|s| s == "--quality") {
                let value = arg(n + 1)?.parse()?;
                ensure!(
                    (14..=32).contains(&value) || value == 0 && p.delivery().ten(),
                    "质量范围为 14 到 32，10 位母版也可选 0"
                );
                value
            } else {
                18
            };
            let encoding = Encoding::select(&p, quality, args.iter().any(|s| s == "--fast"));
            let options = BatchOptions {
                rows: rows.as_deref(),
                retry: retry.as_ref(),
                editable: args.iter().any(|s| s == "--editable"),
            };
            batch_with_options(&p, &dir, encoding, options, batch_cancel(), |_, _| {})?
        }
        "subtitles" => {
            subtitles(
                &p,
                &dest(2)?,
                args.get(3)
                    .filter(|v| !v.starts_with("--"))
                    .map(String::as_str),
            )?;
            json!({"file":arg(2)?})
        }
        "template" => {
            csv_out(&p, &dest(2)?)?;
            json!({"file":arg(2)?})
        }
        _ => bail!("未知命令，请运行 fw help"),
    };
    println!("{value}");
    if op == "batch"
        && value
            .as_array()
            .is_some_and(|v| v.iter().any(|row| !row["error"].is_null()))
    {
        std::process::exit(2)
    }
    Ok(())
}
