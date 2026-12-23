//! 2026-12-23: a hook that did not run through, or that refused something, said
//! in the session. Neither CLI stops the turn over a failed hook, and nothing
//! else here would tell the user. The user's own hooks and a project's count
//! too. One that ran and let things be says nothing.
//!
//! - Claude: `system/hook_response` `{hook_event, stdout, stderr, exit_code?,
//!   outcome}`, sent for every event once it is started with
//!   `--include-hook-events` (without it for `SessionStart` alone);
//! - Codex: `hook/completed` `{run: {eventName, displayOrder, sourcePath, status,
//!   entries}}`.
//!
//! Neither says which command it was. Codex says where the hook is written and
//! its place there; its `id` will not do, for the tool call is part of it.
//! Claude has nothing of the kind, so there the same end with the same last line
//! counts as the same hook, and a moment is spoken of three times at most.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::update::SessionUpdateKind;
use crate::extensions::pack_hooks::{last_line, moment};

const MOST_PER_MOMENT: usize = 3;

/// What was already said in this session.
#[derive(Default)]
pub struct HookNotices {
    said: HashSet<String>,
    claude: HashMap<String, usize>,
}

/// How a run ended that is worth a word.
enum End {
    Refused,
    /// With what is known of why.
    Failed(Option<String>),
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Exit code 2 is Claude's way to refuse, but only where there is something to
/// refuse; elsewhere it is a failure as any other. A hook with `asyncRewake`
/// wakes the model with it after the turn, and nothing in the message tells the
/// two apart: what is said of a stop has to be true of both.
fn can_refuse(event: &str) -> bool {
    matches!(
        event,
        "PreToolUse" | "PostToolUse" | "UserPromptSubmit" | "PreCompact" | "Stop" | "SubagentStop"
    )
}

fn notice(event: &str, end: &End, line: Option<&str>) -> SessionUpdateKind {
    let how = match end {
        End::Failed(Some(why)) => format!("没跑成（{why}）"),
        End::Failed(None) => "没跑成".into(),
        End::Refused => match event.to_ascii_lowercase().as_str() {
            "userpromptsubmit" => "拦下了这条消息",
            "precompact" => "拦下了压缩",
            "stop" | "subagentstop" => "要它接着做",
            "posttooluse" => "不同意这一步的结果",
            _ => "拦下了这一步",
        }
        .into(),
    };
    let line = line.map(|line| format!("：{line}")).unwrap_or_default();
    SessionUpdateKind::Notice {
        level: "warning".into(),
        message: format!("“{}”的 Hook {how}{line}", moment(event)),
    }
}

/// The reason in the JSON of a hook that ran well and said no; `None` when it
/// did not.
fn refusal(stdout: &str) -> Option<String> {
    let said: Value = serde_json::from_str(stdout.trim()).ok()?;
    let at = |path: &str| said.pointer(path).and_then(Value::as_str);
    let no = at("/hookSpecificOutput/permissionDecision") == Some("deny")
        || at("/hookSpecificOutput/decision/behavior") == Some("deny")
        || at("/decision") == Some("block");
    let reason = at("/hookSpecificOutput/permissionDecisionReason")
        .or_else(|| at("/hookSpecificOutput/decision/message"))
        .or_else(|| at("/reason"));
    no.then(|| reason.unwrap_or_default().to_string())
}

impl HookNotices {
    /// The notice for one of Claude's `hook_response` messages, if any.
    pub fn claude(&mut self, message: &Value) -> Option<SessionUpdateKind> {
        let event = text(message, "hook_event");
        let code = message.get("exit_code").and_then(Value::as_i64);
        let written = || {
            let places = ["stderr", "stdout", "output"];
            places.iter().find_map(|at| last_line(text(message, at)))
        };
        let (end, line) = match text(message, "outcome") {
            "error" if code == Some(2) && can_refuse(event) => (End::Refused, written()),
            "error" => (
                End::Failed(code.map(|code| format!("退出码 {code}"))),
                written(),
            ),
            // Claude does not say which of the two it was.
            "cancelled" => (End::Failed(Some("超时，或被停止".into())), written()),
            "success" => (End::Refused, last_line(&refusal(text(message, "stdout"))?)),
            _ => return None,
        };
        let said = notice(event, &end, line.as_deref());
        let count = self.claude.entry(event.to_string()).or_default();
        if *count == MOST_PER_MOMENT || !self.said.insert(format!("{said:?}")) {
            return None;
        }
        *count += 1;
        Some(said)
    }

    /// The notice for the `run` of one of Codex's `hook/completed`, if any.
    pub fn codex(&mut self, run: &Value) -> Option<SessionUpdateKind> {
        let event = text(run, "eventName");
        let entries = run.get("entries").and_then(Value::as_array);
        let last = entries.and_then(|entries| entries.last());
        let line = last.map(|entry| text(entry, "text")).unwrap_or_default();
        let (end, line) = match text(run, "status") {
            "blocked" => (End::Refused, last_line(line)),
            "failed" => {
                // Codex's own words for the two usual ends; it does not pass on
                // what the command wrote.
                let code = line.strip_prefix("hook exited with code ");
                let limit = line.strip_prefix("hook timed out after ");
                match (code, limit.map(|limit| limit.trim_end_matches('s'))) {
                    (Some(code), _) => (End::Failed(Some(format!("退出码 {code}"))), None),
                    (_, Some(limit)) => (End::Failed(Some(format!("超过 {limit} 秒"))), None),
                    _ => (End::Failed(None), last_line(line)),
                }
            }
            _ => return None,
        };
        let order = run.get("displayOrder").and_then(Value::as_i64);
        let hook = format!("{event}:{order:?}:{}", text(run, "sourcePath"));
        self.said
            .insert(hook)
            .then(|| notice(event, &end, line.as_deref()))
    }
}

#[cfg(test)]
#[path = "hook_notices_tests.rs"]
mod tests;
