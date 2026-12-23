//! 2026-12-22: bringing MCP servers in from elsewhere — pasted JSON, the
//! user's own Claude Code and Codex, a project's `.mcp.json`. The page is shown
//! what a source holds, keys masked; adding reads the source again here, so a
//! key never passes through the page. The files are only read.
//!
//! What cannot be carried over as it stands (a web login, a limit on the tools,
//! a value filled in from the environment, being switched off) is listed with
//! why and not added: dropping it quietly would change what the server does.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use aeroric_protocol::packs::{AddedServers, FoundServer, NotAdded, PackServer, ServerPreview};
use serde_json::{Map, Value};

use super::user_config::{self, UserHomes};
use super::{json_size, mcp, pack_store, packs, secret_text, REPLY_LIMIT};
use crate::context::SecretStore;

/// Longer pasted text is not a list of servers.
const TEXT_LIMIT: usize = 512 * 1024;
/// How much of a name, a command, an argument or a value the page is shown.
const SHOWN_CHARS: usize = 300;

pub enum Source<'a> {
    Text(&'a str),
    Claude,
    Codex,
    /// A registered project: its id and its folder.
    Project {
        id: &'a str,
        folder: &'a Path,
    },
}

/// A server as its source has it, and why it cannot be added.
struct Found {
    server: PackServer,
    problem: Option<String>,
}

/// What `source` holds, for the page to choose from.
pub fn preview(
    data_dir: &Path,
    homes: &UserHomes,
    source: &Source,
) -> Result<ServerPreview, String> {
    let (found, origin) = read(data_dir, homes, source)?;
    // Masked first, then cut.
    let shown = |text: String| secret_text::cut(&text, SHOWN_CHARS);
    let servers: Vec<FoundServer> = found
        .into_iter()
        .map(|Found { server, problem }| FoundServer {
            command: shown(secret_text::mask_command(&server.command)),
            args: secret_text::mask_args(&server.args)
                .into_iter()
                .map(shown)
                .collect(),
            env: mcp::mask_env(&server.env)
                .into_iter()
                .map(|(key, value)| (key, shown(value)))
                .collect(),
            url: server.url.map(|url| shown(secret_text::mask_url(&url))),
            // A line in the wrong shape can have the key in its name.
            headers: server
                .headers
                .into_keys()
                .map(|name| (shown(secret_text::mask_command(&name)), mcp::MASK.into()))
                .collect(),
            name: shown(server.name),
            problem,
        })
        .collect();
    if json_size(&servers) > REPLY_LIMIT {
        return Err(match origin {
            Some(file) => format!("{} 里的服务器太多，列不下", file.display()),
            None => "粘贴的服务器太多，列不下，分几次粘贴".to_string(),
        });
    }
    Ok(ServerPreview {
        servers,
        origin: origin.map(|file| file.display().to_string()),
    })
}

/// Add the servers called `names`, read from `source` once more. From pasted
/// text, Claude and Codex they are the user's own; from a project's file they
/// are for that project and wait for the user to confirm the source.
pub fn add(
    data_dir: &Path,
    secrets: &dyn SecretStore,
    homes: &UserHomes,
    source: &Source,
    names: &[String],
) -> Result<AddedServers, String> {
    let (mut found, origin) = read(data_dir, homes, source)?;
    let mut done = AddedServers::default();
    for name in names {
        let result = match found.iter().position(|f| f.server.name == *name) {
            None => Err("来源里没有这个服务器（可能刚改过）".to_string()),
            Some(at) => {
                let Found { server, problem } = found.remove(at);
                match (problem, source, &origin) {
                    (Some(problem), _, _) => Err(problem),
                    (None, Source::Project { id, .. }, Some(file)) => {
                        pack_store::add_project_server(data_dir, secrets, server, file, id)
                    }
                    (None, _, _) => {
                        pack_store::save_server(data_dir, secrets, server, false, None, &[])
                            .map(|_| ())
                    }
                }
            }
        };
        match result {
            Ok(()) => done.added.push(name.clone()),
            Err(reason) => done.failed.push(NotAdded {
                name: name.clone(),
                reason,
            }),
        }
    }
    Ok(done)
}

