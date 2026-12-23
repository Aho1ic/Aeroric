//! 2026-12-23: what an update of a plugin changes, in words for the user, and
//! whether what they confirmed still holds.

use std::collections::{BTreeMap, BTreeSet};

use aeroric_protocol::packs::{Pack, PackHook, PackServer};
use serde::Serialize;
use serde_json::Value;

use super::pack_hooks;
use super::plugin_import::{is_markdown, last, quoted, Places};
use super::plugin_tree::{File, Files};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginChanges {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
    /// How many of the plugin's files are different.
    pub files: usize,
    /// It runs something else than what the user confirmed.
    pub needs_confirm: bool,
}

impl PluginChanges {
    pub(super) fn is_none(&self) -> bool {
        *self == Self::default()
    }
}

/// One version of a plugin: its pack with the header values, where its
/// variables lead, its own files and those of its skills.
pub(super) struct Side<'a> {
    pub pack: &'a Pack,
    pub places: &'a Places,
    pub source: &'a Files,
    pub skills: &'a BTreeMap<String, Files>,
}

/// A version's folder is in its commands and texts: `old` is read as if it were
/// in the folder of `new`.
struct Moved<'a> {
    old: &'a Side<'a>,
    new: &'a Side<'a>,
}

impl Moved<'_> {
    fn text(&self, text: &str) -> String {
        text.replace(&self.old.places.root, &self.new.places.root)
    }

    fn server(&self, server: &PackServer) -> PackServer {
        let mut server = server.clone();
        server.command = self.text(&server.command);
        server.args = server.args.iter().map(|arg| self.text(arg)).collect();
        for value in server.env.values_mut() {
            *value = self.text(value);
        }
        server
    }
}

/// All that a plugin runs, and what it hands to that, in small letters: the disk
/// does not tell `Setup.md` from `setup.md`.
fn commands(pack: &Pack) -> Vec<String> {
    let servers = pack.mcp_servers.iter().flat_map(|server| {
        let words = std::iter::once(&server.command).chain(&server.args);
        words.chain(server.env.values())
    });
    let hooks = pack.hooks.iter().map(|hook| &hook.command);
    servers
        .chain(hooks)
        .map(|text| text.to_lowercase())
        .collect()
}

/// `texts`: the files of `new` that were handed on as text for a model.
pub(super) fn between(old: &Side, new: &Side, texts: &BTreeSet<String>) -> PluginChanges {
    let moved = Moved { old, new };
    let mut out = PluginChanges::default();
    servers(&moved, &mut out);
    hooks(&moved, &mut out);
    // So far only what runs.
    out.needs_confirm = !out.is_none();

    let same_files = |name: &String| {
        let read = |files: &Files| -> BTreeMap<String, (bool, Vec<u8>)> {
            let each = files.iter().map(|(path, file)| {
                let text = file.text().filter(|_| is_markdown(path));
                let bytes = text.map_or(file.bytes.clone(), |t| moved.text(t).into_bytes());
                (path.clone(), (file.executable, bytes))
            });
            each.collect()
        };
        match (old.skills.get(name), new.skills.get(name)) {
            (Some(old), Some(new)) => read(old) == read(new),
            _ => false,
        }
    };
    let names = |pack: &Pack| pack.skills.iter().cloned().collect();
    listed(
        "技能",
        names(old.pack),
        names(new.pack),
        &same_files,
        &mut out,
    );

    let prompts = |pack: &Pack| -> BTreeMap<String, (String, String)> {
        let all = pack.commands.iter();
        all.map(|c| (c.name.clone(), (c.description.clone(), moved.text(&c.body))))
            .collect()
    };
    let (before, after) = (prompts(old.pack), prompts(new.pack));
    let same = |name: &String| before.get(name) == after.get(name);
    let names = |all: &BTreeMap<String, _>| all.keys().cloned().collect();
    listed("命令", names(&before), names(&after), &same, &mut out);

    roles(&moved, &mut out);

    // Markdown that was only ever text runs nothing, and neither does one that
    // is gone. Any other file can be run by a hook, a server, or a script of
    // theirs, whatever it is called.
    let run = [commands(old.pack), commands(new.pack)].concat();
    let in_a_command = |path: &str| {
        let name = last(path).to_lowercase();
        run.iter().any(|command| command.contains(&name))
    };
    let executable =
        |(before, now): Pair| [before, now].iter().flatten().any(|file| file.executable);
    let only_text = |path: &String, pair: Pair| {
        is_markdown(path)
            && (pair.1.is_none() || texts.contains(path))
            && !executable(pair)
            && !in_a_command(path)
    };
    let paths: BTreeSet<&String> = old.source.keys().chain(new.source.keys()).collect();
    let mut asks = Vec::new();
    for path in paths {
        let pair = (old.source.get(path), new.source.get(path));
        if pair.0 == pair.1 {
            continue;
        }
        out.files += 1;
        if !only_text(path, pair) {
            // The first are named in any case.
            let rank = match pair {
                _ if in_a_command(path) => 0,
                _ if executable(pair) => 1,
                (Some(_), Some(_)) => 2,
                _ => 3,
            };
            asks.push((rank, path, pair));
        }
    }
    out.needs_confirm |= !asks.is_empty();
    asks.sort_by_key(|(rank, ..)| *rank);
    let first = asks.iter().filter(|(rank, ..)| *rank == 0).count();
    let shown = asks.len().min(first.max(MOST_FILES));
    for (_, path, pair) in &asks[..shown] {
        let list = match pair {
            (None, _) => &mut out.added,
            (_, None) => &mut out.removed,
            _ => &mut out.changed,
        };
        list.push(format!("文件 {path}"));
    }
    if asks.len() > shown {
        out.changed
            .push(format!("另外 {} 个文件", asks.len() - shown));
    }
    out
}

