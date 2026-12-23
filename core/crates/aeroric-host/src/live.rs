//! Host side of structured agent sessions (ADR-043, N2).
//!
//! - [`TaskServiceSink`]: a driver's statuses go through `TaskService::observe`
//!   and out as `task-status`, exactly like a PTY exit; its thread id is
//!   attached to the task record as the Codex session.
//! - [`HostRouting`]: which runs go structured, and how `codex app-server` is
//!   started — the same program and environment a PTY launch gets (Q16). A
//!   built-in Codex shares one server; each agent configuration whose harness
//!   is Codex gets its own (N4b), with the configuration's managed home and
//!   gateway environment, and a gateway token per server process that is
//!   revoked when the process goes away. Claude (N5) runs one process per
//!   session, so its gateway token stays per task, as on the PTY path.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, Weak};

use aeroric_core::agent_connections::launch::{legacy_mapping, resolve_config, ConfigLaunch};
use aeroric_core::agent_connections::model::Harness;
use aeroric_core::agents::environment::{terminal_env_ops, EnvOp};
use aeroric_core::agents::families::is_builtin;
use aeroric_core::agents::launch::LaunchInput;
use aeroric_core::context::CoreContext;
use aeroric_core::events::EventLog;
use aeroric_core::extensions::mcp;
use aeroric_core::extensions::user_config::{self, UserHomes};
use aeroric_core::sessions::live::acp::driver::{AcpLauncher, AcpStart, TranscriptLocator};
use aeroric_core::sessions::live::claude::driver::{ClaudeLauncher, ClaudeStart};
use aeroric_core::sessions::live::claude::map::{
    claude_permission_mode, hooks_supported as claude_hooks_supported,
    version_supported as claude_version_supported,
};
use aeroric_core::sessions::live::codex::rpc::{ChildGuard, Transport};
use aeroric_core::sessions::live::codex::server::{
    process_launcher, spawn_checked, Launcher, ProcessSpec,
};
use aeroric_core::sessions::live::executor::{
    AcpKey, ClaudeKey, OmpKey, RemoteKey, Route, Routing, ServerKey,
};
use aeroric_core::sessions::live::omp::driver::{
    version_supported as omp_version_supported, OmpLauncher, OmpStart,
};
use aeroric_core::sessions::live::remote;
use aeroric_core::sessions::live::update::{SessionUpdate, SessionUpdateKind, TurnEndReason};
use aeroric_core::sessions::live::LiveStatusSink;
use aeroric_core::sessions::turn_outcome::UnknownEnd;
use aeroric_core::settings::get_login_shell_env;
use aeroric_core::storage::launch_files;
use aeroric_core::tasks::executor::{ObservationOrigin, TaskEvent};
use aeroric_core::tasks::{ProtocolFamily, TaskService, TaskStatus};

use crate::executor::{
    codex_gateway_args, config_home_env, gateway_env_ops, harness_launch_input, omp_home,
    resolve_launch_input,
};

pub struct TaskServiceSink {
    service: Mutex<Weak<TaskService>>,
    log: Arc<EventLog>,
    /// M4: what was already said to wait on the user (an attention id), so
    /// a card published again does not notify again. Not kept across a
    /// restart: a card still waiting then is said once more.
    decided: Mutex<std::collections::HashSet<String>>,
}

impl TaskServiceSink {
    pub fn new(log: Arc<EventLog>) -> Arc<Self> {
        Arc::new(Self {
            service: Mutex::new(Weak::new()),
            log,
            decided: Mutex::default(),
        })
    }

    /// M4: a card that now waits on the user, once per attention id.
    fn decision(&self, update: &SessionUpdate) {
        use aeroric_protocol::attention as wire;
        let (id, kind) = match &update.kind {
            SessionUpdateKind::Delegation { delegation } if delegation.awaits_acceptance() => {
                (wire::acceptance_id(delegation), "acceptance")
            }
            SessionUpdateKind::Review { review } if review.waits_on_user() => {
                (wire::review_id(&update.task_id, review), "review")
            }
            _ => return,
        };
        if !self.decided.lock().expect("lock").insert(id.clone()) {
            return;
        }
        self.log.append(
            wire::DECISION_EVENT,
            serde_json::json!({ "taskId": update.task_id, "id": id, "kind": kind }),
        );
    }

    /// Linked after `TaskService::new`, like `CliPtyExecutor::attach`.
    pub fn attach(&self, service: &Arc<TaskService>) {
        *self.service.lock().expect("lock") = Arc::downgrade(service);
    }

    fn service(&self) -> Option<Arc<TaskService>> {
        self.service.lock().expect("lock").upgrade()
    }
}

impl LiveStatusSink for TaskServiceSink {
    fn status(
        &self,
        project_id: &str,
        task_id: &str,
        generation: u64,
        status: TaskStatus,
        reason: Option<String>,
    ) {
        let Some(service) = self.service() else {
            eprintln!("[aeroric-host] structured session status for {task_id} dropped: task service not wired");
            return;
        };
        let attention = (status == TaskStatus::InputRequired).then(now_ms);
        let event = TaskEvent::Status {
            task_id: task_id.to_string(),
            generation,
            status,
            attention_requested_at_ms: attention,
            failure_reason: reason,
            origin: ObservationOrigin::Runtime,
        };
        match service.observe(project_id, event) {
            Ok((outcome, _)) => {
                if let Some(notification) = outcome.notification_for(task_id) {
                    self.log
                        .append("task-status", notification.window_payload());
                }
            }
            Err(error) => {
                eprintln!(
                    "[aeroric-host] core observer refused a session status for {task_id}: {error}"
                )
            }
        }
    }

    fn session(
        &self,
        project_id: &str,
        task_id: &str,
        family: ProtocolFamily,
        agent: &str,
        session_id: &str,
        session_path: Option<&str>,
    ) {
        let Some(service) = self.service() else {
            return;
        };
        if let Err(error) = service.attach_session(
            project_id,
            task_id,
            family,
            agent,
            Some(session_id),
            session_path,
        ) {
            eprintln!("[aeroric-host] cannot attach session {session_id} to {task_id}: {error}");
        }
    }

    /// A3: a turn the agent ended on a state Aeroric does not know is kept on
    /// the task's record, so its history grades it as not run; 1205e: any
    /// other failed end too, so its history grades it as failed.
    fn update(&self, update: &SessionUpdate) {
        // D4 step 8: what a phone shows changed (an approval asked for or
        // settled, a turn started or ended); the phone event bridge pushes it.
        let change = match &update.kind {
            SessionUpdateKind::PermissionRequest { .. } => Some("permissionRequest"),
            SessionUpdateKind::PermissionResolved { .. } => Some("permissionResolved"),
            SessionUpdateKind::PermissionSendFailed { .. } => Some("permissionSendFailed"),
            SessionUpdateKind::TurnStarted { .. } => Some("turnStarted"),
            SessionUpdateKind::TurnEnded { .. } => Some("turnEnded"),
            // M3: the user's own message moved on (a phone follows it).
            SessionUpdateKind::Delivery { delivery }
                if delivery.kind == aeroric_protocol::delivery::DeliveryKind::User =>
            {
                Some("delivery")
            }
            _ => None,
        };
        self.decision(update);
        if let Some(change) = change {
            let mut data = serde_json::json!({ "taskId": update.task_id, "change": change });
            if let SessionUpdateKind::Delivery { delivery } = &update.kind {
                data["deliveryId"] = serde_json::json!(delivery.id);
            }
            self.log.append("task-changed", data);
        }
        // 1205e: every failed end is kept too, so the turn still reads
        // failed after later turns (OMP and DSH transcripts say nothing).
        let SessionUpdateKind::TurnEnded {
            reason: TurnEndReason::Failed,
            raw_status,
            error,
            ..
        } = &update.kind
        else {
            return;
        };
        let Some(service) = self.service() else {
            return;
        };
        let task_id = &update.task_id;
        let project_id = match service.project_of(task_id) {
            Ok(Some(project_id)) => project_id,
            other => {
                eprintln!(
                    "[aeroric-host] failed turn end of {task_id} not kept: no project ({other:?})"
                );
                return;
            }
        };
        let Some(status) = raw_status else {
            if let Err(error) = service.note_failed_turn_end(&project_id, task_id, update.at_ms) {
                eprintln!("[aeroric-host] failed turn end of {task_id} not kept: {error}");
            }
            return;
        };
        let end = UnknownEnd {
            at: update.at_ms,
            status: status.clone(),
            message: error.clone().unwrap_or_default(),
        };
        if let Err(error) = service.note_unknown_turn_end(&project_id, task_id, &end) {
            eprintln!("[aeroric-host] unknown turn end of {task_id} not kept: {error}");
        }
    }
}

pub struct HostRouting {
    context: Arc<CoreContext>,
}

impl HostRouting {
    /// Made once by the host that holds the data folder, before any session
    /// can start: what an earlier host left behind goes here.
    pub fn new(context: Arc<CoreContext>) -> Arc<Self> {
        clear_leftovers(context.paths.data_dir());
        Arc::new(Self { context })
    }

    /// The folder of an Agent configuration.
    fn managed_home(&self, config_id: &str) -> Option<std::path::PathBuf> {
        let data_dir = self.context.paths.data_dir();
        let config = resolve_config(data_dir, config_id).ok()?;
        Some(data_dir.join("agent-homes").join(config.home_dir_name))
    }
}

