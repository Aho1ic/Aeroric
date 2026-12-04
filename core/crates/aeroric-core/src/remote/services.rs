//! 宿主服务注入面（P8-03 刀三b）。
//!
//! core 的 server/rpc 只认本文件的两个 trait：WS 服务循环、配对状态机、
//! RPC 调度与校验都在 core；PTY 写入、存储读写、git/files、agent 配置、
//! 桌面事件 emit 与审计落点是宿主能力，经 [`RemoteHostHandle`] 注入。
//! headless 测试与将来的 aeroric-cli serve 用各自的实现（fake / core service
//! 直连），桌面端由 `RemoteHostBridge`（宿主句柄包装）实现一次。

use async_trait::async_trait;

use serde_json::Value;

use crate::remote::state::OutboundSender;

/// 单连接的终端帧处理器（宿主 `TerminalStreams` 的 core 视角）。
#[async_trait]
pub trait RemoteTerminalStreams: Send {
    /// 连接收到 Binary 消息时调用;非终端帧静默忽略。
    fn handle_frame(&mut self, bytes: &[u8]);
    /// 连接退出时停掉全部转发任务并归还 PTY 尺寸租约。
    fn abort_all(&mut self);
}

#[async_trait]
pub trait RemoteHostHandle: Send + Sync {
    // ── 桌面壳信息 ──
    /// `hello`/auth 回包里的 version 字段（宿主 package_info）。
    fn desktop_version(&self) -> String;

    // ── 事件与审计（宿主落点；G19：audit 落点留宿主经注入隔离） ──
    /// 桌面事件总线（remote-device-paired / project-pinned-changed 等）。
    fn emit(&self, event: &str, payload: Value);
    /// 审计日志（宿主 remote-audit.log；调用方负责 `audit_enabled` 门控）。
    fn audit_log(&self, event: &str, payload: Value);

    // ── 存储面（宿主 storage） ──
    /// `projects.list`：projects.json 的序列化快照。
    async fn load_projects(&self) -> Result<Value, String>;
    /// `projects.setPinned`：只改 pinned 字段。
    async fn set_project_pinned(&self, project_id: &str, pinned: bool) -> Result<(), String>;
    /// `tasks.list`/`tasks.get` 的任务面（宿主整表读）。
    async fn load_project_tasks(&self, project_id: &str) -> Result<Value, String>;

    // ── 任务执行面（宿主 TaskManager/pty/core_adapter） ──
    /// `task.input`：bracketed-paste 包裹后写入运行中的 PTY。
    async fn task_input(&self, task_id: &str, text: &str) -> Result<Value, String>;
    /// `task.respond`：审批按键序列（宿主持有 TaskManager writer；action/keys
    /// 解析与审批注册表核对由实现方完成）。
    async fn task_respond(&self, task_id: &str, params: Value) -> Result<Value, String>;
    /// `task.cancel`（SSH 任务宿主侧拒绝语义随宿主实现）。
    async fn task_cancel(&self, project_id: &str, task_id: &str) -> Result<Value, String>;
    /// `task.interrupt` (D4, 2026-11-23): stop the task's current turn — a
    /// structured session the way the app's 停止 does, a terminal with
    /// Ctrl-C. The task itself stays.
    async fn task_interrupt(&self, _project_id: &str, _task_id: &str) -> Result<Value, String> {
        Err("this host cannot interrupt a task".to_string())
    }
    /// M4 (2026-12-04): one of the structured-session host methods a phone
    /// may call (the dispatcher allows only [`crate::remote::rpc::HOST_METHODS`]).
    async fn host_call(&self, _method: &str, _params: Value) -> Result<Value, String> {
        Err("this host has no structured sessions".to_string())
    }
    /// `delivery.get` (M3, 2026-12-04): one message a phone sent with
    /// `task.input`, as the delivery queue has it now (`{delivery}`).
    async fn delivery_get(&self, _task_id: &str, _id: &str) -> Result<Value, String> {
        Err("this host cannot follow a message".to_string())
    }
    /// `task.complete`（按会话族复用桌面完成内核）。
    async fn task_complete(&self, project_id: &str, task_id: &str) -> Result<Value, String>;
    /// `task.create`/`task.resume` 的原生执行器（刀二：直连 core TaskService
    /// ＋launch/resume_via_core；ready 闸与 per-project 串行队列由实现方持有）。
    async fn task_request(&self, payload: Value) -> Result<Value, String>;

    // ── 会话/文件/git/agent 配置（宿主） ──
    async fn session_messages(&self, params: Value) -> Result<Value, String>;
    async fn project_files(&self, params: Value) -> Result<Value, String>;
    async fn project_read_file(&self, params: Value) -> Result<Value, String>;
    async fn project_write_file(&self, params: Value) -> Result<Value, String>;
    async fn git_changes(&self, params: Value) -> Result<Value, String>;
    async fn git_diff(&self, params: Value) -> Result<Value, String>;
    async fn agent_config_list(&self) -> Result<Value, String>;
    async fn agent_config_save(&self, params: Value) -> Result<Value, String>;
    async fn agent_config_detect_models(&self, params: Value) -> Result<Value, String>;
    async fn agent_config_create(&self, params: Value) -> Result<Value, String>;
    async fn agents_list(&self) -> Result<Value, String>;
    async fn agents_models(&self, agent: &str) -> Result<Value, String>;
    async fn stats_summary(&self) -> Result<Value, String>;

    // ── 终端流 ──
    fn terminal_streams(&self, outbound: OutboundSender) -> Box<dyn RemoteTerminalStreams>;

    // ── AP6 推送平面(宿主能力;core 只决定"要不要推/推什么") ──
    /// 手机经 E2EE 上报 APNs device token(`push.register`)。宿主把它绑定到
    /// per-user 凭据并转给自托管发送端;**core 与 Swift 都不保存 token**。
    /// `token` 为空串 = 注销该设备的推送。
    async fn push_register(&self, params: Value) -> Result<Value, String>;

    /// 当前推送登记状态(`push.status`):是否启用、发送端地址、绑定设备。
    async fn push_status(&self) -> Result<Value, String>;

    /// 立刻推一条(`push.test`):让用户能在设置里验证"链路真的通"。
    /// 仍然只走最小化载荷,不因为是测试就放宽隐私边界。
    async fn push_test(&self) -> Result<Value, String>;

    /// 自托管 relay 的连通性诊断(`remote.relayDiagnostics`)。产品方不提供默认
    /// relay(Q10),所以必须能回答"你填的这个到底能不能用"。
    async fn relay_diagnostics(&self) -> Result<Value, String>;

    /// 一台设备的授权**已经结束**(用户在 Mac 上撤销了它)。
    ///
    /// core 在 `revoke_device` 里调用它,因为撤销语义横跨三块状态:core 的设备表、
    /// 宿主的推送绑定表、以及自托管发送端的绑定。core 只能动第一块,所以把「这个
    /// 设备不再有权限」明确交给宿主 —— 而不是让宿主去猜哪个事件等于撤销。
    ///
    /// 实现方**必须**做到:停止向该设备推送(本地绑定失效 + 通知发送端解绑)。
    /// 失败不该阻断撤销本身(权限已经收回),但要回报出来。
    async fn device_revoked(&self, device_id: &str) -> Result<Value, String>;
}
