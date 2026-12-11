//! 桌面操作 v1 的方法（笔记 `2026-12-05-desktop-use-v1`）：context server 的
//! `context.computer*`（token 定位任务）和 App 面板的 `computer.*`。业务都在
//! [`crate::computer::Computers`]；这里只做参数和回复。

use std::future::Future;
use std::path::Path;
use std::sync::Arc;

use aeroric_core::computer::ComputerStore;
use aeroric_core::sessions::live::Decision;
use aeroric_protocol::computer::{self as wire, GrantScope};
use aeroric_protocol::envelope::{Frame, Request};
use aeroric_protocol::error::ErrorCode;
use futures_util::future::BoxFuture;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{failure, ok, params, Live};
use crate::browser::service::Approvals;
use crate::computer::engine::{DesktopEngine, DesktopPort, HelperPort};
use crate::computer::helper::{helper_app, Env};
use crate::computer::{ActParams, Computers};
use crate::dispatcher::{Handler, ServiceSet};

fn handler<F, Fut>(f: F) -> Handler
where
    F: Fn(Request) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Frame> + Send + 'static,
{
    let f = Arc::new(f);
    Arc::new(move |request: Request, _call| {
        let f = Arc::clone(&f);
        Box::pin(async move { f(request).await })
    })
}

/// 包里没有 helper（开发构建、没编出 cua-driver）：面板说明原因，工具一律拒绝。
struct MissingHelper;

impl DesktopPort for MissingHelper {
    fn installed(&self) -> bool {
        false
    }
    fn env(&self) -> BoxFuture<'_, Result<Env, String>> {
        Box::pin(async { Err("这个 Aeroric 包里没有 Aeroric Computer Use".to_string()) })
    }
    fn start<'a>(
        &'a self,
        _task: &'a str,
        _manifest: &'a Path,
        _foreground: bool,
    ) -> BoxFuture<'a, Result<Arc<dyn DesktopEngine>, String>> {
        Box::pin(async { Err("这个 Aeroric 包里没有 Aeroric Computer Use".to_string()) })
    }
    fn stop<'a>(&'a self, _task: &'a str, _foreground: bool) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
    fn status<'a>(&'a self, _label: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

pub(super) fn install(set: &mut ServiceSet, live: &Arc<Live>) {
    let root = live.context.paths.data_dir().join("computer");
    let port: Arc<dyn DesktopPort> = match helper_app() {
        // Agent 光标浮层默认留着（owner 2026-12-05），“电脑”面板里可以关；
        // AERORIC_COMPUTER_NO_OVERLAY=1 强制关掉。
        Some(app) => Arc::new(HelperPort::new(
            &root,
            app,
            std::env::var("AERORIC_COMPUTER_NO_OVERLAY").as_deref() == Ok("1"),
        )),
        None => Arc::new(MissingHelper),
    };
    install_with(set, live, port);
}

