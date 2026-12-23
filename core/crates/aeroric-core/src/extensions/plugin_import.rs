//! 2026-12-23: a Claude Code plugin, read as a capability pack. The rules for
//! where its parts are come from Claude Code's own (plugins-reference: a
//! manifest key replaces, adds to or joins the usual folder); what a pack
//! cannot carry is listed with why. Only reads files in memory and runs nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use aeroric_protocol::delegation::{Role, Workspace};
use aeroric_protocol::packs::{Pack, PackCommand, PackHook};
use aeroric_protocol::ProtocolFamily;
use regex::Regex;
use serde_json::{Map, Value};
use serde_yaml_ng::{Mapping, Value as Yaml};

use super::plugin_tree::{below, inside, left_out, File, Files, Tree};
use super::{mcp_import, pack_hooks, packs, user_config};

const MANIFEST: &str = ".claude-plugin/plugin.json";
pub(super) const MARKETPLACE: &str = ".claude-plugin/marketplace.json";
const SERVERS: &str = ".mcp.json";
const HOOKS: &str = "hooks/hooks.json";

const ROOT: &str = "${CLAUDE_PLUGIN_ROOT}";
const DATA: &str = "${CLAUDE_PLUGIN_DATA}";
const OPTION: &str = "${user_config.";

const NEEDS_OPTIONS: &str = "要用到安装时填写的选项，还不支持";
const OUTSIDE: &str = "指到了插件外面";
const NOT_THERE: &str = "插件里没有这个文件";
const SAME_NAME: &str = "插件里有两个同名的，只带了前一个";
const UNREADABLE: &str = "看不懂这一项";
const BAD_NAME: &str = "名字只能用字母、数字、- 和 _";
const ODD_HEADER: &str = "看不懂它的头部";

/// A plugin that is in the repository of its marketplace.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Offered {
    pub name: String,
    pub description: String,
    /// Its folder in the repository, empty for the repository itself.
    pub folder: String,
    /// What the page sends back to choose it: the folder, with the name behind
    /// a `#` when another plugin has the same one.
    pub subdir: String,
    pub entry: Value,
}

/// The plugins a `marketplace.json` has in its own repository; those it takes
/// from elsewhere are not among them.
pub(super) fn marketplace(file: &File) -> Result<Vec<Offered>, String> {
    let read = json(file).map_err(|why| format!("读不懂 {MARKETPLACE}：{why}"))?;
    let text = |value: &Value, key: &str| {
        let text = value.get(key).and_then(Value::as_str);
        text.unwrap_or_default().trim().to_string()
    };
    let base = read.pointer("/metadata/pluginRoot").and_then(Value::as_str);
    let entries = read.get("plugins").and_then(Value::as_array);
    let mut offered: Vec<Offered> = Vec::new();
    for entry in entries.into_iter().flatten() {
        let Some(source) = entry.get("source").and_then(Value::as_str) else {
            continue;
        };
        // A bare name is a folder under `pluginRoot`.
        let folder = match base {
            Some(base) if !source.contains('/') && source != "." => format!("{base}/{source}"),
            _ => source.to_string(),
        };
        let Some(folder) = inside(&folder) else {
            continue;
        };
        offered.push(Offered {
            name: text(entry, "name"),
            description: text(entry, "description"),
            subdir: shown_folder(&folder).to_string(),
            folder,
            entry: entry.clone(),
        });
    }
    let folders: Vec<String> = offered.iter().map(|one| one.folder.clone()).collect();
    for one in &mut offered {
        if folders
            .iter()
            .filter(|folder| **folder == one.folder)
            .count()
            > 1
        {
            one.subdir = named_folder(one);
        }
    }
    Ok(offered)
}

fn shown_folder(folder: &str) -> &str {
    if folder.is_empty() {
        "."
    } else {
        folder
    }
}

fn named_folder(one: &Offered) -> String {
    format!("{}#{}", shown_folder(&one.folder), one.name)
}

/// Which plugin of a repository is meant.
#[derive(Debug, PartialEq)]
pub(super) enum Choice {
    Several(Vec<Offered>),
    One {
        folder: String,
        /// What to ask for again, none for a repository that is one plugin.
        subdir: Option<String>,
        /// What the marketplace says of it.
        entry: Option<Value>,
    },
}

pub(super) fn choose(offered: Vec<Offered>, subdir: Option<&str>) -> Result<Choice, String> {
    let one = |one: Offered, subdir: Option<String>| Choice::One {
        folder: one.folder,
        subdir,
        entry: Some(one.entry),
    };
    let Some(wanted) = subdir.map(str::trim).filter(|wanted| !wanted.is_empty()) else {
        if offered.len() > 1 {
            return Ok(Choice::Several(offered));
        }
        return Ok(match offered.into_iter().next() {
            Some(only) => {
                let subdir = (!only.folder.is_empty()).then(|| only.folder.clone());
                one(only, subdir)
            }
            None => Choice::One {
                folder: String::new(),
                subdir: None,
                entry: None,
            },
        });
    };
    let listed = offered
        .into_iter()
        .find(|offer| offer.subdir == wanted || named_folder(offer) == wanted);
    if let Some(listed) = listed {
        let subdir = (wanted != ".").then(|| wanted.to_string());
        return Ok(one(listed, subdir));
    }
    let folder = inside(wanted).ok_or("子文件夹要在仓库里面")?;
    Ok(Choice::One {
        subdir: (!folder.is_empty()).then(|| folder.clone()),
        folder,
        entry: None,
    })
}

/// What a plugin says of itself, its marketplace's part joined in.
#[derive(Debug, Default)]
pub(super) struct Manifest {
    pub id: String,
    /// As its tools and commands are called in Claude Code.
    name: String,
    /// As people read it.
    pub title: String,
    pub description: String,
    pub version: Option<String>,
    keys: Map<String, Value>,
    /// A marketplace's own folder with its skills listed: only those count.
    listed_skills_only: bool,
    /// The marketplace's hooks, which take the place of the plugin's for the
    /// same event.
    hooks_instead: Option<Value>,
}

