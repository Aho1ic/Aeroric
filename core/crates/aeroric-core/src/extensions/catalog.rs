//! C7 (2026-11-20): the skill catalog and the record of what each launch
//! of a session mounted.
//!
//! Five sources keep their own storage — the App's built-in bundle, learned
//! skills (B5-3b), the user's own folders, Claude Code plugins, capability
//! packs (H6) — and are projected here into [`SkillDefinition`]. [`plan`] is what one launch is
//! given, by the same rules [`super::builtin_skills::mount`] follows, plus
//! what the agent reads itself; [`MountLog`] keeps it per task.
//!
//! Only reads: nothing here writes a skill or runs one.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use aeroric_protocol::skills::{
    MountReason, MountedSkill, SkillDefinition, SkillLaunch, SkillSource,
};
use aeroric_protocol::ProtocolFamily;
use parking_lot::Mutex;
use sha2::{Digest, Sha256};

use super::builtin_skills::{self as builtin, LearnedIndex};
use super::packs::{self, Scope, Target};
use super::{json_size, REPLY_LIMIT};
use crate::storage::launch_log;

/// The harnesses Aeroric gives skills to.
pub const HARNESSES: [&str; 4] = ["claude", "codex", "omp", "dsh"];
/// What a built-in skill's version reads as.
pub const BUILTIN_VERSION: &str = "随应用内置";
/// What the page can open; Claude Code itself reads about as much.
const SUMMARY_CHARS: usize = 1000;
/// Of each when there are so many that they do not fit in one reply.
const SHORT_SUMMARY_CHARS: usize = 120;

/// A SKILL.md's `description` (front matter) and a short hash of the file.
fn skill_md(dir: &Path) -> (String, String) {
    match std::fs::read(dir.join("SKILL.md")) {
        Ok(bytes) => described(&bytes),
        Err(_) => (String::new(), String::new()),
    }
}

fn described(bytes: &[u8]) -> (String, String) {
    let text = String::from_utf8_lossy(bytes);
    let front = text.strip_prefix("---");
    let front = front.and_then(|rest| rest.split("\n---").next());
    let said = front.and_then(description).unwrap_or_default();
    let words: Vec<&str> = said.split_whitespace().collect();
    (
        super::secret_text::cut(&words.join(" "), SUMMARY_CHARS),
        short_hash(bytes),
    )
}

/// `description` of a header, which can go over several lines. Many a header is
/// no good YAML, with a colon in its text: then what stands on the line.
fn description(front: &str) -> Option<String> {
    let read = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(front).ok();
    let said = read.as_ref().and_then(|front| front.get("description"));
    if let Some(said) = said.and_then(serde_yaml_ng::Value::as_str) {
        return Some(said.to_string());
    }
    let mut lines = front.lines().map(str::trim);
    let line = lines.find_map(|line| line.strip_prefix("description:"))?;
    Some(line.trim().trim_matches('"').trim_matches('\'').to_string())
}

fn short_hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn learned_index(data_dir: &Path) -> LearnedIndex {
    std::fs::read(builtin::learned_dir(data_dir).join("index.json"))
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}

/// The user's own skills for `harness`: `(name, folder)`, first folder
/// first; Aeroric's copies and links are not theirs.
fn user_skills(harness: &str, cwd: Option<&Path>, home: Option<&Path>) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for dir in builtin::user_skill_dirs(harness, cwd, home) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut found: Vec<(String, PathBuf)> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                !path.join(builtin::MARKER).exists()
                    && !builtin::points_into_store(path)
                    && path.join("SKILL.md").is_file()
            })
            .filter_map(|path| {
                let name = path.file_name()?.to_string_lossy().into_owned();
                Some((name, path))
            })
            .collect();
        found.sort();
        for (name, path) in found {
            if !out.iter().any(|(seen, _)| *seen == name) {
                out.push((name, path));
            }
        }
    }
    out
}

