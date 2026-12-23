//! 2026-12-22: bringing MCP servers in from elsewhere — pasted JSON, the
//! user's own Claude Code and Codex, a project's `.mcp.json`. The page is shown
//! what a source holds, keys masked; adding reads the source again here, so a
//! key never passes through the page. The files are only read.
//!
//! What cannot be carried over as it stands (a URL, a limit on the tools, a
//! value filled in from the environment, being switched off) is listed with why
//! and not added: dropping it quietly would change what the server does.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use aeroric_protocol::packs::{AddedServers, FoundServer, NotAdded, PackServer, ServerPreview};
use serde_json::{Map, Value};

use super::user_config::{self, UserHomes};
use super::{json_size, mcp, pack_store, packs, secret_text, REPLY_LIMIT};

/// Longer pasted text is not a list of servers.
const TEXT_LIMIT: usize = 512 * 1024;
/// How much of a name, a command, an argument or a value the page is shown.
const SHOWN_CHARS: usize = 300;

pub enum Source<'a> {
    Text(&'a str),
    Claude,
    Codex,
    /// A project's folder.
    Project(&'a Path),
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
/// wait for the user to confirm the source.
pub fn add(
    data_dir: &Path,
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
                    (None, Source::Project(_), Some(file)) => {
                        pack_store::add_project_server(data_dir, server, file)
                    }
                    (None, _, _) => pack_store::save_server(data_dir, server, false).map(|_| ()),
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
        Source::Project(folder) => {
            let file = folder.join(".mcp.json");
            let config = user_config::json(&file)?;
            (listed(config, "mcpServers", &file)?, Some(file))
        }
    };
    let mut taken = Taken::read(data_dir);
    let clashing = match source {
        Source::Codex => BTreeSet::new(),
        _ => codex_url_servers(homes),
    };
    let found = entries
        .iter()
        .map(|(name, entry)| {
            let (server, problem) = server(name, entry);
            let problem = packs::server_name_problem(name)
                .map(str::to_string)
                .or_else(|| taken.problem(name))
                .or(problem)
                .or_else(|| clashing.contains(name).then(|| CLASHES.to_string()));
            taken.take(name, SEEN);
            Found { server, problem }
        })
        .collect();
    Ok((found, origin))
}

const CLASHES: &str =
    "你的 Codex 设置里有同名的网址类服务器，两份会合在一起，Codex 会话会起不来；换个名字再加";

/// Why a server typed in by hand cannot have this name.
pub fn clash(homes: &UserHomes, name: &str) -> Option<&'static str> {
    codex_url_servers(homes)
        .contains(name.trim())
        .then_some(CLASHES)
}

/// The names of the URL servers in the user's own Codex. Codex merges a server
/// Aeroric gives a session into the one of that name in `config.toml`, key by
/// key, and refuses to start with both a `url` and a `command`
/// (`config/src/merge.rs`, `mcp_types.rs`). A file that cannot be read stops
/// Codex by itself.
fn codex_url_servers(homes: &UserHomes) -> BTreeSet<String> {
    let config = user_config::toml(&homes.codex.join("config.toml"));
    let config = config.ok().flatten().unwrap_or_default();
    let servers = config.get("mcp_servers").and_then(Value::as_object);
    servers
        .into_iter()
        .flatten()
        .filter(|(_, server)| server.get("url").is_some())
        .map(|(name, _)| name.clone())
        .collect()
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
            "粘贴的内容里没有 MCP 服务器：要有 mcpServers，或者直接是“名字: {command: …}”".into(),
        );
    }
    Ok(servers)
}

fn is_server(entry: &Map<String, Value>) -> bool {
    ["command", "url", "serverUrl", "httpUrl"]
        .iter()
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

/// One entry as a server of ours, and why it cannot be one.
fn server(name: &str, entry: &Value) -> (PackServer, Option<String>) {
    let mut server = PackServer {
        name: name.to_string(),
        enabled: true,
        ..PackServer::default()
    };
    let Some(entry) = entry.as_object() else {
        return (server, Some("看不懂这一项".into()));
    };
    let set = |key: &str| {
        entry.get(key).is_some_and(|value| match value {
            Value::Null => false,
            Value::String(text) => !text.is_empty(),
            Value::Array(items) => !items.is_empty(),
            Value::Object(items) => !items.is_empty(),
            _ => true,
        })
    };
    let kind = entry
        .get("type")
        .or_else(|| entry.get("transport"))
        .and_then(Value::as_str)
        .unwrap_or("stdio");
    let url = ["url", "serverUrl", "httpUrl"].into_iter().any(set);
    if url || !kind.eq_ignore_ascii_case("stdio") {
        let problem = if url {
            "网址类的服务器，现在只支持本机命令".to_string()
        } else {
            let kind = secret_text::cut(kind, 40);
            format!("类型是 {kind}，现在只支持本机命令")
        };
        return (server, Some(problem));
    }
    server.command = entry
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if server.command.is_empty() {
        return (server, Some("没有写要运行的命令（command）".into()));
    }
    match entry.get("args") {
        None | Some(Value::Null) => {}
        Some(Value::Array(args)) => match args.iter().map(word).collect() {
            Some(args) => server.args = args,
            None => return (server, Some("args 里有不是文字的内容".into())),
        },
        Some(_) => return (server, Some("args 不是一组参数".into())),
    }
    match entry.get("env") {
        None | Some(Value::Null) => {}
        Some(Value::Object(env)) => {
            let read: Option<BTreeMap<String, String>> = env
                .iter()
                .map(|(key, value)| Some((key.clone(), word(value)?)))
                .collect();
            match read {
                Some(env) => server.env = env,
                None => return (server, Some("env 里有不是文字的内容".into())),
            }
        }
        Some(_) => return (server, Some("env 不是一组变量".into())),
    }
    let is = |key: &str, on: bool| entry.get(key).and_then(Value::as_bool) == Some(on);
    let expands = |text: &String| text.contains("${");
    let problem = if expands(&server.command)
        || server.args.iter().any(expands)
        || server.env.values().any(expands)
    {
        // Claude Code fills these in, Codex does not: in a pack the same
        // server would differ by who starts it.
        Some("里面有 ${变量}，各家展开的规则不一样，换成实际的值再加".to_string())
    } else if server
        .env
        .values()
        .chain(&server.args)
        .any(|value| mcp::looks_masked(value))
    {
        Some("密钥是打了码的，换成真的再加".into())
    } else if ["env_vars", "envFile"].into_iter().any(set) {
        Some("要从别处取环境变量（env_vars、envFile），还不支持".into())
    } else if set("cwd") {
        Some("要在指定的文件夹里运行（cwd），还不支持".into())
    } else if ["enabled_tools", "disabled_tools"].into_iter().any(set) {
        Some("限制了能用的工具，带进来会丢掉这条限制".into())
    } else if is("enabled", false) || is("disabled", true) {
        // Codex keeps its own `enabled = false` for a server of that name,
        // whatever Aeroric gives the session.
        Some("在来源里是停用的，先在那里启用再带进来".into())
    } else {
        mcp::validate_server(&server.name, &server.command, &server.env)
            .err()
            .map(|_| "命令或变量名里有不能用的字符".into())
    };
    (server, problem)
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
            taken.take(pack, "已经有同名的能力包");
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