/// `fallback`: the name of the plugin's folder or repository.
pub(super) fn manifest(
    files: &Files,
    entry: Option<&Value>,
    at_marketplace: bool,
    fallback: &str,
) -> Result<Manifest, String> {
    let own = match files.get(MANIFEST) {
        None => None,
        Some(file) => match json(file) {
            Ok(Value::Object(keys)) => Some(keys),
            Ok(_) => return Err(format!("读不懂 {MANIFEST}：最外层要是 {{ }}")),
            Err(why) => return Err(format!("读不懂 {MANIFEST}：{why}")),
        },
    };
    let entry = entry.and_then(Value::as_object);
    let text = |keys: Option<&Map<String, Value>>, key: &str| {
        let text = keys?.get(key)?.as_str()?.trim();
        (!text.is_empty()).then(|| text.to_string())
    };
    let name = text(own.as_ref(), "name")
        .or_else(|| text(entry, "name"))
        .unwrap_or_else(|| fallback.to_string());
    let mut read = Manifest {
        id: id_of(&name),
        title: text(entry, "displayName")
            .or_else(|| text(own.as_ref(), "displayName"))
            .unwrap_or_else(|| name.clone()),
        description: text(own.as_ref(), "description")
            .or_else(|| text(entry, "description"))
            .unwrap_or_default(),
        version: text(own.as_ref(), "version").or_else(|| text(entry, "version")),
        listed_skills_only: at_marketplace && entry.is_some_and(|entry| set(entry.get("skills"))),
        name,
        ..Manifest::default()
    };
    let (Some(mut keys), Some(entry)) = (own.clone(), entry) else {
        read.keys = own.or(entry.cloned()).unwrap_or_default();
        return Ok(read);
    };
    let says = |key: &str| set(entry.get(key));
    let parts = [
        "commands",
        "agents",
        "skills",
        "hooks",
        "outputStyles",
        "themes",
    ];
    if entry.get("strict") == Some(&Value::Bool(false)) && parts.iter().any(|key| says(key)) {
        return Err("插件自己和市场清单各写了一份内容，Claude Code 也不会加载它".into());
    }
    for key in ["commands", "agents", "skills"] {
        if !says(key) {
            continue;
        }
        // With nothing of its own said, the usual folder still counts.
        let mut all: Vec<Value> = match keys.get(key) {
            Some(own) => listed(own).into_iter().cloned().collect(),
            None if key == "skills" => Vec::new(),
            None => vec![Value::String(format!("./{key}"))],
        };
        all.extend(listed(&entry[key]).into_iter().cloned());
        keys.insert(key.into(), Value::Array(all));
    }
    for key in ["outputStyles", "themes"] {
        if says(key) {
            keys.insert(key.into(), entry[key].clone());
        }
    }
    read.hooks_instead = says("hooks").then(|| entry["hooks"].clone());
    read.keys = keys;
    Ok(read)
}

/// A pack's id from the plugin's name.
fn id_of(name: &str) -> String {
    let id: String = name
        .chars()
        .map(|c| match c {
            c if c.is_ascii_alphanumeric() || c == '_' => c,
            _ => '-',
        })
        .take(64)
        .collect();
    let id = id.trim_matches('-');
    if packs::valid_id(id) {
        return id.to_string();
    }
    use sha2::{Digest, Sha256};
    format!("plugin-{}", &format!("{:x}", Sha256::digest(name))[..8])
}

/// Where the plugin will be: what its variables stand for.
#[derive(Clone, Debug)]
pub(super) struct Places {
    /// The folder of this version's files.
    pub root: String,
    /// Kept from version to version.
    pub data: String,
}

impl Places {
    fn fill(&self, text: &str) -> String {
        text.replace(ROOT, &self.root).replace(DATA, &self.data)
    }

