//! 2026-12-23: installing Claude Code plugins, from a folder or a Git address.
//! A plugin is first looked at: its files are staged in a folder of ours, and
//! the page shows what it runs and brings. Installing then takes exactly what
//! was shown, and is the user's confirmation of it.
//!
//! An installed plugin is a pack whose content is in
//! `packs/<id>/versions/<version>/`: `source/` as the plugin wrote it,
//! `skills/`, and that version's `pack.json`. The files are never changed once
//! they are there, for running sessions have their paths. `packs/<id>/pack.json`
//! says which version is in use, so changing it is one write. `packs/<id>/data/`
//! is the plugin's own and stays.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aeroric_protocol::packs::{
    FoundServer, LeftOut, Pack, PackHook, PackScope, PackServer, PackSource,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::plugin_changes::{self, PluginChanges, Side};
use super::plugin_git::{Network, Talk, CANCELLED};
use super::plugin_import::{self, Choice, Imported, Offered, Places, MARKETPLACE};
use super::plugin_tree::{self, File, Files, Tree, MAX_BYTES};
use super::{json_size, mcp, pack_secrets, pack_store, packs, REPLY_LIMIT};
use crate::context::SecretStore;

const GIT: &str = "git";
/// How many plugins can wait for the user's answer, and for how long.
const MOST_HELD: usize = 4;
const HELD_FOR: Duration = Duration::from_secs(60 * 60);
const NOT_A_PLUGIN: &str = "这里不是 Claude Code 插件：没有找到技能、命令、角色、MCP 服务器或 Hook";
const ELSEWHERE: &str = "这是一个插件市场，它的插件都在别的仓库里，用那个仓库的地址来装";

/// Where a plugin is looked for, as the page sends it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PluginSource {
    Folder {
        path: PathBuf,
        /// One of the `choices` of a folder that holds several.
        #[serde(default)]
        subdir: Option<String>,
    },
    Git {
        url: String,
        /// A branch, a tag or a full commit; none for the default branch.
        #[serde(default)]
        reference: Option<String>,
        #[serde(default)]
        subdir: Option<String>,
    },
    /// An installed one, asked for something newer.
    Update { id: String },
}

/// One of several plugins in a repository.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginChoice {
    pub name: String,
    pub description: String,
    /// Sent back to choose it.
    pub subdir: String,
}

/// The reply of `plugins.preview`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginPreview {
    pub preview_id: String,
    pub up_to_date: bool,
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub description: String,
    pub source: PackSource,
    pub content_hash: String,
    pub choices: Vec<PluginChoice>,
    pub skills: Vec<String>,
    pub commands: Vec<String>,
    pub roles: Vec<String>,
    /// As written: only header values are masked.
    pub servers: Vec<FoundServer>,
    /// As they will be run.
    pub hooks: Vec<PackHook>,
    pub left_out: Vec<LeftOut>,
    /// Why it cannot be installed as it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changes: Option<PluginChanges>,
}

/// Where the packs and their header values are.
#[derive(Clone, Copy)]
pub struct Store<'a> {
    pub data_dir: &'a Path,
    pub secrets: &'a dyn SecretStore,
}

/// A folder under `packs/` that is gone when this is, and at the next start at
/// the latest ([`pack_store::clear_unfinished_imports`]).
struct Staging(PathBuf);

impl Staging {
    fn new(data_dir: &Path) -> Result<Self, String> {
        let name = format!("{}plugin-{}", pack_store::IMPORTING, unique());
        let dir = packs::dir(data_dir).join(name);
        crate::settings::ensure_private_dir(&dir)?;
        Ok(Self(dir))
    }

    /// What becomes the pack's folder, or gives it a version.
    fn pack(&self) -> PathBuf {
        self.0.join("pack")
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("[aeroric] {} not removed: {e}", self.0.display());
            }
        }
    }
}

fn unique() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// A plugin the user is looking at.
struct Held {
    id: String,
    /// The page's name for the preview it came from.
    run: String,
    made: Instant,
    staging: Staging,
    /// Its header values are here and nowhere else.
    pack: Pack,
    hash: String,
    /// The folder to look at once more before it is installed.
    folder: Option<(PathBuf, Option<String>)>,
    problem: Option<String>,
    /// For an update, the version it was compared with.
    update: Option<(String, PluginChanges)>,
}

