use std::io::{BufRead, BufReader, Read, Write};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{mpsc, Arc, LazyLock};
use std::time::{Duration, Instant};

use chrono::DateTime;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::settings::{detect_claude_version, get_agent_launch_spec, get_login_shell_path};

const CLAUDE_USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const CLAUDE_BETA_HEADER: &str = "oauth-2025-04-20";
const CLAUDE_TIMEOUT_SECS: u64 = 12;
const CODEX_ATTEMPT_TIMEOUT_SECS: u64 = 10;
/// 目检 1201a: `account/read` waits for ChatGPT's workspace routing; one
/// read took more than 10 s (Codex's own log shows the request, no answer).
/// The handshake keeps 10 s, each call gets this long.
const CODEX_CALL_TIMEOUT_SECS: u64 = 30;
const CLAUDE_429_BACKOFF_SECS: u64 = 300; // 5 分钟

static HTTP_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(CLAUDE_TIMEOUT_SECS))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
});

/// 上次收到 Claude 用量 API 429 的时刻；5 分钟内跳过重试。
static CLAUDE_429_UNTIL: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(|| Mutex::new(None));

// ---------------------------------------------------------------------------
// Persistent Codex app-server RPC client
// ---------------------------------------------------------------------------

/// Holds a live `codex app-server` process.  The process is spawned once and
/// reused across multiple `read_usage_snapshot` calls.  If the process dies
/// it is transparently replaced on the next call.
pub struct CodexRpcClient {
    stdin: ChildStdin,
    rx: mpsc::Receiver<Result<Value, String>>,
    child: std::process::Child,
    next_id: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CodexRpcErrorKind {
    Transport,
    /// No answer in time; the app-server may still be working on it.
    TimedOut,
    Rpc {
        code: Option<i64>,
    },
}

#[derive(Debug)]
struct CodexRpcError {
    kind: CodexRpcErrorKind,
    message: String,
}

impl CodexRpcError {
    fn transport(message: impl Into<String>) -> Self {
        Self {
            kind: CodexRpcErrorKind::Transport,
            message: message.into(),
        }
    }

    fn timed_out(message: impl Into<String>) -> Self {
        Self {
            kind: CodexRpcErrorKind::TimedOut,
            message: message.into(),
        }
    }

    fn rpc(code: Option<i64>, message: impl Into<String>) -> Self {
        Self {
            kind: CodexRpcErrorKind::Rpc { code },
            message: message.into(),
        }
    }

    /// A slow answer keeps the app-server: the next read finds its routing
    /// ready instead of starting over in a new process. One that exited is
    /// dropped by the `is_alive` check before the next read.
    fn invalidates_client(&self) -> bool {
        matches!(self.kind, CodexRpcErrorKind::Transport)
    }

    fn should_retry_with_empty_params(&self) -> bool {
        matches!(self.kind, CodexRpcErrorKind::Rpc { code: Some(-32602) })
    }
}

impl CodexRpcClient {
    /// Spawn a fresh `codex app-server` and complete the JSON-RPC handshake
    /// (`initialize` / `initialized`).
    pub fn spawn() -> Result<Self, String> {
        let shell_path = get_login_shell_path();
        let launch = get_agent_launch_spec("codex");

        let mut cmd = Command::new(&launch.program);
        crate::runtime::subprocess::configure_background_command(&mut cmd);
        cmd.args(&launch.args)
            .arg("app-server")
            .env("PATH", shell_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in &launch.extra_env {
            cmd.env(key, value);
        }
        // This is a silent background helper, not a troubleshooting session.
        // Avoid filling Codex's local diagnostics database with TRACE/DEBUG output.
        cmd.env("RUST_LOG", "error");
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to start Codex app-server: {e}"))?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Codex app-server stdout unavailable".to_string())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "Codex app-server stderr unavailable".to_string())?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Codex app-server stdin unavailable".to_string())?;