    /// The same in a line for the shell, where a path with a space or a quote
    /// in it has to stay one word.
    fn fill_shell(&self, command: &str) -> String {
        let mut out = String::with_capacity(command.len());
        let (mut single, mut double) = (false, false);
        let mut rest = command;
        while let Some(c) = rest.chars().next() {
            let found = [(ROOT, &self.root), (DATA, &self.data)]
                .into_iter()
                .find(|(name, _)| rest.starts_with(name));
            if let Some((name, value)) = found {
                if single {
                    out.push_str(&value.replace('\'', r"'\''"));
                } else if double {
                    for c in value.chars() {
                        if matches!(c, '"' | '$' | '`' | '\\') {
                            out.push('\\');
                        }
                        out.push(c);
                    }
                } else {
                    out.push_str(&quoted(value));
                }
                rest = &rest[name.len()..];
                continue;
            }
            out.push(c);
            rest = &rest[c.len_utf8()..];
            match c {
                '\'' if !double => single = !single,
                '"' if !single => double = !double,
                '\\' if !single => {
                    if let Some(next) = rest.chars().next() {
                        out.push(next);
                        rest = &rest[next.len_utf8()..];
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// What goes in front of a hook's command: a session has the two variables
    /// only for Aeroric's own plugin, and a script may read them. A session that
    /// is still open when its version goes, with an update or with the plugin,
    /// runs nothing more: `python3 gone.py` ends with 2, and that refuses every
    /// step. The page takes this off again (`HookText.plain`).
    pub fn exports(&self) -> String {
        format!(
            "export CLAUDE_PLUGIN_ROOT={}; export CLAUDE_PLUGIN_DATA={}; \
             [ -d \"$CLAUDE_PLUGIN_ROOT\" ] || exit 0; ",
            quoted(&self.root),
            quoted(&self.data)
        )
    }
}

/// One word for the shell.
pub(super) fn quoted(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+=:,@%".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        return word.to_string();
    }
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// The plugin as a pack, and the files it is to have.
#[derive(Debug, Default)]
pub(super) struct Imported {
    /// Its header values are in memory only.
    pub pack: Pack,
    /// By the skill's name: what goes in its folder.
    pub skills: BTreeMap<String, Files>,
    /// The plugin's own files, without the header values written in them.
    pub source: Files,
    /// Those of `source` that were handed on as text for a model.
    pub texts: BTreeSet<String>,
}

pub(super) fn import(tree: &Tree, manifest: &Manifest, places: &Places) -> Imported {
    let mut reader = Reader {
        source: without_header_values(&tree.files, &manifest.keys),
        manifest,
        places,
        pack: Pack {
            id: manifest.id.clone(),
            name: manifest.title.clone(),
            description: manifest.description.clone(),
            enabled: true,
            left_out: tree.left_out.clone(),
            ..Pack::default()
        },
        skills: BTreeMap::new(),
        texts: BTreeSet::new(),
        files: &tree.files,
    };
    reader.skills();
    reader.commands();
    reader.agents();
    reader.servers();
    reader.hooks();
    reader.others();
    Imported {
        pack: reader.pack,
        skills: reader.skills,
        source: reader.source,
        texts: reader.texts,
    }
}

/// It gives a session nothing.
pub(super) fn is_empty(imported: &Imported) -> bool {
    let pack = &imported.pack;
    pack.skills.is_empty()
        && pack.commands.is_empty()
        && pack.roles.is_empty()
        && pack.mcp_servers.is_empty()
        && pack.hooks.is_empty()
}

struct Reader<'a> {
    files: &'a Files,
    source: Files,
    manifest: &'a Manifest,
    places: &'a Places,
    pack: Pack,
    skills: BTreeMap<String, Files>,
    texts: BTreeSet<String>,
}

impl Reader<'_> {
    fn leave(&mut self, kind: &str, name: &str, reason: impl Into<String>) {
        self.pack.left_out.push(left_out(kind, name, reason));
    }

    fn says(&self, key: &str) -> Option<&Value> {
        let value = self.manifest.keys.get(key);
        value.filter(|value| set(Some(value)))
    }

    /// The names right below `folder`.
    fn names_in(&self, folder: &str) -> Vec<String> {
        let below = self.files.keys().filter_map(|path| below(path, folder));
        let mut names: Vec<String> = below
            .filter_map(|path| path.split('/').next())
            .map(str::to_string)
            .collect();
        names.dedup();
        names
    }

    fn has_folder(&self, folder: &str) -> bool {
        !self.names_in(folder).is_empty()
    }

    /// The names and folders of its skills.
    fn skill_folders(&mut self) -> Vec<(String, String)> {
        let holds = |folder: &str| self.files.contains_key(&joined(folder, "SKILL.md"));
        let inside_of = |folder: &str| -> Vec<(String, String)> {
            let names = self.names_in(folder).into_iter();
            names
                .map(|name| (name.clone(), joined(folder, &name)))
                .filter(|(_, folder)| holds(folder))
                .collect()
        };
        let mut found = Vec::new();
        let mut wrong = Vec::new();
        if !self.manifest.listed_skills_only {
            found.extend(inside_of("skills"));
        }
        // The plugin is one skill.
        let itself = || (self.manifest.id.clone(), String::new());
        match self.says("skills") {
            None if !self.has_folder("skills") && holds("") => found.push(itself()),
            None => {}
            Some(places) => {
                for place in listed(places) {
                    let written = place.as_str().unwrap_or_default();
                    let Some(folder) = inside(written) else {
                        wrong.push((written.to_string(), OUTSIDE));
                        continue;
                    };
                    let more = match holds(&folder) {
                        true if folder.is_empty() => vec![itself()],
                        true => vec![(last(&folder).to_string(), folder.clone())],
                        false => inside_of(&folder),
                    };
                    if more.is_empty() {
                        wrong.push((written.to_string(), "里面没有 SKILL.md"));
                    }
                    found.extend(more);
                }
            }
        }
        for (name, why) in wrong {
            self.leave("skill", &name, why);
        }
        let mut seen = Vec::new();
        found.retain(|(_, folder)| {
            let new = !seen.contains(folder);
            seen.push(folder.clone());
            new
        });
        found
    }

    fn skills(&mut self) {
        for (name, folder) in self.skill_folders() {
            match self.skill(&name, &folder) {
                Ok((files, dropped, plugin_inside)) => {
                    let texts = files.keys().filter(|path| is_markdown(path));
                    self.texts.extend(texts.map(|path| joined(&folder, path)));
                    self.pack.skills.push(name.clone());
                    self.skills.insert(name.clone(), files);
                    self.without_settings("skill", &name, &dropped);
                    if plugin_inside {
                        let why =
                            "带了，但去掉了里面的 .claude-plugin，它会让这个技能变成另一个插件";
                        self.leave("skill", &name, why);
                    }
                }
                Err(why) => self.leave("skill", &name, why),
            }
        }
    }

    /// The files of the skill in `folder`, the settings it lost, and whether it
    /// had a plugin of its own in it ([`packs::makes_a_plugin`]).
    fn skill(&self, name: &str, folder: &str) -> Result<(Files, Vec<&'static str>, bool), String> {
        self.free(name)?;
        let mut dropped = Vec::new();
        let mut plugin_inside = false;
        let mut files = Files::new();
        for (path, file) in &self.source {
            let Some(path) = below(path, folder) else {
                continue;
            };
            // A plugin that is a skill itself: not what describes the plugin.
            if folder.is_empty() && (path.starts_with(".claude-plugin/") || path == SERVERS) {
                continue;
            }
            if packs::makes_a_plugin(path) {
                plugin_inside = true;
                continue;
            }
            let mut file = file.clone();
            if path == "SKILL.md" {
                let text = file.text().ok_or("SKILL.md 不是文字文件")?;
                let (text, lost) = self.document(text)?.written()?;
                dropped = lost;
                file.bytes = text.into_bytes();
            } else if is_markdown(path) {
                if let Some(text) = file.text() {
                    file.bytes = self.said(text).into_bytes();
                }
            }
            files.insert(path.to_string(), file);
        }
        Ok((files, dropped, plugin_inside))
    }

    /// The name can be a skill's, and no other skill or command has it. The
    /// disk does not tell `Deploy` from `deploy`.
    fn free(&self, name: &str) -> Result<(), String> {
        if !packs::valid_id(name) {
            return Err(BAD_NAME.into());
        }
        let commands = self.pack.commands.iter().map(|command| &command.name);
        let mut taken = self.pack.skills.iter().chain(commands);
        match taken.any(|taken| taken.eq_ignore_ascii_case(name)) {
            true => Err(SAME_NAME.into()),
            false => Ok(()),
        }
    }

    /// Text for a model, with the plugin's variables filled in and its tools
    /// under the names they have here.
    fn said(&self, text: &str) -> String {
        self.places.fill(&self.tools(text))
    }

    /// Claude Code calls a plugin's tool `mcp__plugin_<plugin>_<server>__<tool>`,
    /// and one of a pack `mcp__<server>__<tool>`.
    fn tools(&self, text: &str) -> String {
        text.replace(&format!("mcp__plugin_{}_", self.manifest.name), "mcp__")
    }

    /// A Markdown document that can be handed on: it needs no option and runs
    /// nothing before the model reads it.
    fn document(&self, text: &str) -> Result<Document, String> {
        if text.contains(OPTION) {
            return Err(NEEDS_OPTIONS.into());
        }
        if runs_commands(text) {
            return Err("正文里有打开时就运行的命令（!`…`），不带".into());
        }
        let (front, body) = split(text)?;
        Ok(Document {
            headed: front.is_some(),
            front: front.map(Front::read).transpose()?.unwrap_or_default(),
            body: self.said(body),
        })
    }

    fn without_settings(&mut self, kind: &str, name: &str, keys: &[&str]) {
        if !keys.is_empty() {
            let why = format!("带了，但去掉了头部的 {}", keys.join("、"));
            self.leave(kind, name, why);
        }
    }

    /// The Markdown files that `key` names, or those of its usual folder, each
    /// with its name and the folders it is in joined by `-`.
    fn documents(&mut self, key: &str, kind: &str) -> (Vec<(String, String)>, Vec<Value>) {
        let mut found = Vec::new();
        let mut described = Vec::new();
        let usual = Value::String(format!("./{key}"));
        let said = self.says(key).cloned();
        let named = said.is_some();
        let mut wrong = Vec::new();
        for place in listed(said.as_ref().unwrap_or(&usual)) {
            let Some(written) = place.as_str() else {
                described.push(place.clone());
                continue;
            };
            let Some(path) = inside(written) else {
                wrong.push((written.to_string(), OUTSIDE));
                continue;
            };
            if self.files.contains_key(&path) {
                found.push((stem(last(&path)).to_string(), path));
                continue;
            }
            let files = self.files.keys().filter(|file| is_markdown(file));
            let more: Vec<(String, String)> = files
                .filter_map(|file| Some((below(file, &path)?, file)))
                .map(|(name, file)| (stem(name).replace('/', "-"), file.clone()))
                .collect();
            if more.is_empty() && named {
                wrong.push((written.to_string(), NOT_THERE));
            }
            found.extend(more);
        }
        for (name, why) in wrong {
            self.leave(kind, &name, why);
        }
        (found, described)
    }

    fn text_of(&self, path: &str) -> Result<&str, String> {
        let file = self.files.get(path).ok_or(NOT_THERE)?;
        file.text().ok_or_else(|| "不是文字文件".to_string())
    }

    fn commands(&mut self) {
        let (files, described) = self.documents("commands", "command");
        for (name, path) in files {
            let made = self
                .text_of(&path)
                .and_then(|text| self.command(&name, text));
            self.texts.extend(made.is_ok().then_some(path));
            self.add_command(&name, made, &Map::new());
        }
        for (name, about) in described.iter().filter_map(Value::as_object).flatten() {
            let nothing = Map::new();
            let about = about.as_object().unwrap_or(&nothing);
            let text = |key: &str| about.get(key).and_then(Value::as_str);
            let made = match (text("content"), text("source")) {
                (Some(content), None) => self.command(name, content),
                (None, Some(source)) => inside(source)
                    .ok_or_else(|| OUTSIDE.to_string())
                    .and_then(|path| self.text_of(&path))
                    .and_then(|text| self.command(name, text)),
                _ => Err(UNREADABLE.into()),
            };
            let file = text("source").and_then(inside);
            self.texts.extend(file.filter(|_| made.is_ok()));
            self.add_command(name, made, about);
        }
    }

    fn command(&self, name: &str, text: &str) -> Result<(PackCommand, Vec<&'static str>), String> {
        self.free(name)?;
        let document = self.document(text)?;
        if document.body.trim().is_empty() {
            return Err("正文是空的".into());
        }
        let made = PackCommand {
            name: name.to_string(),
            description: self.said(&document.front.text("description")),
            body: document.body.trim().to_string(),
        };
        // Only a name and a description go with a command.
        let lost = document.front.has(&[
            "allowed-tools",
            "disallowed-tools",
            "hooks",
            "model",
            "effort",
            "context",
            "agent",
            "disable-model-invocation",
        ]);
        Ok((made, lost))
    }

    /// `about`: what the manifest says of a command it describes in place.
    fn add_command(
        &mut self,
        name: &str,
        made: Result<(PackCommand, Vec<&'static str>), String>,
        about: &Map<String, Value>,
    ) {
        match made {
            Ok((mut command, mut lost)) => {
                if let Some(description) = about.get("description").and_then(Value::as_str) {
                    command.description = description.to_string();
                }
                for (key, called) in [("allowedTools", "allowed-tools"), ("model", "model")] {
                    if set(about.get(key)) && !lost.contains(&called) {
                        lost.push(called);
                    }
                }
                self.pack.commands.push(command);
                self.without_settings("command", name, &lost);
            }
            Err(why) => self.leave("command", name, why),
        }
    }

    fn agents(&mut self) {
        let (files, _) = self.documents("agents", "role");
        for (name, path) in files {
            match self.text_of(&path).and_then(|text| self.role(&name, text)) {
                Ok((role, lost)) => {
                    let name = role.id.clone();
                    self.texts.insert(path);
                    self.pack.roles.push(role);
                    self.without_settings("role", &name, &lost);
                }
                Err(why) => self.leave("role", &name, why),
            }
        }
    }

    fn role(&self, file: &str, text: &str) -> Result<(Role, Vec<&'static str>), String> {
        let document = self.document(text)?;
        let front = &document.front;
        let name = match front.text("name") {
            name if name.is_empty() => file.to_string(),
            name => name,
        };
        let description = front.text("description");
        if description.is_empty() {
            return Err("头部没有写 description".into());
        }
        if document.body.trim().is_empty() {
            return Err("正文是空的".into());
        }
        let id = id_of(&name);
        let mut roles = self.pack.roles.iter();
        if roles.any(|role| role.id.eq_ignore_ascii_case(&id)) {
            return Err(SAME_NAME.into());
        }
        // Dropping a limit would let the agent do more than its author wrote.
        let read_only = match front.tools()? {
            None => false,
            Some(tools) if tools.iter().all(|tool| READ_ONLY.contains(&tool.as_str())) => true,
            Some(_) => return Err(LIMITED.into()),
        };
        if !front
            .has(&["disallowedTools", "disallowed-tools"])
            .is_empty()
        {
            return Err(LIMITED.into());
        }
        let role = Role {
            id,
            name,
            description,
            instruction: document.body.trim().to_string(),
            permission: if read_only { "plan" } else { "auto_edit" }.into(),
            workspace: if read_only {
                Workspace::ReadOnly
            } else {
                Workspace::Shared
            },
            ..Role::default()
        };
        let lost = front.has(&[
            "model",
            "effort",
            "maxTurns",
            "skills",
            "memory",
            "background",
            "isolation",
        ]);
        Ok((role, lost))
    }

    /// What the file at `path` holds, by the manifest's word.
    fn settings(&self, path: &str) -> Result<Value, String> {
        json(self.files.get(path).ok_or(NOT_THERE)?)
    }

    fn servers(&mut self) {
        // Each place they can be in, with what it holds.
        let mut places: Vec<(String, Result<Value, String>)> = Vec::new();
        if self.files.contains_key(SERVERS) {
            places.push((SERVERS.into(), self.settings(SERVERS)));
        }
        for place in self.says("mcpServers").map(listed).unwrap_or_default() {
            let Some(written) = place.as_str() else {
                places.push((MANIFEST.into(), Ok(place.clone())));
                continue;
            };
            let bundle = [".mcpb", ".dxt"].iter().any(|end| written.ends_with(end));
            let held = if bundle || written.starts_with("https://") {
                Err("是打包好的服务器（.mcpb、.dxt），还不支持".to_string())
            } else {
                match inside(written) {
                    Some(path) => self.settings(&path),
                    None => Err(OUTSIDE.to_string()),
                }
            };
            places.push((written.to_string(), held));
        }
        // One declared later takes the place of an earlier one.
        let mut found: BTreeMap<String, Value> = BTreeMap::new();
        for (place, held) in places {
            let held = held.and_then(|config| {
                let servers = config.get("mcpServers").unwrap_or(&config).as_object();
                servers.cloned().ok_or_else(|| UNREADABLE.to_string())
            });
            match held {
                Ok(servers) => found.extend(servers),
                Err(why) => self.leave("mcpServer", &place, why),
            }
        }
        for (name, mut entry) in found {
            each_text(&mut entry, &|text| self.places.fill(text));
            if let Some(why) = still_open(&entry) {
                self.leave("mcpServer", &name, why);
                continue;
            }
            let (mut server, problem) = mcp_import::server(&name, &entry);
            if let Some(why) = problem {
                self.leave("mcpServer", &name, why);
                continue;
            }
            if server.url.is_none() {
                let places = [
                    ("CLAUDE_PLUGIN_ROOT", &self.places.root),
                    ("CLAUDE_PLUGIN_DATA", &self.places.data),
                ];
                for (name, place) in places {
                    let env = server.env.entry(name.to_string());
                    env.or_insert_with(|| place.clone());
                }
            }
            if let Some(about) = entry.get("description").and_then(Value::as_str) {
                server.description = about.to_string();
            }
            self.pack.mcp_servers.push(server);
        }
    }

    fn hooks(&mut self) {
        let mut places: Vec<(String, Result<Value, String>)> = Vec::new();
        let mut files = Vec::new();
        if self.files.contains_key(HOOKS) {
            files.push(HOOKS.to_string());
        }
        for place in self.says("hooks").map(listed).unwrap_or_default() {
            match place.as_str() {
                // Written in place it is the events themselves.
                None => {
                    let events = place.get("hooks").unwrap_or(place);
                    places.push((MANIFEST.into(), Ok(events.clone())));
                }
                Some(written) => match inside(written) {
                    // The usual file named once more is still one file.
                    Some(path) if files.contains(&path) => {}
                    Some(path) => files.push(path),
                    None => places.push((written.to_string(), Err(OUTSIDE.to_string()))),
                },
            }
        }
        for path in files.into_iter().rev() {
            let held = self.settings(&path);
            let held = held.map(|config| config.get("hooks").cloned().unwrap_or_default());
            places.insert(0, (path, held));
        }
        let mut found: Vec<(String, Value)> = Vec::new();
        for (place, held) in places {
            match held {
                Ok(Value::Object(events)) => found.extend(events),
                Ok(_) => self.leave("hook", &place, UNREADABLE),
                Err(why) => self.leave("hook", &place, why),
            }
        }
        match &self.manifest.hooks_instead {
            None => {}
            Some(Value::Object(events)) => {
                found.retain(|(event, _)| !events.contains_key(event));
                found.extend(events.clone());
            }
            Some(_) => self.leave("hook", MARKETPLACE, UNREADABLE),
        }
        for (event, groups) in found {
            for group in listed(&groups) {
                let handlers = group.get("hooks").map(listed).unwrap_or_default();
                if handlers.is_empty() {
                    self.leave("hook", &event, UNREADABLE);
                }
                for handler in handlers {
                    match self.hook(&event, group.get("matcher"), handler) {
                        Ok(hook) => self.pack.hooks.push(hook),
                        Err(why) => self.leave("hook", &event, why),
                    }
                }
            }
        }
    }

    fn hook(
        &self,
        event: &str,
        matcher: Option<&Value>,
        handler: &Value,
    ) -> Result<PackHook, String> {
        let ours = camel(event);
        if pack_hooks::event_in(ProtocolFamily::Claude, &ours).is_none() {
            return Err("这个时机还不支持".into());
        }
        let handler = handler.as_object().ok_or(UNREADABLE)?;
        match handler.get("type").and_then(Value::as_str) {
            Some("command") => {}
            Some(kind) => {
                let kind = super::secret_text::cut(kind, 40);
                return Err(format!("类型是 {kind}，只支持运行命令的"));
            }
            None => return Err("没有写类型".into()),
        }
        // A pack has a place for the first. The next change nothing here:
        // `powershell` is for Windows, `bash` is what a Mac uses in any case,
        // Claude Code reads `once` in a skill's header alone, and the last are
        // as if they were not written. Every other setting can change when it
        // runs or what its answer does, and goes to Claude as it is.
        let known = |key: &str, value: &Value| match key {
            "type" | "command" | "args" | "timeout" => true,
            "statusMessage" | "powershell" | "once" => true,
            "shell" => value == "bash",
            "if" => value == "",
            "async" | "asyncRewake" => *value == false,
            _ => false,
        };
        let mut claude = handler.clone();
        claude.retain(|key, value| !value.is_null() && !known(key, value));
        if let Some(why) = pack_hooks::settings_problem(&claude) {
            return Err(why);
        }
        for (key, value) in &claude {
            if value.to_string().contains(OPTION) {
                return Err(NEEDS_OPTIONS.into());
            }
            // Claude Code fills variables into the command alone, and Aeroric's
            // plugin is another one: here it would mean something else.
            let mut here = value.clone();
            each_text(&mut here, &|text| self.said(text));
            if here != *value {
                return Err(format!("设置 {key} 里写了插件的变量或工具名，在这里对不上"));
            }
        }
        let command = handler.get("command").and_then(Value::as_str);
        let command = command.unwrap_or_default().trim();
        if command.is_empty() || command.contains('\0') {
            return Err("没有写要运行的命令".into());
        }
        if command.contains("CLAUDE_PLUGIN_OPTION_") {
            return Err(NEEDS_OPTIONS.into());
        }
        let line = match handler.get("args") {
            None | Some(Value::Null) => self.places.fill_shell(command),
            // With arguments it runs without a shell: each is one word.
            Some(args) => {
                let args = args.as_array().ok_or("args 不是一组参数")?;
                let mut words = vec![quoted(&self.places.fill(command))];
                for arg in args {
                    let arg = arg.as_str().ok_or("args 里有不是文字的内容")?;
                    words.push(quoted(&self.places.fill(arg)));
                }
                words.join(" ")
            }
        };
        if let Some(why) = still_open(&Value::String(line.clone())) {
            return Err(why);
        }
        let matcher = match matcher {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) if text.is_empty() || text == "*" => None,
            // Claude Code does not look at one for these two.
            Some(_) if matches!(&*ours, "userPromptSubmit" | "stop") => None,
            Some(Value::String(text)) => Some(self.tools(text)),
            Some(_) => return Err("看不懂它的 matcher".into()),
        };
        let timeout = match handler.get("timeout") {
            None | Some(Value::Null) => None,
            Some(value) => {
                let seconds = value.as_f64().filter(|seconds| *seconds > 0.0);
                Some(seconds.ok_or("看不懂它的 timeout")?.ceil() as u64)
            }
        };
        Ok(PackHook {
            event: ours,
            command: format!("{}{line}", self.places.exports()),
            matcher,
            timeout_secs: timeout,
            claude,
        })
    }

    /// The kinds a pack has no place for.
    fn others(&mut self) {
        let kinds = [
            (
                "lspServer",
                "lspServers",
                ".lsp.json",
                "语言服务器（LSP）还不支持",
            ),
            (
                "outputStyle",
                "outputStyles",
                "output-styles",
                "输出样式还不支持",
            ),
            ("theme", "themes", "themes", "主题还不支持"),
            (
                "monitor",
                "monitors",
                "monitors/monitors.json",
                "监视器还不支持",
            ),
            ("workflow", "workflows", "workflows", "工作流还不支持"),
            ("channel", "channels", "", "消息通道还不支持"),
            ("bin", "", "bin", "里面的程序不会加进命令行的 PATH"),
        ];
        let experimental = self.says("experimental").cloned().unwrap_or_default();
        for (kind, key, place, why) in kinds {
            let there =
                !place.is_empty() && (self.files.contains_key(place) || self.has_folder(place));
            if there {
                self.leave(kind, place, why);
            } else if self.says(key).is_some() || set(experimental.get(key)) {
                self.leave(kind, key, why);
            }
        }
        for one in self.says("dependencies").cloned().iter().flat_map(listed) {
            let name = one.as_str().or_else(|| one.get("name")?.as_str());
            let why = "是它要用的另一个插件，不会自动装";
            self.leave("dependency", name.unwrap_or("dependencies"), why);
        }
        let package = self
            .files
            .get("package.json")
            .and_then(|file| json(file).ok());
        let packages = package
            .as_ref()
            .and_then(|package| package.get("dependencies"));
        if set(packages) && !self.has_folder("node_modules") {
            let why = "它要用的 npm 包不会自动装，用到它们的命令会失败";
            self.leave("dependency", "package.json", why);
        }
        let options = self.says("userConfig").and_then(Value::as_object).cloned();
        for name in options.unwrap_or_default().keys() {
            self.leave("option", name, "安装时要填写的选项，还不支持");
        }
    }
}

const READ_ONLY: [&str; 5] = ["Read", "Grep", "Glob", "WebFetch", "WebSearch"];
const LIMITED: &str = "限制了能用的工具，带进来会丢掉这条限制";

/// Claude Code's name of an event as a pack writes it.
fn camel(event: &str) -> String {
    let mut chars = event.chars();
    match chars.next() {
        Some(first) => first.to_ascii_lowercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

fn joined(folder: &str, name: &str) -> String {
    match folder {
        "" => name.to_string(),
        folder => format!("{folder}/{name}"),
    }
}

pub(super) fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub(super) fn is_markdown(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".md")
}

fn stem(name: &str) -> &str {
    match is_markdown(name) {
        true => &name[..name.len() - 3],
        false => name,
    }
}

fn json(file: &File) -> Result<Value, String> {
    let text = file.text().ok_or("不是文字文件")?;
    user_config::parse_json(text)
}

/// One, or several in a list.
fn listed(value: &Value) -> Vec<&Value> {
    match value {
        Value::Null => Vec::new(),
        Value::Array(all) => all.iter().collect(),
        one => vec![one],
    }
}

/// Something is written there, and it is not a switch that is off.
fn set(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null | Value::Bool(false)) => false,
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(all)) => !all.is_empty(),
        Some(Value::Object(all)) => !all.is_empty(),
        Some(_) => true,
    }
}

fn each_text(value: &mut Value, change: &dyn Fn(&str) -> String) {
    match value {
        Value::String(text) => *text = change(text),
        Value::Array(all) => all.iter_mut().for_each(|one| each_text(one, change)),
        Value::Object(all) => all.values_mut().for_each(|one| each_text(one, change)),
        _ => {}
    }
}

/// Why something with a `${…}` left in it cannot be used. It names the variable
/// and not what is around it, where a key can stand.
fn still_open(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => {
            let (_, rest) = text.split_once("${")?;
            if rest.starts_with("user_config.") {
                return Some(NEEDS_OPTIONS.into());
            }
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .take(60)
                .collect();
            Some(format!("里面的 ${{{name}}} 要从别处取值，还不支持"))
        }
        Value::Array(all) => all.iter().find_map(still_open),
        Value::Object(all) => all.values().find_map(still_open),
        _ => None,
    }
}

