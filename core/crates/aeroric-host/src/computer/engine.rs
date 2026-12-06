//! 桌面引擎的端口和 cua-driver 实现。
//!
//! 投递一律后台：常规引擎不传 `delivery_mode`（driver 默认后台；bounded 模式下显式传任何值都算
//! “整个桌面的输入”被清单拒掉，`set_value` 也不认这个参数，2026-12-06 Mac mini 实测）。前台只有一个入口：
//! [`DesktopPort::start`] 传 `foreground: true` 拿到的临时引擎，它只在用户批准置前卡片后由服务创建、
//! 用一次、马上停掉（源码扫描测试钉住：`"foreground"` 只在本文件出现一次）。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use futures_util::future::BoxFuture;
use serde_json::{json, Map, Value};

use super::driver::DriverClient;
use super::helper::{driver_binary, Env, HelperClient};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowInfo {
    pub window_id: u64,
    pub title: String,
    pub on_screen: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenedApp {
    pub pid: i64,
    pub name: String,
    pub windows: Vec<WindowInfo>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Observed {
    pub snapshot_id: String,
    pub revision: Option<u64>,
    pub tree: String,
    pub window_title: String,
    pub jpeg_base64: Option<String>,
}

/// 一次动作：cua-driver 的工具名和参数（不含 `delivery_mode`，由引擎加）。
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub tool: &'static str,
    pub args: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// driver 说做了（还要读回确认）。
    Done(String),
    /// driver 拒了（清单之外、元素过期、参数不对…），原文。
    Refused(String),
    /// 这一步后台做不到（Electron 的输入和滚动、画布类 App）：要出置前卡片。
    BackgroundUnavailable(String),
}

pub trait DesktopEngine: Send + Sync {
    fn open<'a>(&'a self, bundle_id: &'a str) -> BoxFuture<'a, Result<OpenedApp, String>>;
    fn windows(&self, pid: i64) -> BoxFuture<'_, Result<Vec<WindowInfo>, String>>;
    fn observe<'a>(
        &'a self,
        pid: i64,
        window_id: u64,
        query: Option<&'a str>,
        screenshot: bool,
    ) -> BoxFuture<'a, Result<Observed, String>>;
    fn act<'a>(&'a self, call: &'a Call) -> BoxFuture<'a, Outcome>;
    /// 目标窗口的一帧 JPEG（base64），面板和关键帧用。
    fn frame(&self, pid: i64, window_id: u64) -> BoxFuture<'_, Result<Option<String>, String>>;
}

/// helper 一侧：环境、按任务启停 driver、菜单栏状态。
pub trait DesktopPort: Send + Sync {
    /// 包里有 helper（和 cua-driver）。
    fn installed(&self) -> bool;
    fn env(&self) -> BoxFuture<'_, Result<Env, String>>;
    /// 按清单拉起这个任务的 driver，连上它。`foreground` 是置前用的临时 driver。
    fn start<'a>(
        &'a self,
        task: &'a str,
        manifest: &'a Path,
        foreground: bool,
    ) -> BoxFuture<'a, Result<Arc<dyn DesktopEngine>, String>>;
    fn stop<'a>(&'a self, task: &'a str, foreground: bool) -> BoxFuture<'a, ()>;
    fn status<'a>(&'a self, label: &'a str) -> BoxFuture<'a, ()>;
}

// ── cua-driver 实现 ──────────────────────────────────────────────────────────

pub struct CuaEngine {
    driver: DriverClient,
    /// 只有 [`HelperPort::start`] 传 `foreground: true` 时为真。
    foreground: bool,
}

fn structured(v: &Value) -> &Value {
    v.get("structuredContent").unwrap_or(&Value::Null)
}

fn text_of(v: &Value) -> String {
    v.get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|c| c.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|c| c.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

fn image_of(v: &Value) -> Option<String> {
    v.get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|c| c.get("type").and_then(Value::as_str) == Some("image"))
        .and_then(|c| c.get("data").and_then(Value::as_str))
        .map(str::to_string)
}

/// 把 MCP 结果分成做了 / 拒了 / 后台做不到。
pub fn outcome_of(v: &Value) -> Outcome {
    let sc = structured(v);
    let text = text_of(v);
    let refused = v.get("isError").and_then(Value::as_bool) == Some(true)
        || matches!(
            sc.get("status").and_then(Value::as_str),
            Some("refused" | "error")
        );
    let first = text.lines().next().unwrap_or_default().to_string();
    if !refused {
        return Outcome::Done(first);
    }
    let blob = format!("{text} {sc}");
    if blob.contains("background_unavailable") {
        Outcome::BackgroundUnavailable(first)
    } else {
        Outcome::Refused(if first.is_empty() {
            sc.to_string()
        } else {
            first
        })
    }
}

