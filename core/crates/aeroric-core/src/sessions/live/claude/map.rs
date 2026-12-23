//! Claude Code stream-json → [`SessionUpdateKind`] (ADR-043, N5). Message
//! shapes follow the Claude Agent SDK's parser. The mapper keeps the little
//! state the stream needs (which message is streaming, which tools are which,
//! running token totals); everything else is a pure function of the message.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use crate::sessions::live::update::{PlanEntry, SessionUpdateKind, ToolKind, ToolStatus};
use crate::sessions::live::Decision;

/// What a message means for the session, besides its updates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClaudeSignal {
    /// `system/init`: the session id (also after `--resume`) and its settings.
    SessionStarted {
        session_id: String,
        model: Option<String>,
    },
    /// `result`: one turn is over.
    TurnResult { failed: bool, error: Option<String> },
    /// `system/api_retry` on a refused login: retrying will not help, so
    /// the turn is stopped and reported as this failure (R1-3a 目检).
    AuthRefused { reason: String },
    /// `system/session_state_changed` to idle: nothing runs, not even in
    /// the background. Closes a turn Claude started on its own that never
    /// sent its `result`.
    SessionIdle,
}

/// Title prefix of a background command's card (`task_type: local_bash`), so
/// the session page lists it apart from subagents.
pub const BACKGROUND_COMMAND_PREFIX: &str = "后台命令：";

/// One task Claude announced (`task_started`) and has not ended yet.
#[derive(Clone, Debug)]
struct Task {
    command: bool,
    /// Runs past the turn that started it (a backgrounded shell or subagent).
    background: bool,
    /// `skip_transcript`: Claude's own housekeeping, never shown.
    hidden: bool,
}

/// How a task ended for good (`task_notification` / `task_updated`).
fn task_over(status: &str) -> bool {
    matches!(
        status,
        "completed" | "failed" | "stopped" | "killed" | "cancelled" | "canceled" | "error"
    )
}

#[derive(Default)]
pub struct ClaudeMapper {
    streaming: Option<String>,
    streamed_text: HashSet<String>,
    streamed_thought: HashSet<String>,
    completed_text: HashMap<String, String>,
    todo_tools: HashSet<String>,
    input_tokens: u64,
    output_tokens: u64,
    /// Prompt-cache reads, summed like `input_tokens`.
    cached_input_tokens: u64,
    /// Prompt plus reply of the latest API call: what the window holds now.
    /// Fallback for when `get_context_usage` answers nothing (gateways).
    last_context: Option<u64>,
    /// This turn's API calls by message id (input, output, cached), so the
    /// counts move while a long turn runs; the result replaces them with
    /// the turn's own totals (1123: a turn of an hour showed "—" until it ended).
    turn_calls: HashMap<String, (u64, u64, u64)>,
    /// Claude's tasks still running, by task id. Task ids belong to the
    /// session, not the turn: an interrupt does not end background ones.
    tasks: HashMap<String, Task>,
    /// E15: MCP servers `system/init` reported as failed, said once.
    pub(super) mcp: crate::sessions::live::mcp_startup::ClaudeStartups,
    hooks: crate::sessions::live::hook_notices::HookNotices,
}

fn s<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// Claude retries a failed API call on its own; say so once, and stop at
/// once when the call was refused for the login.
fn api_retry(message: &Value) -> (Vec<SessionUpdateKind>, Option<ClaudeSignal>) {
    let status = message.get("error_status").and_then(Value::as_u64);
    let error = s(message, "error").unwrap_or("");
    let reason = match status {
        Some(code) => format!("{code} {error}").trim().to_string(),
        None => error.to_string(),
    };
    if matches!(status, Some(401 | 403)) || error.contains("auth") {
        let reason = format!("登录被拒（{reason}），已停止重试");
        return (vec![], Some(ClaudeSignal::AuthRefused { reason }));
    }
    let attempt = message.get("attempt").and_then(Value::as_u64).unwrap_or(0);
    if attempt > 1 {
        return (vec![], None);
    }
    let detail = if reason.is_empty() {
        String::new()
    } else {
        format!("：{reason}")
    };
    (
        vec![SessionUpdateKind::Error {
            message: format!("接口调用出错，Claude 正在自动重试{detail}"),
            recoverable: true,
        }],
        None,
    )
}

