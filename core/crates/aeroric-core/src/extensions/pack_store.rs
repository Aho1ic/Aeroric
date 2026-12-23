//! H6 step 3 (2026-11-21): managing capability packs — what the 能力包 page
//! shows and changes. Writes go to `<data>/packs/<id>/pack.json` (0600: a
//! server's environment can hold keys), and a server's header values to the
//! credential vault: first there, then the file, then the old entry goes.
//! Nothing here runs a pack.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use aeroric_protocol::packs::{Pack, PackItem, PackScope, PackServer, PackSource};
use aeroric_protocol::ProtocolFamily;
use parking_lot::Mutex;
use serde::Serialize;

use super::packs::{self, Target};
use super::user_config::{self, UserHomes};
use super::{mcp, pack_secrets, secret_text};
use crate::context::SecretStore;

/// What a masked key reads as; saving it back keeps the old one.
pub use super::mcp::MASK;

/// Where a pack the user wrote in Aeroric comes from.
pub const OWN_KIND: &str = "local";
pub const OWN_ORIGIN: &str = "aeroric";

/// Held from reading a `pack.json` to having written it back, and while a
/// pack's keys are read: an entry of the vault goes when its file is replaced.
static PACKS: Mutex<()> = Mutex::new(());

/// The six places a launch of `project` can be, as the page names them.
pub fn targets(project: Option<&str>) -> Vec<(&'static str, Target<'_>)> {
    let at = |family, managed| Target {
        family,
        remote: false,
        managed,
        project,
    };
    vec![
        ("Claude", at(ProtocolFamily::Claude, false)),
        ("Claude（Agent 预设）", at(ProtocolFamily::Claude, true)),
        ("Codex", at(ProtocolFamily::Codex, false)),
        ("Codex（Agent 预设）", at(ProtocolFamily::Codex, true)),
        ("OMP", at(ProtocolFamily::Omp, true)),
        ("DSH", at(ProtocolFamily::Dsh, true)),
    ]
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceItems {
    pub place: String,
    pub items: Vec<PackItem>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackView {
    /// The manifest, its keys masked.
    pub pack: Pack,
    pub trusted: bool,
    /// Every item at each of the six places.
    pub places: Vec<PlaceItems>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Broken {
    pub folder: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub packs: Vec<PackView>,
    pub broken: Vec<Broken>,
}

/// The pack as the page shows it, without its keys. One still waiting to be
/// confirmed shows what it runs or connects to as it is written, and hides only
/// headers and variables named as keys: text made to look like a key could hide
/// a command from the user who is about to allow it.
fn masked(mut pack: Pack) -> Pack {
    let confirmed = packs::trusted(&pack);
    for server in &mut pack.mcp_servers {
        server.secret_ref = None;
        for value in server.headers.values_mut() {
            *value = MASK.to_string();
        }
        if confirmed {
            server.url = server.url.as_deref().map(secret_text::mask_url);
            server.args = secret_text::mask_args(&server.args);
            server.env = mcp::mask_env(&server.env);
            continue;
        }
        for (key, value) in server.env.iter_mut() {
            if !value.is_empty() && mcp::names_a_secret(key) {
                *value = MASK.to_string();
            }
        }
    }
    if confirmed {
        for hook in &mut pack.hooks {
            hook.command = secret_text::mask_command(&hook.command);
        }
    }
    pack
}

/// The arguments the page sent back, with the keys of `old` in place of their
/// masks. A masked argument is known by how it reads, and by the one before it
/// when nothing but the mask is left of it.
fn args_with_keys(args: Vec<String>, old: &[String]) -> Result<Vec<String>, String> {
    if !args.iter().any(|arg| mcp::looks_masked(arg)) {
        return Ok(args);
    }
    fn places(args: &[String]) -> Vec<(Option<&str>, &str)> {
        let before = std::iter::once(None).chain(args.iter().map(|arg| Some(arg.as_str())));
        before
            .zip(args)
            .map(|(before, arg)| (before.filter(|_| arg == MASK), arg.as_str()))
            .collect()
    }
    let shown = secret_text::mask_args(old);
    let (shown, sent) = (places(&shown), places(&args));
    sent.iter()
        .enumerate()
        .map(|(at, place)| {
            if !mcp::looks_masked(place.1) {
                return Ok(place.1.to_string());
            }
            let held: Vec<&String> = shown
                .iter()
                .zip(old)
                .filter(|(there, _)| *there == place)
                .map(|(_, arg)| arg)
                .collect();
            let like_it = |places: &[(Option<&str>, &str)]| {
                places.iter().filter(|there| *there == place).count()
            };
            // Several that read alike are told apart by their order.
            let nth = if held.windows(2).all(|two| two[0] == two[1]) {
                0
            } else if like_it(&sent) == held.len() {
                like_it(&sent[..at])
            } else {
                held.len()
            };
            held.get(nth)
                .map(|arg| arg.to_string())
                .ok_or_else(|| "参数里的 •••••••• 对不上原来的密钥，要重新填".to_string())
        })
        .collect()
}

/// Every pack, its servers' header values filled in, and the folders that hold
/// none that can be read.
pub fn load(data_dir: &Path, secrets: &dyn SecretStore) -> (Vec<Pack>, Vec<(String, String)>) {
    let _packs = PACKS.lock();
    let (mut found, broken) = packs::load(data_dir);
    pack_secrets::fill(&mut found, secrets);
    (found, broken)
}

/// Every pack with what each place would be given, as the plan decides it. A
/// pack for some projects only is asked about as a session of one of them that
/// is still `registered`. `omp`: the variables an omp process has in any
/// project ([`user_config::omp_variables`]). What only one Agent configuration
/// or one project's files hold is not known here; the launch looks again.
pub fn overview(
    data_dir: &Path,
    secrets: &dyn SecretStore,
    homes: &UserHomes,
    registered: &[String],
    omp: &BTreeSet<String>,
) -> Overview {
    let (found, broken) = load(data_dir, secrets);
    let codex = user_config::codex_server_names(&[homes.codex.join("config.toml")]);
    let none = BTreeSet::new();
    let mut plans: BTreeMap<Option<&str>, Vec<(&str, packs::Plan)>> = BTreeMap::new();
    for pack in &found {
        let project = packs::own_project(pack, registered);
        plans.entry(project).or_insert_with(|| {
            let planned = targets(project).into_iter().map(|(place, target)| {
                let names = match (target.family, target.managed) {
                    (ProtocolFamily::Codex, false) => &codex,
                    (ProtocolFamily::Omp, _) => omp,
                    _ => &none,
                };
                let plan = packs::plan(data_dir, &found, target, names);
                (place, plan)
            });
            planned.collect()
        });
    }
    let views = found
        .iter()
        .map(|pack| PackView {
            pack: masked(pack.clone()),
            trusted: packs::trusted(pack),
            places: plans[&packs::own_project(pack, registered)]
                .iter()
                .map(|(place, plan)| PlaceItems {
                    place: place.to_string(),
                    items: plan
                        .items
                        .iter()
                        .filter(|i| i.pack == pack.id)
                        .cloned()
                        .collect(),
                })
                .collect(),
        })
        .collect();
    Overview {
        packs: views,
        broken: broken
            .into_iter()
            .map(|(folder, reason)| Broken { folder, reason })
            .collect(),
    }
}

fn pack_dir(data_dir: &Path, id: &str) -> Result<std::path::PathBuf, String> {
    if !packs::valid_id(id) {
        return Err("id 只能用字母、数字、- 和 _".into());
    }
    Ok(packs::dir(data_dir).join(id))
}

fn read(data_dir: &Path, id: &str) -> Result<Pack, String> {
    let file = pack_dir(data_dir, id)?.join(packs::MANIFEST);
    let text = std::fs::read_to_string(&file).map_err(|_| format!("没有能力包 {id}"))?;
    packs::parse(&text).map_err(|why| format!("能力包 {id} 的清单读不了：{why}"))
}

fn write(data_dir: &Path, pack: &Pack) -> Result<(), String> {
    write_at(&pack_dir(data_dir, &pack.id)?, pack)
}

fn write_at(dir: &Path, pack: &Pack) -> Result<(), String> {
    let text = serde_json::to_string_pretty(pack).map_err(|e| e.to_string())?;
    crate::settings::atomic_write_private(&dir.join(packs::MANIFEST), &format!("{text}\n"))
}

/// Write a pack there is no folder of yet; a failure leaves none.
fn write_new(data_dir: &Path, pack: &Pack) -> Result<(), String> {
    let dir = pack_dir(data_dir, &pack.id)?;
    write_at(&dir, pack).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&dir);
    })
}

