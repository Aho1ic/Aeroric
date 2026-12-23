//! 方法注册表与认证前 gate（P3-06 Action 3）。
//!
//! 「只注册已完成服务」的机器形状：**没有默认分支**。方法要么在注册表里
//! （handler 已实现），要么得到 `UnsupportedCapability`——「先接线再说」
//! 在这里骗不过类型：没注册的方法不存在，注册了就必须带 handler。
//!
//! gate 是 `dispatch` 的第一行：连接未认证时，除 `handshake` 外的一切
//! 请求（**mutation 尤其**）直接 `Unauthenticated`。这不是防骚扰文案，
//! 是「任何 unauthenticated mutation 阻塞整个后续阶段」这条红线的执行点。

use std::collections::HashMap;
use std::sync::Arc;

use aeroric_protocol::envelope::{Frame, Request};
use aeroric_protocol::error::{ErrorCode, RpcError};
use tokio::io::BufReader;
use tokio::net::unix::OwnedReadHalf;

use crate::codec;
use crate::subscriptions::Connection;

/// handler 的输入：请求帧 + 这条连接的共享上下文。
pub struct CallContext {
    pub services: Arc<ServiceSet>,
    pub connection: Arc<tokio::sync::Mutex<Connection>>,
}

/// dispatcher 对 handler 的类型别名（services.rs 的注册点用它标注闭包）。
pub type Handler = Arc<
    dyn Fn(Request, Arc<CallContext>) -> futures_util::future::BoxFuture<'static, Frame>
        + Send
        + Sync,
>;

/// 已完成服务的集合。启动序列只把**实现完整**的方法放进来。
#[derive(Default)]
pub struct ServiceSet {
    methods: HashMap<String, Handler>,
    /// Names registered while still taken: the first handler is gone. Read by
    /// `tests/method_table.rs`, which wants none.
    replaced: Vec<String>,
}

impl ServiceSet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, method: &str, handler: Handler) {
        if self.methods.insert(method.to_string(), handler).is_some() {
            self.replaced.push(method.to_string());
        }
    }

    pub fn is_registered(&self, method: &str) -> bool {
        self.methods.contains_key(method)
    }

    /// Every method this host answers, sorted. The list a host must match is
    /// `aeroric_protocol::methods`; only tests compare the two, because the app
    /// ships a debug host and an assertion here would stop it at launch.
    pub fn method_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.methods.keys().map(String::as_str).collect();
        names.sort_unstable();
        names
    }

    pub fn replaced_names(&self) -> &[String] {
        &self.replaced
    }

    /// C8 (2026-11-20): a registered handler, taken out to be wrapped.
    pub fn take(&mut self, method: &str) -> Option<Handler> {
        self.methods.remove(method)
    }
}

/// 单帧分发：gate → 查表 → handler。返回的帧由连接循环写回；
/// `None` = 连接该关（codec 错误等不可恢复形状由连接循环自己产出，见 [`serve_connection`]）。
pub async fn dispatch(request: Request, context: Arc<CallContext>) -> Frame {
    let id = request.id.clone();
    let connection = context.connection.lock().await;
    if !connection.is_authenticated() && request.method != Connection::HANDSHAKE_METHOD {
        return failure(
            id,
            ErrorCode::Unauthenticated,
            "the connection must handshake before any other method",
        );
    }
    drop(connection);
    // clone 出 Arc 再调用：`get` 的借用与把 `context` move 进 handler 冲突。
    let Some(handler) = context.services.methods.get(&request.method).cloned() else {
        return failure(
            id,
            ErrorCode::UnsupportedCapability,
            "this host does not offer the requested method",
        );
    };
    handler(request, context).await
}

/// 连接循环：读帧→分发→写帧，直到对端关闭或 codec 拒绝。
/// codec 的三种拒绝（Partial/Overlong/Frame）都是**断连不降级**——
/// 半帧与超长帧永远不该被猜测处理。
///
/// 2026-10-28：请求并发处理，响应按完成顺序写回（客户端按 id 配对）。
/// 串行时一个慢请求（联网的版本检查、SSH 探测、导入扫描）会让同一连接上
/// 排在后面的 `project.list` / `session.updates` 等满 30 秒超时——发版后
/// 侧栏空白、会话页“连接中断”都是它。握手仍在读循环里串行处理，认证之前
/// 不会有第二个请求被分发。
pub async fn serve_connection(
    reader: BufReader<OwnedReadHalf>,
    mut writer: tokio::net::unix::OwnedWriteHalf,
    context: Arc<CallContext>,
) {
    /// One connection's requests in flight at once.
    const IN_FLIGHT: usize = 64;
    let mut reader = reader;
    let (responses, mut outbox) = tokio::sync::mpsc::unbounded_channel::<Frame>();
    let write = tokio::spawn(async move {
        while let Some(response) = outbox.recv().await {
            if codec::write_frame(&mut writer, &fit_frame(response))
                .await
                .is_err()
            {
                return;
            }
        }
    });
    let permits = Arc::new(tokio::sync::Semaphore::new(IN_FLIGHT));
    loop {
        let frame = match codec::read_frame(&mut reader).await {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(e) => {
                // 2026-10-29: the app restarts the host on any connection
                // fault; say which frame rule closed it (never the bytes).
                eprintln!("[aeroric-host] connection closed: {}", read_error_kind(&e));
                break;
            }
        };
        match frame {
            Frame::Request(request) if request.method == Connection::HANDSHAKE_METHOD => {
                let response = dispatch(request, Arc::clone(&context)).await;
                if responses.send(response).is_err() {
                    break;
                }
            }
            Frame::Request(request) => {
                let Ok(permit) = Arc::clone(&permits).acquire_owned().await else {
                    break;
                };
                let context = Arc::clone(&context);
                let responses = responses.clone();
                tokio::spawn(async move {
                    let response = dispatch(request, context).await;
                    let _ = responses.send(response);
                    drop(permit);
                });
            }
            other => {
                let response = failure(
                    String::new(),
                    ErrorCode::InvalidArgument,
                    &format!("the host expects requests, got {}", frame_kind(&other)),
                );
                if responses.send(response).is_err() {
                    break;
                }
            }
        }
    }
    // Requests still running finish and are answered while the peer listens.
    drop(responses);
    let _ = write.await;
}

