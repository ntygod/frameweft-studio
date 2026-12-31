//! Provider adapters own the key, an explicitly approved request and one
//! transient speech-buffer cache. They never serialize a project to a service.
use super::{
    Assistant, Connection,
    connection::{Config, Transport},
    protocol::Dialog,
};
use crate::{listen, model::*, multilingual as ml};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};

fn file(slot: &str) -> PathBuf {
    crate::proxy::home().join(format!("language-{slot}.dat"))
}
#[derive(Default)]
pub(super) struct Services {
    profiles: Mutex<HashMap<String, Connection>>,
    audio: Mutex<Option<Arc<listen::Prepared>>>,
    cache: Mutex<SpeechCache>,
}
#[derive(Default)]
struct SpeechCache {
    context: String,
    segments: HashMap<String, Vec<crate::captiming::Word>>,
    count: usize,
}
fn profile(slot: &str) -> Connection {
    if let Ok(v) = Connection::load_at(&file(slot)) {
        return v;
    }
    let mut c = Connection::default();
    c.cfg.base.clear();
    c.cfg.model.clear();
    c.cfg.vision = false;
    c
}
impl Assistant {
    pub fn language_info(&self, v: &Value) -> Result<Value> {
        let mut all = self.services.profiles.lock().unwrap();
        let slot = v["slot"].as_str().unwrap_or("");
        let mut get = |slot: &str| {
            all.entry(slot.to_string())
                .or_insert_with(|| profile(slot))
                .clone()
        };
        if slot.is_empty() {
            return Ok(
                json!({"agent":self.conn.lock().unwrap().info(),"text":get("text").info(),"speech":get("speech").info(),"tts":get("tts").info()}),
            );
        }
        ensure!(
            matches!(slot, "text" | "speech" | "tts"),
            "请选择翻译、转写或配音服务"
        );
        let next = if v["forget"] == true {
            let f = file(slot);
            if f.exists() {
                std::fs::remove_file(f)?
            }
            profile(slot)
        } else {
            let next = get(slot).with(v)?;
            next.save_at(&file(slot))?;
            next
        };
        let info = next.info();
        all.insert(slot.to_owned(), next);
        if slot == "speech" {
            *self.services.cache.lock().unwrap() = Default::default()
        }
        Ok(info)
    }
    pub fn clear_audio(&self) {
        *self.services.audio.lock().unwrap() = None;
        *self.services.cache.lock().unwrap() = Default::default()
    }
    fn approved(&self, v: &Value, service: &str) -> Result<Connection> {
        let slot = text(v, "slot")?;
        ensure!(
            slot == service || (service == "text" && slot == "agent"),
            "请选择对应类型的服务"
        );
        let c = if slot == "agent" {
            self.conn.lock().unwrap().clone()
        } else {
            self.services
                .profiles
                .lock()
                .unwrap()
                .entry(slot.clone())
                .or_insert_with(|| profile(&slot))
                .clone()
        };
        if service != "speech" || v["cachedOnly"] != true {
            ensure!(c.info()["ready"] == true, "请先配置所选服务及 API Key");
        }
        let allowed = &v["approved"];
        ensure!(
            allowed["base"] == c.cfg.base
                && allowed["model"] == c.cfg.model
                && allowed["protocol"] == c.cfg.protocol,
            "所选服务已变化，请重新确认发送范围"
        );
        Ok(c)
    }
    fn speech_summary(&self, p: &Project, plan: &listen::Prepared) -> Value {
        let mut summary = plan.describe(p);
        let cfg = self
            .services
            .profiles
            .lock()
            .unwrap()
            .entry("speech".into())
            .or_insert_with(|| profile("speech"))
            .cfg
            .clone();
        let ctx = context(&cfg, plan);
        let hits: Vec<_> = plan
            .packets
            .iter()
            .enumerate()
            .filter_map(|(i, v)| {
                let key = part_key(&ctx, &v.key);
                let memory = self
                    .services
                    .cache
                    .lock()
                    .unwrap()
                    .segments
                    .contains_key(&key);
                (memory || crate::memo::contains(&key)).then_some(i)
            })
            .collect();
        summary["local"] = json!(hits);
        summary
    }
    pub fn prepare_audio(
        &self,
        p: &Project,
        r: listen::Request,
        progress: impl Fn(f64, &str) -> Result<()>,
    ) -> Result<Value> {
        let stamp = r.stamp(p)?;
        if let Some(plan) = self
            .services
            .audio
            .lock()
            .unwrap()
            .as_ref()
            .filter(|x| x.source_stamp == stamp)
        {
            return Ok(self.speech_summary(p, plan));
        }
        let plan = listen::prepare(p, r, progress)?;
        let preview = self.speech_summary(p, &plan);
        *self.services.audio.lock().unwrap() = Some(Arc::new(plan));
        Ok(preview)
    }
    pub fn sample_audio(&self, v: &Value) -> Result<Vec<u8>> {
        let plan = self
            .services
            .audio
            .lock()
            .unwrap()
            .clone()
            .filter(|x| x.ticket == v["ticket"])
            .context("请重新分析声音")?;
        let i = v["index"].as_u64().context("请选择声音片段")? as usize;
        Ok(listen::wav(&plan.packet(i)?))
    }
    pub fn send_audio(
        &self,
        p: &Project,
        v: &Value,
        pause: impl Fn() -> bool,
        progress: impl Fn(f64, &str) -> Result<()>,
    ) -> Result<Transcript> {
        let plan = self
            .services
            .audio
            .lock()
            .unwrap()
            .clone()
            .filter(|x| x.ticket == v["ticket"])
            .context("请先预览转写范围")?;
        ensure!(
            plan.stamp == plan.request.stamp(p)?,
            "声音或剪辑已更改，请重新预览"
        );
        let c = self.approved(v, "speech")?;
        transcribe(
            &c,
            &plan,
            &self.services.cache,
            &v["packets"],
            &v["local"],
            v["cachedOnly"] == true,
            p.speech_task.as_deref(),
            pause,
            progress,
        )
    }
    pub fn translate(
        &self,
        p: &mut Project,
        v: &Value,
        progress: impl Fn(f64, &str) -> Result<()>,
    ) -> Result<Value> {
        let plan = ml::plan(p, &serde_json::from_value(v["request"].clone())?)?;
        let conn = if plan.batches.is_empty() {
            None
        } else {
            Some(self.approved(v, "text")?)
        };
        translate(&plan, p, conn.as_ref(), progress)
    }
}
fn translate(
    plan: &ml::Plan,
    p: &mut Project,
    c: Option<&Connection>,
    progress: impl Fn(f64, &str) -> Result<()>,
) -> Result<Value> {
    let start = Instant::now();
    let mut slots = ml::Slots::new(p);
    let mut suggestions = vec![];
    let mut done = std::collections::BTreeSet::new();
    let (mut errors, mut written, mut requests, mut input, mut output) = (vec![], 0usize, 0, 0, 0);
    let write = |slots: &mut ml::Slots, p: &mut Project, id: &str, text: &str| {
        slots.put(
            p,
            ml::Update {
                id,
                lang: &plan.locale,
                text,
                machine: true,
                locked: false,
                approved: false,
            },
        )
    };
    for (id, value) in &plan.local {
        match write(&mut slots, p, id, value) {
            Ok((ids, _)) => { done.extend(ids); written += 1; }
            Err(e) => errors.push(e.to_string()),
        }
    }
    let client = c.map(Connection::transport).transpose()?;
    for i in 0..plan.batches.len() {
        let client = client.as_ref().context("请选择翻译服务")?;
        let label = format!(
            "{} · {}第 {} / {} 批",
            plan.locale,
            if plan.proof { "校对" } else { "翻译" },
            i + 1,
            plan.batches.len()
        );
        let check = || progress(i as f64 / plan.batches.len() as f64, &label);
        let result = (|| -> Result<_> {
            check()?;
            let mut req = Dialog::new(
                client.credentials.cfg.responses(),
                if plan.proof { ml::PROOF } else { ml::TASK },
                vec![],
            );
            req.user(plan.payload(i).to_string(), vec![]);
            requests += 1;
            let ans = req.ask(client, true, check, |_| {})?;
            input += ans.usage.input;
            output += ans.usage.output;
            plan.decode(i, &ans.text)
        })();
        match result {
            Ok((items, issues)) => {
                errors.extend(issues);
                for (id, value) in items {
                    if plan.proof {
                        done.insert(id.clone());
                        let c = p.clip(&id)?;
                        if c.text != value {
                            suggestions.push(
                                json!({"id":id,"source":c.text,"proposed":value,"start":c.start}),
                            )
                        }
                        continue;
                    }
                    match write(&mut slots, p, &id, &value) {
                        Ok((ids, _)) => { done.extend(ids); written += 1; }
                        Err(e) => errors.push(e.to_string()),
                    }
                }
            }
            Err(e) => {
                errors.push(e.to_string());
                break;
            }
        }
    }
    ensure!(
        written > 0 || !suggestions.is_empty() || errors.is_empty(),
        "{}",
        errors.first().cloned().unwrap_or_default()
    );
    Ok(
        json!({"pending":plan.remaining(&done),"suggestions":suggestions,"locale":plan.locale,"written":written,"local":plan.local.len(),"skipped":plan.skipped,"errors":errors,"requests":requests,"input":input,"output":output,"ms":start.elapsed().as_millis()}),
    )
}
fn form(
    c: &Transport,
    plan: &listen::Prepared,
    packet: &listen::Packet,
    check: impl Fn() -> Result<()>,
) -> Result<Value> {
    let request = &plan.request;
    let boundary = format!("fw-{}", uid());
    let mut data = Vec::new();
    let mut field = |name: &str, val: &str| {
        data.extend(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{val}\r\n"
            )
            .bytes(),
        )
    };
    field("model", &c.credentials.cfg.model);
    if !request.language.is_empty() {
        field(
            "language",
            ml::locale(&request.language)?.split('-').next().unwrap(),
        )
    }
    if !request.prompt.trim().is_empty() {
        field("prompt", request.prompt.trim())
    }
    if request.words {
        field("response_format", "verbose_json");
        field("timestamp_granularities[]", "word");
        field("timestamp_granularities[]", "segment")
    } else {
        field("response_format", "json")
    }
    data.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"part.wav\"\r\nContent-Type: audio/wav\r\n\r\n").bytes());
    data.extend(listen::wav(packet));
    data.extend(format!("\r\n--{boundary}--\r\n").bytes());
    let mut reply = vec![];
    c.post(
        Some(&data),
        "/audio/transcriptions",
        &format!("multipart/form-data; boundary={boundary}"),
        check,
        |bytes| {
            reply.extend_from_slice(bytes);
            Ok(())
        },
    )?;
    let mut v: Value =
        serde_json::from_slice(&reply).context("转写接口未返回 JSON，请确认支持此协议")?;
    if let Some(map) = v.as_object_mut() {
        map.retain(|k, _| matches!(k.as_str(), "text" | "segments" | "words" | "error"))
    }
    Ok(v)
}
pub struct Transcript {
    request: listen::Request,
    stamp: u64,
    words: Vec<crate::captiming::Word>,
    seams: Vec<i64>,
    task: Option<Arc<listen::Remainder>>,
    report: Value,
}
impl Transcript {
    pub fn install(mut self, p: &mut Project) -> Result<Value> {
        ensure!(
            self.request.stamp(p)? == self.stamp,
            "转写期间声音或剪辑已改变，未覆盖当前工程。原声音切片的结果已缓存"
        );
        let mut result = listen::install(p, &self.request, &self.words, &self.seams)?;
        if self.task.is_some()
            || p.speech_task
                .as_ref()
                .is_some_and(|r| r.request == self.request)
        {
            result["cursorChanged"] = json!(p.speech_task != self.task);
            p.speech_task = self.task;
        }
        result
            .as_object_mut()
            .unwrap()
            .append(self.report.as_object_mut().unwrap());
        result["checkFrames"] = json!(
            self.seams
                .iter()
                .map(|&ms| p.rate().frame(ms, 1000))
                .collect::<Vec<_>>()
        );
        Ok(result)
    }
}
fn part_key(ctx: &str, key: &str) -> String {
    crate::memo::key(&format!("speech3|{ctx}|{key}"))
}
fn context(cfg: &Config, plan: &listen::Prepared) -> String {
    json!([
        cfg.base,
        cfg.model,
        cfg.protocol,
        plan.request.words,
        plan.request.language,
        plan.request.prompt
    ])
    .to_string()
}
fn transcribe(
    c: &Connection,
    plan: &listen::Prepared,
    cache: &Mutex<SpeechCache>,
    only: &Value,
    local: &Value,
    cached_only: bool,
    preceding: Option<&listen::Remainder>,
    pause: impl Fn() -> bool,
    progress: impl Fn(f64, &str) -> Result<()>,
) -> Result<Transcript> {
    let ctx = context(&c.cfg, plan);
    let reserved: std::collections::HashSet<usize> = if local.is_null() {
        Default::default()
    } else {
        serde_json::from_value(local.clone())?
    };
    let mut seams = vec![];
    let mut finished = 0;
    let mut issue = String::new();
    {
        let mut cache = cache.lock().unwrap();
        if cache.context != ctx {
            *cache = SpeechCache {
                context: ctx.clone(),
                ..Default::default()
            }
        }
    }
    let mut client = None;
    let mut words = vec![];
    let mut previous = 0;
    let mut requests = 0;
    let mut reused = 0;
    let clock = Instant::now();
    let same = preceding.filter(|r| r.request == plan.request);
    let resume = same.filter(|r| r.verify(plan));
    let indices = if only.is_null() {
        ensure!(
            same.is_none() || resume.is_some(),
            "声音或切片已变化，先查看新的转写范围并明确选择切片"
        );
        resume.map_or_else(
            || (0..plan.packets.len()).collect::<Vec<usize>>(),
            |r| r.pending.clone(),
        )
    } else {
        serde_json::from_value(only.clone()).context("请选择转写区间")?
    };
    ensure!(
        !indices.is_empty()
            && indices.iter().all(|&i| i < plan.packets.len())
            && indices.windows(2).all(|w| w[0] < w[1]),
        "请按时间顺序选择转写区间"
    );
    for (i, &which) in indices.iter().enumerate() {
        if i > 0 && pause() {
            issue = "已暂停，已完成的切片可直接复用".into();
            break;
        }
        let span = &plan.packets[which];
        let key = part_key(&ctx, &span.key);
        let label = format!(
            "转写 {} / {} · {:.1} – {:.1} 秒 · 已复用 {reused}",
            i + 1,
            indices.len(),
            span.from as f64 / 1000.,
            span.until as f64 / 1000.
        );
        let check = || progress(i as f64 / indices.len() as f64, &label);
        let step = || -> Result<Vec<crate::captiming::Word>> {
            check()?;
            let hit = cache
                .lock()
                .unwrap()
                .segments
                .get(&key)
                .cloned()
                .or_else(|| {
                    crate::memo::get(&key).and_then(|raw| serde_json::from_slice(&raw).ok())
                });
            if let Some(mut v) = hit {
                reused += 1;
                for w in &mut v {
                    w.shift(span.from)
                }
                return Ok(v);
            }
            ensure!(
                !cached_only && !reserved.contains(&which),
                "已复用的切片缓存失效。请重新确认范围，未追加发送"
            );
            let packet = plan.packet(which)?;
            check()?;
            if client.is_none() {
                client = Some(c.transport()?)
            }
            let data = form(client.as_ref().unwrap(), plan, &packet, check)?;
            let result = listen::align(&packet, &data)?;
            let mut relative = result.clone();
            for w in &mut relative {
                w.shift(-packet.from)
            }
            crate::memo::put(&key, &serde_json::to_vec(&relative)?);
            let mut state = cache.lock().unwrap();
            if state.context == ctx {
                if state.count + relative.len() > 90000 || state.segments.len() >= 3200 {
                    state.segments.clear();
                    state.count = 0
                }
                state.count += relative.len();
                state.segments.insert(key, relative);
            }
            requests += 1;
            Ok(result)
        };
        let next = match {
            let step = step;
            step()
        } {
            Ok(v) => v,
            Err(e) if i == 0 => return Err(e.context(format!("第 {} 段未完成", which + 1))),
            Err(e) => {
                issue = format!("第 {} 段暂停 · {e}", which + 1);
                break;
            }
        };
        let empty = next.is_empty();
        if let Some(at) = listen::append(&mut words, next, (span.from, previous)) {
            seams.push(at)
        }
        previous = if empty { 0 } else { span.until };
        finished += 1;
    }
    // When resuming, leave already committed words and subsequent manual
    // edits alone. Only overlap between two actual packets is eligible.
    let floor = resume
        .filter(|r| r.pending.first() == indices.first())
        .map_or(0, |r| r.finished_ms);
    if floor > plan.packets[indices[0]].from {
        let n = words.partition_point(|w| (w.start + w.end) / 2 < floor);
        words.drain(..n);
        if let Some(first) = words.first_mut() {
            if first.start < floor {
                first.start = floor;
                first.end = first.end.max(floor + 1)
            }
            seams.insert(0, first.start);
        }
    }
    // A cached-only or hand-picked subset must not discard other pending
    // packets. They stay in the document, never in the current upload.
    let mut pending = indices[finished..].to_vec();
    if let Some(old) = resume {
        pending.extend(
            old.pending
                .iter()
                .copied()
                .filter(|n| indices.binary_search(n).is_err()),
        );
        pending.sort_unstable();
    }
    let next = pending.first().copied();
    let remaining = pending.len();
    let task = next.map(|next| {
        let start = plan.packets[next].from;
        if next > indices[finished - 1] && previous > start {
            // Keep whole words and defer the unreliable trailing half of
            // a forced split to the next overlapping request.
            let mid = (start + previous) / 2;
            while words.last().is_some_and(|w| w.start >= mid) {
                words.pop();
            }
        }
        Arc::new(listen::Remainder {
            request: plan.request.clone(),
            pending,
            signature: plan.signature(),
            finished_ms: if let Some(old) = resume.filter(|r| r.pending.first() == Some(&next)) {
                old.finished_ms
            } else {
                words
                    .iter()
                    .rev()
                    .find(|w| w.start < start)
                    .map_or(floor, |w| w.end)
            },
        })
    });
    let _ = progress(0.99, "对齐词、断句与检查画面文字");
    let report = json!({"ms":clock.elapsed().as_millis(),"requests":requests,"reused":reused,"completed":finished,"remaining":remaining,"pause":if remaining>0 && issue.is_empty(){"已处理所选范围"}else{&issue},
        "pendingMs":next.map(|i|plan.packets[i].from),"throughMs":plan.packets[indices[finished-1]].until});
    Ok(Transcript {
        request: plan.request.clone(),
        stamp: plan.stamp,
        task,
        words,
        seams,
        report,
    })
}
// CLI networking is explicit and uses only the requested endpoint. No
// environment variables, application credentials or model defaults are read.
pub fn cli(p: &mut Project, v: &Value, secret: &str, voice: bool) -> Result<Value> {
    let conn=Connection::default().with(&json!({"config":Config{
 base:text(v,"base")?,model:text(v,"model")?,protocol:v["protocol"].as_str().unwrap_or("chat").to_string(),vision:false,stream:false,remember:false},"secret":secret}))?;
    ensure!(!conn.cfg.model.is_empty(), "请填写模型 ID");
    if voice {
        let plan = listen::prepare(p, serde_json::from_value(v["request"].clone())?, |_, _| {
            Ok(())
        })?;
        let result = transcribe(
            &conn,
            &plan,
            &Mutex::default(),
            &v["packets"],
            &v["local"],
            v["cachedOnly"] == true,
            p.speech_task.as_deref(),
            || false,
            |_, _| Ok(()),
        )?;
        ensure!(
            result.report["remaining"] == 0
                || v["partial"] == true
                || v["packets"]
                    .as_array()
                    .is_some_and(|s| result.report["completed"] == s.len()),
            "转写中断，已缓存已完成切片 · {}",
            result.report["pause"]
        );
        result.install(p)
    } else {
        let plan = ml::plan(p, &serde_json::from_value(v["request"].clone())?)?;
        translate(&plan, p, Some(&conn), |_, _| Ok(()))
    }
}

