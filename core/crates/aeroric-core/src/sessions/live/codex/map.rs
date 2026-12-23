//! `codex app-server` → [`SessionUpdateKind`] (ADR-043). Pure functions: the
//! driver feeds them every notification / server request and appends the
//! result. Field names follow the snapshots in `contracts/codex/`:
//! `app-server-0.162.1` (the oldest supported) through `app-server-0.169.1`
//! (the newest checked).

use serde_json::{json, Value};

use crate::sessions::live::update::{
    PlanEntry, SessionUpdateKind, ToolKind, ToolStatus, TurnEndReason,
};

/// What a turn-level notification means for the task, besides the updates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnSignal {
    Started(String),
    Ended {
        turn_id: String,
        reason: TurnEndReason,
        error: Option<String>,
    },
}

fn s<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn string(value: &Value, key: &str) -> String {
    s(value, key).unwrap_or_default().to_string()
}

fn u64_at(value: &Value, path: &[&str]) -> Option<u64> {
    path.iter().try_fold(value, |v, key| v.get(key))?.as_u64()
}

/// Advisory notifications, shown as a recoverable notice. Codex repeats some of
/// them on every turn (an unknown model's metadata), so the driver shows each
/// distinct message once per session.
pub const WARNING_METHODS: &[&str] = &[
    "warning",
    "configWarning",
    "deprecationNotice",
    "guardianWarning",
];