/// The plugin's files as they may be kept: the values of request headers go to
/// the credential vault alone. A settings file that cannot be read could hold
/// one, and is of no use here either. One that was a link is there a second
/// time, where the link led: every file of the same content goes the same way.
fn without_header_values(files: &Files, manifest: &Map<String, Value>) -> Files {
    let mut kept = files.clone();
    let named = manifest.get("mcpServers").map(listed).unwrap_or_default();
    let named = named.into_iter().filter_map(Value::as_str);
    let settings = [MANIFEST, MARKETPLACE, SERVERS]
        .into_iter()
        .chain(named)
        .filter_map(inside);
    for path in settings {
        let Some(file) = kept.get(&path).filter(|file| !file.bytes.is_empty()) else {
            continue;
        };
        let blanked = match json(file) {
            Ok(mut config) => match blank_headers(&mut config) {
                true => Some(serde_json::to_vec_pretty(&config).unwrap_or_default()),
                false => continue,
            },
            Err(_) if path.ends_with(".json") => None,
            Err(_) => continue,
        };
        let written = file.bytes.clone();
        kept.retain(|_, file| match &blanked {
            _ if file.bytes != written => true,
            None => false,
            Some(blanked) => {
                file.bytes = blanked.clone();
                true
            }
        });
    }
    kept
}