fn read(
    data_dir: &Path,
    homes: &UserHomes,
    source: &Source,
) -> Result<(Vec<Found>, Option<PathBuf>), String> {
    let (entries, origin) = match source {
        Source::Text(text) => (pasted(text)?, None),
        // The user's own servers. Those Claude Code keeps for one project are
        // under `projects.<path>.mcpServers`; bringing them in is a later step.
        Source::Claude => {
            let file = homes.claude_state.clone();
            let config = user_config::claude_state(homes)?;
            (listed(config, "mcpServers", &file)?, Some(file))
        }
        Source::Codex => {
            let file = homes.codex.join("config.toml");
            let config = user_config::toml(&file)?;
            (listed(config, "mcp_servers", &file)?, Some(file))
        }
        Source::Project { folder, .. } => {
            let file = folder.join(".mcp.json");
            let config = user_config::json(&file)?;
            (listed(config, "mcpServers", &file)?, Some(file))
        }
    };
    let mut taken = Taken::read(data_dir);
    let found = entries
        .iter()
        .map(|(name, entry)| {
            let (server, problem) = server(name, entry);
            let problem = taken.problem(name).or(problem);
            taken.take(name, SEEN);
            Found { server, problem }
        })
        .collect();
    Ok((found, origin))
}

/// The servers under `key` of a configuration file.
fn listed(config: Option<Value>, key: &str, file: &Path) -> Result<Map<String, Value>, String> {
    let shown = file.display();
    let config = config.ok_or_else(|| format!("没有 {shown} 这个文件"))?;
    match config.get(key) {
        None | Some(Value::Null) => Err(format!("{shown} 里没有配置 MCP 服务器")),
        Some(Value::Object(servers)) if servers.is_empty() => {
            Err(format!("{shown} 里没有配置 MCP 服务器"))
        }
        Some(Value::Object(servers)) => Ok(servers.clone()),
        Some(_) => Err(format!("读不懂 {shown}：{key} 不是一组服务器")),
    }
}

/// `{"mcpServers": {…}}`, `{"servers": {…}}`, or the servers themselves.
fn pasted(text: &str) -> Result<Map<String, Value>, String> {
    if text.len() > TEXT_LIMIT {
        return Err(format!("粘贴的内容超过 {} KB", TEXT_LIMIT / 1024));
    }
    if text.trim().is_empty() {
        return Err("还没有粘贴内容".into());
    }
    let read = user_config::parse_json(text)
        .or_else(|why| user_config::parse_json(&without_comments(text)).map_err(|_| why))
        .map_err(|why| format!("读不懂粘贴的内容：{why}"))?;
    let Value::Object(read) = read else {
        return Err("读不懂粘贴的内容：最外层要是 { }".into());
    };
    // A server can itself be called `servers`.
    let wrapped = ["mcpServers", "servers"].into_iter().find_map(|key| {
        read.get(key)
            .and_then(Value::as_object)
            .filter(|inside| !is_server(inside))
    });
    let servers = match wrapped {
        Some(inside) => inside.clone(),
        None if read.values().any(|v| v.as_object().is_some_and(is_server)) => read,
        None => Map::new(),
    };
    if servers.is_empty() {
        return Err(
            "粘贴的内容里没有 MCP 服务器：要有 mcpServers，或者直接是“名字: {command 或 url: …}”"
                .into(),
        );
    }
    Ok(servers)
}

const URL_KEYS: [&str; 3] = ["url", "serverUrl", "httpUrl"];

fn is_server(entry: &Map<String, Value>) -> bool {
    ["command"]
        .iter()
        .chain(&URL_KEYS)
        .any(|key| entry.get(*key).is_some_and(Value::is_string))
}

