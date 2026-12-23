//! 2026-12-23: the 测试 button of an MCP server reached by URL. Speaks
//! Streamable HTTP (2025-06-18): every message is a POST, answered with JSON
//! or a stream of events, and the session is given up with a DELETE.
//!
//! The headers hold the user's keys. They go to the origin the user filled in
//! and nowhere else, and are masked in all that is shown; the URL, which can
//! hold one too, is shown by its host only.

use std::error::Error;
use std::io::ErrorKind;
use std::time::Duration;

use aeroric_protocol::packs::{PackServer, ServerTest, TestStage};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, CONTENT_TYPE, LOCATION};
use reqwest::{Client, Method, NoProxy, Proxy, Response};
use serde_json::{json, Value};
use tokio::sync::watch;
use tokio::time::{timeout, Instant};
use url::{Host, Url};

use super::{
    cancelled, explain, heard, messages, not_started, one_line, report, secret_text, Answer,
    Conversation, Found, Heard, Stop, LINE_CHARS, LINE_LIMIT, OUTPUT_LIMIT, PROTOCOL, STOP_GRACE,
    TAIL_BYTES,
};

const SESSION: HeaderName = HeaderName::from_static("mcp-session-id");
const VERSION: HeaderName = HeaderName::from_static("mcp-protocol-version");
const EVENTS: &str = "text/event-stream";
/// An address that swallows what is sent to it is given up before the test is.
const CONNECT_LIMIT: Duration = Duration::from_secs(20);
/// For what is good to know and not worth a long wait: the text of a refusal,
/// a reply to the server's own question, whether it is an old SSE server.
const ASIDE_LIMIT: Duration = Duration::from_secs(3);
const HOPS: usize = 5;
const TOO_MUCH: &str = "回的内容太多，不像 MCP 服务器，已停止";

/// Connect to `server` at `url`, list its tools and end the session, within
/// `limit`.
pub(super) async fn probe(
    server: &PackServer,
    url: &str,
    env: &[(String, String)],
    limit: Duration,
    mut cancel: watch::Receiver<bool>,
) -> ServerTest {
    let started = Instant::now();
    let secrets = secrets(server, url, env);
    let mut talk = match Talk::new(server, url, env, &secrets) {
        Ok(talk) => talk,
        Err(why) => return not_started(why, started.elapsed(), &secrets),
    };
    let stop = tokio::select! {
        biased;
        _ = cancelled(&mut cancel) => Some(Stop::Cancelled),
        _ = tokio::time::sleep_until(started + limit) => Some(Stop::TimedOut),
        done = talk.run() => done.err(),
    };
    let elapsed = started.elapsed();
    let found = std::mem::replace(&mut talk.found, Found::at(TestStage::Done));
    let error = match &stop {
        Some(Stop::TimedOut) if found.stage == TestStage::Start => Some(format!(
            "{} 秒内 {} 没有答话，已停止",
            limit.as_secs(),
            talk.host
        )),
        Some(stop) => explain(stop, found.stage, limit, "", &secrets),
        None => None,
    };
    talk.end().await;
    report(stop.as_ref(), found, elapsed, error, None, &secrets)
}

/// What must not be shown: the header values, what the URL may carry, and a
/// proxy's password.
fn secrets(server: &PackServer, url: &str, env: &[(String, String)]) -> Vec<String> {
    let mut found = secret_text::secrets_in_headers(&server.headers);
    // Some services put the key in the path, and a server may repeat the path.
    let behind_the_host = url.splitn(4, '/').nth(3).unwrap_or_default();
    found.extend(
        behind_the_host
            .split(['/', '?', '&', '=', '#'])
            .filter(|part| part.len() >= 16)
            .map(str::to_string),
    );
    for (name, value) in env {
        if name.to_ascii_lowercase().ends_with("_proxy") {
            found.extend(secret_text::secrets_in_variable(name, value));
        }
    }
    // As JSON writes them, for an answer shown as it came.
    let escaped: Vec<String> = found
        .iter()
        .filter(|secret| secret.contains(['"', '\\']))
        .map(|secret| json!(secret).to_string())
        .map(|quoted| quoted[1..quoted.len() - 1].to_string())
        .collect();
    found.extend(escaped);
    found.into_iter().collect()
}