fn frame_kind(frame: &Frame) -> &'static str {
    match frame {
        Frame::Event(_) => "an event",
        Frame::Failure(_) => "a failure",
        Frame::Success(_) => "a success",
        Frame::Request(_) => "a request",
    }
}

/// 2026-10-28: a reply too large for one frame fails THAT request instead of
/// the connection. Before, `write_frame` refused it and the writer stopped, so
/// every other request on the connection ended as "disconnected" (imported
/// history, session pages) — one oversized answer took the whole App down.
fn read_error_kind(error: &codec::CodecError) -> String {
    match error {
        codec::CodecError::Frame(frame) => format!("undecodable request ({frame})"),
        other => other.to_string(),
    }
}

fn fit_frame(frame: Frame) -> Frame {
    let Frame::Success(success) = &frame else {
        return frame;
    };
    match aeroric_protocol::envelope::encode_line(&frame) {
        Ok(_) => frame,
        Err(error) => failure(
            success.id.clone(),
            ErrorCode::IoError,
            &format!("reply too large for one frame: {error}"),
        ),
    }
}

pub fn failure(id: String, code: ErrorCode, message: &str) -> Frame {
    Frame::Failure(aeroric_protocol::envelope::Failure {
        v: 1,
        id,
        ok: false,
        error: RpcError {
            code,
            message: message.to_string(),
            retryable: false,
            detail: None,
        },
        extra: Default::default(),
    })
}

// ── 内建服务（handshake + events.since）──────────────────────────────────

use aeroric_core::events::{since_response, EventLog};
use aeroric_protocol::envelope::Success;

use crate::auth::{parse_handshake, HostToken};

/// token 与事件日志的共享装配根。`accept` 侧（第四片）持它构造 CallContext。
/// 装配时可选的注入（Task P8-04 刀三）。
///
/// 这些字段分开的原因是它们的可用性互不相关：无头 CLI 有 `codex_rpc` 槽与降级账，
/// 但没有 `maintenance`（网络抓取与"替换正在运行的 app"是桌面宿主的事）；测试可以
/// 只给其中一个。`Default` 是"都没给"，不是"给了一个空壳"。
#[derive(Default)]
pub struct HostWiring {
    /// 维护面端口。给了才注册 `maintenance.*`（没给＝能力不存在，客户端拿到
    /// method-not-found，而不是一个会假装工作的空壳）。
    pub maintenance: Option<Arc<dyn aeroric_core::maintenance::MaintenanceHost>>,
    /// `codex app-server` 的进程句柄槽（`usage.read_usage_snapshot` 用它）。
    pub codex_rpc: Arc<parking_lot::Mutex<Option<aeroric_core::metrics::usage::CodexRpcClient>>>,
    /// 启动降级账（`diagnostics.list_startup_degradations` 读它）。
    pub degradations: Arc<aeroric_core::maintenance::StartupDegradationLog>,
    /// G43: executable/environment injection for search and filename enumeration.
    pub search: crate::search_services::SearchPrograms,
    /// File side-effect ports; default retains core's OS-trash policy.
    pub files: crate::file_access::FilePorts,
    /// Trusted composition only: external home for agent-config defaults.
    /// None uses the context home. Managed roots always remain context-owned;
    /// this must not rebind unrelated metrics/session discovery roots.
    pub agent_config_external_home: Option<std::path::PathBuf>,
    /// Trusted local Conda executable/environment policy; never request input.
    /// Default preserves discovery of installed tools, including the [] fallback.
    pub conda: aeroric_core::infrastructure::conda_face::CondaProbe,
    /// P8-05 切片一百一十:LSP 语言服务器的启动方式与 login env。给了 `program`
    /// 才注册会话面(没有 server 就没有 `ide.lsp_hover` 这类能力,而不是一个
    /// 起不来进程的空壳);测试用 `program` 指向 fake server 脚本。
    pub lsp_server: Option<crate::lsp_services::LspServerInjection>,
    /// P8-03/AP6:remote plane 的注册参数(`remote.*` 九个方法 + AP6 的
    /// `remote.push*`/`remote.relayDiagnostics`)。给了才注册 —— 没给意味着
    /// 「这个宿主形态不提供远程面」,客户端拿到 method-not-found 而不是空壳。
    ///
    /// 为什么必须并进 `assemble` 而不是事后往 `Arc<ServiceSet>` 上挂:方法表在
    /// `Arc` 之后就不可变了,而且 `handshake` 与 remote 面必须落在**同一个**
    /// 集合里,否则认证过的连接看不到这些方法。
    pub remote: Option<RemotePlaneInjection>,
    /// 1124: the approvals table, when the caller built it first (the remote
    /// handle shares it and is built before these services). Default: a new one.
    pub approvals: Option<Arc<std::sync::Mutex<crate::services::HostApprovals>>>,
    /// AP7:外部 Agent 适配器探测结果。给了才注册 `adapters.capabilities` 与
    /// `session.control`,并把探测到的能力**如实**写进握手清单——没给意味着这个宿主
    /// 形态没有结构化会话控制面(`session.control` = method-not-found),而不是
    /// 一个会假装工作的空壳。
    pub adapters: Option<Arc<crate::adapter_services::AdapterInjection>>,
    /// ADR-043：结构化会话执行器。给了（且有任务服务）才注册 `session.prompt` 等
    /// 方法并通告 `session.live`。
    pub live: Option<Arc<aeroric_core::sessions::live::executor::StructuredExecutor>>,
    /// A14: what keeps the Mac awake while tasks run. Given (with a task service)
    /// ⇒ the host watches its tasks and advertises `power.keepAwake`; tests pass a
    /// fake, only `serve` passes the real `caffeinate` holder.
    pub keep_awake: Option<Arc<dyn crate::keep_awake::PowerAssertion>>,
    /// R3-3b's quota sampler: every 10 minutes it starts the real `codex
    /// app-server` on the user's login to read the subscription. Only `serve`
    /// turns it on; a test host must never start it (2026-11-19: it was kept
    /// out by `cfg(not(test))`, which integration tests do not set — a test
    /// hung for hours started the real Codex every 10 minutes).
    pub quota_sampler: bool,
}