        // Background thread: forward stdout lines to the mpsc channel.
        let (tx, rx) = mpsc::channel::<Result<Value, String>>();
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                let msg = match line {
                    Ok(line) => {
                        let trimmed = line.trim().to_string();
                        if trimmed.is_empty() {
                            continue;
                        }
                        serde_json::from_str::<Value>(&trimmed)
                            .map_err(|e| format!("Invalid Codex app-server JSON: {e}"))
                    }
                    Err(e) => Err(format!("Failed reading Codex app-server output: {e}")),
                };
                if tx.send(msg).is_err() {
                    break;
                }
            }
        });

        // Drain stderr so the child never blocks waiting for it to be consumed.
        std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = BufReader::new(stderr).read_to_string(&mut buf);
        });

        // JSON-RPC handshake: initialize → wait → initialized notification.
        //
        // IMPORTANT: perform the handshake before moving `child` into the
        // struct.  If any step fails we must kill the child explicitly —
        // std::process::Child::drop() does *not* kill the process, so a plain
        // `?` would leave an orphan process and two threads blocked on its
        // stdout/stderr pipes.
        let deadline = Instant::now() + Duration::from_secs(CODEX_ATTEMPT_TIMEOUT_SECS);
        let handshake = (|| -> Result<(), String> {
            write_json_line(
                &mut stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": {
                        "clientInfo": { "name": "aeroric", "version": env!("CARGO_PKG_VERSION") },
                        "capabilities": {}
                    }
                }),
            )?;
            wait_for_result(&rx, 1, deadline).map_err(|error| error.message)?;
            write_json_line(
                &mut stdin,
                &json!({ "jsonrpc": "2.0", "method": "initialized" }),
            )
        })();

        if let Err(e) = handshake {
            // Kill the child so the two background threads (stdout reader and
            // stderr drainer) receive EOF and exit cleanly.
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }

        Ok(CodexRpcClient {
            stdin,
            rx,
            child,
            next_id: 2,
        })
    }

    /// `true` while the child process is still running.
    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn alloc_id(&mut self) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Send a JSON-RPC request and return the `result` field of the response.
    fn call(
        &mut self,
        method: &str,
        params: Value,
        deadline: Instant,
    ) -> Result<Value, CodexRpcError> {
        let id = self.alloc_id();
        write_json_line(
            &mut self.stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params
            }),
        )
        .map_err(CodexRpcError::transport)?;
        wait_for_result(&self.rx, id, deadline)
    }
}