fn unknown(kind: &str, payload: &Value) -> SessionUpdateKind {
    SessionUpdateKind::Unknown {
        kind: kind.to_string(),
        payload: payload.clone(),
    }
}

/// Claude tool → card kind.
pub fn tool_kind(name: &str) -> ToolKind {
    match name {
        "Bash" | "BashOutput" | "KillShell" | "KillBash" => ToolKind::Command,
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => ToolKind::FileChange,
        "WebSearch" | "WebFetch" => ToolKind::WebSearch,
        "Task" | "Agent" => ToolKind::Subagent,
        name if name.starts_with("mcp__") => ToolKind::Mcp,
        _ => ToolKind::Other,
    }
}

/// The most telling argument of a tool call, for its one-line title.
pub fn tool_title(name: &str, input: &Value) -> String {
    let field = match name {
        "Bash" => "command",
        "Read" | "Edit" | "MultiEdit" | "Write" => "file_path",
        "NotebookEdit" => "notebook_path",
        "Grep" | "Glob" => "pattern",
        "WebFetch" => "url",
        "WebSearch" => "query",
        "Task" | "Agent" => "description",
        _ => "",
    };
    let detail = s(input, field)
        .unwrap_or_default()
        .lines()
        .next()
        .unwrap_or_default();
    if detail.is_empty() {
        name.to_string()
    } else if matches!(name, "Bash" | "Task" | "Agent") {
        detail.chars().take(160).collect()
    } else {
        format!("{name} {}", detail.chars().take(160).collect::<String>())
    }
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| s(p, "text"))
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn plan_from_todos(input: &Value) -> Vec<PlanEntry> {
    input
        .get("todos")
        .and_then(Value::as_array)
        .map(|todos| {
            todos
                .iter()
                .map(|todo| PlanEntry {
                    text: s(todo, "content").unwrap_or_default().to_string(),
                    status: match s(todo, "status") {
                        Some("in_progress") => "inProgress".into(),
                        Some(other) => other.into(),
                        None => "pending".into(),
                    },
                })
                .collect()
        })
        .unwrap_or_default()
}

impl ClaudeMapper {
    /// Background tasks still running: while any is, the session is not idle.
    pub fn background_tasks(&self) -> usize {
        self.tasks.values().filter(|task| task.background).count()
    }

    /// Every task still running, those the turn waits on too.
    pub fn running_tasks(&self) -> usize {
        self.tasks.len()
    }

    /// A background subagent is running: its frames can look like the main
    /// session's, so they do not open a turn.
    pub fn background_agent_running(&self) -> bool {
        self.tasks
            .values()
            .any(|task| task.background && !task.command)
    }

    /// The turn is over: what ran in its foreground is over too, whether or
    /// not Claude said so (an interrupt ends them silently).
    pub fn end_turn(&mut self) {
        self.tasks.retain(|_, task| task.background);
    }

    /// The process is gone and its tasks with it; how many background ones.
    pub fn forget_tasks(&mut self) -> usize {
        let lost = self.background_tasks();
        self.tasks.clear();
        lost
    }

    pub fn map(&mut self, message: &Value) -> (Vec<SessionUpdateKind>, Option<ClaudeSignal>) {
        // A subagent's own stream stays inside its card (its task_* events).
        if message
            .get("parent_tool_use_id")
            .is_some_and(|p| !p.is_null())
        {
            return (vec![], None);
        }
        match s(message, "type") {
            Some("system") => self.system(message),
            Some("stream_event") => (
                self.stream(message.get("event").unwrap_or(&Value::Null)),
                None,
            ),
            Some("assistant") => (self.assistant(message), None),
            Some("user") => (self.user(message), None),
            Some("result") => self.result(message),
            Some("rate_limit_event") | Some("keep_alive") => (vec![], None),
            Some("conversation_reset") => (
                vec![SessionUpdateKind::Error {
                    message: "会话已重置".into(),
                    recoverable: true,
                }],
                None,
            ),
            Some(kind) => (vec![unknown(kind, message)], None),
            None => (vec![unknown("message", message)], None),
        }
    }

