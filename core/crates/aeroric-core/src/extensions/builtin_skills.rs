//! Aeroric's built-in skills (B2 工作配方库, 2026-10-30).
//!
//! Twenty-seven SKILL.md packages vendored byte-for-byte under
//! `core/skills/builtin` (superpowers and K-Dense, MIT; see the NOTICE files)
//! and compiled into this crate. They are written once per content version to
//! `<data-dir>/builtin-skills/<hash>/` and offered to each session without
//! writing the user's own `~/.claude` or `~/.codex`:
//! - a managed home (Aeroric configurations, OMP, DSH) gets symlinks in its
//!   `skills/`;
//! - a direct Claude Code session gets a session-only plugin (`--plugin-dir`);
//! - a direct Codex session, which has no other way, gets marked copies in the
//!   project's `.agents/skills`, kept out of git through `.git/info/exclude`
//!   (owner's Q9 choice).
//!
//! 2026-12-23: the sessions of several projects read one managed home, so it
//! holds the same for all of them. What is limited to a project — a learned
//! skill of its own, a pack for some projects — goes beside the home: for Claude
//! in a plugin of the launch, for the others as marked copies in the project,
//! unless other projects' sessions would read them there (`packs::read_by_others`).
//!
//! The user's own skill of the same name always wins (Q6); turned-off skills
//! (`settings.json`) are not offered (Q4).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use aeroric_protocol::delegation::Role;
use aeroric_protocol::ProtocolFamily;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::native_roles;
use super::packs::{self, Scope, Target};
use crate::git::transport::RepoLocks;

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/builtin_skills.rs"));
}

/// File inside a project copy that marks it as Aeroric's; holds the version.
pub const MARKER: &str = ".aeroric-builtin";
/// Beside the marker: the copy's files and their hashes when it was made,
/// so an update can tell whether someone changed it since.
pub const MANIFEST: &str = ".aeroric-builtin-files";
/// Where a copy is built before it is swapped in, outside `.agents/skills`
/// so a half-built one is never loaded as a skill.
const STAGING: &str = ".agents/.aeroric-staging";
const EXCLUDE_BEGIN: &str = "# >>> Aeroric built-in skills (managed) >>>";
const EXCLUDE_END: &str = "# <<< Aeroric built-in skills <<<";
const COMPLETE: &str = ".complete";

/// One entry of `catalog.json`: Aeroric's own Chinese name and line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillInfo {
    pub id: String,
    /// `develop` or `science`.
    pub group: String,
    pub title: String,
    pub detail: String,
    pub symbol: String,
    #[serde(default)]
    pub needs: Vec<String>,
}

#[derive(Deserialize)]
struct Catalog {
    skills: Vec<SkillInfo>,
}

pub fn catalog() -> Vec<SkillInfo> {
    let raw = embedded::FILES
        .iter()
        .find(|(path, _, _)| *path == "catalog.json")
        .map(|(_, bytes, _)| *bytes)
        .unwrap_or(b"{\"skills\":[]}");
    serde_json::from_slice::<Catalog>(raw)
        .map(|catalog| catalog.skills)
        .unwrap_or_default()
}

/// Short content hash: a new App version with changed skills gets a new folder.
pub fn content_hash() -> String {
    let mut hasher = Sha256::new();
    for (path, bytes, executable) in embedded::FILES {
        hasher.update(path.as_bytes());
        hasher.update([0, u8::from(*executable)]);
        hasher.update(bytes);
    }
    hasher.finalize()[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn base_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("builtin-skills")
}

/// Where one skill's folder is inside a materialized root.
pub fn skill_dir(root: &Path, skill: &SkillInfo) -> PathBuf {
    root.join(&skill.group).join(&skill.id)
}

/// One skill a session is offered, wherever it lives: a built-in one, or
/// (B5-3b, 2026-10-31) one Aeroric learned and the user accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub id: String,
    pub dir: PathBuf,
    /// What a project copy's marker records; a change replaces the copy.
    pub version: String,
    /// For some projects only: it never goes in a home that others read.
    pub limited: bool,
}

fn builtin_offers(root: &Path, skills: &[SkillInfo]) -> Vec<Offer> {
    let version = content_hash();
    skills
        .iter()
        .map(|skill| Offer {
            id: skill.id.clone(),
            dir: skill_dir(root, skill),
            version: version.clone(),
            limited: false,
        })
        .collect()
}