/// JSON as people keep it in editors: without its comments and the commas
/// before a closing bracket. Text inside quotes is left as it is, and line
/// breaks stay where they are.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        if quoted {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => quoted = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek().copied()) {
            ('/', Some('/')) => while chars.next_if(|c| *c != '\n').is_some() {},
            ('/', Some('*')) => {
                chars.next();
                let mut before = ' ';
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push(c);
                    }
                    if before == '*' && c == '/' {
                        break;
                    }
                    before = c;
                }
            }
            (']' | '}', _) => {
                let kept = out.trim_end().len();
                if out[..kept].ends_with(',') {
                    out.remove(kept - 1);
                }
                out.push(c);
            }
            _ => {
                quoted = c == '"';
                out.push(c);
            }
        }
    }
    out
}

/// Strings as they are, numbers and switches as they are written.
fn word(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(on) => Some(on.to_string()),
        _ => None,
    }
}

/// Something is written under `key`.
fn set(entry: &Map<String, Value>, key: &str) -> bool {
    entry.get(key).is_some_and(|value| match value {
        Value::Null => false,
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(items) => !items.is_empty(),
        _ => true,
    })
}

/// One entry as a server of ours, and why it cannot be one.
pub(super) fn server(name: &str, entry: &Value) -> (PackServer, Option<String>) {
    let mut server = PackServer {
        name: name.to_string(),
        enabled: true,
        ..PackServer::default()
    };
    let Some(entry) = entry.as_object() else {
        return (server, Some("看不懂这一项".into()));
    };
    let problem = fill_in(&mut server, entry)
        .and_then(|()| limits(entry))
        .and_then(|()| mcp::check_server(&server))
        .err();
    (server, problem)
}

/// Read a command or a URL and what goes with it into `server`, as far as it
/// can be read.
fn fill_in(server: &mut PackServer, entry: &Map<String, Value>) -> Result<(), String> {
    let kind = entry
        .get("type")
        .or_else(|| entry.get("transport"))
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase);
    let url = URL_KEYS.iter().find(|key| set(entry, key));
    if let Some(key) = url {
        let text = entry[*key].as_str().ok_or("网址不是文字")?;
        server.url = Some(text.trim().to_string());
        read_headers(server, entry)?;
    }
    match (kind.as_deref(), url) {
        (Some("sse"), _) => return Err("类型是 sse，这种旧的连接方式不支持".into()),
        (None | Some("http" | "streamable-http"), Some(_)) => return by_url(server, entry),
        (Some("http" | "streamable-http"), None) => return Err("没有写网址（url）".into()),
        (None | Some("stdio"), None) => {}
        (Some("stdio"), Some(_)) => return Err("类型是 stdio，写的却是网址".into()),
        (Some(kind), _) => {
            let kind = secret_text::cut(kind, 40);
            return Err(format!("类型是 {kind}，不支持"));
        }
    }
    server.command = entry
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    match entry.get("args") {
        None | Some(Value::Null) => {}
        Some(Value::Array(args)) => {
            let args: Option<Vec<String>> = args.iter().map(word).collect();
            server.args = args.ok_or("args 里有不是文字的内容")?;
        }
        Some(_) => return Err("args 不是一组参数".into()),
    }
    server.env = words(entry, "env")?;
    let mut given = server.env.values().chain(&server.args);
    if mcp::expands(&server.command) || given.clone().any(|value| mcp::expands(value)) {
        return Err(mcp::EXPANDS.into());
    }
    if given.any(|value| mcp::looks_masked(value)) {
        return Err("密钥是打了码的，换成真的再加".into());
    }
    Ok(())
}

/// A map of names to text under `key`; empty when there is none.
fn words(entry: &Map<String, Value>, key: &str) -> Result<BTreeMap<String, String>, String> {
    match entry.get(key) {
        None | Some(Value::Null) => Ok(BTreeMap::new()),
        Some(Value::Object(items)) => items
            .iter()
            .map(|(name, value)| Some((name.clone(), word(value)?)))
            .collect::<Option<_>>()
            .ok_or_else(|| format!("{key} 里有不是文字的内容")),
        Some(_) => Err(format!("{key} 不是一组名字和值")),
    }
}