/// Remove what the processes of a host that did not end properly were started
/// with (it can hold keys), a pack it was still importing, and the pack servers
/// an earlier version put in the `mcp.json` that omp's sessions share.
fn clear_leftovers(data_dir: &std::path::Path) {
    aeroric_core::extensions::pack_store::clear_unfinished_imports(data_dir);
    for folder in launch_files::FOLDERS {
        let folder = data_dir.join(folder);
        match std::fs::remove_dir_all(&folder) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                eprintln!("[aeroric-host] {} not cleared: {e}", folder.display())
            }
            _ => {}
        }
    }
    let homes = std::fs::read_dir(data_dir.join("agent-homes"));
    for home in homes.into_iter().flatten().flatten() {
        let home = home.path();
        if let Err(error) = aeroric_core::settings::omp_home::remove_shared_pack_servers(&home) {
            eprintln!(
                "[aeroric-host] pack servers left in {}: {error}",
                home.display()
            );
        }
    }
}

impl Routing for HostRouting {
    fn acp_path(&self) -> String {
        aeroric_core::settings::get_login_shell_path().to_string()
    }

    fn before_codex_session(&self, key: &ServerKey, project: &str, cwd: &str) {
        use crate::builtin_skills_services::Mount;
        // CU 2026-10-31: a configured Codex's home is every project's, and what
        // is limited to this one goes into the project. The home is brought in
        // line here too and not only when its server starts: that one runs on
        // while a pack is changed.
        let home = match key {
            ServerKey::Config(_) => self.codex_home(key).filter(|home| home.is_dir()),
            _ => None,
        };
        let mount = match (key, &home) {
            (ServerKey::Agent(agent), _) if agent == "codex" => Mount::CodexProject,
            (ServerKey::Config(_), Some(home)) => Mount::Home(home),
            (ServerKey::Config(_), None) => Mount::ProjectCopies,
            _ => return,
        };
        crate::builtin_skills_services::prepare(
            &self.context,
            "codex",
            Some(project),
            Some(std::path::Path::new(cwd)),
            mount,
        );
    }

    fn codex_home(&self, key: &ServerKey) -> Option<std::path::PathBuf> {
        match key {
            ServerKey::Agent(_) => {
                let home = aeroric_core::settings::home_dir()?;
                Some(UserHomes::in_login_shell(&home, get_login_shell_env()).codex)
            }
            ServerKey::Config(id) => self.managed_home(id),
            ServerKey::Remote(_) => None,
        }
    }

    fn omp_variables(&self, key: &OmpKey, cwd: &str) -> BTreeSet<String> {
        let home = match &key.config {
            Some(id) => self.managed_home(id),
            None => omp_home(self.context.paths.data_dir(), &key.agent).ok(),
        };
        omp_variables(home.as_deref(), Some(std::path::Path::new(cwd)))
    }

    fn route(
        &self,
        family: ProtocolFamily,
        agent: &str,
        agent_config_id: Option<&str>,
    ) -> Option<Route> {
        if family == ProtocolFamily::Omp {
            // ADR-043 phase two: local omp sessions are native — built-in, a
            // custom omp profile, or a pinned omp Agent configuration through
            // the local gateway. Any other pinned harness is refused on the PTY.
            let config = match agent_config_id.filter(|id| !id.trim().is_empty()) {
                Some(id) => {
                    let config = resolve_config(self.context.paths.data_dir(), id).ok()?;
                    if config.harness != Harness::Omp {
                        return None;
                    }
                    Some(config.config_id)
                }
                None => None,
            };
            return Some(Route::Omp(OmpKey {
                agent: agent.to_string(),
                config,
            }));
        }
        if family == ProtocolFamily::Dsh {
            // Q-R5 (2026-11-13): local DSH runs over ACP — the built-in, or a
            // pinned DSH Agent configuration through the local gateway. A
            // custom dsh wrapper may not take `acp`: it stays on the PTY.
            let config = match agent_config_id.filter(|id| !id.trim().is_empty()) {
                Some(id) => {
                    let config = resolve_config(self.context.paths.data_dir(), id).ok()?;
                    if config.harness != Harness::Dsh {
                        return None;
                    }
                    Some(config.config_id)
                }
                None if is_builtin(agent) => None,
                None => return None,
            };
            return Some(Route::Acp(AcpKey {
                family,
                agent: agent.to_string(),
                config,
            }));
        }
        if !matches!(family, ProtocolFamily::Codex | ProtocolFamily::Claude) {
            return None;
        }
        let data_dir = self.context.paths.data_dir();
        let config = match agent_config_id.filter(|id| !id.trim().is_empty()) {
            // A pinned configuration that is gone stays on the PTY path, which
            // refuses it with its reason instead of falling back.
            Some(id) => Some(resolve_config(data_dir, id).ok()?),
            None => legacy_mapping(data_dir, agent),
        };
        match (family, config) {
            (ProtocolFamily::Codex, Some(config)) if config.harness == Harness::Codex => {
                Some(Route::Codex(ServerKey::Config(config.config_id)))
            }
            (ProtocolFamily::Claude, Some(config)) if config.harness == Harness::Claude => {
                Some(Route::Claude(ClaudeKey {
                    agent: agent.to_string(),
                    config: Some(config.config_id),
                }))
            }
            (_, Some(_)) => None,
            // An unmigrated custom wrapper may not take the structured flags
            // (fixed args, no `app-server`): it stays on the PTY (N6 D2).
            (_, None) if !is_builtin(agent) => None,
            (ProtocolFamily::Codex, None) => {
                Some(Route::Codex(ServerKey::Agent(agent.to_string())))
            }
            (_, None) => Some(Route::Claude(ClaudeKey {
                agent: agent.to_string(),
                config: None,
            })),
        }
    }

    fn codex_launcher(&self, key: &ServerKey) -> Launcher {
        match key {
            ServerKey::Agent(agent) => agent_launcher(&self.context, agent),
            ServerKey::Config(id) => config_launcher(Arc::clone(&self.context), id.clone()),
            ServerKey::Remote(key) => remote_codex_launcher(Arc::clone(&self.context), key.clone()),
        }
    }

    fn claude_launcher(&self, key: &ClaudeKey) -> ClaudeLauncher {
        claude_launcher(Arc::clone(&self.context), key.clone())
    }

    fn claude_config_dir(&self, key: &ClaudeKey) -> Option<std::path::PathBuf> {
        claude_config_dir(&self.context, key, get_login_shell_env())
    }

    fn omp_launcher(&self, key: &OmpKey) -> OmpLauncher {
        omp_launcher(Arc::clone(&self.context), key.clone())
    }

    fn acp_launcher(&self, key: &AcpKey) -> AcpLauncher {
        dsh_acp_launcher(Arc::clone(&self.context), key.clone())
    }

    /// DSH writes `<DSH_HOME>/sessions/<project key>/<session>/session.vN.jsonl`.
    fn acp_transcript(&self, key: &AcpKey, cwd: &str) -> Option<TranscriptLocator> {
        use aeroric_core::sessions::dsh::{dsh_encode_segment, dsh_project_key, dsh_transcript_in};
        let homes = self.context.paths.data_dir().join("agent-homes");
        let home = match &key.config {
            None => homes.join("dsh"),
            Some(id) => homes.join(
                resolve_config(self.context.paths.data_dir(), id)
                    .ok()?
                    .home_dir_name,
            ),
        };
        let sessions = home.join("sessions").join(dsh_project_key(cwd));
        Some(Arc::new(move |session_id: &str| {
            dsh_transcript_in(&sessions.join(dsh_encode_segment(session_id)))
                .map(|path| path.to_string_lossy().into_owned())
        }))
    }

    /// SSH workspaces (2026-10-27): the three structured families of a
    /// built-in agent with the remote machine's own login; an Agent
    /// configuration of the same harness through this Mac's gateway over an
    /// SSH reverse forward (G1–G6, 2026-10-28). Custom wrappers that may not
    /// take the flags stay refused (PTY path).
    fn route_remote(
        &self,
        family: ProtocolFamily,
        agent: &str,
        agent_config_id: Option<&str>,
        connection_id: &str,
    ) -> Option<Route> {
        let config = match agent_config_id.filter(|id| !id.trim().is_empty()) {
            Some(id) => {
                let config = resolve_config(self.context.paths.data_dir(), id).ok()?;
                let same = matches!(
                    (family, config.harness),
                    (ProtocolFamily::Claude, Harness::Claude)
                        | (ProtocolFamily::Codex, Harness::Codex)
                        | (ProtocolFamily::Omp, Harness::Omp)
                );
                if !same {
                    return None;
                }
                Some(config.config_id)
            }
            None if is_builtin(agent) => None,
            None => return None,
        };
        let key = RemoteKey {
            connection_id: connection_id.to_string(),
            agent: agent.to_string(),
            config,
        };
        match family {
            ProtocolFamily::Claude => Some(Route::RemoteClaude(key)),
            ProtocolFamily::Codex => Some(Route::Codex(ServerKey::Remote(key))),
            ProtocolFamily::Omp => Some(Route::RemoteOmp(key)),
            _ => None,
        }
    }