    fn system(&mut self, message: &Value) -> (Vec<SessionUpdateKind>, Option<ClaudeSignal>) {
        use SessionUpdateKind as K;
        let id = s(message, "task_id").unwrap_or_default().to_string();
        if s(message, "subtype") == Some("task_started") {
            let command = s(message, "task_type") == Some("local_bash");
            self.tasks.insert(
                id.clone(),
                Task {
                    command,
                    background: message
                        .get("is_backgrounded")
                        .and_then(Value::as_bool)
                        .unwrap_or(command),
                    hidden: message
                        .get("skip_transcript")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                },
            );
        }
        let known = self.tasks.get(&id).cloned();
        let hidden = known.as_ref().is_some_and(|task| task.hidden);
        let command = known.as_ref().is_some_and(|task| task.command);
        let task = |status: &str| {
            let text = s(message, "description").or_else(|| s(message, "summary"));
            K::Subagent {
                id: id.clone(),
                title: if command {
                    format!("{BACKGROUND_COMMAND_PREFIX}{}", text.unwrap_or("后台命令"))
                } else {
                    text.unwrap_or("子 Agent").to_string()
                },
                status: status.to_string(),
                detail: None,
            }
        };
        let shown = |update: SessionUpdateKind| if hidden { vec![] } else { vec![update] };
        match s(message, "subtype") {
            Some("init") => {
                let signal = s(message, "session_id").map(|id| ClaudeSignal::SessionStarted {
                    session_id: id.to_string(),
                    model: s(message, "model").map(str::to_string),
                });
                (self.mcp.observe(message), signal)
            }
            Some("task_started") | Some("task_progress") => (shown(task("running")), None),
            Some("task_notification") => {
                let status = s(message, "status").unwrap_or("completed");
                let update = shown(task(status));
                if task_over(status) {
                    self.tasks.remove(&id);
                }
                (update, None)
            }
            Some("task_updated") => {
                if let (Some(moved), Some(task)) = (
                    message
                        .pointer("/patch/is_backgrounded")
                        .and_then(Value::as_bool),
                    self.tasks.get_mut(&id),
                ) {
                    task.background = moved;
                }
                match message.pointer("/patch/status").and_then(Value::as_str) {
                    Some(status) => {
                        let update = shown(task(status));
                        if task_over(status) {
                            self.tasks.remove(&id);
                        }
                        (update, None)
                    }
                    None => (vec![], None),
                }
            }
            Some("api_retry") => api_retry(message),
            Some("compact_boundary") => (
                vec![K::Error {
                    message: "上下文已压缩".into(),
                    recoverable: true,
                }],
                None,
            ),
            // `thinking_tokens` is a running estimate sent once per streamed
            // thinking token; the thinking itself arrives as thoughtChunk (N6a C3).
            Some("session_state_changed") => (
                vec![],
                (s(message, "state") == Some("idle")).then_some(ClaudeSignal::SessionIdle),
            ),
            Some("hook_response") => (self.hooks.claude(message).into_iter().collect(), None),
            Some("hook_started") | Some("status") | Some("thinking_tokens") => (vec![], None),
            // 2026-12-09: Claude Code keeps adding `system` subtypes
            // (`background_tasks_changed` arrives after every command and
            // flooded the page). A `system` message is the CLI's own
            // bookkeeping, not conversation content, so one the page does not
            // know is dropped, as Codex notifications are (`codex/map.rs`).
            Some(_) | None => (vec![], None),
        }
    }

