//! 一条到无头 Chromium 的 DevTools WebSocket 连接（自写 CDP，笔记
//! `2026-12-04-browser-use-v1`；用已有的 `tokio-tungstenite`，不加新 crate）。
//!
//! 守卫在这一层：所有 CDP 命令都经 [`Cdp::call`] 发出，按方法名过滤
//! （见 [`guard`]）。v1 只有无头实例；有窗口的实例（P3）一律不许激活标签。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

/// 一次 CDP 调用的默认超时（spike：有一次导航 2 分钟没返回）。
pub const CALL_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CdpError {
    /// 连接断了或者没连上。
    Closed(String),
    Timeout(String),
    /// Chromium 回了错误。
    Remote(String),
    /// 守卫拦下。
    Guarded(String),
}

impl std::fmt::Display for CdpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Closed(m) => write!(f, "浏览器连接断了：{m}"),
            Self::Timeout(m) => write!(f, "浏览器没有在时限内回应：{m}"),
            Self::Remote(m) => write!(f, "浏览器报错：{m}"),
            Self::Guarded(m) => write!(f, "被守卫拦下：{m}"),
        }
    }
}

/// 实例的形态：决定守卫放不放行激活类命令。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Headless,
    /// 有窗口（P3 接用户 Chrome 时才会有）。
    Windowed,
}

/// 这些命令会让有窗口的浏览器跑到前台（spike：无头实例里激活标签不影响 macOS 前台）。
const ACTIVATING: &[&str] = &["Page.bringToFront", "Target.activateTarget"];
/// 任何实例都不许：会弹出真窗口或者改浏览器自身的窗口。
const NEVER: &[&str] = &[
    "Browser.setWindowBounds",
    "Browser.setDockTile",
    "Target.createBrowserContext",
];

/// 守卫：拦下的命令返回原因。
pub fn guard(mode: Mode, method: &str, params: &Value) -> Result<(), String> {
    if NEVER.contains(&method) {
        return Err(format!("{method} 不允许"));
    }
    if mode == Mode::Windowed && ACTIVATING.contains(&method) {
        return Err(format!("有窗口的浏览器不能 {method}（会抢前台）"));
    }
    if method == "Target.createTarget" {
        if params.get("newWindow").and_then(Value::as_bool) == Some(true) {
            return Err("不能开新窗口".into());
        }
        if mode == Mode::Windowed && params.get("background").and_then(Value::as_bool) != Some(true)
        {
            return Err("有窗口的浏览器只能在后台开标签".into());
        }
    }
    Ok(())
}

type Waiters = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, CdpError>>>>>;

/// 收到的事件：`(sessionId, method, params)`。
#[derive(Clone, Debug)]
pub struct Event {
    pub session: Option<String>,
    pub method: String,
    pub params: Value,
}

pub struct Cdp {
    mode: Mode,
    next: AtomicU64,
    out: mpsc::UnboundedSender<Message>,
    waiters: Waiters,
    events: broadcast::Sender<Event>,
    closed: Arc<Mutex<Option<String>>>,
}