/// Notification → updates (+ a turn signal when it starts or ends a turn).
pub fn map_notification(
    method: &str,
    params: &Value,
) -> (Vec<SessionUpdateKind>, Option<TurnSignal>) {
    use SessionUpdateKind as K;
    let one = |kind| (vec![kind], None);
    match method {
        "turn/started" => {
            let turn_id = params
                .pointer("/turn/id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            (
                vec![K::TurnStarted {
                    turn_id: turn_id.clone(),
                }],
                Some(TurnSignal::Started(turn_id)),
            )
        }
        "turn/completed" => {
            let turn = params.get("turn").cloned().unwrap_or(Value::Null);
            let turn_id = string(&turn, "id");
            let reported = turn
                .pointer("/error/message")
                .and_then(Value::as_str)
                .map(str::to_string);
            // A3: only an explicit `completed` completed the turn; a state
            // the schema does not list, or none, is a failure that keeps it.
            let (reason, error, raw_status) = match s(&turn, "status") {
                Some("completed") => (TurnEndReason::Completed, reported, None),
                Some("interrupted") => (TurnEndReason::Interrupted, reported, None),
                Some("failed") => (TurnEndReason::Failed, reported, None),
                _ => {
                    let (raw, why) = super::super::unknown_end("Codex", turn.get("status"));
                    let error = match reported {
                        Some(detail) => format!("{why}（{detail}）"),
                        None => why,
                    };
                    (TurnEndReason::Failed, Some(error), Some(raw))
                }
            };
            (
                vec![K::TurnEnded {
                    turn_id: turn_id.clone(),
                    reason,
                    error: error.clone(),
                    raw_status,
                }],
                Some(TurnSignal::Ended {
                    turn_id,
                    reason,
                    error,
                }),
            )
        }
        "item/agentMessage/delta" => one(K::MessageChunk {
            message_id: string(params, "itemId"),
            role: "assistant".into(),
            text: string(params, "delta"),
        }),
        "item/reasoning/summaryTextDelta" => one(K::ThoughtChunk {
            id: string(params, "itemId"),
            text: string(params, "delta"),
            summary: true,
        }),
        "item/reasoning/textDelta" => one(K::ThoughtChunk {
            id: string(params, "itemId"),
            text: string(params, "delta"),
            summary: false,
        }),
        "item/commandExecution/outputDelta" | "item/fileChange/outputDelta" => {
            one(K::ToolCallUpdate {
                id: string(params, "itemId"),
                status: ToolStatus::Running,
                output_delta: Some(string(params, "delta")),
                result: None,
            })
        }
        "item/started" => match params.get("item") {
            Some(item) => (map_item(item, false), None),
            None => (vec![unknown(method, params)], None),
        },
        "item/completed" => match params.get("item") {
            Some(item) => (map_item(item, true), None),
            None => (vec![unknown(method, params)], None),
        },
        "turn/plan/updated" => one(K::Plan {
            entries: params
                .get("plan")
                .and_then(Value::as_array)
                .map(|steps| {
                    steps
                        .iter()
                        .map(|step| PlanEntry {
                            text: string(step, "step"),
                            status: string(step, "status"),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }),
        "thread/tokenUsage/updated" => one(K::Usage {
            context_used: u64_at(params, &["tokenUsage", "last", "inputTokens"]),
            context_limit: u64_at(params, &["tokenUsage", "modelContextWindow"]),
            input_tokens: u64_at(params, &["tokenUsage", "total", "inputTokens"]),
            output_tokens: u64_at(params, &["tokenUsage", "total", "outputTokens"]),
            cached_input_tokens: u64_at(params, &["tokenUsage", "total", "cachedInputTokens"]),
        }),
        "error" => one(K::Error {
            message: params
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("Codex 报告了错误")
                .to_string(),
            recoverable: params
                .get("willRetry")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }),
        m if WARNING_METHODS.contains(&m) => one(K::Error {
            message: s(params, "message")
                .map(str::to_string)
                .unwrap_or_else(|| params.to_string()),
            recoverable: true,
        }),
        // Bookkeeping the session page does not render; not "unknown".
        "thread/started"
        | "thread/status/changed"
        | "thread/settings/updated"
        | "serverRequest/resolved"
        | "item/plan/delta"
        | "turn/diff/updated"
        | "item/fileChange/patchUpdated"
        | "item/reasoning/summaryPartAdded"
        | "account/rateLimits/updated"
        | "mcpServer/startupStatus/updated"
        | "thread/name/updated" => (vec![], None),
        // 2026-10-28: Codex 0.163 sends 87 notification kinds and grows more
        // each release (`thread/goal/cleared`,
        // `item/commandExecution/terminalInteraction`, `thread/realtime/*`…).
        // A notification the page does not render is protocol bookkeeping, not
        // conversation content, so it is not shown as "未识别的内容". An item
        // of an unknown type still is (`map_item`): that is content.
        _ => (vec![], None),
    }
}

/// A multi-agent v2 path (`/root/probe`) → the name it ends in.
pub fn subagent_name(path: &str) -> Option<String> {
    path.rsplit('/')
        .next()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

/// What a multi-agent tool does, as its card says it: the app-server's
/// camelCase names and the rollout's snake_case ones alike.
pub fn multi_agent_action(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "spawnAgent" | "spawn_agent" => "子代理",
        "wait" | "wait_agent" => "等待子代理",
        "sendInput" | "send_input" | "sendMessage" | "send_message" => "给子代理发消息",
        "followupTask" | "followup_task" => "给子代理追加任务",
        "interruptAgent" | "interrupt_agent" => "中断子代理",
        "listAgents" | "list_agents" => "列出子代理",
        "closeAgent" | "close_agent" => "关闭子代理",
        "resumeAgent" | "resume_agent" => "恢复子代理",
        _ => return None,
    })
}

/// Codex stores a v2 spawn's message encrypted (a Fernet token): not text to show.
pub fn looks_encrypted(text: &str) -> bool {
    text.starts_with("gAAAAA") && text.len() > 60 && !text.contains(char::is_whitespace)
}

fn unknown(kind: &str, payload: &Value) -> SessionUpdateKind {
    SessionUpdateKind::Unknown {
        kind: kind.to_string(),
        payload: payload.clone(),
    }
}

/// A thread item becomes a tool call (started) / tool update or message (completed).
fn map_item(item: &Value, completed: bool) -> Vec<SessionUpdateKind> {
    use SessionUpdateKind as K;
    let id = string(item, "id");
    let status = |v: &Value| match s(v, "status") {
        Some("completed") => ToolStatus::Completed,
        Some("failed") => ToolStatus::Failed,
        Some("declined") => ToolStatus::Declined,
        _ if completed => ToolStatus::Completed,
        _ => ToolStatus::Running,
    };
    let tool = |kind: ToolKind, title: String, input: Value, result: Option<Value>| {
        if completed {
            vec![K::ToolCallUpdate {
                id: id.clone(),
                status: status(item),
                output_delta: None,
                result,
            }]
        } else {
            vec![K::ToolCall {
                id: id.clone(),
                kind,
                title,
                input,
            }]
        }
    };
    match s(item, "type") {
        Some("agentMessage") if completed => vec![K::MessageCompleted {
            message_id: id.clone(),
            text: s(item, "text").map(str::to_string),
        }],
        Some("agentMessage") | Some("reasoning") | Some("userMessage") | Some("plan")
        | Some("hookPrompt") => vec![],
        Some("commandExecution") => tool(
            ToolKind::Command,
            string(item, "command"),
            json!({"command": item.get("command"), "cwd": item.get("cwd")}),
            Some(
                json!({"exitCode": item.get("exitCode"), "output": item.get("aggregatedOutput"), "durationMs": item.get("durationMs")}),
            ),
        ),
        Some("fileChange") => tool(
            ToolKind::FileChange,
            item.get("changes")
                .and_then(Value::as_array)
                .map(|changes| {
                    changes
                        .iter()
                        .filter_map(|c| s(c, "path"))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "修改文件".into()),
            json!({"changes": item.get("changes")}),
            None,
        ),
        Some("mcpToolCall") => tool(
            ToolKind::Mcp,
            format!("{}.{}", string(item, "server"), string(item, "tool")),
            item.get("arguments").cloned().unwrap_or(Value::Null),
            Some(json!({"result": item.get("result"), "error": item.get("error")})),
        ),
        Some("dynamicToolCall") => tool(
            ToolKind::Other,
            string(item, "tool"),
            item.get("arguments").cloned().unwrap_or(Value::Null),
            Some(json!({"success": item.get("success"), "content": item.get("contentItems")})),
        ),
        Some("webSearch") => tool(
            ToolKind::WebSearch,
            string(item, "query"),
            json!({"query": item.get("query")}),
            Some(json!({"results": item.get("results")})),
        ),
        // Multi-agent v2 (2026-11-08): `started` is the spawn's own card (its
        // id is the spawn call's) and carries the child's progress lines; the
        // child's later activities are those lines, not cards of their own.
        Some("subAgentActivity") if s(item, "kind") == Some("started") => tool(
            ToolKind::Subagent,
            format!(
                "子代理 {}",
                s(item, "agentPath")
                    .and_then(subagent_name)
                    .unwrap_or_default()
            )
            .trim_end()
            .to_string(),
            item.clone(),
            None,
        ),
        Some("subAgentActivity") => vec![],
        // A spawn is named by its task (v2's is encrypted); every other call
        // by what it does, as the history names it.
        Some("collabAgentToolCall") => tool(
            ToolKind::Subagent,
            s(item, "prompt")
                .filter(|prompt| {
                    s(item, "tool") == Some("spawnAgent")
                        && !prompt.trim().is_empty()
                        && !looks_encrypted(prompt)
                })
                .or_else(|| s(item, "tool").and_then(multi_agent_action))
                .unwrap_or("子代理")
                .chars()
                .take(80)
                .collect(),
            item.clone(),
            None,
        ),
        Some("contextCompaction") if completed => vec![K::Error {
            message: "上下文已压缩".into(),
            recoverable: true,
        }],
        Some("contextCompaction")
        | Some("enteredReviewMode")
        | Some("exitedReviewMode")
        | Some("sleep") => vec![],
        _ => vec![unknown("item", item)],
    }
}

/// An MCP server asking the person something through Codex. Codex itself uses
/// it to ask whether a tool of that server may run.
pub const ELICITATION: &str = "mcpServer/elicitation/request";
/// Longest an MCP tool's arguments run in the approval card's summary.
const MCP_ARGS_CHARS: usize = 300;

/// 2026-12-22: whether an elicitation is Codex asking for a tool call (its
/// `_meta` says so and there is nothing to fill in), not the server's own
/// question, which Aeroric has no form for.
fn asks_for_a_tool(params: &Value) -> bool {
    params
        .pointer("/_meta/codex_approval_kind")
        .and_then(Value::as_str)
        == Some("mcp_tool_call")
        && s(params, "mode") == Some("form")
        && params
            .pointer("/requestedSchema/properties")
            .and_then(Value::as_object)
            .is_none_or(|fields| fields.is_empty())
}

/// "linear · create_issue {"title":"…"}"; Codex's own words when it names no
/// tool.
fn mcp_tool_summary(params: &Value) -> String {
    let server = s(params, "serverName").unwrap_or("MCP");
    let meta = |key: &str| params.pointer(&format!("/_meta/{key}"));
    let named = ["tool_title", "tool_name"]
        .iter()
        .find_map(|key| meta(key)?.as_str().filter(|name| !name.is_empty()));
    let Some(tool) = named else {
        return format!("{server} · {}", s(params, "message").unwrap_or("使用工具"));
    };
    let args = meta("tool_params")
        .filter(|args| args.as_object().is_some_and(|a| !a.is_empty()))
        .map(Value::to_string)
        .unwrap_or_default();
    let mut shown: String = args.chars().take(MCP_ARGS_CHARS).collect();
    if shown.len() < args.len() {
        shown.push('…');
    }
    format!("{server} · {tool} {shown}").trim_end().to_string()
}

/// Codex offers to remember a tool for the session by listing `session` in
/// `persist` (one word or several).
fn may_persist_for_session(params: &Value) -> bool {
    match params.pointer("/_meta/persist") {
        Some(Value::String(one)) => one == "session",
        Some(Value::Array(many)) => many.iter().any(|one| one == "session"),
        _ => false,
    }
}

/// Server-initiated approval → a permission request the user answers.
pub fn map_approval_request(
    method: &str,
    request_id: &str,
    params: &Value,
) -> Option<SessionUpdateKind> {
    let mut options = vec!["allowOnce".into(), "allowForSession".into(), "deny".into()];
    let (kind, summary) = match method {
        ELICITATION if asks_for_a_tool(params) => {
            if !may_persist_for_session(params) {
                options.remove(1);
            }
            ("mcpTool", mcp_tool_summary(params))
        }
        "item/commandExecution/requestApproval" => (
            "command",
            s(params, "command")
                .map(str::to_string)
                .or_else(|| s(params, "reason").map(str::to_string))
                .unwrap_or_else(|| "运行命令".into()),
        ),
        "item/fileChange/requestApproval" => (
            "fileChange",
            s(params, "reason")
                .map(str::to_string)
                .unwrap_or_else(|| "修改文件".into()),
        ),
        "item/permissions/requestApproval" => (
            "permissions",
            s(params, "reason")
                .map(str::to_string)
                .unwrap_or_else(|| "申请额外权限".into()),
        ),
        _ => return None,
    };
    Some(SessionUpdateKind::PermissionRequest {
        id: request_id.to_string(),
        tool_call_id: s(params, "itemId").map(str::to_string),
        kind: kind.into(),
        summary,
        options,
        subagent: None,
    })
}

/// The user's choice, as Codex wants it for that request kind.
pub fn approval_response(
    method: &str,
    params: &Value,
    decision: &crate::sessions::live::Decision,
) -> Value {
    use crate::sessions::live::Decision;
    if method == ELICITATION {
        return match decision {
            Decision::AllowOnce => json!({"action": "accept", "content": {}}),
            Decision::AllowForSession => {
                json!({"action": "accept", "content": {}, "_meta": {"persist": "session"}})
            }
            Decision::Deny { .. } => json!({"action": "decline"}),
        };
    }
    if method == "item/permissions/requestApproval" {
        let requested = params
            .get("permissions")
            .cloned()
            .unwrap_or_else(|| json!({}));
        return match decision {
            Decision::AllowOnce => json!({"permissions": requested, "scope": "turn"}),
            Decision::AllowForSession => json!({"permissions": requested, "scope": "session"}),
            Decision::Deny { .. } => json!({"permissions": {}}),
        };
    }
    let wire = match decision {
        Decision::AllowOnce => "accept",
        Decision::AllowForSession => "acceptForSession",
        Decision::Deny { .. } => "decline",
    };
    json!({ "decision": wire })
}

/// Aeroric permission tier → Codex per-thread / per-turn policy. Same meaning
/// as the PTY flags in `agents::launch::codex_permission_args`.
#[derive(Clone, Debug, PartialEq)]
pub struct CodexPolicy {
    pub approval: &'static str,
    pub sandbox_mode: &'static str,
    pub sandbox_policy: Value,
}

pub fn codex_policy(permission_mode: &str) -> CodexPolicy {
    match permission_mode {
        "full_access" => CodexPolicy {
            approval: "never",
            sandbox_mode: "danger-full-access",
            sandbox_policy: json!({"type": "dangerFullAccess"}),
        },
        "auto_edit" => CodexPolicy {
            approval: "on-request",
            sandbox_mode: "workspace-write",
            sandbox_policy: json!({"type": "workspaceWrite"}),
        },
        "plan" => CodexPolicy {
            approval: "on-request",
            sandbox_mode: "read-only",
            sandbox_policy: json!({"type": "readOnly"}),
        },
        // "ask" (C 批 2026-11-08): every command and edit Codex does not
        // know to be safe is asked first, and runs once allowed. Under
        // `on-request` a write command just failed in the read-only sandbox,
        // unasked and unseen; under `untrusted` with that sandbox an allowed
        // command still ran inside it about half the time (0.167). The
        // workspace-write sandbox lets an allowed command write the project;
        // what runs unasked is only what Codex knows to be read-only.
        _ => CodexPolicy {
            approval: "untrusted",
            sandbox_mode: "workspace-write",
            sandbox_policy: json!({"type": "workspaceWrite"}),
        },
    }
}

/// `codex --version` → is it new enough for the structured driver?
pub fn version_supported(output: &str) -> Result<(), String> {
    const MINIMUM: (u64, u64) = (0, 162);
    let version = output
        .split_whitespace()
        .find(|word| word.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .ok_or_else(|| format!("无法识别 Codex 版本：{}", output.trim()))?;
    let mut parts = version.split('.').map(|p| {
        p.trim_matches(|c: char| !c.is_ascii_digit())
            .parse::<u64>()
            .unwrap_or(0)
    });
    let found = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    if found >= MINIMUM {
        Ok(())
    } else {
        Err(format!(
            "Codex {version} 太旧，原生会话需要 0.{}.0 或更新版本，请升级 Codex",
            MINIMUM.1
        ))
    }
}

/// The first Codex that answers `hooks/list` for one thread. An older one
/// ignores `threadId` and lists other hooks.
pub const LISTS_THREAD_HOOKS: (u64, u64) = (0, 167);

/// The version in `initialize`'s `userAgent`, `aeroric/0.179.0 (Mac OS …)`.
pub fn server_version(answer: &Value) -> Option<(u64, u64)> {
    let (_, version) = s(answer, "userAgent")?.split_once('/')?;
    let mut parts = version.split('.').map(|part| part.parse().ok());
    Some((parts.next()??, parts.next()??))
}

/// Methods the driver calls or answers; checked against the schema snapshot.
pub const CLIENT_METHODS: &[&str] = &[
    "initialize",
    "thread/start",
    "thread/resume",
    "thread/unsubscribe",
    "turn/start",
    "turn/interrupt",
    "turn/steer",
    "thread/compact/start",
    "review/start",
    "model/list",
    "hooks/list",
];
pub const SERVER_REQUESTS: &[&str] = &[
    "item/commandExecution/requestApproval",
    "item/fileChange/requestApproval",
    "item/permissions/requestApproval",
    ELICITATION,
];

#[cfg(test)]
#[path = "map_tests.rs"]
mod tests;
