//! 远程 RPC 方法调度 —— 刻意窄面（P8-03 刀三b 自宿主上收）。
//!
//! 只暴露移动端所需的白名单方法,绝不透传桌面全部 tauri command。
//! 新增方法 = 新增一个 match 分支 + 对应实现,便于审计。
//! 宿主能力（存储/PTY/git/files/agent 配置）经 [`RemoteHostHandle`] 注入;
//! 事件补发、审批叠加、hello 身份与版本协商是 core 自有面。

use serde_json::{json, Value};

use crate::remote::event_log;
use crate::remote::identity::{host_name, lan_addresses, lan_endpoints};
use crate::remote::services::RemoteHostHandle;
use crate::remote::state::RemoteState;

/// Capabilities are the remotely safe contract surface. Desktop-only UI
/// panels must not be inferred from this list unless they have a matching RPC.
pub const RPC_CAPABILITIES: &[&str] = &[
    "typed-envelope",
    "structured-error",
    "events-replay",
    "projects.grouping",
    "projects.pinning",
    "tasks.lifecycle",
    "tasks.models",
    "tasks.approvals",
    "session.structured",
    "session.dsh",
    "terminal.stream",
    "files.read",
    "files.write",
    "git.read",
    "agent-config.status",
    "agent-config.write",
    "stats.summary",
    // AP6:通知推送登记与 relay 诊断。刻意**不**给出"通知即授权"的能力名:
    // 审批仍然只能走 `tasks.approvals`(E2EE 连接内),推送只是提醒。
    "push.registration",
    "remote.relay-diagnostics",
    // D4: commands with a `commandId` run once; `hostEpoch` in `hello`.
    "commands.idempotent",
    // D4 (2026-11-23): `task.interrupt` stops a task's current turn, and
    // `task.input` reaches a structured session the way the app's does.
    "tasks.interrupt",
    // M3 (2026-12-04): `delivery.get` follows a message `task.input` sent:
    // queued, delivered, into which turn.
    "delivery.follow",
    // M4 (2026-12-04): `attention.list` (有事要你决定); a delegation's
    // criteria settled (`checkpoint.setObligation`); a review sent on or
    // run again (`review.send`, `review.retry`); deliverables listed and
    // read up to [`REMOTE_ARTIFACT_MAX`] (`artifacts.list`, `artifacts.read`).
    "attention.decide",
    "artifacts.read",
];

/// M4: the host methods a phone reaches as they are (checked here; the
/// host checks its own arguments).
pub const HOST_METHODS: &[&str] = &[
    "attention.list",
    "checkpoint.setObligation",
    "review.send",
    "review.retry",
    "artifacts.list",
];

/// M4: a deliverable larger than this is not sent to a phone: "到 Mac 上看".
pub const REMOTE_ARTIFACT_MAX: u64 = 4 * 1024 * 1024;

/// The refusal's prefix for one too large (the phone matches it).
pub const ARTIFACT_TOO_LARGE: &str = "ARTIFACT_TOO_LARGE";

/// Every capability this host's code has, whatever this Mac turned on.
pub fn rpc_capabilities_value() -> Value {
    json!(RPC_CAPABILITIES)
}

/// What a paired device is told: `files.write` only when this Mac turned
/// remote file writes on (2026-11-23, off by default).
pub fn rpc_capabilities(state: &RemoteState) -> Value {
    let writes = state.config.lock().allow_file_writes;
    json!(RPC_CAPABILITIES
        .iter()
        .filter(|name| writes || **name != "files.write")
        .collect::<Vec<_>>())
}

pub fn str_param(params: &Value, key: &str) -> Result<String, String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Missing param: {key}"))
}

