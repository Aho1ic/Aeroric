//! [`OmpSession`]: one task's omp conversation over `omp --mode rpc`
//! (ADR-043 phase two). Like Claude, one process per session: started on the
//! first prompt (with `--resume` once the session is known), ended when idle
//! or closed, restarted transparently. A single actor owns the process; the
//! trait methods only validate, record and enqueue.
//!
//! omp takes its approval tier at start, so the permission is fixed for the
//! session (`permission_locked`). An "always allow in this session" answer
//! lives only in omp's memory, so the driver remembers the subjects and
//! answers the same question itself after a restart (`AutoApproved`).

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use super::approvals::{ToolApproval, APPROVE, DENY};
use super::map::{plan_from_todos, Mapped, OmpMapper};
use super::rpc::OmpClient;
use crate::sessions::live::codex::rpc::{ChildGuard, Transport};
use crate::sessions::live::update::{
    PendingQuestion, PermissionSendState, PlanEntry, SessionUpdateKind, TurnEndReason,
};
use crate::sessions::live::{
    answer_not_written, now_ms, Activity, Answer, ConfigChange, Decision, DriverError,
    LiveStatusSink, PendingPermission, SessionDriver, SessionState, SharedLog, SlashCommand,
    ANSWER_ENDED_WITH_CONNECTION, ANSWER_ENDED_WITH_TURN,
};
use crate::tasks::{ProtocolFamily, TaskStatus};
use aeroric_protocol::delivery::{DeliveredTurn, ReceiptOutcome};

/// What one omp process is started with (the host builds argv and environment).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OmpStart {
    pub task_id: String,
    /// What is limited to some projects goes by it.
    pub project_id: String,
    pub agent: String,
    pub cwd: String,
    /// `--add-dir` for each linked folder.
    pub extra_dirs: Vec<String>,
    pub model: Option<String>,
    pub permission: String,
    pub effort: Option<String>,
    /// `--resume <session file or id>` once the session exists.
    pub resume: Option<String>,
    /// H2 (2026-11-20): the opening for `--append-system-prompt`; the host
    /// writes it to a file of the session's own, never into argv.
    pub append_system: Option<String>,
    /// H2: the Aeroric context server. The host declares it in the managed
    /// home's `mcp.json` and puts the token in this process's environment.
    pub context: Option<crate::sessions::live::context_server::ContextServer>,
    /// H6: the capability packs' MCP servers; the host gives them in a folder
    /// of this process's own.
    pub pack_servers: Vec<aeroric_protocol::packs::PackServer>,
}

pub type OmpLauncher =
    Arc<dyn Fn(&OmpStart) -> Result<(Transport, Option<ChildGuard>), String> + Send + Sync>;

const CRASH_WINDOW_MS: u64 = 60_000;
/// B1-4: how long the start handshake may wait for an answer.
const HANDSHAKE: std::time::Duration = std::time::Duration::from_secs(30);
const CRASH_LIMIT: usize = 3;
pub const LOCKED_PERMISSION: &str = "omp 的权限在会话开始时确定，想换档请新建会话";