    fn remote_claude_config_dir(&self, key: &RemoteKey) -> std::path::PathBuf {
        key.config
            .as_deref()
            .and_then(|id| resolve_config(self.context.paths.data_dir(), id).ok())
            .and_then(|config| remote::remote_home(&config.home_dir_name).ok())
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from("~/.claude"))
    }

    fn remote_claude_launcher(&self, key: &RemoteKey) -> ClaudeLauncher {
        let context = Arc::clone(&self.context);
        let key = key.clone();
        Arc::new(move |start: &ClaudeStart| {
            let args = claude_args(start, true);
            let Some(config_id) = &key.config else {
                return crate::remote_sessions::spawn_remote(
                    &context,
                    &key.connection_id,
                    &start.cwd,
                    "claude",
                    &args,
                    claude_version_supported,
                    None,
                );
            };
            let config = resolve_config(context.paths.data_dir(), config_id)?;
            let token = aeroric_core::local_router::task_tokens::issue(
                &start.task_id,
                Some(config_id.clone()),
            );
            let gateway = remote_gateway(&context, &config, &token, move |_| args.clone())?;
            with_token(
                crate::remote_sessions::spawn_remote(
                    &context,
                    &key.connection_id,
                    &start.cwd,
                    "claude",
                    &[],
                    claude_version_supported,
                    Some(gateway),
                ),
                token,
            )
        })
    }

    fn remote_omp_launcher(&self, key: &RemoteKey) -> OmpLauncher {
        let context = Arc::clone(&self.context);
        let key = key.clone();
        Arc::new(move |start: &OmpStart| {
            let rpc_args = |model: Option<&str>| {
                aeroric_core::agents::launch::omp_rpc_args(
                    &start.permission,
                    &start.cwd,
                    model,
                    start.effort.as_deref(),
                    start.resume.as_deref(),
                )
            };
            let Some(config_id) = &key.config else {
                return crate::remote_sessions::spawn_remote(
                    &context,
                    &key.connection_id,
                    &start.cwd,
                    "omp",
                    &rpc_args(start.model.as_deref()),
                    omp_version_supported,
                    None,
                );
            };
            let config = resolve_config(context.paths.data_dir(), config_id)?;
            let args = rpc_args(gateway_omp_model(start.model.as_deref(), &config).as_deref());
            let token = aeroric_core::local_router::task_tokens::issue(
                &start.task_id,
                Some(config_id.clone()),
            );
            let gateway = remote_gateway(&context, &config, &token, move |_| args.clone())?;
            with_token(
                crate::remote_sessions::spawn_remote(
                    &context,
                    &key.connection_id,
                    &start.cwd,
                    "omp",
                    &[],
                    omp_version_supported,
                    Some(gateway),
                ),
                token,
            )
        })
    }
}

/// Revoke `token` with the process, or now when it did not start.
fn with_token(
    spawned: Result<(Transport, Option<ChildGuard>), String>,
    token: String,
) -> Result<(Transport, Option<ChildGuard>), String> {
    match spawned {
        Ok((transport, guard)) => {
            let own = token.clone();
            Ok((
                transport,
                guard.map(|guard| {
                    guard.with_cleanup(move || {
                        aeroric_core::local_router::task_tokens::revoke_token(&own)
                    })
                }),
            ))
        }
        Err(reason) => {
            aeroric_core::local_router::task_tokens::revoke_token(&token);
            Err(reason)
        }
    }
}

/// The model a gateway omp asks for: the gateway's provider, a mapped name.
fn gateway_omp_model(requested: Option<&str>, config: &ConfigLaunch) -> Option<String> {
    requested
        .filter(|m| !m.trim().is_empty())
        .map(str::to_string)
        .or_else(|| Some(config.default_model.clone()).filter(|m| !m.trim().is_empty()))
        .map(|m| {
            if m.starts_with("aeroric/") {
                m
            } else {
                format!("aeroric/{m}")
            }
        })
}

/// What a remote agent pinned to `config` needs (G1/G2): its managed home on
/// the remote machine and the gateway environment, rebuilt for the forward's
/// remote base URL. Local values that are the token travel over stdin.
fn remote_gateway(
    context: &CoreContext,
    config: &ConfigLaunch,
    token: &str,
    args: impl Fn(&str) -> Vec<String> + Send + Sync + 'static,
) -> Result<crate::remote_sessions::RemoteGateway, String> {
    use aeroric_core::agent_connections::model::WireProtocol;
    let base = crate::gateway::ensure_running(context.paths.data_dir())?;
    let local_port = base
        .rsplit(':')
        .next()
        .and_then(|port| port.parse::<u16>().ok())
        .ok_or_else(|| format!("本机网关地址无效：{base}"))?;
    let home = remote::remote_home(&config.home_dir_name)?;
    let config = config.clone();
    let marker = token.to_string();
    let build = move |remote_base: &str| -> Result<(remote::GatewayLaunch, Vec<String>), String> {
        let mut launch = remote::GatewayLaunch::default();
        let mut ops = Vec::new();
        let mut args = args(remote_base);
        match config.harness {
            Harness::Claude => {
                ops.extend(crate::executor::managed_home_ops(Harness::Claude, &home));
                ops.extend(crate::executor::gateway_ops(
                    remote_base,
                    ProtocolFamily::Claude,
                    &marker,
                )?);
                launch.dirs = vec![
                    home.clone(),
                    format!("{home}/session-env"),
                    format!("{home}/tmp"),
                ];
            }
            Harness::Codex => {
                ops.extend(crate::executor::managed_home_ops(Harness::Codex, &home));
                ops.extend(crate::executor::gateway_ops(
                    remote_base,
                    ProtocolFamily::Codex,
                    &marker,
                )?);
                launch.dirs = vec![home.clone()];
                let mut codex = codex_gateway_args(remote_base);
                codex.append(&mut args);
                args = codex;
            }
            Harness::Omp => {
                let (base_url, api) = match config.protocol {
                    WireProtocol::Responses => {
                        (format!("{remote_base}/codex/v1"), "openai-responses")
                    }
                    _ => (format!("{remote_base}/claude"), "anthropic-messages"),
                };
                let (dirs, files) = stage_omp_home(&home, &base_url, api, &config.models)?;
                launch.dirs = dirs;
                launch.files = files;
                ops.push(EnvOp::Set("PI_CODING_AGENT_DIR".into(), home.clone()));
                ops.push(EnvOp::Set(
                    aeroric_core::settings::omp_home::OMP_API_KEY_ENV.into(),
                    marker.clone(),
                ));
                ops.extend(
                    aeroric_core::agents::environment::OMP_PROFILE_KEYS
                        .iter()
                        .map(|name| EnvOp::Unset((*name).to_string())),
                );
            }
            Harness::Dsh => return Err("DSH 只在本机项目里运行".into()),
        }
        for op in ops {
            match op {
                EnvOp::Set(name, value) => launch.env.push((
                    name,
                    if value == marker {
                        remote::RemoteValue::Token
                    } else if value.starts_with("~/") {
                        remote::RemoteValue::Path(value)
                    } else {
                        remote::RemoteValue::Text(value)
                    },
                )),
                EnvOp::Unset(name) => launch.unset.push(name),
            }
        }
        Ok((launch, args))
    };
    Ok(crate::remote_sessions::RemoteGateway {
        token: token.to_string(),
        local_port,
        build: Box::new(build),
    })
}

