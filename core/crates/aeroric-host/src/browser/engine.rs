//! 浏览器端口：服务只经 [`Engine`] 操作浏览器，测试用假引擎替换。
//! [`CdpEngine`] 是真实现：一个无头 Chromium、一个工作标签（保持激活，spike
//! 结论 2），快照取自无障碍树，ref 绑定 `backendNodeId`。
//!
//! 快照的紧凑文本格式和“只列可交互元素”的做法借自 agent-browser
//! （vercel-labs/agent-browser，Apache-2.0）；代码是自写的。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use aeroric_core::browser::BoundRef;
use aeroric_protocol::browser::{ActKind, InputEvent};
use base64::Engine as _;
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use serde_json::{json, Value};

use super::cdp::{Cdp, CdpError, Mode};
use super::chromium::Chromium;

/// 导航的时限（spike：有一次导航 2 分钟没返回）。
pub const NAVIGATE_TIMEOUT: Duration = Duration::from_secs(30);
/// 读当前页标题和网址最多等多久（页面正在跳转时读不到，下次再读）。
pub const PAGE_INFO_TIMEOUT: Duration = Duration::from_millis(800);
/// 动作之后等页面稳定的上限。
pub const SETTLE_LIMIT: Duration = Duration::from_secs(3);
/// 一份快照最多列这么多元素。
pub const MAX_NODES: usize = 400;
/// 页面文本最多带这么多字。
pub const MAX_TEXT_CHARS: usize = 4000;

/// 快照里一个可交互元素（还没编 ref）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawNode {
    pub backend_node_id: i64,
    pub role: String,
    pub name: String,
    pub value: Option<String>,
    pub disabled: bool,
    pub frame: Option<u32>,
    pub form_submit: bool,
    pub form_has_password: bool,
    pub in_form: bool,
    pub field_type: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct RawSnapshot {
    pub url: String,
    pub title: String,
    pub nodes: Vec<RawNode>,
    pub text: String,
    pub loading: bool,
    /// 有跨站 iframe 没有列出来。
    pub skipped_frames: bool,
}

/// 页面状态的指纹：动作前后比对，看动作有没有生效。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageMark {
    pub url: String,
    pub mutations: i64,
    pub focused_len: i64,
    pub scroll_y: i64,
}

#[derive(Clone, Debug, Default)]
pub struct ActArgs {
    pub text: Option<String>,
    pub value: Option<String>,
    pub key: Option<String>,
    pub dy: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineError {
    /// 引擎拒绝执行（被遮挡、禁用、选项不存在）：一定没有执行。
    Refused(String),
    /// 出错了；动作可能执行了也可能没有。
    Failed(String),
}

impl EngineError {
    pub fn message(&self) -> &str {
        match self {
            Self::Refused(m) | Self::Failed(m) => m,
        }
    }
}

impl From<CdpError> for EngineError {
    fn from(e: CdpError) -> Self {
        match e {
            CdpError::Guarded(m) => Self::Refused(format!("被守卫拦下：{m}")),
            other => Self::Failed(other.to_string()),
        }
    }
}

pub type EngineResult<T> = Result<T, EngineError>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub seq: u64,
    pub jpeg_base64: String,
    pub width: u32,
    pub height: u32,
}

/// 浏览器端口。每个任务一个实例。
pub trait Engine: Send + Sync {
    fn navigate<'a>(&'a self, url: &'a str) -> BoxFuture<'a, EngineResult<()>>;
    fn snapshot(&self) -> BoxFuture<'_, EngineResult<RawSnapshot>>;
    /// 节点还在、角色和名字没变。
    fn verify<'a>(&'a self, node: &'a BoundRef) -> BoxFuture<'a, EngineResult<bool>>;
    fn act<'a>(
        &'a self,
        node: Option<&'a BoundRef>,
        kind: ActKind,
        args: &'a ActArgs,
    ) -> BoxFuture<'a, EngineResult<()>>;
    fn mark(&self) -> BoxFuture<'_, EngineResult<PageMark>>;
    /// 等页面稳定，返回和 `before` 比有没有变化。
    fn settle<'a>(&'a self, before: &'a PageMark) -> BoxFuture<'a, EngineResult<bool>>;
    fn screenshot(&self) -> BoxFuture<'_, EngineResult<Vec<u8>>>;
    /// 页面开出的新标签：并入工作区并切过去；返回切过去的 URL。
    fn adopt_new_tab(&self) -> BoxFuture<'_, EngineResult<Option<String>>>;
    fn wait_text<'a>(&'a self, text: &'a str, limit: Duration)
        -> BoxFuture<'a, EngineResult<bool>>;
    fn wait_load(&self, limit: Duration) -> BoxFuture<'_, EngineResult<bool>>;
    /// 最新一帧画面（按需开始推流）。
    fn frame(&self) -> BoxFuture<'_, EngineResult<Option<Frame>>>;
    fn input<'a>(&'a self, event: &'a InputEvent) -> BoxFuture<'a, EngineResult<()>>;
    fn allow_downloads<'a>(&'a self, allow: bool) -> BoxFuture<'a, EngineResult<()>>;
    /// 页面最近有没有被拒的下载（取完清掉）。
    fn take_denied_download(&self) -> Option<String>;
    /// 上次记下的当前页（网址、标题）。
    fn page_info(&self) -> (String, String);
    /// 现读当前页的网址和标题并记下。
    ///
    /// 目检 1205b：原来只有快照会更新 `page_info`，打开新页后没看快照，面板上方就停在上一页（或者是空的）。
    fn refresh_page_info(&self) -> BoxFuture<'_, EngineResult<(String, String)>> {
        Box::pin(async move { Ok(self.page_info()) })
    }
    fn alive(&self) -> bool;
}

