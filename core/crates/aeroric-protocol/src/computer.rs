//! 桌面操作 v1（2026-12-05，路线 Q-N5，笔记 `2026-12-05-desktop-use-v1`）。
//!
//! Agent 经 `aeroric_context` 的 Computer 组，在后台操作用户逐个授权的 Mac App。
//! 引擎是 helper App “Aeroric Computer Use” 拉起的嵌入式 cua-driver。
//! 这里是 App、宿主和 MCP 侧共用的类型和方法名；回执、作用域、对外动作类别和浏览器共用（[`crate::actions`]）。
//!
//! 不变量（宿主和 core 守住，这里只定形状）：
//! - 元素引用绑定快照 id、树版本和控制代次，任何一次动作之后旧引用全部失效；
//! - 投递一律后台；前台只在用户批准的置前卡片之后执行一次；
//! - 对外动作只能走 `commit`，一律等用户批准，不看会话的权限模式；
//! - Aeroric 自己发起的审批是 `PermissionRequest`，id 以 [`PERMISSION_PREFIX`] 开头。

use serde::{Deserialize, Serialize};

pub use crate::actions::{
    ApprovalBasis, CommitClass, Controller, GrantScope, ParamSummary, Receipt, ReceiptLayer,
};

// ── App 调的方法 ─────────────────────────────────────────────────────────────

/// `{taskId}` → [`ComputerWorkspaceView`]（没有工作区时 `workspace` 为空）。
pub const WORKSPACE_METHOD: &str = "computer.workspace";
/// `{taskId}` → [`WindowFrame`]：目标窗口的当前画面（面板可见时每秒拉一次）。
pub const FRAME_METHOD: &str = "computer.frame";
/// `{taskId}`：立即中止，结束这个任务的 driver；在途动作记“状态不明”。
pub const STOP_METHOD: &str = "computer.stop";
/// `{taskId, requestId, decision}`，decision 是 `once` | `task` | `always` | `deny`。
/// Mac 上 App 授权卡的四个选项（手机只有三个，走 `session.respond`）。
pub const DECIDE_METHOD: &str = "computer.decide";
/// `{projectId}` → [`ProjectComputer`]。
pub const SETTINGS_METHOD: &str = "computer.settings";
/// `{projectId, enabled?}` → [`ProjectComputer`]。
pub const SETTINGS_SET_METHOD: &str = "computer.settingsSet";
/// `{projectId, bundleId}`：撤销一条“总是允许”或“拒绝”。
pub const REVOKE_GRANT_METHOD: &str = "computer.revokeGrant";
/// `{taskId}` → `{receipts: [Receipt]}`。
pub const RECEIPTS_METHOD: &str = "computer.receipts";
/// `{taskId, receiptId, after}` → `{jpegBase64?}`。
pub const RECEIPT_FRAME_METHOD: &str = "computer.receiptFrame";
/// `{taskId}`：删掉这个任务的关键帧，回执保留。
pub const DELETE_FRAMES_METHOD: &str = "computer.deleteFrames";
/// `{}` → [`ComputerPermissions`]：helper 在不在、两项系统授权的状态。
pub const PERMISSIONS_METHOD: &str = "computer.permissions";
/// 光标浮层开关（`{enabled}`），全机一个。
pub const OVERLAY_SET_METHOD: &str = "computer.overlaySet";

// ── context server（aeroric_context 的 Computer 组）调的方法 ─────────────────

pub const CONTEXT_AVAILABLE_METHOD: &str = "context.computerAvailable";
pub const CONTEXT_OPEN_METHOD: &str = "context.computerOpen";
pub const CONTEXT_OBSERVE_METHOD: &str = "context.computerObserve";
pub const CONTEXT_ACT_METHOD: &str = "context.computerAct";
pub const CONTEXT_AWAIT_METHOD: &str = "context.computerAwait";
pub const CONTEXT_WAIT_METHOD: &str = "context.computerWait";
pub const CONTEXT_REQUEST_USER_METHOD: &str = "context.computerRequestUser";
pub const CONTEXT_FINISH_METHOD: &str = "context.computerFinish";

// ── 审批 ─────────────────────────────────────────────────────────────────────

