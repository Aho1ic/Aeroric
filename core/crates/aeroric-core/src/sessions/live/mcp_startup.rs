//! E15 (2026-11-21): which MCP server of a session did not come up, how,
//! and after how long — said in the session instead of a bare timeout.
//!
//! Two harnesses report their MCP servers' start:
//! - Codex: `mcpServer/startupStatus/updated` `{name, status, error?,
//!   failureReason?}` per server, `starting` → `ready` | `failed` |
//!   `cancelled` (snapshots in `contracts/codex/`);
//! - Claude: `system/init` carries `mcp_servers: [{name, status}]`,
//!   `connected` | `pending` | `failed` | `needs-auth`, on every turn, and in
//!   `mcp_server_errors: [{name, type, message}]` the ones it left out.
//!
//! Neither says which step (start, `initialize`, `tools/list`) a failure
//! was in, beyond Codex's error text; that text is quoted, its keys masked.
//!
//! A server of the packs that is reached by URL is the exception: Codex says of
//! one that refused our key what it says of one that wants a login, and tells
//! the user to run a command that does not help. [`GivenUrls`] knows which it is.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use aeroric_protocol::packs::PackServer;
use serde_json::Value;

use super::context_server::SERVER_NAME;
use super::update::SessionUpdateKind;
use crate::extensions::secret_text;

/// A start this slow is said even when it succeeded: the turn waited on it.
pub const SLOW_START: Duration = Duration::from_secs(5);

/// "Aeroric Context 工具（aeroric_context）" for our own server, the name
/// otherwise.
pub fn label(name: &str) -> String {
    if name == SERVER_NAME {
        format!("Aeroric Context 工具（{name}）")
    } else {
        name.to_string()
    }
}

/// What a failed start costs, for our own server: the tools it carries.
fn consequence(name: &str) -> &'static str {
    if name == SERVER_NAME {
        "；这一轮用不了记忆、委派、黑板等 Aeroric 工具"
    } else {
        ""
    }
}

fn notice(level: &str, message: String) -> SessionUpdateKind {
    SessionUpdateKind::Notice {
        level: level.into(),
        message,
    }
}

fn seconds(elapsed: Duration) -> String {
    let tenths = elapsed.as_millis() / 100;
    if tenths.is_multiple_of(10) {
        format!("{} 秒", tenths / 10)
    } else {
        format!("{}.{} 秒", tenths / 10, tenths % 10)
    }
}

/// The packs' servers reached by URL that a session was given: for each name,
/// what of its request headers must not be shown; empty when it has none.
#[derive(Clone, Default)]
pub struct GivenUrls(HashMap<String, Vec<String>>);

const REFUSED: &str = "没有接受填的请求头";
const WANTS_LOGIN: &str = "要网页登录，暂不支持；有密钥就填到它的请求头里";

impl GivenUrls {
    pub fn of(servers: &[PackServer]) -> Self {
        let by_url = servers.iter().filter(|server| server.url.is_some());
        let hidden = |server: &PackServer| {
            let secrets = secret_text::secrets_in_headers(&server.headers);
            (server.name.clone(), secrets.into_iter().collect())
        };
        Self(by_url.map(hidden).collect())
    }

    /// Why one of them that did not let the harness in did not; `None` for any
    /// other server.
    fn not_let_in(&self, name: &str) -> Option<&'static str> {
        let secrets = self.0.get(name)?;
        Some(if secrets.is_empty() {
            WANTS_LOGIN
        } else {
            REFUSED
        })
    }

    /// `text` from the harness with the keys masked: these servers', and those
    /// in a URL it quotes.
    pub fn masked(&self, text: &str) -> String {
        let secrets: Vec<String> = self.0.values().flatten().cloned().collect();
        secret_text::mask_said(text, &secrets)
    }
}

/// Codex's words for a server that did not let it in
/// (`codex-mcp/src/connection_manager/startup.rs`; the last two when the
/// server named no way to log in).
fn not_let_in(error: &str) -> bool {
    [
        "is not logged in",
        "does not support OAuth",
        "HTTP 401",
        "HTTP 403",
    ]
    .iter()
    .any(|said| error.contains(said))
}

/// Codex's per-server start, timed from its `starting`. Each outcome is
/// said once per start; a server that starts again is timed afresh.
#[derive(Default)]
pub struct CodexStartups {
    started: HashMap<String, Instant>,
    pub given: GivenUrls,
}