/// Put the header values of `pack`'s servers in the vault, then `write` the
/// pack, which has only their names left. A failure leaves neither.
fn seal_and_write(
    pack: &mut Pack,
    secrets: &dyn SecretStore,
    write: impl FnOnce(&Pack) -> Result<(), String>,
) -> Result<(), String> {
    pack_secrets::seal(&mut pack.mcp_servers, secrets)?;
    write(pack).inspect_err(|_| {
        pack_secrets::forget(&pack.mcp_servers, secrets);
    })
}

/// Put the values of `old` in place of the masked headers of `server`. Only for
/// the same scheme, host and port: whoever changes the URL would otherwise get
/// a key they cannot see sent to a place of their choice.
fn headers_with_keys(server: &mut PackServer, old: &PackServer) -> Result<(), String> {
    let same = match (&server.url, &old.url) {
        (Some(url), Some(old)) => mcp::same_origin(url, old),
        _ => false,
    };
    for (name, value) in &mut server.headers {
        if !mcp::looks_masked(value) {
            continue;
        }
        let held = old.headers.get(name);
        *value = match held.filter(|held| *value == MASK && !held.is_empty()) {
            Some(held) if same => held.clone(),
            Some(_) => {
                return Err(format!(
                    "请求头 {name} 的值要重新填：网址换了地方，原来的密钥不带过去"
                ))
            }
            None => return Err(format!("请求头 {name} 的值要重新填：找不到它原来的值")),
        };
    }
    Ok(())
}