/// The proxy variable that applies to `url`, and its value. A harness has the
/// shell's environment, so a session goes the same way.
fn proxy_for<'a>(url: &Url, env: &'a [(String, String)]) -> Option<(&'static str, &'a str)> {
    let this_mac = match url.host()? {
        Host::Domain(name) => name == "localhost" || name.ends_with(".localhost"),
        Host::Ipv4(address) => address.is_loopback(),
        Host::Ipv6(address) => address.is_loopback(),
    };
    if this_mac {
        return None;
    }
    let own = match url.scheme() {
        "https" => ["HTTPS_PROXY", "https_proxy"],
        _ => ["HTTP_PROXY", "http_proxy"],
    };
    own.into_iter()
        .chain(["ALL_PROXY", "all_proxy"])
        .find_map(|name| Some((name, variable(env, name)?)))
}

fn variable<'a>(env: &'a [(String, String)], name: &str) -> Option<&'a str> {
    env.iter()
        .find(|(key, value)| key == name && !value.trim().is_empty())
        .map(|(_, value)| value.trim())
}

/// `host`, or `host:port` when the port is not the scheme's own.
fn place(url: &Url) -> String {
    let host = url.host_str().unwrap_or("别的地方");
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}

/// One conversation with a server at a URL.
struct Talk<'a> {
    client: Client,
    url: Url,
    host: String,
    /// The user's, and with them what the protocol asks for in every request.
    headers: HeaderMap,
    /// The user filled in headers of their own.
    filled: bool,
    /// The variable that names a proxy for this URL.
    proxy: Option<&'static str>,
    secrets: &'a [String],
    read: usize,
    found: Found,
}