/// A commit that holds several plugins, for the one that is chosen of them:
/// fetching it again can take a minute.
struct Fetched {
    /// The page's name for the preview that listed them.
    run: String,
    made: Instant,
    url: String,
    commit: String,
    /// Shared with whoever reads it: it goes when the last of them is done.
    staging: Arc<Staging>,
}

/// The plugins being looked at.
#[derive(Default)]
pub struct Plugins {
    held: Mutex<Vec<Held>>,
    fetched: Mutex<Option<Fetched>>,
    running: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

/// One running preview; leaves the list when it ends, however it ends.
struct Running<'a> {
    plugins: &'a Plugins,
    run: &'a str,
    stop: Arc<AtomicBool>,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.plugins.running.lock().remove(self.run);
    }
}

impl Running<'_> {
    fn go_on(&self) -> Result<(), String> {
        match self.stop.load(Ordering::SeqCst) {
            true => Err(CANCELLED.into()),
            false => Ok(()),
        }
    }
}

/// A plugin's files, read and not yet understood.
struct Got {
    tree: Tree,
    /// What a marketplace says of it.
    entry: Option<Value>,
    at_marketplace: bool,
    folder_name: String,
    source: PackSource,
}

impl Got {
    fn hash(&self) -> String {
        let said = self.entry.as_ref().map(Value::to_string);
        plugin_tree::digest(&self.tree.files, &said.unwrap_or_default())
    }
}

enum Found {
    One(Box<Got>),
    Several(Vec<Offered>),
    /// The remote is still at the commit that is installed.
    Same,
}

impl Plugins {
    /// Look at a plugin. What it finds is held under `preview_id` until it is
    /// installed, `run` is cancelled, or something newer takes its place. A
    /// repository of several is held until then too.
    pub fn preview(
        &self,
        store: Store,
        network: &Network,
        source: &PluginSource,
        run: &str,
    ) -> Result<PluginPreview, String> {
        let running = self.begin(run)?;
        self.cleared(|held, made| held != run && made.elapsed() < HELD_FOR);
        let staging = Staging::new(store.data_dir)?;
        let mut folder = None;
        let mut installed = None;
        let found = match source {
            PluginSource::Folder { path, subdir } => {
                let subdir = given(subdir);
                folder = Some((path.clone(), subdir.map(str::to_string)));
                from_folder(path, subdir, &running)?
            }
            PluginSource::Git {
                url,
                reference,
                subdir,
            } => {
                let url = network.address(url)?;
                let from = PackSource {
                    kind: GIT.into(),
                    origin: url,
                    reference: given(reference).map(str::to_string),
                    ..PackSource::default()
                };
                from_git(store, network, from, given(subdir), &running)?
            }
            PluginSource::Update { id } => {
                let pack = installed_plugin(store, id)?;
                let from = pack.source.clone();
                // Said, even for the repository itself: it can hold several now.
                let subdir = from.subdir.clone().unwrap_or_else(|| ".".into());
                let found = if from.kind == GIT {
                    let url = network.address(&from.origin)?;
                    let from = PackSource {
                        origin: url,
                        ..from
                    };
                    from_git(store, network, from, Some(&subdir), &running)?
                } else {
                    let path = PathBuf::from(&from.origin);
                    folder = Some((path.clone(), Some(subdir.clone())));
                    from_folder(&path, Some(&subdir), &running)?
                };
                installed = Some(pack);
                found
            }
        };
        let got = match found {
            Found::Several(offered) => return fits(several(offered)),
            Found::Same => return Ok(up_to_date(installed.as_ref())),
            Found::One(got) => got,
        };
        let hash = got.hash();
        if installed
            .as_ref()
            .is_some_and(|p| p.version.as_deref() == Some(version_of(&hash)))
        {
            return Ok(up_to_date(installed.as_ref()));
        }
        let mut manifest = plugin_import::manifest(
            &got.tree.files,
            got.entry.as_ref(),
            got.at_marketplace,
            &got.folder_name,
        )?;
        if let Some(pack) = &installed {
            manifest.id = pack.id.clone();
        }
        let places = places(store.data_dir, &manifest.id, version_of(&hash))?;
        let mut imported = plugin_import::import(&got.tree, &manifest, &places);
        let nothing = plugin_import::is_empty(&imported);
        if nothing && imported.pack.left_out.is_empty() {
            let elsewhere = got.tree.files.contains_key(MARKETPLACE);
            return Err(if elsewhere { ELSEWHERE } else { NOT_A_PLUGIN }.into());
        }
        imported.pack.source = got.source;
        imported.pack.version = Some(version_of(&hash).to_string());
        let changes = installed
            .as_ref()
            .map(|pack| changes(store, pack, &imported, &places))
            .transpose()?;
        if changes.as_ref().is_some_and(PluginChanges::is_none) {
            return Ok(up_to_date(installed.as_ref()));
        }
        let problem = match &installed {
            _ if nothing => Some("里面没有能带进来的内容".to_string()),
            None => taken(store.data_dir, &imported.pack),
            Some(_) => None,
        };
        stage(&staging, &imported)?;
        let pack = imported.pack;
        let shown = PluginPreview {
            preview_id: unique(),
            version: manifest.version,
            content_hash: hash.clone(),
            skills: pack.skills.clone(),
            commands: pack.commands.iter().map(|c| c.name.clone()).collect(),
            roles: pack.roles.iter().map(|r| r.name.clone()).collect(),
            servers: pack.mcp_servers.iter().map(as_written).collect(),
            hooks: pack.hooks.clone(),
            left_out: pack.left_out.clone(),
            problem: problem.clone(),
            changes: changes.clone(),
            ..about(&pack)
        };
        let shown = fits(shown)?;
        let base = installed.and_then(|pack| pack.version);
        self.hold(Held {
            id: shown.preview_id.clone(),
            run: run.to_string(),
            made: Instant::now(),
            staging,
            pack,
            hash,
            folder,
            problem,
            update: base.zip(changes),
        });
        // Cancelled while it was being put there.
        if let Err(why) = running.go_on() {
            self.cleared(|held, _| held != run);
            return Err(why);
        }
        Ok(shown)
    }