/// Empties every value under a `headers`; true when there was one.
fn blank_headers(value: &mut Value) -> bool {
    let mut any = false;
    match value {
        Value::Array(all) => {
            for one in all {
                any |= blank_headers(one);
            }
        }
        Value::Object(all) => {
            for (key, one) in all {
                if matches!(key.as_str(), "headers" | "http_headers") && set(Some(one)) {
                    match one.as_object_mut() {
                        Some(headers) => headers
                            .values_mut()
                            .for_each(|value| *value = Value::String(String::new())),
                        None => *one = Value::Null,
                    }
                    any = true;
                } else {
                    any |= blank_headers(one);
                }
            }
        }
        _ => {}
    }
    any
}

/// What Claude Code runs before the model sees the text: !`command` at the start
/// or after a space, and a block that opens with ```!. An argument's place is
/// filled in first, with nothing or with anything, so one that stands in or
/// before the mark can make it; a character nobody sees counts as a space, as
/// U+FEFF does there.
static RUNS: LazyLock<Regex> = LazyLock::new(|| {
    let argument = r"\$\{[^}]*\}|\$[\w-]+(?:\[[^\]]*\])?";
    let gap = format!(r"(?:{argument}|\p{{Cf}})*");
    let inline = format!(r"(?:^|\s|\p{{Cf}}|{argument})!{gap}`");
    let block = format!("(?:`{gap}){{3}}!|(?:~{gap}){{3}}!");
    Regex::new(&format!("{inline}|{block}")).expect("a valid pattern")
});