    fn stream(&mut self, event: &Value) -> Vec<SessionUpdateKind> {
        use SessionUpdateKind as K;
        match s(event, "type") {
            Some("message_start") => {
                self.streaming = event
                    .pointer("/message/id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                match (self.streaming.clone(), event.pointer("/message/usage")) {
                    (Some(id), Some(usage)) => self.observe_call(&id, usage).into_iter().collect(),
                    _ => vec![],
                }
            }
            // Review 1124b: behind the gateway a call's usage is 0 when it
            // starts and the assistant messages repeat that 0; the counts
            // arrive here, at the end of the call.
            Some("message_delta") => match (self.streaming.clone(), event.get("usage")) {
                (Some(id), Some(usage)) => self.observe_call(&id, usage).into_iter().collect(),
                _ => vec![],
            },
            Some("content_block_delta") => {
                let Some(id) = self.streaming.clone() else {
                    return vec![];
                };
                let delta = event.get("delta").unwrap_or(&Value::Null);
                match s(delta, "type") {
                    Some("text_delta") => {
                        self.streamed_text.insert(id.clone());
                        vec![K::MessageChunk {
                            message_id: id,
                            role: "assistant".into(),
                            text: s(delta, "text").unwrap_or_default().to_string(),
                        }]
                    }
                    Some("thinking_delta") => {
                        self.streamed_thought.insert(id.clone());
                        vec![K::ThoughtChunk {
                            id: format!("{id}.thinking"),
                            text: s(delta, "thinking").unwrap_or_default().to_string(),
                            summary: false,
                        }]
                    }
                    _ => vec![],
                }
            }
            _ => vec![],
        }
    }