/// One copy of a Claude Code plugin on this Mac.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct PluginInstall {
    /// `name@marketplace`, as Claude Code's settings call it.
    pub id: String,
    pub version: String,
    /// `user`, `project` or `local`.
    pub scope: String,
    /// The project it was installed for, when it was for one.
    pub project: Option<PathBuf>,
    /// Its folder; none in a record that does not say.
    pub root: Option<PathBuf>,
}

impl PluginInstall {
    pub fn name(&self) -> &str {
        self.id.split('@').next().unwrap_or(&self.id)
    }
}

/// The plugins installed in Claude Code, from the `installed_plugins.json` in
/// its folder `claude`; none when it never installed one.
pub(super) fn installed_plugins(claude: &Path) -> Result<Vec<PluginInstall>, String> {
    let file = claude.join("plugins/installed_plugins.json");
    let Some(doc) = super::user_config::json(&file)? else {
        return Ok(Vec::new());
    };
    let plugins = doc
        .get("plugins")
        .and_then(|p| p.as_object())
        .ok_or_else(|| format!("读不懂 {}：里面没有插件列表", file.display()))?;
    let mut out = Vec::new();
    for (id, value) in plugins {
        // Version 2 lists installs; version 1 had one.
        let installs: Vec<&serde_json::Value> = match value {
            serde_json::Value::Array(list) => list.iter().collect(),
            other => vec![other],
        };
        for install in installs {
            let text = |key: &str| install.get(key).and_then(|v| v.as_str());
            out.push(PluginInstall {
                id: id.clone(),
                version: text("version").unwrap_or_default().to_string(),
                scope: text("scope").unwrap_or("user").to_string(),
                project: text("projectPath").map(PathBuf::from),
                root: text("installPath").map(PathBuf::from),
            });
        }
    }
    Ok(out)
}

/// The skill folders of the plugin at `root`, by name.
pub(super) fn plugin_skill_dirs(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root.join("skills")) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("SKILL.md").is_file())
        .collect();
    found.sort();
    found
}

/// Skills inside the Claude Code plugins the user installed:
/// `(plugin:skill, folder, plugin version)`. A list that cannot be read is
/// said on the 插件 tab and reads as none here.
fn plugin_skills(home: Option<&Path>) -> Vec<(String, PathBuf, String)> {
    let Some(home) = home else { return Vec::new() };
    let mut out: Vec<(String, PathBuf, String)> = Vec::new();
    for install in installed_plugins(&home.join(".claude")).unwrap_or_default() {
        let Some(root) = &install.root else { continue };
        for dir in plugin_skill_dirs(root) {
            let name = dir.file_name().unwrap_or_default().to_string_lossy();
            let id = format!("{}:{name}", install.name());
            if !out.iter().any(|(seen, _, _)| *seen == id) {
                out.push((id, dir, install.version.clone()));
            }
        }
    }
    out
}

/// What a pack's skill or command says.
#[derive(Default)]
struct PackSkill {
    summary: String,
    hash: String,
    /// None for a command, which is written as a skill at launch.
    path: Option<PathBuf>,
}

impl PackSkill {
    fn read(source: &packs::SkillSource) -> Self {
        let ((summary, hash), path) = match source {
            packs::SkillSource::Folder(dir) => (skill_md(dir), Some(dir.clone())),
            packs::SkillSource::Text(text) => (described(text.as_bytes()), None),
        };
        Self {
            summary,
            hash,
            path,
        }
    }
}

