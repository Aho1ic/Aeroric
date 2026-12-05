//! 浏览器操作 v1（2026-12-04，路线 Q-N5a–Q-N5n，笔记 `2026-12-04-browser-use-v1`）。
//!
//! Agent 经 `aeroric_context` 的 Browser 组操作 Aeroric 自己启动的无头
//! Chromium；用户在中栏面板里看画面、接管。这里是 App、宿主和 MCP 侧共用的
//! 类型和方法名。
//!
//! 不变量（宿主和 core 守住，这里只定形状）：
//! - ref 绑定快照 id 和控制代次，任何一次动作之后旧快照的 ref 全部失效；
//! - 对外动作只能走 `commit`，一律等用户批准，不看会话的权限模式；
//! - Aeroric 自己发起的审批是 `PermissionRequest`，id 以 [`PERMISSION_PREFIX`] 开头。

use serde::{Deserialize, Serialize};

// ── App 调的方法 ─────────────────────────────────────────────────────────────

/// `{taskId}` → [`WorkspaceView`]（没有工作区时 `workspace` 为空）。
pub const WORKSPACE_METHOD: &str = "browser.workspace";
/// `{taskId, afterSeq}` → [`FrameReply`]；没有新帧时最多等 1 秒。
pub const FRAMES_METHOD: &str = "browser.frames";
/// `{taskId}`：用户接管，代次加一。
pub const TAKE_OVER_METHOD: &str = "browser.takeOver";
/// `{taskId}`：还给 Agent，代次加一。
pub const HAND_BACK_METHOD: &str = "browser.handBack";
/// `{taskId, generation, event: InputEvent}`：只在用户控制且代次一致时接受。
pub const INPUT_METHOD: &str = "browser.input";
/// `{taskId}`：停止：作废在途动作、关掉浏览器。
pub const STOP_METHOD: &str = "browser.stop";
/// `{taskId, requestId, decision: GrantScope}`：Mac 端审批卡的四个选项
/// （手机走 `session.respond`，只有三个：一次 / 本任务 / 拒绝）。
pub const DECIDE_METHOD: &str = "browser.decide";
/// `{projectId}` → [`ProjectBrowser`]。
pub const SETTINGS_METHOD: &str = "browser.settings";
/// `{projectId, enabled?, blockedHosts?}` → [`ProjectBrowser`]。
pub const SETTINGS_SET_METHOD: &str = "browser.settingsSet";
/// `{projectId, host, kind}`：撤销一条“总是 / 拒绝”。
pub const REVOKE_GRANT_METHOD: &str = "browser.revokeGrant";
/// `{taskId}` → `{receipts: [Receipt]}`。
pub const RECEIPTS_METHOD: &str = "browser.receipts";
/// `{taskId, receiptId, which: "before"|"after"}` → `{jpegBase64}`。
pub const RECEIPT_FRAME_METHOD: &str = "browser.receiptFrame";
/// `{taskId}`：删掉这个任务的关键帧。
pub const DELETE_FRAMES_METHOD: &str = "browser.deleteFrames";

// ── context server 调的方法（token 定位任务） ─────────────────────────────────

pub const CONTEXT_AVAILABLE_METHOD: &str = "context.browserAvailable";
pub const CONTEXT_OPEN_METHOD: &str = "context.browserOpen";
pub const CONTEXT_OBSERVE_METHOD: &str = "context.browserObserve";
pub const CONTEXT_ACT_METHOD: &str = "context.browserAct";
pub const CONTEXT_AWAIT_METHOD: &str = "context.browserAwait";
pub const CONTEXT_WAIT_METHOD: &str = "context.browserWait";
pub const CONTEXT_REQUEST_USER_METHOD: &str = "context.browserRequestUser";
pub const CONTEXT_FINISH_METHOD: &str = "context.browserFinish";

// ── 审批 ─────────────────────────────────────────────────────────────────────

/// Aeroric 自己发起的审批 id 的前缀；`session.respond` 见到它就交给浏览器服务。
pub const PERMISSION_PREFIX: &str = "aeroric-browser:";
/// 第一次访问站点、第一次下载：`PermissionRequest.kind`。
pub const KIND_SITE: &str = "browser.site";
/// 对外动作：`PermissionRequest.kind`。
pub const KIND_COMMIT: &str = "browser.commit";
/// 付款类只能在 Mac 上批：放进 `PermissionRequest.options`，手机端看到只显示不给按钮。
pub const OPTION_MAC_ONLY: &str = "macOnly";

/// MCP 侧一次等待最多这么久；到点返回 `awaiting_user`，Agent 再调 `browser_wait`。
pub const AWAIT_SLICE_MS: u64 = 50_000;
/// 关键帧默认保留天数（Q-N5g）。
pub const FRAME_RETENTION_DAYS: u64 = 30;

pub fn is_browser_request(id: &str) -> bool {
    id.starts_with(PERMISSION_PREFIX)
}

// ── 类型 ─────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Controller {
    Agent,
    User,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GrantKind {
    Access,
    Download,
    /// v1 不提供上传工具，类型先留着。
    Upload,
    /// 执行任意页面脚本；v1 不提供工具，类型先留着。
    Script,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GrantScope {
    Once,
    Task,
    Always,
    Deny,
}

/// 按项目保存的授权（`always` / `deny`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteGrant {
    pub host: String,
    pub kind: GrantKind,
    pub scope: GrantScope,
    /// `mac` | `phone` | `settings`。
    pub decided_by: String,
    pub at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActKind {
    Click,
    /// 在输入框里输入（先清空）。
    Type,
    Select,
    Scroll,
    Press,
    /// 对外动作：提交、发送、付款、删除、改设置、登录。一律等用户批准。
    Commit,
}

/// R1 认出的对外动作类别。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CommitClass {
    Submit,
    Send,
    Pay,
    Delete,
    Settings,
    Login,
}