    fn assistant(&mut self, message: &Value) -> Vec<SessionUpdateKind> {
        use SessionUpdateKind as K;
        let id = message
            .pointer("/message/id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let blocks = message
            .pointer("/message/content")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut updates = Vec::new();
        if let Some(usage) = message.pointer("/message/usage") {
            updates.extend(self.observe_call(&id, usage));
        }
        for block in &blocks {
            match s(block, "type") {
                Some("text") => {
                    let text = s(block, "text").unwrap_or_default();
                    if !self.streamed_text.contains(&id) {
                        updates.push(K::MessageChunk {
                            message_id: id.clone(),
                            role: "assistant".into(),
                            text: text.into(),
                        });
                    }
                    let full = self.completed_text.entry(id.clone()).or_default();
                    full.push_str(text);
                    updates.push(K::MessageCompleted {
                        message_id: id.clone(),
                        text: Some(full.clone()),
                    });
                }
                Some("thinking") => {
                    if !self.streamed_thought.contains(&id) {
                        updates.push(K::ThoughtChunk {
                            id: format!("{id}.thinking"),
                            text: s(block, "thinking").unwrap_or_default().into(),
                            summary: false,
                        });
                    }
                }
                Some("redacted_thinking") => {}
                Some("tool_use") | Some("server_tool_use") => {
                    let tool_id = s(block, "id").unwrap_or_default().to_string();
                    let name = s(block, "name").unwrap_or_default();
                    let input = block.get("input").cloned().unwrap_or(Value::Null);
                    if name == "TodoWrite" {
                        self.todo_tools.insert(tool_id);
                        updates.push(K::Plan {
                            entries: plan_from_todos(&input),
                        });
                    } else {
                        updates.push(K::ToolCall {
                            id: tool_id,
                            kind: tool_kind(name),
                            title: tool_title(name, &input),
                            input,
                        });
                    }
                }
                Some(kind) => updates.push(unknown(&format!("assistant/{kind}"), block)),
                None => {}
            }
        }
        updates
    }

    /// One API call's usage, from its assistant messages or its stream
    /// events. A call repeats its usage across several messages and a
    /// `message_delta` may carry only the output count, so each count keeps
    /// its largest value. The running total goes out when a count moved.
    fn observe_call(&mut self, id: &str, usage: &Value) -> Option<SessionUpdateKind> {
        let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
        let input = count("input_tokens")
            + count("cache_read_input_tokens")
            + count("cache_creation_input_tokens");
        let call = (
            input,
            count("output_tokens"),
            count("cache_read_input_tokens"),
        );
        if input + call.1 == 0 {
            return None;
        }
        let seen = self.turn_calls.entry(id.to_string()).or_default();
        let merged = (seen.0.max(call.0), seen.1.max(call.1), seen.2.max(call.2));
        if merged == *seen {
            return None;
        }
        *seen = merged;
        self.last_context = Some(merged.0 + merged.1);
        Some(self.running_usage())
    }

    fn turn_calls_total(&self) -> (u64, u64, u64) {
        self.turn_calls
            .values()
            .fold((0, 0, 0), |a, c| (a.0 + c.0, a.1 + c.1, a.2 + c.2))
    }

    /// Earlier turns' totals plus this turn's calls so far.
    fn running_usage(&self) -> SessionUpdateKind {
        let turn = self.turn_calls_total();
        SessionUpdateKind::Usage {
            context_used: self.last_context,
            context_limit: None,
            input_tokens: Some(self.input_tokens + turn.0),
            output_tokens: Some(self.output_tokens + turn.1),
            cached_input_tokens: Some(self.cached_input_tokens + turn.2),
        }
    }

    fn user(&mut self, message: &Value) -> Vec<SessionUpdateKind> {
        let blocks = message
            .pointer("/message/content")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        blocks
            .iter()
            .filter(|block| s(block, "type") == Some("tool_result"))
            .filter_map(|block| {
                let id = s(block, "tool_use_id")?.to_string();
                if self.todo_tools.contains(&id) {
                    return None;
                }
                let failed = block
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                Some(SessionUpdateKind::ToolCallUpdate {
                    id,
                    status: if failed {
                        ToolStatus::Failed
                    } else {
                        ToolStatus::Completed
                    },
                    output_delta: None,
                    result: Some(
                        json!({"output": text_of(block.get("content").unwrap_or(&Value::Null))}),
                    ),
                })
            })
            .collect()
    }

    fn result(&mut self, message: &Value) -> (Vec<SessionUpdateKind>, Option<ClaudeSignal>) {
        let usage = message.get("usage").unwrap_or(&Value::Null);
        let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
        let reported = (
            count("input_tokens")
                + count("cache_read_input_tokens")
                + count("cache_creation_input_tokens"),
            count("output_tokens"),
            count("cache_read_input_tokens"),
        );
        // The result's usage is the turn's; without one, what its calls said.
        let turn = if reported.0 + reported.1 > 0 {
            reported
        } else {
            self.turn_calls_total()
        };
        self.turn_calls.clear();
        self.input_tokens += turn.0;
        self.output_tokens += turn.1;
        self.cached_input_tokens += turn.2;
        let failed = message
            .get("is_error")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            // B1-7: a result that does not say it succeeded did not.
            || s(message, "subtype") != Some("success");
        let error = failed.then(|| {
            message
                .get("errors")
                .and_then(Value::as_array)
                .map(|errors| {
                    errors
                        .iter()
                        .map(|e| {
                            e.as_str()
                                .map(str::to_string)
                                .unwrap_or_else(|| e.to_string())
                        })
                        .collect::<Vec<_>>()
                        .join("；")
                })
                .filter(|text| !text.is_empty())
                // Without a subtype the text is the reply, not an error.
                .or_else(|| {
                    s(message, "subtype")
                        .and(s(message, "result"))
                        .map(str::to_string)
                })
                .unwrap_or_else(|| match s(message, "subtype") {
                    Some(subtype) => format!("Claude 这一轮失败了（{subtype}）"),
                    None => "Claude 结束这一轮时没有说结果（缺少 subtype），按失败记".to_string(),
                })
        });
        self.streaming = None;
        (
            vec![SessionUpdateKind::Usage {
                context_used: self.last_context,
                context_limit: None,
                input_tokens: Some(self.input_tokens),
                output_tokens: Some(self.output_tokens),
                cached_input_tokens: Some(self.cached_input_tokens),
            }],
            Some(ClaudeSignal::TurnResult { failed, error }),
        )
    }
}

/// `can_use_tool` → the card the user answers. "Always allow in this session"
/// is offered only when Claude suggested rules to add (N5 D2).
pub fn map_permission_request(request_id: &str, request: &Value) -> SessionUpdateKind {
    let tool = s(request, "tool_name").unwrap_or("工具");
    let input = request.get("input").unwrap_or(&Value::Null);
    let summary = s(request, "title")
        .or_else(|| (tool == "Bash").then(|| s(input, "command")).flatten())
        .or_else(|| s(request, "description"))
        .map(str::to_string)
        .unwrap_or_else(|| tool_title(tool, input));
    let suggested = request
        .get("permission_suggestions")
        .and_then(Value::as_array)
        .is_some_and(|s| !s.is_empty());
    let mut options = vec!["allowOnce".to_string()];
    if suggested {
        options.push("allowForSession".into());
    }
    options.push("deny".into());
    SessionUpdateKind::PermissionRequest {
        id: request_id.to_string(),
        tool_call_id: s(request, "tool_use_id").map(str::to_string),
        kind: tool.to_string(),
        summary,
        options,
        subagent: None,
    }
}

/// The user's choice, as Claude's `can_use_tool` response.
pub fn permission_response(request: &Value, decision: &Decision) -> Value {
    let input = request.get("input").cloned().unwrap_or_else(|| json!({}));
    match decision {
        Decision::AllowOnce => json!({"behavior": "allow", "updatedInput": input}),
        Decision::AllowForSession => {
            let updates: Vec<Value> = request
                .get("permission_suggestions")
                .and_then(Value::as_array)
                .map(|suggestions| {
                    suggestions
                        .iter()
                        .map(|suggestion| {
                            let mut suggestion = suggestion.clone();
                            if let Some(object) = suggestion.as_object_mut() {
                                object.insert("destination".into(), json!("session"));
                            }
                            suggestion
                        })
                        .collect()
                })
                .unwrap_or_default();
            if updates.is_empty() {
                json!({"behavior": "allow", "updatedInput": input})
            } else {
                json!({"behavior": "allow", "updatedInput": input, "updatedPermissions": updates})
            }
        }
        Decision::Deny { reason } => json!({
            "behavior": "deny",
            "message": reason.clone().filter(|r| !r.trim().is_empty()).unwrap_or_else(|| "用户拒绝了这一步".into()),
        }),
    }
}

/// Aeroric permission tier → Claude permission mode (start flag and `set_permission_mode`).
pub fn claude_permission_mode(permission: &str) -> &'static str {
    match permission {
        "full_access" => "bypassPermissions",
        "auto_edit" => "acceptEdits",
        // B4′: the clarification turn reads, it does not write.
        "plan" => "plan",
        _ => "default",
    }
}