impl HostWiring {
    /// What the host in the app gets. `serve` and `tests/method_table.rs` both
    /// build it here, so the table's `Product` rows follow the app. The two
    /// pieces that reach the real Mac are arguments: a test passes a fake
    /// assertion and no sampler.
    ///
    /// `maintenance` stays out: fetching notices and replacing the running app
    /// belong to a desktop host, and an empty shell would look like the ability.
    pub fn product(
        agent_config_external_home: std::path::PathBuf,
        live: Arc<aeroric_core::sessions::live::executor::StructuredExecutor>,
        remote: RemotePlaneInjection,
        approvals: Arc<std::sync::Mutex<crate::services::HostApprovals>>,
        keep_awake: Arc<dyn crate::keep_awake::PowerAssertion>,
        quota_sampler: bool,
    ) -> Self {
        Self {
            agent_config_external_home: Some(agent_config_external_home),
            live: Some(live),
            keep_awake: Some(keep_awake),
            quota_sampler,
            remote: Some(remote),
            approvals: Some(approvals),
            ..Default::default()
        }
    }
}

/// remote plane 的装配参数(持有 core 的 `RemoteState` 与宿主 handle)。
pub struct RemotePlaneInjection {
    pub state: Arc<aeroric_core::remote::state::RemoteState>,
    pub handle: Arc<dyn aeroric_core::remote::services::RemoteHostHandle>,
}

pub struct HostServices {
    pub token: Arc<HostToken>,
    pub log: Arc<EventLog>,
    pub services: Arc<ServiceSet>,
    pub approvals: Arc<std::sync::Mutex<crate::services::HostApprovals>>,
    /// 宿主在 handshake 应答里声明的能力清单（ADR-038：`terminal.replay` 只在
    /// 装配了终端重放面的宿主上为真；`v == 1` 从不蕴含能力）。
    pub capabilities: Vec<aeroric_protocol::capability::Capability>,
}

impl HostServices {
    /// 只装配**实现完整**的方法：handshake、events.since、③a 的只读/幂等登记
    /// （project/task），以及 b1.2 传入 `service` 时的执行三方法（run/cancel/
    /// complete）。`context` 是启动序列的产物，所有 handler 共享同一份写租约。
    pub fn new(
        token: Arc<HostToken>,
        log: Arc<EventLog>,
        context: Arc<aeroric_core::context::CoreContext>,
    ) -> Arc<Self> {
        Self::assemble(
            token,
            log,
            context,
            None,
            None,
            None,
            None,
            None,
            crate::dispatcher::HostWiring::default(),
        )
    }

    /// b1.2/b1.3：执行服务全装配（serve 在 `TaskService::new` + `attach` 之后调用）。
    pub fn with_tasks(
        token: Arc<HostToken>,
        log: Arc<EventLog>,
        context: Arc<aeroric_core::context::CoreContext>,
        service: Arc<aeroric_core::tasks::TaskService>,
        families: Arc<dyn aeroric_core::tasks::AgentFamilies>,
        executor: Arc<crate::executor::CliPtyExecutor>,
        terminal: Arc<aeroric_core::terminal::pty::TerminalService>,
        registry: Arc<aeroric_core::runtime::registry::TaskRegistry>,
    ) -> Arc<Self> {
        Self::assemble(
            token,
            log,
            context,
            Some(service),
            Some(families),
            Some(executor),
            Some(terminal),
            Some(registry),
            crate::dispatcher::HostWiring::default(),
        )
    }