fn runs_commands(text: &str) -> bool {
    RUNS.is_match(text)
}

/// The header between a first line `---` and the next one, none for a text
/// without; and what follows. Claude Code is less strict about both lines and
/// ends the header at the first `---` anywhere, so a text where that would be
/// another header than the one that is checked here is refused.
fn split(text: &str) -> Result<(Option<&str>, &str), String> {
    let start = text.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    let Some(start) = start.strip_prefix("---") else {
        return Ok((None, text));
    };
    // What comes after the line, of which `rest` is what follows the dashes.
    let after = |rest: &'_ str| {
        let end = rest.find('\n').map_or(rest.len(), |at| at + 1);
        let blank = rest[..end].trim_end_matches([' ', '\t', '\r', '\n']);
        blank.is_empty().then_some(end)
    };
    let start = &start[after(start).ok_or(ODD_HEADER)?..];
    let end = start.find("---").ok_or(ODD_HEADER)?;
    let (front, rest) = (&start[..end], &start[end + 3..]);
    if !front.is_empty() && !front.ends_with('\n') {
        return Err(ODD_HEADER.into());
    }
    let body = &rest[after(rest).ok_or(ODD_HEADER)?..];
    Ok((Some(front), body))
}

struct Document {
    /// It has a header, be it an empty one.
    headed: bool,
    front: Front,
    body: String,
}

