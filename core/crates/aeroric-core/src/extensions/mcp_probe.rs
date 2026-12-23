//! 2026-12-22: the 测试 button of an MCP server. Starts it the way a session
//! does — its own argv and no shell, the few variables every harness hands on
//! with the server's own over them, the home folder — says hello, lists its
//! tools and stops it. The answer says which step it stopped at and why. A
//! server reached by URL is asked the same over HTTP (`mcp_probe_http.rs`).
//!
//! The server runs in a process group of its own. Every way out ends the group:
//! an answer, a failure, the time limit, a cancel, and the future being dropped
//! (a panic, the host stopping). Only a process that left the group on its own
//! can outlive it.
//!
//! What the server prints is somebody else's text: it is read up to a limit,
//! cut, and shown with the keys the server was given masked.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use aeroric_protocol::packs::{PackServer, ServerTest, TestStage, TestedTool};
use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::watch;
use tokio::time::Instant;

use super::secret_text;

#[path = "mcp_probe_http.rs"]
mod http;

/// The whole test; a first `npx` run may spend it on a download.
pub const TIME_LIMIT: Duration = Duration::from_secs(60);
/// The version of the protocol asked for; a server answers with its own.
const PROTOCOL: &str = "2025-06-18";
const LINE_LIMIT: usize = 8 * 1024 * 1024;
const OUTPUT_LIMIT: usize = 32 * 1024 * 1024;
const PAGE_LIMIT: usize = 50;
const TOOL_LIMIT: usize = 500;
/// How much of the error output is kept, and shown.
const TAIL_BYTES: usize = 16 * 1024;
const TAIL_LINES: usize = 12;
const LINE_CHARS: usize = 300;
/// A server asked to stop gets this long before it is killed.
const STOP_GRACE: Duration = Duration::from_secs(1);
/// A command that has ended may leave its answer, or a child that answers.
const EXIT_GRACE: Duration = Duration::from_secs(2);

/// What a server is given of the shell's environment: Codex's list
/// (`rmcp-client/src/utils.rs`, `network-proxy/src/certs.rs`), the shortest of
/// the four. Claude hands on all of it, DSH all but what looks like a key. A
/// server that needs more would pass here and fail in a Codex session.
const PASSED_ON: [&str; 22] = [
    "HOME",
    "LOGNAME",
    "PATH",
    "SHELL",
    "USER",
    "__CF_USER_TEXT_ENCODING",
    "LANG",
    "LC_ALL",
    "TERM",
    "TMPDIR",
    "TZ",
    "CODEX_CA_CERTIFICATE",
    "SSL_CERT_FILE",
    "REQUESTS_CA_BUNDLE",
    "CURL_CA_BUNDLE",
    "NODE_EXTRA_CA_CERTS",
    "GIT_SSL_CAINFO",
    "CARGO_HTTP_CAINFO",
    "PIP_CERT",
    "BUNDLE_SSL_CA_CERT",
    "npm_config_cafile",
    "NPM_CONFIG_CAFILE",
];

/// The environment a session on this Mac starts from. Reads the login shell
/// the first time, which can take seconds.
pub fn session_env() -> Vec<(String, String)> {
    let mut env = crate::platform::login_shell_env().to_vec();
    env.retain(|(key, _)| key != "PATH");
    env.push(("PATH".into(), crate::platform::login_shell_path().into()));
    env
}

/// What the server gets: [`PASSED_ON`] of `env`, then its own variables. No
/// token of Aeroric's own is among them, which a host started from inside a
/// session has.
fn environment(
    env: &[(String, String)],
    home: &Path,
    server: &PackServer,
) -> BTreeMap<String, String> {
    let mut given = BTreeMap::from([("HOME".to_string(), home.display().to_string())]);
    let passed = env.iter().filter(|(key, _)| PASSED_ON.contains(&&**key));
    given.extend(passed.cloned());
    given.extend(server.env.clone());
    given
}

/// The shell's variables the server was not given and may have needed: those
/// it names in what it `said`, and a proxy when it ran out of time. In a
/// terminal it has them, so a failure here would look like a mistake.
fn missed(
    shell: &[(String, String)],
    given: &BTreeMap<String, String>,
    said: &str,
    timed_out: bool,
) -> Option<String> {
    let words: BTreeSet<&str> = said
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .collect();
    let proxy = |name: &str| {
        let name = name.to_ascii_lowercase();
        name.ends_with("_proxy") && name != "no_proxy"
    };
    let names: Vec<&str> = shell
        .iter()
        .map(|(name, _)| name.as_str())
        .filter(|name| name.len() > 3 && !name.starts_with("AERORIC_"))
        .filter(|name| !given.contains_key(*name))
        .filter(|name| words.contains(name) || (timed_out && proxy(name)))
        .take(3)
        .collect();
    (!names.is_empty()).then(|| {
        format!(
            "；shell 里的 {} 没有传给它（Codex 会话也不传），需要就填进它的环境变量",
            names.join("、")
        )
    })
}