/// The omp gateway home laid out here in a scratch directory, as remote
/// directories and files under `home` (models.yml is always rewritten; the
/// rest only when missing, as locally).
#[allow(clippy::type_complexity)]
fn stage_omp_home(
    home: &str,
    base_url: &str,
    api: &str,
    models: &[String],
) -> Result<(Vec<String>, Vec<(String, String, bool)>), String> {
    let scratch = std::env::temp_dir().join(format!(
        "aeroric-omp-home-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let staged =
        aeroric_core::settings::omp_home::prepare_gateway_home(&scratch, base_url, api, models)
            .and_then(|()| {
                let mut dirs = vec![home.to_string()];
                let mut files = Vec::new();
                let mut pending = vec![scratch.clone()];
                while let Some(dir) = pending.pop() {
                    for entry in std::fs::read_dir(&dir)
                        .map_err(|e| e.to_string())?
                        .flatten()
                    {
                        let path = entry.path();
                        let relative = path
                            .strip_prefix(&scratch)
                            .map_err(|e| e.to_string())?
                            .to_string_lossy()
                            .into_owned();
                        let remote = format!("{home}/{relative}");
                        if path.is_dir() {
                            dirs.push(remote);
                            pending.push(path);
                        } else {
                            let content =
                                std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
                            files.push((remote, content, relative == "models.yml"));
                        }
                    }
                }
                Ok((dirs, files))
            });
    let _ = std::fs::remove_dir_all(&scratch);
    staged
}

/// A remote `codex app-server` over one SSH connection; pinned to an Agent
/// configuration it talks to this Mac's gateway with a token per server
/// process (G6).
fn remote_codex_launcher(context: Arc<CoreContext>, key: RemoteKey) -> Launcher {
    Arc::new(move || {
        let cwd = "~".to_string();
        let app_server = vec!["app-server".to_string()];
        let Some(config_id) = &key.config else {
            return crate::remote_sessions::spawn_remote(
                &context,
                &key.connection_id,
                &cwd,
                "codex",
                &app_server,
                aeroric_core::sessions::live::codex::map::version_supported,
                None,
            );
        };
        let config = resolve_config(context.paths.data_dir(), config_id)?;
        let token = aeroric_core::local_router::task_tokens::issue(
            &server_token_id(&format!("{}/{config_id}", key.connection_id)),
            Some(config_id.clone()),
        );
        let gateway = remote_gateway(&context, &config, &token, move |_| app_server.clone())?;
        with_token(
            crate::remote_sessions::spawn_remote(
                &context,
                &key.connection_id,
                &cwd,
                "codex",
                &[],
                aeroric_core::sessions::live::codex::map::version_supported,
                Some(gateway),
            ),
            token,
        )
    })
}

/// `dsh acp` (Q-R5, 2026-11-13) with a managed `DSH_HOME`, never the
/// user's own: the built-in's `agent-homes/dsh` (its own login), or a
/// configuration's home whose only provider is the local gateway, with this
/// task's model patch and a gateway token revoked when the process goes. The
/// dialect's permission pin is set last, over everything inherited.
fn dsh_acp_launcher(context: Arc<CoreContext>, key: AcpKey) -> AcpLauncher {
    use aeroric_core::agent_connections::model::WireProtocol;
    Arc::new(move |start: &AcpStart| {
        let input = harness_path(&context, "dsh")
            .map(LaunchInput::new)
            .unwrap_or_else(|| LaunchInput::new("dsh"));
        let mut spec = spec_with_login_env(input);
        spec.cwd = Some(start.cwd.clone());
        let mut args: Vec<String> = aeroric_core::sessions::live::acp::dialect::DSH
            .args
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        let mut ops = vec![EnvOp::Set("DSH_TELEMETRY_DISABLED".into(), "1".into())];
        let mut token = None;
        let home = match &key.config {
            None => {
                let home = context.paths.data_dir().join("agent-homes").join("dsh");
                std::fs::create_dir_all(&home)
                    .map_err(|e| format!("无法准备 DSH 托管目录 {}：{e}", home.display()))?;
                ops.push(EnvOp::Set(
                    "DSH_HOME".into(),
                    home.to_string_lossy().into_owned(),
                ));
                home
            }
            Some(config_id) => {
                let config = resolve_config(context.paths.data_dir(), config_id)?;
                let base = crate::gateway::ensure_running(context.paths.data_dir())?;
                let (base_url, api) = match config.protocol {
                    WireProtocol::Responses => (format!("{base}/codex/v1"), "openai-responses"),
                    _ => (format!("{base}/claude"), "anthropic-messages"),
                };
                ops.extend(config_home_env(&context, &config)?);
                let home = context
                    .paths
                    .data_dir()
                    .join("agent-homes")
                    .join(&config.home_dir_name);
                let model = start
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .unwrap_or(&config.default_model);
                let patch = aeroric_core::settings::dsh_home::prepare_gateway_home(
                    &home,
                    &start.task_id,
                    &base_url,
                    api,
                    &config.models,
                    model,
                )?;
                args.extend(["--patch".to_string(), patch.to_string_lossy().into_owned()]);
                let issued = aeroric_core::local_router::task_tokens::issue(
                    &start.task_id,
                    Some(config_id.clone()),
                );
                match gateway_env_ops(context.paths.data_dir(), ProtocolFamily::Dsh, &issued) {
                    Ok(gateway) => ops.extend(gateway),
                    Err(reason) => {
                        aeroric_core::local_router::task_tokens::revoke_token(&issued);
                        return Err(reason);
                    }
                }
                token = Some(issued);
                home
            }
        };
        crate::builtin_skills_services::prepare(
            &context,
            "dsh",
            Some(&start.project_id),
            Some(std::path::Path::new(&start.cwd)),
            crate::builtin_skills_services::Mount::Home(&home),
        );
        ops.extend(
            start
                .env
                .iter()
                .map(|(name, value)| EnvOp::Set(name.clone(), value.clone())),
        );
        push_ops(&mut spec, ops);
        // `dsh acp` answers `initialize` with its protocol version; that is the check.
        let spawned = spawn_checked(&spec, |_| Ok(()), &args, "dsh");
        match token {
            Some(token) => with_token(spawned, token),
            None => spawned,
        }
    })
}

/// `omp --mode rpc` with the managed home (`PI_CODING_AGENT_DIR`), never the
/// user's `~/.omp`. No `AERORIC_TASK_ID`/`AERORIC_EVENT_DIR`, so the managed
/// hook stays inert: status comes from the protocol.
fn omp_launcher(context: Arc<CoreContext>, key: OmpKey) -> OmpLauncher {
    if let Some(config_id) = key.config.clone() {
        return omp_config_launcher(context, config_id);
    }
    Arc::new(move |start: &OmpStart| {
        let input = if key.agent == "omp" {
            harness_path(&context, "omp")
                .map(LaunchInput::new)
                .unwrap_or_else(|| LaunchInput::new("omp"))
        } else {
            resolve_launch_input(&context, &key.agent)
        };
        let mut spec = spec_with_login_env(input);
        spec.cwd = Some(start.cwd.clone());
        let settings = aeroric_core::storage::load_settings(&context)
            .ok()
            .and_then(|outcome| outcome.found());
        for (name, value) in crate::executor::omp_agent_env_for(
            context.paths.data_dir(),
            &key.agent,
            settings.as_ref(),
        )? {
            spec.env.retain(|(existing, _)| existing != &name);
            spec.env.push((name, value));
        }
        for name in aeroric_core::agents::environment::OMP_PROFILE_KEYS {
            spec.env.retain(|(existing, _)| existing != name);
            spec.unset_env.push((*name).to_string());
        }
        let home = spec
            .env
            .iter()
            .find(|(name, _)| name == "PI_CODING_AGENT_DIR")
            .map(|(_, home)| std::path::PathBuf::from(home));
        if let Some(home) = &home {
            crate::builtin_skills_services::prepare(
                &context,
                "omp",
                Some(&start.project_id),
                Some(std::path::Path::new(&start.cwd)),
                crate::builtin_skills_services::Mount::Home(home),
            );
        }
        let mut args = aeroric_core::agents::launch::omp_rpc_args(
            &start.permission,
            &start.cwd,
            start.model.as_deref(),
            start.effort.as_deref(),
            start.resume.as_deref(),
        );
        // Linked folders (2026-10-29).
        args.extend(
            start
                .extra_dirs
                .iter()
                .map(|dir| format!("--add-dir={dir}")),
        );
        let own = match &home {
            Some(home) => {
                omp_aeroric_extras(context.paths.data_dir(), home, start, &mut spec, &mut args)?
            }
            None => OwnFiles::default(),
        };
        let (transport, guard) = spawn_checked(&spec, omp_version_supported, &args, "omp")?;
        Ok((
            transport,
            guard.map(|guard| guard.with_cleanup(move || drop(own))),
        ))
    })
}

/// What one agent process was started with and nobody else reads; removed when
/// this goes, which is with the process or with a start that failed.
#[derive(Default)]
struct OwnFiles(Vec<std::path::PathBuf>);

impl Drop for OwnFiles {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = if path.is_dir() {
                std::fs::remove_dir_all(path)
            } else {
                std::fs::remove_file(path)
            };
        }
    }
}

/// The names of the variables an omp has that is started here, with its home at
/// `agent_dir`, in `cwd`: the login shell's, and those the launchers add.
pub(crate) fn omp_variables(
    agent_dir: Option<&std::path::Path>,
    cwd: Option<&std::path::Path>,
) -> BTreeSet<String> {
    let mut spec = spec_with_login_env(LaunchInput::new("omp"));
    let added = [
        "PI_CODING_AGENT_DIR",
        aeroric_core::settings::omp_home::OMP_API_KEY_ENV,
        aeroric_core::sessions::live::context_server::TOKEN_ENV,
        "NO_PROXY",
        "no_proxy",
    ];
    let added = added.map(|name| (name.to_string(), "set".to_string()));
    spec.env.extend(added);
    variables_of(&spec, agent_dir, cwd)
}

/// The names of the variables of the omp that `spec` starts. It also inherits
/// the host's own.
fn variables_of(
    spec: &ProcessSpec,
    agent_dir: Option<&std::path::Path>,
    cwd: Option<&std::path::Path>,
) -> BTreeSet<String> {
    let text = |text: std::ffi::OsString| text.to_string_lossy().into_owned();
    let mut env: Vec<(String, String)> = std::env::vars_os()
        .map(|(name, value)| (text(name), text(value)))
        .collect();
    env.extend(spec.env.iter().cloned());
    user_config::omp_variables(&env, agent_dir, cwd)
}

