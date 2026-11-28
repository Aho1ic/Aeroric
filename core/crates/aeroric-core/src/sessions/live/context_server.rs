//! B4′ (2026-10-30): the Aeroric context MCP server each structured session
//! gets — `aeroric-cli mcp-context`, which calls back into the host with a
//! token that names one task and lasts as long as that task's session.
//!
//! Injected per start (Claude `--mcp-config`, Codex `thread/start` config),
//! never written into a shared config file, so two tasks cannot read each
//! other's context through it.

use std::collections::HashMap;

use parking_lot::Mutex;

/// The environment variable the server reads its token from (never argv).
pub const TOKEN_ENV: &str = "AERORIC_CONTEXT_TOKEN";
/// The server's name in the agent's MCP list.
pub const SERVER_NAME: &str = "aeroric_context";
/// H2 (2026-11-20): for a harness with neither MCP nor a system layer,
/// where `aeroric-cli` is and which data folder it serves, so the built-in
/// skill `aeroric` can call `"$AERORIC_CLI" --data-dir "$AERORIC_DATA_DIR" ctx`.
pub const CLI_ENV: &str = "AERORIC_CLI";
pub const DATA_DIR_ENV: &str = "AERORIC_DATA_DIR";
/// C8 real-harness evaluation (2026-11-27): a test host started with this
/// set to a folder runs the trigger evaluation — every session is offered
/// every tool family, and its context server records each call in
/// `<folder>/<task id>.jsonl` instead of running it. Never set by the App.
pub const TOOL_EVAL_DIR_ENV: &str = "AERORIC_TOOL_EVAL_DIR";
/// The file a session's context server records its calls in (set by the
/// host from [`TOOL_EVAL_DIR_ENV`]).
pub const TOOL_EVAL_LOG_ENV: &str = "AERORIC_TOOL_EVAL_LOG";
/// H8 on a real harness: a JSON file (tool name → description) whose
/// descriptions a test host's sessions are offered instead; the host passes
/// it on to the context server.
pub const TOOL_EVAL_DESCRIPTIONS_ENV: &str = "AERORIC_TOOL_EVAL_DESCRIPTIONS";

/// The evaluation folder, when this host is a test host.
pub fn tool_eval_dir() -> Option<std::path::PathBuf> {
    std::env::var_os(TOOL_EVAL_DIR_ENV)
        .filter(|dir| !dir.is_empty())
        .map(Into::into)
}

/// How to start the context server for one session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextServer {
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl ContextServer {
    /// H2: the environment a shell-only harness gets instead of the server:
    /// the command, its data folder and the token, never in argv.
    pub fn shell_env(&self) -> Vec<(String, String)> {
        let data_dir = self
            .args
            .iter()
            .position(|a| a == "--data-dir")
            .and_then(|at| self.args.get(at + 1))
            .cloned()
            .unwrap_or_default();
        let mut env = vec![
            (CLI_ENV.to_string(), self.command.clone()),
            (DATA_DIR_ENV.to_string(), data_dir),
        ];
        env.extend(self.env.iter().cloned());
        env
    }

    /// One MCP server entry, as both Claude's `mcpServers` and Codex's
    /// `mcp_servers` take it.
    pub fn entry(&self) -> serde_json::Value {
        let env: serde_json::Map<String, serde_json::Value> = self
            .env
            .iter()
            .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
            .collect();
        serde_json::json!({"command": self.command, "args": self.args, "env": env})
    }
}

/// Tokens by task: one live token per task, revoked when its session closes
/// or a new one is issued.
#[derive(Default)]
pub struct ContextTokens {
    inner: Mutex<Tokens>,
}

#[derive(Default)]
struct Tokens {
    by_token: HashMap<String, (String, String)>,
    /// The task's live token and when it was issued (E15 step 2).
    by_task: HashMap<String, (String, u64)>,
}

impl ContextTokens {
    /// A fresh token for `task_id` in `project_id`; the task's old one stops working.
    pub fn issue(&self, task_id: &str, project_id: &str) -> String {
        let token = uuid::Uuid::new_v4().simple().to_string();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let mut t = self.inner.lock();
        if let Some((old, _)) = t.by_task.insert(task_id.to_string(), (token.clone(), now)) {
            t.by_token.remove(&old);
        }
        t.by_token
            .insert(token.clone(), (task_id.to_string(), project_id.to_string()));
        token
    }

    /// `(task_id, project_id)` for a live token.
    pub fn resolve(&self, token: &str) -> Option<(String, String)> {
        self.inner.lock().by_token.get(token).cloned()
    }

    pub fn revoke(&self, task_id: &str) {
        let mut t = self.inner.lock();
        if let Some((old, _)) = t.by_task.remove(task_id) {
            t.by_token.remove(&old);
        }
    }

    /// E15 step 2: the task's live token and when it was issued.
    pub fn issued(&self, task_id: &str) -> Option<(String, u64)> {
        self.inner.lock().by_task.get(task_id).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_token_retires_the_old_one_and_revoke_ends_it() {
        let tokens = ContextTokens::default();
        let first = tokens.issue("t1", "p1");
        assert_eq!(tokens.resolve(&first), Some(("t1".into(), "p1".into())));
        let second = tokens.issue("t1", "p1");
        assert_eq!(tokens.resolve(&first), None);
        assert!(tokens.resolve(&second).is_some());
        tokens.revoke("t1");
        assert_eq!(tokens.resolve(&second), None);
        assert_eq!(tokens.resolve("made-up"), None);
    }

    #[test]
    fn the_entry_carries_the_token_in_env_not_args() {
        let server = ContextServer {
            command: "/a/aeroric-cli".into(),
            args: vec!["--data-dir".into(), "/d".into(), "mcp-context".into()],
            env: vec![(TOKEN_ENV.into(), "secret".into())],
        };
        let entry = server.entry();
        assert_eq!(entry["env"][TOKEN_ENV], "secret");
        assert!(!entry["args"].to_string().contains("secret"));
    }

    /// H2: a shell-only harness gets the command, the data folder and the
    /// token as environment, nothing in argv.
    #[test]
    fn a_shell_harness_gets_the_command_its_folder_and_the_token() {
        let server = ContextServer {
            command: "/a/aeroric-cli".into(),
            args: vec!["--data-dir".into(), "/d".into(), "mcp-context".into()],
            env: vec![(TOKEN_ENV.into(), "secret".into())],
        };
        assert_eq!(
            server.shell_env(),
            vec![
                (CLI_ENV.to_string(), "/a/aeroric-cli".to_string()),
                (DATA_DIR_ENV.to_string(), "/d".to_string()),
                (TOKEN_ENV.to_string(), "secret".to_string()),
            ]
        );
    }
}