    fn begin<'a>(&'a self, run: &'a str) -> Result<Running<'a>, String> {
        let mut running = self.running.lock();
        if run.is_empty() || running.contains_key(run) {
            return Err("这次查看还没有结束".into());
        }
        let stop = Arc::new(AtomicBool::new(false));
        running.insert(run.to_string(), Arc::clone(&stop));
        Ok(Running {
            plugins: self,
            run,
            stop,
        })
    }

    /// Stop the preview `run`, or let go of what it found; false when there is
    /// neither.
    pub fn cancel(&self, run: &str) -> bool {
        let running = self.running.lock().get(run).cloned();
        if let Some(stop) = &running {
            stop.store(true, Ordering::SeqCst);
        }
        self.cleared(|held, _| held != run) || running.is_some()
    }

    /// Keep only what `stays`, by the run it is of and when it was found; true
    /// when something went.
    fn cleared(&self, stays: impl Fn(&str, Instant) -> bool) -> bool {
        let mut held = self.held.lock();
        let before = held.len();
        held.retain(|one| stays(&one.run, one.made));
        let gone = self
            .fetched
            .lock()
            .take_if(|one| !stays(&one.run, one.made));
        held.len() < before || gone.is_some()
    }

    fn hold(&self, new: Held) {
        let mut held = self.held.lock();
        held.retain(|old| old.pack.id != new.pack.id);
        if held.len() >= MOST_HELD {
            held.remove(0);
        }
        held.push(new);
    }

    /// Install or update to exactly what the preview showed: the user has seen
    /// it and says so with this. An update that runs the same as before leaves
    /// the confirmation as it was.
    pub fn install(
        &self,
        store: Store,
        preview: &str,
        hash: &str,
        scope: Option<&PackScope>,
        registered: &[String],
    ) -> Result<Pack, String> {
        let held = {
            let mut all = self.held.lock();
            let at = all.iter().position(|held| held.id == preview);
            all.remove(at.ok_or("这次查看已经过期，重新看一遍再装")?)
        };
        match put_in(store, &held, hash, scope, registered) {
            Ok(pack) => Ok(pack),
            Err(Refused::Changed(why)) => Err(why),
            Err(Refused::Again(why)) => {
                self.hold(held);
                Err(why)
            }
        }
    }
}