/// `hello`:除了版本信息,还回传**实时**主机身份与候选地址。
///
/// 手机端用 `hostId` 认出是配对的那台 Mac,并用 `endpoints` 替换存下的地址
/// (1124e,`CompanionConnector.hostAnnounced`)。服务未运行时端口取配置值。
pub(crate) async fn live_identity(state: &RemoteState) -> Value {
    let running_port = state.running.lock().await.as_ref().map(|h| h.port);
    let addresses = lan_addresses();
    let (port, preferred_lan_ip, relay_url, public_endpoints) = {
        let cfg = state.config.lock();
        (
            running_port.unwrap_or(cfg.port),
            cfg.preferred_lan_ip.clone(),
            cfg.relay_url
                .as_deref()
                .filter(|u| !u.trim().is_empty())
                .map(str::to_string),
            cfg.public_endpoints.clone(),
        )
    };
    // 1124e: the same list as the pairing link; the phone replaces its
    // stored addresses with these each time it connects.
    let mut endpoints = lan_endpoints(port, preferred_lan_ip.as_deref(), &addresses);
    let lan = endpoints.clone();
    endpoints.extend(public_endpoints);
    if let Some(relay) = relay_url {
        endpoints.push(remote_protocol::client_connect_url(
            &relay,
            &state.keys.host_id(),
        ));
    }
    json!({
        "hostId": state.keys.host_id(),
        "hostName": host_name(),
        "endpoints": endpoints,
        // 仅 LAN 的子集:手机端据此只替换旧的内网地址,保留用户手填的隧道地址
        "lanEndpoints": lan,
    })
}

/// Prefix of the refusal when a paired device asks to write a file and this
/// Mac has not turned remote file writes on (`RemoteConfig::allow_file_writes`).
pub const FILE_WRITES_OFF: &str = "REMOTE_FILE_WRITES_OFF";

/// 已认证连接的请求入口。auth 在 server 层处理,这里只见白名单业务方法。
pub async fn dispatch(
    state: &RemoteState,
    handle: &dyn RemoteHostHandle,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    match method {
        "ping" => Ok(json!("pong")),
        "hello" => hello(state, handle).await,
        "events.since" => Ok(events_since(state, &params)),
        "agents.list" => handle.agents_list().await,
        "agents.models" => {
            let agent = str_param(&params, "agent")?;
            handle.agents_models(&agent).await
        }
        "stats.summary" => handle.stats_summary().await,
        // AP6:`push.register` 由手机在已认证会话里上报 APNs token;`push.status`
        // 与 `push.test` 让设置面能自证链路;`remote.relayDiagnostics` 回答
        // 「我填的这个自托管 relay 到底能不能用」(产品方不提供默认 relay)。
        "push.register" => handle.push_register(params).await,
        "push.status" => handle.push_status().await,
        "push.test" => handle.push_test().await,
        "remote.relayDiagnostics" => handle.relay_diagnostics().await,
        "projects.list" => handle.load_projects().await,
        "projects.setPinned" => projects_set_pinned(state, handle, params).await,
        "tasks.list" => tasks_list(state, handle, params).await,
        "tasks.get" => tasks_get(state, handle, params).await,
        "session.messages" => handle.session_messages(params).await,
        "project.files" => handle.project_files(params).await,
        "project.readFile" => handle.project_read_file(params).await,
        "project.writeFile" => {
            // backlog §4.4-8: off unless this Mac turned it on.
            if !state.config.lock().allow_file_writes {
                handle.audit_log(
                    "remote-file-write-refused",
                    json!({"projectId": params.get("projectId"), "path": params.get("path")}),
                );
                return Err(format!("{FILE_WRITES_OFF}: 这台 Mac 没有打开远程写文件"));
            }
            handle.project_write_file(params).await
        }
        "agentConfig.list" => handle.agent_config_list().await,
        "agentConfig.save" => handle.agent_config_save(params).await,
        "agentConfig.detectModels" => handle.agent_config_detect_models(params).await,
        "agentConfig.create" => handle.agent_config_create(params).await,
        "git.changes" => handle.git_changes(params).await,
        "git.diff" => handle.git_diff(params).await,
        "task.input" => {
            let task_id = str_param(&params, "taskId")?;
            let text = params
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim_end_matches(['\r', '\n'])
                .to_string();
            handle.task_input(&task_id, &text).await
        }
        // M4: 有事要你决定 and what settles it.
        method if HOST_METHODS.contains(&method) => {
            let ask = host_params(method, &params)?;
            handle.host_call(method, ask).await
        }
        "artifacts.read" => artifacts_read(handle, params).await,
        "delivery.get" => {
            let task_id = str_param(&params, "taskId")?;
            let id = str_param(&params, "id")?;
            handle.delivery_get(&task_id, &id).await
        }
        "task.respond" => {
            let task_id = str_param(&params, "taskId")?;
            handle.task_respond(&task_id, params).await
        }
        "task.cancel" => {
            let project_id = str_param(&params, "projectId")?;
            let task_id = str_param(&params, "taskId")?;
            handle.task_cancel(&project_id, &task_id).await
        }
        "task.interrupt" => {
            let project_id = str_param(&params, "projectId")?;
            let task_id = str_param(&params, "taskId")?;
            handle.task_interrupt(&project_id, &task_id).await
        }
        "task.complete" => {
            let project_id = str_param(&params, "projectId")?;
            let task_id = str_param(&params, "taskId")?;
            handle.task_complete(&project_id, &task_id).await
        }
        "task.resume" | "task.create" => {
            // 旧 RPC 处理器在转发前打 kind 标；直连后由调度补齐（手机端
            // 兼容：params 可能不带 kind）。
            let mut payload = params;
            if payload.get("kind").is_none() {
                let kind = if method == "task.create" {
                    "create"
                } else {
                    "resume"
                };
                payload["kind"] = json!(kind);
            }
            handle.task_request(payload).await
        }
        other => Err(format!("Unknown method: {other}")),
    }
}

