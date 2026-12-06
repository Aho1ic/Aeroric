//! 桌面操作 v1 的宿主一侧（笔记 `2026-12-05-desktop-use-v1`）：
//! - [`helper`]：连 helper App “Aeroric Computer Use” 的控制套接字，必要时在后台启动它（全仓唯一的 `open`）；
//! - [`driver`]：cua-driver 的 MCP 客户端（代理，只转发）；
//! - [`engine`]：端口和 cua-driver 实现（投递一律后台，前台只有置前临时引擎一个入口）；
//! - [`service`]：工作区、App 授权、审批、读回、回执，以及 App 和 context server 的方法。

pub mod driver;
pub mod engine;
pub mod helper;
pub mod service;

pub use service::{ActParams, Computers};
