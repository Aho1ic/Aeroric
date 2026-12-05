//! 浏览器操作 v1 的宿主一侧（笔记 `2026-12-04-browser-use-v1`）：
//! - [`cdp`]：DevTools 连接和守卫；
//! - [`chromium`]：进程（无头、独立进程组、清理遗留）；
//! - [`engine`]：端口和 CDP 实现；
//! - [`service`]：工作区、授权、审批、回执，以及 App 和 context server 的方法。

pub mod cdp;
pub mod chromium;
pub mod engine;
pub mod service;

pub use service::Browsers;