/// 测试用：换掉端口。
pub(super) fn install_with(set: &mut ServiceSet, live: &Arc<Live>, port: Arc<dyn DesktopPort>) {
    let root = live.context.paths.data_dir().join("computer");
    let store = match ComputerStore::open(&root) {
        Ok(store) => Arc::new(store),
        Err(error) => {
            eprintln!("[aeroric-host] 桌面操作不可用：{error}");
            return;
        }
    };
    if let Ok(pruned) = store.prune_frames(now_ms()) {
        if pruned > 0 {
            eprintln!("[aeroric-host] 清掉了 {pruned} 张过期的桌面关键帧");
        }
    }
    // 2026-12-11: 完全权限 approves cards here instead of raising them.
    let full = crate::browser::service::FullAccessApprovals::new(
        Arc::clone(&live.executor) as Arc<dyn Approvals>,
        super::full_access::switch(&live.context),
    );
    let approvals: Arc<dyn Approvals> = Arc::clone(&full) as Arc<dyn Approvals>;
    let computers = Computers::new(Arc::clone(&store), port, approvals);
    {
        let responder: Arc<dyn aeroric_core::sessions::live::host_approvals::HostResponder> =
            Arc::clone(&computers) as _;
        full.bind(Arc::downgrade(&responder));
    }
    live.executor
        .host_approvals()
        .register(wire::PERMISSION_PREFIX, Arc::clone(&computers) as _);
    {
        let store = Arc::clone(&store);
        live.executor
            .set_computer_policy(Arc::new(move |project: &str| {
                store.settings(project).map(|s| s.enabled).unwrap_or(false)
            }));
    }

    // ── context server ──
    macro_rules! context {
        ($method:expr, |$c:ident, $task:ident, $project:ident, $p:ident: $ty:ty| $body:expr) => {{
            let live = Arc::clone(live);
            let computers = Arc::clone(&computers);
            set.register(
                $method,
                handler(move |request: Request| {
                    let live = Arc::clone(&live);
                    let $c = Arc::clone(&computers);
                    async move {
                        let $p: $ty = match params(&request) {
                            Ok(p) => p,
                            Err(frame) => return *frame,
                        };
                        let Some(($task, $project)) =
                            live.executor.context_tokens().resolve(&$p.token)
                        else {
                            return failure(
                                request.id.clone(),
                                ErrorCode::Unauthenticated,
                                "上下文令牌无效或会话已结束",
                            );
                        };
                        // A session that may only look is offered none of these
                        // tools, and opens nothing if it calls one anyway.
                        if super::looks_only(&live, &$task) {
                            if $method == wire::CONTEXT_AVAILABLE_METHOD {
                                return ok(&request, json!({"available": false}));
                            }
                            if $method == wire::CONTEXT_OPEN_METHOD {
                                let text = "这个会话是只读的，不能操作电脑";
                                return ok(&request, json!({"text": text, "refused": true}));
                            }
                        }
                        let value: Value = $body;
                        ok(&request, value)
                    }
                }),
            );
        }};
    }

    context!(
        wire::CONTEXT_AVAILABLE_METHOD,
        |c, _task, project, p: Token| { json!({"available": c.enabled(&project)}) }
    );
    context!(
        wire::CONTEXT_OPEN_METHOD,
        |c, task, project, p: OpenParams| { c.open(&task, &project, &p.bundle_id).await }
    );
    context!(
        wire::CONTEXT_OBSERVE_METHOD,
        |c, task, project, p: ObserveParams| {
            c.observe(
                &task,
                &project,
                p.window_id,
                p.query.as_deref(),
                p.screenshot,
            )
            .await
        }
    );
    context!(
        wire::CONTEXT_ACT_METHOD,
        |c, task, project, p: ContextActParams| { c.act(&task, &project, p.act.clone()).await }
    );
    context!(
        wire::CONTEXT_AWAIT_METHOD,
        |c, _task, _project, p: AwaitParams| {
            c.wait_op(&p.operation_id, wire::AWAIT_SLICE_MS).await
        }
    );
    context!(
        wire::CONTEXT_WAIT_METHOD,
        |c, task, _project, p: WaitParams| {
            let value = p.operation_id.as_deref().or(p.value.as_deref());
            c.wait(&task, &p.what, value, p.timeout_ms.unwrap_or(10_000))
                .await
        }
    );
    context!(
        wire::CONTEXT_REQUEST_USER_METHOD,
        |c, task, project, p: RequestUserParams| { c.request_user(&task, &project, &p.reason) }
    );
    context!(
        wire::CONTEXT_FINISH_METHOD,
        |c, task, _project, p: Token| { c.finish(&task).await }
    );

    // ── App ──
    macro_rules! app {
        ($method:expr, |$c:ident, $request:ident, $p:ident: $ty:ty| $body:expr) => {{
            let computers = Arc::clone(&computers);
            set.register(
                $method,
                handler(move |$request: Request| {
                    let $c = Arc::clone(&computers);
                    async move {
                        let $p: $ty = match params(&$request) {
                            Ok(p) => p,
                            Err(frame) => return *frame,
                        };
                        let result: Result<Value, String> = $body;
                        match result {
                            Ok(value) => ok(&$request, value),
                            Err(message) => {
                                failure($request.id.clone(), ErrorCode::InvalidArgument, &message)
                            }
                        }
                    }
                }),
            );
        }};
    }

    app!(wire::WORKSPACE_METHOD, |c, request, p: TaskOnly| {
        serde_json::to_value(c.view(&p.task_id)).map_err(|e| e.to_string())
    });
    app!(wire::FRAME_METHOD, |c, request, p: TaskOnly| {
        c.frame(&p.task_id)
            .await
            .and_then(|f| serde_json::to_value(f).map_err(|e| e.to_string()))
    });
    app!(wire::STOP_METHOD, |c, request, p: TaskOnly| {
        c.stop(&p.task_id).await.map(|()| json!({}))
    });
    app!(wire::SETTINGS_METHOD, |c, request, p: ProjectOnly| {
        c.settings(&p.project_id)
            .and_then(|s| serde_json::to_value(s).map_err(|e| e.to_string()))
    });
    app!(
        wire::SETTINGS_SET_METHOD,
        |c, request, p: SettingsSetParams| {
            match p.enabled {
                Some(enabled) => c.set_enabled(&p.project_id, enabled),
                None => c.settings(&p.project_id),
            }
            .and_then(|s| serde_json::to_value(s).map_err(|e| e.to_string()))
        }
    );
    app!(wire::REVOKE_GRANT_METHOD, |c, request, p: RevokeParams| {
        c.revoke(&p.project_id, &p.bundle_id)
            .and_then(|s| serde_json::to_value(s).map_err(|e| e.to_string()))
    });
    app!(wire::RECEIPTS_METHOD, |c, request, p: TaskOnly| {
        Ok(json!({"receipts": c.view(&p.task_id).receipts}))
    });
    app!(
        wire::RECEIPT_FRAME_METHOD,
        |c, request, p: ReceiptFrameParams| {
            c.receipt_frame(&p.task_id, &p.receipt_id, p.after)
                .map(|jpeg| json!({"jpegBase64": jpeg}))
                .ok_or_else(|| "这张关键帧不存在或已经过期".to_string())
        }
    );
    app!(wire::DELETE_FRAMES_METHOD, |c, request, p: TaskOnly| {
        c.delete_frames(&p.task_id).map(|n| json!({"deleted": n}))
    });
    app!(wire::OVERLAY_SET_METHOD, |c, request, p: OverlayParams| {
        c.set_overlay(p.enabled)
            .map(|()| json!({"overlay": p.enabled}))
    });
    // 不带参数：params 可能是 null，按 Value 收。
    app!(wire::PERMISSIONS_METHOD, |c, request, _p: Value| {
        serde_json::to_value(c.permissions().await).map_err(|e| e.to_string())
    });
    {
        let live = Arc::clone(live);
        let computers = Arc::clone(&computers);
        set.register(
            wire::DECIDE_METHOD,
            handler(move |request: Request| {
                let live = Arc::clone(&live);
                let c = Arc::clone(&computers);
                async move {
                    let p: DecideParams = match params(&request) {
                        Ok(p) => p,
                        Err(frame) => return *frame,
                    };
                    let decision = match p.decision {
                        GrantScope::Once => Decision::AllowOnce,
                        GrantScope::Task => Decision::AllowForSession,
                        GrantScope::Always => {
                            c.mark_always(&p.request_id);
                            Decision::AllowForSession
                        }
                        GrantScope::Deny => Decision::Deny { reason: None },
                    };
                    match live
                        .executor
                        .respond_host(&p.task_id, &p.request_id, &decision, "mac")
                    {
                        Some(Ok(())) => ok(&request, json!({})),
                        Some(Err(message)) => {
                            failure(request.id.clone(), ErrorCode::RevisionConflict, &message)
                        }
                        None => failure(
                            request.id.clone(),
                            ErrorCode::NotFound,
                            "不是桌面操作的审批卡",
                        ),
                    }
                }
            }),
        );
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Token {
    token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenParams {
    token: String,
    bundle_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ObserveParams {
    token: String,
    #[serde(default)]
    window_id: Option<u64>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    screenshot: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ContextActParams {
    token: String,
    #[serde(flatten)]
    act: ActParams,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AwaitParams {
    #[allow(dead_code)]
    token: String,
    operation_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WaitParams {
    #[allow(dead_code)]
    token: String,
    #[serde(rename = "for")]
    what: String,
    #[serde(default)]
    operation_id: Option<String>,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RequestUserParams {
    token: String,
    reason: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskOnly {
    task_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectOnly {
    project_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsSetParams {
    project_id: String,
    #[serde(default)]
    enabled: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OverlayParams {
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RevokeParams {
    project_id: String,
    bundle_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReceiptFrameParams {
    task_id: String,
    receipt_id: String,
    #[serde(default)]
    after: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DecideParams {
    task_id: String,
    request_id: String,
    decision: GrantScope,
}