/// A file before and after.
type Pair<'a> = (Option<&'a File>, Option<&'a File>);

/// More than this are counted: a new version can bring a whole tree.
const MOST_FILES: usize = 20;

fn listed(
    kind: &str,
    old: BTreeSet<String>,
    new: BTreeSet<String>,
    same: &dyn Fn(&String) -> bool,
    out: &mut PluginChanges,
) {
    let called = |name: &String| format!("{kind} {name}");
    out.added.extend(new.difference(&old).map(called));
    out.removed.extend(old.difference(&new).map(called));
    let both = new.intersection(&old).filter(|name| !same(name));
    out.changed.extend(both.map(called));
}

/// What it runs or connects to, in one line.
fn line(server: &PackServer) -> String {
    if let Some(url) = &server.url {
        return url.clone();
    }
    let words = std::iter::once(&server.command).chain(&server.args);
    words.map(|word| quoted(word)).collect::<Vec<_>>().join(" ")
}

fn servers(moved: &Moved, out: &mut PluginChanges) {
    let find = |pack: &Pack, name: &str| -> Option<PackServer> {
        pack.mcp_servers.iter().find(|s| s.name == name).cloned()
    };
    for server in &moved.old.pack.mcp_servers {
        if find(moved.new.pack, &server.name).is_none() {
            out.removed.push(format!("MCP 服务器 {}", server.name));
        }
    }
    for server in &moved.new.pack.mcp_servers {
        let name = &server.name;
        let now = line(server);
        let Some(old) = find(moved.old.pack, name) else {
            out.added.push(format!("MCP 服务器 {name}：{now}"));
            continue;
        };
        let old = moved.server(&old);
        let before = line(&old);
        if before != now {
            out.changed
                .push(format!("MCP 服务器 {name}：{before} → {now}"));
        }
        // A header's value is a key; a variable's can be part of what is run,
        // under a name that sounds like a key's.
        let variable: Said = &|name, value| format!("{name}={}", quoted(value));
        let header: Said = &|name, _| name.to_string();
        for (what, before, now, say) in [
            ("变量", &old.env, &server.env, variable),
            ("请求头", &old.headers, &server.headers, header),
        ] {
            if let Some(said) = named_changes(before, now, say) {
                out.changed
                    .push(format!("MCP 服务器 {name} 的{what}：{said}"));
            }
        }
    }
}

/// How a name with its value is written.
type Said<'a> = &'a dyn Fn(&str, &str) -> String;