impl CommitClass {
    pub fn label(self) -> &'static str {
        match self {
            Self::Submit => "提交",
            Self::Send => "发送",
            Self::Pay => "付款",
            Self::Delete => "删除",
            Self::Settings => "改设置",
            Self::Login => "登录",
        }
    }
    /// 只能在 Mac 上批（Q-N5n）。
    pub fn mac_only(self) -> bool {
        matches!(self, Self::Pay)
    }
}

/// 回执的结果层。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReceiptLayer {
    /// 发出去了，还没读回。
    Dispatched,
    /// 读回确认生效。
    Confirmed,
    /// 发出去了，但读回没看到变化，或者超时。
    Unknown,
    /// 没有执行：授权被拒、ref 过期、规则拦下、守卫拦下。
    Refused,
}

/// 参数摘要：只记长度和字段类型；密码类字段 `redacted`，不记任何内容。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_len: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field_type: Option<String>,
    #[serde(default)]
    pub redacted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalBasis {
    pub request_id: String,
    /// `mac` | `phone`。
    pub decided_by: String,
    pub at_ms: u64,
}

/// 一个动作一条（Q-N5g）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub id: String,
    pub task_id: String,
    pub generation: u64,
    /// `open` | `click` | `type` | … | `commit` | `takeOver` | `handBack`。
    pub action: String,
    pub host: String,
    /// 目标元素的角色和名字（“button 提交”）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_class: Option<CommitClass>,
    #[serde(default)]
    pub params: ParamSummary,
    pub layer: ReceiptLayer,
    /// 依据哪条授权（“本任务允许 example.com”），或者为什么被拒。
    pub basis: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<ApprovalBasis>,
    #[serde(default)]
    pub frame_before: bool,
    #[serde(default)]
    pub frame_after: bool,
    pub at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub task_id: String,
    pub project_id: String,
    pub controller: Controller,
    pub generation: u64,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    /// 浏览器进程在跑。
    pub running: bool,
    /// Agent 请用户接管的原因（`browser_request_user`），用户接管后清掉。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_requested: Option<String>,
}

/// `browser.workspace` 的回复。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<Workspace>,
    #[serde(default)]
    pub receipts: Vec<Receipt>,
}

/// `browser.frames` 的回复：最新一帧。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameReply {
    pub seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jpeg_base64: Option<String>,
    pub width: u32,
    pub height: u32,
    pub generation: u64,
    pub controller: Controller,
}

/// 用户接管时，面板里的输入（坐标是页面 CSS 像素）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum InputEvent {
    Mouse {
        /// `mousePressed` | `mouseReleased` | `mouseMoved`。
        phase: String,
        x: f64,
        y: f64,
        #[serde(default)]
        click_count: u32,
    },
    Wheel {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
    },
    Key {
        /// `keyDown` | `keyUp`。
        phase: String,
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default)]
        key_code: u32,
    },
    /// 输入法上屏的文字。
    InsertText {
        text: String,
    },
}

/// 项目设置里的“浏览器操作”。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectBrowser {
    pub enabled: bool,
    #[serde(default)]
    pub blocked_hosts: Vec<String>,
    #[serde(default)]
    pub grants: Vec<SiteGrant>,
}

/// 快照里的一个可交互元素。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotNode {
    /// `e1` 起，每份快照从头编号。
    #[serde(rename = "ref")]
    pub reference: String,
    pub role: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default)]
    pub disabled: bool,
    /// 在 iframe 里时，iframe 的序号（主文档为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<u32>,
    /// R1 认出它是对外动作控件：普通 click 会被拒，要用 commit。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<CommitClass>,
}

/// `browser_observe` 给 Agent 的快照。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub id: String,
    pub generation: u64,
    pub url: String,
    pub title: String,
    pub nodes: Vec<SnapshotNode>,
    /// 页面可读文本的开头（有上限），已加边界标记。
    #[serde(default)]
    pub text: String,
    /// “页面可能未加载完”之类。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_names_are_camel_case() {
        assert_eq!(serde_json::to_value(GrantScope::Always).unwrap(), "always");
        assert_eq!(
            serde_json::to_value(ReceiptLayer::Unknown).unwrap(),
            "unknown"
        );
        assert_eq!(serde_json::to_value(ActKind::Commit).unwrap(), "commit");
        let node = SnapshotNode {
            reference: "e1".into(),
            role: "button".into(),
            name: "提交".into(),
            value: None,
            disabled: false,
            frame: None,
            commit: Some(CommitClass::Submit),
        };
        let v = serde_json::to_value(&node).unwrap();
        assert_eq!(v["ref"], "e1");
        assert_eq!(v["commit"], "submit");
    }

    #[test]
    fn input_events_are_tagged() {
        let e: InputEvent =
            serde_json::from_value(serde_json::json!({"type": "insertText", "text": "中文"}))
                .unwrap();
        assert_eq!(
            e,
            InputEvent::InsertText {
                text: "中文".into()
            }
        );
        let e: InputEvent = serde_json::from_value(serde_json::json!(
            {"type": "mouse", "phase": "mousePressed", "x": 1.0, "y": 2.0, "clickCount": 1}))
        .unwrap();
        assert!(matches!(e, InputEvent::Mouse { click_count: 1, .. }));
    }

    #[test]
    fn browser_requests_are_recognized_by_prefix() {
        assert!(is_browser_request("aeroric-browser:abc"));
        assert!(!is_browser_request("7"));
        assert!(CommitClass::Pay.mac_only());
        assert!(!CommitClass::Submit.mac_only());
    }
}
