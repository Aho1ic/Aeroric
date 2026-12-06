//! 浏览器操作和桌面操作共用的类型（2026-12-05 从 `browser.rs` 挪出来，桌面操作 v1 复用）。
//!
//! 控制者、授权作用域、对外动作类别、回执。`browser.rs` 原样 re-export，旧的引用路径不变；
//! 桌面的回执里 `host` 放 bundle id，`target` 放“窗口标题 · 元素”。

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Controller {
    Agent,
    User,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GrantScope {
    Once,
    Task,
    Always,
    Deny,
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