fn adapter(cfg: &Config) -> String {
    format!("{}\n{}", cfg.base, cfg.model)
}
impl Assistant {
    pub fn dub_plan(&self, p: &Project, v: &Value) -> Result<crate::dub::Plan> {
        let config: Config =
            serde_json::from_value(self.language_info(&json!({}))?["tts"]["config"].clone())?;
        crate::dub::plan(
            p,
            &serde_json::from_value(v["request"].clone())?,
            &adapter(&config),
        )
    }
    pub fn dub_build(
        &self,
        p: &mut Project,
        plan: crate::dub::Plan,
        v: &Value,
        dir: &std::path::Path,
        progress: impl Fn(f64, &str) -> Result<()>,
    ) -> Result<Value> {
        let c = if plan.need_api() {
            Some(self.approved(v, "tts")?)
        } else {
            None
        };
        produce(p, plan, c.as_ref(), dir, progress)
    }
}
fn produce(
    p: &mut Project,
    plan: crate::dub::Plan,
    c: Option<&Connection>,
    dir: &std::path::Path,
    progress: impl Fn(f64, &str) -> Result<()>,
) -> Result<Value> {
    let client = c.map(Connection::transport).transpose()?;
    let previous = std::cell::Cell::new(0.);
    crate::dub::build(
        p,
        plan,
        dir,
        |voice, input| {
            let client = client.as_ref().context("请先连接配音服务")?;
            let data = serde_json::to_vec(
                &json!({"model":client.credentials.cfg.model,"voice":voice,"input":input,"response_format":"wav"}),
            )?;
            let mut wave = vec![];
            client.post(
                Some(&data),
                "/audio/speech",
                "application/json",
                || progress(previous.get(), "等待语音服务"),
                |bytes| {
                    wave.extend_from_slice(bytes);
                    Ok(())
                },
            )?;
            crate::soundstage::speech_reply(&wave)
        },
        |r, s| {
            previous.set(r);
            progress(r, s)
        },
    )
}
pub fn dub_cli(
    p: &mut Project,
    v: &Value,
    out: Option<&std::path::Path>,
    key: impl FnOnce() -> Result<String>,
) -> Result<Value> {
    ensure!(
        v.get("secret").is_none() && v.get("key").is_none(),
        "密钥仅支持标准输入"
    );
    let cfg = Config {
        base: v["base"].as_str().unwrap_or("").to_string(),
        model: v["model"].as_str().unwrap_or("").to_string(),
        protocol: "chat".into(),
        vision: false,
        stream: false,
        remember: false,
    };
    let r: crate::dub::Request = serde_json::from_value(v["request"].clone())?;
    let plan = crate::dub::plan(p, &r, &adapter(&cfg))?;
    let Some(out) = out else {
        return Ok(plan.summary(p));
    };
    let conn = if plan.need_api() {
        ensure!(!cfg.model.is_empty(), "请设置独立的配音模型");
        let k = key()?;
        Some(Connection::default().with(&json!({"config":cfg,"secret":k.trim()}))?)
    } else {
        None
    };
    produce(p, plan, conn.as_ref(), out, |_, _| Ok(()))
}