/// `headers`, as Claude Code and OMP call them, and Codex's `http_headers`.
fn read_headers(server: &mut PackServer, entry: &Map<String, Value>) -> Result<(), String> {
    for key in ["headers", "http_headers"] {
        for (name, value) in words(entry, key)? {
            if server.headers.insert(name, value).is_some() {
                return Err("headers 和 http_headers 里有同名的请求头".into());
            }
        }
    }
    Ok(())
}

/// What a server reached by URL can ask for that a session cannot be given.
fn by_url(server: &PackServer, entry: &Map<String, Value>) -> Result<(), String> {
    if set(entry, "command") {
        return Err("既写了网址又写了命令，只能留一个".into());
    }
    let written = |keys: &[&'static str]| keys.iter().copied().find(|key| set(entry, key));
    let elsewhere = [
        "bearer_token_env_var",
        "env_http_headers",
        "headersHelper",
        "http_headers_helper",
    ];
    if let Some(key) = written(&elsewhere) {
        return Err(format!(
            "密钥要从别处取（{key}），还不支持；把值直接写进请求头再加"
        ));
    }
    if let Some(key) = written(&["oauth", "auth", "scopes", "oauth_resource"]) {
        return Err(format!("写了登录设置（{key}），要网页登录的暂不支持"));
    }
    match mcp::header_without_value(server) {
        // Checked first: an unusable name is not repeated.
        Some(header) => {
            mcp::check_server(server)?;
            Err(format!("请求头 {header} 没有写值"))
        }
        None => Ok(()),
    }
}

/// What the source limits or switches off, for either kind.
fn limits(entry: &Map<String, Value>) -> Result<(), String> {
    let any = |keys: &[&str]| keys.iter().any(|key| set(entry, key));
    let is = |key: &str, on: bool| entry.get(key).and_then(Value::as_bool) == Some(on);
    let problem = if any(&["env_vars", "envFile"]) {
        "要从别处取环境变量（env_vars、envFile），还不支持"
    } else if any(&["cwd"]) {
        "要在指定的文件夹里运行（cwd），还不支持"
    } else if any(&["enabled_tools", "disabled_tools"]) {
        "限制了能用的工具，带进来会丢掉这条限制"
    } else if is("enabled", false) || is("disabled", true) {
        // Codex keeps its own `enabled = false` for a server of that name,
        // whatever Aeroric gives the session.
        "在来源里是停用的，先在那里启用再带进来"
    } else {
        return Ok(());
    };
    Err(problem.into())
}

const SEEN: &str = "来源里有两个只差大小写的名字";

/// Names in use, in lower case: a pack's folder is named after its server, and
/// the disk does not tell `GitHub` from `github`.
struct Taken {
    /// Each with what has it.
    names: HashMap<String, &'static str>,
}

impl Taken {
    fn read(data_dir: &Path) -> Self {
        let (found, broken) = packs::load(data_dir);
        let mut taken = Self {
            names: HashMap::new(),
        };
        for server in found.iter().flat_map(|pack| &pack.mcp_servers) {
            taken.take(&server.name, "已经有同名的服务器");
        }
        let packs = found.iter().map(|pack| &pack.id);
        for pack in packs.chain(broken.iter().map(|(folder, _)| folder)) {
            taken.take(pack, "已经有同名的");
        }
        taken
    }

    /// The first to have a name keeps it.
    fn take(&mut self, name: &str, why: &'static str) {
        self.names.entry(name.to_ascii_lowercase()).or_insert(why);
    }

    fn problem(&self, name: &str) -> Option<String> {
        let why = self.names.get(&name.to_ascii_lowercase());
        why.map(|why| why.to_string())
    }
}

#[cfg(test)]
#[path = "mcp_import_tests.rs"]
mod tests;