enum Refused {
    /// What was shown is not what would be installed.
    Changed(String),
    /// The same preview can be tried again.
    Again(String),
}

impl From<String> for Refused {
    fn from(why: String) -> Self {
        Self::Again(why)
    }
}

fn put_in(
    store: Store,
    held: &Held,
    hash: &str,
    scope: Option<&PackScope>,
    registered: &[String],
) -> Result<Pack, Refused> {
    if held.hash != hash {
        return Err(Refused::Changed(
            "内容和你看过的不一样，重新看一遍再装".into(),
        ));
    }
    if let Some(problem) = &held.problem {
        return Err(Refused::Again(problem.clone()));
    }
    if let Some((path, subdir)) = &held.folder {
        let still = || Ok(());
        let now = in_folder(path, subdir.as_deref(), &still);
        let same = matches!(now, Ok(Found::One(got)) if got.hash() == hash);
        if !same {
            let why = "这个文件夹在你看过之后改过了，重新看一遍再装";
            return Err(Refused::Changed(why.into()));
        }
    }
    let mut pack = held.pack.clone();
    pack.confirmed = true;
    pack.confirmed_runs = Some(packs::runs_digest(&pack));
    let _packs = pack_store::PACKS.lock();
    let dir = pack_store::pack_dir(store.data_dir, &pack.id)?;
    let Some((base, changes)) = &held.update else {
        if let Some(problem) = taken(store.data_dir, &pack) {
            return Err(Refused::Again(problem));
        }
        if let Some(scope) = scope {
            pack.projects = pack_store::projects_in(scope, registered, None)?;
        }
        install_new(store, held, &mut pack, &dir)?;
        return Ok(pack_store::masked(pack));
    };
    let current = pack_store::read(store.data_dir, &pack.id).map_err(Refused::Changed)?;
    if current.version.as_ref() != Some(base) {
        let why = "这个插件刚刚换过版本，重新检查一次更新";
        return Err(Refused::Changed(why.into()));
    }
    if !changes.needs_confirm && !packs::trusted(&current) {
        pack.confirmed = false;
        pack.confirmed_runs = None;
    }
    pack.enabled = current.enabled;
    pack.projects = match scope {
        Some(scope) => pack_store::projects_in(scope, registered, current.projects.as_ref())?,
        None => current.projects.clone(),
    };
    update(store, held, &mut pack, &current, &dir)?;
    Ok(pack_store::masked(pack))
}

fn install_new(store: Store, held: &Held, pack: &mut Pack, dir: &Path) -> Result<(), String> {
    let staged = held.staging.pack();
    let version = version_dir(&staged, pack);
    crate::settings::ensure_private_dir(&staged.join("data"))?;
    pack_store::seal_and_write(pack, store.secrets, |pack| {
        pack_store::write_at(&version, pack)?;
        pack_store::write_at(&staged, pack)?;
        std::fs::rename(&staged, dir).map_err(|e| format!("装不进 {}：{e}", dir.display()))
    })
}

fn update(
    store: Store,
    held: &Held,
    pack: &mut Pack,
    current: &Pack,
    dir: &Path,
) -> Result<(), String> {
    let moved = |from: &Path, to: &Path| {
        std::fs::rename(from, to).map_err(|e| format!("装不进 {}：{e}", to.display()))
    };
    let staged = version_dir(&held.staging.pack(), pack);
    let new = version_dir(dir, pack);
    // The user went back from this version earlier: it is put there afresh.
    let old = held.staging.0.join("old");
    let had = new.is_dir();
    if had {
        moved(&new, &old)?;
    }
    let written = moved(&staged, &new).and_then(|()| {
        pack_store::seal_and_write(pack, store.secrets, |pack| {
            pack_store::write_at(&new, pack)?;
            switch(dir, current, pack)
        })
        .inspect_err(|_| {
            let _ = moved(&new, &staged);
        })
    });
    if let Err(why) = written {
        if had {
            let _ = moved(&old, &new);
        }
        return Err(why);
    }
    if had {
        forget(store, &old);
    }
    let kept = [pack.version.as_deref(), current.version.as_deref()];
    for (name, folder) in versions(dir) {
        if !kept.contains(&Some(name.as_str())) {
            forget(store, &folder);
        }
    }
    Ok(())
}