    /// 只读装配＋注入（P8-04 刀三：验收用；生产走 `with_tasks_and_wiring`）。
    pub fn with_wiring(
        token: Arc<HostToken>,
        log: Arc<EventLog>,
        context: Arc<aeroric_core::context::CoreContext>,
        wiring: HostWiring,
    ) -> Arc<Self> {
        Self::assemble(token, log, context, None, None, None, None, None, wiring)
    }

    /// 全装配＋可选的维护面注入（P8-04 刀三：cli serve 与桌面 embedded host 都走这里）。
    #[allow(clippy::too_many_arguments)]
    pub fn with_tasks_and_wiring(
        token: Arc<HostToken>,
        log: Arc<EventLog>,
        context: Arc<aeroric_core::context::CoreContext>,
        service: Arc<aeroric_core::tasks::TaskService>,
        families: Arc<dyn aeroric_core::tasks::AgentFamilies>,
        executor: Arc<crate::executor::CliPtyExecutor>,
        terminal: Arc<aeroric_core::terminal::pty::TerminalService>,
        registry: Arc<aeroric_core::runtime::registry::TaskRegistry>,
        wiring: HostWiring,
    ) -> Arc<Self> {
        Self::assemble(
            token,
            log,
            context,
            Some(service),
            Some(families),
            Some(executor),
            Some(terminal),
            Some(registry),
            wiring,
        )
    }