fn revision_of(text: &str) -> Option<u64> {
    let i = text.find("ui_tree_revision=")? + "ui_tree_revision=".len();
    text[i..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .ok()
}

impl CuaEngine {
    async fn call(&self, tool: &str, args: Value) -> Result<Value, String> {
        self.driver.call(tool, args, Duration::from_secs(30)).await
    }
}

impl DesktopEngine for CuaEngine {
    fn open<'a>(&'a self, bundle_id: &'a str) -> BoxFuture<'a, Result<OpenedApp, String>> {
        Box::pin(async move {
            let r = self
                .call("launch_app", json!({"bundle_id": bundle_id}))
                .await?;
            if let Outcome::Refused(why) | Outcome::BackgroundUnavailable(why) = outcome_of(&r) {
                return Err(why);
            }
            let sc = structured(&r);
            let pid = sc
                .get("pid")
                .and_then(Value::as_i64)
                .ok_or("cua-driver 没给出 pid")?;
            let name = sc
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(bundle_id)
                .to_string();
            let mut windows = Vec::new();
            for _ in 0..15 {
                windows = self.windows(pid).await?;
                if !windows.is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            Ok(OpenedApp { pid, name, windows })
        })
    }

    fn windows(&self, pid: i64) -> BoxFuture<'_, Result<Vec<WindowInfo>, String>> {
        Box::pin(async move {
            // 一律带 pid：不带就算全屏观察，清单不放行。
            let r = self.call("list_windows", json!({"pid": pid})).await?;
            if let Outcome::Refused(why) = outcome_of(&r) {
                return Err(why);
            }
            Ok(structured(&r)
                .get("windows")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|w| w.get("layer").and_then(Value::as_i64).unwrap_or(0) == 0)
                .filter_map(|w| {
                    Some(WindowInfo {
                        window_id: w.get("window_id")?.as_u64()?,
                        title: w
                            .get("title")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        on_screen: w
                            .get("is_on_screen")
                            .and_then(Value::as_bool)
                            .unwrap_or(true),
                    })
                })
                .collect())
        })
    }

    fn observe<'a>(
        &'a self,
        pid: i64,
        window_id: u64,
        query: Option<&'a str>,
        screenshot: bool,
    ) -> BoxFuture<'a, Result<Observed, String>> {
        Box::pin(async move {
            let mut args = json!({"pid": pid, "window_id": window_id, "include_screenshot": screenshot,
                                  "screenshot_format": "jpeg", "max_image_dimension": 1280});
            if let Some(q) = query.filter(|q| !q.trim().is_empty()) {
                args["query"] = json!(q);
            }
            let r = self.call("get_window_state", args).await?;
            if let Outcome::Refused(why) | Outcome::BackgroundUnavailable(why) = outcome_of(&r) {
                return Err(why);
            }
            let sc = structured(&r);
            let text = text_of(&r);
            Ok(Observed {
                snapshot_id: sc
                    .get("snapshot_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                revision: revision_of(&text),
                tree: sc
                    .get("tree_markdown")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                window_title: sc
                    .get("window_title")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                jpeg_base64: screenshot.then(|| image_of(&r)).flatten(),
            })
        })
    }

    fn act<'a>(&'a self, call: &'a Call) -> BoxFuture<'a, Outcome> {
        Box::pin(async move {
            let mut args = match &call.args {
                Value::Object(m) => m.clone(),
                _ => Map::new(),
            };
            // 调用方给的 delivery_mode 一律作废：前台只来自置前临时引擎，后台不传（driver 默认）。
            args.remove("delivery_mode");
            if self.foreground {
                args.insert("delivery_mode".into(), json!("foreground"));
            }
            match self.call(call.tool, Value::Object(args)).await {
                Ok(r) => outcome_of(&r),
                Err(e) => Outcome::Refused(e),
            }
        })
    }

    fn frame(&self, pid: i64, window_id: u64) -> BoxFuture<'_, Result<Option<String>, String>> {
        Box::pin(async move {
            let r = self
                .call(
                    "get_window_state",
                    json!({"pid": pid, "window_id": window_id, "include_accessibility_tree": false,
                           "display_only": true, "screenshot_format": "jpeg", "max_image_dimension": 1280}),
                )
                .await?;
            if let Outcome::Refused(why) = outcome_of(&r) {
                return Err(why);
            }
            Ok(image_of(&r))
        })
    }
}

/// 真的 helper 端口。
pub struct HelperPort {
    helper: HelperClient,
    computer_dir: PathBuf,
    /// 环境变量 `AERORIC_COMPUTER_NO_OVERLAY=1` 强制关掉光标浮层（面板里的开关之外）。
    overlay_forced_off: bool,
}