impl CodexStartups {
    /// The notice for one `mcpServer/startupStatus/updated`, if any.
    pub fn observe(&mut self, params: &Value, now: Instant) -> Option<SessionUpdateKind> {
        let name = params.get("name").and_then(Value::as_str)?;
        let status = params.get("status").and_then(Value::as_str)?;
        if status == "starting" {
            self.started.insert(name.to_string(), now);
            return None;
        }
        let elapsed = self
            .started
            .remove(name)
            .map(|at| now.saturating_duration_since(at));
        let after = elapsed
            .map(|e| format!("（启动 {}后）", seconds(e)))
            .unwrap_or_default();
        let who = label(name);
        match status {
            "ready" => elapsed.filter(|e| *e >= SLOW_START).map(|e| {
                notice(
                    "info",
                    format!("MCP 服务 {who} 用了 {}才准备好", seconds(e)),
                )
            }),
            "failed" => {
                let reauth = params.get("failureReason").and_then(Value::as_str)
                    == Some("reauthenticationRequired");
                let error = params
                    .get("error")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|e| !e.is_empty());
                let ours = (reauth || error.is_some_and(not_let_in))
                    .then(|| self.given.not_let_in(name))
                    .flatten();
                let error = error.map(|error| self.given.masked(error));
                let why = match (ours, reauth, error) {
                    (Some(why), _, _) => format!("：{why}"),
                    (None, true, Some(error)) => format!("：需要重新登录这个服务（{error}）"),
                    (None, true, None) => "：需要重新登录这个服务".to_string(),
                    (None, false, Some(error)) => format!("：{error}"),
                    (None, false, None) => "，Codex 没有给出原因".to_string(),
                };
                Some(notice(
                    "error",
                    format!("MCP 服务 {who} 没起来{after}{why}{}", consequence(name)),
                ))
            }
            "cancelled" => Some(notice(
                "warning",
                format!("MCP 服务 {who} 的启动被取消了{after}{}", consequence(name)),
            )),
            _ => None,
        }
    }
}

/// Claude's `mcp_servers` and `mcp_server_errors` from each `system/init`: a
/// server that failed, needs a login or was left out is said once per session,
/// again only after it connected.
#[derive(Default)]
pub struct ClaudeStartups {
    said: HashSet<(String, String)>,
    pub given: GivenUrls,
}

impl ClaudeStartups {
    pub fn observe(&mut self, init: &Value) -> Vec<SessionUpdateKind> {
        let listed = |key: &str| {
            let list = init.get(key).and_then(Value::as_array);
            list.map(Vec::as_slice).unwrap_or_default()
        };
        let mut out = Vec::new();
        for server in listed("mcp_servers") {
            let (Some(name), Some(status)) = (
                server.get("name").and_then(Value::as_str),
                server.get("status").and_then(Value::as_str),
            ) else {
                continue;
            };
            if status == "connected" {
                self.said.retain(|(said, _)| said != name);
                continue;
            }
            let ours = self.given.not_let_in(name);
            let (level, what) = match (status, ours) {
                // Claude says the same of a key the server refused and of a
                // server it cannot reach.
                ("failed", Some(REFUSED)) => (
                    "error",
                    format!("没连上，可能是{REFUSED}（Claude 只报告 failed）"),
                ),
                ("failed", _) => ("error", "没连上（Claude 报告 failed）".to_string()),
                ("needs-auth", Some(why)) => (
                    "warning",
                    format!("没连上：{why}（Claude 报告 needs-auth）"),
                ),
                ("needs-auth", None) => (
                    "warning",
                    "需要先登录（Claude 报告 needs-auth）".to_string(),
                ),
                _ => continue,
            };
            if self.said.insert((name.to_string(), status.to_string())) {
                out.push(notice(
                    level,
                    format!("MCP 服务 {} {what}{}", label(name), consequence(name)),
                ));
            }
        }
        for skipped in listed("mcp_server_errors") {
            let text = |key: &str| {
                let text = skipped.get(key).and_then(Value::as_str);
                text.map(str::trim).filter(|text| !text.is_empty())
            };
            let Some(name) = text("name") else { continue };
            let kind = text("type").unwrap_or("skipped");
            if self.said.insert((name.to_string(), kind.to_string())) {
                let why = self.given.masked(text("message").unwrap_or(kind));
                out.push(notice(
                    "error",
                    format!(
                        "MCP 服务 {} 被 Claude 跳过了：{why}{}",
                        label(name),
                        consequence(name)
                    ),
                ));
            }
        }
        out
    }
}

#[cfg(test)]
#[path = "mcp_startup_tests.rs"]
mod tests;