/// `hello`:版本信息＋实时主机身份（core 自有面）。
async fn hello(state: &RemoteState, handle: &dyn RemoteHostHandle) -> Result<Value, String> {
    let mut value = json!({
        "name": "aeroric",
        "version": handle.desktop_version(),
        "platform": std::env::consts::OS,
        "rpcVersions": [3, 2],
        "capabilities": rpc_capabilities(state),
        // D4: commands carry it back; another means the host restarted.
        "hostEpoch": state.host_epoch,
    });
    if let (Some(target), Some(identity)) = (
        value.as_object_mut(),
        live_identity(state).await.as_object(),
    ) {
        for (key, item) in identity {
            target.insert(key.clone(), item.clone());
        }
    }
    Ok(value)
}

/// M4: what the host method takes, out of what the phone sent (which also
/// carries `commandId`, `hostEpoch`, `projectId`; the host refuses fields it
/// does not know).
fn host_params(method: &str, params: &Value) -> Result<Value, String> {
    Ok(match method {
        "attention.list" => json!({}),
        "checkpoint.setObligation" => {
            let state = str_param(params, "state")?;
            if state != "passed" && state != "failed" {
                return Err(format!("state 只能是 passed 或 failed：{state}"));
            }
            json!({ "taskId": str_param(params, "taskId")?, "id": str_param(params, "id")?,
                "state": state })
        }
        "artifacts.list" => {
            let mut ask = json!({ "taskId": str_param(params, "taskId")? });
            if let Some(cursor) = params.get("cursor").and_then(Value::as_str) {
                ask["cursor"] = json!(cursor);
            }
            ask
        }
        _ => json!({ "taskId": str_param(params, "taskId")? }),
    })
}