/// The packs' skills and commands, for the sessions of `project`; without one, a
/// limited pack is shown as a session of one of its own projects gets it. A
/// direct session and one with a home that others read can have a name from
/// different packs ([`packs::Scope`]).
fn pack_definitions(
    data_dir: &Path,
    project: Option<&str>,
    registered: &[String],
    home: Option<&Path>,
    user_of: &dyn Fn(&str) -> Vec<&'static str>,
) -> Vec<SkillDefinition> {
    let (found, _) = packs::load(data_dir);
    let mut out = Vec::new();
    for pack in &found {
        let project = project.or_else(|| packs::own_project(pack, registered));
        let given = |family, managed| {
            let target = Target {
                family,
                remote: false,
                managed,
                project,
            };
            let scope = target.scope_for(data_dir, home);
            let all = packs::skills(data_dir, &found, scope);
            let of_it = all.into_iter().filter(|(of, ..)| of.id == pack.id);
            of_it.map(|(_, _, name, source)| (name, source))
        };
        let direct = given(ProtocolFamily::Claude, false);
        let managed = given(ProtocolFamily::Claude, true);
        // A configured Codex has its skills where OMP does.
        let omp = given(ProtocolFamily::Omp, true);
        let dsh = given(ProtocolFamily::Dsh, true);
        // Each lists every skill of the pack in the same order.
        let rows = direct.zip(managed).zip(omp.zip(dsh));
        for (((name, direct), (_, managed)), ((_, omp), (_, dsh))) in rows {
            let shadowed = user_of(&name);
            let harnesses: Vec<String> = HARNESSES
                .iter()
                .filter(|h| !shadowed.contains(h))
                .filter(|h| match **h {
                    "claude" | "codex" => direct.is_ok(),
                    "omp" => omp.is_ok(),
                    _ => dsh.is_ok(),
                })
                .map(|h| h.to_string())
                .collect();
            let note = match (&direct, &managed) {
                (Err(why), Err(_)) => Some(why.clone()),
                (Err(why), Ok(_)) => Some(format!("在直连的 Claude 和 Codex 里没有：{why}")),
                (Ok(_), Err(why)) => Some(format!("只给直连的 Claude 和 Codex：{why}")),
                (Ok(_), Ok(_)) => {
                    let why = |given: Result<_, String>| given.err();
                    not_copied(why(omp).as_deref(), why(dsh).as_deref()).or_else(|| {
                        let own = || format!("在 {} 里被你自己的同名技能盖过", names(&shadowed));
                        (!shadowed.is_empty()).then(own)
                    })
                }
            };
            let source = direct.as_ref().or(managed.as_ref());
            let says = source.map(PackSkill::read).unwrap_or_default();
            out.push(SkillDefinition {
                id: name.clone(),
                name,
                source: SkillSource::Pack,
                version: pack_version(pack),
                content_hash: says.hash,
                path: says.path.map(|dir| dir.display().to_string()),
                embedded: false,
                limited: pack.projects.is_some(),
                summary: says.summary,
                active: !harnesses.is_empty(),
                harnesses,
                note,
            });
        }
    }
    out
}

/// Who goes without a limited skill, and why: `omp` and `dsh` are the reasons why
/// those two are not given it, the first a configured Codex's too.
fn not_copied(omp: Option<&str>, dsh: Option<&str>) -> Option<String> {
    let all = omp.map(|why| format!("Codex 预设、OMP 和 DSH 里没有：{why}"));
    all.or_else(|| dsh.map(|why| format!("DSH 里没有：{why}")))
}

fn pack_version(pack: &aeroric_protocol::packs::Pack) -> String {
    format!("插件“{}”", pack.name)
}