impl Document {
    /// Written again without what a skill may not bring: hooks, and tools that
    /// need no approval. From what was read, so that Claude Code finds in it
    /// what was checked here and no more.
    fn written(mut self) -> Result<(String, Vec<&'static str>), String> {
        if !self.headed {
            return Ok((self.body, Vec::new()));
        }
        let lost = self.front.has(&["hooks", "allowed-tools"]);
        for key in ["hooks", "allowed-tools"] {
            self.front.keys.shift_remove(key);
        }
        let front = serde_yaml_ng::to_string(&self.front.keys).map_err(|_| ODD_HEADER)?;
        // One that was written with an escape ends the header all the same.
        if front.contains("---") {
            return Err(ODD_HEADER.into());
        }
        Ok((format!("---\n{front}---\n{}", self.body), lost))
    }
}

/// The settings at the top of a Markdown file.
#[derive(Default)]
struct Front {
    keys: Mapping,
}

impl Front {
    fn read(text: &str) -> Result<Self, String> {
        let read = serde_yaml_ng::from_str::<Yaml>(text).and_then(|mut read| {
            // A key taken over from elsewhere in the text counts as written.
            read.apply_merge()?;
            Ok(read)
        });
        match read {
            // A key that is no text can still become `hooks` in JavaScript: `[hooks]`.
            Ok(Yaml::Mapping(keys)) if keys.keys().all(Yaml::is_string) => Ok(Self { keys }),
            Ok(Yaml::Null) => Ok(Self::default()),
            _ => Self::line_by_line(text).ok_or_else(|| ODD_HEADER.to_string()),
        }
    }

