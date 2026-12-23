//! One shared `codex app-server` per agent (ADR-043 §5). Started on first use,
//! handshaken, and routing every notification / server request to the session
//! that owns its thread. When the process exits every routed session is told
//! (`SERVER_EXITED`) and the next `connect` starts a new one, unless it has
//! exited [`CRASH_LIMIT`] times within [`CRASH_WINDOW_MS`].

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};

use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use super::map::{server_version, version_supported};
use super::rpc::{ChildGuard, Inbound, RpcClient, Transport};
use crate::sessions::live::now_ms;

/// Starts the process (or, in tests, an in-memory peer).
pub type Launcher = Arc<dyn Fn() -> Result<(Transport, Option<ChildGuard>), String> + Send + Sync>;

/// Synthetic notification a session receives when its server process is gone.
pub const SERVER_EXITED: &str = "aeroric/serverExited";
pub const CRASH_WINDOW_MS: u64 = 60_000;
pub const CRASH_LIMIT: usize = 3;
/// A server nobody has used for this long is stopped by [`CodexServer::stop_if_unused`].
pub const SERVER_IDLE_MS: u64 = 5 * 60_000;

/// A handshaken client and the process generation it talks to.
#[derive(Clone)]
pub struct Connection {
    pub client: Arc<RpcClient>,
    pub epoch: u64,
    /// The version Codex gave in the handshake, when it could be read.
    pub version: Option<(u64, u64)>,
}

struct Running {
    connection: Connection,
    _guard: Option<ChildGuard>,
}

/// Where one thread's traffic goes. `owner` is the session's own thread: a
/// Codex subagent's thread (and its subagents') is routed to the session that
/// spawned it, and leaves with it.
#[derive(Clone)]
struct Route {
    epoch: u64,
    inbox: mpsc::UnboundedSender<Inbound>,
    owner: String,
}

pub struct CodexServer {
    launcher: Launcher,
    running: tokio::sync::Mutex<Option<Running>>,
    routes: Mutex<HashMap<String, Route>>,
    /// E15 (review 2026-11-22): MCP start statuses Codex sent for a thread
    /// during its `thread/start`, before the session registered it; handed
    /// over when it does. `(epoch, message)` per thread, a few at most.
    early: Mutex<HashMap<String, Vec<(u64, Inbound)>>>,
    crashes: Mutex<VecDeque<u64>>,
    epoch: AtomicU64,
    unused_since: Mutex<Option<u64>>,
}

impl CodexServer {
    pub fn new(launcher: Launcher) -> Arc<Self> {
        Arc::new(Self {
            launcher,
            running: tokio::sync::Mutex::new(None),
            routes: Mutex::default(),
            early: Mutex::default(),
            crashes: Mutex::default(),
            epoch: AtomicU64::new(0),
            unused_since: Mutex::new(None),
        })
    }

    /// The running server, starting and handshaking one if needed.
    pub async fn connect(self: &Arc<Self>) -> Result<Connection, String> {
        let mut running = self.running.lock().await;
        if let Some(running) = running.as_ref() {
            return Ok(running.connection.clone());
        }
        self.within_crash_budget(now_ms())?;
        let (transport, guard) = (self.launcher)()?;
        let (client, inbound) = RpcClient::start(transport);
        let epoch = self.epoch.fetch_add(1, Ordering::Relaxed) + 1;
        tokio::spawn(route(Arc::downgrade(self), epoch, inbound));
        let info = json!({"clientInfo": {"name": "aeroric", "title": "Aeroric", "version": env!("CARGO_PKG_VERSION")}});
        let version = match client.request("initialize", info).await {
            Ok(answer) => server_version(&answer),
            Err(error) => {
                self.record_crash(now_ms());
                return Err(format!("Codex 握手失败：{error}"));
            }
        };
        let _ = client.notify("initialized", json!({}));
        let connection = Connection {
            client,
            epoch,
            version,
        };
        *running = Some(Running {
            connection: connection.clone(),
            _guard: guard,
        });
        self.unused_since.lock().get_or_insert(now_ms());
        Ok(connection)
    }