/// Every skill from every source, by name; a name in more than one source
/// is listed once per source, the one a session gets `active`, the others
/// say what wins. `project`: the id and folder of the one asked about (learned
/// skills and packs of other projects say where they apply). `registered`: the
/// ids of the projects in Aeroric.
pub fn catalog(
    data_dir: &Path,
    project: Option<(&str, &Path)>,
    registered: &[String],
    home: Option<&Path>,
) -> Vec<SkillDefinition> {
    let cwd = project.map(|(_, dir)| dir);
    let settings = builtin::load_settings(data_dir);
    let users: Vec<(&'static str, Vec<(String, PathBuf)>)> = HARNESSES
        .iter()
        .map(|h| (*h, user_skills(h, cwd, home)))
        .collect();
    let user_of = |name: &str| -> Vec<&'static str> {
        users
            .iter()
            .filter(|(_, skills)| skills.iter().any(|(n, _)| n == name))
            .map(|(h, _)| *h)
            .collect()
    };
    let mut out = Vec::new();
    let projects = packs::project_dirs(data_dir);
    let bundle = builtin::content_hash();
    let builtin_ids: BTreeSet<String> = builtin::catalog().into_iter().map(|s| s.id).collect();
    for skill in builtin::catalog() {
        let off = settings.disabled.contains(&skill.id);
        let shadowed = user_of(&skill.id);
        // H2: the command-line skill goes only where the tools do not.
        let given: Vec<String> = HARNESSES
            .iter()
            .filter(|h| !shadowed.contains(h))
            .filter(|h| skill.id != builtin::CLI_SKILL || !builtin::has_context_tools(h))
            .map(|h| h.to_string())
            .collect();
        let note = if off {
            Some("已关闭".to_string())
        } else if !shadowed.is_empty() {
            Some(format!("在 {} 里被你自己的同名技能盖过", names(&shadowed)))
        } else if skill.id == builtin::CLI_SKILL && given.is_empty() {
            Some(
                "只给没有 Aeroric 工具的 Harness；现在这几家都有工具，没有挂给任何一家".to_string(),
            )
        } else {
            None
        };
        out.push(SkillDefinition {
            id: skill.id.clone(),
            name: skill.title.clone(),
            source: SkillSource::Builtin,
            version: BUILTIN_VERSION.into(),
            content_hash: bundle.clone(),
            path: None,
            embedded: true,
            limited: false,
            summary: skill.detail.clone(),
            harnesses: given.clone(),
            active: !off && !given.is_empty(),
            note,
        });
    }
    for entry in learned_index(data_dir).skills {
        let (summary, hash) = skill_md(&entry.dir);
        let own = entry.project_path.as_deref();
        let here = entry.global || cwd.is_none_or(|cwd| own == Some(cwd));
        let why = |family| {
            let dir = own.filter(|_| !entry.global)?;
            packs::read_by_others(family, dir, home, &projects)
        };
        let (omp, dsh) = (why(ProtocolFamily::Omp), why(ProtocolFamily::Dsh));
        let shadowed = user_of(&entry.name);
        let note = if builtin_ids.contains(&entry.name) {
            Some("被同名的内置技能盖过".to_string())
        } else if !shadowed.is_empty() {
            Some(format!("在 {} 里被你自己的同名技能盖过", names(&shadowed)))
        } else if !entry.global {
            let but = not_copied(omp, dsh).map(|but| format!("；{but}"));
            let but = but.unwrap_or_default();
            own.map(|p| format!("只在项目 {} 里{but}", p.display()))
        } else {
            None
        };
        out.push(SkillDefinition {
            id: entry.name.clone(),
            name: entry.name.clone(),
            source: SkillSource::Learned,
            version: format!("v{}", entry.version),
            content_hash: hash,
            path: Some(entry.dir.display().to_string()),
            embedded: false,
            summary,
            harnesses: HARNESSES
                .iter()
                .filter(|h| match **h {
                    "omp" => omp.is_none(),
                    "dsh" => dsh.is_none(),
                    _ => true,
                })
                .map(|h| h.to_string())
                .collect(),
            limited: !entry.global,
            active: here && !builtin_ids.contains(&entry.name) && shadowed.len() < HARNESSES.len(),
            note,
        });
    }
    // One entry per folder, with every harness that reads it.
    let mut folders: BTreeMap<PathBuf, (String, Vec<String>)> = BTreeMap::new();
    for (harness, skills) in &users {
        for (name, path) in skills {
            folders
                .entry(path.clone())
                .or_insert_with(|| (name.clone(), Vec::new()))
                .1
                .push(harness.to_string());
        }
    }
    for (path, (name, harnesses)) in folders {
        let (summary, hash) = skill_md(&path);
        out.push(SkillDefinition {
            id: name.clone(),
            name,
            source: SkillSource::User,
            version: String::new(),
            content_hash: hash,
            path: Some(path.display().to_string()),
            embedded: false,
            limited: false,
            summary,
            harnesses,
            active: true,
            note: None,
        });
    }
    for (id, dir, version) in plugin_skills(home) {
        let (summary, hash) = skill_md(&dir);
        out.push(SkillDefinition {
            name: id.clone(),
            id,
            source: SkillSource::Plugin,
            version,
            content_hash: hash,
            path: Some(dir.display().to_string()),
            embedded: false,
            limited: false,
            summary,
            harnesses: vec!["claude".into()],
            active: true,
            note: None,
        });
    }
    out.extend(pack_definitions(
        data_dir,
        project.map(|(id, _)| id),
        registered,
        home,
        &user_of,
    ));
    out.sort_by(|a, b| (&a.id, a.source).cmp(&(&b.id, b.source)));
    fit(&mut out, REPLY_LIMIT);
    out
}

