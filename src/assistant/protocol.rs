//! Two wire formats, one private turn. Tool ids and (where required) opaque
//! reasoning items live only until the end of this turn.
use super::connection::Connection;
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Default)]
pub(super) struct Usage {
    pub input: u64,
    pub output: u64,
}
impl Usage {
    pub fn add(&mut self, other: &Usage) {
        self.input += other.input;
        self.output += other.output
    }
    fn from(v: &Value) -> Self {
        let n = |a: &str, b: &str| v[a].as_u64().or_else(|| v[b].as_u64()).unwrap_or(0);
        Self {
            input: n("input_tokens", "prompt_tokens"),
            output: n("output_tokens", "completion_tokens"),
        }
    }
}
pub(super) struct Call {
    pub id: String,
    pub name: String,
    pub args: Value,
}
pub(super) struct Answer {
    pub calls: Vec<Call>,
    pub text: String,
    pub usage: Usage,
}
pub(super) struct Dialog {
    responses: bool,
    sys: String,
    input: Vec<Value>,
    tools: Vec<Value>,
}
impl Dialog {
    fn adapt(responses: bool, mut tools: Vec<Value>) -> Vec<Value> {
        for f in &mut tools {
            if responses {
                f["type"] = "function".into();
                f["strict"] = false.into()
            } else {
                *f = json!({"type":"function","function":f})
            }
        }
        tools
    }
    pub fn new(responses: bool, sys: &str, tools: Vec<Value>) -> Self {
        let mut input = vec![];
        if !responses {
            input.push(json!({"role":"system","content":sys}))
        }
        Self {
            responses,
            sys: sys.to_owned(),
            input,
            tools: Self::adapt(responses, tools),
        }
    }
    pub fn refresh(&mut self, tools: Vec<Value>) {
        self.tools = Self::adapt(self.responses, tools);
    }
    pub fn offers(&self, name: &str) -> bool {
        self.tools
            .iter()
            .any(|v| v["name"] == name || v["function"]["name"] == name)
    }
    pub fn user(&mut self, text: String, images: Vec<(String, String)>) {
        if images.is_empty() {
            self.input.push(json!({"role":"user","content":text}));
            return;
        }
        let label =
            |s: String| json!({"type":if self.responses{"input_text"}else{"text"},"text":s});
        // Tools can inspect the very frame the user already attached.
        // Match actual encoded bytes, never just time or a stale object id.
        // A repeated view still receives its own title and coordinate scope.
        let mut parts = vec![label(text)];
        for (title, url) in images {
            let earlier = self
                .input
                .iter()
                .filter(|m| m["role"] == "user")
                .filter_map(|m| m["content"].as_array())
                .flatten()
                .chain(parts.iter())
                .filter_map(|p| {
                    p["image_url"]
                        .as_str()
                        .or_else(|| p["image_url"]["url"].as_str())
                })
                .position(|s| s == url);
            if let Some(i) = earlier {
                parts.push(label(format!(
                    "{title} · 像素与本轮第 {} 张图片一致，沿用该图。",
                    i + 1
                )));
                continue;
            }
            parts.push(label(title));
            // Move, rather than serialize and clone, the full data URI.
            let mut item = if self.responses {
                json!({"type":"input_image"})
            } else {
                json!({"type":"image_url","image_url":{}})
            };
            if self.responses {
                item["image_url"] = Value::String(url)
            } else {
                item["image_url"]["url"] = Value::String(url)
            }
            parts.push(item);
        }
        let mut message = json!({"role":"user"});
        message["content"] = Value::Array(parts);
        self.input.push(message)
    }
    pub fn result(&mut self, id: &str, output: &Value) {
        let data = output.to_string();
        self.input.push(if self.responses {
            json!({"type":"function_call_output","call_id":id,"output":data})
        } else {
            json!({"role":"tool","tool_call_id":id,"content":data})
        });
    }
    fn body(&self, c: &Connection, last: bool) -> Result<Vec<u8>> {
        // Encode borrowed inputs directly. Large data URLs and replayed
        // function results never need another JSON tree for transmission.
        use serde::ser::{SerializeMap, Serializer};
        let mut b = Vec::with_capacity(4096);
        let mut writer = serde_json::Serializer::new(&mut b);
        let mut request = writer.serialize_map(None)?;
        request.serialize_entry("model", &c.cfg.model)?;
        request.serialize_entry("stream", &c.cfg.stream)?;
        if !last && !self.tools.is_empty() {
            request.serialize_entry("tools", &self.tools)?
        }
        if self.responses {
            request.serialize_entry("instructions", &self.sys)?;
            request.serialize_entry("input", &self.input)?;
            request.serialize_entry("store", &false)?;
            request.serialize_entry("include", &["reasoning.encrypted_content"])?;
            request.serialize_entry("max_output_tokens", &2400)?;
        } else {
            request.serialize_entry("messages", &self.input)?;
            request.serialize_entry("max_tokens", &1500)?;
            if c.cfg.stream {
                request.serialize_entry("stream_options", &json!({"include_usage":true}))?
            }
        }
        request.end()?;
        ensure!(
            b.len() < 6 * 1024 * 1024,
            "本轮图片过多，请用框选或缩短范围"
        );
        Ok(b)
    }
    pub fn ask(
        &mut self,
        c: &super::connection::Transport,
        last: bool,
        check: impl Fn() -> Result<()>,
        progress: impl Fn(usize),
    ) -> Result<Answer> {
        let mut parser = Events::default();
        let data = self.body(c.credentials, last)?;
        c.request(Some(&data), check, |b| {
            parser.feed(b)?;
            progress(parser.n);
            Ok(())
        })?;
        self.ingest(parser.finish()?)
    }
    fn ingest(&mut self, data: Value) -> Result<Answer> {
        ensure!(
            data["error"].is_null(),
            "服务拒绝了请求，请检查模型权限与工具、图像支持"
        );
        let mut calls = vec![];
        let mut text = String::new();
        let mut take = |id: &Value, f: &Value| -> Result<()> {
            let id = id.as_str().context("工具调用缺少 ID")?.to_owned();
            ensure!(
                calls.len() < 12 && !id.is_empty(),
                "一次工具调用过多或缺少 ID"
            );
            let args = if let Some(s) = f["arguments"].as_str() {
                serde_json::from_str(s).unwrap_or(Value::Null)
            } else {
                f["arguments"].clone()
            };
            calls.push(Call {
                id,
                name: f["name"].as_str().context("缺少工具名称")?.to_owned(),
                args,
            });
            Ok(())
        };
        if self.responses {
            ensure!(
                data["status"] == "completed",
                "回复没有完整结束，请缩短任务或重试"
            );
            for o in data["output"]
                .as_array()
                .context("没有收到 Responses 输出，请检查协议")?
            {
                match o["type"].as_str().unwrap_or("") {
                    "function_call" => take(&o["call_id"], o)?,
                    "message" => {
                        for part in o["content"].as_array().into_iter().flatten() {
                            if part["type"] == "output_text" {
                                text.push_str(part["text"].as_str().unwrap_or_default());
                            }
                        }
                    }
                    "reasoning" => {}
                    _ => continue,
                }
                self.input.push(o.clone());
            }
        } else {
            let choice = &data["choices"][0];
            ensure!(
                !matches!(
                    choice["finish_reason"].as_str(),
                    Some("length" | "content_filter" | "error")
                ),
                "模型输出被截断，草稿未写入。请缩短任务或重试"
            );
            let msg = &choice["message"];
            text = msg["content"].as_str().unwrap_or("").to_owned();
            for tool in msg["tool_calls"].as_array().into_iter().flatten() {
                take(&tool["id"], &tool["function"])?;
            }
            if !calls.is_empty() {
                let mut replay = json!({"role":"assistant","content":msg["content"],"tool_calls":msg["tool_calls"]});
                if msg["reasoning_content"].is_string() {
                    replay["reasoning_content"] = msg["reasoning_content"].clone();
                }
                self.input.push(replay);
            }
        }
        // Never surface thought traces of reasoning models in chat, logs or projects.
        if let Some((_, after)) = text.rsplit_once("</think>") {
            text = after.to_owned();
        }
        if text.contains("<think>") {
            text.clear()
        }
        ensure!(
            !text.trim().is_empty() || !calls.is_empty(),
            "未收到有效回复，请确认模型支持所选协议和工具调用"
        );
        Ok(Answer {
            calls,
            text: text.trim().chars().take(1600).collect(),
            usage: Usage::from(&data["usage"]),
        })
    }
}

