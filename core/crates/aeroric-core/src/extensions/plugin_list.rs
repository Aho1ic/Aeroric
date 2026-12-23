//! 2026-12-22: the Claude Code plugins on this Mac for the 插件 tab — which are
//! on, and how much of each kind their folders hold — and the hooks they bring.
//! Only reads; installing, turning on and removing stay in Claude Code.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use aeroric_protocol::packs::{InstalledPlugin, PluginList};
use serde_json::Value;

use super::catalog::{installed_plugins, plugin_skill_dirs, PluginInstall};
use super::user_config::{self, UserHomes};

/// How far a plugin's folder is looked through.
const DEPTH: usize = 5;
const FILES: usize = 2000;

pub fn list(homes: &UserHomes) -> PluginList {
    let settings = homes.claude.join("settings.json");
    let (installs, mut problem) = match installed_plugins(&homes.claude) {
        Ok(installs) => (installs, None),
        Err(why) => (Vec::new(), Some(why)),
    };
    if let (Err(why), false) = (user_config::json(&settings), installs.is_empty()) {
        problem = Some(format!("{why}，不知道哪些插件开着"));
    }
    let mut plugins: Vec<InstalledPlugin> = installs
        .iter()
        .map(|install| listed(homes, install))
        .collect();
    plugins.sort_by(|a, b| (&a.name, &a.marketplace).cmp(&(&b.name, &b.marketplace)));
    PluginList { plugins, problem }
}

fn listed(homes: &UserHomes, install: &PluginInstall) -> InstalledPlugin {
    let on = switched_on(homes, install, None);
    let mut plugin = InstalledPlugin {
        name: install.name().to_string(),
        marketplace: install
            .id
            .split_once('@')
            .map(|(_, market)| market.to_string())
            .unwrap_or_default(),
        version: install.version.clone(),
        scope: install.scope.clone(),
        path: install
            .root
            .as_ref()
            .map(|root| root.display().to_string())
            .unwrap_or_default(),
        enabled: on == Some(true),
        ..InstalledPlugin::default()
    };
    let Some(root) = install.root.as_deref().filter(|root| root.is_dir()) else {
        plugin.problem = Some("插件的文件夹不在了".into());
        return plugin;
    };
    let (manifest, mut problem) = match manifest(root) {
        Ok(manifest) => (manifest, None),
        Err(why) => (Value::Null, Some(why)),
    };
    let more_skills = declared(&manifest, "skills", root)
        .into_iter()
        .flat_map(|dir| files(&dir, |name| name == "SKILL.md"));
    plugin.skills = plugin_skill_dirs(root)
        .iter()
        .map(|dir| real(&dir.join("SKILL.md")))
        .chain(more_skills)
        .collect::<BTreeSet<_>>()
        .len();
    plugin.commands = documents(&manifest, "commands", root);
    plugin.agents = documents(&manifest, "agents", root);
    let hooks = hooks(root, &manifest);
    plugin.hooks = hooks
        .written
        .iter()
        .map(|(_, hooks)| super::hook_list::count(hooks))
        .sum();
    problem = problem.or(hooks.problem);
    match servers(root, &manifest) {
        Ok(count) => plugin.mcp_servers = count,
        Err(why) => problem = problem.or(Some(why)),
    }
    plugin.problem = problem.or_else(|| {
        on.is_none()
            .then(|| "设置里没有它的启用记录，按没启用算".to_string())
    });
    plugin
}

/// Whether Claude Code's settings turn the plugin on: the most particular
/// place that says so wins — a project's own two files (the one it was
/// installed for, else `project`), then the user's. `None` when none does.
pub(super) fn switched_on(
    homes: &UserHomes,
    install: &PluginInstall,
    project: Option<&Path>,
) -> Option<bool> {
    let project = install.project.as_deref().or(project);
    let mut places = Vec::new();
    if let Some(project) = project {
        places.push(project.join(".claude/settings.local.json"));
        places.push(project.join(".claude/settings.json"));
    }
    places.push(homes.claude.join("settings.json"));
    places.iter().find_map(|file| {
        let settings = user_config::json(file).ok().flatten()?;
        match settings.get("enabledPlugins")?.get(&install.id)? {
            Value::Null => None,
            // A list of versions also turns it on.
            Value::Bool(on) => Some(*on),
            _ => Some(true),
        }
    })
}