/// `claude --version` (`2.1.299 (Claude Code)`) → new enough for the structured driver?
pub fn version_supported(output: &str) -> Result<(), String> {
    at_least(output, (2, 1, 0), "原生会话需要", "")
}

/// The same for a session that is given hooks: `--include-hook-events` is there
/// from 2.1.89, and an older one stops at a flag it does not know.
pub fn hooks_supported(output: &str) -> Result<(), String> {
    version_supported(output)?;
    let or = "，或在“扩展”里停用这些 Hook";
    at_least(output, (2, 1, 89), "带 Hook 的会话需要", or)
}

fn at_least(output: &str, minimum: (u64, u64, u64), what: &str, or: &str) -> Result<(), String> {
    let version = output
        .split_whitespace()
        .find(|word| word.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .ok_or_else(|| format!("无法识别 Claude Code 版本：{}", output.trim()))?;
    let mut parts = version.split('.').map(|p| {
        p.trim_matches(|c: char| !c.is_ascii_digit())
            .parse::<u64>()
            .unwrap_or(0)
    });
    let mut part = || parts.next().unwrap_or(0);
    let found = (part(), part(), part());
    if found >= minimum {
        Ok(())
    } else {
        let (major, minor, patch) = minimum;
        Err(format!(
            "Claude Code {version} 太旧，{what} {major}.{minor}.{patch} 或更新版本，请升级 Claude Code{or}"
        ))
    }
}

#[cfg(test)]
#[path = "map_tests.rs"]
mod tests;