/// One reply that is too large would leave the page without any skill.
fn fit(skills: &mut [SkillDefinition], limit: usize) {
    if json_size(&skills) > limit {
        for skill in skills {
            skill.summary = super::secret_text::cut(&skill.summary, SHORT_SUMMARY_CHARS);
        }
    }
}

fn names(harnesses: &[&str]) -> String {
    harnesses
        .iter()
        .map(|h| match *h {
            "claude" => "Claude",
            "codex" => "Codex",
            "omp" => "OMP",
            "dsh" => "DSH",
            other => other,
        })
        .collect::<Vec<_>>()
        .join("、")
}

/// What one launch of `harness` in `cwd` is given: the built-in skills
/// that are on and not shadowed, the packs' that are open to `scope` (the
/// user's own names win), the accepted learned skills that are (the user's
/// own, built-in and pack names win), the user's own skills, and — for Claude —
/// the plugins'.
pub fn plan(
    data_dir: &Path,
    harness: &str,
    scope: Scope,
    cwd: Option<&Path>,
    home: Option<&Path>,
) -> Vec<MountedSkill> {
    let user = user_skills(harness, cwd, home);
    let user_names: BTreeSet<String> = user.iter().map(|(n, _)| n.clone()).collect();
    let bundle = builtin::content_hash();
    let mut out: Vec<MountedSkill> =
        builtin::for_harness(builtin::offered(data_dir, &user_names), harness)
            .into_iter()
            .map(|skill| MountedSkill {
                skill_id: skill.id,
                source: SkillSource::Builtin,
                version: BUILTIN_VERSION.into(),
                content_hash: bundle.clone(),
                reason: MountReason::Default,
            })
            .collect();
    let (found, _) = packs::load(data_dir);
    for (pack, _, name, source) in packs::skills(data_dir, &found, scope) {
        let Ok(source) = source else { continue };
        if !user_names.contains(&name) {
            out.push(MountedSkill {
                skill_id: name,
                source: SkillSource::Pack,
                version: pack_version(pack),
                content_hash: PackSkill::read(&source).hash,
                reason: MountReason::Pack,
            });
        }
    }
    let mut taken = user_names;
    taken.extend(out.iter().map(|m| m.skill_id.clone()));
    for offer in builtin::learned_given(data_dir, scope, &taken) {
        out.push(MountedSkill {
            content_hash: skill_md(&offer.dir).1,
            version: offer
                .version
                .strip_prefix("learned-")
                .unwrap_or(&offer.version)
                .to_string(),
            skill_id: offer.id,
            source: SkillSource::Learned,
            reason: MountReason::Accepted,
        });
    }
    for (name, path) in &user {
        out.push(MountedSkill {
            skill_id: name.clone(),
            source: SkillSource::User,
            version: String::new(),
            content_hash: skill_md(path).1,
            reason: MountReason::UserFolder,
        });
    }
    if harness == "claude" {
        for (id, dir, version) in plugin_skills(home) {
            out.push(MountedSkill {
                skill_id: id,
                source: SkillSource::Plugin,
                version,
                content_hash: skill_md(&dir).1,
                reason: MountReason::Plugin,
            });
        }
    }
    out.sort_by(|a, b| (a.source, &a.skill_id).cmp(&(b.source, &b.skill_id)));
    out
}

