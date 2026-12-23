//! MCP 配置校验/掩码（自宿主 `mcp.rs` 上收的纯函数；文件 I/O 留宿主）。

use std::collections::BTreeMap;

/// What a masked value reads as.
pub const MASK: &str = "••••••••";

/// A masked value, or what is left of one after an edit.
pub(super) fn looks_masked(value: &str) -> bool {
    value.contains("••")
}

/// 校验一条 MCP server 配置：command 非空且非裸 shell 元字符串、env 键名合法。
/// 命令以 argv 传递（宿主侧不经 shell），但仍拒绝空命令与 NUL。
pub fn validate_server(
    name: &str,
    command: &str,
    env: &BTreeMap<String, String>,
) -> Result<(), String> {
    if command.trim().is_empty() {
        return Err(format!("MCP server \"{name}\" has an empty command"));
    }
    if command.contains('\0') {
        return Err(format!("MCP server \"{name}\" command contains NUL"));
    }
    for key in env.keys() {
        if key.is_empty() || key.contains('=') || key.contains('\0') {
            return Err(format!("MCP server \"{name}\" has an invalid env key"));
        }
    }
    Ok(())
}

/// env 值掩码：回给前端的配置里，凭据类值只保留「已设置」标记。
/// 判定按 key 名（保守集合，与宿主 launcher 的凭据集同口径方向），以及值里写着的密钥
/// （带账号密码的网址、请求头、已知样式的 key）。
pub fn mask_env(env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    env.iter()
        .map(|(key, value)| {
            (
                key.clone(),
                if is_secret(key, value) {
                    MASK.to_string()
                } else {
                    value.clone()
                },
            )
        })
        .collect()
}

/// This variable's value is not shown: its name says so, or a key is written
/// in the value whatever the name (`OPENAI=sk-…`, a JSON of headers).
pub fn is_secret(key: &str, value: &str) -> bool {
    !value.is_empty()
        && (names_a_secret(key)
            || carries_a_password(value)
            || super::secret_text::holds_a_key(value))
}

/// `API_KEY`, `GITHUB_PAT`, `SENTRY_DSN`: the short words count only as whole
/// words, so `PATH` and `AUTHOR` stay readable. `pass` also ends one: `DBPASS`;
/// `GIT_ASKPASS` names a program.
pub(super) fn names_a_secret(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    ["key", "token", "secret", "password", "passwd", "passphrase"]
        .iter()
        .any(|part| lower.contains(part))
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| {
                matches!(
                    word,
                    "pat"
                        | "auth"
                        | "authorization"
                        | "dsn"
                        | "cookie"
                        | "cred"
                        | "creds"
                        | "credential"
                        | "credentials"
                        | "pwd"
                ) || (word.ends_with("pass") && !matches!(word, "askpass" | "bypass" | "compass"))
            })
}

/// `postgres://user:password@host/db`, whatever the variable is called.
fn carries_a_password(value: &str) -> bool {
    value.split("://").skip(1).any(|rest| {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        authority
            .rsplit_once('@')
            .is_some_and(|(user, _)| user.contains(':'))
    })
}