/// `.claude-plugin/plugin.json`; a plugin need not have one.
pub(super) fn manifest(root: &Path) -> Result<Value, String> {
    Ok(user_config::json(&root.join(".claude-plugin/plugin.json"))?.unwrap_or(Value::Null))
}

/// The files and folders the manifest names under `key`, beside the usual
/// place. One outside the plugin's folder is left out, as Claude Code does.
fn declared(manifest: &Value, key: &str, root: &Path) -> Vec<PathBuf> {
    let one = |value: &Value| {
        let path = real(&root.join(value.as_str()?));
        path.starts_with(real(root)).then_some(path)
    };
    match manifest.get(key) {
        Some(Value::Array(paths)) => paths.iter().filter_map(one).collect(),
        Some(path) => one(path).into_iter().collect(),
        None => Vec::new(),
    }
}

pub(super) fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// The files at or below `path` whose name passes; links are not followed.
fn files(path: &Path, wanted: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut seen = 0;
    let mut waiting = vec![(real(path), 0)];
    while let Some((path, depth)) = waiting.pop() {
        seen += 1;
        if seen > FILES {
            break;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if path.is_file() {
            if wanted(&name) {
                found.push(path);
            }
        } else if depth < DEPTH {
            let entries = std::fs::read_dir(&path).into_iter().flatten().flatten();
            waiting.extend(
                entries
                    .map(|entry| entry.path())
                    .filter(|path| !path.is_symlink())
                    .map(|path| (path, depth + 1)),
            );
        }
    }
    found
}

/// Commands or agents: the Markdown files of the folder and of the places the
/// manifest names; a manifest can also describe commands in place.
fn documents(manifest: &Value, key: &str, root: &Path) -> usize {
    let markdown = |name: &str| name.ends_with(".md");
    let described = match manifest.get(key) {
        Some(Value::Object(inline)) => inline.len(),
        _ => 0,
    };
    std::iter::once(root.join(key))
        .chain(declared(manifest, key, root))
        .flat_map(|place| files(&place, markdown))
        .collect::<BTreeSet<_>>()
        .len()
        + described
}

fn servers(root: &Path, manifest: &Value) -> Result<usize, String> {
    let mut names = BTreeSet::new();
    let mut add = |config: &Value| {
        let servers = config.get("mcpServers").unwrap_or(config);
        names.extend(
            servers
                .as_object()
                .into_iter()
                .flatten()
                .map(|(n, _)| n.clone()),
        );
    };
    for file in std::iter::once(root.join(".mcp.json")).chain(
        declared(manifest, "mcpServers", root)
            .into_iter()
            .filter(|path| path.extension().is_some_and(|e| e == "json")),
    ) {
        if let Some(config) = user_config::json(&file)? {
            add(&config);
        }
    }
    if let Some(inline @ Value::Object(_)) = manifest.get("mcpServers") {
        add(inline);
    }
    Ok(names.len())
}

/// A plugin's hooks as written, each with the file it is in.
#[derive(Default)]
pub(super) struct PluginHooks {
    pub written: Vec<(PathBuf, Value)>,
    pub problem: Option<String>,
}

/// `hooks/hooks.json`, the files the manifest names, and what it writes in place.
pub(super) fn hooks(root: &Path, manifest: &Value) -> PluginHooks {
    let mut out = PluginHooks::default();
    let mut read = BTreeSet::new();
    for file in
        std::iter::once(root.join("hooks/hooks.json")).chain(declared(manifest, "hooks", root))
    {
        if !read.insert(real(&file)) {
            continue;
        }
        match user_config::json(&file) {
            Ok(Some(hooks)) => out.written.push((file, hooks)),
            Ok(None) => {}
            Err(why) => out.problem = Some(why),
        }
    }
    let inline = match manifest.get("hooks") {
        Some(Value::Array(items)) => items.iter().filter(|i| i.is_object()).cloned().collect(),
        Some(inline @ Value::Object(_)) => vec![inline.clone()],
        _ => Vec::new(),
    };
    let file = root.join(".claude-plugin/plugin.json");
    out.written
        .extend(inline.into_iter().map(|hooks| (file.clone(), hooks)));
    out
}

#[cfg(test)]
#[path = "plugin_list_tests.rs"]
mod tests;