    /// Route a thread's traffic from the server generation `epoch` to `inbox`.
    pub fn register(&self, thread_id: &str, epoch: u64, inbox: mpsc::UnboundedSender<Inbound>) {
        if let Some(held) = self.early.lock().remove(thread_id) {
            for (at, message) in held {
                if at == epoch {
                    let _ = inbox.send(message);
                }
            }
        }
        self.routes.lock().insert(
            thread_id.to_string(),
            Route {
                epoch,
                inbox,
                owner: thread_id.to_string(),
            },
        );
        *self.unused_since.lock() = None;
    }

    /// The session's thread and every subagent thread routed with it.
    pub fn unregister(&self, thread_id: &str) {
        let mut routes = self.routes.lock();
        routes.retain(|thread, route| thread != thread_id && route.owner != thread_id);
        if routes.is_empty() {
            *self.unused_since.lock() = Some(now_ms());
        }
    }

    /// 2026-11-07: a thread Codex spawned for a subagent goes where the
    /// thread that spawned it goes, so its approvals reach the user. Only a
    /// parent the protocol names counts (`thread.parentThreadId`, the spawn
    /// source, a collab call's `receiverThreadIds`, or a `subAgentActivity`'s
    /// `agentThreadId`); any other thread stays unrouted. 2026-11-08: Codex
    /// 0.163 and 0.166 send no `thread/started` for a child at all, so in
    /// practice only the two items name it (v1 the collab call, v2 the activity).
    fn adopt(&self, message: &Inbound, epoch: u64) {
        let Inbound::Notification { method, params } = message else {
            return;
        };
        let pairs: Vec<(String, String)> = match method.as_str() {
            "thread/started" => {
                let thread = params.get("thread").unwrap_or(&Value::Null);
                let parent = thread
                    .get("parentThreadId")
                    .and_then(Value::as_str)
                    .or_else(|| {
                        thread
                            .pointer("/source/subAgent/thread_spawn/parent_thread_id")
                            .and_then(Value::as_str)
                    });
                match (thread.get("id").and_then(Value::as_str), parent) {
                    (Some(child), Some(parent)) => vec![(parent.to_string(), child.to_string())],
                    _ => Vec::new(),
                }
            }
            "item/started" | "item/completed" => {
                let item = params.get("item").unwrap_or(&Value::Null);
                let parent = params.get("threadId").and_then(Value::as_str);
                match (item.get("type").and_then(Value::as_str), parent) {
                    // Multi-agent v2: the only word of a child is this item
                    // (no `thread/started`, no collab spawn card).
                    (Some("subAgentActivity"), Some(parent)) => item
                        .get("agentThreadId")
                        .and_then(Value::as_str)
                        .map(|child| vec![(parent.to_string(), child.to_string())])
                        .unwrap_or_default(),
                    (Some("collabAgentToolCall"), Some(parent)) => item
                        .get("receiverThreadIds")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(|child| (parent.to_string(), child.to_string()))
                        .collect(),
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        };
        if pairs.is_empty() {
            return;
        }
        let mut routes = self.routes.lock();
        for (parent, child) in pairs {
            if routes.contains_key(&child) {
                continue;
            }
            if let Some(route) = routes.get(&parent).filter(|r| r.epoch == epoch).cloned() {
                routes.insert(child, route);
            }
        }
    }

    /// Stop the process when no thread has been routed for [`SERVER_IDLE_MS`].
    pub async fn stop_if_unused(&self, now: u64) -> bool {
        if !self.routes.lock().is_empty() {
            return false;
        }
        let idle = self
            .unused_since
            .lock()
            .is_some_and(|since| now.saturating_sub(since) >= SERVER_IDLE_MS);
        if !idle {
            return false;
        }
        // Taking it out first makes the exit that follows an intended one.
        self.running.lock().await.take().is_some()
    }

    pub async fn is_running(&self) -> bool {
        self.running.lock().await.is_some()
    }

    fn within_crash_budget(&self, now: u64) -> Result<(), String> {
        let mut crashes = self.crashes.lock();
        while crashes
            .front()
            .is_some_and(|at| now.saturating_sub(*at) > CRASH_WINDOW_MS)
        {
            crashes.pop_front();
        }
        if crashes.len() >= CRASH_LIMIT {
            return Err(format!(
                "Codex 进程在 1 分钟内连续退出 {CRASH_LIMIT} 次，已停止自动重启；请检查 Codex 安装与登录后再试"
            ));
        }
        Ok(())
    }

    fn record_crash(&self, now: u64) {
        self.crashes.lock().push_back(now);
    }

    async fn exited(&self, epoch: u64) {
        let unexpected = {
            let mut running = self.running.lock().await;
            let current = running
                .as_ref()
                .is_some_and(|r| r.connection.epoch == epoch);
            if current {
                *running = None;
            }
            current
        };
        if unexpected {
            self.record_crash(now_ms());
        }
        let gone: Vec<_> = {
            let mut routes = self.routes.lock();
            let threads: Vec<String> = routes
                .iter()
                .filter(|(_, route)| route.epoch == epoch)
                .map(|(t, _)| t.clone())
                .collect();
            threads
                .into_iter()
                .filter_map(|t| routes.remove(&t).filter(|route| route.owner == t))
                .collect()
        };
        // One notice per session: its subagents' routes go with it.
        for Route { inbox, .. } in gone {
            let _ = inbox.send(Inbound::Notification {
                method: SERVER_EXITED.into(),
                params: Value::Null,
            });
        }
    }

    /// E15: keep an MCP start status for a thread nobody routes yet (it is
    /// being started); other unrouted traffic is not kept. Bounded: a few
    /// messages per thread, a few threads.
    fn hold_early(&self, message: &Inbound, epoch: u64) -> bool {
        const PER_THREAD: usize = 32;
        const THREADS: usize = 16;
        let Inbound::Notification { method, params } = message else {
            return false;
        };
        if method != "mcpServer/startupStatus/updated" {
            return false;
        }
        let Some(thread) = params.get("threadId").and_then(Value::as_str) else {
            return false;
        };
        let mut early = self.early.lock();
        if !early.contains_key(thread) && early.len() >= THREADS {
            return false;
        }
        let held = early.entry(thread.to_string()).or_default();
        if held.len() < PER_THREAD {
            held.push((epoch, message.clone()));
        }
        true
    }

    fn inbox_for(&self, message: &Inbound, epoch: u64) -> Option<mpsc::UnboundedSender<Inbound>> {
        let params = match message {
            Inbound::Notification { params, .. } | Inbound::Request { params, .. } => params,
        };
        let thread = params
            .get("threadId")
            .or_else(|| params.pointer("/thread/id"))
            .or_else(|| params.get("conversationId"))
            .and_then(Value::as_str)?;
        self.routes
            .lock()
            .get(thread)
            .filter(|route| route.epoch == epoch)
            .map(|route| route.inbox.clone())
    }
}

async fn route(
    server: Weak<CodexServer>,
    epoch: u64,
    mut inbound: mpsc::UnboundedReceiver<Inbound>,
) {
    while let Some(message) = inbound.recv().await {
        let Some(server) = server.upgrade() else {
            return;
        };
        server.adopt(&message, epoch);
        match server.inbox_for(&message, epoch) {
            Some(inbox) => {
                let _ = inbox.send(message);
            }
            // E15: a status for a thread being started is kept for it.
            None if server.hold_early(&message, epoch) => {}
            // A request nobody owns would leave Codex waiting forever.
            None => {
                if let Inbound::Request { id, .. } = &message {
                    let running = server.running.lock().await;
                    if let Some(running) = running.as_ref().filter(|r| r.connection.epoch == epoch)
                    {
                        let _ = running.connection.client.respond_error(
                            id,
                            -32601,
                            "no Aeroric session owns this thread",
                        );
                    }
                }
            }
        }
    }
    if let Some(server) = server.upgrade() {
        server.exited(epoch).await;
    }
}

/// How the host starts the real process: the harness CLI with its fixed args
/// and the same environment layering a PTY launch gets (Q16).
#[derive(Clone, Debug, Default)]
pub struct ProcessSpec {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub unset_env: Vec<String>,
    pub cwd: Option<String>,
}

impl ProcessSpec {
    fn command(&self) -> std::process::Command {
        let mut command = std::process::Command::new(&self.program);
        command.args(&self.args);
        if let Some(cwd) = &self.cwd {
            command.current_dir(cwd);
        }
        for key in &self.unset_env {
            command.env_remove(key);
        }
        command.envs(self.env.iter().map(|(k, v)| (k, v)));
        command
    }
}

/// `<program> --version` must pass [`version_supported`] (checked once), then
/// `<program> app-server` is spawned.
pub fn process_launcher(spec: ProcessSpec) -> Launcher {
    let checked = Arc::new(OnceLock::<()>::new());
    Arc::new(move || {
        if checked.get().is_none() {
            let output = spec
                .command()
                .arg("--version")
                .output()
                .map_err(|e| format!("无法启动 Codex（{}）：{e}", spec.program))?;
            version_supported(&String::from_utf8_lossy(&output.stdout))?;
            let _ = checked.set(());
        }
        let mut command = spec.command();
        command.arg("app-server").env("RUST_LOG", "error");
        Transport::spawn(tokio::process::Command::from(command))
            .map(|(transport, guard)| (transport, Some(guard)))
            .map_err(|e| format!("无法启动 Codex app-server（{}）：{e}", spec.program))
    })
}

/// `<program> [fixed args] --version` must pass `check`, then
/// `<program> [fixed args] <args>` is spawned speaking line JSON on stdio
/// (the Claude driver's launch, N5).
pub fn spawn_checked(
    spec: &ProcessSpec,
    check: fn(&str) -> Result<(), String>,
    args: &[String],
    label: &str,
) -> Result<(Transport, Option<ChildGuard>), String> {
    let program = checked_program(spec, check, label)?;
    let spec = ProcessSpec {
        program,
        ..spec.clone()
    };
    let mut command = spec.command();
    command.args(args);
    Transport::spawn(tokio::process::Command::from(command))
        .map(|(transport, guard)| (transport, Some(guard)))
        .map_err(|e| format!("无法启动 {label}（{}）：{e}", spec.program))
}

/// `spec.program`'s `--version` against `check`. A failure says the first
/// line the program wrote to stderr: a broken install often says why there
/// only (2026-11-14: "claude native binary not installed").
fn version_passes(
    spec: &ProcessSpec,
    check: fn(&str) -> Result<(), String>,
    label: &str,
) -> Result<(), String> {
    let mut version = spec.command();
    version.current_dir(std::env::temp_dir());
    let output = version
        .arg("--version")
        .output()
        .map_err(|e| format!("无法启动 {label}（{}）：{e}", spec.program))?;
    check(&String::from_utf8_lossy(&output.stdout)).map_err(|error| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        match stderr.lines().map(str::trim).find(|l| !l.is_empty()) {
            Some(line) => format!("{error}（{} 报错：{line}）", spec.program),
            None => error,
        }
    })
}

/// The program to run. A bare name whose first copy on the PATH fails the
/// check is looked for further down the PATH, and the first copy that
/// passes is used (2026-11-14: a broken `~/.local/bin/claude` in front of a
/// working Homebrew one). A path the user set is never second-guessed.
fn checked_program(
    spec: &ProcessSpec,
    check: fn(&str) -> Result<(), String>,
    label: &str,
) -> Result<String, String> {
    let first = match version_passes(spec, check, label) {
        Ok(()) => return Ok(spec.program.clone()),
        Err(error) => error,
    };
    if spec.program.contains('/') {
        return Err(first);
    }
    let path = spec
        .env
        .iter()
        .rev()
        .find(|(k, _)| k == "PATH")
        .map(|(_, v)| v.clone())
        .or_else(|| std::env::var("PATH").ok())
        .unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    for (i, candidate) in path_copies(&path, &spec.program).into_iter().enumerate() {
        let real = std::fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
        // The first copy on the PATH is the one that just failed.
        if !seen.insert(real) || i == 0 {
            continue;
        }
        let program = candidate.to_string_lossy().into_owned();
        let other = ProcessSpec {
            program: program.clone(),
            ..spec.clone()
        };
        if version_passes(&other, check, label).is_ok() {
            return Ok(program);
        }
    }
    Err(first)
}

/// Every executable file called `name` on `path`, in order.
fn path_copies(path: &str, name: &str) -> Vec<std::path::PathBuf> {
    std::env::split_paths(path)
        .map(|dir| dir.join(name))
        .filter(|file| executable(file))
        .collect()
}

#[cfg(unix)]
fn executable(file: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn executable(file: &std::path::Path) -> bool {
    file.is_file()
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