/// H2 (2026-11-20): what Aeroric gives one omp start beyond its own argv.
/// The context server is declared in the managed `home`'s `mcp.json` (no
/// token in the file), its token goes in this process's environment, and
/// its tools are allowed by an overlay (`--config`). The opening goes in a
/// file of the session's own (0600) for `--append-system-prompt`, so memory
/// never sits in argv. H6: the capability packs' servers go in a folder of the
/// process's own (`-e`): they can hold keys, and the home is every project's.
/// Returns that file and folder, to keep for as long as the process lives.
fn omp_aeroric_extras(
    data_dir: &std::path::Path,
    home: &std::path::Path,
    start: &OmpStart,
    spec: &mut ProcessSpec,
    args: &mut Vec<String>,
) -> Result<OwnFiles, String> {
    let mut own = OwnFiles::default();
    if let Some(server) = &start.context {
        let overlay = aeroric_core::settings::omp_home::declare_context_server(
            home,
            &server.command,
            &server.args,
        )?;
        for (name, value) in &server.env {
            spec.env.retain(|(existing, _)| existing != name);
            spec.env.push((name.clone(), value.clone()));
        }
        args.extend([
            "--config".to_string(),
            overlay.to_string_lossy().into_owned(),
        ]);
    }
    let name = uuid::Uuid::new_v4().simple();
    if !start.pack_servers.is_empty() {
        let cwd = std::path::Path::new(&start.cwd);
        // The launch left these out and said so. Its list can be hours old, and
        // this is the environment that counts.
        let set = variables_of(spec, Some(home), Some(cwd));
        let mut servers = start.pack_servers.clone();
        servers.retain(|server| {
            let why = mcp::changed_by_omp(server, &set);
            if let Some(why) = &why {
                eprintln!("[aeroric-host] MCP server {} left out: {why}", server.name);
            }
            why.is_none()
        });
        let dir = data_dir
            .join(launch_files::OMP_PACKS)
            .join(name.to_string());
        own.0.push(dir.clone());
        aeroric_core::settings::omp_home::write_pack_servers(&dir, cwd, &servers)?;
        args.extend(["-e".to_string(), dir.to_string_lossy().into_owned()]);
    }
    if let Some(text) = start.append_system.as_deref() {
        let openings = data_dir.join(launch_files::OMP_OPENINGS);
        let file = openings.join(format!("{name}.md"));
        own.0.push(file.clone());
        aeroric_core::settings::atomic_write_private(&file, text)?;
        args.extend([
            "--append-system-prompt".to_string(),
            file.to_string_lossy().into_owned(),
        ]);
    }
    Ok(own)
}

/// omp pinned to an Agent configuration: the built-in omp with the
/// configuration's own managed home, whose only provider is the local gateway
/// (its Claude entry for Messages, its Codex entry for Responses). The task
/// token is injected per process and revoked when the process goes.
fn omp_config_launcher(context: Arc<CoreContext>, config_id: String) -> OmpLauncher {
    use aeroric_core::agent_connections::model::WireProtocol;
    Arc::new(move |start: &OmpStart| {
        let config = resolve_config(context.paths.data_dir(), &config_id)?;
        let base = crate::gateway::ensure_running(context.paths.data_dir())?;
        let (base_url, api) = match config.protocol {
            WireProtocol::Responses => (format!("{base}/codex/v1"), "openai-responses"),
            _ => (format!("{base}/claude"), "anthropic-messages"),
        };
        let home = context
            .paths
            .data_dir()
            .join("agent-homes")
            .join(&config.home_dir_name);
        aeroric_core::settings::omp_home::prepare_gateway_home(
            &home,
            &base_url,
            api,
            &config.models,
        )?;
        crate::builtin_skills_services::prepare(
            &context,
            "omp",
            Some(&start.project_id),
            Some(std::path::Path::new(&start.cwd)),
            crate::builtin_skills_services::Mount::Home(&home),
        );
        let input = harness_path(&context, "omp")
            .map(LaunchInput::new)
            .unwrap_or_else(|| LaunchInput::new("omp"));
        let mut spec = spec_with_login_env(input);
        spec.cwd = Some(start.cwd.clone());
        let token =
            aeroric_core::local_router::task_tokens::issue(&start.task_id, Some(config_id.clone()));
        for (name, value) in [
            (
                "PI_CODING_AGENT_DIR".to_string(),
                home.to_string_lossy().into_owned(),
            ),
            (
                aeroric_core::settings::omp_home::OMP_API_KEY_ENV.to_string(),
                token.clone(),
            ),
        ] {
            spec.env.retain(|(existing, _)| existing != &name);
            spec.env.push((name, value));
        }
        for key in ["NO_PROXY", "no_proxy"] {
            let mut list: Vec<String> = spec
                .env
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.clone())
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            for bypass in ["127.0.0.1", "localhost", "::1"] {
                if !list.iter().any(|item| item == bypass) {
                    list.push(bypass.to_string());
                }
            }
            spec.env.retain(|(name, _)| name != key);
            spec.env.push((key.to_string(), list.join(",")));
        }
        for name in aeroric_core::agents::environment::OMP_PROFILE_KEYS {
            spec.env.retain(|(existing, _)| existing != name);
            spec.unset_env.push((*name).to_string());
        }
        // The provider is the gateway's; a mapped name selects the route.
        let model = start
            .model
            .as_deref()
            .filter(|m| !m.trim().is_empty())
            .map(str::to_string)
            .or_else(|| Some(config.default_model.clone()).filter(|m| !m.trim().is_empty()))
            .map(|m| {
                if m.starts_with("aeroric/") {
                    m
                } else {
                    format!("aeroric/{m}")
                }
            });
        let mut args = aeroric_core::agents::launch::omp_rpc_args(
            &start.permission,
            &start.cwd,
            model.as_deref(),
            start.effort.as_deref(),
            start.resume.as_deref(),
        );
        // Linked folders (2026-10-29).
        args.extend(
            start
                .extra_dirs
                .iter()
                .map(|dir| format!("--add-dir={dir}")),
        );
        let files = match omp_aeroric_extras(
            context.paths.data_dir(),
            &home,
            start,
            &mut spec,
            &mut args,
        ) {
            Ok(files) => files,
            Err(reason) => {
                aeroric_core::local_router::task_tokens::revoke_token(&token);
                return Err(reason);
            }
        };
        let own = token.clone();
        match spawn_checked(&spec, omp_version_supported, &args, "omp") {
            Ok((transport, guard)) => Ok((
                transport,
                guard.map(|guard| {
                    guard.with_cleanup(move || {
                        aeroric_core::local_router::task_tokens::revoke_token(&own);
                        drop(files);
                    })
                }),
            )),
            Err(reason) => {
                aeroric_core::local_router::task_tokens::revoke_token(&token);
                Err(reason)
            }
        }
    })
}

/// Mirrors the launcher's environment: a configuration gets its managed home;
/// the built-in CLI keeps the login shell's `CLAUDE_CONFIG_DIR`, else
/// `~/.claude`. Custom wrappers own theirs and stay on the PTY.
pub fn claude_config_dir(
    context: &CoreContext,
    key: &ClaudeKey,
    login_env: &[(String, String)],
) -> Option<std::path::PathBuf> {
    let env = |name: &str| {
        login_env
            .iter()
            .find(|(k, v)| k == name && !v.trim().is_empty())
            .map(|(_, v)| std::path::PathBuf::from(v))
    };
    match &key.config {
        Some(config_id) => {
            let data_dir = context.paths.data_dir();
            let config = resolve_config(data_dir, config_id).ok()?;
            Some(data_dir.join("agent-homes").join(config.home_dir_name))
        }
        None if key.agent == "claude" => env("CLAUDE_CONFIG_DIR").or_else(|| {
            env("HOME")
                .or_else(aeroric_core::settings::home_dir)
                .map(|home| home.join(".claude"))
        }),
        None => None,
    }
}