/// The ids `scope` lists, none for every project. Each is a registered project
/// or one of `listed`, the pack's own: a project that was removed stays until
/// the user takes it off.
fn projects_in(
    scope: &PackScope,
    registered: &[String],
    listed: Option<&Vec<String>>,
) -> Result<Option<Vec<String>>, String> {
    let PackScope::Projects { ids } = scope else {
        return Ok(None);
    };
    let mut projects: Vec<String> = Vec::new();
    for id in ids {
        if !registered.contains(id) && !listed.is_some_and(|listed| listed.contains(id)) {
            return Err("选的项目里有一个找不到了，重新选".into());
        }
        if !projects.contains(id) {
            projects.push(id.clone());
        }
    }
    if projects.is_empty() {
        return Err("至少选一个项目".into());
    }
    Ok(Some(projects))
}

/// An MCP server the user adds in Aeroric: a pack of its own, named after
/// it, trusted because the user wrote it. Only with `replace` is one that
/// exists saved over; a key left masked keeps what it was. Without a `scope` a
/// new one is for every project, and one that exists stays for those it had.
pub fn save_server(
    data_dir: &Path,
    secrets: &dyn SecretStore,
    server: PackServer,
    replace: bool,
    scope: Option<&PackScope>,
    registered: &[String],
) -> Result<Pack, String> {
    let _packs = PACKS.lock();
    let name = server.name.trim().to_string();
    let dir = pack_dir(data_dir, &name)?;
    let mut existing = read(data_dir, &name).ok();
    if let Some(pack) = &existing {
        // The disk does not tell `GitHub` from `github`.
        if pack.id != name {
            return Err(format!("已经有 {} 了，名字不分大小写", pack.id));
        }
        if pack.source.kind != OWN_KIND || pack.source.origin != OWN_ORIGIN {
            return Err(format!(
                "已有一个叫 {name} 的能力包，不是在这里添加的服务器"
            ));
        }
        if !replace {
            return Err(format!("已经有叫 {name} 的服务器了"));
        }
    } else if dir.exists() {
        return Err(format!("{} 已存在", dir.display()));
    }
    let listed = existing.as_ref().and_then(|pack| pack.projects.clone());
    let projects = match scope {
        Some(scope) => projects_in(scope, registered, listed.as_ref())?,
        None => listed,
    };
    if let Some(pack) = &mut existing {
        pack_secrets::fill(std::slice::from_mut(pack), secrets);
    }
    let old = existing
        .as_ref()
        .and_then(|pack| pack.mcp_servers.first())
        .cloned()
        .unwrap_or_default();
    let server = server_with_keys(PackServer { name, ..server }, &old)?;
    mcp::check_server(&server)?;
    if let Some(header) = mcp::header_without_value(&server) {
        return Err(format!("请求头 {header} 没有填值"));
    }
    let mut pack = Pack {
        id: server.name.clone(),
        name: server.name.clone(),
        description: server.description.clone(),
        source: PackSource {
            kind: OWN_KIND.into(),
            origin: OWN_ORIGIN.into(),
            revision: None,
        },
        confirmed: true,
        enabled: existing.as_ref().is_none_or(|p| p.enabled),
        projects,
        mcp_servers: vec![server],
        ..Pack::default()
    };
    match existing {
        None => seal_and_write(&mut pack, secrets, |pack| write_new(data_dir, pack))?,
        Some(old) => {
            seal_and_write(&mut pack, secrets, |pack| write(data_dir, pack))?;
            pack_secrets::forget(&old.mcp_servers, secrets);
        }
    }
    Ok(masked(pack))
}