/// Put `next` in use. The version that goes keeps how it stood, so that going
/// back to it brings back the confirmation it had, and no more.
fn switch(dir: &Path, current: &Pack, next: &Pack) -> Result<(), String> {
    pack_store::write_at(&version_dir(dir, current), current)?;
    pack_store::write_at(dir, next)
}

/// Remove a version nobody can go back to, its header values with it.
fn forget(store: Store, version: &Path) {
    let manifest = std::fs::read_to_string(version.join(packs::MANIFEST));
    if let Some(pack) = manifest.ok().and_then(|text| packs::parse(&text).ok()) {
        pack_secrets::forget(&pack.mcp_servers, store.secrets);
    }
    if let Err(e) = std::fs::remove_dir_all(version) {
        eprintln!("[aeroric] {} not removed: {e}", version.display());
    }
}

/// Go back to the version that was kept; it has its own confirmation.
pub fn roll_back(store: Store, id: &str) -> Result<Pack, String> {
    let _packs = pack_store::PACKS.lock();
    let current = pack_store::read(store.data_dir, id)?;
    let dir = pack_store::pack_dir(store.data_dir, id)?;
    if current.version.is_none() {
        return Err(NOT_INSTALLED.into());
    }
    let other = previous(&dir, &current).ok_or("没有留着的上一版")?;
    let next = Pack {
        enabled: current.enabled,
        projects: current.projects.clone(),
        ..other
    };
    switch(&dir, &current, &next)?;
    Ok(pack_store::masked(next))
}

/// The version of the pack in `dir` that is not in use.
pub(super) fn previous(dir: &Path, current: &Pack) -> Option<Pack> {
    let mut others = versions(dir).into_iter().filter_map(|(name, folder)| {
        let text = std::fs::read_to_string(folder.join(packs::MANIFEST)).ok()?;
        let pack = packs::parse(&text).ok()?;
        let fits = pack.id == current.id && pack.version.as_ref() == Some(&name);
        (fits && pack.version != current.version).then_some(pack)
    });
    others.next()
}

fn versions(dir: &Path) -> Vec<(String, PathBuf)> {
    let entries = std::fs::read_dir(dir.join(packs::VERSIONS));
    let entries = entries.into_iter().flatten().flatten();
    entries
        .map(|entry| {
            (
                entry.file_name().to_string_lossy().into_owned(),
                entry.path(),
            )
        })
        .filter(|(name, _)| packs::valid_id(name))
        .collect()
}

fn version_dir(pack_dir: &Path, pack: &Pack) -> PathBuf {
    let version = pack.version.as_deref().unwrap_or_default();
    pack_dir.join(packs::VERSIONS).join(version)
}

const NOT_INSTALLED: &str = "这不是从文件夹或 Git 地址装的插件";

fn installed_plugin(store: Store, id: &str) -> Result<Pack, String> {
    let _packs = pack_store::PACKS.lock();
    let mut pack = pack_store::read(store.data_dir, id)?;
    if pack.version.is_none() {
        return Err(NOT_INSTALLED.into());
    }
    pack_secrets::fill(std::slice::from_mut(&mut pack), store.secrets);
    Ok(pack)
}

/// Why a new plugin cannot have its id. The disk does not tell `GitHub` from
/// `github`.
fn taken(data_dir: &Path, new: &Pack) -> Option<String> {
    let folders = std::fs::read_dir(packs::dir(data_dir))
        .into_iter()
        .flatten();
    let mut names = folders
        .flatten()
        .map(|folder| folder.file_name().to_string_lossy().into_owned());
    let there = names.find(|name| name.eq_ignore_ascii_case(&new.id))?;
    let same = pack_store::read(data_dir, &there).is_ok_and(|pack| {
        pack.version.is_some()
            && pack.source.kind == new.source.kind
            && pack.source.origin == new.source.origin
            && pack.source.subdir == new.source.subdir
    });
    Some(match same {
        true => "这个插件已经装了，要换新的就检查更新".to_string(),
        false => format!("已经有一个叫 {there} 的，先删掉它才能装这个"),
    })
}