impl<'a> Talk<'a> {
    fn new(
        server: &PackServer,
        url: &str,
        env: &[(String, String)],
        secrets: &'a [String],
    ) -> Result<Self, String> {
        let url = Url::parse(url.trim())
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .ok_or("网址要以 http:// 或 https:// 开头")?;
        let mut headers = HeaderMap::new();
        for (name, value) in &server.headers {
            // Not repeated: a line in the wrong shape has the key in its name.
            let key =
                HeaderName::from_bytes(name.as_bytes()).map_err(|_| "有一个请求头的名字不能用")?;
            let mut value = HeaderValue::from_str(value.trim())
                .map_err(|_| format!("请求头 {name} 的值里有不能用的字符"))?;
            value.set_sensitive(true);
            headers.insert(key, value);
        }
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/event-stream"),
        );
        let proxy = proxy_for(&url, env);
        // `no_proxy` first: this process's own environment is not the shell's.
        // Another crate can turn decompression on for all; a small answer
        // could then grow past every limit here.
        let mut builder = Client::builder()
            .no_proxy()
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_LIMIT)
            .user_agent(concat!("aeroric/", env!("CARGO_PKG_VERSION")));
        if let Some((name, value)) = proxy {
            let direct = variable(env, "NO_PROXY").or_else(|| variable(env, "no_proxy"));
            let proxy = Proxy::all(value)
                .map_err(|_| format!("shell 里的 {name} 不是能用的代理地址"))?
                .no_proxy(direct.and_then(NoProxy::from_string));
            builder = builder.proxy(proxy);
        }
        Ok(Self {
            client: builder
                .build()
                .map_err(|_| "准备不了网络连接".to_string())?,
            host: place(&url),
            url,
            headers,
            filled: !server.headers.is_empty(),
            proxy: proxy.map(|(name, _)| name),
            secrets,
            read: 0,
            found: Found::at(TestStage::Start),
        })
    }

    /// Send one request and wait for the head of its answer, following
    /// redirects as long as they stay with the same origin.
    async fn request(&mut self, method: Method, body: Option<&Value>) -> Result<Response, Stop> {
        let mut url = self.url.clone();
        for _ in 0..=HOPS {
            let mut request = self.client.request(method.clone(), url.clone());
            request = request.headers(self.headers.clone());
            if let Some(body) = body {
                request = request.json(body);
            }
            let response = request
                .send()
                .await
                .map_err(|error| Stop::Said(self.unreachable(&error)))?;
            if self.found.stage == TestStage::Start {
                self.found.stage = TestStage::Initialize;
            }
            let status = response.status();
            let to = response.headers().get(LOCATION);
            let Some(to) = to.filter(|_| status.is_redirection()) else {
                return Ok(response);
            };
            let to = to.to_str().ok().and_then(|to| url.join(to).ok());
            let Some(to) = to else {
                return Err(Stop::Said(format!(
                    "{} 要转到一个看不懂的地址，已停止",
                    self.host
                )));
            };
            if to.origin() != url.origin() {
                return Err(Stop::Said(self.leads_away(&to)));
            }
            // Clients turn any other redirected POST into a GET.
            if !matches!(status.as_u16(), 307 | 308) {
                return Err(Stop::Said(format!(
                    "{} 把请求转到了自己的另一个地址（{}），这样转会丢掉请求的内容；\
                     直接填最后的网址，常见的是结尾多或少一个 /",
                    self.host,
                    status.as_u16()
                )));
            }
            url = to;
        }
        Err(Stop::Said(format!("{} 转来转去没有停，已停止", self.host)))
    }

    fn leads_away(&self, to: &Url) -> String {
        if to.scheme() == "https" && self.url.scheme() == "http" && to.host() == self.url.host() {
            return format!("{} 要求加密，把网址开头改成 https://", self.host);
        }
        let to = place(to);
        format!(
            "{} 要转到 {to}，没有跟过去。{to} 是新地址就直接填它；是登录页的话，网页登录暂不支持",
            self.host
        )
    }

    /// Why no answer came. The error's own text has the URL in it, so only
    /// its causes are read.
    fn unreachable(&self, error: &reqwest::Error) -> String {
        let host = &self.host;
        let (mut refused, mut tls) = (false, false);
        let mut causes = Vec::new();
        let mut next = error.source();
        while let Some(cause) = next {
            let io = cause.downcast_ref::<std::io::Error>();
            let kind = io.map(|io| io.kind());
            refused |= kind == Some(ErrorKind::ConnectionRefused);
            // How the TLS layer reports a bad certificate or a wrong answer.
            tls |= kind == Some(ErrorKind::InvalidData);
            causes.push(cause.to_string());
            // `source` of an I/O error passes over the error it wraps.
            next = match io.and_then(|io| io.get_ref()) {
                Some(wrapped) => Some(wrapped),
                None => cause.source(),
            };
        }
        let mentions = |words: &str| causes.iter().any(|cause| cause.contains(words));
        let last = causes.last().map(String::as_str).unwrap_or_default();
        let last = one_line(&secret_text::mask_output(last, self.secrets), LINE_CHARS);
        let why = if error.is_timeout() {
            format!("连不上 {host}：一直没有回应")
        } else if mentions("dns error") {
            format!("找不到 {host}：看看网址有没有写错，或者有没有联网")
        } else if refused {
            format!("{host} 拒绝了连接：服务没有在运行，或者端口不对")
        } else if mentions("certificate") {
            format!("不信任 {host} 的证书：{last}")
        } else if mentions("InvalidContentType") {
            format!("{host} 回的不是加密的内容，它可能只支持 http://")
        } else if error.is_connect() && tls {
            format!("和 {host} 建立不了加密连接：{last}")
        } else if error.is_connect() {
            format!("连不上 {host}：{last}")
        } else {
            format!("{host} 没有答话就断开了：{last}")
        };
        match self.proxy {
            Some(name) => format!("{why}；shell 里设了 {name}，也可能是那个代理的问题"),
            None => why,
        }
    }

    /// Why a status that is no success ends the test.
    async fn refusal(&mut self, step: &str, response: Response) -> Stop {
        let status = response.status().as_u16();
        let first = step == "initialize";
        Stop::Said(match status {
            401 | 403 if self.filled => {
                let said = self.said(response).await;
                format!("{} 没有接受填的请求头（{status}）{said}", self.host)
            }
            401 | 403 => format!(
                "{} 要登录：没有带密钥（{status}）。有密钥就填到请求头里；网页登录暂不支持",
                self.host
            ),
            404 | 405 if first && self.is_old_sse().await => {
                "这是旧的 SSE 方式，暂不支持；看看它的说明里有没有 Streamable HTTP 的网址，\
                 常见的以 /mcp 结尾"
                    .into()
            }
            404 | 405 if first => format!("这个网址不像 MCP 服务器（{status}）"),
            _ => {
                let said = self.said(response).await;
                format!("对 {step} 回了 {status}{said}")
            }
        })
    }

    /// The old kind answers a GET with a stream and refuses the POST.
    async fn is_old_sse(&mut self) -> bool {
        matches!(
            timeout(ASIDE_LIMIT, self.request(Method::GET, None)).await,
            Ok(Ok(response)) if response.status().is_success() && kind(&response) == EVENTS
        )
    }

    /// What the body of a refusal says in a line, behind a colon; nothing when
    /// it is a web page.
    async fn said(&self, mut response: Response) -> String {
        let mut body = Vec::new();
        let whole = timeout(ASIDE_LIMIT, async {
            while body.len() <= TAIL_BYTES {
                match response.chunk().await {
                    Ok(Some(chunk)) => body.extend_from_slice(&chunk),
                    Ok(None) => return true,
                    Err(_) => return false,
                }
            }
            false
        });
        if !whole.await.unwrap_or(false) {
            // The end can be half a key, which would not be recognized.
            let longest = self.secrets.iter().map(String::len).max().unwrap_or(0);
            body.truncate(body.len().min(TAIL_BYTES).saturating_sub(longest));
        }
        let text = match serde_json::from_slice::<Value>(&body) {
            Ok(value) => [
                "/error/message",
                "/error_description",
                "/message",
                "/detail",
                "/error",
            ]
            .iter()
            .find_map(|at| value.pointer(at)?.as_str())
            .map_or_else(|| value.to_string(), str::to_string),
            Err(_) => String::from_utf8_lossy(&body).into_owned(),
        };
        let line = one_line(&secret_text::mask_output(&text, self.secrets), LINE_CHARS);
        if line.is_empty() || line.starts_with('<') {
            return String::new();
        }
        format!("：{line}")
    }

    fn not_mcp(&self, step: &str, what: &str) -> Stop {
        Stop::Said(if step == "initialize" {
            format!("这个网址不像 MCP 服务器（{what}）")
        } else {
            format!("对 {step} 的回答不是 MCP 的格式（{what}）")
        })
    }

    /// The next piece of a body, `None` at its end.
    async fn piece(&mut self, response: &mut Response) -> Result<Option<Vec<u8>>, Stop> {
        let piece = response
            .chunk()
            .await
            .map_err(|_| Stop::Said(format!("{} 的回答没有传完就断开了", self.host)))?;
        self.read += piece.as_ref().map_or(0, |piece| piece.len());
        if self.read > OUTPUT_LIMIT {
            return Err(Stop::Said(TOO_MUCH.into()));
        }
        Ok(piece.map(Vec::from))
    }

    /// The answer to `id` in a JSON body.
    async fn in_json(
        &mut self,
        id: u64,
        step: &str,
        mut response: Response,
    ) -> Result<Answer, Stop> {
        let mut body = Vec::new();
        while let Some(piece) = self.piece(&mut response).await? {
            body.extend(piece);
            if body.len() > LINE_LIMIT {
                return Err(Stop::Said(TOO_MUCH.into()));
            }
        }
        for message in messages(&body).unwrap_or_default() {
            match heard(message, id) {
                Heard::Answer(answer) => return Ok(answer),
                Heard::Asks(reply) => self.reply(&reply).await,
                Heard::Nothing => {}
            }
        }
        Err(self.not_mcp(step, "回的 JSON 里没有答案"))
    }

    /// The answer to `id` in a stream, where the server may first notify and
    /// ask.
    async fn in_events(
        &mut self,
        id: u64,
        step: &str,
        mut response: Response,
    ) -> Result<Answer, Stop> {
        let mut events = Events::default();
        while let Some(piece) = self.piece(&mut response).await? {
            for data in events.feed(&piece) {
                for message in messages(&data).unwrap_or_default() {
                    match heard(message, id) {
                        Heard::Answer(answer) => return Ok(answer),
                        Heard::Asks(reply) => self.reply(&reply).await,
                        Heard::Nothing => {}
                    }
                }
            }
            if events.held() > LINE_LIMIT {
                return Err(Stop::Said(TOO_MUCH.into()));
            }
        }
        Err(Stop::Said(format!(
            "{} 还没有回答 {step} 就断开了",
            self.host
        )))
    }

    /// Answer the server's own question. It may be waiting for this before it
    /// goes on; whether it took it shows in what it says next.
    async fn reply(&mut self, message: &Value) {
        let _ = timeout(ASIDE_LIMIT, self.request(Method::POST, Some(message))).await;
    }

    /// Give up the session, when the server opened one.
    async fn end(mut self) {
        if self.headers.contains_key(SESSION) {
            let _ = timeout(STOP_GRACE, self.request(Method::DELETE, None)).await;
        }
    }
}