/// The server the page sent, with the keys of `old` in place of their masks and
/// without what belongs to the other kind: a command, or a URL.
fn server_with_keys(server: PackServer, old: &PackServer) -> Result<PackServer, String> {
    let mut kept = PackServer {
        name: server.name,
        description: server.description,
        enabled: server.enabled,
        ..PackServer::default()
    };
    if let Some(url) = server.url {
        kept.url = Some(url.trim().to_string());
        kept.headers = server.headers;
        headers_with_keys(&mut kept, old)?;
        return Ok(kept);
    }
    kept.command = server.command.trim().to_string();
    kept.args = args_with_keys(server.args, &old.args)?;
    kept.env = server.env;
    for (key, value) in kept.env.iter_mut() {
        if !mcp::looks_masked(value) {
            continue;
        }
        *value = match old.env.get(key) {
            Some(held) if *value == MASK || *value == *held => held.clone(),
            _ => return Err(format!("{key} 的值要重新填：找不到它原来的值")),
        };
    }
    Ok(kept)
}

/// A server brought in from the `.mcp.json` of the project `id`: a pack of its
/// own for that project, whose source is that file. Others can change the file
/// in the repository, so nothing runs before the user confirms it.
pub(super) fn add_project_server(
    data_dir: &Path,
    secrets: &dyn SecretStore,
    server: PackServer,
    file: &Path,
    id: &str,
) -> Result<(), String> {
    let _packs = PACKS.lock();
    let dir = pack_dir(data_dir, &server.name)?;
    if dir.exists() {
        return Err(format!("{} 已存在", dir.display()));
    }
    mcp::check_server(&server)?;
    let mut pack = Pack {
        id: server.name.clone(),
        name: server.name.clone(),
        source: PackSource {
            kind: OWN_KIND.into(),
            origin: file.to_string_lossy().into_owned(),
            revision: None,
        },
        confirmed: false,
        enabled: true,
        projects: Some(vec![id.to_string()]),
        mcp_servers: vec![server],
        ..Pack::default()
    };
    seal_and_write(&mut pack, secrets, |pack| write_new(data_dir, pack))
}

/// The saved server the 测试 button starts or connects to, keys filled in. A
/// pack whose source is not confirmed is refused.
pub fn server_to_test(
    data_dir: &Path,
    secrets: &dyn SecretStore,
    id: &str,
    name: &str,
) -> Result<PackServer, String> {
    let _packs = PACKS.lock();
    let mut pack = read(data_dir, id)?;
    if !packs::trusted(&pack) {
        return Err(format!(
            "“{}”的来源还没有确认：测试会运行它的命令或连接它的网址，先确认来源",
            pack.name
        ));
    }
    pack_secrets::fill(std::slice::from_mut(&mut pack), secrets);
    let server = pack
        .mcp_servers
        .into_iter()
        .find(|server| server.name == name)
        .ok_or_else(|| format!("“{}”里没有服务器 {name}", pack.name))?;
    mcp::check_server(&server)?;
    match mcp::header_without_value(&server) {
        Some(header) => Err(packs::no_value(header)),
        None => Ok(server),
    }
}

/// How the name of a folder that is still being imported starts, under `packs/`.
const IMPORTING: &str = ".importing-";

/// Remove what an import that never ended left: only the host that holds the
/// data folder, before it takes a request.
pub fn clear_unfinished_imports(data_dir: &Path) {
    let folders = std::fs::read_dir(packs::dir(data_dir));
    for folder in folders.into_iter().flatten().flatten() {
        if folder.file_name().to_string_lossy().starts_with(IMPORTING) {
            if let Err(e) = std::fs::remove_dir_all(folder.path()) {
                eprintln!("[aeroric] {} not cleared: {e}", folder.path().display());
            }
        }
    }
}