fn version_of(hash: &str) -> &str {
    &hash[..packs::VERSION_DIGITS]
}

fn places(data_dir: &Path, id: &str, version: &str) -> Result<Places, String> {
    let dir = pack_store::pack_dir(data_dir, id)?;
    let text = |path: PathBuf| {
        let text = path.to_str().map(str::to_string);
        text.ok_or("数据目录的路径里有不能用的字符")
    };
    Ok(Places {
        root: text(dir.join(packs::VERSIONS).join(version).join("source"))?,
        data: text(dir.join("data"))?,
    })
}

/// Write what a version holds, but for its `pack.json`: that waits for the
/// header values to be in the vault.
fn stage(staging: &Staging, imported: &Imported) -> Result<(), String> {
    let version = version_dir(&staging.pack(), &imported.pack);
    plugin_tree::write(&imported.source, &version.join("source"))?;
    for (name, files) in &imported.skills {
        plugin_tree::write(files, &version.join("skills").join(name))?;
    }
    Ok(())
}

fn changes(
    store: Store,
    old: &Pack,
    new: &Imported,
    new_places: &Places,
) -> Result<PluginChanges, String> {
    let version = old.version.as_deref().unwrap_or_default();
    let old_places = places(store.data_dir, &old.id, version)?;
    let dir = packs::content_dir(store.data_dir, old);
    // One that cannot be read any more counts as different in every file.
    let read = |folder: PathBuf| -> Files {
        let read = plugin_tree::folder(&folder, &|| Ok(()));
        read.map(|tree| tree.files).unwrap_or_default()
    };
    let skills = old.skills.iter();
    let skills: BTreeMap<String, Files> = skills
        .map(|name| (name.clone(), read(dir.join("skills").join(name))))
        .collect();
    Ok(plugin_changes::between(
        &Side {
            pack: old,
            places: &old_places,
            source: &read(dir.join("source")),
            skills: &skills,
        },
        &Side {
            pack: &new.pack,
            places: new_places,
            source: &new.source,
            skills: &new.skills,
        },
        &new.texts,
    ))
}

// ── What the page is shown ──────────────────────────────────────────────

fn about(pack: &Pack) -> PluginPreview {
    PluginPreview {
        id: pack.id.clone(),
        name: pack.name.clone(),
        description: pack.description.clone(),
        source: pack.source.clone(),
        ..PluginPreview::default()
    }
}

fn up_to_date(pack: Option<&Pack>) -> PluginPreview {
    PluginPreview {
        up_to_date: true,
        ..pack.map(about).unwrap_or_default()
    }
}

fn several(offered: Vec<Offered>) -> PluginPreview {
    let choice = |one: Offered| PluginChoice {
        name: one.name,
        description: one.description,
        subdir: one.subdir,
    };
    PluginPreview {
        choices: offered.into_iter().map(choice).collect(),
        ..PluginPreview::default()
    }
}

/// The command, its variables and the URL in full: text made to look like a key,
/// or a name that sounds like one, could hide a command from the user who is
/// about to allow it.
fn as_written(server: &PackServer) -> FoundServer {
    let headers = server.headers.keys();
    FoundServer {
        name: server.name.clone(),
        command: server.command.clone(),
        args: server.args.clone(),
        env: server.env.clone(),
        url: server.url.clone(),
        headers: headers.map(|n| (n.clone(), mcp::MASK.into())).collect(),
        problem: None,
    }
}

fn fits(preview: PluginPreview) -> Result<PluginPreview, String> {
    match json_size(&preview) > REPLY_LIMIT {
        true => Err("里面的内容太多，列不下".into()),
        false => Ok(preview),
    }
}

// ── Where a plugin comes from ───────────────────────────────────────────

fn given(text: &Option<String>) -> Option<&str> {
    let text = text.as_deref().map(str::trim);
    text.filter(|text| !text.is_empty())
}

/// Which plugin of a folder or repository, from its marketplace's list.
fn chosen(marketplace: Option<File>, subdir: Option<&str>) -> Result<Choice, String> {
    let offered = marketplace.map(|file| plugin_import::marketplace(&file));
    plugin_import::choose(offered.transpose()?.unwrap_or_default(), subdir)
}