    fn assemble(
        token: Arc<HostToken>,
        log: Arc<EventLog>,
        context: Arc<aeroric_core::context::CoreContext>,
        service: Option<Arc<aeroric_core::tasks::TaskService>>,
        families: Option<Arc<dyn aeroric_core::tasks::AgentFamilies>>,
        executor: Option<Arc<crate::executor::CliPtyExecutor>>,
        terminal: Option<Arc<aeroric_core::terminal::pty::TerminalService>>,
        registry: Option<Arc<aeroric_core::runtime::registry::TaskRegistry>>,
        mut wiring: HostWiring,
    ) -> Arc<Self> {
        let mut set = ServiceSet::new();
        let mut capabilities: Vec<aeroric_protocol::capability::Capability> = Vec::new();
        // A13: what `diagnostics.export_report` reads; taken before the pieces
        // move into their own registrations.
        let report_context = Arc::clone(&context);
        let report_service = service.clone();
        let report_degradations = Arc::clone(&wiring.degradations);
        let report_home = wiring.agent_config_external_home.clone();
        // AP7 适配器探测面。必须在 handshake 闭包捕获 `capabilities` **之前**读懂,
        // 否则广告会落在快照之后(实测:握手应答里根本没有 session-controls)。
        let adapters = wiring.adapters.take();
        crate::submission_services::register(&mut set, Arc::clone(&context), service.clone());
        // 2026-10-28：侧栏“更多”菜单的项目与会话元数据；仅本机 UDS。
        if let Some(tasks) = &service {
            crate::workspace_meta_services::register(
                &mut set,
                Arc::clone(&context),
                Arc::clone(tasks),
            );
        }
        if service.is_some() {
            capabilities.push(aeroric_protocol::capability::Capability {
                name: aeroric_protocol::submission::CAPABILITY.into(),
                enabled: true,
                since: Some(1),
                note: Some(
                    "Versioned native configurations and durable submission receipts".into(),
                ),
            });
        }
        crate::services::register_read_services(&mut set, Arc::clone(&context));
        crate::connection_services::register_connection_services(&mut set, Arc::clone(&context));
        crate::infrastructure_services::register_infrastructure_services(
            &mut set,
            wiring.conda.clone(),
        );
        let approvals = wiring.approvals.clone().unwrap_or_else(|| {
            Arc::new(std::sync::Mutex::new(
                crate::services::HostApprovals::default(),
            ))
        });
        crate::services::register_approval_services(&mut set, Arc::clone(&approvals));
        // 先克隆 context：下面的 if-let 分支里 register_session_services 会
        // 把它 move 走，而重放面还要一份。
        let replay_context = context.clone();
        crate::services::register_file_services(
            &mut set,
            Arc::clone(&context),
            wiring.files.clone(),
        );
        let notebook = crate::notebook_services::register_notebook_services(
            &mut set,
            Arc::clone(&context),
            Arc::clone(&log),
        );
        crate::search_services::register_search_services(
            &mut set,
            Arc::clone(&context),
            notebook,
            wiring.search.clone(),
        );
        // P8-04 刀三：用量族与降级账总是注册（无头也有这两块能力）；维护面按注入
        // 注册——没有端口＝没有这个能力（见 `HostWiring::maintenance`）。
        // P8-05 切片九：设置面（读 / 整份写 / 单字段更新）。
        crate::settings_services::register_settings_services(
            &mut set,
            Arc::clone(&context),
            wiring.agent_config_external_home.clone(),
        );
        // B1 第 3 步：连接 / 模型目录 / 号池 / Agent 配置（Q23–Q34）。
        crate::agent_connections_services::register_agent_connection_services(
            &mut set,
            Arc::clone(&context),
        );
        // B2: built-in skills (工作配方库).
        crate::builtin_skills_services::register_builtin_skill_services(
            &mut set,
            Arc::clone(&context),
        );
        // H6: capability packs (能力包), and the rest of the 扩展 page.
        crate::packs_services::register_pack_services(
            &mut set,
            Arc::clone(&context),
            wiring.agent_config_external_home.clone(),
        );
        crate::plugin_services::register_plugin_services(
            &mut set,
            Arc::clone(&context),
            wiring.agent_config_external_home.clone(),
        );
        // D1: GitHub pull requests pinned as snapshots (read only).
        crate::github_services::register_github_services(&mut set, Arc::clone(&context));
        // Registered unconditionally above, so advertised unconditionally: the
        // native client gates its cleanup screen on this, never on a method probe.
        capabilities.push(aeroric_protocol::capability::Capability {
            name: aeroric_protocol::legacy_cleanup::CAPABILITY.into(),
            enabled: true,
            since: Some(1),
            note: Some("Host-local legacy custom Agent cleanup: plan/apply".into()),
        });
        // UI 改版 M5：无限画布的白板与节点布局；仅本机 UDS。
        crate::canvas_services::register_canvas_services(&mut set, Arc::clone(&context));
        capabilities.push(aeroric_protocol::capability::Capability {
            name: crate::canvas_services::CAPABILITY.into(),
            enabled: true,
            since: Some(1),
            note: Some("Host-local canvas boards and node layout".into()),
        });
        // UI 改版 M4：已有会话导入（授权后只读索引）与 Agent 安装检测；仅本机 UDS。
        crate::imports_services::register_import_services(
            &mut set,
            Arc::clone(&context),
            wiring.agent_config_external_home.clone(),
        );
        capabilities.push(aeroric_protocol::capability::Capability {
            name: crate::imports_services::CAPABILITY.into(),
            enabled: true,
            since: Some(1),
            note: Some("Host-local read-only import of existing Claude/Codex sessions".into()),
        });
        // 2026-10-27：SSH 远程原生会话的 askpass 票据兑换；仅本机 UDS。
        crate::remote_sessions::register_remote_services(&mut set, Arc::clone(&context));
        // 2026-10-27：Agent 升级与新版本提醒；仅本机 UDS，升级只在用户点击时执行。
        crate::agent_upgrade_services::register_agent_upgrade_services(
            &mut set,
            Arc::clone(&context),
        );
        capabilities.push(aeroric_protocol::capability::Capability {
            name: crate::agent_upgrade_services::CAPABILITY.into(),
            enabled: true,
            since: Some(1),
            note: Some("Host-local agent version check, upgrade and reminders".into()),
        });
        crate::ide_services::register_ide_services(&mut set, Arc::clone(&context));
        crate::lsp_services::register_lsp_services(
            &mut set,
            Arc::clone(&context),
            Arc::clone(&log),
            wiring.lsp_server.take(),
        );
        // P8-05 切片九十四（database 刀零）：legacy SQLite 文件命令的宿主服务面。
        crate::database_services::register_database_services(
            &mut set,
            Arc::clone(&context),
            Arc::clone(&wiring.degradations),
            Arc::clone(&log),
        );
        // P8-05 切片七：文件服务第二批（格式化 / 本地历史 / 复制）。
        crate::file_services2::register_file_services_batch2(
            &mut set,
            Arc::clone(&context),
            Arc::new(crate::file_services2::RecordRootResolver),
        );
        crate::maintenance_services::register_usage_services(
            &mut set,
            Arc::clone(&context),
            Arc::clone(&wiring.codex_rpc),
            wiring.quota_sampler,
        );
        crate::maintenance_services::register_diagnostics_services(
            &mut set,
            Arc::clone(&wiring.degradations),
        );
        crate::maintenance_services::register_if_hosted(
            &mut set,
            wiring.maintenance.take(),
            context.paths.data_dir(),
        );
        if let (Some(service), Some(families), Some(executor), Some(terminal), Some(registry)) =
            (service, families, executor, terminal, registry)
        {
            // 先克隆给重放面：register_task_services 会把 terminal/registry
            // move 走。
            let replay_terminal = Arc::clone(&terminal);
            let replay_registry = Arc::clone(&registry);
            crate::services::register_task_services(
                &mut set,
                Arc::clone(&service),
                Arc::clone(&context),
                executor,
                terminal,
                registry,
            );
            // ADR-043 N3：原生结构化会话的 session.* 方法；只有装配了
            // StructuredExecutor 的宿主才有（没有＝能力不存在）。仅本机 UDS。
            if let Some(live) = wiring.live.take() {
                crate::session_live_services::register_session_live_services(
                    &mut set,
                    live,
                    Arc::clone(&families),
                    Arc::clone(&service),
                    Arc::clone(&context),
                    Arc::clone(&wiring.codex_rpc),
                );
                capabilities.push(aeroric_protocol::capability::Capability {
                    name: crate::session_live_services::CAPABILITY.into(),
                    enabled: true,
                    since: Some(1),
                    note: Some("Host-local live structured agent sessions (ADR-043)".into()),
                });
            }
            if let Some(assertion) = wiring.keep_awake.take() {
                let keep = crate::keep_awake::KeepAwake::start(
                    Arc::clone(&context),
                    Arc::clone(&service),
                    Arc::clone(&log),
                    assertion,
                );
                crate::keep_awake::register_keep_awake_services(&mut set, keep);
                capabilities.push(aeroric_protocol::capability::Capability {
                    name: crate::keep_awake::CAPABILITY.into(),
                    enabled: true,
                    since: Some(1),
                    note: Some("Keep the Mac awake while tasks run (A14)".into()),
                });
            }
            crate::services::register_session_services(&mut set, service, replay_context, families);
            crate::services::register_terminal_replay_services(
                &mut set,
                replay_terminal,
                replay_registry,
                context,
            );
            capabilities.push(aeroric_protocol::capability::Capability {
                name: "terminal.replay".to_string(),
                enabled: true,
                since: Some(1),
                note: None,
            });
        }
        let capabilities = {
            let mut advertised = capabilities;
            if let Some(adapters) = adapters.as_ref() {
                // 能力清单与注册面用**同一份**探测结果:广告了却没注册(或反之)
                // 在这里就不可能发生。
                advertised.extend(crate::adapter_services::adapter_capabilities(adapters));
            }
            advertised
        };
        crate::diagnostic_report_services::register_diagnostic_report_services(
            &mut set,
            crate::diagnostic_report_services::ReportInputs {
                context: report_context,
                service: report_service,
                degradations: report_degradations,
                capabilities: capabilities.clone(),
                home: report_home,
            },
        );
        {
            let token = Arc::clone(&token);
            let capabilities = capabilities.clone();
            set.register(
                crate::subscriptions::Connection::HANDSHAKE_METHOD,
                Arc::new(move |request, context| {
                    let token = Arc::clone(&token);
                    let capabilities = capabilities.clone();
                    Box::pin(async move { handshake(request, token, capabilities, context).await })
                }),
            );
        }
        {
            let log = Arc::clone(&log);
            set.register(
                "events.since",
                Arc::new(move |request, _context| {
                    let log = Arc::clone(&log);
                    Box::pin(async move { events_since(request, &log) })
                }),
            );
        }
        if let Some(remote) = wiring.remote.take() {
            crate::remote_headless::register_remote_services(&mut set, remote.state, remote.handle);
        }
        if let Some(adapters) = adapters.clone() {
            crate::adapter_services::register_adapter_services(&mut set, Arc::clone(&adapters));
            crate::adapter_services::register_session_control_services(&mut set, adapters);
        }
        announce_workspace_changes(&mut set, &log);
        Arc::new(Self {
            token,
            log,
            services: Arc::new(set),
            approvals,
            capabilities,
        })
    }
}

