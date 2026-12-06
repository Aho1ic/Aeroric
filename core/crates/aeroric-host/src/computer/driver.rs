//! cua-driver 的 MCP 客户端：spawn `cua-driver mcp --embedded --socket <任务套接字>`（代理，只转发，
//! 工具在 helper 拉起的守护进程里执行），每行一个 JSON-RPC。

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

/// 代理进程也关遥测和更新检查（它自己不发，但保险起见同样设上）。
pub fn quiet_env(cmd: &mut Command, home: &Path) {
    cmd.env("CUA_DRIVER_EMBEDDED", "1")
        .env("DO_NOT_TRACK", "1")
        .env("CUA_TELEMETRY", "0")
        .env("CUA_TELEMETRY_DISABLED", "1")
        .env("CUA_DRIVER_RS_UPDATE_CHECK", "0")
        .env("CUA_DRIVER_RS_HOME", home);
}

pub struct DriverClient {
    _child: Child,
    stdin: tokio::sync::Mutex<ChildStdin>,
    stdout: tokio::sync::Mutex<BufReader<ChildStdout>>,
    next: std::sync::atomic::AtomicU64,
}

impl DriverClient {
    pub async fn connect(binary: &Path, socket: &Path, home: &Path) -> Result<Self, String> {
        let mut cmd = Command::new(binary);
        cmd.arg("mcp")
            .arg("--embedded")
            .arg("--socket")
            .arg(socket)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        quiet_env(&mut cmd, home);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("cua-driver 代理起不来：{e}"))?;
        let stdin = child.stdin.take().ok_or("cua-driver 代理没有 stdin")?;
        let stdout = child.stdout.take().ok_or("cua-driver 代理没有 stdout")?;
        let client = Self {
            _child: child,
            stdin: tokio::sync::Mutex::new(stdin),
            stdout: tokio::sync::Mutex::new(BufReader::new(stdout)),
            next: std::sync::atomic::AtomicU64::new(1),
        };
        client
            .request(
                "initialize",
                json!({"protocolVersion": "2025-06-18", "capabilities": {},
                       "clientInfo": {"name": "aeroric", "version": env!("CARGO_PKG_VERSION")}}),
                Duration::from_secs(15),
            )
            .await?;
        client.notify("notifications/initialized").await?;
        Ok(client)
    }

    async fn notify(&self, method: &str) -> Result<(), String> {
        let msg = json!({"jsonrpc": "2.0", "method": method, "params": {}});
        self.stdin
            .lock()
            .await
            .write_all(format!("{msg}\n").as_bytes())
            .await
            .map_err(|e| e.to_string())
    }

    async fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        // 一问一答：持着 stdout 的锁写请求、读回答，别的调用排队。
        let mut out = self.stdout.lock().await;
        self.stdin
            .lock()
            .await
            .write_all(format!("{msg}\n").as_bytes())
            .await
            .map_err(|e| format!("cua-driver 断了：{e}"))?;
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let mut line = String::new();
            let n = tokio::time::timeout_at(deadline, out.read_line(&mut line))
                .await
                .map_err(|_| format!("cua-driver 的 {method} 超时"))?
                .map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("cua-driver 断了".into());
            }
            let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            if v.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if let Some(err) = v.get("error") {
                return Err(format!("cua-driver 出错：{err}"));
            }
            return Ok(v.get("result").cloned().unwrap_or(Value::Null));
        }
    }

    /// 调一个工具，返回 MCP 的 `result`（`content`、`structuredContent`、`isError`）。
    pub async fn call(&self, tool: &str, args: Value, timeout: Duration) -> Result<Value, String> {
        self.request(
            "tools/call",
            json!({"name": tool, "arguments": args}),
            timeout,
        )
        .await
    }
}