impl HelperPort {
    /// `computer_dir` 是 `<data>/computer`；`app` 是 helper App 的路径。
    pub fn new(computer_dir: &Path, app: PathBuf, overlay_forced_off: bool) -> Self {
        Self {
            helper: HelperClient::new(computer_dir, app),
            computer_dir: computer_dir.to_path_buf(),
            overlay_forced_off,
        }
    }

    /// 任务套接字：Unix 套接字路径上限 104 字节，数据目录太长（用户名长一点就超），所以放在每个用户
    /// 自己的临时目录（`$TMPDIR`，macOS 上是 `/var/folders/…/T/`，权限 0700）下，按任务 id 取短哈希。
    fn socket(&self, task: &str, foreground: bool) -> PathBuf {
        socket_in(&std::env::temp_dir(), task, foreground)
    }

    pub async fn shutdown(&self) {
        self.helper.shutdown_if_connected().await;
    }
}

impl DesktopPort for HelperPort {
    fn installed(&self) -> bool {
        driver_binary(self.helper.app()).exists()
    }

    fn env(&self) -> BoxFuture<'_, Result<Env, String>> {
        Box::pin(self.helper.env())
    }

    fn start<'a>(
        &'a self,
        task: &'a str,
        manifest: &'a Path,
        foreground: bool,
    ) -> BoxFuture<'a, Result<Arc<dyn DesktopEngine>, String>> {
        Box::pin(async move {
            let socket = self.socket(task, foreground);
            if let Some(dir) = socket.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            let overlay = !self.overlay_forced_off
                && aeroric_core::computer::store::overlay_on(&self.computer_dir);
            self.helper
                .start(task, manifest, &socket, foreground, overlay)
                .await?;
            let home = self.computer_dir.join("driver-home");
            let driver =
                DriverClient::connect(&driver_binary(self.helper.app()), &socket, &home).await?;
            Ok(Arc::new(CuaEngine { driver, foreground }) as Arc<dyn DesktopEngine>)
        })
    }

    fn stop<'a>(&'a self, task: &'a str, foreground: bool) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if foreground {
                self.helper.stop(&format!("{task}#foreground")).await;
            } else {
                self.helper.stop(task).await;
            }
        })
    }

    fn status<'a>(&'a self, label: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(self.helper.status(label))
    }
}

fn socket_in(tmp: &Path, task: &str, foreground: bool) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    task.hash(&mut h);
    foreground.hash(&mut h);
    tmp.join("aeroric-cu")
        .join(format!("{:012x}.sock", h.finish() & 0xffff_ffff_ffff))
}

/// 关键帧要原始 JPEG 字节。
pub fn decode_jpeg(b64: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD.decode(b64).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcomes_split_done_refused_and_background_unavailable() {
        let done = json!({"content": [{"type": "text", "text": "Clicked.\nmore"}]});
        assert_eq!(outcome_of(&done), Outcome::Done("Clicked.".into()));
        let refused = json!({"isError": true, "content": [{"type": "text", "text": "Permission denied: tool 'bring_to_front' is outside the capability manifest"}]});
        assert!(
            matches!(outcome_of(&refused), Outcome::Refused(t) if t.contains("bring_to_front"))
        );
        let bg = json!({"content": [{"type": "text", "text": "Background input refused (background_unavailable): Electron"}],
                        "structuredContent": {"status": "refused", "refusal": {"code": "background_unavailable"}}});
        assert!(matches!(outcome_of(&bg), Outcome::BackgroundUnavailable(_)));
    }

    #[test]
    fn the_tree_revision_comes_from_the_header_line() {
        assert_eq!(
            revision_of("window_id=2604 pid=1 elements=208 snapshot_id=s1 ui_tree_revision=1796481938130683\n"),
            Some(1796481938130683)
        );
        assert_eq!(revision_of("no revision"), None);
    }

    #[test]
    fn task_sockets_fit_the_unix_path_limit() {
        // macOS 的每用户临时目录长这样（49 字节）。
        let tmp = Path::new("/var/folders/4_/p3l5n0_14fx_x0000gn/T/");
        let s = socket_in(tmp, "57F8AF67-5FA0-4F42-804B-D62AA9C681B1", false);
        assert!(
            s.to_string_lossy().len() + ".pid".len() < 104,
            "{}",
            s.display()
        );
        assert_ne!(
            s,
            socket_in(tmp, "57F8AF67-5FA0-4F42-804B-D62AA9C681B1", true)
        );
        assert_ne!(s, socket_in(tmp, "another-task", false));
    }
}