impl Cdp {
    pub async fn connect(ws_url: &str, mode: Mode) -> Result<Arc<Self>, CdpError> {
        let (socket, _) =
            tokio::time::timeout(CALL_TIMEOUT, tokio_tungstenite::connect_async(ws_url))
                .await
                .map_err(|_| CdpError::Timeout("连接 DevTools".into()))?
                .map_err(|e| CdpError::Closed(e.to_string()))?;
        let (mut sink, mut stream) = socket.split();
        let (out, mut rx) = mpsc::unbounded_channel::<Message>();
        let waiters: Waiters = Arc::default();
        let (events, _) = broadcast::channel(512);
        let closed: Arc<Mutex<Option<String>>> = Arc::default();
        tokio::spawn(async move {
            while let Some(message) = rx.recv().await {
                if sink.send(message).await.is_err() {
                    break;
                }
            }
        });
        {
            let waiters = Arc::clone(&waiters);
            let events = events.clone();
            let closed = Arc::clone(&closed);
            tokio::spawn(async move {
                let reason = loop {
                    match stream.next().await {
                        Some(Ok(Message::Text(text))) => {
                            let Ok(value) = serde_json::from_str::<Value>(&text) else {
                                continue;
                            };
                            if let Some(id) = value.get("id").and_then(Value::as_u64) {
                                if let Some(tx) = waiters.lock().remove(&id) {
                                    let result = match value.get("error") {
                                        Some(error) => Err(CdpError::Remote(
                                            error["message"]
                                                .as_str()
                                                .unwrap_or("未知错误")
                                                .to_string(),
                                        )),
                                        None => {
                                            Ok(value.get("result").cloned().unwrap_or(json!({})))
                                        }
                                    };
                                    let _ = tx.send(result);
                                }
                            } else if let Some(method) = value.get("method").and_then(Value::as_str)
                            {
                                let _ = events.send(Event {
                                    session: value
                                        .get("sessionId")
                                        .and_then(Value::as_str)
                                        .map(str::to_string),
                                    method: method.to_string(),
                                    params: value.get("params").cloned().unwrap_or(Value::Null),
                                });
                            }
                        }
                        Some(Ok(Message::Close(_))) | None => break "浏览器关闭了连接".to_string(),
                        Some(Err(e)) => break e.to_string(),
                        Some(Ok(_)) => {}
                    }
                };
                *closed.lock() = Some(reason.clone());
                for (_, tx) in waiters.lock().drain() {
                    let _ = tx.send(Err(CdpError::Closed(reason.clone())));
                }
            });
        }
        Ok(Arc::new(Self {
            mode,
            next: AtomicU64::new(1),
            out,
            waiters,
            events,
            closed,
        }))
    }

    pub fn is_closed(&self) -> bool {
        self.closed.lock().is_some()
    }

    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    pub async fn call(
        &self,
        method: &str,
        params: Value,
        session: Option<&str>,
    ) -> Result<Value, CdpError> {
        self.call_within(method, params, session, CALL_TIMEOUT)
            .await
    }

    pub async fn call_within(
        &self,
        method: &str,
        params: Value,
        session: Option<&str>,
        limit: Duration,
    ) -> Result<Value, CdpError> {
        guard(self.mode, method, &params).map_err(CdpError::Guarded)?;
        if let Some(reason) = self.closed.lock().clone() {
            return Err(CdpError::Closed(reason));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut message = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        let (tx, rx) = oneshot::channel();
        self.waiters.lock().insert(id, tx);
        if self.out.send(Message::Text(message.to_string())).is_err() {
            self.waiters.lock().remove(&id);
            return Err(CdpError::Closed("发送失败".into()));
        }
        match tokio::time::timeout(limit, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(CdpError::Closed("连接已结束".into())),
            Err(_) => {
                self.waiters.lock().remove(&id);
                Err(CdpError::Timeout(method.to_string()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_may_activate_its_own_tab_but_windowed_may_not() {
        assert!(guard(Mode::Headless, "Page.bringToFront", &json!({})).is_ok());
        assert!(guard(Mode::Windowed, "Page.bringToFront", &json!({})).is_err());
        assert!(guard(Mode::Windowed, "Target.activateTarget", &json!({})).is_err());
        assert!(guard(
            Mode::Headless,
            "Target.createTarget",
            &json!({"url": "about:blank", "background": false})
        )
        .is_ok());
        assert!(guard(
            Mode::Windowed,
            "Target.createTarget",
            &json!({"url": "about:blank"})
        )
        .is_err());
        assert!(guard(
            Mode::Headless,
            "Target.createTarget",
            &json!({"newWindow": true})
        )
        .is_err());
        assert!(guard(Mode::Headless, "Browser.setWindowBounds", &json!({})).is_err());
        assert!(guard(Mode::Headless, "Input.dispatchMouseEvent", &json!({})).is_ok());
    }
}