/// Methods that change the project list or a project's entry.
pub const WORKSPACE_CHANGES: &[&str] = &[
    "project.open",
    "project.open_ssh",
    "project.remove",
    "project.update_meta",
    "project.link_folder",
    "project.unlink_folder",
    "project.save_projects",
];

/// The event a window re-reads the project list on.
pub const WORKSPACE_CHANGED: &str = "workspace-changed";

/// 1210g: a project opened from the CLI (or any other client) never reached
/// the open window's sidebar, which re-read the list only after its own
/// actions. Each change that succeeds now goes into the event log as
/// `workspace-changed`, which every window already reads.
fn announce_workspace_changes(set: &mut ServiceSet, log: &Arc<EventLog>) {
    for &method in WORKSPACE_CHANGES {
        let Some(handler) = set.take(method) else {
            continue;
        };
        let log = Arc::clone(log);
        set.register(
            method,
            Arc::new(move |request, call| {
                let handler = Arc::clone(&handler);
                let log = Arc::clone(&log);
                Box::pin(async move {
                    let frame = handler(request, call).await;
                    if matches!(frame, Frame::Success(_)) {
                        log.append(WORKSPACE_CHANGED, serde_json::json!({ "method": method }));
                    }
                    frame
                })
            }),
        );
    }
}

async fn handshake(
    request: Request,
    token: Arc<HostToken>,
    capabilities: Vec<aeroric_protocol::capability::Capability>,
    context: Arc<CallContext>,
) -> Frame {
    let id = request.id.clone();
    let (presented, client_id) = match parse_handshake(&request.params) {
        Ok(parsed) => parsed,
        Err(error) => {
            return failure(id, ErrorCode::InvalidArgument, &error.to_string());
        }
    };
    if !token.verify(&presented) {
        return failure(
            id,
            ErrorCode::Unauthenticated,
            "presented token does not match this host's data directory",
        );
    }
    let mut connection = context.connection.lock().await;
    if !connection.mark_authenticated(client_id.clone()) {
        return failure(
            id,
            ErrorCode::Unauthenticated,
            "this connection is already authenticated; reconnect instead of re-handshaking",
        );
    }
    drop(connection);
    Frame::Success(Success {
        v: 1,
        id,
        ok: true,
        result: serde_json::json!({
            "clientId": client_id,
            // 能力清单随应答走（ADR-038）：v==1 从不蕴含能力，客户端按这份
            // 清单决定渲染重放面还是降级提示。
            "capabilities": capabilities,
        }),
        extra: Default::default(),
    })
}