fn named_changes(
    old: &BTreeMap<String, String>,
    new: &BTreeMap<String, String>,
    say: Said,
) -> Option<String> {
    let said = |(name, value): (&String, &String)| say(name, value);
    let added = new.iter().filter(|(name, _)| !old.contains_key(*name));
    let gone = old.keys().filter(|name| !new.contains_key(*name));
    let other = new
        .iter()
        .filter(|(name, value)| old.get(*name).is_some_and(|before| before != *value));
    let said: Vec<String> = [
        ("加了", added.map(said).collect::<Vec<_>>()),
        ("去掉了", gone.cloned().collect()),
        ("改了", other.map(said).collect()),
    ]
    .into_iter()
    .filter(|(_, names)| !names.is_empty())
    .map(|(what, names)| format!("{what} {}", names.join("、")))
    .collect();
    (!said.is_empty()).then(|| said.join("；"))
}

fn hooks(moved: &Moved, out: &mut PluginChanges) {
    let exports = moved.new.places.exports();
    // Where it is run, and what is run there; ours in front is the same for all.
    let read = |hook: &PackHook, command: String| {
        let moment = pack_hooks::moment(&hook.event);
        let at = match &hook.matcher {
            Some(matcher) => format!("Hook {moment}（{matcher}）"),
            None => format!("Hook {moment}"),
        };
        let command = command.strip_prefix(&exports).unwrap_or(&command);
        let limit = hook.timeout_secs.map(|s| format!("（最多 {s} 秒）"));
        let line = format!("{command}{}", limit.unwrap_or_default());
        let settings = hook.claude.iter();
        let settings: BTreeMap<String, String> = settings
            .map(|(name, value)| (name.clone(), Value::to_string(value)))
            .collect();
        (at, line, settings)
    };
    let setting: Said = &|name, value| format!("{name}: {value}");
    let whole = |line: &str, settings: &BTreeMap<String, String>| {
        let settings: Vec<String> = settings.iter().map(|(n, v)| setting(n, v)).collect();
        match settings.is_empty() {
            true => line.to_string(),
            false => format!("{line}（{}）", settings.join("；")),
        }
    };
    let old = moved.old.pack.hooks.iter();
    let mut gone: Vec<_> = old.map(|h| read(h, moved.text(&h.command))).collect();
    let mut come = Vec::new();
    for hook in &moved.new.pack.hooks {
        let hook = read(hook, hook.command.clone());
        match gone.iter().position(|old| *old == hook) {
            Some(at) => drop(gone.remove(at)),
            None => come.push(hook),
        }
    }
    // The same command there with other settings: only those are different.
    come.retain(|(at, line, settings)| {
        let same = |old: &(String, String, _)| old.0 == *at && old.1 == *line;
        let Some(place) = gone.iter().position(same) else {
            return true;
        };
        let (.., before) = gone.remove(place);
        let said = named_changes(&before, settings, setting).unwrap_or_default();
        out.changed.push(format!("{at}：{line} 的设置：{said}"));
        false
    });
    for (at, line, settings) in come {
        let now = whole(&line, &settings);
        // One in the same place has become this one.
        match gone.iter().position(|(old, ..)| *old == at) {
            Some(place) => {
                let (_, before, settings) = gone.remove(place);
                let before = whole(&before, &settings);
                out.changed.push(format!("{at}：{before} → {now}"));
            }
            None => out.added.push(format!("{at}：{now}")),
        }
    }
    let gone = gone
        .into_iter()
        .map(|(at, before, settings)| format!("{at}：{}", whole(&before, &settings)));
    out.removed.extend(gone);
}

fn roles(moved: &Moved, out: &mut PluginChanges) {
    let find = |pack: &Pack, id: &str| pack.roles.iter().find(|role| role.id == id).cloned();
    for role in &moved.old.pack.roles {
        if find(moved.new.pack, &role.id).is_none() {
            out.removed.push(format!("角色 {}", role.id));
        }
    }
    for role in &moved.new.pack.roles {
        let Some(mut old) = find(moved.old.pack, &role.id) else {
            out.added.push(format!("角色 {}", role.id));
            continue;
        };
        old.instruction = moved.text(&old.instruction);
        if old == *role {
            continue;
        }
        let limit = match (old.permission == "plan", role.permission == "plan") {
            (true, false) => "：从只读变成可以改文件",
            (false, true) => "：从可以改文件变成只读",
            _ => "",
        };
        out.changed.push(format!("角色 {}{limit}", role.id));
    }
}