/// B5-3b: where accepted learned skills live (inside the store, so links to
/// them count as Aeroric's), and the index the memory store keeps.
pub fn learned_dir(data_dir: &Path) -> PathBuf {
    base_dir(data_dir).join("learned")
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearnedEntry {
    pub name: String,
    /// The active version's folder (holds SKILL.md).
    pub dir: PathBuf,
    pub version: u32,
    pub global: bool,
    /// The folder of the project it came from; only its sessions are offered it
    /// unless global.
    #[serde(default)]
    pub project_path: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearnedIndex {
    #[serde(default)]
    pub skills: Vec<LearnedEntry>,
}

pub fn write_learned_index(data_dir: &Path, index: &LearnedIndex) -> Result<(), String> {
    let path = learned_dir(data_dir).join("index.json");
    std::fs::create_dir_all(learned_dir(data_dir)).map_err(|e| e.to_string())?;
    let raw = serde_json::to_vec_pretty(index).map_err(|e| e.to_string())?;
    crate::storage::atomic::write_atomic(&path, &raw, crate::storage::atomic::FileMode::Private)
        .map_err(|e| e.to_string())
}

fn learned_index(data_dir: &Path) -> LearnedIndex {
    std::fs::read(learned_dir(data_dir).join("index.json"))
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}

/// H8: every accepted learned skill's name and the description its
/// SKILL.md gives (what 候选 compares a message with).
pub fn learned_described(data_dir: &Path) -> Vec<(String, String)> {
    learned_index(data_dir)
        .skills
        .into_iter()
        .filter_map(|entry| {
            let text = std::fs::read_to_string(entry.dir.join("SKILL.md")).ok()?;
            let description = text
                .strip_prefix("---")
                .and_then(|rest| rest.split("\n---").next())
                .and_then(|front| {
                    front.lines().find_map(|line| {
                        line.trim()
                            .strip_prefix("description:")
                            .map(|v| v.trim().trim_matches('"').trim_matches('\'').to_string())
                    })
                })
                .unwrap_or_default();
            Some((entry.name, description))
        })
        .collect()
}

/// The accepted learned skills for a session of `scope`: those for every
/// project, and its own project's. The project's folder is asked for, not the
/// session's: that one can be a copy elsewhere, or lie in another project's.
/// H8: one at 候选 is not offered (only counted).
pub fn learned_offers(data_dir: &Path, scope: Scope) -> Vec<Offer> {
    use crate::sessions::live::rollout::{self, Tier};
    let own = scope.project().and_then(|id| {
        let mut projects = packs::project_dirs(data_dir).into_iter();
        projects.find_map(|(of, dir)| (of == id).then_some(dir))
    });
    learned_index(data_dir)
        .skills
        .into_iter()
        .filter(|entry| entry.global || (own.is_some() && entry.project_path == own))
        .filter(|entry| entry.dir.join("SKILL.md").is_file())
        .filter(|entry| {
            rollout::tier_in(data_dir, &rollout::skill_id(&entry.name)) != Tier::Candidate
        })
        .map(|entry| Offer {
            version: format!("learned-v{}", entry.version),
            limited: !entry.global,
            id: entry.name,
            dir: entry.dir,
        })
        .collect()
}

/// [`learned_offers`] without the names that are `taken` (by the user's own or a
/// pack's) or a built-in one's, each name once: the one for every project.
pub(super) fn learned_given(data_dir: &Path, scope: Scope, taken: &BTreeSet<String>) -> Vec<Offer> {
    let mut taken = taken.clone();
    taken.extend(catalog().into_iter().map(|skill| skill.id));
    let mut offers = learned_offers(data_dir, scope);
    offers.sort_by_key(|offer| offer.limited);
    offers.retain(|offer| taken.insert(offer.id.clone()));
    offers
}

/// What a session of `scope` is given besides the built-in skills: the packs'
/// skills and commands, then the learned ones. `own`: the names of the user's.
fn given(data_dir: &Path, scope: Scope, own: &BTreeSet<String>) -> Vec<Offer> {
    let mut offers = packs::skill_offers(data_dir, scope);
    offers.retain(|offer| !own.contains(&offer.id));
    let mut taken = own.clone();
    taken.extend(offers.iter().map(|offer| offer.id.clone()));
    offers.extend(learned_given(data_dir, scope, &taken));
    offers
}

/// Writes the embedded skills to `<data-dir>/builtin-skills/<hash>/` unless
/// that version is already complete; returns the folder.
pub fn materialize(data_dir: &Path) -> Result<PathBuf, String> {
    let root = base_dir(data_dir).join(content_hash());
    if root.join(COMPLETE).is_file() {
        return Ok(root);
    }
    for (rel, bytes, executable) in embedded::FILES {
        let target = root.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        std::fs::write(&target, bytes)
            .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = if *executable { 0o755 } else { 0o644 };
            let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode));
        }
        #[cfg(not(unix))]
        let _ = executable;
    }
    std::fs::write(root.join(COMPLETE), content_hash())
        .map_err(|e| format!("cannot finish {}: {e}", root.display()))?;
    Ok(root)
}

/// Which skills the user turned off (default: none, Q4).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillSettings {
    #[serde(default)]
    pub disabled: BTreeSet<String>,
}