/// M4: `artifacts.read {taskId, artifactId, version?, offset?}` for a phone:
/// one slice of a version no larger than [`REMOTE_ARTIFACT_MAX`]; a larger
/// one is refused with [`ARTIFACT_TOO_LARGE`] and its size.
async fn artifacts_read(handle: &dyn RemoteHostHandle, params: Value) -> Result<Value, String> {
    let task_id = str_param(&params, "taskId")?;
    let artifact_id = str_param(&params, "artifactId")?;
    let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0);
    let mut ask = json!({ "taskId": task_id, "artifactId": artifact_id, "offset": offset,
        "limit": aeroric_protocol::artifacts::READ_MAX });
    if let Some(version) = params.get("version").and_then(Value::as_u64) {
        ask["version"] = json!(version);
    }
    phone_slice(handle.host_call("artifacts.read", ask).await?)
}

/// M4: the host's `artifacts.read` answer (`{content: ArtifactContent}`) as
/// a phone reads it: the slice itself, its text under `content`. Public so
/// the host's own tests hold its real answer against it.
pub fn phone_slice(mut answer: Value) -> Result<Value, String> {
    let slice = answer
        .get_mut("content")
        .map(Value::take)
        .filter(Value::is_object)
        .ok_or("Mac 的回答里没有这个交付物的内容")?;
    // No size means the limit cannot be checked: refused, not let through.
    let size = slice
        .get("size")
        .and_then(Value::as_u64)
        .ok_or("Mac 的回答里没有这个交付物的大小")?;
    if size > REMOTE_ARTIFACT_MAX {
        return Err(format!(
            "{ARTIFACT_TOO_LARGE}: {size} 字节，超过手机能看的 {} MB，到 Mac 上看",
            REMOTE_ARTIFACT_MAX / 1024 / 1024
        ));
    }
    Ok(slice)
}

/// RPC `projects.setPinned { projectId, pinned }`:跨端同步的置顶开关。
/// 只改 `pinned`,不动 `orderIndex`,避免与桌面拖拽排序语义冲突。
async fn projects_set_pinned(
    _state: &RemoteState,
    handle: &dyn RemoteHostHandle,
    params: Value,
) -> Result<Value, String> {
    let project_id = str_param(&params, "projectId")?;
    let pinned = params
        .get("pinned")
        .and_then(Value::as_bool)
        .ok_or("Missing param: pinned")?;
    handle.set_project_pinned(&project_id, pinned).await?;
    // 桌面 WebView 持有项目内存快照；字段级事件让它合并手机端写入并把
    // 当前最新快照排入持久化队列，避免下一次桌面操作把 pinned 覆盖回去。
    // 双发:legacy 通道＋v1 topic（P8-03 刀六）。
    handle.emit(
        "project-pinned-changed",
        json!({ "projectId": project_id, "pinned": pinned }),
    );
    handle.emit(
        "project.pinned_changed",
        json!({ "projectId": project_id, "pinned": pinned }),
    );
    Ok(json!({ "ok": true }))
}

/// 重连补发:返回 watermark 之后错过的推送事件(见 event_log.rs)。
fn events_since(state: &RemoteState, params: &Value) -> Value {
    let after = params.get("after").and_then(Value::as_u64).unwrap_or(0);
    let log = state.event_log.clone();
    event_log::since_response(&log, after)
}