/// 浏览器可以从哪里来。
pub trait EngineFactory: Send + Sync {
    fn launch<'a>(
        &'a self,
        profile: PathBuf,
        downloads: PathBuf,
    ) -> BoxFuture<'a, Result<Arc<dyn Engine>, String>>;
}

/// 真实现的工厂：找系统里的 Chromium 系浏览器。
pub struct CdpFactory;

impl EngineFactory for CdpFactory {
    fn launch<'a>(
        &'a self,
        profile: PathBuf,
        downloads: PathBuf,
    ) -> BoxFuture<'a, Result<Arc<dyn Engine>, String>> {
        Box::pin(async move {
            let binary = super::chromium::find_binary().ok_or_else(|| {
                "没有找到 Chromium 系浏览器（Google Chrome、Chromium、Edge、Brave 之一）；装一个，或者用环境变量 AERORIC_CHROMIUM 指定".to_string()
            })?;
            let (p, d) = (profile.clone(), downloads.clone());
            let chromium = tokio::task::spawn_blocking(move || Chromium::launch(&binary, &p, &d))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.0)?;
            let engine = CdpEngine::attach(chromium, downloads)
                .await
                .map_err(|e| e.message().to_string())?;
            Ok(Arc::new(engine) as Arc<dyn Engine>)
        })
    }
}

struct Current {
    target: String,
    session: String,
    url: String,
    title: String,
}

pub struct CdpEngine {
    cdp: Arc<Cdp>,
    chromium: Mutex<Chromium>,
    page: Mutex<Current>,
    known_targets: Mutex<Vec<String>>,
    latest: Arc<Mutex<Option<Frame>>>,
    casting: Mutex<Option<(String, Instant)>>,
    denied_download: Arc<Mutex<Option<String>>>,
    downloads: PathBuf,
}

const INTERACTIVE: &[&str] = &[
    "button",
    "link",
    "textbox",
    "searchbox",
    "combobox",
    "checkbox",
    "radio",
    "switch",
    "slider",
    "spinbutton",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "tab",
    "option",
    "listbox",
    "treeitem",
];

/// 页面里给元素补表单信息：是不是提交按钮、表单里有没有密码框、输入框的 type。
const FORM_PROBE: &str = r#"function () {
  const el = this;
  const tag = (el.tagName || '').toUpperCase();
  const t = ((el.getAttribute && el.getAttribute('type')) || '').toLowerCase();
  const form = el.form || (el.closest && el.closest('form')) || null;
  const submit = !!form && ((tag === 'BUTTON' && (t === '' || t === 'submit')) || (tag === 'INPUT' && (t === 'submit' || t === 'image')));
  const pw = !!form && !!form.querySelector('input[type=password]');
  return { submit, pw, inForm: !!form, type: (tag === 'INPUT' ? (el.type || 'text') : '') };
}"#;

const MARK: &str = r#"(() => {
  if (!window.__aeroricMut) {
    window.__aeroricMut = 1;
    try { new MutationObserver(m => { window.__aeroricMut += m.length; })
      .observe(document, { subtree: true, childList: true, attributes: true, characterData: true }); } catch (e) {}
  }
  // 只看能输入的元素：按钮也有 value，焦点挪到按钮上不算页面变化（真引擎回归 T10c）。
  const a = document.activeElement;
  const typing = a && (a.tagName === 'INPUT' || a.tagName === 'TEXTAREA' || a.isContentEditable);
  return { u: location.href, m: window.__aeroricMut, f: typing ? String(a.value ?? a.textContent ?? '').length : -1,
           s: Math.round(window.scrollY), r: document.readyState };
})()"#;