fn settings_path(data_dir: &Path) -> PathBuf {
    base_dir(data_dir).join("settings.json")
}

pub fn load_settings(data_dir: &Path) -> SkillSettings {
    std::fs::read(settings_path(data_dir))
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}

pub fn save_settings(data_dir: &Path, settings: &SkillSettings) -> Result<(), String> {
    let path = settings_path(data_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let raw = serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?;
    crate::storage::atomic::write_atomic(&path, &raw, crate::storage::atomic::FileMode::Private)
        .map_err(|e| e.to_string())
}

/// The folders whose skills are the user's own for `harness`, read only.
pub fn user_skill_dirs(harness: &str, cwd: Option<&Path>, home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut push_home = |rel: &str| {
        if let Some(home) = home {
            dirs.push(home.join(rel));
        }
    };
    match harness {
        "claude" => push_home(".claude/skills"),
        "codex" => push_home(".codex/skills"),
        _ => {}
    }
    if let Some(cwd) = cwd {
        let project: &[&str] = match harness {
            "claude" => &[".claude/skills"],
            "codex" => &[".agents/skills", ".codex/skills"],
            "omp" => &[".omp/skills", ".agents/skills"],
            "dsh" => &[".dsh/skills", ".agents/skills"],
            _ => &[],
        };
        dirs.extend(project.iter().map(|rel| cwd.join(rel)));
    }
    dirs
}

/// Skill names in `dirs` that are the user's: folders with a SKILL.md that are
/// neither Aeroric's marked copies nor links into the built-in store.
pub fn user_skill_names(dirs: &[PathBuf]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.join(MARKER).exists() || points_into_store(&path) {
                continue;
            }
            if path.join("SKILL.md").is_file() {
                names.insert(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    names
}

pub(crate) fn points_into_store(path: &Path) -> bool {
    std::fs::read_link(path)
        .map(|target| {
            target
                .components()
                .any(|c| c.as_os_str() == "builtin-skills")
        })
        .unwrap_or(false)
}

/// H2 (2026-11-20): the built-in skill that teaches the `aeroric-cli ctx`
/// command line. Only a harness that is not given the context tools gets
/// it, so one ability never has two ways in competing to be called.
pub const CLI_SKILL: &str = "aeroric";

/// Whether `harness` on this Mac is given Aeroric's context tools (the
/// capability table, which tests tie to the executor's routes). One the
/// table does not know is not.
pub fn has_context_tools(harness: &str) -> bool {
    use crate::sessions::live::capabilities::support;
    use aeroric_protocol::live_capability::{Feature, Place, SupportState};
    family_of(harness).is_some_and(|family| {
        support(family, Place::Local, Feature::ContextTools).state == SupportState::Yes
    })
}

fn family_of(harness: &str) -> Option<ProtocolFamily> {
    Some(match harness {
        "claude" => ProtocolFamily::Claude,
        "codex" => ProtocolFamily::Codex,
        "omp" => ProtocolFamily::Omp,
        "dsh" => ProtocolFamily::Dsh,
        _ => return None,
    })
}

/// `skills` minus the ones not meant for `harness` ([`CLI_SKILL`]).
pub fn for_harness(skills: Vec<SkillInfo>, harness: &str) -> Vec<SkillInfo> {
    let cli = !has_context_tools(harness);
    skills
        .into_iter()
        .filter(|skill| skill.id != CLI_SKILL || cli)
        .collect()
}

/// What a session should be offered: enabled, and not shadowed by the user's
/// own skill of the same name.
pub fn offered(data_dir: &Path, user_names: &BTreeSet<String>) -> Vec<SkillInfo> {
    let settings = load_settings(data_dir);
    catalog()
        .into_iter()
        .filter(|skill| !settings.disabled.contains(&skill.id) && !user_names.contains(&skill.id))
        .collect()
}

/// Keeps `skills_dir` holding links to exactly `skills` among the entries
/// Aeroric owns there. Anything else in the folder is left alone.
pub fn link_into(skills_dir: &Path, root: &Path, skills: &[SkillInfo]) -> Result<(), String> {
    link_offers(skills_dir, &builtin_offers(root, skills))
}

/// [`link_into`] for any offers.
pub fn link_offers(skills_dir: &Path, offers: &[Offer]) -> Result<(), String> {
    std::fs::create_dir_all(skills_dir)
        .map_err(|e| format!("cannot create {}: {e}", skills_dir.display()))?;
    for skill in offers {
        let link = skills_dir.join(&skill.id);
        let target = skill.dir.clone();
        match std::fs::read_link(&link) {
            Ok(existing) if existing == target => continue,
            Ok(_) if points_into_store(&link) => {
                std::fs::remove_file(&link).map_err(|e| e.to_string())?;
            }
            Ok(_) => continue,                   // someone else's link
            Err(_) if link.exists() => continue, // a real folder: the user's
            Err(_) => {}
        }
        symlink_dir(&target, &link)?;
    }
    let keep: BTreeSet<&str> = offers.iter().map(|s| s.id.as_str()).collect();
    if let Ok(entries) = std::fs::read_dir(skills_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if points_into_store(&path) && !keep.contains(name.as_str()) {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn symlink_dir(target: &Path, link: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, link)
        .map_err(|e| format!("cannot link {}: {e}", link.display()))
}

#[cfg(not(unix))]
fn symlink_dir(_: &Path, link: &Path) -> Result<(), String> {
    Err(format!(
        "cannot link {}: unsupported platform",
        link.display()
    ))
}

/// A session-only Claude Code plugin named `aeroric` holding links to
/// `skills`; one folder per distinct set so concurrent sessions don't race.
pub fn claude_plugin(
    data_dir: &Path,
    root: &Path,
    skills: &[SkillInfo],
) -> Result<PathBuf, String> {
    claude_plugin_offers(data_dir, &builtin_offers(root, skills))
}

/// [`claude_plugin`] for any offers.
pub fn claude_plugin_offers(data_dir: &Path, offers: &[Offer]) -> Result<PathBuf, String> {
    claude_plugin_with(data_dir, offers, None, &[])
}

/// H6: the plugin, also holding the capability packs' event handlers. `roles`
/// are the definitions its `agents/` is going to hold: they count in the
/// folder's name, or two sessions given different ones would rewrite each
/// other's.
fn claude_plugin_with(
    data_dir: &Path,
    offers: &[Offer],
    hooks: Option<&serde_json::Value>,
    roles: &[(String, String)],
) -> Result<PathBuf, String> {
    let mut hasher = Sha256::new();
    hasher.update(content_hash());
    if let Some(hooks) = hooks {
        hasher.update(hooks.to_string().as_bytes());
        hasher.update([0]);
    }
    for skill in offers {
        hasher.update(skill.id.as_bytes());
        hasher.update([0]);
        hasher.update(skill.version.as_bytes());
        hasher.update([0]);
    }
    for (name, definition) in roles {
        hasher.update(name.as_bytes());
        hasher.update([0]);
        hasher.update(definition.as_bytes());
        hasher.update([0]);
    }
    let key: String = hasher.finalize()[..4]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let dir = base_dir(data_dir).join("claude-plugins").join(key);
    let manifest = dir.join(".claude-plugin").join("plugin.json");
    if !manifest.is_file() {
        std::fs::create_dir_all(manifest.parent().unwrap()).map_err(|e| e.to_string())?;
        let body = serde_json::json!({
            "name": "aeroric",
            "description": "Aeroric 内置技能（工作配方）",
            "version": content_hash(),
        });
        std::fs::write(&manifest, serde_json::to_vec_pretty(&body).unwrap())
            .map_err(|e| e.to_string())?;
    }
    if !offers.is_empty() {
        link_offers(&dir.join("skills"), offers)?;
    }
    let hooks_file = dir.join("hooks").join("hooks.json");
    match hooks {
        Some(hooks) => {
            let body = serde_json::to_string_pretty(hooks).map_err(|e| e.to_string())?;
            if std::fs::read_to_string(&hooks_file).ok().as_ref() != Some(&body) {
                // Whole or not at all: another session may be starting with it.
                super::atomic_install(&hooks_file, &body)?;
            }
        }
        None => {
            let _ = std::fs::remove_file(&hooks_file);
        }
    }
    Ok(dir)
}

/// The plugin a Claude session of `project` is started with: `offers`, `roles`
/// and the packs' event handlers. `None` when there is nothing to put in it.
fn session_plugin(
    data_dir: &Path,
    project: Option<&str>,
    offers: &[Offer],
    roles: &[Role],
) -> Result<Option<PathBuf>, String> {
    // H6: only the trusted packs' event handlers.
    let hooks = super::pack_hooks::claude(&packs::load(data_dir).0, project);
    let target = native_roles::Target::ClaudePlugin;
    let definitions = native_roles::definitions(target, roles);
    if offers.is_empty() && hooks.is_none() && definitions.is_empty() {
        return Ok(None);
    }
    let plugin = claude_plugin_with(data_dir, offers, hooks.as_ref(), &definitions)?;
    project_roles(&plugin.join("agents"), target, roles);
    Ok(Some(plugin))
}

/// Ids of Aeroric's marked copies in `cwd/.agents/skills`.
pub fn project_copies(cwd: &Path) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    if let Ok(entries) = std::fs::read_dir(cwd.join(".agents/skills")) {
        for entry in entries.flatten() {
            if entry.path().join(MARKER).is_file() {
                ids.insert(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    ids
}

/// Brings the project's marked copies in line with `skills` (Q14): missing
/// ones are copied, outdated ones replaced, turned-off ones handed to
/// `remove` (the host moves them to the Trash, Q16). A folder without the
/// marker is the user's and never touched. Updates `.git/info/exclude` (Q15).
pub fn sync_project(
    cwd: &Path,
    root: &Path,
    skills: &[SkillInfo],
    remove: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    sync_offers(cwd, &builtin_offers(root, skills), remove)
}

/// [`sync_project`] for any offers; each copy's marker holds its version.
pub fn sync_offers(
    cwd: &Path,
    skills: &[Offer],
    remove: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let dir = cwd.join(".agents/skills");
    let existing = project_copies(cwd);
    if skills.is_empty() && existing.is_empty() {
        return Ok(());
    }
    for skill in skills {
        place(cwd, skill, remove)?;
    }
    let wanted: BTreeSet<&str> = skills.iter().map(|s| s.id.as_str()).collect();
    for id in &existing {
        if !wanted.contains(id.as_str()) {
            remove(&dir.join(id))?;
        }
    }
    write_exclude(cwd)
}

/// The copies in `cwd/.agents/skills` for a session that also has a home.
/// `limited` are put there. Of the others, the built-in ones are left to the
/// direct Codex session that put them there. A pack's or a learned one is that
/// session's as well when it has left built-in ones, and is read here too: one
/// the project still has (`open`) is brought to its version. Any other goes: what
/// sessions with a home left there is in the home by now, or not the project's.
fn sync_beside_home(
    cwd: &Path,
    limited: &[Offer],
    open: impl FnOnce() -> Vec<Offer>,
    remove: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let dir = cwd.join(".agents/skills");
    let mut left = project_copies(cwd);
    let copies = left.len();
    left.retain(|id| {
        std::fs::read_to_string(dir.join(id).join(MARKER)).is_ok_and(|version| {
            let version = version.trim();
            version.starts_with("pack-") || version.starts_with("learned-")
        })
    });
    let direct_codex = copies > left.len();
    if limited.is_empty() && left.is_empty() {
        return Ok(());
    }
    let synced = (|| {
        for skill in limited {
            left.remove(&skill.id);
            place(cwd, skill, remove)?;
        }
        let kept = (direct_codex && !left.is_empty()).then(open);
        for skill in kept.iter().flatten() {
            if left.remove(&skill.id) {
                place(cwd, skill, remove)?;
            }
        }
        left.iter().try_for_each(|id| remove(&dir.join(id)))
    })();
    // What was put there is hidden from git, whatever failed after it.
    write_exclude(cwd).and(synced)
}

/// Removes every marked copy and what hides them from git; returns how many.
pub fn remove_from_project(
    cwd: &Path,
    remove: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<usize, String> {
    let turn = turn_in(cwd);
    let _turn = turn.lock();
    let copies = project_copies(cwd);
    for id in &copies {
        remove(&cwd.join(".agents/skills").join(id))?;
    }
    write_exclude(cwd)?;
    Ok(copies.len())
}

/// Brings `skill`'s copy in `cwd` to its version: one at that version and a
/// folder without the marker (the user's) are left alone.
fn place(
    cwd: &Path,
    skill: &Offer,
    remove: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let target = cwd.join(".agents/skills").join(&skill.id);
    if target.exists() {
        match std::fs::read_to_string(target.join(MARKER)) {
            Ok(version) if version.trim() == skill.version => return Ok(()),
            Ok(_) => {}
            Err(_) => return Ok(()), // the user's own folder
        }
    }
    install(cwd, &target, skill, remove)
}

/// Puts `skill` at `target` whole or not at all (C 批 2026-11-08): it is
/// built in [`STAGING`], marked, then swapped in. It used to be deleted and
/// copied in place: a copy that failed halfway was left without its marker,
/// taken for the user's folder and never repaired, and edits made to the
/// copy were silently gone. Now a failed build leaves the old copy as it
/// was, and an old copy changed since it was made goes to `remove` (the
/// Trash) rather than being deleted.
fn install(
    cwd: &Path,
    target: &Path,
    skill: &Offer,
    remove: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let staging = cwd.join(STAGING);
    let work = staging.join(uuid::Uuid::new_v4().simple().to_string());
    let fresh = work.join("new").join(&skill.id);
    let built = (|| {
        copy_tree(&skill.dir, &fresh)?;
        let manifest = manifest_of(&fresh)?;
        std::fs::write(fresh.join(MANIFEST), manifest).map_err(|e| e.to_string())?;
        std::fs::write(fresh.join(MARKER), &skill.version).map_err(|e| e.to_string())?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        if !target.exists() {
            return std::fs::rename(&fresh, target).map_err(|e| e.to_string());
        }
        let old = work.join("old").join(&skill.id);
        std::fs::create_dir_all(work.join("old")).map_err(|e| e.to_string())?;
        std::fs::rename(target, &old).map_err(|e| e.to_string())?;
        if let Err(error) = std::fs::rename(&fresh, target) {
            let _ = std::fs::rename(&old, target);
            return Err(error.to_string());
        }
        if changed_since_made(&old) {
            // An edited copy that will not go to the Trash stays where it is
            // now; clearing the staging area below would have lost it.
            if let Err(error) = remove(&old) {
                return Err(format!("{error}；改过的旧副本留在 {}", old.display()));
            }
            Ok(())
        } else {
            std::fs::remove_dir_all(&old).map_err(|e| e.to_string())
        }
    })();
    if work.join("old").join(&skill.id).exists() && built.is_err() {
        return built;
    }
    let _ = std::fs::remove_dir_all(&work);
    let _ = std::fs::remove_dir(&staging);
    built
}

/// One `hash  path` line per file under `dir` (but the marker files),
/// sorted.
pub(crate) fn manifest_of(dir: &Path) -> Result<String, String> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) -> Result<(), String> {
        let entries =
            std::fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if dir == base && (name == MARKER || name == MANIFEST) {
                continue;
            }
            if path.is_dir() {
                walk(&path, base, out)?;
            } else {
                let bytes = std::fs::read(&path)
                    .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
                let hash: String = Sha256::digest(&bytes)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                let relative = path.strip_prefix(base).unwrap_or(&path);
                out.push(format!("{hash}  {}", relative.display()));
            }
        }
        Ok(())
    }
    let mut lines = Vec::new();
    walk(dir, dir, &mut lines)?;
    lines.sort();
    Ok(lines.join("\n") + "\n")
}

/// Whether a copy's files differ from its manifest. A copy made before
/// manifests existed cannot tell, and counts as unchanged.
fn changed_since_made(copy: &Path) -> bool {
    match std::fs::read_to_string(copy.join(MANIFEST)) {
        Ok(made) => manifest_of(copy).map_or(true, |now| now != made),
        Err(_) => false,
    }
}

/// Copies the folder `from` with everything in it. A link is followed only
/// while it stays inside `from`: a pack picked for import may link to
/// anything on the disk, and its copy is handed to agents.
pub(crate) fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    copy_all_but(from, to, &|_, _| false)
}

/// [`copy_tree`] without the file `left_out`, and without a link to it.
pub(super) fn copy_tree_without(from: &Path, to: &Path, left_out: &Path) -> Result<(), String> {
    let left_out = left_out
        .canonicalize()
        .map_err(|e| format!("cannot read {}: {e}", left_out.display()))?;
    copy_all_but(from, to, &|_, real| real == left_out)
}

/// [`copy_tree`] without what `left_out` says, asked with each entry as it
/// stands in `from` and with where it leads.
pub(super) fn copy_all_but(
    from: &Path,
    to: &Path,
    left_out: &dyn Fn(&Path, &Path) -> bool,
) -> Result<(), String> {
    let root = from
        .canonicalize()
        .map_err(|e| format!("cannot read {}: {e}", from.display()))?;
    copy_inside(&root, from, to, left_out, &mut vec![root.clone()])
}

/// `within`: the real folders being copied, outermost first; a link back to
/// one of them would copy without end.
fn copy_inside(
    root: &Path,
    from: &Path,
    to: &Path,
    left_out: &dyn Fn(&Path, &Path) -> bool,
    within: &mut Vec<PathBuf>,
) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("cannot create {}: {e}", to.display()))?;
    let entries =
        std::fs::read_dir(from).map_err(|e| format!("cannot read {}: {e}", from.display()))?;
    for entry in entries.flatten() {
        let source = entry.path();
        let target = to.join(entry.file_name());
        let real = source
            .canonicalize()
            .map_err(|e| format!("cannot read {}: {e}", source.display()))?;
        if !real.starts_with(root) {
            return Err(format!(
                "{} 是指向文件夹外面的链接，没有拷贝",
                source.display()
            ));
        }
        if left_out(&source, &real) {
            continue;
        }
        if real.is_dir() {
            if within.contains(&real) {
                return Err(format!("{} 链接回了上层文件夹，没有拷贝", source.display()));
            }
            within.push(real);
            copy_inside(root, &source, &target, left_out, within)?;
            within.pop();
        } else {
            std::fs::copy(&source, &target)
                .map_err(|e| format!("cannot copy {}: {e}", source.display()))?;
        }
    }
    Ok(())
}

/// What `git` says in `cwd`; none outside a repository.
fn git(cwd: &Path, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The working folders of the repository `cwd` is in; `None` when git does not
/// lead to all of them.
fn working_folders(cwd: &Path) -> Option<Vec<PathBuf>> {
    let top = |at: &Path| {
        let top = git(at, &["rev-parse", "--show-toplevel"])?;
        Some(PathBuf::from(top.trim_end_matches('\n')))
    };
    let listed = git(cwd, &["worktree", "list", "--porcelain"])?;
    let entries: Vec<&str> = listed.split_terminator("\n\n").collect();
    if entries.len() == 1 {
        return Some(vec![top(cwd)?]);
    }
    let mut folders = Vec::new();
    for entry in entries {
        let at = Path::new(entry.lines().next()?.strip_prefix("worktree ")?);
        // A bare repository has no such folder, and one that was deleted no copy.
        if entry.lines().any(|line| line == "bare") || !at.exists() {
            continue;
        }
        // Where the git directory is elsewhere, as a submodule's is, git names
        // that and not the working folder.
        let is_folder = at.join(".git").exists();
        folders.push(if is_folder { at.into() } else { top(at)? });
    }
    Some(folders)
}

/// Rewrites Aeroric's block in the repository's `info/exclude`, which its
/// worktrees and folders share: a line for each copy in `cwd`, and those there
/// are for the copies elsewhere. A line that hides no copy any more goes, or it
/// would hide the user's own skill of that name; when that cannot be told, it
/// stays, or a copy could be committed.
fn write_exclude(cwd: &Path) -> Result<(), String> {
    let _turn = TURN.lock();
    let Some(common) = git(cwd, &["rev-parse", "--git-common-dir"]) else {
        return Ok(());
    };
    let path = cwd.join(common.trim()).join("info").join("exclude");
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    let within = git(cwd, &["rev-parse", "--show-prefix"]).unwrap_or_default();
    let copies = project_copies(cwd).into_iter();
    let mut lines: BTreeSet<String> = copies
        .map(|id| format!("/{}.agents/skills/{id}/", within.trim()))
        .collect();
    let before = current.lines().skip_while(|line| *line != EXCLUDE_BEGIN);
    let before = before.skip(1).take_while(|line| *line != EXCLUDE_END);
    let elsewhere: Vec<&str> = before.filter(|line| !lines.contains(*line)).collect();
    if !elsewhere.is_empty() {
        let folders = working_folders(cwd);
        let hides = |line: &&str| {
            let copy = Path::new(line.trim_matches('/')).join(MARKER);
            let holds = |top: &PathBuf| top.join(&copy).is_file();
            folders.as_ref().is_none_or(|all| all.iter().any(holds))
        };
        lines.extend(elsewhere.into_iter().filter(hides).map(str::to_string));
    }
    let next = exclude_with(&current, &lines);
    if next == current {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, next).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Pure: `current` with Aeroric's block replaced by `lines`.
pub fn exclude_with(current: &str, lines: &BTreeSet<String>) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let mut inside = false;
    for line in current.lines() {
        if line == EXCLUDE_BEGIN {
            inside = true;
        } else if line == EXCLUDE_END {
            inside = false;
        } else if !inside {
            kept.push(line);
        }
    }
    while kept.last().is_some_and(|line| line.trim().is_empty()) {
        kept.pop();
    }
    let mut out = kept.join("\n");
    if !lines.is_empty() {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(EXCLUDE_BEGIN);
        for line in lines {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        out.push_str(EXCLUDE_END);
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Moves Aeroric's own copy to the Trash (Q16): never a permanent delete.
pub fn move_to_trash(path: &Path) -> Result<(), String> {
    // The Finder does it, and a test does not drive the user's.
    if cfg!(test) {
        return std::fs::remove_dir_all(path).map_err(|e| e.to_string());
    }
    trash::delete(path).map_err(|e| format!("cannot move {} to the Trash: {e}", path.display()))
}

/// Where a session finds the skills.
pub enum Mount<'a> {
    /// A home Aeroric manages (configurations, OMP, DSH): links in
    /// `<home>/skills`, and what is limited to the project beside it.
    Home(&'a Path),
    /// What of [`Mount::Home`] is in the project: for a configured Codex whose
    /// server, which makes the home, has not started yet.
    ProjectCopies,
    /// A direct Claude Code session: a session-only plugin.
    ClaudePlugin,
    /// A direct Codex session: marked copies in its folder (owner's Q9).
    CodexProject,
}

/// Sessions can start at once: held while one is given its skills, and while a
/// repository's `info/exclude` is written.
static TURN: Mutex<()> = Mutex::new(());

/// Held while the copies in the project folder `cwd` are put in place, always
/// before [`TURN`]. The Finder can take its time to move one to the Trash, and
/// only a session in the same folder waits for that.
fn turn_in(cwd: &Path) -> Arc<std::sync::Mutex<()>> {
    static FOLDERS: OnceLock<RepoLocks> = OnceLock::new();
    let folders = FOLDERS.get_or_init(RepoLocks::new);
    folders.lock_for(&cwd.to_string_lossy())
}

/// Prepares the skills for one launch of `harness` in `cwd`, a session of the
/// project with this id; returns the plugin folder a Claude one is started with.
pub fn mount(
    data_dir: &Path,
    harness: &str,
    project: Option<&str>,
    cwd: Option<&Path>,
    mount: Mount,
) -> Result<Option<PathBuf>, String> {
    let home = crate::settings::home_dir();
    mount_for(home.as_deref(), data_dir, harness, project, cwd, mount)
}

/// [`mount`] for the user whose own skills are under `user_home`.
fn mount_for(
    user_home: Option<&Path>,
    data_dir: &Path,
    harness: &str,
    project: Option<&str>,
    cwd: Option<&Path>,
    mount: Mount,
) -> Result<Option<PathBuf>, String> {
    let family = family_of(harness).ok_or_else(|| format!("no skills for {harness}"))?;
    // Nothing of Claude's is in the project.
    let folder = cwd.filter(|_| family != ProtocolFamily::Claude);
    let copies = folder.map(turn_in);
    let _copies = copies.as_ref().map(|turn| turn.lock());
    let turn = TURN.lock();
    let root = materialize(data_dir)?;
    let target = Target {
        family,
        remote: false,
        managed: matches!(mount, Mount::Home(_) | Mount::ProjectCopies),
        project,
    };
    let scope = target.scope_for(data_dir, user_home);
    let users = |harness: &str, cwd| user_skill_names(&user_skill_dirs(harness, cwd, user_home));
    // Other projects' sessions read the home, so what one project has of its own
    // is not to change it: Codex lists both of a name, DSH takes the project's.
    // Claude and OMP would take the home's one, and the user's own is to win.
    let home_for_all =
        target.managed && matches!(family, ProtocolFamily::Codex | ProtocolFamily::Dsh);
    let mut own = users(harness, cwd.filter(|_| !home_for_all));
    if let Mount::Home(home) = &mount {
        own.extend(user_skill_names(&[home.join("skills")]));
    }
    let mut offers = builtin_offers(&root, &for_harness(offered(data_dir, &own), harness));
    // H6, B5-3b: the user's own of the same name wins, a built-in name is never
    // taken.
    offers.extend(given(data_dir, scope, &own));
    match mount {
        Mount::ClaudePlugin => {
            let roles = native_roles::library(data_dir, scope);
            return session_plugin(data_dir, project, &offers, &roles);
        }
        Mount::CodexProject => {
            drop(turn);
            if let Some(cwd) = cwd {
                sync_offers(cwd, &offers, &move_to_trash)?;
            }
            return Ok(None);
        }
        Mount::Home(_) | Mount::ProjectCopies => {}
    }
    let (mut limited, offers): (Vec<Offer>, Vec<Offer>) =
        offers.into_iter().partition(|offer| offer.limited);
    if home_for_all {
        let own = users(harness, cwd);
        limited.retain(|offer| !own.contains(&offer.id));
    }
    if let Mount::Home(home) = mount {
        // What goes beside the home does not wait for it.
        if let Err(reason) = link_offers(&home.join("skills"), &offers) {
            eprintln!("[aeroric] skills not linked for {harness}: {reason}");
        }
        // H5: the role library as the harness's own subagents.
        let target = match family {
            ProtocolFamily::Claude => Some(native_roles::Target::ClaudeHome),
            ProtocolFamily::Omp => Some(native_roles::Target::OmpHome),
            _ => None,
        };
        if let Some(target) = target {
            let roles = native_roles::library(data_dir, Scope::Managed(None));
            project_roles(&home.join("agents"), target, &roles);
        }
    }
    if family == ProtocolFamily::Claude {
        let roles = native_roles::limited(data_dir, project);
        return session_plugin(data_dir, project, &limited, &roles);
    }
    drop(turn);
    if let Some(cwd) = cwd {
        // Whose copies they are says which of them stay: Codex's own rules.
        let open = || {
            let _turn = TURN.lock();
            given(
                data_dir,
                Scope::Session(project),
                &users("codex", Some(cwd)),
            )
        };
        sync_beside_home(cwd, &limited, open, &move_to_trash)?;
    }
    Ok(None)
}

/// H5: a role projection that fails is logged; the skills still mount.
fn project_roles(dir: &Path, target: native_roles::Target, roles: &[Role]) {
    if let Err(reason) = native_roles::write(dir, target, roles) {
        eprintln!("[aeroric] roles not given as {target:?} subagents: {reason}");
    }
}

/// The invocation a harness understands for a skill (Q13). `in_plugin`: a direct
/// Claude Code session has them all there, one with an Agent configuration
/// those limited to its project.
pub fn invocation(harness: &str, id: &str, in_plugin: bool) -> String {
    match harness {
        "codex" => format!("${id}"),
        "claude" if in_plugin => format!("/aeroric:{id}"),
        _ => format!("/{id}"),
    }
}

#[cfg(test)]
#[path = "builtin_skills_tests.rs"]
mod tests;