/// Why it stopped before the tools were listed.
enum Stop {
    Cancelled,
    TimedOut,
    /// Its output ended; how it exited, when it did.
    Ended(Option<ExitStatus>),
    /// It answered a step with an error: what it said, and the code.
    Refused(&'static str, String, Option<i64>),
    Said(String),
}

/// Start `server`, or connect to it, list its tools and stop it, within
/// `limit`.
pub async fn probe(
    server: &PackServer,
    env: &[(String, String)],
    home: &Path,
    limit: Duration,
    mut cancel: watch::Receiver<bool>,
) -> ServerTest {
    if let Some(url) = &server.url {
        return http::probe(server, url, env, limit, cancel).await;
    }
    let started = Instant::now();
    let shell = env;
    let env = environment(shell, home, server);
    let command = std::slice::from_ref(&server.command);
    let secrets: Vec<String> = env
        .iter()
        .flat_map(|(key, value)| secret_text::secrets_in_variable(key, value))
        .chain(secret_text::secrets_in_args(command))
        .chain(secret_text::secrets_in_args(&server.args))
        .collect();
    let mut talk = match start(server, &env, home) {
        Ok(talk) => talk,
        Err(why) => return not_started(why, started.elapsed(), &secrets),
    };
    let tail = Mutex::new(Tail::default());
    let stderr = talk.child.stderr.take();
    let stop = {
        let mut heard_out = false;
        let mut listening = std::pin::pin!(async {
            if let Some(stderr) = stderr {
                keep_tail(stderr, &tail).await;
            }
        });
        // The time limit is asked before the work: output that never pauses
        // would leave it no turn.
        let stop = tokio::select! {
            biased;
            _ = cancelled(&mut cancel) => Some(Stop::Cancelled),
            _ = tokio::time::sleep_until(started + limit) => Some(Stop::TimedOut),
            done = talk.run() => done.err(),
            _ = async {
                listening.as_mut().await;
                heard_out = true;
                std::future::pending::<()>().await
            } => None,
        };
        if matches!(stop, Some(Stop::Ended(_))) && !heard_out {
            // Its last words can still be in the pipe.
            let _ = tokio::time::timeout(Duration::from_millis(300), listening).await;
        }
        stop
    };
    let elapsed = started.elapsed();
    let told = tail.into_inner().text(&secrets).or_else(|| {
        // Some print what went wrong where the protocol belongs.
        let noise = Vec::from(std::mem::take(&mut talk.noise)).join("\n");
        stop.as_ref().and_then(|_| last_lines(&noise, &secrets))
    });
    let timed_out = matches!(stop, Some(Stop::TimedOut));
    let error = stop
        .as_ref()
        .and_then(|stop| explain(stop, talk.found.stage, limit, &server.command, &secrets))
        .map(|why| {
            let said = format!("{why}\n{}", told.as_deref().unwrap_or_default());
            let missed = missed(shell, &env, &said, timed_out);
            why + &missed.unwrap_or_default()
        });
    let found = std::mem::replace(&mut talk.found, Found::at(TestStage::Done));
    talk.stop().await;
    report(stop.as_ref(), found, elapsed, error, told, &secrets)
}

/// The answer, with the keys masked in all of it.
fn report(
    stop: Option<&Stop>,
    found: Found,
    elapsed: Duration,
    error: Option<String>,
    stderr: Option<String>,
    secrets: &[String],
) -> ServerTest {
    let shown = |text: &str, chars| one_line(&secret_text::mask_output(text, secrets), chars);
    let about = |text: Option<String>| text.map(|s| shown(&s, 120)).filter(|s| !s.is_empty());
    ServerTest {
        ok: stop.is_none(),
        stage: found.stage,
        elapsed_ms: elapsed.as_millis() as u64,
        tools: found
            .tools
            .iter()
            .map(|(name, about)| TestedTool {
                name: shown(name, 120),
                description: shown(about, 160),
            })
            .collect(),
        server_name: about(found.name),
        server_version: about(found.version),
        cancelled: matches!(stop, Some(Stop::Cancelled)),
        error: error.map(|why| secret_text::mask_output(&why, secrets)),
        stderr,
    }
}

/// The answer when there was nothing to talk to.
fn not_started(why: String, elapsed: Duration, secrets: &[String]) -> ServerTest {
    let stop = Stop::Said(why.clone());
    let found = Found::at(TestStage::Start);
    report(Some(&stop), found, elapsed, Some(why), None, secrets)
}

/// Resolves when the user cancels; never when nobody can any more.
async fn cancelled(cancel: &mut watch::Receiver<bool>) {
    if cancel.wait_for(|on| *on).await.is_err() {
        std::future::pending::<()>().await;
    }
}

fn step(stage: TestStage) -> &'static str {
    match stage {
        TestStage::Start => "启动",
        TestStage::Initialize => "initialize",
        TestStage::Tools | TestStage::Done => "tools/list",
    }
}