#[derive(Default)]
struct Fragments {
    id: String,
    name: String,
    args: String,
}
#[derive(Default)]
struct Events {
    pending: Vec<u8>,
    data: Vec<u8>,
    sse: bool,
    done: bool,
    reason: Option<String>,
    reply: Option<Value>,
    text: String,
    thought: String,
    calls: BTreeMap<u64, Fragments>,
    usage: Value,
    n: usize,
}
impl Events {
    fn feed(&mut self, b: &[u8]) -> Result<()> {
        self.pending.extend_from_slice(b);
        if !self.sse
            && self
                .pending
                .iter()
                .find(|b| !b.is_ascii_whitespace())
                .is_some_and(|b| *b == b'{')
        {
            return Ok(());
        }
        while let Some(i) = self.pending.iter().position(|b| *b == b'\n') {
            let mut line: Vec<_> = self.pending.drain(..=i).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.is_empty() {
                self.flush()?;
            } else if let Some(v) = line.strip_prefix(b"data:") {
                self.sse = true;
                if !self.data.is_empty() {
                    self.data.push(b'\n');
                }
                self.data.extend_from_slice(v);
            }
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        if self.data.is_empty() {
            return Ok(());
        }
        let line = std::mem::take(&mut self.data);
        let s = std::str::from_utf8(&line)
            .map_err(|_| anyhow!("模型返回了损坏的字符"))?
            .trim();
        if s == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let ev: Value =
            serde_json::from_str(s).map_err(|_| anyhow!("无法解析模型流，请关闭流式模式重试"))?;
        self.n += 1;
        ensure!(ev["error"].is_null(), "服务在生成中断开，已保留原草稿");
        match ev["type"].as_str() {
            Some("response.completed") => self.reply = Some(ev["response"].clone()),
            Some("response.failed" | "error" | "response.incomplete") => {
                bail!("服务未完成请求，请检查模型或缩短指令")
            }
            Some(_) => {}
            None => {
                if ev["usage"].is_object() {
                    self.usage = ev["usage"].clone();
                }
                let c = &ev["choices"][0];
                let d = &c["delta"];
                if let Some(r) = c["finish_reason"].as_str() {
                    self.reason = Some(r.to_owned())
                }
                self.text.push_str(d["content"].as_str().unwrap_or(""));
                self.thought
                    .push_str(d["reasoning_content"].as_str().unwrap_or(""));
                for t in d["tool_calls"].as_array().into_iter().flatten() {
                    let q = self
                        .calls
                        .entry(t["index"].as_u64().unwrap_or(0))
                        .or_default();
                    if let Some(id) = t["id"].as_str() {
                        q.id = id.into();
                    }
                    q.name
                        .push_str(t["function"]["name"].as_str().unwrap_or(""));
                    q.args
                        .push_str(t["function"]["arguments"].as_str().unwrap_or(""));
                }
            }
        }
        Ok(())
    }
    fn finish(mut self) -> Result<Value> {
        if !self.sse {
            return serde_json::from_slice(&self.pending)
                .map_err(|_| anyhow!("服务未返回可读 JSON，请检查地址或协议"));
        }
        self.feed(b"\n\n")?;
        if let Some(v) = self.reply {
            return Ok(v);
        }
        ensure!(
            self.done && self.reason.is_some(),
            "流式回复意外中断，未执行残缺指令，可重试"
        );
        let calls:Vec<_>=self.calls.into_values().map(|f|json!({"id":f.id,"type":"function","function":{"name":f.name,"arguments":f.args}})).collect();
        let mut m = json!({"role":"assistant","content":self.text,"tool_calls":calls});
        if !self.thought.is_empty() {
            m["reasoning_content"] = self.thought.into()
        }
        Ok(json!({"choices":[{"finish_reason":self.reason,"message":m}],"usage":self.usage}))
    }
}
