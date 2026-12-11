//! 浏览器操作 v1 的方法（笔记 `2026-12-04-browser-use-v1`）：context server 的
//! `context.browser*`（token 定位任务）和 App 面板的 `browser.*`。业务都在
//! [`crate::browser::Browsers`]；这里只做参数和回复。

use std::future::Future;
use std::sync::Arc;

use aeroric_core::browser::BrowserStore;
use aeroric_core::sessions::live::Decision;
use aeroric_protocol::browser::{self as wire, ActKind, GrantKind, GrantScope, InputEvent};
use aeroric_protocol::envelope::{Frame, Request};
use aeroric_protocol::error::ErrorCode;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{failure, ok, params, Live};
use crate::browser::engine::{ActArgs, CdpFactory, EngineFactory};
use crate::browser::service::Approvals;
use crate::browser::Browsers;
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

pub(super) fn install(set: &mut ServiceSet, live: &Arc<Live>) {
    install_with(set, live, Arc::new(CdpFactory));
}

/// 测试用：换掉引擎。
pub(super) fn install_with(
    set: &mut ServiceSet,
    live: &Arc<Live>,
    factory: Arc<dyn EngineFactory>,
) {
    let root = live.context.paths.data_dir().join("browser");
    let store = match BrowserStore::open(&root) {
        Ok(store) => Arc::new(store),
        Err(error) => {
            eprintln!("[aeroric-host] 浏览器操作不可用：{error}");
            return;
        }
    };
    if let Ok(pruned) = store.prune_frames(now_ms()) {
        if pruned > 0 {
            eprintln!("[aeroric-host] 清掉了 {pruned} 张过期的浏览器关键帧");
        }
    }
    // 2026-12-11: 完全权限 approves cards here instead of raising them.
    let full = crate::browser::service::FullAccessApprovals::new(
        Arc::clone(&live.executor) as Arc<dyn Approvals>,
        super::full_access::switch(&live.context),
    );
    let approvals: Arc<dyn Approvals> = Arc::clone(&full) as Arc<dyn Approvals>;
    let browsers = Browsers::new(Arc::clone(&store), factory, approvals, Vec::new());
    {
        let responder: Arc<dyn aeroric_core::sessions::live::host_approvals::HostResponder> =
            Arc::clone(&browsers) as _;
        full.bind(Arc::downgrade(&responder));
    }
    live.executor
        .host_approvals()
        .register(wire::PERMISSION_PREFIX, Arc::clone(&browsers) as _);
    {
        let store = Arc::clone(&store);
        live.executor
            .set_browser_policy(Arc::new(move |project: &str| {
                store.settings(project).map(|s| s.enabled).unwrap_or(false)
            }));
    }

    // ── context server ──
    macro_rules! context {
        ($method:expr, |$b:ident, $task:ident, $project:ident, $p:ident: $ty:ty| $body:expr) => {{
            let live = Arc::clone(live);
            let browsers = Arc::clone(&browsers);
            set.register(
                $method,
                handler(move |request: Request| {
                    let live = Arc::clone(&live);
                    let $b = Arc::clone(&browsers);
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
                                let text = "这个会话是只读的，不能操作浏览器";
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
        |b, _task, project, p: Token| { json!({"available": b.enabled(&project)}) }
    );
    context!(
        wire::CONTEXT_OPEN_METHOD,
        |b, task, project, p: OpenParams| { b.open(&task, &project, &p.url).await }
    );
    context!(
        wire::CONTEXT_OBSERVE_METHOD,
        |b, task, project, p: ObserveParams| { b.observe(&task, &project, p.screenshot).await }
    );
    context!(
        wire::CONTEXT_ACT_METHOD,
        |b, task, project, p: ActParams| {
            match parse_act(&p.action) {
                Some(kind) => {
                    b.act(
                        &task,
                        &project,
                        p.snapshot_id.as_deref(),
                        p.reference.as_deref(),
                        kind,
                        ActArgs {
                            text: p.text.clone(),
                            value: p.value.clone(),
                            key: p.key.clone(),
                            dy: p.dy,
                        },
                    )
                    .await
                }
                None => {
                    json!({"text": format!("不认识的动作：{}（可用 click、type、select、scroll、press、commit）", p.action), "refused": true})
                }
            }
        }
    );
    context!(
        wire::CONTEXT_AWAIT_METHOD,
        |b, _task, _project, p: AwaitParams| {
            b.wait_op(&p.operation_id, wire::AWAIT_SLICE_MS).await
        }
    );
    context!(
        wire::CONTEXT_WAIT_METHOD,
        |b, task, project, p: WaitParams| {
            let value = p.operation_id.as_deref().or(p.value.as_deref());
            b.wait(
                &task,
                &project,
                &p.what,
                value,
                p.timeout_ms.unwrap_or(10_000),
            )
            .await
        }
    );
    context!(
        wire::CONTEXT_REQUEST_USER_METHOD,
        |b, task, project, p: RequestUserParams| { b.request_user(&task, &project, &p.reason) }
    );
    context!(
        wire::CONTEXT_FINISH_METHOD,
        |b, task, _project, p: Token| { b.finish(&task).await }
    );

    // ── App ──
    macro_rules! app {
        ($method:expr, |$b:ident, $request:ident, $p:ident: $ty:ty| $body:expr) => {{
            let browsers = Arc::clone(&browsers);
            set.register(
                $method,
                handler(move |$request: Request| {
                    let $b = Arc::clone(&browsers);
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

    app!(wire::WORKSPACE_METHOD, |b, request, p: TaskOnly| {
        serde_json::to_value(b.view(&p.task_id)).map_err(|e| e.to_string())
    });
    app!(wire::FRAMES_METHOD, |b, request, p: FramesParams| {
        b.frame(&p.task_id, p.after_seq)
            .await
            .and_then(|f| serde_json::to_value(f).map_err(|e| e.to_string()))
    });
    app!(wire::TAKE_OVER_METHOD, |b, request, p: TaskOnly| {
        b.take_over(&p.task_id).map(|g| json!({"generation": g}))
    });
    app!(wire::HAND_BACK_METHOD, |b, request, p: TaskOnly| {
        b.hand_back(&p.task_id).map(|g| json!({"generation": g}))
    });
    app!(wire::INPUT_METHOD, |b, request, p: InputParams| {
        b.input(&p.task_id, p.generation, &p.event)
            .await
            .map(|()| json!({}))
    });
    app!(wire::STOP_METHOD, |b, request, p: TaskOnly| {
        b.stop(&p.task_id).await.map(|()| json!({}))
    });
    app!(wire::SETTINGS_METHOD, |b, request, p: ProjectOnly| {
        b.store()
            .settings(&p.project_id)
            .map_err(|e| e.to_string())
            .and_then(|s| serde_json::to_value(s).map_err(|e| e.to_string()))
    });
    app!(
        wire::SETTINGS_SET_METHOD,
        |b, request, p: SettingsSetParams| {
            b.store()
                .set_settings(&p.project_id, p.enabled, p.blocked_hosts.clone())
                .map_err(|e| e.to_string())
                .and_then(|s| serde_json::to_value(s).map_err(|e| e.to_string()))
        }
    );
    app!(wire::REVOKE_GRANT_METHOD, |b, request, p: RevokeParams| {
        b.store()
            .revoke_grant(&p.project_id, &p.host, p.kind)
            .map(|removed| json!({"removed": removed}))
            .map_err(|e| e.to_string())
    });
    app!(wire::RECEIPTS_METHOD, |b, request, p: TaskOnly| {
        b.store()
            .receipts(&p.task_id, 200)
            .map(|r| json!({"receipts": r}))
            .map_err(|e| e.to_string())
    });
    app!(
        wire::RECEIPT_FRAME_METHOD,
        |b, request, p: ReceiptFrameParams| {
            b.receipt_frame(&p.task_id, &p.receipt_id, p.which == "after")
                .map(|jpeg| json!({"jpegBase64": jpeg}))
                .ok_or_else(|| "这张关键帧不存在或已经过期".to_string())
        }
    );
    app!(wire::DELETE_FRAMES_METHOD, |b, request, p: TaskOnly| {
        b.store()
            .delete_frames(&p.task_id)
            .map(|n| json!({"deleted": n}))
            .map_err(|e| e.to_string())
    });
    {
        let live = Arc::clone(live);
        let browsers = Arc::clone(&browsers);
        set.register(
            wire::DECIDE_METHOD,
            handler(move |request: Request| {
                let live = Arc::clone(&live);
                let b = Arc::clone(&browsers);
                async move {
                    let p: DecideParams = match params(&request) {
                        Ok(p) => p,
                        Err(frame) => return *frame,
                    };
                    let decision = match p.decision {
                        GrantScope::Once => Decision::AllowOnce,
                        GrantScope::Task => Decision::AllowForSession,
                        GrantScope::Always => {
                            b.mark_always(&p.request_id);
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
                            "不是浏览器的审批卡",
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

fn parse_act(action: &str) -> Option<ActKind> {
    serde_json::from_value(json!(action)).ok()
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
    url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ObserveParams {
    token: String,
    #[serde(default)]
    screenshot: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActParams {
    token: String,
    action: String,
    #[serde(default)]
    snapshot_id: Option<String>,
    #[serde(default, rename = "ref")]
    reference: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    dy: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AwaitParams {
    token: String,
    operation_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WaitParams {
    token: String,
    #[serde(rename = "for")]
    what: String,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    operation_id: Option<String>,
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
struct FramesParams {
    task_id: String,
    #[serde(default)]
    after_seq: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InputParams {
    task_id: String,
    generation: u64,
    event: InputEvent,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsSetParams {
    project_id: String,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    blocked_hosts: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RevokeParams {
    project_id: String,
    host: String,
    kind: GrantKind,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReceiptFrameParams {
    task_id: String,
    receipt_id: String,
    #[serde(default)]
    which: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DecideParams {
    task_id: String,
    request_id: String,
    decision: GrantScope,
}