/// B7: one launch's skills as a rerun's inputs compare them — how many,
/// and a fingerprint of every name and content.
pub fn fingerprint(skills: &[MountedSkill]) -> String {
    let mut lines: Vec<String> = skills
        .iter()
        .map(|s| format!("{}@{}", s.skill_id, s.content_hash))
        .collect();
    lines.sort();
    format!(
        "{} 个 · {}",
        skills.len(),
        short_hash(lines.join("\n").as_bytes())
    )
}

/// The harness a configuration's agent is.
pub fn harness_of(agent: &str) -> &str {
    HARNESSES
        .iter()
        .find(|h| agent.contains(*h))
        .copied()
        .unwrap_or(agent)
}

/// What each launch of a task mounted, newest last, under
/// `<data>/skill-mounts/<task>.json`.
#[derive(Default)]
pub struct MountLog {
    data_dir: Mutex<Option<PathBuf>>,
}

/// The folder under the data folder.
const FOLDER: &str = "skill-mounts";

impl MountLog {
    pub fn set_dir(&self, data_dir: PathBuf) {
        *self.data_dir.lock() = Some(data_dir);
    }

    fn file(&self, task_id: &str) -> Option<PathBuf> {
        let dir = self.data_dir.lock().clone()?;
        Some(launch_log::file(&dir, FOLDER, task_id))
    }

    /// A launch of `harness`, which is `target`'s, starts in `cwd`: what it is
    /// given is kept. Never fails the launch: a write that fails is only logged.
    /// H1: how many of them Aeroric gives (built-in, learned, a pack's); `None`
    /// with no data folder.
    pub fn note(
        &self,
        task_id: &str,
        harness: &str,
        target: Target,
        cwd: Option<&Path>,
        home: Option<&Path>,
        at_ms: u64,
    ) -> Option<usize> {
        let data_dir = self.data_dir.lock().clone()?;
        let launch = SkillLaunch {
            at_ms,
            harness: harness.to_string(),
            skills: plan(
                &data_dir,
                harness,
                target.scope_for(&data_dir, home),
                cwd,
                home,
            ),
        };
        let own = launch
            .skills
            .iter()
            .filter(|s| {
                matches!(
                    s.source,
                    SkillSource::Builtin | SkillSource::Learned | SkillSource::Pack
                )
            })
            .count();
        let path = launch_log::file(&data_dir, FOLDER, task_id);
        if let Err(error) = launch_log::push(&path, launch) {
            eprintln!("[aeroric] skills mounted by {task_id} not kept: {error}");
        }
        Some(own)
    }

    /// Every launch kept for the task, oldest first.
    pub fn launches(&self, task_id: &str) -> Vec<SkillLaunch> {
        self.file(task_id)
            .map(|path| launch_log::read(&path))
            .unwrap_or_default()
    }

    /// B7: the launch a turn that started at `at_ms` ran under — the last
    /// one before it (or, with none before, the first).
    pub fn at(&self, task_id: &str, at_ms: u64) -> Option<SkillLaunch> {
        let launches = self.launches(task_id);
        launches
            .iter()
            .rev()
            .find(|l| l.at_ms <= at_ms)
            .or_else(|| launches.first())
            .cloned()
    }
}

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;