/// 宿主自己发起的审批卡，`PermissionRequest.id` 用这个前缀。
pub const PERMISSION_PREFIX: &str = "aeroric-computer:";
/// 第一次操作一个 App。
pub const KIND_APP: &str = "computer.app";
/// 对外动作。
pub const KIND_COMMIT: &str = "computer.commit";
/// 这一步后台做不到，要把 App 带到前台几秒（只能在 Mac 上批）。
pub const KIND_FOREGROUND: &str = "computer.foreground";
/// 一次最多等用户多久，之后返回 `awaiting_user`，Agent 用 wait 接着等。
pub const AWAIT_SLICE_MS: u64 = 50_000;
/// 关键帧保留天数（Q-N5g）。
pub const FRAME_RETENTION_DAYS: u64 = 30;
/// helper App 的 bundle id：系统授权记在它名下。
pub const HELPER_BUNDLE_ID: &str = "com.aeroric.computeruse";

pub fn is_computer_request(id: &str) -> bool {
    id.starts_with(PERMISSION_PREFIX)
}

// ── 类型 ─────────────────────────────────────────────────────────────────────

/// 按项目保存的 App 授权（`always` / `deny`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppGrant {
    pub bundle_id: String,
    /// App 的显示名（授权时读到的），只用于展示。
    #[serde(default)]
    pub name: String,
    pub scope: GrantScope,
    /// `mac` | `phone` | `settings`。
    pub decided_by: String,
    pub at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ComputerActKind {
    Click,
    /// 在元素里输入文字（不清空）。
    Type,
    PressKey,
    Hotkey,
    Scroll,
    /// 设元素的值（弹出菜单选一项、滑块）。
    SetValue,
    /// 按菜单路径执行（“文件 > 保存”）。
    Menu,
    /// 对外动作：发送、提交、付款、删除、改设置、登录。一律等用户批准。
    Commit,
}

/// 动作为什么暂时没发。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PauseReason {
    /// 目标 App 在前台：用户在用，等它离开前台。
    UserUsingTarget,
    /// 锁屏了。
    ScreenLocked,
    /// 等用户批准（App 授权、对外动作、置前）。
    AwaitingApproval,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerWorkspace {
    pub task_id: String,
    pub project_id: String,
    pub controller: Controller,
    pub generation: u64,
    /// 当前目标 App 和窗口（还没打开任何 App 时为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    /// 这个任务的 driver 在不在运行。
    pub running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<PauseReason>,
    /// Agent 用 `computer_request_user` 写的话。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_requested: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerWorkspaceView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<ComputerWorkspace>,
    #[serde(default)]
    pub receipts: Vec<Receipt>,
}

/// 目标窗口的一帧（JPEG）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowFrame {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jpeg_base64: Option<String>,
    pub width: u32,
    pub height: u32,
    pub generation: u64,
    #[serde(default)]
    pub window_title: String,
}

/// helper 和两项系统授权的状态（面板的引导用）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerPermissions {
    /// 包里有 helper，并且 cua-driver 在里面。
    pub helper_installed: bool,
    pub helper_running: bool,
    pub accessibility: bool,
    pub screen_recording: bool,
    /// helper 用固定证书签名（ad-hoc 时授权在下次重建后会失效）。
    pub stable_signature: bool,
    /// 不能用时给用户看的一句话。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Agent 动作时在目标窗口上画光标浮层（全机开关，默认开）。
    #[serde(default)]
    pub overlay: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectComputer {
    pub enabled: bool,
    #[serde(default)]
    pub grants: Vec<AppGrant>,
}

/// 给 Agent 的一次观察：带行号的元素树（文本），引用元素用 `<snapshot>:<行号>`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowSnapshot {
    pub id: String,
    pub bundle_id: String,
    pub window_title: String,
    pub generation: u64,
    pub tree: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_names_are_camel_case() {
        assert_eq!(
            serde_json::to_value(ComputerActKind::SetValue).unwrap(),
            "setValue"
        );
        assert_eq!(
            serde_json::to_value(PauseReason::UserUsingTarget).unwrap(),
            "userUsingTarget"
        );
        let grant = AppGrant {
            bundle_id: "com.apple.TextEdit".into(),
            name: "文本编辑".into(),
            scope: GrantScope::Always,
            decided_by: "mac".into(),
            at_ms: 1,
        };
        let v = serde_json::to_value(&grant).unwrap();
        assert_eq!(v["bundleId"], "com.apple.TextEdit");
        assert_eq!(v["scope"], "always");
        let p: ComputerPermissions = serde_json::from_value(serde_json::json!({
            "helperInstalled": true, "helperRunning": false, "accessibility": true,
            "screenRecording": false, "stableSignature": true
        }))
        .unwrap();
        assert!(p.accessibility && !p.screen_recording && p.problem.is_none());
    }

    #[test]
    fn computer_requests_are_recognized_by_prefix() {
        assert!(is_computer_request("aeroric-computer:abc"));
        assert!(!is_computer_request("aeroric-browser:abc"));
        assert!(!is_computer_request("7"));
    }
}
