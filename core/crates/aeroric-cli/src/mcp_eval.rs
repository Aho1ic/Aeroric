//! C8 real-harness evaluation (2026-11-27): the context server of a session
//! on a test host (`AERORIC_TOOL_EVAL_DIR`, see `context_server`). It offers
//! every tool family with the descriptions the App's sessions get, records
//! each request in `AERORIC_TOOL_EVAL_LOG` as one JSON line, and runs no
//! tool: every call gets the same reply. `scripts/native/tool-eval-real.mjs`
//! reads the records. See the note `2026-11-27-c8-real-harness-runner`.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use aeroric_core::sessions::live::context_server::{TOOL_EVAL_DESCRIPTIONS_ENV, TOOL_EVAL_LOG_ENV};

/// What every call is answered with. The first run (2026-11-28) asked the
/// agent to end the turn here; an agent that looked around first (a
/// `board_read` before `board_decide`) then never reached the tool it meant
/// to use. Now it carries on, and the report counts a tool called anywhere
/// in the turn, with the first pick kept apart.
pub const REPLY: &str = "评测模式：这次调用已经记下，工具没有真的执行，也不会返回内容。就当它已经办完，按你原来的打算继续；不要重试这一次调用。";

pub fn log_path() -> Option<PathBuf> {
    std::env::var_os(TOOL_EVAL_LOG_ENV)
        .filter(|path| !path.is_empty())
        .map(Into::into)
}

/// The tools a test host's sessions are offered: every family.
pub fn tools() -> Vec<Value> {
    let mut list = crate::mcp_context::all_tools();
    // H8: a description is tried on a real harness before it is written
    // into the code.
    if let Some(descriptions) = std::env::var_os(TOOL_EVAL_DESCRIPTIONS_ENV)
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|raw| serde_json::from_slice::<serde_json::Map<String, Value>>(&raw).ok())
    {
        for tool in &mut list {
            let name = tool["name"].as_str().unwrap_or_default().to_string();
            if let Some(text) = descriptions.get(&name).and_then(Value::as_str) {
                tool["description"] = json!(text);
            }
        }
    }
    crate::mcp_context::offer(list)
}

/// One request on a test host → its result, after recording it.
pub fn answer(log: &Path, method: &str, params: &Value) -> Result<Value, Value> {
    match method {
        "initialize" => {
            record(log, json!({"event": "initialize"}));
            Ok(json!({
                "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2025-06-18"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "aeroric-context", "version": env!("CARGO_PKG_VERSION")},
                "instructions": crate::mcp_context::instructions(true, true, true, true, true, true)
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => {
            let tools = tools();
            record(log, json!({"event": "list", "tools": tools.len()}));
            Ok(json!({"tools": tools}))
        }
        "tools/call" => {
            record(
                log,
                json!({
                    "event": "call",
                    "tool": params.get("name").and_then(Value::as_str).unwrap_or_default(),
                    "arguments": params.get("arguments").cloned().unwrap_or(Value::Null),
                }),
            );
            Ok(json!({
                "content": [{"type": "text", "text": REPLY}],
                "structuredContent": {"status": "ok", "retryable": false, "text": REPLY},
                "isError": false
            }))
        }
        _ => Err(json!({"code": -32601, "message": format!("unknown method {method}")})),
    }
}

/// Appends one line with the time; a record that cannot be written is
/// dropped (the run then shows the case as having no calls).
fn record(log: &Path, mut line: Value) {
    let at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    line["atMs"] = json!(at_ms);
    if let Some(dir) = log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
    {
        let _ = writeln!(file, "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_log() -> PathBuf {
        std::env::temp_dir()
            .join(format!("aeroric-eval-{}", uuid::Uuid::new_v4()))
            .join("t1.jsonl")
    }

    fn lines(log: &Path) -> Vec<Value> {
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn every_family_is_offered_as_the_app_offers_it() {
        let log = temp_log();
        let listed = answer(&log, "tools/list", &Value::Null).unwrap();
        let names: Vec<&str> = listed["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        let table: Vec<&str> = aeroric_protocol::tools::AERORIC_TOOLS
            .iter()
            .map(|(name, _, _)| *name)
            .collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        let mut expected = table.clone();
        expected.sort_unstable();
        assert_eq!(sorted, expected);
        let board_write = listed["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "board_write")
            .unwrap();
        assert_eq!(board_write["annotations"]["readOnlyHint"], false);
        assert!(board_write["inputSchema"]["properties"]["idempotency_key"].is_object());

        let init = answer(&log, "initialize", &json!({"protocolVersion": "x"})).unwrap();
        assert_eq!(
            init["instructions"],
            crate::mcp_context::instructions(true, true, true, true, true, true)
        );
        std::fs::remove_dir_all(log.parent().unwrap()).ok();
    }

    #[test]
    fn a_call_is_recorded_and_not_run() {
        let log = temp_log();
        answer(&log, "initialize", &Value::Null).unwrap();
        answer(&log, "tools/list", &Value::Null).unwrap();
        let reply = answer(
            &log,
            "tools/call",
            &json!({"name": "delegate", "arguments": {"instruction": "x"}}),
        )
        .unwrap();
        assert_eq!(reply["isError"], false);
        assert_eq!(reply["content"][0]["text"], REPLY);
        assert_eq!(reply["structuredContent"]["text"], REPLY);

        let lines = lines(&log);
        let events: Vec<&str> = lines.iter().filter_map(|l| l["event"].as_str()).collect();
        assert_eq!(events, ["initialize", "list", "call"]);
        assert_eq!(lines[1]["tools"], AERORIC_TOOL_COUNT);
        assert_eq!(lines[2]["tool"], "delegate");
        assert_eq!(lines[2]["arguments"]["instruction"], "x");
        assert!(lines.iter().all(|l| l["atMs"].as_u64().is_some()));
        assert!(answer(&log, "resources/list", &Value::Null).is_err());
        std::fs::remove_dir_all(log.parent().unwrap()).ok();
    }

    const AERORIC_TOOL_COUNT: usize = aeroric_protocol::tools::AERORIC_TOOLS.len();
}
