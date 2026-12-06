//! 桌面操作 v1 的业务规则（笔记 `2026-12-05-desktop-use-v1`）：硬拒清单、对外动作识别（R1）、
//! 控制代次和元素引用、cua-driver 能力清单的生成、App 授权、回执和关键帧。
//! 这里不碰进程、套接字和 cua-driver，那是宿主端口的事；这里的东西都能单测。

pub mod contract;
pub mod manifest;
pub mod rules;
pub mod store;

pub use contract::{rows_of, ActError, Bound, Contract, Snapshot};
pub use rules::{
    classify_element, classify_menu, hard_denied, hotkey_needs_commit, is_secure_field,
    key_needs_commit,
};
pub use store::{Access, ComputerStore, StoreError, TaskApps};