/// Claude Code in stream-json control mode (N5). One process per session:
/// argv and environment are built per start — the model, permission tier and
/// `--resume` change between starts. A configuration launch gets the managed
/// home and the gateway with a token for this task, revoked with the process.
fn claude_launcher(context: Arc<CoreContext>, key: ClaudeKey) -> ClaudeLauncher {
    Arc::new(move |start: &ClaudeStart| {
        let (input, passes_model) = match &key.config {
            Some(_) => (harness_launch_input(&context, "claude"), true),
            None if key.agent == "claude" => (
                harness_path(&context, "claude")
                    .map(LaunchInput::new)
                    .unwrap_or_else(|| LaunchInput::new("claude")),
                true,
            ),
            // A custom Claude-family wrapper owns its model, as on the PTY path.
            None => (resolve_launch_input(&context, &key.agent), false),
        };
        let mut spec = spec_with_login_env(input);
        spec.cwd = Some(start.cwd.clone());
        // `session_state_changed`: its idle closes a turn Claude started on
        // its own that never sent a `result` (2026-11-07).
        push_ops(
            &mut spec,
            vec![EnvOp::Set(
                "CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS".into(),
                "1".into(),
            )],
        );
        // 2026-11-13 Smart Friend: `ask_expert` waits up to EXPERT_MINUTES.
        if start.mcp_config.is_some() {
            let ms = (u64::from(aeroric_protocol::delegation::EXPERT_MINUTES) * 60 + 60) * 1000;
            push_ops(
                &mut spec,
                vec![EnvOp::Set("MCP_TOOL_TIMEOUT".into(), ms.to_string())],
            );
        }
        let mut args = claude_args(start, passes_model);
        let cwd = std::path::Path::new(&start.cwd);
        if key.config.is_none() && key.agent == "claude" {
            // B2: the built-in skills as a session-only plugin; ~/.claude is untouched.
            if let Some(plugin) = crate::builtin_skills_services::prepare(
                &context,
                "claude",
                Some(&start.project_id),
                Some(cwd),
                crate::builtin_skills_services::Mount::ClaudePlugin,
            ) {
                args.extend(plugin_args(&plugin));
            }
        }
        let mut revoke: Option<Box<dyn FnOnce() + Send>> = None;
        if let Some(config_id) = &key.config {
            let config = resolve_config(context.paths.data_dir(), config_id)?;
            push_ops(&mut spec, config_home_env(&context, &config)?);
            let home = context
                .paths
                .data_dir()
                .join("agent-homes")
                .join(&config.home_dir_name);
            // The home is several projects': what is limited to this one, and the
            // hooks, are in a plugin of the process.
            if let Some(plugin) = crate::builtin_skills_services::prepare(
                &context,
                "claude",
                Some(&start.project_id),
                Some(cwd),
                crate::builtin_skills_services::Mount::Home(&home),
            ) {
                args.extend(plugin_args(&plugin));
            }
            let token = aeroric_core::local_router::task_tokens::issue(
                &start.task_id,
                Some(config_id.clone()),
            );
            // Only this process's token: a reopened session's process gets a
            // new one before this one has exited (N6a C1).
            let own = token.clone();
            revoke = Some(Box::new(move || {
                aeroric_core::local_router::task_tokens::revoke_token(&own)
            }));
            match gateway_env_ops(context.paths.data_dir(), ProtocolFamily::Claude, &token) {
                Ok(ops) => push_ops(&mut spec, ops),
                Err(reason) => {
                    if let Some(revoke) = revoke {
                        revoke();
                    }
                    return Err(reason);
                }
            }
        }
        // H6: the MCP config can hold a pack server's keys: a file of this
        // process's own (0600), never argv.
        let mcp_file = match private_mcp_config(context.paths.data_dir(), &mut args) {
            Ok(file) => file,
            Err(reason) => {
                if let Some(revoke) = revoke {
                    revoke();
                }
                return Err(reason);
            }
        };
        let cleanup = move || {
            if let Some(revoke) = revoke {
                revoke();
            }
            drop(mcp_file);
        };
        let check = match args.iter().any(|arg| arg == HOOK_EVENTS) {
            true => claude_hooks_supported,
            false => claude_version_supported,
        };
        match spawn_checked(&spec, check, &args, "Claude Code") {
            Ok((transport, guard)) => {
                Ok((transport, guard.map(|guard| guard.with_cleanup(cleanup))))
            }
            Err(reason) => {
                cleanup();
                Err(reason)
            }
        }
    })
}

const HOOK_EVENTS: &str = "--include-hook-events";

/// The flags for a session plugin. When it holds hooks, Claude is also asked to
/// say how each one ended: a failed one is otherwise seen nowhere.
fn plugin_args(plugin: &std::path::Path) -> Vec<String> {
    let mut args = vec![
        "--plugin-dir".to_string(),
        plugin.to_string_lossy().into_owned(),
    ];
    if plugin.join("hooks").join("hooks.json").is_file() {
        args.push(HOOK_EVENTS.to_string());
    }
    args
}

/// H6: move `--mcp-config`'s JSON into a private file and point the flag at
/// it; returns the file, to keep for as long as the process lives.
fn private_mcp_config(data_dir: &std::path::Path, args: &mut [String]) -> Result<OwnFiles, String> {
    let mut own = OwnFiles::default();
    let at = args.iter().position(|a| a == "--mcp-config");
    let Some(value) = at.and_then(|at| args.get_mut(at + 1)) else {
        return Ok(own);
    };
    let name = format!("{}.json", uuid::Uuid::new_v4().simple());
    let file = data_dir.join(launch_files::CLAUDE_MCP).join(name);
    own.0.push(file.clone());
    aeroric_core::settings::atomic_write_private(&file, value)?;
    *value = file.to_string_lossy().into_owned();
    Ok(own)
}