fn explain(
    stop: &Stop,
    stage: TestStage,
    limit: Duration,
    command: &str,
    secrets: &[String],
) -> Option<String> {
    let step = step(stage);
    Some(match stop {
        Stop::Cancelled => return None,
        Stop::Said(why) => why.clone(),
        Stop::Refused(step, said, code) => {
            // Masked before it is cut: half a key would not be recognized.
            let said = match one_line(&secret_text::mask_output(said, secrets), LINE_CHARS) {
                said if said.is_empty() => "没有说原因".to_string(),
                said => said,
            };
            let code = code.map(|code| format!("（代码 {code}）"));
            format!("对 {step} 回了错误：{said}{}", code.unwrap_or_default())
        }
        Stop::TimedOut => {
            let program = command.rsplit('/').next().unwrap_or(command);
            let downloads = matches!(
                program,
                "npx" | "uvx" | "uv" | "bunx" | "pnpm" | "yarn" | "pipx" | "docker"
            );
            let hint = if downloads && stage == TestStage::Initialize {
                "；第一次运行可能还在下载，可以再试一次"
            } else {
                ""
            };
            format!("{} 秒内没有回答 {step}，已停止{hint}", limit.as_secs())
        }
        Stop::Ended(None) => format!("关掉了自己的输出，没有回答 {step}"),
        Stop::Ended(Some(status)) => match status.code() {
            Some(code) => format!("还没有回答 {step} 就退出了（退出码 {code}）"),
            None => format!("还没有回答 {step} 就被结束了（{}）", signal_of(*status)),
        },
    })
}

#[cfg(unix)]
fn signal_of(status: ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    status
        .signal()
        .map_or_else(|| status.to_string(), |signal| format!("信号 {signal}"))
}

#[cfg(not(unix))]
fn signal_of(status: ExitStatus) -> String {
    status.to_string()
}

/// The full path of the file `command` runs when started in `folder` with
/// `path` as its PATH, or why there is none; the system's own message does not
/// say what was looked for.
pub fn find_command(command: &str, path: &str, folder: &Path) -> Result<PathBuf, String> {
    if command.starts_with("~/") {
        return Err("命令里的 ~ 不会展开，写完整路径".into());
    }
    if command.contains('/') {
        let file = folder.join(command);
        return if !file.exists() {
            Err(format!("找不到 {command}"))
        } else if !executable(&file) {
            Err(format!("{command} 不能执行"))
        } else {
            Ok(file)
        };
    }
    std::env::split_paths(path)
        .map(|dir| folder.join(dir).join(command))
        .find(|file| executable(file))
        .ok_or_else(|| format!("在 PATH 里找不到 {command}"))
}