/// `omp --version` → whether native sessions run on it (`omp/18.12.3`).
pub fn version_supported(output: &str) -> Result<(), String> {
    let minimum = crate::agents::upgrade::Harness::Omp
        .minimum()
        .unwrap_or("0");
    let version = output
        .split(|c: char| c.is_whitespace() || c == '/')
        .map(|word| word.trim_start_matches('v'))
        .find(|word| word.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .ok_or_else(|| format!("无法识别 omp 版本：{}", output.trim()))?;
    if crate::agents::upgrade::compare_versions(version, minimum) == std::cmp::Ordering::Less {
        return Err(format!(
            "omp {version} 太旧，原生会话需要 {minimum} 或更高；可在 Agent 配置 → Agent 升级里一键升级"
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Default)]
pub struct OmpSessionSpec {
    pub task_id: String,
    pub project_id: String,
    pub generation: u64,
    pub agent: String,
    pub cwd: String,
    /// Linked folders (2026-10-29): extra working directories.
    pub extra_dirs: Vec<String>,
    pub permission: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// The session to resume (file path or id).
    pub session: Option<String>,
    /// H2: on another machine — the opening's file and the context server
    /// are this Mac's, so neither is taken.
    pub remote: bool,
}

#[derive(Debug)]
enum Command {
    Attach,
    /// The text, and the delivery id to answer for (R1-2).
    Prompt(String, Option<String>),
    Interrupt,
    Respond(String, Decision),
    Answer(String, Answer),
    Configure(ConfigChange),
    Compact,
    Suspend,
    Close,
}

struct Approval {
    approval: ToolApproval,
    view: PendingPermission,
    asked_ms: u64,
    /// A2: an answer is on its way to the actor; a second one is refused.
    claimed: bool,
    /// A2: the user answered at least once.
    tried: bool,
}

struct State {
    project_id: String,
    generation: u64,
    agent: String,
    cwd: String,
    extra_dirs: Vec<String>,
    session_id: Option<String>,
    /// What `--resume` gets: the session file once known, else the id we were given.
    resume: Option<String>,
    alive: bool,
    active_turn: Option<String>,
    pending: Vec<Approval>,
    questions: Vec<PendingQuestion>,
    grants: BTreeSet<String>,
    plan: Vec<PlanEntry>,
    model: Option<String>,
    permission: String,
    effort: Option<String>,
    context_used: Option<u64>,
    context_limit: Option<u64>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cached_input_tokens: Option<u64>,
    idle_since: u64,
    /// False from a `prompt_result` with `sessionSettled: false` until
    /// `session_settled`: omp still has async work that may wake the session.
    settled: bool,
    closed: bool,
    remote: bool,
    /// H2: what the next start takes for its system layer and context server.
    instructions: Option<String>,
    context: Option<crate::sessions::live::context_server::ContextServer>,
    pack_servers: Vec<aeroric_protocol::packs::PackServer>,
}

pub struct OmpSession {
    task_id: String,
    log: SharedLog,
    state: Arc<Mutex<State>>,
    commands: mpsc::UnboundedSender<Command>,
}

impl OmpSession {
    pub fn start(
        spec: OmpSessionSpec,
        launcher: OmpLauncher,
        sink: Arc<dyn LiveStatusSink>,
        log: SharedLog,
        runtime: &tokio::runtime::Handle,
    ) -> Arc<Self> {
        let state = Arc::new(Mutex::new(State {
            project_id: spec.project_id,
            generation: spec.generation,
            agent: spec.agent,
            cwd: spec.cwd,
            extra_dirs: spec.extra_dirs,
            session_id: None,
            resume: spec.session.filter(|s| !s.trim().is_empty()),
            alive: false,
            active_turn: None,
            pending: Vec::new(),
            questions: Vec::new(),
            grants: BTreeSet::new(),
            plan: Vec::new(),
            model: spec.model,
            permission: spec.permission,
            effort: spec.effort,
            context_used: None,
            context_limit: None,
            input_tokens: None,
            output_tokens: None,
            cached_input_tokens: None,
            idle_since: now_ms(),
            settled: true,
            closed: false,
            remote: spec.remote,
            instructions: None,
            context: None,
            pack_servers: Vec::new(),
        }));
        let (commands, command_rx) = mpsc::unbounded_channel();
        let (inbox, inbox_rx) = mpsc::unbounded_channel();
        let actor = Actor {
            task_id: spec.task_id.clone(),
            launcher,
            sink,
            log: log.clone(),
            state: Arc::clone(&state),
            inbox,
            process: None,
            epoch: 0,
            mapper: OmpMapper::default(),
            crashes: VecDeque::new(),
            prompt_id: None,
            turns: 0,
            interrupted: false,
            last_tool: None,
            own_turn: false,
        };
        runtime.spawn(actor.run(command_rx, inbox_rx));
        Arc::new(Self {
            task_id: spec.task_id,
            log,
            state,
            commands,
        })
    }

    fn send(&self, command: Command) -> Result<(), DriverError> {
        if self.state.lock().closed {
            return Err(DriverError::Unsupported("会话已关闭".into()));
        }
        self.commands
            .send(command)
            .map_err(|_| DriverError::Transport("会话已结束".into()))
    }

    /// A2: an answer that never reached the actor frees the request.
    fn release(&self, request_id: &str) {
        let mut state = self.state.lock();
        if let Some(pending) = state.pending.iter_mut().find(|p| p.view.id == request_id) {
            pending.claimed = false;
        }
    }
}

impl SessionDriver for OmpSession {
    fn family(&self) -> ProtocolFamily {
        ProtocolFamily::Omp
    }

    /// H2 (2026-11-20): omp takes `--append-system-prompt` (text or a file).
    /// A remote one has no file of this Mac to read: not taken.
    fn set_instructions(&self, text: String) -> bool {
        let mut state = self.state.lock();
        if state.remote {
            return false;
        }
        state.instructions = Some(text);
        true
    }

    /// H2: omp reads MCP servers from its agent directory's `mcp.json`,
    /// which the host keeps; the token goes in the process environment.
    fn set_context_server(
        &self,
        server: crate::sessions::live::context_server::ContextServer,
    ) -> bool {
        let mut state = self.state.lock();
        if state.remote {
            return false;
        }
        state.context = Some(server);
        true
    }

    /// H6: the packs' servers, given to each start of the process.
    fn set_pack_servers(&self, servers: Vec<aeroric_protocol::packs::PackServer>) -> bool {
        let mut state = self.state.lock();
        if state.remote {
            return false;
        }
        state.pack_servers = servers;
        true
    }

    fn attach(&self) -> Result<(), DriverError> {
        self.send(Command::Attach)
    }

    fn prompt(&self, text: String) -> Result<(), DriverError> {
        if text.trim().is_empty() {
            return Err(DriverError::Unsupported("消息为空".into()));
        }
        self.send(Command::Prompt(text, None))
    }

    fn deliver(&self, id: String, text: String) -> Result<(), DriverError> {
        if text.trim().is_empty() {
            return Err(DriverError::Unsupported("消息为空".into()));
        }
        self.send(Command::Prompt(text, Some(id)))
    }

    fn receipts(&self) -> bool {
        true
    }

    fn interrupt(&self) -> Result<(), DriverError> {
        if self.state.lock().active_turn.is_none() {
            return Err(DriverError::Unsupported("当前没有进行中的一轮".into()));
        }
        self.send(Command::Interrupt)
    }

    fn respond(&self, request_id: &str, decision: Decision) -> Result<(), DriverError> {
        {
            let mut state = self.state.lock();
            let Some(pending) = state.pending.iter_mut().find(|p| p.view.id == request_id) else {
                return Err(DriverError::UnknownRequest(request_id.to_string()));
            };
            if pending.claimed {
                return Err(DriverError::AlreadyAnswered(request_id.to_string()));
            }
            pending.claimed = true;
            pending.tried = true;
        }
        self.send(Command::Respond(request_id.to_string(), decision))
            .inspect_err(|_| self.release(request_id))
    }

    fn answer(&self, question_id: &str, answer: Answer) -> Result<(), DriverError> {
        if !self
            .state
            .lock()
            .questions
            .iter()
            .any(|q| q.id == question_id)
        {
            return Err(DriverError::UnknownRequest(question_id.to_string()));
        }
        self.send(Command::Answer(question_id.to_string(), answer))
    }

    fn revoke_grant(&self, subject: &str) -> Result<(), DriverError> {
        self.state.lock().grants.remove(subject);
        Ok(())
    }

    fn configure(&self, change: ConfigChange) -> Result<(), DriverError> {
        if change.permission.is_some() {
            return Err(DriverError::Unsupported(LOCKED_PERMISSION.into()));
        }
        {
            let mut state = self.state.lock();
            if state.closed {
                return Err(DriverError::Unsupported("会话已关闭".into()));
            }
            if let Some(model) = &change.model {
                state.model = Some(model.clone());
            }
            if let Some(effort) = &change.effort {
                state.effort = Some(effort.clone());
            }
        }
        let _ = self.log.push(
            SessionUpdateKind::ConfigChanged {
                model: change.model.clone(),
                permission: None,
                effort: change.effort.clone(),
            },
            now_ms(),
        );
        self.send(Command::Configure(change))
    }

    fn command(&self, command: SlashCommand) -> Result<(), DriverError> {
        match command {
            SlashCommand::Compact => self.send(Command::Compact),
            SlashCommand::Review => Err(DriverError::Unsupported("/review 仅 Codex 支持".into())),
        }
    }

    fn close(&self) -> Result<(), DriverError> {
        let _ = self.commands.send(Command::Close);
        self.state.lock().closed = true;
        Ok(())
    }

    fn snapshot(&self) -> SessionState {
        let state = self.state.lock();
        SessionState {
            task_id: self.task_id.clone(),
            live: true,
            structured: true,
            family: Some(ProtocolFamily::Omp),
            session_id: state.session_id.clone(),
            turn_active: state.active_turn.is_some(),
            pending: state.pending.iter().map(|p| p.view.clone()).collect(),
            plan: state.plan.clone(),
            model: state.model.clone(),
            permission: Some(state.permission.clone()),
            effort: state.effort.clone(),
            context_used: state.context_used,
            context_limit: state.context_limit,
            input_tokens: state.input_tokens,
            output_tokens: state.output_tokens,
            cached_input_tokens: state.cached_input_tokens,
            latest_seq: self.log.latest_seq(),
            resume_blocked: None,
            questions: state.questions.clone(),
            permission_locked: true,
            notices: Vec::new(),
        }
    }

    fn activity(&self) -> Activity {
        let state = self.state.lock();
        let turn = state.active_turn.is_some();
        if !state.alive && !turn {
            return Activity::NotOpen;
        }
        let pending = state.pending.iter().map(|p| p.asked_ms);
        let asked = pending
            .chain(state.questions.iter().map(|q| q.asked_at_ms))
            .max();
        match asked {
            Some(at) if state.settled => Activity::Asking(at),
            None if !turn && state.settled => Activity::IdleSince(state.idle_since),
            _ => Activity::Working,
        }
    }

    fn suspend(&self) {
        let _ = self.commands.send(Command::Suspend);
    }

    fn rebind(&self, generation: u64) {
        self.state.lock().generation = generation;
    }
}

struct Process {
    client: Arc<OmpClient>,
    _guard: Option<ChildGuard>,
}

/// `(process epoch, frame)`; `None` = that process's output ended.
type Inbox = (u64, Option<Value>);

struct Actor {
    task_id: String,
    launcher: OmpLauncher,
    sink: Arc<dyn LiveStatusSink>,
    log: SharedLog,
    state: Arc<Mutex<State>>,
    inbox: mpsc::UnboundedSender<Inbox>,
    process: Option<Process>,
    epoch: u64,
    mapper: OmpMapper,
    crashes: VecDeque<u64>,
    /// The `prompt` command whose `prompt_result` ends the turn.
    prompt_id: Option<String>,
    turns: u64,
    interrupted: bool,
    /// The tool call an approval most likely belongs to.
    last_tool: Option<String>,
    /// The active turn is one omp started on its own (async work woke it).
    own_turn: bool,
}

/// How a prompt's turn ended: `(reason, error, rawStatus)`. omp's
/// `PromptStatus` is `completed | aborted | error`; A3: anything else, or
/// none, is a failure that keeps what omp sent. A stop the person asked for
/// stays an interruption.
fn prompt_outcome(
    status: Option<&Value>,
    error: Option<String>,
    interrupted: bool,
) -> (TurnEndReason, Option<String>, Option<String>) {
    match status.and_then(Value::as_str) {
        _ if interrupted => (TurnEndReason::Interrupted, error, None),
        Some("aborted") => (TurnEndReason::Interrupted, error, None),
        Some("completed") => (TurnEndReason::Completed, error, None),
        Some("error") => (TurnEndReason::Failed, error, None),
        _ => {
            let (raw, why) = super::super::unknown_end("omp", status);
            let error = match error {
                Some(detail) => format!("{why}（{detail}）"),
                None => why,
            };
            (TurnEndReason::Failed, Some(error), Some(raw))
        }
    }
}

fn s<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

impl Actor {
    async fn run(
        mut self,
        mut commands: mpsc::UnboundedReceiver<Command>,
        mut inbox: mpsc::UnboundedReceiver<Inbox>,
    ) {
        loop {
            tokio::select! {
                command = commands.recv() => match command {
                    Some(Command::Close) | None => break,
                    Some(command) => self.handle(command).await,
                },
                Some((epoch, frame)) = inbox.recv() => {
                    if epoch == self.epoch && self.process.is_some() {
                        match frame {
                            Some(frame) => self.receive(frame).await,
                            None => self.exited(),
                        }
                    }
                }
            }
        }
        self.close().await;
    }

    /// R1-2: tell the delivery queue what the agent answered.
    fn receipt(&self, id: &Option<String>, outcome: ReceiptOutcome, reason: Option<String>) {
        if let Some(id) = id {
            self.push(SessionUpdateKind::DeliveryReceipt {
                id: id.clone(),
                outcome,
                reason,
                turn: None,
            });
        }
    }

    /// M3: delivered, into the turn running now (`steered`: it joined that
    /// turn rather than starting it). No turn known, none said.
    fn delivered(&self, id: &Option<String>, steered: bool) {
        if let Some(id) = id {
            let turn = self
                .state
                .lock()
                .active_turn
                .clone()
                .map(|turn_id| DeliveredTurn {
                    turn_id,
                    steered,
                    number: None,
                });
            self.push(SessionUpdateKind::DeliveryReceipt {
                id: id.clone(),
                outcome: ReceiptOutcome::Delivered,
                reason: None,
                turn,
            });
        }
    }

    fn push(&self, kind: SessionUpdateKind) {
        let update = self.log.push(kind, now_ms());
        self.sink.update(&update);
    }

    fn recoverable(&self, message: String) {
        self.push(SessionUpdateKind::Error {
            message,
            recoverable: true,
        });
    }

    fn status(&self, status: TaskStatus, reason: Option<String>) {
        let (project_id, generation) = {
            let state = self.state.lock();
            (state.project_id.clone(), state.generation)
        };
        self.sink
            .status(&project_id, &self.task_id, generation, status, reason);
    }

    fn fail(&self, message: String) {
        self.push(SessionUpdateKind::Error {
            message: message.clone(),
            recoverable: false,
        });
        self.status(TaskStatus::Failed, Some(message));
    }

    fn client(&self) -> Option<Arc<OmpClient>> {
        self.process.as_ref().map(|p| Arc::clone(&p.client))
    }

    /// The running process, starting (or resuming) one if needed.
    async fn process(&mut self) -> Result<Arc<OmpClient>, String> {
        if let Some(client) = self.client() {
            return Ok(client);
        }
        let now = now_ms();
        while self
            .crashes
            .front()
            .is_some_and(|at| now.saturating_sub(*at) > CRASH_WINDOW_MS)
        {
            self.crashes.pop_front();
        }
        if self.crashes.len() >= CRASH_LIMIT {
            return Err(format!("omp 进程在 1 分钟内连续退出 {CRASH_LIMIT} 次，已停止自动重启；请检查 omp 安装与登录后再试"));
        }
        let start = {
            let state = self.state.lock();
            OmpStart {
                task_id: self.task_id.clone(),
                project_id: state.project_id.clone(),
                agent: state.agent.clone(),
                cwd: state.cwd.clone(),
                extra_dirs: state.extra_dirs.clone(),
                model: state.model.clone(),
                permission: state.permission.clone(),
                effort: state.effort.clone(),
                resume: state.resume.clone(),
                append_system: state.instructions.clone(),
                context: state.context.clone(),
                pack_servers: state.pack_servers.clone(),
            }
        };
        let (transport, guard) = (self.launcher)(&start)?;
        let (client, mut inbound) = OmpClient::start(transport);
        self.epoch += 1;
        let epoch = self.epoch;
        let inbox = self.inbox.clone();
        tokio::spawn(async move {
            while let Some(frame) = inbound.recv().await {
                if inbox.send((epoch, Some(frame))).is_err() {
                    return;
                }
            }
            let _ = inbox.send((epoch, None));
        });
        // Best effort: v2 chunks oversized frames, deltas keep updates small,
        // progress makes subagents visible. An older omp refusing one is fine.
        let _ = client
            .command("negotiate_protocol", json!({"protocolVersion": 2}))
            .await;
        let _ = client
            .command(
                "set_event_filter",
                json!({"events": null, "messageUpdates": "delta"}),
            )
            .await;
        let _ = client
            .command("set_subagent_subscription", json!({"level": "progress"}))
            .await;
        // B1-4: an omp that never answers does not hold the session.
        let state =
            match tokio::time::timeout(HANDSHAKE, client.command("get_state", json!({}))).await {
                Ok(Ok(state)) => state,
                Ok(Err(error)) => {
                    self.crashes.push_back(now_ms());
                    return Err(format!("omp 握手失败：{error}"));
                }
                Err(_) => {
                    self.crashes.push_back(now_ms());
                    return Err(format!(
                        "omp 握手超时：get_state {} 秒没有回答",
                        HANDSHAKE.as_secs()
                    ));
                }
            };
        self.process = Some(Process {
            client: Arc::clone(&client),
            _guard: guard,
        });
        self.state.lock().alive = true;
        self.adopt_state(&state);
        Ok(client)
    }

    /// Facts from `get_state`: the session, context use and the todo plan.
    fn adopt_state(&self, state: &Value) {
        let session_id = s(state, "sessionId").map(str::to_string);
        let session_file = s(state, "sessionFile").map(str::to_string);
        let plan = state.get("todoPhases").map(plan_from_todos);
        let usage = state.get("contextUsage");
        let (report, project_id, agent) = {
            let mut st = self.state.lock();
            let changed = session_id.is_some() && st.session_id != session_id;
            if session_id.is_some() {
                st.session_id = session_id.clone();
            }
            if session_file.is_some() {
                st.resume = session_file.clone();
            }
            if st.model.is_none() {
                st.model = state
                    .get("model")
                    .and_then(|m| s(m, "id"))
                    .map(str::to_string);
            }
            (changed, st.project_id.clone(), st.agent.clone())
        };
        if report {
            if let Some(id) = &session_id {
                self.sink.session(
                    &project_id,
                    &self.task_id,
                    ProtocolFamily::Omp,
                    &agent,
                    id,
                    session_file.as_deref(),
                );
            }
        }
        if let Some(entries) = plan {
            let changed = self.state.lock().plan != entries;
            if changed {
                self.state.lock().plan = entries.clone();
                self.push(SessionUpdateKind::Plan { entries });
            }
        }
        if let Some(usage) = usage {
            let update = SessionUpdateKind::Usage {
                context_used: usage.get("tokens").and_then(Value::as_u64),
                context_limit: usage.get("contextWindow").and_then(Value::as_u64),
                input_tokens: None,
                output_tokens: None,
                cached_input_tokens: None,
            };
            self.remember(&update);
            self.push(update);
        }
    }

    async fn refresh_state(&mut self) {
        if let Some(client) = self.client() {
            if let Ok(state) = client.command("get_state", json!({})).await {
                self.adopt_state(&state);
            }
        }
    }

    async fn handle(&mut self, command: Command) {
        match command {
            Command::Attach => {
                if self.state.lock().active_turn.is_none() {
                    self.status(TaskStatus::Done, None);
                }
            }
            Command::Prompt(text, receipt) => self.prompt(text, receipt).await,
            Command::Interrupt => {
                if let Some(client) = self.client() {
                    self.interrupted = true;
                    if let Err(error) = client.command("abort", json!({})).await {
                        self.recoverable(format!("中断失败：{error}"));
                    }
                }
            }
            Command::Respond(id, decision) => self.respond(id, decision),
            Command::Answer(id, answer) => self.answer(id, answer),
            Command::Configure(change) => self.configure(change).await,
            Command::Compact => match self.process().await {
                Ok(client) => {
                    self.push(SessionUpdateKind::Notice {
                        level: "info".into(),
                        message: "正在压缩上下文…".into(),
                    });
                    let (log, sink) = (self.log.clone(), Arc::clone(&self.sink));
                    // Compaction runs a model call; the actor keeps serving meanwhile.
                    tokio::spawn(async move {
                        let (level, message) = match client.command("compact", json!({})).await {
                            Ok(_) => ("info", "上下文已压缩".to_string()),
                            Err(error) => ("warning", format!("压缩失败：{error}")),
                        };
                        let update = log.push(
                            SessionUpdateKind::Notice {
                                level: level.into(),
                                message,
                            },
                            now_ms(),
                        );
                        sink.update(&update);
                    });
                }
                Err(message) => self.recoverable(message),
            },
            Command::Suspend => {
                let idle = {
                    let state = self.state.lock();
                    state.active_turn.is_none()
                        && state.pending.is_empty()
                        && state.questions.is_empty()
                        && state.settled
                };
                if idle {
                    self.end_process();
                }
            }
            Command::Close => unreachable!("handled by run"),
        }
    }

    async fn configure(&mut self, change: ConfigChange) {
        let Some(client) = self.client() else { return };
        if let Some(model) = change.model {
            let target = match model.split_once('/') {
                Some((provider, id)) => Some((provider.to_string(), id.to_string())),
                None => client
                    .command("get_available_models", json!({}))
                    .await
                    .ok()
                    .and_then(|data| {
                        data.get("models")
                            .and_then(Value::as_array)?
                            .iter()
                            .find(|m| s(m, "id") == Some(model.as_str()))
                            .and_then(|m| Some((s(m, "provider")?.to_string(), model.clone())))
                    }),
            };
            match target {
                Some((provider, id)) => {
                    if let Err(error) = client
                        .command("set_model", json!({"provider": provider, "modelId": id}))
                        .await
                    {
                        self.recoverable(format!("切换模型失败：{error}"));
                    }
                }
                None => self.recoverable(format!("切换模型失败：omp 没有模型 {model}")),
            }
        }
        if let Some(effort) = change.effort {
            match crate::agents::launch::omp_thinking_level(&effort) {
                Some(level) => {
                    if let Err(error) = client
                        .command("set_thinking_level", json!({"level": level}))
                        .await
                    {
                        self.recoverable(format!("切换思考强度失败：{error}"));
                    }
                }
                None => self.recoverable(format!("omp 不支持思考强度 {effort}")),
            }
        }
    }

    fn begin_turn(&mut self) {
        self.turns += 1;
        let turn = format!("t{}", self.turns);
        self.interrupted = false;
        self.own_turn = false;
        self.state.lock().active_turn = Some(turn.clone());
        self.push(SessionUpdateKind::TurnStarted { turn_id: turn });
        self.status(TaskStatus::Running, None);
    }

    async fn prompt(&mut self, text: String, receipt: Option<String>) {
        let client = match self.process().await {
            Ok(client) => client,
            Err(message) => {
                self.receipt(&receipt, ReceiptOutcome::Rejected, Some(message.clone()));
                return self.fail(message);
            }
        };
        if self.state.lock().active_turn.is_some() {
            // Q8: a message during a turn steers it (delivered after the running tool).
            match client.command("steer", json!({"message": text})).await {
                Ok(_) => self.delivered(&receipt, true),
                Err(error) => {
                    let message = format!("插话没有送达：{error}");
                    self.receipt(&receipt, ReceiptOutcome::Rejected, Some(message.clone()));
                    self.recoverable(message);
                }
            }
            return;
        }
        self.begin_turn();
        let id = client.next_id();
        self.prompt_id = Some(id.clone());
        match client
            .command_with_id(&id, "prompt", json!({"message": text}))
            .await
        {
            Ok(data) => {
                self.delivered(&receipt, false);
                // A prompt omp handled without the model (e.g. an omp slash
                // command) has no `prompt_result`.
                if data.get("agentInvoked").and_then(Value::as_bool) == Some(false) {
                    self.turn_result(Some(json!("completed")), None).await;
                }
            }
            Err(error) => {
                self.prompt_id = None;
                self.state.lock().active_turn = None;
                let message = format!("omp 没有收到这条消息：{error}");
                self.receipt(&receipt, ReceiptOutcome::Rejected, Some(message.clone()));
                self.fail(message);
            }
        }
    }

    /// A2: the request stays pending until the answer is written; only a
    /// written answer settles it, records an "always allow" grant or steers
    /// a denial's reason.
    fn respond(&mut self, id: String, decision: Decision) {
        let session = {
            let state = self.state.lock();
            let pending = state.pending.iter().find(|p| p.view.id == id);
            pending.map(|p| p.approval.session.clone())
        };
        let Some(session) = session else {
            return;
        };
        let Some(client) = self.client() else {
            self.end_unsent(|p| p.view.id == id, ANSWER_ENDED_WITH_CONNECTION);
            return;
        };
        let (label, grant) = match (&decision, session) {
            (Decision::AllowOnce, _) | (Decision::AllowForSession, None) => {
                (APPROVE.to_string(), None)
            }
            (Decision::AllowForSession, Some((subject, label))) => (label, Some(subject)),
            (Decision::Deny { .. }, _) => (DENY.to_string(), None),
        };
        if let Err(error) = client.answer_ui(&id, json!({"value": label})) {
            self.release_actor(&id);
            self.push(SessionUpdateKind::PermissionSendFailed {
                id,
                state: PermissionSendState::Failed,
                reason: answer_not_written("omp", error),
            });
            self.status(TaskStatus::InputRequired, None);
            return;
        }
        {
            let mut state = self.state.lock();
            state.pending.retain(|p| p.view.id != id);
            if let Some(subject) = grant {
                state.grants.insert(subject);
            }
        }
        self.push(SessionUpdateKind::PermissionResolved {
            id,
            decision: decision.wire().into(),
        });
        // omp's select carries no reason; tell the model the same way Codex does.
        if let Decision::Deny {
            reason: Some(reason),
        } = &decision
        {
            let _ = client
                .send(json!({"type": "steer", "message": format!("我拒绝了这次操作：{reason}")}));
        }
        self.resume_running();
    }

    /// B1-3 (A2): the question stays open until the answer is written; one
    /// that could not be written can be answered again.
    fn answer(&mut self, id: String, answer: Answer) {
        if !self.state.lock().questions.iter().any(|q| q.id == id) {
            return;
        }
        let (payload, outcome) = match answer {
            Answer::Value(value) => (json!({"value": value}), "answered"),
            Answer::Confirmed(confirmed) => (json!({"confirmed": confirmed}), "answered"),
            Answer::Cancelled => (json!({"cancelled": true}), "cancelled"),
        };
        let Some(client) = self.client() else {
            // The connection is gone, and the question with it.
            self.state.lock().questions.retain(|q| q.id != id);
            self.recoverable("回答没送出去：这个问题已随连接结束".to_string());
            self.push(SessionUpdateKind::QuestionResolved {
                id,
                outcome: "cancelled".into(),
            });
            self.resume_running();
            return;
        };
        if let Err(error) = client.answer_ui(&id, payload) {
            self.recoverable(format!("回答没送出去：{error}；问题还在，可以再答一次"));
            return;
        }
        self.state.lock().questions.retain(|q| q.id != id);
        self.push(SessionUpdateKind::QuestionResolved {
            id,
            outcome: outcome.into(),
        });
        self.resume_running();
    }

    /// Back to running once nothing waits for the user.
    fn resume_running(&self) {
        let (active, waiting) = {
            let state = self.state.lock();
            (
                state.active_turn.is_some(),
                !state.pending.is_empty() || !state.questions.is_empty(),
            )
        };
        if active && !waiting {
            self.status(TaskStatus::Running, None);
        }
    }

    async fn receive(&mut self, frame: Value) {
        match s(&frame, "type").unwrap_or("") {
            "prompt_result" => {
                // B1-7: one without an id still ends the prompt that is
                // waiting, or the turn would run for ever.
                let ours = match s(&frame, "id") {
                    Some(id) => Some(id) == self.prompt_id.as_deref(),
                    None => self.prompt_id.is_some(),
                };
                if ours {
                    let status = frame.get("status").cloned();
                    let error = s(&frame, "error").map(str::to_string);
                    // Absent on older omp: nothing to wait for then.
                    self.state.lock().settled = frame
                        .get("sessionSettled")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    self.turn_result(status, error).await;
                }
            }
            "session_settled" => {
                let mut state = self.state.lock();
                if !state.settled && state.active_turn.is_none() {
                    state.idle_since = now_ms();
                }
                state.settled = true;
            }
            // Async work woke the session: a turn of omp's own, with no
            // `prompt_result` to end it.
            "agent_start"
                if self.prompt_id.is_none() && self.state.lock().active_turn.is_none() =>
            {
                self.begin_turn();
                self.own_turn = true;
            }
            "agent_end" if self.own_turn => self.turn_result(Some(json!("completed")), None).await,
            "extension_ui_request" => self.ui_request(frame),
            "response" => {}
            kind => {
                if kind == "tool_execution_start" {
                    self.last_tool = s(&frame, "toolCallId").map(str::to_string);
                }
                let todo = kind == "tool_execution_end" && s(&frame, "toolName") == Some("todo");
                match self.mapper.map(&frame) {
                    Mapped::Updates(updates) => {
                        for update in updates {
                            self.remember(&update);
                            self.push(update);
                        }
                    }
                    Mapped::Ignored => {}
                }
                if todo {
                    self.refresh_state().await;
                }
            }
        }
    }

    fn ui_request(&mut self, request: Value) {
        let id = s(&request, "id").unwrap_or_default().to_string();
        let method = s(&request, "method").unwrap_or("");
        if let Some(approval) = ToolApproval::parse(&request) {
            let granted = approval
                .session
                .as_ref()
                .filter(|(subject, _)| self.state.lock().grants.contains(subject))
                .cloned();
            if let (Some((subject, label)), Some(client)) = (granted, self.client()) {
                let _ = client.answer_ui(&id, json!({"value": label}));
                self.push(SessionUpdateKind::AutoApproved {
                    id,
                    tool_call_id: self.last_tool.clone(),
                    kind: approval.tool.clone(),
                    summary: approval.summary.clone(),
                    subject,
                });
                return;
            }
            let view = PendingPermission {
                id: id.clone(),
                kind: approval.tool.clone(),
                summary: approval.summary.clone(),
                tool_call_id: self.last_tool.clone(),
                options: approval.options(),
                subagent: None,
            };
            self.push(SessionUpdateKind::PermissionRequest {
                id,
                tool_call_id: view.tool_call_id.clone(),
                kind: view.kind.clone(),
                summary: view.summary.clone(),
                options: view.options.clone(),
                subagent: None,
            });
            self.state.lock().pending.push(Approval {
                approval,
                view,
                asked_ms: now_ms(),
                claimed: false,
                tried: false,
            });
            self.status(TaskStatus::InputRequired, None);
            return;
        }
        match method {
            "select" | "confirm" | "input" | "editor" => {
                let question = PendingQuestion {
                    id: id.clone(),
                    style: method.to_string(),
                    title: s(&request, "title").unwrap_or("omp 想问你").to_string(),
                    message: s(&request, "message").map(str::to_string),
                    options: request
                        .get("options")
                        .and_then(Value::as_array)
                        .map(|o| {
                            o.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default(),
                    placeholder: s(&request, "placeholder")
                        .or_else(|| s(&request, "prefill"))
                        .map(str::to_string),
                    timeout_ms: request.get("timeout").and_then(Value::as_u64),
                    asked_at_ms: now_ms(),
                };
                self.push(SessionUpdateKind::Question {
                    id,
                    style: question.style.clone(),
                    title: question.title.clone(),
                    message: question.message.clone(),
                    options: question.options.clone(),
                    placeholder: question.placeholder.clone(),
                    timeout_ms: question.timeout_ms,
                });
                self.state.lock().questions.push(question);
                self.status(TaskStatus::InputRequired, None);
            }
            "cancel" => {
                let target = s(&request, "targetId").unwrap_or_default().to_string();
                let (approval, question) = {
                    let mut state = self.state.lock();
                    let approval = state
                        .pending
                        .iter()
                        .position(|p| p.view.id == target)
                        .map(|i| state.pending.remove(i));
                    let question = state
                        .questions
                        .iter()
                        .position(|q| q.id == target)
                        .map(|i| state.questions.remove(i));
                    (approval.is_some(), question.is_some())
                };
                if approval {
                    self.push(SessionUpdateKind::PermissionResolved {
                        id: target.clone(),
                        decision: "cancelled".into(),
                    });
                }
                if question {
                    self.push(SessionUpdateKind::QuestionResolved {
                        id: target,
                        outcome: "timedOut".into(),
                    });
                }
                self.resume_running();
            }
            "notify" => self.push(SessionUpdateKind::Notice {
                level: s(&request, "notifyType").unwrap_or("info").to_string(),
                message: s(&request, "message").unwrap_or_default().to_string(),
            }),
            "open_url" => self.push(SessionUpdateKind::Notice {
                level: "info".into(),
                message: format!(
                    "omp 请求打开链接：{}",
                    s(&request, "launchUrl")
                        .or_else(|| s(&request, "url"))
                        .unwrap_or_default()
                ),
            }),
            // omp's own terminal chrome (Q10 exception, user-approved).
            "setStatus" | "setWidget" | "setTitle" | "set_editor_text" => {}
            _ => {
                // An unknown dialog: decline it so omp does not wait forever, and show it.
                if let Some(client) = self.client() {
                    let _ = client.answer_ui(&id, json!({"cancelled": true}));
                }
                self.push(SessionUpdateKind::Unknown {
                    kind: format!("omp/extension_ui_request/{method}"),
                    payload: request,
                });
            }
        }
    }

    /// `status` is `prompt_result.status`, or `completed` for a turn the
    /// driver itself knows ended (no model run, omp's own turn).
    async fn turn_result(&mut self, status: Option<Value>, error: Option<String>) {
        self.prompt_id = None;
        self.own_turn = false;
        let turn = {
            let mut state = self.state.lock();
            state.idle_since = now_ms();
            state.active_turn.take()
        };
        self.drop_waiting(ANSWER_ENDED_WITH_TURN);
        let (reason, error, raw_status) = prompt_outcome(status.as_ref(), error, self.interrupted);
        if let Some(turn_id) = turn {
            self.push(SessionUpdateKind::TurnEnded {
                turn_id,
                reason,
                error: error.clone().filter(|_| reason == TurnEndReason::Failed),
                raw_status,
            });
        }
        match reason {
            TurnEndReason::Completed => self.status(TaskStatus::Done, None),
            TurnEndReason::Interrupted => self.status(TaskStatus::Interrupted, None),
            TurnEndReason::Failed => self.status(
                TaskStatus::Failed,
                Some(error.unwrap_or_else(|| "omp 这一轮失败了".into())),
            ),
        }
        self.refresh_state().await;
    }

    fn remember(&self, update: &SessionUpdateKind) {
        let mut state = self.state.lock();
        match update {
            SessionUpdateKind::Plan { entries } => state.plan = entries.clone(),
            SessionUpdateKind::Usage {
                context_used,
                context_limit,
                input_tokens,
                output_tokens,
                cached_input_tokens,
            } => {
                state.context_used = context_used.or(state.context_used);
                state.context_limit = context_limit.or(state.context_limit);
                state.input_tokens = input_tokens.or(state.input_tokens);
                state.output_tokens = output_tokens.or(state.output_tokens);
                state.cached_input_tokens = cached_input_tokens.or(state.cached_input_tokens);
            }
            _ => {}
        }
    }

    fn release_actor(&self, id: &str) {
        let mut state = self.state.lock();
        if let Some(pending) = state.pending.iter_mut().find(|p| p.view.id == id) {
            pending.claimed = false;
        }
    }

    /// Approvals matching `matches` end without omp waiting on them; one the
    /// user answered ends as not sent (A2), the rest as `cancelled`.
    fn end_unsent(&self, matches: impl Fn(&Approval) -> bool, unsent: &str) {
        let dropped = {
            let mut state = self.state.lock();
            let (dropped, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut state.pending)
                .into_iter()
                .partition(|p| matches(p));
            state.pending = kept;
            dropped
        };
        for approval in dropped {
            if approval.tried {
                self.push(SessionUpdateKind::PermissionSendFailed {
                    id: approval.view.id,
                    state: PermissionSendState::Ended,
                    reason: unsent.into(),
                });
            } else {
                self.push(SessionUpdateKind::PermissionResolved {
                    id: approval.view.id,
                    decision: "cancelled".into(),
                });
            }
        }
    }

    /// Approvals and questions die with the turn (`unsent`: why an answered
    /// approval's answer never got through).
    fn drop_waiting(&self, unsent: &str) {
        self.end_unsent(|_| true, unsent);
        let questions = std::mem::take(&mut self.state.lock().questions);
        for question in questions {
            self.push(SessionUpdateKind::QuestionResolved {
                id: question.id,
                outcome: "cancelled".into(),
            });
        }
    }

    /// The process ended on its own.
    fn exited(&mut self) {
        self.process = None;
        self.crashes.push_back(now_ms());
        self.prompt_id = None;
        self.own_turn = false;
        let (turn, unsettled) = {
            let mut state = self.state.lock();
            state.alive = false;
            state.idle_since = now_ms();
            let unsettled = !std::mem::replace(&mut state.settled, true);
            (state.active_turn.take(), unsettled)
        };
        self.drop_waiting(ANSWER_ENDED_WITH_CONNECTION);
        if unsettled && turn.is_none() {
            self.push(SessionUpdateKind::Error {
                message: "omp 进程已退出，未结算的后台作业随之结束".into(),
                recoverable: true,
            });
        }
        if let Some(turn_id) = turn {
            let message = "omp 进程已退出".to_string();
            self.push(SessionUpdateKind::TurnEnded {
                turn_id,
                reason: TurnEndReason::Failed,
                error: Some(message.clone()),
                raw_status: None,
            });
            self.status(TaskStatus::Failed, Some(message));
        }
    }

    /// End the process on purpose (idle or close): the next prompt resumes.
    fn end_process(&mut self) {
        // Dropping the guard kills the process; its late output belongs to an
        // old epoch and is ignored.
        self.process = None;
        self.epoch += 1;
        self.own_turn = false;
        let mut state = self.state.lock();
        state.alive = false;
        state.settled = true;
    }

    async fn close(&mut self) {
        let active = self.state.lock().active_turn.is_some();
        if let (true, Some(client)) = (active, self.client()) {
            let abort = client.command("abort", json!({}));
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), abort).await;
        }
        self.end_process();
        let turn = {
            let mut state = self.state.lock();
            state.closed = true;
            state.pending.clear();
            state.questions.clear();
            state.active_turn.take()
        };
        // CU 2026-11-03: the stop closes the driver mid-turn and nothing
        // else will end that turn, so the session kept showing it and its
        // running tool. End it here.
        if let Some(turn_id) = turn {
            self.push(SessionUpdateKind::TurnEnded {
                turn_id,
                reason: TurnEndReason::Interrupted,
                error: None,
                raw_status: None,
            });
        }
    }
}

#[cfg(test)]
#[test]
fn versions_below_the_native_minimum_are_refused() {
    assert!(version_supported("omp/18.12.3\nomp v18.12.3").is_ok());
    assert!(version_supported("omp/18.13.1").is_ok());
    assert!(version_supported("omp/18.10.2")
        .unwrap_err()
        .contains("18.12.0"));
    assert!(version_supported("garbage").is_err());
}

#[cfg(test)]
#[path = "driver_tests.rs"]
mod tests;
