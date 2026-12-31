//! The one outbound boundary of the in-app assistant. No cookies, redirects or
//! certificate exceptions. Secrets never return through the WebView bridge.
use anyhow::{Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    ffi::c_void,
    fs,
    ptr::{null, null_mut},
    sync::Arc,
};
use url::Url;
use windows::{
    Win32::{
        Foundation::{HLOCAL, LocalFree},
        Networking::WinHttp::*,
        Security::Cryptography::*,
    },
    core::{HSTRING, PCWSTR, w},
};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Config {
    pub base: String,
    pub model: String,
    pub protocol: String,
    pub vision: bool,
    pub stream: bool,
    pub remember: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            base: "https://hub.betterzai.com/v1".into(),
            model: "kimi-k3.2-flash".into(),
            protocol: "chat".into(),
            vision: true,
            stream: false,
            remember: false,
        }
    }
}
impl Config {
    pub fn parse(v: &Value) -> Result<Self> {
        let mut c: Self =
            serde_json::from_value(v["config"].clone()).map_err(|_| anyhow!("请检查连接设置"))?;
        ensure!(
            matches!(c.protocol.as_str(), "chat" | "responses"),
            "请选择兼容协议"
        );
        c.model = c.model.trim().to_string();
        ensure!(
            c.model.len() <= 180
                && !c.model.contains(char::is_control)
                && !c.model.starts_with("sk-"),
            "请填写模型 ID"
        );
        let base = c.base.trim().trim_end_matches('/');
        let base = [
            "/audio/transcriptions",
            "/audio/speech",
            "/chat/completions",
            "/responses",
            "/models",
        ]
        .iter()
        .find_map(|s| base.strip_suffix(s))
        .unwrap_or(base);
        let uri = Url::parse(base).map_err(|_| anyhow!("请填写完整的 HTTPS 服务地址"))?;
        ensure!(
            uri.username().is_empty()
                && uri.password().is_none()
                && uri.host_str().is_some()
                && uri.query().is_none()
                && uri.fragment().is_none()
                && !base.contains('\\')
                && !base.contains("sk-")
                && !base.contains(char::is_whitespace)
                && base.len() < 1024,
            "服务地址中不能有凭据、空格或查询参数"
        );
        ensure!(
            uri.scheme() == "https"
                || uri.scheme() == "http"
                    && matches!(uri.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")),
            "仅支持 HTTPS 或本机回环调试"
        );
        c.base = uri.as_str().trim_end_matches('/').to_owned();
        if uri.path() == "/" {
            c.base.push_str("/v1");
        }
        Ok(c)
    }
    pub fn responses(&self) -> bool {
        self.protocol == "responses"
    }
}
// The salt binds a remembered key to the complete endpoint, including any
// gateway path. A changed address always requires a fresh key.
pub(crate) fn crypt(input: &[u8], base: &str, seal: bool) -> Result<Vec<u8>> {
    let context = format!("Frameweft.Agent/v1|{base}");
    let blob = |v: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: v.len() as _,
        pbData: v.as_ptr().cast_mut(),
    };
    let entropy = blob(context.as_bytes());
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if seal {
            CryptProtectData(
                &blob(input),
                PCWSTR::null(),
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &blob(input),
                None,
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        }
        .map_err(|_| anyhow!("当前 Windows 账户无法保护或读取密钥，请重新输入"))?;
        let bytes = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let v = bytes.to_vec();
        clear(bytes);
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        Ok(v)
    }
}
fn clear<T: Default + Copy>(v: &mut [T]) {
    for x in v {
        unsafe { std::ptr::write_volatile(x, T::default()) }
    }
}
struct Secret(Vec<u8>);
impl Drop for Secret {
    fn drop(&mut self) {
        clear(&mut self.0)
    }
}
#[derive(Clone, Default)]
pub(super) struct Connection {
    pub cfg: Config,
    key: Option<Arc<Secret>>,
}
pub(super) fn location() -> std::path::PathBuf {
    crate::proxy::home().join("assistant.dat")
}
impl Connection {
    pub fn info(&self) -> Value {
        json!({"config":self.cfg,"ready":self.key.is_some()})
    }
    pub fn load() -> Result<Self> {
        Self::load_at(&location())
    }
    pub fn load_at(path: &std::path::Path) -> Result<Self> {
        let file = fs::read(path)?;
        ensure!(file.len() >= 4, "配置不完整");
        let end = 4 + u32::from_le_bytes(file[..4].try_into().unwrap()) as usize;
        let cfg = Config::parse(
            &json!({"config":serde_json::from_slice::<Value>(file.get(4..end).unwrap_or_default())?}),
        )?;
        let key = if cfg.remember {
            Some(Arc::new(Secret(crypt(&file[end..], &cfg.base, false)?)))
        } else {
            None
        };
        Ok(Self { cfg, key })
    }
    pub fn save(&self) -> Result<()> {
        self.save_at(&location())
    }
    pub fn save_at(&self, path: &std::path::Path) -> Result<()> {
        ensure!(!self.cfg.model.is_empty(), "请选择或输入模型 ID");
        let header = serde_json::to_vec(&self.cfg)?;
        let mut file = (header.len() as u32).to_le_bytes().to_vec();
        file.extend(header);
        if self.cfg.remember {
            file.extend(crypt(self.secret()?.as_bytes(), &self.cfg.base, true)?);
        }
        crate::model::atomic(path, &file)
    }
    pub fn with(&self, v: &Value) -> Result<Self> {
        let cfg = Config::parse(v)?;
        let s = v["secret"].as_str().unwrap_or("").trim();
        let key = if !s.is_empty() {
            ensure!(
                s.len() <= 4096 && s.bytes().all(|b| b.is_ascii_graphic()),
                "密钥包含空格或不支持的字符"
            );
            Some(Arc::new(Secret(s.as_bytes().to_vec())))
        } else {
            ensure!(
                self.cfg.base == cfg.base || self.key.is_none(),
                "服务地址已改变，请为此地址重新填写密钥"
            );
            self.key.clone()
        };
        ensure!(key.is_some(), "请填写 API Key");
        Ok(Self { cfg, key })
    }
    fn secret(&self) -> Result<&str> {
        let k = self
            .key
            .as_ref()
            .ok_or_else(|| anyhow!("请先连接大模型服务"))?;
        std::str::from_utf8(&k.0).map_err(|_| anyhow!("请重新填写 API Key"))
    }
    pub fn models(&self) -> Result<Value> {
        let mut body = vec![];
        self.transport()?.request(
            None,
            || Ok(()),
            |b| {
                body.extend_from_slice(b);
                Ok(())
            },
        )?;
        let data: Value = serde_json::from_slice(&body)
            .map_err(|_| anyhow!("该服务未提供兼容的列表，请手填模型 ID"))?;
        let ids: Vec<_> = data["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row["id"].as_str())
            .filter(|s| !s.starts_with("sk-") && s.len() < 180)
            .take(600)
            .collect();
        ensure!(!ids.is_empty(), "列表为空，仍可手填模型 ID");
        Ok(json!(ids))
    }
    // A connection belongs to one foreground operation and its worker
    // thread. Keep the TLS and transport session alive across tool calls.
    pub fn transport(&self) -> Result<Transport<'_>> {
        let url = Url::parse(&self.cfg.base)?;
        let host = HSTRING::from(url.host_str().unwrap().trim_matches(['[', ']']));
        let tls = url.scheme() == "https";
        unsafe {
            let session = Handle::new(WinHttpOpen(
                &HSTRING::from(concat!("Frameweft/", env!("CARGO_PKG_VERSION"))),
                if tls {
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
                } else {
                    WINHTTP_ACCESS_TYPE_NO_PROXY
                },
                None,
                None,
                0,
            ))?;
            WinHttpSetTimeouts(session.0, 5000, 8500, 15000, 45000).map_err(io)?;
            let conn = Handle::new(WinHttpConnect(
                session.0,
                &host,
                url.port_or_known_default().unwrap(),
                0,
            ))?;

            Ok(Transport {
                credentials: self,
                peer: conn,
                _session: session,
            })
        }
    }
}
pub(super) struct Transport<'a> {
    pub credentials: &'a Connection,
    peer: Handle,
    _session: Handle,
}
impl Transport<'_> {
    pub fn request(
        &self,
        body: Option<&[u8]>,
        check: impl Fn() -> Result<()>,
        chunk: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let cfg = &self.credentials.cfg;
        let suffix = if body.is_none() {
            "/models"
        } else if cfg.responses() {
            "/responses"
        } else {
            "/chat/completions"
        };
        self.post(body, suffix, "application/json", check, chunk)
    }
    pub(super) fn post(
        &self,
        body: Option<&[u8]>,
        suffix: &str,
        content_type: &str,
        check: impl Fn() -> Result<()>,
        mut chunk: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let cfg = &self.credentials.cfg;
        let url = Url::parse(&(cfg.base.clone() + suffix))?;
        let path = HSTRING::from(url.path());
        let method = if body.is_some() {
            w!("POST")
        } else {
            w!("GET")
        };
        let body = body.unwrap_or(&[]);
        let n = body.len() as u32;
        let tls = url.scheme() == "https";
        let mut buf = [0u8; 16384];
        let mut size = 0;
        let key = self.credentials.secret()?;
        check()?;
        unsafe {
            let req = Handle::new(WinHttpOpenRequest(
                self.peer.0,
                method,
                &path,
                None,
                None,
                null(),
                if tls {
                    WINHTTP_FLAG_SECURE
                } else {
                    WINHTTP_OPEN_REQUEST_FLAGS(0)
                },
            ))?;
            WinHttpSetOption(
                Some(req.0),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes()),
            )
            .map_err(io)?;
            WinHttpSetOption(
                Some(req.0),
                WINHTTP_OPTION_DISABLE_FEATURE,
                Some(&(WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS).to_ne_bytes()),
            )
            .map_err(io)?;
            check()?;
            let mut headers: Vec<u16> =
                format!("Content-Type: {content_type}\r\nAuthorization: Bearer ")
                    .encode_utf16()
                    .chain(key.encode_utf16())
                    .chain("\r\n".encode_utf16())
                    .collect();
            let sent = WinHttpSendRequest(
                req.0,
                Some(&headers),
                (!body.is_empty()).then_some(body.as_ptr().cast()),
                n,
                n,
                0,
            );
            clear(&mut headers);
            sent.map_err(io)?;
            WinHttpReceiveResponse(req.0, null_mut()).map_err(io)?;
            let mut code: u32 = 0;
            let mut len = 4;
            WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                None,
                Some((&mut code as *mut u32).cast()),
                &mut len,
                null_mut(),
            )
            .map_err(io)?;
            match code {
                200..=299 => {}
                300..=399 => bail!("服务要求跳转，已阻止。请直接填写最终 API 地址"),
                401 | 403 => bail!("密钥无效或没有模型权限，请检查服务和密钥（{code}）"),
                404 => bail!("找不到接口或模型，请核对服务地址、协议和模型 ID（404）"),
                429 => bail!("服务限流或额度不足，请稍后重试（429）"),
                400 | 422 if suffix == "/audio/speech" => {
                    bail!("配音接口拒绝了请求（{code}），请确认语音模型、音色和 WAV 输出支持")
                }
                400 | 422 if suffix == "/audio/transcriptions" => bail!(
                    "转写接口未接受参数（{code}）。检查模型名称、语言，或关闭词时间与专名提示再试"
                ),
                400 | 422 => bail!(
                    "服务未接受参数（{code}）。请确认模型支持工具调用，或关闭图像和流式模式重试"
                ),
                _ => bail!("模型服务暂时无法响应（HTTP {code}），请稍后重试"),
            }
            let mut all = vec![];
            loop {
                check()?;
                let mut got = 0;
                WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as _, &mut got)
                    .map_err(io)?;
                if got == 0 {
                    break;
                }
                check()?;
                let b = &buf[..got as usize];
                size += b.len();
                ensure!(
                    size < if suffix == "/audio/speech" {
                        24 * 1024 * 1024
                    } else {
                        8 * 1024 * 1024
                    },
                    "服务响应超出上限，请缩短输入"
                );
                // No server error bodies, headers or reflected credentials in diagnostics.
                if key.len() >= 8 {
                    all.extend_from_slice(b);
                    ensure!(
                        !all.windows(key.len()).any(|w| w == key.as_bytes()),
                        "响应包含敏感信息，已中止"
                    );
                    all.drain(..all.len().saturating_sub(key.len() - 1));
                }
                chunk(b)?;
            }
        }
        Ok(())
    }
}
fn io(e: windows::core::Error) -> anyhow::Error {
    match e.code().0 & 65535 {
        12002 => anyhow!("服务响应超时，草稿已保留，可重试"),
        12175 => anyhow!("无法验证服务证书，连接已终止"),
        _ => anyhow!("无法连接模型服务，请检查网络和 API 地址"),
    }
}
struct Handle(*mut c_void);
impl Handle {
    fn new(h: *mut c_void) -> Result<Self> {
        ensure!(!h.is_null(), "网络连接初始化失败");
        Ok(Self(h))
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}