impl Conversation for Talk<'_> {
    fn found(&mut self) -> &mut Found {
        &mut self.found
    }

    async fn tell(&mut self, message: &Value) -> Result<(), Stop> {
        let response = self.request(Method::POST, Some(message)).await?;
        if response.status().is_success() {
            return Ok(());
        }
        let step = message["method"].as_str().unwrap_or_default();
        Err(self.refusal(step, response).await)
    }

    async fn ask(&mut self, id: u64, method: &str, params: Value) -> Result<Answer, Stop> {
        let question = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let response = self.request(Method::POST, Some(&question)).await?;
        if !response.status().is_success() {
            return Err(self.refusal(method, response).await);
        }
        let first = method == "initialize";
        if let Some(session) = response.headers().get(SESSION).filter(|_| first) {
            self.headers.insert(SESSION, session.clone());
        }
        let answer = match kind(&response).as_str() {
            EVENTS => self.in_events(id, method, response).await?,
            "application/json" => self.in_json(id, method, response).await?,
            "" => return Err(self.not_mcp(method, "回答是空的")),
            other => {
                let other = one_line(&secret_text::mask_output(other, self.secrets), 60);
                return Err(self.not_mcp(method, &format!("回的是 {other}")));
            }
        };
        if let (true, Ok(answer)) = (first, &answer) {
            let version = answer.get("protocolVersion").and_then(Value::as_str);
            let version = HeaderValue::from_str(version.unwrap_or(PROTOCOL));
            self.headers.insert(
                VERSION,
                version.unwrap_or(HeaderValue::from_static(PROTOCOL)),
            );
        }
        Ok(answer)
    }
}

