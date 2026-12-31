use crate::model::*;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    path::Path,
    time::Duration,
};
fn timestamp(s: &str, fps: crate::clock::Rate) -> Option<i64> {
    let clean = s.split_whitespace().next()?.replace(',', ".");
    let mut a = clean.split(':').rev();
    let value = a.next()?;
    let (s, fraction) = value.split_once('.').unwrap_or((value, ""));
    let hms = a
        .next()?
        .parse::<i64>()
        .ok()?
        .checked_mul(60)?
        .checked_add(s.parse().ok()?)?
        .checked_add(
            a.next()
                .unwrap_or("0")
                .parse::<i64>()
                .ok()?
                .checked_mul(3600)?,
        )?;
    let sub = format!("{:0<6}", fraction.chars().take(6).collect::<String>())
        .parse::<i64>()
        .ok()?;
    Some(fps.frame(hms.checked_mul(1000000)?.checked_add(sub)?, 1000000))
}
fn clock(f: i64, fps: crate::clock::Rate, vtt: bool) -> String {
    let t = fps.ticks(f, 1000);
    format!(
        "{:02}:{:02}:{:02}{}{:03}",
        t / 3600000,
        (t / 60000) % 60,
        (t / 1000) % 60,
        if vtt { '.' } else { ',' },
        t % 1000
    )
}
pub fn captions(p: &mut Project, path: &Path) -> Result<usize> {
    let data = fs::read_to_string(path)
        .context("请使用 UTF-8 编码字幕")?
        .replace("\r\n", "\n");
    let mut n = p.clips.iter().filter(|c| c.kind == "caption").count();
    let mut count = 0;
    let first = p.clips.len();
    for block in data.split("\n\n") {
        let mut lines = block.lines();
        if let Some((a, b)) = lines.find_map(|s| s.split_once("-->")) {
            let t = timestamp(a, p.rate()).context("字幕开始时间错误")?;
            let to = timestamp(b, p.rate()).context("字幕结束时间错误")?;
            let text = lines.collect::<Vec<_>>().join("\n");
            ensure!(to > t, "字幕结束时间需晚于起点");
            let mut c = p.title("caption", &text, t, to - t);
            n += 1;
            c.param = format!("sub_{n:03}");
            while p.clips.iter().any(|v| v.param == c.param) {
                n += 1;
                c.param = format!("sub_{n:03}")
            }
            crate::captiming::script(&mut c);
            p.push(c);
            count += 1;
        }
    }
    ensure!(count > 0, "找不到有效 SRT / VTT 字幕");
    crate::dialogue::link_existing(p, first)?;
    Ok(count)
}
pub fn subtitle(p: &Project, path: &Path) -> Result<()> {
    subtitles(p, path, None)
}
pub fn subtitles(p: &Project, path: &Path, lang: Option<&str>) -> Result<()> {
    p.protect(path)?;
    ensure!(
        matches!(ext(path).as_str(), "srt" | "vtt"),
        "请选择 .srt 或 .vtt"
    );
    let vtt = ext(path) == "vtt";
    let mut out = if vtt {
        "WEBVTT\n\n".to_string()
    } else {
        String::new()
    };
    let mut cc = p
        .clips
        .iter()
        .filter(|c| {
            c.kind == "caption"
                && (!c.hidden
                    || c.script
                        .as_ref()
                        .is_some_and(|s| s.transcript && !s.overlap))
        })
        .collect::<Vec<_>>();
    ensure!(!cc.is_empty(), "没有可导出的字幕");
    cc.sort_by_key(|c| c.start);
    for (i, c) in cc.iter().enumerate() {
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            clock(c.start, p.rate(), vtt),
            clock(c.end(), p.rate(), vtt),
            {
                let value = lang
                    .and_then(|l| crate::multilingual::value(p, c, l))
                    .unwrap_or(&c.text);
                if crate::compose::enabled(c) || lang.is_some() {
                    let mut sample = (*c).clone();
                    if let Some(locale) = lang {
                        crate::compose::language(&mut sample, locale)
                    }
                    crate::compose::wrap(&sample, value)
                } else {
                    value.to_owned()
                }
            }
        ));
    }
    atomic(path, out.as_bytes())
}
pub use crate::template::{fields as params, variant};
pub fn csv_in(path: &Path) -> Result<Vec<Map>> {
    let mut r = csv::Reader::from_path(path)?;
    ensure!(
        r.headers()?.iter().any(|k| k == "name"),
        "CSV 首行需要 name 列"
    );
    let mut out = vec![];
    for row in r.deserialize::<Map>() {
        out.push(row?)
    }
    ensure!(!out.is_empty(), "版本表为空");
    Ok(out)
}
pub fn csv_out(p: &Project, path: &Path) -> Result<()> {
    p.protect(path)?;
    if ext(path) == "json" {
        return atomic(
            path,
            &serde_json::to_vec_pretty(&crate::template::portable(p, path))?,
        );
    }
    ensure!(ext(path) == "csv", "请选择 CSV 或 JSON 文件");
    let pairs = params(p);
    ensure!(!pairs.is_empty(), "请先为文字或配音设置参数名");
    let mut w = csv::Writer::from_writer(vec![0xef, 0xbb, 0xbf]);
    w.write_record(std::iter::once("name").chain(pairs.keys().map(String::as_str)))?;
    let rows = crate::template::portable(p, path);
    for row in rows {
        w.write_record(
            std::iter::once(row.get("name").map(String::as_str).unwrap_or("版本"))
                .chain(pairs.iter().map(|(k, v)| row.get(k).unwrap_or(v).as_str())),
        )?
    }
    atomic(path, &w.into_inner()?)
}
/// Explicit opt-in. The host is fixed to IPv4 loopback. Send only user-assigned
/// text parameters, never media data, paths, project names or audio.
pub fn translate(p: &Project, language: &str, model: &str) -> Result<Map> {
    ensure!(
        !model.trim().is_empty() && !language.trim().is_empty(),
        "需要语言和本机模型名"
    );
    let words: Map = p
        .clips
        .iter()
        .filter(|c| crate::template::input(c) == "text" && !c.param.is_empty())
        .map(|c| (c.param.clone(), c.text.clone()))
        .collect();
    ensure!(!words.is_empty(), "请先为文字设置参数名");
    let mut sock = TcpStream::connect_timeout(
        &SocketAddrV4::new(Ipv4Addr::LOCALHOST, 11434).into(),
        Duration::from_secs(3),
    )
    .context("本机 Ollama 未运行，请使用 CSV 或手填译文")?;
    sock.set_read_timeout(Some(Duration::from_secs(150)))?;
    let body=json!({"model":model,"stream":false,"format":"json","prompt":format!("Translate only the string values of this JSON object to {language}. Return a JSON object with identical keys. Preserve newlines. Source: {}",json!(words))}).to_string();
    write!(
        sock,
        "POST /api/generate HTTP/1.0\r\nHost: 127.0.0.1:11434\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        body.len(),
        body
    )?;
    let mut buf = String::new();
    sock.take(4_000_000).read_to_string(&mut buf)?;
    let (head, data) = buf.split_once("\r\n\r\n").context("本机模型响应不完整")?;
    if !head.lines().next().unwrap_or("").contains(" 200 ") {
        bail!(
            "模型调用失败，请确认已在本机安装 {} · {}",
            model,
            data.chars().take(150).collect::<String>()
        )
    }
    let resp: Value = serde_json::from_str(data)?;
    let mut row: Map =
        serde_json::from_str(&text(&resp, "response")?).context("模型未返回格式正确的版本表")?;
    ensure!(
        words.keys().all(|k| row.contains_key(k)),
        "模型漏译部分文字，请重试"
    );
    row.retain(|k, _| words.contains_key(k));
    row.insert("name".into(), language.into());
    Ok(row)
}