/// Copy a pack folder (holding `pack.json`) in. Its source becomes the
/// folder, whatever the manifest claims, and it starts unconfirmed: its
/// servers and handlers run only after the user confirms it. The header values
/// written in it go to the vault.
pub fn import(data_dir: &Path, secrets: &dyn SecretStore, folder: &Path) -> Result<Pack, String> {
    let text = std::fs::read_to_string(folder.join(packs::MANIFEST))
        .map_err(|_| format!("{} 里没有 {}", folder.display(), packs::MANIFEST))?;
    let mut pack = packs::parse(&text)
        .map_err(|why| format!("{} 不是有效的能力包清单：{why}", packs::MANIFEST))?;
    pack_secrets::drop_references(&mut pack.mcp_servers);
    let _packs = PACKS.lock();
    let dir = pack_dir(data_dir, &pack.id)?;
    if dir.exists() {
        return Err(format!("已有一个 id 为 {} 的能力包", pack.id));
    }
    for server in &pack.mcp_servers {
        mcp::check_server(server).map_err(|why| {
            let name = secret_text::cut(&server.name, 64);
            format!("MCP 服务器 {name} 不能用：{why}")
        })?;
        // A pack's servers cannot be edited here: it would wait for ever.
        if let Some(header) = mcp::header_without_value(server) {
            return Err(format!(
                "MCP 服务器 {} 的请求头 {header} 没有值，在 {} 里填上再导入",
                server.name,
                packs::MANIFEST
            ));
        }
    }
    pack.source = PackSource {
        kind: OWN_KIND.into(),
        origin: folder.to_string_lossy().into_owned(),
        revision: pack.source.revision.take(),
    };
    pack.confirmed = false;
    let staging =
        packs::dir(data_dir).join(format!("{IMPORTING}{}", uuid::Uuid::new_v4().simple()));
    // The folder's own manifest stays out of the data folder: a host that ends
    // halfway would leave its header values there.
    let manifest = folder.join(packs::MANIFEST);
    let copied = super::builtin_skills::copy_tree_without(folder, &staging, &manifest);
    let copied = copied.and_then(|()| {
        seal_and_write(&mut pack, secrets, |pack| {
            write_at(&staging, pack)?;
            std::fs::rename(&staging, &dir).map_err(|e| e.to_string())
        })
    });
    if let Err(why) = copied {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(why);
    }
    Ok(masked(pack))
}

/// Read a pack, change it and write it back.
fn change(data_dir: &Path, id: &str, change: impl FnOnce(&mut Pack)) -> Result<(), String> {
    let _packs = PACKS.lock();
    let mut pack = read(data_dir, id)?;
    change(&mut pack);
    write(data_dir, &pack)
}

pub fn set_enabled(data_dir: &Path, id: &str, enabled: bool) -> Result<(), String> {
    change(data_dir, id, |pack| pack.enabled = enabled)
}

/// The user confirms (or withdraws) a pack's source.
pub fn set_confirmed(data_dir: &Path, id: &str, confirmed: bool) -> Result<(), String> {
    change(data_dir, id, |pack| pack.confirmed = confirmed)
}

/// Which projects a pack is for; answers their ids, none for every project.
pub fn set_scope(
    data_dir: &Path,
    id: &str,
    scope: &PackScope,
    registered: &[String],
) -> Result<Option<Vec<String>>, String> {
    let _packs = PACKS.lock();
    let mut pack = read(data_dir, id)?;
    pack.projects = projects_in(scope, registered, pack.projects.as_ref())?;
    write(data_dir, &pack)?;
    Ok(pack.projects)
}

/// Remove a pack's folder through `discard` (the host moves it to the Trash),
/// then its header values from the vault. One put back from the Trash asks for
/// them again. With a vault that cannot be read the pack stays: once its folder
/// is gone, nothing in Aeroric knows the entry to delete.
pub fn remove(
    data_dir: &Path,
    secrets: &dyn SecretStore,
    id: &str,
    discard: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let _packs = PACKS.lock();
    let dir = pack_dir(data_dir, id)?;
    if !dir.is_dir() {
        return Err(format!("没有能力包 {id}"));
    }
    let servers = read(data_dir, id).map_or(Vec::new(), |pack| pack.mcp_servers);
    if servers.iter().any(|server| server.secret_ref.is_some()) {
        secrets.open().map_err(|why| {
            format!("凭据库现在读不了，它存在里面的请求头删不掉，所以没有删除：{why}")
        })?;
    }
    discard(&dir)?;
    if !pack_secrets::forget(&servers, secrets) {
        return Err("已移到废纸篓，但它的请求头没能从凭据库删掉".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "pack_store_tests.rs"]
mod tests;