/// The content type without its parameters.
fn kind(response: &Response) -> String {
    response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|kind| kind.to_str().ok())
        .and_then(|kind| kind.split(';').next())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// Server-sent events, put together from pieces cut anywhere.
#[derive(Default)]
struct Events {
    line: Vec<u8>,
    data: Vec<u8>,
    /// Not a plain message; MCP has no use for others.
    other: bool,
    /// The last byte was a `\r`; a `\n` now belongs to it.
    returned: bool,
}

impl Events {
    /// The data of each event that ends in `piece`.
    fn feed(&mut self, piece: &[u8]) -> Vec<Vec<u8>> {
        let mut done = Vec::new();
        for &byte in piece {
            let after_return = std::mem::replace(&mut self.returned, byte == b'\r');
            match byte {
                b'\n' if after_return => {}
                b'\n' | b'\r' => done.extend(self.end_line()),
                _ => self.line.push(byte),
            }
        }
        done
    }

    /// What is kept of the event being read.
    fn held(&self) -> usize {
        self.line.len() + self.data.len()
    }

    fn end_line(&mut self) -> Option<Vec<u8>> {
        let line = std::mem::take(&mut self.line);
        if line.is_empty() {
            let data = std::mem::take(&mut self.data);
            let other = std::mem::take(&mut self.other);
            return (!data.is_empty() && !other).then_some(data);
        }
        let at = line.iter().position(|b| *b == b':').unwrap_or(line.len());
        let value = line.get(at + 1..).unwrap_or_default();
        let value = value.strip_prefix(b" ").unwrap_or(value);
        match &line[..at] {
            b"data" => {
                if !self.data.is_empty() {
                    self.data.push(b'\n');
                }
                self.data.extend_from_slice(value);
            }
            b"event" => self.other = !matches!(value, b"" | b"message"),
            // A comment, an id, a retry time.
            _ => {}
        }
        None
    }
}

#[cfg(test)]
#[path = "mcp_probe_http_tests.rs"]
mod tests;