impl Drop for CodexRpcClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum UsageSource<T> {
    Available { data: T },
    Unavailable { reason: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageSnapshot {
    pub claude: UsageSource<ClaudeUsageData>,
    pub codex: UsageSource<CodexUsageData>,
    #[serde(rename = "fetchedAt")]
    pub fetched_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageWindow {
    #[serde(rename = "usedPercent")]
    pub used_percent: u8,
    #[serde(rename = "remainingPercent")]
    pub remaining_percent: u8,
    #[serde(rename = "resetAt")]
    pub reset_at: Option<i64>,
    /// R3-3b: the window's length (Codex `windowDurationMins`); without it
    /// how far into the window we are is unknown.
    #[serde(
        rename = "windowMinutes",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub window_minutes: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaudeUsageData {
    #[serde(rename = "fiveHour")]
    pub five_hour: Option<UsageWindow>,
    #[serde(rename = "sevenDay")]
    pub seven_day: Option<UsageWindow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodexUsageData {
    pub email: Option<String>,
    #[serde(rename = "planType")]
    pub plan_type: Option<String>,
    pub primary: Option<UsageWindow>,
    pub secondary: Option<UsageWindow>,
}

// ---------------------------------------------------------------------------
// Tauri command
// ---------------------------------------------------------------------------

/// 订阅用量快照（原 `read_usage_snapshot` 命令体）。
///
/// `codex_rpc` 是注入的**进程句柄槽**：`codex app-server` 的长驻子进程由调用方
/// 持有（宿主 = Tauri state 里的 `TaskManager`，测试 = 一个局部 `Arc`），core 只
/// 负责"没有活客户端就起一个、坏了就丢掉重来"。
pub async fn read_usage_snapshot(
    codex_rpc: Arc<Mutex<Option<CodexRpcClient>>>,
) -> Result<UsageSnapshot, String> {
    // Clone the Arc so it can be moved into the blocking thread.

    let (claude, codex_result) = tokio::join!(
        read_claude_usage(),
        tokio::task::spawn_blocking(move || read_codex_usage_with_client(codex_rpc))
    );
    let codex = match codex_result {
        Ok(data) => data,
        Err(e) => unavailable(format!("Failed to read Codex usage: {e}")),
    };
    Ok(UsageSnapshot {
        claude,
        codex,
        fetched_at: chrono::Utc::now().timestamp(),
    })
}

// ---------------------------------------------------------------------------
// Codex usage — persistent client path
// ---------------------------------------------------------------------------

pub(crate) fn read_codex_usage_with_client(
    codex_rpc: Arc<Mutex<Option<CodexRpcClient>>>,
) -> UsageSource<CodexUsageData> {
    let mut guard = codex_rpc.lock();

    // Drop a dead client so we get a fresh one below.
    if let Some(ref mut c) = *guard {
        if !c.is_alive() {
            *guard = None;
        }
    }

    // Spawn if no live client exists.
    if guard.is_none() {
        match CodexRpcClient::spawn() {
            Ok(c) => {
                *guard = Some(c);
            }
            Err(e) => return unavailable(e),
        }
    }

    let Some(client) = guard.as_mut() else {
        return unavailable("Codex usage client was not available after startup");
    };

    match attempt_codex_usage_calls(client) {
        Ok(data) => UsageSource::Available { data },
        Err(e) => {
            // JSON-RPC application errors (for example expired auth) do not
            // invalidate the healthy app-server transport.
            if e.invalidates_client() {
                *guard = None;
            }
            unavailable(e.message)
        }
    }
}

fn attempt_codex_usage_calls(client: &mut CodexRpcClient) -> Result<CodexUsageData, CodexRpcError> {
    let deadline = Instant::now() + Duration::from_secs(CODEX_CALL_TIMEOUT_SECS);

    let account = client.call("account/read", json!({}), deadline)?;

    // Some Codex versions expect `null` params, others an empty object — try both.
    let rate_limits = match client.call("account/rateLimits/read", Value::Null, deadline) {
        Ok(value) => Ok(value),
        Err(error) if error.should_retry_with_empty_params() => {
            let d = Instant::now() + Duration::from_secs(CODEX_CALL_TIMEOUT_SECS);
            client.call("account/rateLimits/read", json!({}), d)
        }
        Err(error) => Err(error),
    }?;

    Ok(parse_codex_usage(account, rate_limits))
}

// ---------------------------------------------------------------------------
// Claude usage
// ---------------------------------------------------------------------------

async fn read_claude_usage() -> UsageSource<ClaudeUsageData> {
    if !cfg!(target_os = "macos") {
        return unavailable("Claude usage currently relies on macOS Keychain.");
    }

    // 429 冷却检查：上次限流后 5 分钟内直接跳过
    {
        let guard = CLAUDE_429_UNTIL.lock();
        if let Some(until) = *guard {
            let remaining = until.saturating_duration_since(Instant::now());
            if !remaining.is_zero() {
                return unavailable(format!(
                    "Claude usage rate-limited; retry in {}s.",
                    remaining.as_secs()
                ));
            }
        }
    }

    let token_result =
        tokio::task::spawn_blocking(|| -> Result<(String, Option<String>), String> {
            let shell_path = get_login_shell_path();
            // Ask for this user's item first, then any item under the service:
            // with several items the unscoped query can return the wrong one,
            // and an item holding only `mcpOAuth` has no Claude token
            // (cc-switch e5b04221).
            let user = std::env::var("USER").ok().filter(|user| !user.is_empty());
            let mut attempts: Vec<Vec<String>> = Vec::new();
            if let Some(user) = user {
                attempts.push(vec!["-a".into(), user]);
            }
            attempts.push(Vec::new());
            let mut last_error = "Claude credentials are unavailable.".to_string();
            for account in attempts {
                let mut cmd = Command::new("security");
                crate::runtime::subprocess::configure_background_command(&mut cmd);
                let output = cmd
                    .args(["find-generic-password", "-s", "Claude Code-credentials"])
                    .args(&account)
                    .arg("-w")
                    .env("PATH", shell_path)
                    .stdin(Stdio::null())
                    .stderr(Stdio::piped())
                    .output()
                    .map_err(|e| format!("Failed to read Claude credentials: {e}"))?;
                if !output.status.success() {
                    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                    if !stderr.is_empty() {
                        last_error = stderr;
                    }
                    continue;
                }
                let raw = String::from_utf8(output.stdout)
                    .map_err(|e| format!("Claude credential output was not valid UTF-8: {e}"))?;
                let parsed: Value = match serde_json::from_str(raw.trim()) {
                    Ok(parsed) => parsed,
                    Err(e) => {
                        last_error = format!("Claude credentials JSON was invalid: {e}");
                        continue;
                    }
                };
                if let Some(token) = parsed
                    .pointer("/claudeAiOauth/accessToken")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
                {
                    return Ok((token.to_string(), detect_claude_version()));
                }
                last_error = "Claude access token was missing from Keychain data.".to_string();
            }
            Err(last_error)
        })
        .await;

    let (token, version) = match token_result {
        Ok(Ok(value)) => value,
        Ok(Err(reason)) => return unavailable(reason),
        Err(err) => return unavailable(format!("Failed to load Claude credentials: {err}")),
    };

    let user_agent = format!(
        "claude-code/{}",
        version.unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
    );

    let response = match HTTP_CLIENT
        .get(CLAUDE_USAGE_URL)
        .header("Authorization", format!("Bearer {token}"))
        .header("anthropic-beta", CLAUDE_BETA_HEADER)
        .header("User-Agent", user_agent)
        .header("Accept", "application/json")
        .send()
        .await
    {
        Ok(response) => response,
        Err(err) => return unavailable(format!("Claude usage request failed: {err}")),
    };

    if !response.status().is_success() {
        if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            *CLAUDE_429_UNTIL.lock() =
                Some(Instant::now() + Duration::from_secs(CLAUDE_429_BACKOFF_SECS));
            return unavailable("Claude usage rate-limited (429); will retry in 5 minutes.");
        }
        return unavailable(format!("Claude usage HTTP {}", response.status()));
    }

    let payload = match response.json::<Value>().await {
        Ok(value) => value,
        Err(err) => return unavailable(format!("Claude usage response was invalid JSON: {err}")),
    };

    let data = ClaudeUsageData {
        five_hour: payload.get("five_hour").and_then(parse_claude_window),
        seven_day: payload.get("seven_day").and_then(parse_claude_window),
    };

    if data.five_hour.is_none() && data.seven_day.is_none() {
        unavailable("Claude usage response did not include recognized windows.")
    } else {
        UsageSource::Available { data }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn write_json_line(stdin: &mut dyn Write, value: &Value) -> Result<(), String> {
    let payload = serde_json::to_string(value)
        .map_err(|e| format!("Failed to serialize Codex request: {e}"))?;
    stdin
        .write_all(payload.as_bytes())
        .map_err(|e| format!("Failed writing Codex request: {e}"))?;
    stdin
        .write_all(b"\n")
        .map_err(|e| format!("Failed writing Codex request terminator: {e}"))?;
    stdin
        .flush()
        .map_err(|e| format!("Failed flushing Codex request: {e}"))?;
    Ok(())
}

fn wait_for_result(
    rx: &mpsc::Receiver<Result<Value, String>>,
    expected_id: i64,
    deadline: Instant,
) -> Result<Value, CodexRpcError> {
    loop {
        let now = Instant::now();
        let timed_out = || {
            CodexRpcError::timed_out(format!(
                "Timed out waiting for Codex response {expected_id}."
            ))
        };
        if now >= deadline {
            return Err(timed_out());
        }

        let remaining = deadline.saturating_duration_since(now);
        // 目检 1201a: a slow answer said "closed before response 2" — the
        // timeout and an exited app-server read the same. They are told apart.
        let message = match rx.recv_timeout(remaining) {
            Ok(message) => message,
            Err(mpsc::RecvTimeoutError::Timeout) => return Err(timed_out()),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(CodexRpcError::transport(format!(
                    "Codex app-server closed before response {expected_id}."
                )))
            }
        }
        .map_err(CodexRpcError::transport)?;

        let matches_id = message.get("id").and_then(Value::as_i64) == Some(expected_id);
        if !matches_id {
            continue;
        }

        if let Some(result) = message.get("result") {
            return Ok(result.clone());
        }

        if let Some(error) = message.get("error") {
            let msg = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Unknown Codex app-server error");
            let code = error.get("code").and_then(Value::as_i64);
            return Err(CodexRpcError::rpc(code, msg));
        }

        return Err(CodexRpcError::transport(format!(
            "Codex response {expected_id} did not include result or error."
        )));
    }
}

fn parse_codex_usage(account: Value, rate_limits: Value) -> CodexUsageData {
    let account_node = account.get("account").unwrap_or(&Value::Null);
    let rate_limit_source = rate_limits
        .get("rateLimitsByLimitId")
        .and_then(Value::as_object)
        .and_then(|limits| {
            limits
                .get("codex")
                .cloned()
                .or_else(|| limits.values().next().cloned())
        })
        .or_else(|| rate_limits.get("rateLimits").cloned())
        .unwrap_or(Value::Null);

    CodexUsageData {
        email: account_node
            .get("email")
            .and_then(Value::as_str)
            .map(str::to_string),
        plan_type: account_node
            .get("planType")
            .and_then(Value::as_str)
            .map(str::to_string),
        primary: rate_limit_source
            .get("primary")
            .and_then(parse_codex_window),
        secondary: rate_limit_source
            .get("secondary")
            .and_then(parse_codex_window),
    }
}

fn parse_codex_window(value: &Value) -> Option<UsageWindow> {
    // Codex returns usedPercent as an integer 0–100, not a 0.0–1.0 fraction.
    let used_percent = value.get("usedPercent").and_then(|v| {
        let raw = match v {
            Value::Number(n) => n.as_f64()?,
            Value::String(s) => s.parse::<f64>().ok()?,
            _ => return None,
        };
        Some(raw.clamp(0.0, 100.0).round() as u8)
    })?;
    Some(UsageWindow {
        used_percent,
        remaining_percent: 100_u8.saturating_sub(used_percent),
        reset_at: value.get("resetsAt").and_then(parse_reset_value),
        window_minutes: value
            .get("windowDurationMins")
            .and_then(Value::as_u64)
            .and_then(|m| u32::try_from(m).ok()),
    })
}

fn parse_claude_window(value: &Value) -> Option<UsageWindow> {
    let used_percent = value.get("utilization").and_then(parse_percent_value)?;
    Some(UsageWindow {
        used_percent,
        remaining_percent: 100_u8.saturating_sub(used_percent),
        reset_at: value.get("resets_at").and_then(parse_reset_value),
        window_minutes: None,
    })
}

fn parse_percent_value(value: &Value) -> Option<u8> {
    let raw = match value {
        Value::Number(number) => number.as_f64()?,
        Value::String(string) => string.parse::<f64>().ok()?,
        _ => return None,
    };

    let normalized = if raw <= 1.0 { raw * 100.0 } else { raw };
    let clamped = normalized.clamp(0.0, 100.0).round();
    Some(clamped as u8)
}

fn parse_reset_value(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64(),
        Value::String(string) => {
            if let Ok(timestamp) = string.parse::<i64>() {
                Some(timestamp)
            } else {
                DateTime::parse_from_rfc3339(string)
                    .ok()
                    .map(|dt| dt.timestamp())
            }
        }
        _ => None,
    }
}

fn unavailable<T>(reason: impl Into<String>) -> UsageSource<T> {
    UsageSource::Unavailable {
        reason: reason.into(),
    }
}

#[cfg(test)]
mod codex_rpc_tests {
    use super::{wait_for_result, CodexRpcError, CodexRpcErrorKind};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    /// 目检 1201a: no answer in time is a timeout that keeps the app-server;
    /// only an app-server that went away says "closed" and is replaced.
    #[test]
    fn a_slow_answer_is_a_timeout_and_a_gone_server_is_closed() {
        let (tx, rx) = mpsc::channel();
        let slow = wait_for_result(&rx, 2, Instant::now() + Duration::from_millis(50)).unwrap_err();
        assert_eq!(slow.kind, CodexRpcErrorKind::TimedOut);
        assert!(slow.message.starts_with("Timed out"), "{}", slow.message);
        assert!(!slow.invalidates_client());

        // An answer to another request is skipped; this one's is returned.
        tx.send(Ok(serde_json::json!({"id": 1, "result": "old"})))
            .unwrap();
        tx.send(Ok(serde_json::json!({"id": 2, "result": "ok"})))
            .unwrap();
        let answer = wait_for_result(&rx, 2, Instant::now() + Duration::from_secs(1)).unwrap();
        assert_eq!(answer, "ok");

        drop(tx);
        let gone = wait_for_result(&rx, 3, Instant::now() + Duration::from_secs(1)).unwrap_err();
        assert_eq!(gone.kind, CodexRpcErrorKind::Transport);
        assert!(gone.message.contains("closed"), "{}", gone.message);
        assert!(gone.invalidates_client());
    }

    #[test]
    fn rpc_errors_keep_the_app_server_alive() {
        let error = CodexRpcError::rpc(Some(401), "Unauthorized");

        assert_eq!(error.kind, CodexRpcErrorKind::Rpc { code: Some(401) });
        assert!(!error.invalidates_client());
        assert!(!error.should_retry_with_empty_params());
    }

    #[test]
    fn transport_errors_restart_the_app_server() {
        let error = CodexRpcError::transport("connection closed");

        assert!(error.invalidates_client());
    }

    #[test]
    fn invalid_params_errors_retry_with_legacy_params_shape() {
        let error = CodexRpcError::rpc(Some(-32602), "Invalid params");

        assert!(error.should_retry_with_empty_params());
    }
}