impl CdpEngine {
    async fn attach(chromium: Chromium, downloads: PathBuf) -> EngineResult<Self> {
        let cdp = Cdp::connect(&chromium.ws_url, Mode::Headless).await?;
        let targets = cdp.call("Target.getTargets", json!({}), None).await?;
        let first = targets["targetInfos"]
            .as_array()
            .and_then(|list| list.iter().find(|t| t["type"] == "page"))
            .and_then(|t| t["targetId"].as_str())
            .map(str::to_string);
        // 工作标签保持激活（spike：后台标签没有画面、滚轮会卡住）。
        let target = match first {
            Some(id) => id,
            None => cdp
                .call(
                    "Target.createTarget",
                    json!({"url": "about:blank", "background": false}),
                    None,
                )
                .await?["targetId"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        };
        let engine = Self {
            cdp,
            chromium: Mutex::new(chromium),
            page: Mutex::new(Current {
                target: String::new(),
                session: String::new(),
                url: String::new(),
                title: String::new(),
            }),
            known_targets: Mutex::new(Vec::new()),
            latest: Arc::default(),
            casting: Mutex::new(None),
            denied_download: Arc::default(),
            downloads,
        };
        engine.switch_to(&target).await?;
        engine.allow_downloads_now(false).await?;
        engine.watch_downloads();
        Ok(engine)
    }

    fn session(&self) -> String {
        self.page.lock().session.clone()
    }

    async fn switch_to(&self, target: &str) -> EngineResult<()> {
        let attached = self
            .cdp
            .call(
                "Target.attachToTarget",
                json!({"targetId": target, "flatten": true}),
                None,
            )
            .await?;
        let session = attached["sessionId"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let s = Some(session.as_str());
        self.cdp.call("Page.enable", json!({}), s).await?;
        self.cdp.call("Runtime.enable", json!({}), s).await?;
        self.cdp.call("DOM.enable", json!({}), s).await?;
        self.cdp.call("Accessibility.enable", json!({}), s).await?;
        self.cdp
            .call(
                "Emulation.setDeviceMetricsOverride",
                json!({"width": 1280, "height": 800, "deviceScaleFactor": 1, "mobile": false}),
                s,
            )
            .await?;
        // 无头实例里激活自己的工作标签，不影响 macOS 前台（spike 实测 0 次变化）。
        self.cdp.call("Page.bringToFront", json!({}), s).await?;
        {
            let mut page = self.page.lock();
            page.target = target.to_string();
            page.session = session;
        }
        self.known_targets.lock().push(target.to_string());
        *self.casting.lock() = None;
        Ok(())
    }

    async fn allow_downloads_now(&self, allow: bool) -> EngineResult<()> {
        let mut params =
            json!({"behavior": if allow { "allow" } else { "deny" }, "eventsEnabled": true});
        if allow {
            params["downloadPath"] = json!(self.downloads.display().to_string());
        }
        self.cdp
            .call("Browser.setDownloadBehavior", params, None)
            .await?;
        Ok(())
    }

    fn watch_downloads(&self) {
        let mut events = self.cdp.events();
        let denied = Arc::clone(&self.denied_download);
        tokio::spawn(async move {
            while let Ok(event) = events.recv().await {
                if event.method == "Browser.downloadProgress" && event.params["state"] == "canceled"
                {
                    denied
                        .lock()
                        .get_or_insert_with(|| "页面尝试下载文件".into());
                }
                if event.method == "Browser.downloadWillBegin" {
                    let url = event.params["url"].as_str().unwrap_or_default().to_string();
                    *denied.lock() = Some(url);
                }
                if event.method == "Browser.downloadProgress"
                    && event.params["state"] == "completed"
                {
                    denied.lock().take();
                }
            }
        });
    }

    async fn eval(&self, expression: &str) -> EngineResult<Value> {
        let s = self.session();
        let r = self
            .cdp
            .call(
                "Runtime.evaluate",
                json!({"expression": expression, "returnByValue": true, "awaitPromise": false}),
                Some(&s),
            )
            .await?;
        if let Some(e) = r.get("exceptionDetails") {
            return Err(EngineError::Failed(
                e["text"].as_str().unwrap_or("页面脚本出错").to_string(),
            ));
        }
        Ok(r["result"]["value"].clone())
    }

    async fn object_of(&self, backend: i64) -> EngineResult<String> {
        let s = self.session();
        let r = self
            .cdp
            .call(
                "DOM.resolveNode",
                json!({"backendNodeId": backend, "objectGroup": "aeroric"}),
                Some(&s),
            )
            .await
            .map_err(|_| EngineError::Refused("页面上这个元素已经不在了".into()))?;
        r["object"]["objectId"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| EngineError::Refused("页面上这个元素已经不在了".into()))
    }

    async fn call_on(&self, object: &str, function: &str, args: Value) -> EngineResult<Value> {
        let s = self.session();
        let r = self
            .cdp
            .call(
                "Runtime.callFunctionOn",
                json!({"objectId": object, "functionDeclaration": function, "arguments": args, "returnByValue": true}),
                Some(&s),
            )
            .await?;
        Ok(r["result"]["value"].clone())
    }

    async fn frame_ids(&self) -> EngineResult<Vec<String>> {
        let s = self.session();
        let tree = self
            .cdp
            .call("Page.getFrameTree", json!({}), Some(&s))
            .await?;
        let mut out = Vec::new();
        fn walk(node: &Value, out: &mut Vec<String>) {
            if let Some(id) = node["frame"]["id"].as_str() {
                out.push(id.to_string());
            }
            for child in node["childFrames"].as_array().into_iter().flatten() {
                walk(child, out);
            }
        }
        walk(&tree["frameTree"], &mut out);
        Ok(out)
    }

    async fn center_of(&self, backend: i64) -> EngineResult<(f64, f64)> {
        let s = self.session();
        let _ = self
            .cdp
            .call(
                "DOM.scrollIntoViewIfNeeded",
                json!({"backendNodeId": backend}),
                Some(&s),
            )
            .await;
        let quads = self
            .cdp
            .call(
                "DOM.getContentQuads",
                json!({"backendNodeId": backend}),
                Some(&s),
            )
            .await
            .map_err(|_| EngineError::Refused("元素不可见（没有占据屏幕区域）".into()))?;
        let Some(q) = quads["quads"]
            .as_array()
            .and_then(|l| l.first())
            .and_then(Value::as_array)
        else {
            return Err(EngineError::Refused(
                "元素不可见（没有占据屏幕区域）".into(),
            ));
        };
        let n: Vec<f64> = q.iter().filter_map(Value::as_f64).collect();
        if n.len() < 8 {
            return Err(EngineError::Refused("元素不可见".into()));
        }
        Ok((
            (n[0] + n[2] + n[4] + n[6]) / 4.0,
            (n[1] + n[3] + n[5] + n[7]) / 4.0,
        ))
    }

    /// 点击前核对这个位置上真的是目标（被遮挡就拒绝，spike T10a）。
    async fn hit_is_target(&self, backend: i64, x: f64, y: f64) -> EngineResult<bool> {
        let s = self.session();
        let hit = self
            .cdp
            .call(
                "DOM.getNodeForLocation",
                json!({"x": x.round() as i64, "y": y.round() as i64, "includeUserAgentShadowDOM": true}),
                Some(&s),
            )
            .await?;
        let Some(hit) = hit["backendNodeId"].as_i64() else {
            return Ok(false);
        };
        if hit == backend {
            return Ok(true);
        }
        let target = self.object_of(backend).await?;
        let other = self.object_of(hit).await?;
        let inside = self
            .call_on(
                &target,
                "function (n) { if (this === n || this.contains(n)) return true; let r = n.getRootNode && n.getRootNode(); while (r && r.host) { if (r.host === this || this.contains(r.host)) return true; r = r.host.getRootNode(); } return false; }",
                json!([{"objectId": other}]),
            )
            .await?;
        Ok(inside.as_bool() == Some(true))
    }

    async fn click_at(&self, x: f64, y: f64) -> EngineResult<()> {
        let s = self.session();
        for (kind, buttons) in [("mouseMoved", 0), ("mousePressed", 1), ("mouseReleased", 0)] {
            let mut p = json!({"type": kind, "x": x, "y": y});
            if kind != "mouseMoved" {
                p["button"] = json!("left");
                p["clickCount"] = json!(1);
                p["buttons"] = json!(buttons);
            }
            self.cdp
                .call("Input.dispatchMouseEvent", p, Some(&s))
                .await?;
        }
        Ok(())
    }

    async fn key(&self, key: &str) -> EngineResult<()> {
        let s = self.session();
        let (code, text, vk) = match key {
            "Enter" | "Return" => ("Enter", Some("\r"), 13),
            "Tab" => ("Tab", None, 9),
            "Escape" => ("Escape", None, 27),
            "Backspace" => ("Backspace", None, 8),
            "ArrowDown" => ("ArrowDown", None, 40),
            "ArrowUp" => ("ArrowUp", None, 38),
            " " | "Space" => ("Space", Some(" "), 32),
            other => (other, None, 0),
        };
        let mut down = json!({"type": if text.is_some() { "keyDown" } else { "rawKeyDown" }, "key": key, "code": code, "windowsVirtualKeyCode": vk});
        if let Some(t) = text {
            down["text"] = json!(t);
        }
        self.cdp
            .call("Input.dispatchKeyEvent", down, Some(&s))
            .await?;
        self.cdp
            .call(
                "Input.dispatchKeyEvent",
                json!({"type": "keyUp", "key": key, "code": code, "windowsVirtualKeyCode": vk}),
                Some(&s),
            )
            .await?;
        Ok(())
    }

    async fn ensure_cast(&self) -> EngineResult<()> {
        let session = self.session();
        {
            let mut casting = self.casting.lock();
            if let Some((s, at)) = casting.as_mut() {
                if *s == session {
                    *at = Instant::now();
                    return Ok(());
                }
            }
            *casting = Some((session.clone(), Instant::now()));
        }
        let mut events = self.cdp.events();
        let latest = Arc::clone(&self.latest);
        let cdp = Arc::clone(&self.cdp);
        let mine = session.clone();
        tokio::spawn(async move {
            let mut seq = 0u64;
            while let Ok(event) = events.recv().await {
                if event.method != "Page.screencastFrame"
                    || event.session.as_deref() != Some(mine.as_str())
                {
                    continue;
                }
                seq += 1;
                let p = &event.params;
                *latest.lock() = Some(Frame {
                    seq,
                    jpeg_base64: p["data"].as_str().unwrap_or_default().to_string(),
                    width: p["metadata"]["deviceWidth"].as_f64().unwrap_or(1280.0) as u32,
                    height: p["metadata"]["deviceHeight"].as_f64().unwrap_or(800.0) as u32,
                });
                let _ = cdp
                    .call(
                        "Page.screencastFrameAck",
                        json!({"sessionId": p["sessionId"]}),
                        Some(&mine),
                    )
                    .await;
            }
        });
        self.cdp
            .call(
                "Page.startScreencast",
                json!({"format": "jpeg", "quality": 60, "maxWidth": 1280, "maxHeight": 800}),
                Some(&session),
            )
            .await?;
        Ok(())
    }
}

fn ax_text(node: &Value, key: &str) -> String {
    node[key]["value"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| {
            node[key]["value"]
                .as_f64()
                .map(|n| n.to_string())
                .unwrap_or_default()
        })
}

fn ax_disabled(node: &Value) -> bool {
    node["properties"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|p| p["name"] == "disabled" && p["value"]["value"] == true)
}

impl Engine for CdpEngine {
    fn navigate<'a>(&'a self, url: &'a str) -> BoxFuture<'a, EngineResult<()>> {
        Box::pin(async move {
            let s = self.session();
            let r = self
                .cdp
                .call_within(
                    "Page.navigate",
                    json!({"url": url}),
                    Some(&s),
                    NAVIGATE_TIMEOUT,
                )
                .await?;
            if let Some(error) = r["errorText"].as_str().filter(|e| !e.is_empty()) {
                return Err(EngineError::Failed(format!("打不开这个网址：{error}")));
            }
            self.wait_load(NAVIGATE_TIMEOUT).await?;
            let _ = self.refresh_page_info().await;
            Ok(())
        })
    }

    fn snapshot(&self) -> BoxFuture<'_, EngineResult<RawSnapshot>> {
        Box::pin(async move {
            let s = self.session();
            let frames = self.frame_ids().await?;
            let mut nodes = Vec::new();
            let mut skipped = false;
            for (index, frame) in frames.iter().enumerate() {
                let params = if index == 0 {
                    json!({})
                } else {
                    json!({"frameId": frame})
                };
                let tree = match self
                    .cdp
                    .call("Accessibility.getFullAXTree", params, Some(&s))
                    .await
                {
                    Ok(tree) => tree,
                    Err(_) if index > 0 => {
                        skipped = true;
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                };
                for node in tree["nodes"].as_array().into_iter().flatten() {
                    if node["ignored"] == true {
                        continue;
                    }
                    let role = ax_text(node, "role");
                    if !INTERACTIVE.contains(&role.as_str()) {
                        continue;
                    }
                    let Some(backend) = node["backendDOMNodeId"].as_i64() else {
                        continue;
                    };
                    let value = Some(ax_text(node, "value")).filter(|v| !v.is_empty());
                    nodes.push(RawNode {
                        backend_node_id: backend,
                        role,
                        name: ax_text(node, "name"),
                        value,
                        disabled: ax_disabled(node),
                        frame: (index > 0).then_some(index as u32),
                        ..RawNode::default()
                    });
                    if nodes.len() >= MAX_NODES {
                        break;
                    }
                }
            }
            for node in nodes.iter_mut() {
                if !matches!(
                    node.role.as_str(),
                    "button" | "link" | "textbox" | "searchbox" | "menuitem"
                ) {
                    continue;
                }
                let Ok(object) = self.object_of(node.backend_node_id).await else {
                    continue;
                };
                if let Ok(info) = self.call_on(&object, FORM_PROBE, json!([])).await {
                    node.form_submit = info["submit"] == true;
                    node.form_has_password = info["pw"] == true;
                    node.in_form = info["inForm"] == true;
                    node.field_type = info["type"]
                        .as_str()
                        .filter(|t| !t.is_empty())
                        .map(str::to_string);
                }
            }
            let _ = self
                .cdp
                .call(
                    "Runtime.releaseObjectGroup",
                    json!({"objectGroup": "aeroric"}),
                    Some(&s),
                )
                .await;
            let page = self
                .eval(&format!(
                    "({{u: location.href, t: document.title, r: document.readyState, x: document.body ? document.body.innerText.slice(0, {MAX_TEXT_CHARS}) : ''}})"
                ))
                .await?;
            let url = page["u"].as_str().unwrap_or_default().to_string();
            let title = page["t"].as_str().unwrap_or_default().to_string();
            {
                let mut current = self.page.lock();
                current.url = url.clone();
                current.title = title.clone();
            }
            Ok(RawSnapshot {
                url,
                title,
                nodes,
                text: page["x"].as_str().unwrap_or_default().to_string(),
                loading: page["r"] != "complete",
                skipped_frames: skipped,
            })
        })
    }

    fn verify<'a>(&'a self, node: &'a BoundRef) -> BoxFuture<'a, EngineResult<bool>> {
        Box::pin(async move {
            let s = self.session();
            let Ok(tree) = self
                .cdp
                .call(
                    "Accessibility.getPartialAXTree",
                    json!({"backendNodeId": node.backend_node_id, "fetchRelatives": false}),
                    Some(&s),
                )
                .await
            else {
                return Ok(false);
            };
            let Some(first) = tree["nodes"].as_array().and_then(|l| l.first()) else {
                return Ok(false);
            };
            Ok(ax_text(first, "role") == node.role && ax_text(first, "name") == node.name)
        })
    }

    fn act<'a>(
        &'a self,
        node: Option<&'a BoundRef>,
        kind: ActKind,
        args: &'a ActArgs,
    ) -> BoxFuture<'a, EngineResult<()>> {
        Box::pin(async move {
            let s = self.session();
            match (kind, node) {
                (ActKind::Click | ActKind::Commit, Some(node))
                    if kind == ActKind::Commit
                        && matches!(node.role.as_str(), "textbox" | "searchbox") =>
                {
                    // 在表单输入框上 commit：按回车提交。
                    self.cdp
                        .call(
                            "DOM.focus",
                            json!({"backendNodeId": node.backend_node_id}),
                            Some(&s),
                        )
                        .await?;
                    self.key("Enter").await
                }
                (ActKind::Click | ActKind::Commit, Some(node)) => {
                    let (x, y) = self.center_of(node.backend_node_id).await?;
                    if node.frame.is_none()
                        && !self.hit_is_target(node.backend_node_id, x, y).await?
                    {
                        return Err(EngineError::Refused(
                            "这个位置被别的元素挡住了，点不到目标".into(),
                        ));
                    }
                    self.click_at(x, y).await
                }
                (ActKind::Type, Some(node)) => {
                    let text = args.text.clone().unwrap_or_default();
                    self.cdp
                        .call(
                            "DOM.focus",
                            json!({"backendNodeId": node.backend_node_id}),
                            Some(&s),
                        )
                        .await
                        .map_err(|_| EngineError::Refused("这个元素不能输入".into()))?;
                    let object = self.object_of(node.backend_node_id).await?;
                    self.call_on(
                        &object,
                        "function () { if ('value' in this) { this.value = ''; this.dispatchEvent(new Event('input', {bubbles: true})); } else if (this.isContentEditable) { document.execCommand('selectAll'); } }",
                        json!([]),
                    )
                    .await?;
                    self.cdp
                        .call("Input.insertText", json!({"text": text}), Some(&s))
                        .await?;
                    Ok(())
                }
                (ActKind::Select, Some(node)) => {
                    let object = self.object_of(node.backend_node_id).await?;
                    let ok = self
                        .call_on(
                            &object,
                            "function (v) { if (!this.options) return false; const o = [...this.options].find(o => o.value === v || o.label === v || o.text.trim() === v); if (!o) return false; this.value = o.value; this.dispatchEvent(new Event('input', {bubbles: true})); this.dispatchEvent(new Event('change', {bubbles: true})); return true; }",
                            json!([{"value": args.value.clone().unwrap_or_default()}]),
                        )
                        .await?;
                    if ok != Value::Bool(true) {
                        return Err(EngineError::Refused("没有这个选项".into()));
                    }
                    Ok(())
                }
                (ActKind::Scroll, Some(node)) => {
                    self.cdp
                        .call(
                            "DOM.scrollIntoViewIfNeeded",
                            json!({"backendNodeId": node.backend_node_id}),
                            Some(&s),
                        )
                        .await?;
                    Ok(())
                }
                (ActKind::Scroll, None) => {
                    self.cdp
                        .call(
                            "Input.dispatchMouseEvent",
                            json!({"type": "mouseWheel", "x": 640, "y": 400, "deltaX": 0, "deltaY": args.dy.unwrap_or(600.0)}),
                            Some(&s),
                        )
                        .await?;
                    Ok(())
                }
                (ActKind::Press, node) => {
                    if let Some(node) = node {
                        self.cdp
                            .call(
                                "DOM.focus",
                                json!({"backendNodeId": node.backend_node_id}),
                                Some(&s),
                            )
                            .await?;
                    }
                    self.key(args.key.as_deref().unwrap_or("Enter")).await
                }
                (_, None) => Err(EngineError::Refused("这个动作要指定元素（ref）".into())),
            }
        })
    }