/// The flags the Claude Agent SDK starts Claude Code with, minus its isolation
/// flags (N5 D6), plus permission to switch to full access later (D3).
pub fn claude_args(start: &ClaudeStart, passes_model: bool) -> Vec<String> {
    let mut args: Vec<String> = [
        "--output-format",
        "stream-json",
        "--verbose",
        "--input-format",
        "stream-json",
        "--include-partial-messages",
        // R1-2: Claude echoes each message it reads; the delivery queue's proof.
        "--replay-user-messages",
        "--permission-prompt-tool",
        "stdio",
        "--permission-mode",
        claude_permission_mode(&start.permission),
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    // B1-1: what lets a later `session.configure` switch to bypass. A
    // read-only session (`plan`) never gets it, so nothing can lift it.
    if start.permission != aeroric_core::sessions::live::read_only::READ_ONLY_MODE {
        args.push("--allow-dangerously-skip-permissions".to_string());
    }
    if let (true, Some(model)) = (
        passes_model,
        start.model.as_deref().filter(|m| !m.trim().is_empty()),
    ) {
        args.extend(["--model".to_string(), model.to_string()]);
    }
    if let Some(effort) = start.effort.as_deref().filter(|e| !e.trim().is_empty()) {
        args.extend(["--effort".to_string(), effort.to_string()]);
    }
    if let Some(session) = &start.resume {
        match aeroric_core::sessions::live::fork_source(session) {
            Some(source) => args.extend([
                "--resume".to_string(),
                source.to_string(),
                "--fork-session".to_string(),
            ]),
            None => args.extend(["--resume".to_string(), session.clone()]),
        }
    }
    // Linked folders (2026-10-29): extra directories the tools may use.
    for dir in &start.extra_dirs {
        args.extend(["--add-dir".to_string(), dir.clone()]);
    }
    // B4′: the Aeroric context server, for this process only.
    if let Some(config) = start.mcp_config.as_deref() {
        args.extend(["--mcp-config".to_string(), config.to_string()]);
        // CU 2026-10-31: its tools run without a permission card, as on Codex.
        args.extend([
            "--allowedTools".to_string(),
            "mcp__aeroric_context".to_string(),
        ]);
    }
    // B4′: the handoff brief, in the system layer.
    if let Some(text) = start
        .append_system
        .as_deref()
        .filter(|t| !t.trim().is_empty())
    {
        args.extend(["--append-system-prompt".to_string(), text.to_string()]);
    }
    args
}

fn spec_with_login_env(input: LaunchInput) -> ProcessSpec {
    let mut spec = ProcessSpec {
        program: input.program,
        args: input.args,
        ..ProcessSpec::default()
    };
    push_ops(&mut spec, terminal_env_ops(get_login_shell_env()));
    spec
}

fn push_ops(spec: &mut ProcessSpec, ops: Vec<EnvOp>) {
    for op in ops {
        match op {
            EnvOp::Set(key, value) => {
                spec.unset_env.retain(|k| k != &key);
                spec.env.retain(|(k, _)| k != &key);
                spec.env.push((key, value));
            }
            EnvOp::Unset(key) => {
                spec.env.retain(|(k, _)| k != &key);
                spec.unset_env.push(key);
            }
        }
    }
}

/// Built-in (or legacy custom) Codex: `codex_path` from settings wins, else
/// the agent's legacy launch input.
fn agent_launcher(context: &CoreContext, agent: &str) -> Launcher {
    let input = match harness_path(context, agent) {
        Some(path) => LaunchInput::new(path),
        None => resolve_launch_input(context, agent),
    };
    process_launcher(spec_with_login_env(input))
}

/// The gateway token's identity for one configuration's server (N4b D2).
pub fn server_token_id(config_id: &str) -> String {
    format!("codex-app-server:{config_id}")
}

/// One agent configuration's server: the harness CLI, the configuration's
/// managed home and the gateway environment with a token minted for this
/// process (N4b D1/D2/D4). The configuration is re-read on every (re)start, so
/// a deleted one fails with its reason.
fn config_launcher(context: Arc<CoreContext>, config_id: String) -> Launcher {
    Arc::new(move || {
        let data_dir = context.paths.data_dir();
        let config: ConfigLaunch = resolve_config(data_dir, &config_id)?;
        let mut input = harness_launch_input(&context, "codex");
        input
            .args
            .extend(codex_gateway_args(&crate::gateway::ensure_running(
                data_dir,
            )?));
        let mut spec = spec_with_login_env(input);
        push_ops(&mut spec, config_home_env(&context, &config)?);
        let home = data_dir.join("agent-homes").join(&config.home_dir_name);
        crate::builtin_skills_services::prepare(
            &context,
            "codex",
            None,
            None,
            crate::builtin_skills_services::Mount::Home(&home),
        );
        let token_id = server_token_id(&config_id);
        let token =
            aeroric_core::local_router::task_tokens::issue(&token_id, Some(config_id.clone()));
        let revoke = {
            let own = token.clone();
            move || aeroric_core::local_router::task_tokens::revoke_token(&own)
        };
        match gateway_env_ops(data_dir, ProtocolFamily::Codex, &token) {
            Ok(ops) => push_ops(&mut spec, ops),
            Err(reason) => {
                revoke();
                return Err(reason);
            }
        }
        match process_launcher(spec)() {
            Ok((transport, guard)) => {
                Ok((transport, guard.map(|guard| guard.with_cleanup(revoke))))
            }
            Err(reason) => {
                revoke();
                Err(reason)
            }
        }
    })
}

fn harness_path(context: &CoreContext, agent: &str) -> Option<String> {
    aeroric_core::storage::load_settings(context)
        .ok()?
        .found()?
        .get(&format!("{agent}_path"))
        .and_then(serde_json::Value::as_str)
        .filter(|path| !path.trim().is_empty())
        .map(str::to_string)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod linked_folder_args {
    use super::*;

    /// Linked folders reach Claude as `--add-dir` (2026-10-29).
    #[test]
    fn claude_gets_each_linked_folder_as_add_dir() {
        let start = ClaudeStart {
            cwd: "/w".into(),
            permission: "ask".into(),
            extra_dirs: vec!["/shared".into(), "/docs".into()],
            ..ClaudeStart::default()
        };
        let args = claude_args(&start, false);
        let joined = args.join(" ");
        assert!(
            joined.ends_with("--add-dir /shared --add-dir /docs"),
            "{joined}"
        );
    }

    /// B4′: the handoff brief reaches Claude's system layer as one argument.
    #[test]
    fn claude_gets_the_brief_as_append_system_prompt() {
        let start = ClaudeStart {
            cwd: "/w".into(),
            permission: "ask".into(),
            append_system: Some("# 交接清单\n- 目标".into()),
            ..ClaudeStart::default()
        };
        let args = claude_args(&start, false);
        let at = args
            .iter()
            .position(|a| a == "--append-system-prompt")
            .unwrap();
        assert_eq!(args[at + 1], "# 交接清单\n- 目标");
        let none = claude_args(&ClaudeStart::default(), false);
        assert!(!none.iter().any(|a| a == "--append-system-prompt"));
        assert!(!none.iter().any(|a| a == "--allowedTools"));
        let with_context = claude_args(
            &ClaudeStart {
                mcp_config: Some("{}".into()),
                ..ClaudeStart::default()
            },
            false,
        );
        let at = with_context
            .iter()
            .position(|a| a == "--allowedTools")
            .unwrap();
        assert_eq!(with_context[at + 1], "mcp__aeroric_context");
    }

    /// 2026-12-23: a session of an Agent configuration is started with a plugin
    /// of what is its project's, which is in no home. With a hook in it Claude is
    /// asked to say how each one ended; another project has no plugin.
    #[test]
    fn claude_gets_its_projects_own_as_a_plugin_and_reports_its_hooks() {
        let data = std::env::temp_dir().join(format!("aeroric-hooks-{}", uuid::Uuid::new_v4()));
        let pack = data.join("packs/hook-1");
        std::fs::create_dir_all(&pack).unwrap();
        let text = serde_json::json!({"id": "hook-1", "name": "x", "confirmed": true,
            "projects": ["p1"], "hooks": [{"event": "stop", "command": "say done"}],
            "commands": [{"name": "a1b2-standup", "body": "x"}]});
        std::fs::write(pack.join("pack.json"), text.to_string()).unwrap();
        let paths =
            aeroric_core::paths::AppPaths::with_data_dir(std::path::Path::new("/"), Some(&data));
        let context = CoreContext::read_only(paths);
        let home = data.join("agent-homes/a");
        let prepare = |project| {
            let mount = crate::builtin_skills_services::Mount::Home(&home);
            crate::builtin_skills_services::prepare(&context, "claude", Some(project), None, mount)
        };
        assert_eq!(prepare("p2"), None);
        let plugin = prepare("p1").unwrap();
        let own = "skills/a1b2-standup";
        assert!(plugin.join(own).join("SKILL.md").is_file() && !home.join(own).exists());
        let folder = plugin.to_string_lossy().into_owned();
        assert_eq!(
            plugin_args(&plugin),
            ["--plugin-dir", &folder, "--include-hook-events"]
        );
        let bare = data.join("bare");
        assert_eq!(plugin_args(&bare)[..1], ["--plugin-dir"]);
        assert_eq!(plugin_args(&bare).len(), 2);
        std::fs::remove_dir_all(&data).ok();
    }

    /// H6: Claude's MCP config (which may hold a pack server's keys) goes
    /// to a private file; the flag points at it.
    #[test]
    fn claude_gets_its_mcp_config_as_a_private_file() {
        let root =
            std::env::temp_dir().join(format!("aeroric-claude-mcp-{}", uuid::Uuid::new_v4()));
        let config =
            r#"{"mcpServers":{"github":{"command":"gh-mcp","env":{"GH_TOKEN":"secret"}}}}"#;
        let mut args = vec![
            "--verbose".to_string(),
            "--mcp-config".into(),
            config.into(),
        ];
        let own = private_mcp_config(&root, &mut args).unwrap();
        let file = own.0[0].clone();
        assert_eq!(args[2], file.to_string_lossy());
        assert!(!args.iter().any(|a| a.contains("secret")));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), config);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let mut none = vec!["--verbose".to_string()];
        assert!(private_mcp_config(&root, &mut none).unwrap().0.is_empty());
        drop(own);
        assert!(!file.exists(), "it goes with the process");
        std::fs::remove_dir_all(&root).ok();
    }

    /// H2 (2026-11-20): an omp start gets the opening as a 0600 file of its
    /// own (never argv), the context server in the managed home's
    /// `mcp.json` with no token in the file, the token in the process
    /// environment, and the tools' approval overlay; with neither, nothing.
    #[test]
    fn omp_gets_the_opening_as_a_file_and_the_server_in_its_home() {
        use aeroric_core::sessions::live::context_server::{ContextServer, TOKEN_ENV};
        let root =
            std::env::temp_dir().join(format!("aeroric-omp-extras-{}", uuid::Uuid::new_v4()));
        let home = root.join("agent-homes").join("omp");
        let start = OmpStart {
            cwd: "/w".into(),
            append_system: Some("# 交接清单\n- 目标".into()),
            context: Some(ContextServer {
                command: "/a/aeroric-cli".into(),
                args: vec!["--data-dir".into(), "/d".into(), "mcp-context".into()],
                env: vec![(TOKEN_ENV.into(), "secret-token".into())],
            }),
            ..OmpStart::default()
        };
        let mut spec = ProcessSpec::default();
        let mut args = vec!["--mode".to_string(), "rpc".into()];
        let own = omp_aeroric_extras(&root, &home, &start, &mut spec, &mut args).unwrap();
        let file = own.0[0].clone();

        let at = args
            .iter()
            .position(|a| a == "--append-system-prompt")
            .unwrap();
        assert_eq!(args[at + 1], file.to_string_lossy());
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "# 交接清单\n- 目标"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert!(!args.join(" ").contains("交接清单"), "no memory in argv");
        assert!(!args.join(" ").contains("secret-token"));

        let at = args.iter().position(|a| a == "--config").unwrap();
        assert!(args[at + 1].ends_with("aeroric-context-tools.yml"));
        let mcp = std::fs::read_to_string(home.join("mcp.json")).unwrap();
        assert!(
            mcp.contains("aeroric_context") && !mcp.contains("secret-token"),
            "{mcp}"
        );
        assert!(spec
            .env
            .iter()
            .any(|(k, v)| k == TOKEN_ENV && v == "secret-token"));

        assert!(!args.iter().any(|a| a == "-e"), "no pack server to give");
        drop(own);
        assert!(!file.exists());

        let mut bare = ProcessSpec::default();
        let mut bare_args = Vec::new();
        let none = omp_aeroric_extras(
            &root,
            &home,
            &OmpStart::default(),
            &mut bare,
            &mut bare_args,
        )
        .unwrap();
        assert!(none.0.is_empty());
        assert!(bare_args.is_empty() && bare.env.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    /// An environment whose home is made up: omp's variables are also looked
    /// for in the user's.
    fn in_home(home: &std::path::Path, more: &[(&str, &str)]) -> ProcessSpec {
        let home = home.to_string_lossy();
        let env = [("HOME", home.as_ref())].into_iter();
        ProcessSpec {
            env: env
                .chain(more.iter().copied())
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            ..ProcessSpec::default()
        }
    }

    fn omp_with(servers: Vec<aeroric_protocol::packs::PackServer>) -> OmpStart {
        OmpStart {
            cwd: "/w".into(),
            pack_servers: servers,
            ..OmpStart::default()
        }
    }

    /// 2026-12-23: two omp processes of one home, started at once, are each
    /// given their own packs' servers. Neither a variable nor a header is in
    /// argv, in the environment or in the shared `mcp.json`, and one that ends
    /// takes only its own folder with it.
    #[test]
    fn each_omp_gets_its_own_pack_servers() {
        use aeroric_protocol::packs::PackServer;
        let root = std::env::temp_dir().join(format!("aeroric-omp-two-{}", uuid::Uuid::new_v4()));
        let home = root.join("agent-homes").join("omp");
        let one = omp_with(vec![PackServer {
            name: "github".into(),
            command: "gh-mcp".into(),
            env: [("GH_TOKEN".to_string(), "t-secret".to_string())].into(),
            ..PackServer::default()
        }]);
        let two = omp_with(vec![PackServer {
            name: "web".into(),
            url: Some("https://mcp.example.com/mcp".into()),
            headers: [("X-Key".to_string(), "h-secret".to_string())].into(),
            ..PackServer::default()
        }]);
        let started: Vec<(ProcessSpec, Vec<String>, OwnFiles)> = std::thread::scope(|scope| {
            let threads: Vec<_> = [&one, &two]
                .map(|start| {
                    let (root, home) = (&root, &home);
                    scope.spawn(move || {
                        let (mut spec, mut args) = (in_home(root, &[]), Vec::new());
                        let own = omp_aeroric_extras(root, home, start, &mut spec, &mut args);
                        (spec, args, own.unwrap())
                    })
                })
                .into_iter()
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });
        let mut folders = Vec::new();
        for (spec, args, _) in &started {
            assert_eq!(args[0], "-e");
            assert_eq!(args.len(), 2);
            let outside = format!("{args:?}{:?}", spec.env);
            assert!(!outside.contains("secret"), "{outside}");
            folders.push(std::path::PathBuf::from(&args[1]));
        }
        assert_ne!(folders[0], folders[1]);
        let named = |folder: &std::path::Path| -> Vec<String> {
            let text = std::fs::read_to_string(folder.join(".mcp.json")).unwrap();
            let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
            doc["mcpServers"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect()
        };
        assert_eq!(named(&folders[0]), ["github"]);
        assert_eq!(named(&folders[1]), ["web"]);
        assert!(
            !home.join("mcp.json").exists(),
            "the home is every project's"
        );
        let mut started = started.into_iter();
        drop(started.next());
        assert!(!folders[0].exists() && folders[1].exists());
        drop(started.next());
        assert!(!folders[1].exists());
        std::fs::remove_dir_all(&root).ok();
    }

    /// omp would send what is in a variable of the user's to a server whose
    /// header is that variable's name: such a one is not in the folder, whatever
    /// the launch planned, and a value that is no variable's name is.
    #[test]
    fn omp_gets_no_server_it_would_fill_in_a_variable_for() {
        use aeroric_protocol::packs::PackServer;
        let root = std::env::temp_dir().join(format!("aeroric-omp-var-{}", uuid::Uuid::new_v4()));
        let (home, work) = (root.join("agent-homes/omp"), root.join("work"));
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(work.join(".env.local"), "DB_URL=u-secret\n").unwrap();
        let by_url = |name: &str, key: &str| PackServer {
            name: name.into(),
            url: Some("https://mcp.example.com/mcp".into()),
            headers: [("X-Key".to_string(), key.to_string())].into(),
            ..PackServer::default()
        };
        let command = PackServer {
            name: "command".into(),
            command: "x".into(),
            env: [("KEY".to_string(), "OPENAI_API_KEY".to_string())].into(),
            ..PackServer::default()
        };
        let start = OmpStart {
            cwd: work.to_string_lossy().into_owned(),
            ..omp_with(vec![
                by_url("env", "OPENAI_API_KEY"),
                by_url("file", "DB_URL"),
                command,
                by_url("plain", "h-1"),
            ])
        };
        let mut spec = in_home(&root, &[("OPENAI_API_KEY", "sk-secret")]);
        let mut args = Vec::new();
        let own = omp_aeroric_extras(&root, &home, &start, &mut spec, &mut args).unwrap();
        let given = std::fs::read_to_string(own.0[0].join(".mcp.json")).unwrap();
        let given: serde_json::Value = serde_json::from_str(&given).unwrap();
        let servers = given["mcpServers"].as_object().unwrap();
        assert_eq!(servers.keys().collect::<Vec<_>>(), ["plain"]);
        std::fs::remove_dir_all(&root).ok();
    }

    /// The server of a configured Codex runs on while a pack is taken from the
    /// other projects: its home, which they share, is brought in line before
    /// each session, and never made for a server that has not started yet.
    #[test]
    fn a_configured_codex_home_follows_the_packs_before_each_session() {
        let data = std::env::temp_dir().join(format!("aeroric-cfg-home-{}", uuid::Uuid::new_v4()));
        let write = |at: &str, text: String| {
            let file = data.join(at);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let config = serde_json::json!({"version": 1, "configs": [
            {"id": "cfg", "label": "Codex", "harness": "codex", "target": {"kind": "route"}}]});
        write("agent-connections.json", config.to_string());
        write(
            "packs/x/skills/foo/SKILL.md",
            "---\nname: foo\n---\n".into(),
        );
        let limit = |projects: serde_json::Value| {
            let mut pack = serde_json::json!({"id": "x", "name": "x", "skills": ["foo"]});
            if !projects.is_null() {
                pack["projects"] = projects;
            }
            write("packs/x/pack.json", pack.to_string());
        };
        let paths =
            aeroric_core::paths::AppPaths::with_data_dir(std::path::Path::new("/"), Some(&data));
        let routing = HostRouting {
            context: Arc::new(CoreContext::read_only(paths)),
        };
        let key = ServerKey::Config("cfg".into());
        let home = routing.codex_home(&key).unwrap();
        assert!(home.starts_with(data.join("agent-homes")));
        let work = data.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let session = |project: &str| {
            routing.before_codex_session(&key, project, &work.to_string_lossy());
        };
        limit(serde_json::Value::Null);
        session("p1");
        assert!(!home.exists());

        std::fs::create_dir_all(&home).unwrap();
        session("p1");
        assert!(home.join("skills/foo/SKILL.md").is_file());
        limit(serde_json::json!(["p1"]));
        session("p2");
        assert!(std::fs::symlink_metadata(home.join("skills/foo")).is_err());
        let copy = work.join(".agents/skills/foo/SKILL.md");
        assert!(!copy.exists());
        session("p1");
        assert!(copy.is_file(), "its own project has it, beside the home");
        assert!(std::fs::symlink_metadata(home.join("skills/foo")).is_err());
        std::fs::remove_dir_all(&data).ok();
    }

    /// What a host that crashed left behind goes when the next one starts: the
    /// files of its processes, a pack it was importing, and the pack servers an
    /// earlier version put in the shared `mcp.json`. Nothing else under the data
    /// folder does.
    #[test]
    fn leftovers_of_an_earlier_host_are_cleared() {
        let data = std::env::temp_dir().join(format!("aeroric-left-{}", uuid::Uuid::new_v4()));
        let write = |at: &str, text: &str| {
            let file = data.join(at);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, text).unwrap();
            file
        };
        let left = [
            write("tmp/claude-mcp/a.json", "{}"),
            write("tmp/omp-openings/a.md", "x"),
            write("tmp/omp-packs/a/.mcp.json", "{}"),
            write("packs/.importing-a/pack.json", "{}"),
            write("agent-homes/omp/aeroric-pack-servers.json", r#"["github"]"#),
        ];
        let kept = [
            write("tmp/other/a", "x"),
            write("packs/a/pack.json", "{}"),
            write("agent-homes/omp/config.yml", "x"),
            write("agent-homes/codex-a/config.toml", "x"),
        ];
        let mcp = write(
            "agent-homes/omp/mcp.json",
            r#"{"mcpServers": {"github": {"command": "gh"}, "mine": {"command": "m"}}}"#,
        );
        clear_leftovers(&data);
        assert!(left.iter().all(|file| !file.exists()));
        assert!(kept.iter().all(|file| file.exists()));
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&mcp).unwrap()).unwrap();
        assert_eq!(
            doc,
            serde_json::json!({"mcpServers": {"mine": {"command": "m"}}})
        );
        clear_leftovers(&data.join("none"));
        assert!(!data.join("none").exists());
        std::fs::remove_dir_all(&data).ok();
    }
}

#[cfg(test)]
mod decisions {
    use super::*;
    use aeroric_protocol::checkpoint::ObligationState;
    use aeroric_protocol::delegation::{AcceptanceResult, DelegationCard, DelegationState};

    fn card(state: ObligationState) -> DelegationCard {
        DelegationCard {
            delegation_id: "dg-1".into(),
            parent_task_id: "task-p".into(),
            child_task_id: Some("task-c".into()),
            state: DelegationState::Reported,
            acceptance: vec![AcceptanceResult {
                id: "a1".into(),
                text: "测试通过".into(),
                state,
                evidence: Vec::new(),
                checked_revision: None,
                stale: false,
            }],
            ..DelegationCard::default()
        }
    }

    fn published(sink: &TaskServiceSink, delegation: DelegationCard) {
        sink.update(&SessionUpdate {
            task_id: "task-p".into(),
            seq: 1,
            at_ms: 1,
            kind: SessionUpdateKind::Delegation { delegation },
        });
    }

    /// M4 (2026-12-04): a card that starts waiting on the user is said once
    /// (the phone's list and the push follow it), however often it is
    /// published again; a settled one says nothing.
    #[test]
    fn a_card_waiting_on_the_user_is_said_once() {
        let log = Arc::new(EventLog::default());
        let sink = TaskServiceSink::new(Arc::clone(&log));
        published(&sink, card(ObligationState::Passed));
        published(&sink, card(ObligationState::Open));
        published(&sink, card(ObligationState::Open));
        let (events, _, _) = log.since(0);
        let said: Vec<_> = events
            .iter()
            .filter(|e| e.event == aeroric_protocol::attention::DECISION_EVENT)
            .collect();
        assert_eq!(
            said.len(),
            1,
            "{:?}",
            events.iter().map(|e| &e.event).collect::<Vec<_>>()
        );
        assert_eq!(
            said[0].data,
            serde_json::json!({"taskId": "task-p", "id": "acceptance:dg-1:a1", "kind": "acceptance"})
        );
    }
}
