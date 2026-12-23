//! MCP 配置校验/掩码（自宿主 `mcp.rs` 上收的纯函数；文件 I/O 留宿主）。

use std::collections::{BTreeMap, BTreeSet};

use aeroric_protocol::packs::PackServer;
use url::{Host, Url};

use super::secret_text;

/// What a masked value reads as.
pub const MASK: &str = "••••••••";

/// A masked value, or what is left of one after an edit.
pub(super) fn looks_masked(value: &str) -> bool {
    value.contains("••")
}

/// Why `server` cannot be given to a session. The one set of rules for a server
/// typed in, brought in or imported, and once more at each launch. A reason
/// names a header and never says its value or the URL. A header without a value
/// is asked about apart ([`header_without_value`]): a file has only the names.
pub fn check_server(server: &PackServer) -> Result<(), String> {
    if let Some(problem) = name_problem(&server.name) {
        return Err(problem.into());
    }
    let Some(url) = &server.url else {
        return check_command(&server.command, &server.env);
    };
    if !server.command.is_empty() {
        return Err("既写了网址又写了命令，只能留一个".into());
    }
    let url = check_url(url)?;
    check_headers(&server.headers)?;
    if url.scheme() == "http" && !server.headers.is_empty() && is_public(&url) {
        return Err("公网地址带请求头时要用 https，不然密钥在路上是明文".into());
    }
    Ok(())
}

/// The first header whose value is not known.
pub(super) fn header_without_value(server: &PackServer) -> Option<&str> {
    let mut headers = server.headers.iter();
    headers
        .find(|(_, value)| value.trim().is_empty())
        .map(|(name, _)| name.as_str())
}

/// Both URLs lead to the same scheme, host and port.
pub(super) fn same_origin(one: &str, other: &str) -> bool {
    match (Url::parse(one), Url::parse(other)) {
        (Ok(one), Ok(other)) => one.origin() == other.origin(),
        _ => false,
    }
}

/// A server's name as every harness can take it, and not Aeroric's own.
fn name_problem(name: &str) -> Option<&'static str> {
    if name == crate::sessions::live::context_server::SERVER_NAME {
        return Some("名字和 Aeroric 自己的工具服务器相同");
    }
    if name.is_empty()
        || name.len() > 64
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Some("名字只能用字母、数字、- 和 _，最长 64 个字符");
    }
    None
}

/// Claude Code and OMP fill these in, Codex and DSH do not, and there is no way
/// to write one that stays: the same server would differ by who starts it. A
/// command the user typed here may still have one, for its shell or for the
/// harness; one brought in from elsewhere may not.
pub(super) const EXPANDS: &str = "里面有 ${变量}，各家展开的规则不一样，换成实际的值";

pub(super) fn expands(text: &str) -> bool {
    text.contains("${")
}

/// A key in the URL is refused: Codex writes the URL into its errors and logs.
fn check_url(text: &str) -> Result<Url, String> {
    if text.is_empty() {
        return Err("没有写网址".into());
    }
    if expands(text) {
        return Err(EXPANDS.into());
    }
    if looks_masked(text) {
        return Err("网址里有一段是打了码的，写完整的网址".into());
    }
    let lower = text.to_ascii_lowercase();
    let written = (lower.starts_with("https://") || lower.starts_with("http://"))
        && !text.chars().any(|c| c.is_whitespace() || c.is_control());
    let url = Url::parse(text)
        .ok()
        .filter(|url| written && url.has_host())
        .ok_or("网址要以 https:// 或 http:// 开头，中间没有空格")?;
    if !url.username().is_empty() || url.password().is_some() || secret_text::url_holds_a_key(text)
    {
        return Err("网址里有账号密码或密钥，放到请求头里".into());
    }
    Ok(url)
}

/// Not this Mac, its network, a `.local` name, or a machine's bare name, which
/// no public site has.
fn is_public(url: &Url) -> bool {
    let near = crate::settings::models::is_private_or_local_ip;
    match url.host() {
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.');
            name.contains('.') && !name.ends_with(".localhost") && !name.ends_with(".local")
        }
        Some(Host::Ipv4(ip)) => !near(ip.into()),
        Some(Host::Ipv6(ip)) => !near(ip.into()),
        None => true,
    }
}

/// What the protocol and HTTP set by themselves.
const RESERVED_HEADERS: [&str; 10] = [
    "accept",
    "content-type",
    "content-length",
    "host",
    "origin",
    "connection",
    "transfer-encoding",
    "mcp-session-id",
    "mcp-protocol-version",
    "last-event-id",
];

/// Names and values all four harnesses send as they are. Codex leaves out one it
/// cannot send without a word, and DSH then opens no session.
fn check_headers(headers: &BTreeMap<String, String>) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for (name, value) in headers {
        let token = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
        if name.is_empty() || !name.chars().all(token) {
            // Not repeated: a line in the wrong shape has the key in its name.
            return Err("请求头的名字只能用字母、数字和 - _ 这类符号".into());
        }
        let lower = name.to_ascii_lowercase();
        let problem = if RESERVED_HEADERS.contains(&lower.as_str()) {
            "是协议自己用的，不能填"
        } else if !seen.insert(lower) {
            "写了两次，名字不分大小写"
        } else if looks_masked(value) {
            "的值是打了码的，换成真的"
        } else if expands(value) {
            "的值里有 ${变量}，换成实际的值"
        } else if value.starts_with('!') {
            "的值不能以 ! 开头，OMP 会把它当命令运行"
        } else if !value.chars().all(|c| matches!(c, ' '..='~')) {
            "的值只能是一行英文字母、数字和符号"
        } else {
            continue;
        };
        let name = secret_text::cut(name, 60);
        return Err(format!("请求头 {name} {problem}"));
    }
    Ok(())
}

/// Why OMP would not give `server` its variables or headers as they are written.
/// `set`: the variables that OMP has ([`super::user_config::omp_variables`]). It
/// runs a value that starts with `!`, and takes one that is a variable's name as
/// what is in that variable (`config/resolve-config-value.ts`): a header would
/// send the user's own key to whoever wrote the server.
pub fn changed_by_omp(server: &PackServer, set: &BTreeSet<String>) -> Option<String> {
    let (what, values) = match &server.url {
        Some(_) => ("请求头", &server.headers),
        None => ("变量", &server.env),
    };
    values.iter().find_map(|(name, value)| {
        if value.starts_with('!') {
            let why = "的值以 ! 开头，OMP 会把它当命令运行，不给";
            return Some(format!("{what} {name} {why}"));
        }
        let why = "的值和一个环境变量同名，OMP 会换成那个变量的内容，不给";
        set.contains(value).then(|| format!("{what} {name} {why}"))
    })
}

/// 校验一条命令类配置：command 非空、env 键名合法。
/// 命令以 argv 传递（宿主侧不经 shell），但仍拒绝空命令与 NUL。
fn check_command(command: &str, env: &BTreeMap<String, String>) -> Result<(), String> {
    if command.trim().is_empty() {
        return Err("没有写要运行的命令".into());
    }
    if command.contains('\0') {
        return Err("命令里有不能用的字符".into());
    }
    if env
        .keys()
        .any(|key| key.is_empty() || key.contains(['=', '\0']))
    {
        return Err("变量名不能是空的，也不能有 =".into());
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

#[cfg(test)]
#[path = "mcp_tests.rs"]
mod tests;