    fn mark(&self) -> BoxFuture<'_, EngineResult<PageMark>> {
        Box::pin(async move {
            let v = self.eval(MARK).await?;
            Ok(PageMark {
                url: v["u"].as_str().unwrap_or_default().to_string(),
                mutations: v["m"].as_i64().unwrap_or(0),
                focused_len: v["f"].as_i64().unwrap_or(-1),
                scroll_y: v["s"].as_i64().unwrap_or(0),
            })
        })
    }

    fn settle<'a>(&'a self, before: &'a PageMark) -> BoxFuture<'a, EngineResult<bool>> {
        Box::pin(async move {
            let deadline = Instant::now() + SETTLE_LIMIT;
            let mut last: Option<PageMark> = None;
            let mut changed = false;
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                // 导航途中页面脚本会失败：当成“变了”，接着等。
                let now = match self.mark().await {
                    Ok(m) => m,
                    Err(_) => {
                        changed = true;
                        if Instant::now() > deadline {
                            return Ok(changed);
                        }
                        continue;
                    }
                };
                changed |= now != *before;
                if last.as_ref() == Some(&now) || Instant::now() > deadline {
                    return Ok(changed);
                }
                last = Some(now);
            }
        })
    }

    fn screenshot(&self) -> BoxFuture<'_, EngineResult<Vec<u8>>> {
        Box::pin(async move {
            let s = self.session();
            let r = self
                .cdp
                .call(
                    "Page.captureScreenshot",
                    json!({"format": "jpeg", "quality": 60}),
                    Some(&s),
                )
                .await?;
            base64::engine::general_purpose::STANDARD
                .decode(r["data"].as_str().unwrap_or_default())
                .map_err(|e| EngineError::Failed(e.to_string()))
        })
    }

    fn adopt_new_tab(&self) -> BoxFuture<'_, EngineResult<Option<String>>> {
        Box::pin(async move {
            let current = self.page.lock().target.clone();
            let targets = self.cdp.call("Target.getTargets", json!({}), None).await?;
            let known = self.known_targets.lock().clone();
            let fresh = targets["targetInfos"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|t| {
                    t["type"] == "page"
                        && t["openerId"].as_str() == Some(current.as_str())
                        && !known
                            .iter()
                            .any(|k| Some(k.as_str()) == t["targetId"].as_str())
                });
            let Some(fresh) = fresh else { return Ok(None) };
            let id = fresh["targetId"].as_str().unwrap_or_default().to_string();
            let url = fresh["url"].as_str().unwrap_or_default().to_string();
            self.switch_to(&id).await?;
            Ok(Some(url))
        })
    }

    fn wait_text<'a>(
        &'a self,
        text: &'a str,
        limit: Duration,
    ) -> BoxFuture<'a, EngineResult<bool>> {
        Box::pin(async move {
            let deadline = Instant::now() + limit;
            let probe = format!(
                "document.body ? document.body.innerText.includes({}) : false",
                serde_json::to_string(text).unwrap_or_default()
            );
            loop {
                if self.eval(&probe).await.ok() == Some(Value::Bool(true)) {
                    return Ok(true);
                }
                if Instant::now() > deadline {
                    return Ok(false);
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        })
    }

    fn wait_load(&self, limit: Duration) -> BoxFuture<'_, EngineResult<bool>> {
        Box::pin(async move {
            let deadline = Instant::now() + limit;
            loop {
                if self.eval("document.readyState").await.ok() == Some(json!("complete")) {
                    return Ok(true);
                }
                if Instant::now() > deadline {
                    return Ok(false);
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        })
    }

    fn frame(&self) -> BoxFuture<'_, EngineResult<Option<Frame>>> {
        Box::pin(async move {
            self.ensure_cast().await?;
            Ok(self.latest.lock().clone())
        })
    }

    fn input<'a>(&'a self, event: &'a InputEvent) -> BoxFuture<'a, EngineResult<()>> {
        Box::pin(async move {
            let s = self.session();
            let (method, params) = match event {
                InputEvent::Mouse {
                    phase,
                    x,
                    y,
                    click_count,
                } => {
                    let mut p = json!({"type": phase, "x": x, "y": y});
                    if phase != "mouseMoved" {
                        p["button"] = json!("left");
                        p["clickCount"] = json!((*click_count).max(1));
                    }
                    ("Input.dispatchMouseEvent", p)
                }
                InputEvent::Wheel { x, y, dx, dy } => (
                    "Input.dispatchMouseEvent",
                    json!({"type": "mouseWheel", "x": x, "y": y, "deltaX": dx, "deltaY": dy}),
                ),
                InputEvent::Key {
                    phase,
                    key,
                    code,
                    text,
                    key_code,
                } => {
                    let kind = match (phase.as_str(), text) {
                        ("keyUp", _) => "keyUp",
                        (_, Some(_)) => "keyDown",
                        _ => "rawKeyDown",
                    };
                    let mut p =
                        json!({"type": kind, "key": key, "windowsVirtualKeyCode": key_code});
                    if let Some(code) = code {
                        p["code"] = json!(code);
                    }
                    if let (Some(text), "keyDown") = (text, kind) {
                        p["text"] = json!(text);
                    }
                    ("Input.dispatchKeyEvent", p)
                }
                InputEvent::InsertText { text } => ("Input.insertText", json!({"text": text})),
            };
            self.cdp.call(method, params, Some(&s)).await?;
            Ok(())
        })
    }

    fn allow_downloads<'a>(&'a self, allow: bool) -> BoxFuture<'a, EngineResult<()>> {
        Box::pin(self.allow_downloads_now(allow))
    }

    fn take_denied_download(&self) -> Option<String> {
        self.denied_download.lock().take()
    }

    fn page_info(&self) -> (String, String) {
        let page = self.page.lock();
        (page.url.clone(), page.title.clone())
    }

    fn refresh_page_info(&self) -> BoxFuture<'_, EngineResult<(String, String)>> {
        Box::pin(async move {
            let s = self.session();
            let r = self
                .cdp
                .call_within(
                    "Runtime.evaluate",
                    json!({"expression": "({u: location.href, t: document.title})", "returnByValue": true}),
                    Some(&s),
                    PAGE_INFO_TIMEOUT,
                )
                .await?;
            let v = &r["result"]["value"];
            let url = v["u"].as_str().unwrap_or_default().to_string();
            let title = v["t"].as_str().unwrap_or_default().to_string();
            if !url.is_empty() {
                let mut current = self.page.lock();
                current.url = url.clone();
                current.title = title.clone();
            }
            Ok((url, title))
        })
    }

    fn alive(&self) -> bool {
        !self.cdp.is_closed() && self.chromium.lock().alive()
    }
}