async fn tasks_list(
    state: &RemoteState,
    handle: &dyn RemoteHostHandle,
    params: Value,
) -> Result<Value, String> {
    let project_id = str_param(&params, "projectId")?;
    let mut value = handle.load_project_tasks(&project_id).await?;
    if let Some(items) = value.as_array_mut() {
        for item in items {
            let Some(task_id) = item.get("id").and_then(Value::as_str) else {
                continue;
            };
            if let Some(approval) = state.approvals.get(task_id) {
                item["approval"] = serde_json::to_value(approval).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(value)
}

async fn tasks_get(
    state: &RemoteState,
    handle: &dyn RemoteHostHandle,
    params: Value,
) -> Result<Value, String> {
    let project_id = str_param(&params, "projectId")?;
    let task_id = str_param(&params, "taskId")?;
    let value = handle.load_project_tasks(&project_id).await?;
    let task = value
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .find(|t| t.get("id").and_then(Value::as_str) == Some(task_id.as_str()))
        })
        .ok_or_else(|| format!("Task not found: {task_id}"))?
        .clone();
    let mut task = task;
    if let Some(approval) = state
        .approvals
        .get(task.get("id").and_then(Value::as_str).unwrap_or(""))
    {
        task["approval"] = serde_json::to_value(approval).map_err(|e| e.to_string())?;
    }
    Ok(task)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_contract_is_additive_and_contains_core_mobile_flows() {
        let capabilities = rpc_capabilities_value();
        let values = capabilities.as_array().expect("capability array");
        assert!(values.iter().any(|value| value == "tasks.lifecycle"));
        assert!(values.iter().any(|value| value == "tasks.models"));
        assert!(values.iter().any(|value| value == "session.structured"));
        assert!(values.iter().any(|value| value == "files.read"));
        assert!(values.iter().any(|value| value == "push.registration"));
        assert!(values
            .iter()
            .any(|value| value == "remote.relay-diagnostics"));
    }

    /// The methods passed on to the host exist there, in the app's host.
    #[test]
    fn the_host_offers_what_a_phone_reaches_through_it() {
        use aeroric_protocol::methods::{offer, Offer};
        for method in HOST_METHODS {
            assert_eq!(offer(method), Some(Offer::Product), "{method}");
        }
    }

    /// M4 (2026-12-04): what a phone sends reaches the host without the
    /// command's own fields, and a criterion takes only 通过 or 未通过.
    #[test]
    fn a_phones_decision_reaches_the_host_with_only_what_it_takes() {
        let sent = json!({"taskId": "task-c", "id": "a1", "state": "passed",
            "projectId": "p1", "commandId": "c-1", "hostEpoch": "e1"});
        assert_eq!(
            host_params("checkpoint.setObligation", &sent).unwrap(),
            json!({"taskId": "task-c", "id": "a1", "state": "passed"})
        );
        let open = json!({"taskId": "task-c", "id": "a1", "state": "open"});
        assert!(host_params("checkpoint.setObligation", &open).is_err());
        assert_eq!(
            host_params("review.send", &sent).unwrap(),
            json!({"taskId": "task-c"})
        );
        assert_eq!(host_params("attention.list", &sent).unwrap(), json!({}));
        assert!(host_params("artifacts.list", &json!({})).is_err());
        for method in ["checkpoint.setObligation", "review.send", "review.retry"] {
            assert!(
                crate::remote::commands::COMMANDS.contains(&method),
                "{method}"
            );
        }
    }

    /// M4: a phone gets the slice itself, not the host's `{content}` around
    /// it; one over the phone's limit is refused with its size.
    #[test]
    fn a_deliverable_reaches_the_phone_as_its_slice_up_to_the_limit() {
        use aeroric_protocol::artifacts::ArtifactContent;
        let answer = |size: u64| {
            json!({ "content": ArtifactContent {
                artifact_id: "art-1".into(),
                version: 2,
                size,
                encoding: "utf8".into(),
                content: "# 报告\n".into(),
                next_offset: Some(9),
                ..Default::default()
            }})
        };
        let slice = phone_slice(answer(1024)).unwrap();
        assert_eq!(slice["content"], "# 报告\n");
        assert_eq!(slice["encoding"], "utf8");
        assert_eq!(slice["nextOffset"], 9);
        assert!(phone_slice(answer(REMOTE_ARTIFACT_MAX)).is_ok());
        let refused = phone_slice(answer(REMOTE_ARTIFACT_MAX + 1)).unwrap_err();
        assert!(refused.starts_with(ARTIFACT_TOO_LARGE), "{refused}");
        assert!(refused.contains("到 Mac 上看"), "{refused}");
        // An answer whose size cannot be read is refused, not let through.
        assert!(phone_slice(json!({ "content": { "content": "x" } })).is_err());
        assert!(phone_slice(json!({ "size": 5, "content": "x" })).is_err());
    }
}