#[cfg(unix)]
fn executable(file: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn executable(file: &Path) -> bool {
    file.is_file()
}

fn start(server: &PackServer, env: &BTreeMap<String, String>, home: &Path) -> Result<Talk, String> {
    let path = env.get("PATH").map(String::as_str).unwrap_or_default();
    find_command(&server.command, path, home)?;
    let mut command = Command::new(&server.command);
    command
        .args(&server.args)
        .env_clear()
        .envs(env)
        .current_dir(home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    crate::runtime::subprocess::configure_terminable_tokio_process_tree(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| format!("启动不了 {}：{e}", server.command))?;
    let group = Group(child.id());
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(format!("启动不了 {}：接不上它的输入输出", server.command));
    };
    Ok(Talk {
        group,
        stdin: Some(stdin),
        output: Output::new(stdout),
        child,
        exited: None,
        found: Found::at(TestStage::Initialize),
        noise: VecDeque::new(),
    })
}

/// The server's process group; what is left of it is killed when this drops.
pub(super) struct Group(pub(super) Option<u32>);

impl Group {
    #[cfg(unix)]
    fn signal(&self, signal: i32) {
        if let Some(pid) = self.0 {
            // SAFETY: kill reads the kernel's process table and touches no
            // memory here. The negative id names the group the spawn made,
            // which this process is not in; a group that is gone is ESRCH.
            unsafe { libc::kill(-(pid as i32), signal) };
        }
    }

    fn ask_to_stop(&self) {
        #[cfg(unix)]
        self.signal(libc::SIGTERM);
    }

    fn kill(&self) {
        #[cfg(unix)]
        self.signal(libc::SIGKILL);
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.kill();
    }
}

/// How far a test got, and what the server told on the way.
struct Found {
    stage: TestStage,
    name: Option<String>,
    version: Option<String>,
    tools: Vec<(String, String)>,
}

impl Found {
    fn at(stage: TestStage) -> Self {
        Self {
            stage,
            name: None,
            version: None,
            tools: Vec::new(),
        }
    }
}

/// A result, or an error object.
type Answer = Result<Value, Value>;

/// What a test asks a server, whichever way it is reached.
trait Conversation {
    fn found(&mut self) -> &mut Found;

    /// Send a request and wait for its answer. The server may meanwhile
    /// notify and ask.
    async fn ask(&mut self, id: u64, method: &str, params: Value) -> Result<Answer, Stop>;

    /// Send a notification.
    async fn tell(&mut self, message: &Value) -> Result<(), Stop>;

    async fn run(&mut self) -> Result<(), Stop> {
        let hello = json!({
            "protocolVersion": PROTOCOL,
            "capabilities": {},
            "clientInfo": {"name": "aeroric", "version": env!("CARGO_PKG_VERSION")},
        });
        let answer = self.ask(1, "initialize", hello).await?;
        let answer = answer.map_err(|error| refused("initialize", &error))?;
        let about = |key: &str| {
            answer
                .pointer(&format!("/serverInfo/{key}"))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let found = self.found();
        found.name = about("name");
        found.version = about("version");
        found.stage = TestStage::Tools;
        self.tell(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await?;
        let has_tools = answer.pointer("/capabilities/tools").is_some();
        let mut cursor: Option<String> = None;
        for page in 0..PAGE_LIMIT {
            let params = match &cursor {
                Some(cursor) => json!({ "cursor": cursor }),
                None => json!({}),
            };
            let answer = match self.ask(2 + page as u64, "tools/list", params).await? {
                Ok(answer) => answer,
                // One that never said it has tools may not know the question.
                Err(error) if !has_tools && error["code"].as_i64() == Some(-32601) => break,
                Err(error) => return Err(refused("tools/list", &error)),
            };
            let Some(tools) = answer.get("tools").and_then(Value::as_array) else {
                return Err(Stop::Said("回答了 tools/list，里面没有工具列表".into()));
            };
            let listed = &mut self.found().tools;
            listed.extend(tools.iter().filter_map(named));
            listed.truncate(TOOL_LIMIT);
            let full = listed.len() == TOOL_LIMIT;
            let next = answer
                .get("nextCursor")
                .and_then(Value::as_str)
                .map(str::to_string);
            if next.is_none() || next == cursor || full {
                break;
            }
            cursor = next;
        }
        self.found().stage = TestStage::Done;
        Ok(())
    }
}

/// The messages in `text`; `None` when it is something else.
fn messages(text: &[u8]) -> Option<Vec<Value>> {
    match serde_json::from_slice(text) {
        Ok(Value::Array(batch)) => Some(batch),
        Ok(message @ Value::Object(_)) => Some(vec![message]),
        _ => None,
    }
}

/// What a message is to one who waits for an answer.
enum Heard {
    Answer(Answer),
    /// The server asks something itself: the reply.
    Asks(Value),
    Nothing,
}

fn heard(mut message: Value, id: u64) -> Heard {
    let asked = message.get("id").cloned().filter(|id| !id.is_null());
    let method = message.get("method").and_then(Value::as_str);
    match (method, asked) {
        (Some("ping"), Some(id)) => Heard::Asks(json!({"jsonrpc": "2.0", "id": id, "result": {}})),
        (Some(_), Some(id)) => {
            let error = json!({"code": -32601, "message": "not supported in a test"});
            Heard::Asks(json!({"jsonrpc": "2.0", "id": id, "error": error}))
        }
        (None, Some(given)) if is_id(&given, id) => {
            if let Some(error) = message.get_mut("error").filter(|e| !e.is_null()) {
                return Heard::Answer(Err(error.take()));
            }
            let result = message.get_mut("result").map(Value::take);
            Heard::Answer(Ok(result.unwrap_or_default()))
        }
        _ => Heard::Nothing,
    }
}

/// One conversation with a running server. Fields drop in order: the group
/// first, then the child, which tokio reaps.
struct Talk {
    group: Group,
    stdin: Option<ChildStdin>,
    output: Output,
    child: Child,
    /// How it exited, and until when its output is still listened to.
    exited: Option<(Option<ExitStatus>, Instant)>,
    found: Found,
    /// The last lines on its output that are not messages.
    noise: VecDeque<String>,
}

impl Conversation for Talk {
    fn found(&mut self) -> &mut Found {
        &mut self.found
    }

    /// The server may meanwhile print, too.
    async fn ask(&mut self, id: u64, method: &str, params: Value) -> Result<Answer, Stop> {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await;
        loop {
            let line = self.line().await?;
            let Some(messages) = messages(&line) else {
                self.note(&line);
                continue;
            };
            for message in messages {
                match heard(message, id) {
                    Heard::Answer(answer) => return Ok(answer),
                    Heard::Asks(reply) => self.send(&reply).await,
                    Heard::Nothing => {}
                }
            }
        }
    }

    async fn tell(&mut self, message: &Value) -> Result<(), Stop> {
        self.send(message).await;
        Ok(())
    }
}

impl Talk {
    /// A server that no longer reads is noticed by its output ending.
    async fn send(&mut self, message: &Value) {
        if let Some(stdin) = &mut self.stdin {
            let sent = stdin.write_all(format!("{message}\n").as_bytes()).await;
            if sent.is_err() || stdin.flush().await.is_err() {
                self.stdin = None;
            }
        }
    }

    async fn line(&mut self) -> Result<Vec<u8>, Stop> {
        loop {
            let until = self.exited.map(|(_, until)| until);
            tokio::select! {
                biased;
                line = self.output.line() => {
                    if let Some(line) = line.map_err(Stop::Said)? {
                        if let Some((_, until)) = &mut self.exited {
                            *until = Instant::now() + EXIT_GRACE;
                        }
                        return Ok(line);
                    }
                    let status = match self.exited {
                        Some((status, _)) => status,
                        None => tokio::time::timeout(EXIT_GRACE, self.child.wait())
                            .await
                            .ok()
                            .and_then(Result::ok),
                    };
                    return Err(Stop::Ended(status));
                }
                status = self.child.wait(), if until.is_none() => {
                    self.exited = Some((status.ok(), Instant::now() + EXIT_GRACE));
                }
                _ = tokio::time::sleep_until(until.unwrap_or_else(Instant::now)), if until.is_some() => {
                    return Err(Stop::Ended(self.exited.and_then(|(status, _)| status)));
                }
            }
        }
    }

    fn note(&mut self, line: &[u8]) {
        // A longer one is not a message to a person.
        if line.is_empty() || line.len() > 4096 {
            return;
        }
        if self.noise.len() == TAIL_LINES {
            self.noise.pop_front();
        }
        self.noise
            .push_back(String::from_utf8_lossy(line).into_owned());
    }

    /// Ask it to stop, then kill what is left of the group and reap it.
    async fn stop(mut self) {
        self.stdin = None;
        if self.exited.is_none() {
            self.group.ask_to_stop();
            let _ = tokio::time::timeout(STOP_GRACE, self.child.wait()).await;
        }
        self.group.kill();
        let _ = tokio::time::timeout(STOP_GRACE, self.child.wait()).await;
    }
}

fn is_id(given: &Value, id: u64) -> bool {
    given.as_u64() == Some(id) || given.as_str() == Some(id.to_string().as_str())
}

fn refused(step: &'static str, error: &Value) -> Stop {
    let said = error.get("message").and_then(Value::as_str);
    let code = error.get("code").and_then(Value::as_i64);
    Stop::Refused(step, said.unwrap_or_default().to_string(), code)
}

fn named(tool: &Value) -> Option<(String, String)> {
    let text = |key: &str| tool.get(key).and_then(Value::as_str).unwrap_or_default();
    let about = match text("description") {
        "" => text("title"),
        about => about,
    };
    (!text("name").is_empty()).then(|| (text("name").to_string(), about.to_string()))
}

/// The server's output, a line at a time. Dropping a call to [`Self::line`]
/// loses nothing.
struct Output {
    pipe: ChildStdout,
    buffer: Vec<u8>,
    /// Handed out so far, and searched for a line break so far.
    taken: usize,
    searched: usize,
    total: usize,
}

impl Output {
    fn new(pipe: ChildStdout) -> Self {
        Self {
            pipe,
            buffer: Vec::with_capacity(TAIL_BYTES),
            taken: 0,
            searched: 0,
            total: 0,
        }
    }

    /// The next line, `None` once the output has ended.
    async fn line(&mut self) -> Result<Option<Vec<u8>>, String> {
        loop {
            let rest = &self.buffer[self.searched..];
            if let Some(at) = rest.iter().position(|b| *b == b'\n') {
                let end = self.searched + at;
                let line = self.buffer[self.taken..end].trim_ascii().to_vec();
                self.taken = end + 1;
                self.searched = self.taken;
                return Ok(Some(line));
            }
            self.buffer.drain(..self.taken);
            self.taken = 0;
            self.searched = self.buffer.len();
            if self.buffer.len() > LINE_LIMIT || self.total > OUTPUT_LIMIT {
                return Err("标准输出里的内容太多，不像 MCP 服务器，已停止".into());
            }
            self.buffer.reserve(TAIL_BYTES);
            match self.pipe.read_buf(&mut self.buffer).await {
                Ok(0) if self.buffer.is_empty() => return Ok(None),
                Ok(0) => {
                    self.searched = 0;
                    return Ok(Some(std::mem::take(&mut self.buffer).trim_ascii().to_vec()));
                }
                Ok(read) => self.total += read,
                Err(e) => return Err(format!("读不到它的标准输出：{e}")),
            }
        }
    }
}

/// The end of the error output.
#[derive(Default)]
struct Tail {
    kept: Vec<u8>,
    cut: bool,
}

async fn keep_tail(mut pipe: impl tokio::io::AsyncRead + Unpin, tail: &Mutex<Tail>) {
    let mut chunk = vec![0; 8 * 1024];
    while let Ok(read @ 1..) = pipe.read(&mut chunk).await {
        let mut tail = tail.lock();
        tail.kept.extend_from_slice(&chunk[..read]);
        if tail.kept.len() > 2 * TAIL_BYTES {
            let extra = tail.kept.len() - TAIL_BYTES;
            tail.kept.drain(..extra);
            tail.cut = true;
        }
    }
}

impl Tail {
    fn text(self, secrets: &[String]) -> Option<String> {
        let start = match self.kept.iter().position(|b| *b == b'\n') {
            _ if !self.cut => 0,
            Some(at) => at + 1,
            // Cut in the middle of a line, which can be the middle of a key.
            None => secrets.iter().map(String::len).max().unwrap_or(0),
        };
        let kept = self.kept.get(start..).unwrap_or_default();
        last_lines(&String::from_utf8_lossy(kept), secrets)
    }
}

/// Colors, cursor moves and window titles.
static ESCAPES: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"\x1b(?:\[[0-9;?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-_])")
        .expect("a valid pattern")
});

/// The last lines of what a program printed, fit to be shown.
fn last_lines(text: &str, secrets: &[String]) -> Option<String> {
    let plain = ESCAPES.replace_all(text, "").replace('\r', "\n");
    let masked = secret_text::mask_output(&plain, secrets);
    let lines: Vec<String> = masked
        .lines()
        .map(|line| cut(line.trim_end(), LINE_CHARS))
        .filter(|line| !line.trim().is_empty())
        .collect();
    let from = lines.len().saturating_sub(TAIL_LINES);
    (!lines.is_empty()).then(|| lines[from..].join("\n"))
}

/// The first line that says something.
fn one_line(text: &str, chars: usize) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty());
    cut(line.unwrap_or_default(), chars)
}

fn cut(text: &str, chars: usize) -> String {
    let mut out: String = text
        .chars()
        .filter(|c| !c.is_control() || *c == '\t')
        .take(chars + 1)
        .collect();
    if out.chars().count() > chars {
        out.pop();
        out.push('…');
    }
    out
}

#[cfg(all(test, unix))]
#[path = "mcp_probe_tests.rs"]
mod tests;