fn from_folder(path: &Path, subdir: Option<&str>, running: &Running) -> Result<Found, String> {
    in_folder(path, subdir, &|| running.go_on())
}

fn in_folder(
    path: &Path,
    subdir: Option<&str>,
    go_on: &dyn Fn() -> Result<(), String>,
) -> Result<Found, String> {
    let there = path.canonicalize().ok();
    let there = there.filter(|dir| path.is_absolute() && dir.is_dir());
    let root = there.ok_or_else(|| format!("找不到这个文件夹：{}", path.display()))?;
    let (folder, subdir, entry) = match chosen(marketplace_in(&root)?, subdir)? {
        Choice::Several(offered) => return Ok(Found::Several(offered)),
        Choice::One {
            folder,
            subdir,
            entry,
        } => (folder, subdir, entry),
    };
    let dir = root.join(&folder).canonicalize().ok();
    let dir = dir.filter(|dir| dir.starts_with(&root) && dir.is_dir());
    let dir = dir.ok_or_else(|| format!("里面没有 {folder} 这个文件夹"))?;
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    Ok(Found::One(Box::new(Got {
        tree: plugin_tree::folder(&dir, go_on)?,
        at_marketplace: entry.is_some() && folder.is_empty(),
        entry,
        folder_name: name.into_owned(),
        source: PackSource {
            kind: pack_store::OWN_KIND.into(),
            origin: path.to_string_lossy().into_owned(),
            subdir,
            ..PackSource::default()
        },
    })))
}

fn marketplace_in(root: &Path) -> Result<Option<File>, String> {
    let file = root.join(MARKETPLACE);
    let there = std::fs::symlink_metadata(&file);
    if !there.is_ok_and(|about| about.is_file() && about.len() <= MAX_BYTES) {
        return Ok(None);
    }
    let bytes = std::fs::read(&file).map_err(|e| format!("读不了 {}：{e}", file.display()))?;
    Ok(Some(File {
        executable: false,
        bytes,
    }))
}

/// `from`: the address, its branch or tag, and the commit that is installed.
fn from_git(
    store: Store,
    network: &Network,
    from: PackSource,
    subdir: Option<&str>,
    running: &Running,
) -> Result<Found, String> {
    let staging = Staging::new(store.data_dir)?;
    let dir = staging.0.join("git");
    let talk = Talk::new(network, &from.origin, &dir, Arc::clone(&running.stop))?;
    let tip = talk.tip(from.reference.as_deref())?;
    if from.revision.as_ref() == Some(&tip.commit) {
        return Ok(Found::Same);
    }
    let before = running.plugins.fetched.lock().as_ref().and_then(|one| {
        let same = one.url == from.origin && one.commit == tip.commit;
        same.then(|| Arc::clone(&one.staging))
    });
    let commit = match &before {
        Some(before) => talk.fetched_before(before.0.join("git")),
        None => talk.fetch(&tip)?,
    };
    let (folder, subdir, entry) = match chosen(commit.file(MARKETPLACE)?, subdir)? {
        Choice::Several(offered) => {
            *running.plugins.fetched.lock() = Some(Fetched {
                run: running.run.to_string(),
                made: Instant::now(),
                url: from.origin,
                commit: tip.commit,
                staging: before.unwrap_or_else(|| Arc::new(staging)),
            });
            // Cancelled while it was being put there.
            if let Err(why) = running.go_on() {
                running.plugins.cleared(|run, _| run != running.run);
                return Err(why);
            }
            return Ok(Found::Several(offered));
        }
        Choice::One {
            folder,
            subdir,
            entry,
        } => (folder, subdir, entry),
    };
    let tree = commit.tree(&folder)?;
    let repo = from.origin.trim_end_matches('/').trim_end_matches(".git");
    let place = if folder.is_empty() { repo } else { &folder };
    let name = place.rsplit(['/', ':']).next().unwrap_or(place).to_string();
    Ok(Found::One(Box::new(Got {
        tree,
        at_marketplace: entry.is_some() && folder.is_empty(),
        entry,
        folder_name: name,
        source: PackSource {
            revision: Some(tip.commit),
            subdir,
            ..from
        },
    })))
}

#[cfg(test)]
#[path = "plugin_store_tests.rs"]
mod tests;
