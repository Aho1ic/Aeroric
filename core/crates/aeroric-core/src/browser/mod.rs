//! 浏览器操作 v1 的业务规则（笔记 `2026-12-04-browser-use-v1`）：工作区和
//! 控制代次、ref 绑定、站点授权、对外动作识别（R1）、回执和关键帧。
//! 这里不碰进程和 CDP，那是宿主端口的事；这里的东西都能单测。

pub mod contract;
pub mod rules;
pub mod store;

pub use contract::{ActError, BoundRef, Contract};
pub use rules::{classify, host_of, user_blocked, CommitHint, SiteCheck};
pub use store::{kind_label, Access, BrowserStore, StoreError, TaskGrants};