    /// `description: Use when: …` is not valid YAML and is written all the
    /// same. Each `key: text` is taken as text, with the lines that belong to
    /// it; any other line makes it unreadable, for it could hide a key.
    fn line_by_line(text: &str) -> Option<Self> {
        let mut keys = Mapping::new();
        let mut current: Option<String> = None;
        for line in text.lines() {
            let line = line.trim_end();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with([' ', '\t']) || line.starts_with("- ") {
                let held = keys.get_mut(current.as_deref()?)?;
                let more = format!("{} {}", held.as_str()?, line.trim());
                *held = Yaml::String(more.trim_start().to_string());
                continue;
            }
            let (key, value) = line.split_once(':')?;
            let word = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
            if key.is_empty() || !key.chars().all(word) || keys.contains_key(key) {
                return None;
            }
            let value = value.trim();
            let value = match value {
                "|" | ">" | "|-" | ">-" => "",
                value => ['"', '\'']
                    .iter()
                    .find_map(|q| value.strip_prefix(*q)?.strip_suffix(*q))
                    .unwrap_or(value),
            };
            keys.insert(key.into(), Yaml::String(value.to_string()));
            current = Some(key.to_string());
        }
        // `true`, a number and a list are written plainly and stay what they are.
        for (_, held) in &mut keys {
            let read = serde_yaml_ng::from_str(held.as_str().unwrap_or_default());
            if let Ok(plain @ (Yaml::Bool(_) | Yaml::Number(_) | Yaml::Sequence(_))) = read {
                *held = plain;
            }
        }
        Some(Self { keys })
    }

    fn text(&self, key: &str) -> String {
        match self.keys.get(key) {
            Some(Yaml::String(text)) => text.trim().to_string(),
            Some(Yaml::Number(number)) => number.to_string(),
            _ => String::new(),
        }
    }

    /// Which of `keys` have something written, or are switched on.
    fn has(&self, keys: &[&'static str]) -> Vec<&'static str> {
        let on = |key: &&&str| match self.keys.get(**key) {
            None | Some(Yaml::Null | Yaml::Bool(false)) => false,
            Some(Yaml::String(text)) => !matches!(text.trim(), "" | "false" | "inherit"),
            Some(Yaml::Sequence(all)) => !all.is_empty(),
            Some(_) => true,
        };
        keys.iter().filter(on).copied().collect()
    }

    /// The tools it is limited to; none when it is not.
    fn tools(&self) -> Result<Option<Vec<String>>, String> {
        let tools: Vec<String> = match self.keys.get("tools") {
            None | Some(Yaml::Null) => return Ok(None),
            Some(Yaml::String(text)) => {
                let text = text.trim();
                let text = text
                    .strip_prefix('[')
                    .and_then(|text| text.strip_suffix(']'))
                    .unwrap_or(text);
                let names = text.split(',').map(|name| name.trim());
                let names = names.map(|name| name.trim_matches(['"', '\'']));
                names.map(str::to_string).collect()
            }
            Some(Yaml::Sequence(all)) => all
                .iter()
                .map(|name| name.as_str().map(|name| name.trim().to_string()))
                .collect::<Option<_>>()
                .ok_or(LIMITED)?,
            Some(_) => return Err(LIMITED.into()),
        };
        if tools == ["*"] {
            return Ok(None);
        }
        // An empty list allows none, which a role cannot say.
        match tools.iter().any(|name| name.is_empty()) || tools.is_empty() {
            true => Err(LIMITED.into()),
            false => Ok(Some(tools)),
        }
    }
}

#[cfg(test)]
#[path = "plugin_import_tests.rs"]
mod tests;