fn events_since(request: Request, log: &EventLog) -> Frame {
    let id = request.id.clone();
    let after = request.params.get("after").and_then(|value| {
        value
            .as_str()
            .and_then(|text| text.parse::<u64>().ok())
            .or_else(|| value.as_u64())
    });
    let Some(after) = after else {
        return failure(
            id,
            ErrorCode::InvalidArgument,
            "events.since requires params.after (a decimal string or number)",
        );
    };
    Frame::Success(Success {
        v: 1,
        id,
        ok: true,
        result: since_response(log, after),
        extra: Default::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subscriptions::Connection;
    use aeroric_protocol::envelope::Request;
    use serde_json::json;

    fn request(id: &str, method: &str, params: &serde_json::Value) -> Request {
        Request {
            v: 1,
            id: id.to_string(),
            method: method.to_string(),
            params: params.clone(),
            idempotency_key: None,
            extra: Default::default(),
        }
    }

    /// 2026-10-28: a slow request no longer holds up the next one on the same
    /// connection; replies come back as they finish, paired by id.
    #[tokio::test]
    async fn a_slow_request_does_not_block_the_next_on_one_connection() {
        let mut set = ServiceSet::new();
        for (name, delay) in [("t.slow", 1500u64), ("t.fast", 0)] {
            set.register(
                name,
                Arc::new(move |request: Request, _call| {
                    Box::pin(async move {
                        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                        crate::services::ok(&request, json!({}))
                    })
                }),
            );
        }
        let mut connection = Connection::new();
        connection.mark_authenticated("test".into());
        let context = Arc::new(CallContext {
            services: Arc::new(set),
            connection: Arc::new(tokio::sync::Mutex::new(connection)),
        });
        let (client, server) = tokio::net::UnixStream::pair().unwrap();
        let (read, write) = server.into_split();
        tokio::spawn(serve_connection(BufReader::new(read), write, context));
        let (client_read, mut client_write) = client.into_split();
        for (id, method) in [("1", "t.slow"), ("2", "t.fast")] {
            codec::write_frame(
                &mut client_write,
                &Frame::Request(request(id, method, &json!({}))),
            )
            .await
            .unwrap();
        }
        let mut reader = BufReader::new(client_read);
        let started = std::time::Instant::now();
        let first = codec::read_frame(&mut reader).await.unwrap().unwrap();
        assert!(
            matches!(&first, Frame::Success(s) if s.id == "2"),
            "{first:?}"
        );
        assert!(started.elapsed() < std::time::Duration::from_millis(1000));
        let second = codec::read_frame(&mut reader).await.unwrap().unwrap();
        assert!(
            matches!(&second, Frame::Success(s) if s.id == "1"),
            "{second:?}"
        );
    }

    /// A second handler for a name is remembered; taking one out to wrap it
    /// is not a second one.
    #[test]
    fn a_name_registered_twice_is_remembered() {
        let handler: Handler = Arc::new(|request: Request, _call| {
            Box::pin(async move { crate::services::ok(&request, json!({})) })
        });
        let mut set = ServiceSet::new();
        set.register("t.b", Arc::clone(&handler));
        set.register("t.a", Arc::clone(&handler));
        let taken = set.take("t.a").unwrap();
        set.register("t.a", taken);
        assert_eq!(set.method_names(), ["t.a", "t.b"]);
        assert!(set.replaced_names().is_empty());
        set.register("t.b", handler);
        assert_eq!(set.replaced_names(), ["t.b"]);
    }

    /// 1210g: a project change that succeeds goes into the event log for
    /// every window; a refused one and a read do not.
    #[tokio::test]
    async fn a_workspace_change_is_announced_in_the_event_log() {
        let mut set = ServiceSet::new();
        set.register(
            "project.open",
            Arc::new(|request: Request, _call| {
                Box::pin(async move {
                    if request.params.get("refuse").is_some() {
                        failure(request.id, ErrorCode::InvalidArgument, "no")
                    } else {
                        crate::services::ok(&request, json!({}))
                    }
                })
            }),
        );
        set.register(
            "project.list",
            Arc::new(|request: Request, _call| {
                Box::pin(async move { crate::services::ok(&request, json!({})) })
            }),
        );
        let log = Arc::new(EventLog::default());
        announce_workspace_changes(&mut set, &log);
        let services = Arc::new(set);
        let call = Arc::new(CallContext {
            services: Arc::clone(&services),
            connection: Arc::new(tokio::sync::Mutex::new(Connection::new())),
        });
        let run = |method: &str, params: serde_json::Value| {
            let handler = services.methods.get(method).cloned().unwrap();
            handler(request("1", method, &params), Arc::clone(&call))
        };
        run("project.list", json!({})).await;
        run("project.open", json!({ "refuse": true })).await;
        assert_eq!(log.latest_seq(), 0);
        run("project.open", json!({ "path": "/p" })).await;
        let (events, _, _) = log.since(0);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event, WORKSPACE_CHANGED);
        assert_eq!(events[0].data["method"], "project.open");
    }

    #[tokio::test]
    async fn an_oversized_reply_fails_its_request_and_keeps_the_connection() {
        let mut set = ServiceSet::new();
        set.register(
            "t.huge",
            Arc::new(|request: Request, _call| {
                Box::pin(async move {
                    let big = "x".repeat(aeroric_protocol::envelope::MAX_FRAME_BYTES + 1);
                    crate::services::ok(&request, json!({ "text": big }))
                })
            }),
        );
        set.register(
            "t.small",
            Arc::new(|request: Request, _call| {
                Box::pin(async move { crate::services::ok(&request, json!({})) })
            }),
        );
        let mut connection = Connection::new();
        connection.mark_authenticated("test".into());
        let context = Arc::new(CallContext {
            services: Arc::new(set),
            connection: Arc::new(tokio::sync::Mutex::new(connection)),
        });
        let (client, server) = tokio::net::UnixStream::pair().unwrap();
        let (read, write) = server.into_split();
        tokio::spawn(serve_connection(BufReader::new(read), write, context));
        let (client_read, mut client_write) = client.into_split();
        let mut reader = BufReader::new(client_read);
        for (id, method) in [("1", "t.huge"), ("2", "t.small")] {
            codec::write_frame(
                &mut client_write,
                &Frame::Request(request(id, method, &json!({}))),
            )
            .await
            .unwrap();
            let reply = codec::read_frame(&mut reader).await.unwrap().unwrap();
            match (id, &reply) {
                ("1", Frame::Failure(f)) => assert_eq!(f.error.code, ErrorCode::IoError),
                ("2", Frame::Success(s)) => assert_eq!(s.id, "2"),
                other => panic!("{other:?}"),
            }
        }
    }

    /// 每测试一个唯一目录（pid 不够——cargo test 并行同进程共享 pid）；
    /// 目录留原地不清理：token 0600、内容随机，无敏感残留。
    fn harness() -> (Arc<HostServices>, Arc<CallContext>, std::path::PathBuf) {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir =
            std::path::PathBuf::from("/tmp").join(format!("ah-disp-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let token = Arc::new(HostToken::load_or_create(&dir.join("host.token")).expect("token"));
        let services = HostServices::new(
            token,
            Arc::new(EventLog::default()),
            Arc::new(aeroric_core::context::CoreContext::read_only(
                aeroric_core::paths::AppPaths::from_user_home("/nonexistent-test-home"),
            )),
        );
        let context = Arc::new(CallContext {
            services: Arc::clone(&services.services),
            connection: Arc::new(tokio::sync::Mutex::new(Connection::new())),
        });
        (services, context, dir)
    }

    fn real_token(dir: &std::path::Path) -> String {
        // 从文件读回真 token（HostToken 不暴露内容——掩码是设计）。
        std::fs::read_to_string(dir.join("host.token"))
            .expect("read")
            .trim()
            .to_string()
    }

    fn error_code(frame: &Frame) -> ErrorCode {
        match frame {
            Frame::Failure(f) => f.error.code.clone(),
            other => panic!("expected failure, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn unauthenticated_non_handshake_is_refused_before_dispatch() {
        let (_services, context, _dir) = harness();
        // 红线：mutation 类方法在未认证时**不存在**——gate 先于查表。
        let frame = dispatch(
            request("1", "tasks.start", &json!({"task": "x"})),
            Arc::clone(&context),
        )
        .await;
        assert_eq!(error_code(&frame), ErrorCode::Unauthenticated);
        // 未注册的未知方法在未认证时同样是 Unauthenticated：gate 不泄露
        // 「这个方法存不存在」的信息。
        let frame = dispatch(request("2", "nope", &json!({})), context).await;
        assert_eq!(error_code(&frame), ErrorCode::Unauthenticated);
    }

    #[tokio::test]
    async fn handshake_rejects_wrong_token_and_accepts_the_real_one() {
        let (_services, context, dir) = harness();
        let frame = dispatch(
            request(
                "1",
                "handshake",
                &json!({"token": "guess", "clientId": "c"}),
            ),
            Arc::clone(&context),
        )
        .await;
        assert_eq!(error_code(&frame), ErrorCode::Unauthenticated);
        assert!(!context.connection.lock().await.is_authenticated());

        let frame = dispatch(
            request(
                "2",
                "handshake",
                &json!({"token": real_token(&dir), "clientId": "c1"}),
            ),
            Arc::clone(&context),
        )
        .await;
        assert!(matches!(frame, Frame::Success(s) if s.result["clientId"] == "c1"));
        assert!(context.connection.lock().await.is_authenticated());

        // 再握手＝拒绝（重连走新连接，不在旧连接上换身份）。
        let frame = dispatch(
            request(
                "3",
                "handshake",
                &json!({"token": real_token(&dir), "clientId": "c2"}),
            ),
            context,
        )
        .await;
        assert_eq!(error_code(&frame), ErrorCode::Unauthenticated);
    }

    #[tokio::test]
    async fn authenticated_unknown_method_gets_unsupported_capability() {
        let (_services, context, dir) = harness();
        dispatch(
            request(
                "1",
                "handshake",
                &json!({"token": real_token(&dir), "clientId": "c"}),
            ),
            Arc::clone(&context),
        )
        .await;
        let frame = dispatch(request("2", "tasks.start", &json!({})), context).await;
        assert_eq!(error_code(&frame), ErrorCode::UnsupportedCapability);
    }

    #[tokio::test]
    async fn events_since_backfills_after_handshake() {
        let (services, context, dir) = harness();
        services.log.append("task-status", json!({"a": 1}));
        services.log.append("task-status", json!({"a": 2}));
        dispatch(
            request(
                "1",
                "handshake",
                &json!({"token": real_token(&dir), "clientId": "c"}),
            ),
            Arc::clone(&context),
        )
        .await;
        let frame = dispatch(
            request("2", "events.since", &json!({"after": "1"})),
            Arc::clone(&context),
        )
        .await;
        match frame {
            Frame::Success(success) => {
                assert_eq!(success.result["latestSeq"], 2);
                assert_eq!(success.result["events"].as_array().expect("arr").len(), 1);
                assert_eq!(success.result["events"][0]["seq"], 2);
            }
            other => panic!("expected success, got {other:?}"),
        }
        // after 缺失/形状错 = InvalidArgument，不是崩。
        let frame = dispatch(request("3", "events.since", &json!({})), context).await;
        assert_eq!(error_code(&frame), ErrorCode::InvalidArgument);
    }
}
