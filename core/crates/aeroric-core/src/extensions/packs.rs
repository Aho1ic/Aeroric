//! H6 (2026-11-21): capability packs on disk, whether to trust them, and
//! what one launch of a harness is given from them. The plan here decides
//! every item; the drivers put the given MCP servers where their harness
//! reads them, and the skill mount (`builtin_skills::mount`) places the
//! skills, commands, roles and event handlers with the same rules.
//!
//! An untrusted pack's MCP servers and event handlers are never projected:
//! they run commands. Nothing here runs anything.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use aeroric_protocol::delegation::Role;
use aeroric_protocol::packs::{Pack, PackItem, PackKind, PackServer};
use aeroric_protocol::ProtocolFamily;

use super::mcp;

/// `<data>/packs/<id>/pack.json`.
pub const DIR: &str = "packs";
pub const MANIFEST: &str = "pack.json";

/// A pack's id is its folder's name: letters, digits, `-` and `_`.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join(DIR)
}

/// Every pack under `<data>/packs/`, by id; a folder that does not hold a
/// readable `pack.json` of its own id is listed in the second vector with why.
pub fn load(data_dir: &Path) -> (Vec<Pack>, Vec<(String, String)>) {
    let mut packs = Vec::new();
    let mut broken = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir(data_dir)) else {
        return (packs, broken);
    };
    for entry in entries.flatten() {
        let folder = entry.file_name().to_string_lossy().into_owned();
        if folder.starts_with('.') || !entry.path().is_dir() {
            continue;
        }
        let file = entry.path().join(MANIFEST);
        let read = std::fs::read_to_string(&file)
            .map_err(|e| format!("读不到 {MANIFEST}：{e}"))
            .and_then(|text| {
                parse(&text).map_err(|why| format!("{MANIFEST} 不是有效的能力包清单：{why}"))
            });
        match read {
            Ok(pack) if pack.id != folder => {
                broken.push((folder, format!("清单里的 id “{}”和文件夹名不一致", pack.id)))
            }
            Ok(pack) if !valid_id(&pack.id) => {
                broken.push((folder, "id 只能用字母、数字、- 和 _".into()))
            }
            Ok(pack) => packs.push(pack),
            Err(why) => broken.push((folder, why)),
        }
    }
    packs.sort_by(|a, b| a.id.cmp(&b.id));
    broken.sort();
    (packs, broken)
}

/// Read a manifest. What is wrong is said without quoting the text, where a key
/// can stand.
pub(super) fn parse(text: &str) -> Result<Pack, String> {
    serde_json::from_str(text).map_err(|e| {
        let said = e.to_string();
        if said.starts_with("missing field") {
            return said;
        }
        format!("第 {} 行第 {} 列附近写得不对", e.line(), e.column())
    })
}

/// May its MCP servers and event handlers run: a built-in or official pack
/// at a known revision, or one whose source the user confirmed.
pub fn trusted(pack: &Pack) -> bool {
    pack.confirmed
        || (matches!(
            pack.source.kind.as_str(),
            "builtin" | "official-marketplace"
        ) && pack.source.revision.is_some())
}

/// Who is launching.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target<'a> {
    pub family: ProtocolFamily,
    /// The agent runs on another machine: a pack's commands are this Mac's.
    pub remote: bool,
    /// The session runs in a home Aeroric manages (an Agent configuration,
    /// OMP, DSH), not the user's own Claude or Codex.
    pub managed: bool,
    /// The id of the session's project. A launch always has one; the page has
    /// none for a pack whose projects were all removed ([`own_project`]).
    pub project: Option<&'a str>,
}

/// Who reads the place that a pack's skills, commands, roles and event handlers
/// are put in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope<'a> {
    /// The sessions of several projects: the folder of an Agent configuration,
    /// of OMP or of DSH. A pack limited to some projects stays out of it.
    Shared,
    /// One session, of this project.
    Session(Option<&'a str>),
}

impl<'a> Scope<'a> {
    /// Who reads the folders a session of `project` has its skills, roles and
    /// handlers put in. Only a direct Claude or Codex session has its own.
    pub fn of(family: ProtocolFamily, managed: bool, project: Option<&'a str>) -> Self {
        match (family, managed) {
            (ProtocolFamily::Claude | ProtocolFamily::Codex, false) => Self::Session(project),
            _ => Self::Shared,
        }
    }
}

/// Why nothing of `pack` is put in a place read by `scope`.
fn closed(pack: &Pack, scope: Scope) -> Option<&'static str> {
    if !pack.enabled {
        return Some(OFF);
    }
    let projects = pack.projects.as_ref()?;
    match scope {
        _ if projects.is_empty() => Some("没有选中任何项目，谁都不给"),
        Scope::Shared => Some("这个目录由几个项目的会话共用，只给部分项目的能力包不放进去"),
        Scope::Session(None) => Some(ALL_REMOVED),
        Scope::Session(Some(project)) => {
            let chosen = projects.iter().any(|id| id == project);
            (!chosen).then_some("只给选中的项目，不包括这个项目")
        }
    }
}

/// The projects a limited pack is for that are still in Aeroric.
pub(super) fn own_projects<'a>(
    pack: &'a Pack,
    registered: &'a [String],
) -> impl Iterator<Item = &'a str> {
    let listed = pack.projects.iter().flatten();
    listed
        .filter(|id| registered.contains(id))
        .map(String::as_str)
}

/// The project the page asks as, to say what a limited pack gives: one of its
/// own.
pub(super) fn own_project<'a>(pack: &'a Pack, registered: &'a [String]) -> Option<&'a str> {
    own_projects(pack, registered).next()
}

fn harness(family: ProtocolFamily) -> &'static str {
    match family {
        ProtocolFamily::Claude => "Claude",
        ProtocolFamily::Codex => "Codex",
        ProtocolFamily::Omp => "OMP",
        ProtocolFamily::Dsh => "DSH",
    }
}

impl<'a> Target<'a> {
    /// Who reads the folders this launch puts skills, roles and handlers in.
    /// Its MCP servers are always its own.
    fn scope(self) -> Scope<'a> {
        Scope::of(self.family, self.managed, self.project)
    }

    /// Where an MCP server goes for this harness.
    fn server_place(self) -> &'static str {
        match self.family {
            ProtocolFamily::Claude => "本次启动的 MCP 配置（--mcp-config）",
            ProtocolFamily::Codex if self.managed => {
                "本次会话的 config.mcp_servers（Agent 配置自己的 Codex 里的同名服务器优先）"
            }
            ProtocolFamily::Codex => "本次会话的 config.mcp_servers",
            ProtocolFamily::Omp => {
                "这次启动自己的文件夹（-e；受管目录和项目 .omp/mcp.json 里的同名服务器优先）"
            }
            ProtocolFamily::Dsh => "session/new 的 mcpServers",
        }
    }

    /// Where a skill (or a command, given as a skill) goes.
    fn skill_place(self, name: &str) -> String {
        match (self.family, self.managed) {
            (ProtocolFamily::Claude, false) => {
                format!("放进会话插件的 skills/（用 /aeroric:{name}）")
            }
            (ProtocolFamily::Codex, false) => "复制到项目的 .agents/skills（带标记）".into(),
            _ => "放进受管目录的 skills/".into(),
        }
    }
}

/// What one launch is given.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub servers: Vec<PackServer>,
    pub items: Vec<PackItem>,
}

pub(super) const OFF: &str = "能力包已停用";
pub(super) const ALL_REMOVED: &str = "选的项目都已移除";
/// Why no command is ever an event handler of these two.
pub(super) const NO_OMP_HOOKS: &str = "OMP 的事件处理是 JS/TS 模块，不接受命令";
pub(super) const NO_DSH_HOOKS: &str = "DSH 没有事件处理的入口";

fn item(pack: &Pack, kind: PackKind, name: &str, ready: bool, basis: String) -> PackItem {
    PackItem {
        pack: pack.id.clone(),
        kind,
        name: name.to_string(),
        ready,
        basis,
    }
}

/// Decide every item of every pack for `target`. `data_dir` holds the packs'
/// skill folders and the role library. The servers' header values are filled in
/// ([`super::pack_secrets::fill`]). `names`: what the harness of this launch has
/// that a server of ours would be mixed up with — for Codex the servers in the
/// settings it reads ([`super::user_config::codex_server_names`]), for OMP its
/// variables ([`super::user_config::omp_variables`]).
pub fn plan(data_dir: &Path, packs: &[Pack], target: Target, names: &BTreeSet<String>) -> Plan {
    let mut out = Plan::default();
    plan_servers(packs, target, names, &mut out);
    for (pack, kind, name, skill) in skills(data_dir, packs, target.scope()) {
        let withheld = match skill {
            Err(why) => Some(why),
            Ok(_) if target.remote => Some("远端会话不投影这台 Mac 上的技能".into()),
            Ok(_) => None,
        };
        out.items.push(match withheld {
            Some(why) => item(pack, kind, &name, false, why),
            None => {
                let place = target.skill_place(&name);
                let given = match kind {
                    PackKind::Command => format!("作为技能{place}"),
                    _ => place,
                };
                item(
                    pack,
                    kind,
                    &name,
                    true,
                    format!("{given}；你自己有同名技能时用你的"),
                )
            }
        });
    }
    plan_roles(data_dir, packs, target, &mut out);
    plan_hooks(packs, target, &mut out);
    out
}

/// Claude Code skips a server with one of these names.
const CLAUDE_KEEPS: [&str; 3] = ["workspace", "claude-in-chrome", "computer-use"];
/// OMP leaves these out while its own browser or Exa tools are on, and says so
/// nowhere.
const OMP_MAY_SKIP: [&str; 7] = [
    "playwright",
    "puppeteer",
    "browserbase",
    "browser-tools",
    "browser-use",
    "browser",
    "exa",
];

/// Why this server is not given to `target`, whatever the other packs have.
fn withheld(
    pack: &Pack,
    server: &PackServer,
    target: Target,
    names: &BTreeSet<String>,
) -> Option<String> {
    let family = target.family;
    if let Some(why) = closed(pack, Scope::Session(target.project)) {
        return Some(why.into());
    }
    if !server.enabled {
        return Some("这个服务器已停用".into());
    }
    if !trusted(pack) {
        return Some("能力包的来源还没有确认，它的 MCP 服务器先不给".into());
    }
    if target.remote {
        return Some("远端会话不投影这台 Mac 上的 MCP 服务器".into());
    }
    if let Err(why) = mcp::check_server(server) {
        return Some(why);
    }
    if let Some(header) = mcp::header_without_value(server) {
        return Some(no_value(header));
    }
    if family == ProtocolFamily::Claude && CLAUDE_KEEPS.contains(&server.name.as_str()) {
        return Some("Claude 自己留着这个名字，换一个名字才能给它".into());
    }
    match family {
        ProtocolFamily::Codex if names.contains(&server.name) => {
            Some("你的 Codex 里已有同名的服务器，用你自己的".into())
        }
        ProtocolFamily::Omp => mcp::changed_by_omp(server, names),
        _ => None,
    }
}

/// The value of `header` is not in the vault: the pack came back from the
/// Trash or from another Mac, or the vault cannot be read.
pub(super) fn no_value(header: &str) -> String {
    format!("请求头 {header} 的值不在这台 Mac 的凭据库里，要重新填")
}

fn plan_servers(packs: &[Pack], target: Target, names: &BTreeSet<String>, out: &mut Plan) {
    let mut taken: Vec<(String, String)> = Vec::new();
    for pack in packs {
        for server in &pack.mcp_servers {
            let withheld = withheld(pack, server, target, names).or_else(|| {
                taken
                    .iter()
                    .find(|(name, _)| *name == server.name)
                    .map(|(_, by)| format!("同名服务器已由能力包“{by}”提供"))
            });
            let (ready, basis) = match withheld {
                Some(why) => (false, why),
                None => {
                    taken.push((server.name.clone(), pack.name.clone()));
                    out.servers.push(server.clone());
                    let skipped = target.family == ProtocolFamily::Omp
                        && OMP_MAY_SKIP.contains(&server.name.as_str());
                    let but = if skipped {
                        "；OMP 自己的浏览器或 Exa 工具开着时，会跳过叫这个名字的服务器"
                    } else {
                        ""
                    };
                    (true, format!("已写进{}{but}", target.server_place()))
                }
            };
            out.items
                .push(item(pack, PackKind::McpServer, &server.name, ready, basis));
        }
    }
}

/// Where a skill comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkillSource {
    /// The pack's `skills/<name>/` folder.
    Folder(PathBuf),
    /// A command, written as a skill's `SKILL.md`.
    Text(String),
}

/// The skills and commands of all packs, in order, each with where it comes
/// from or why it is not offered in a place read by `scope`. A name is offered
/// once: a built-in skill keeps its name, an earlier pack keeps one it took.
pub fn skills<'a>(
    data_dir: &Path,
    packs: &'a [Pack],
    scope: Scope,
) -> Vec<(&'a Pack, PackKind, String, Result<SkillSource, String>)> {
    let builtin: Vec<String> = super::builtin_skills::catalog()
        .into_iter()
        .map(|s| s.id)
        .collect();
    let mut taken: Vec<(String, String)> = Vec::new();
    let mut out = Vec::new();
    for pack in packs {
        let entries = pack
            .skills
            .iter()
            .map(|name| {
                let folder = dir(data_dir).join(&pack.id).join("skills").join(name);
                let source = if folder.join("SKILL.md").is_file() {
                    Ok(SkillSource::Folder(folder))
                } else {
                    Err(format!("包里没有 skills/{name}/SKILL.md"))
                };
                (PackKind::Skill, name.clone(), source)
            })
            .chain(pack.commands.iter().map(|command| {
                let source = if command.body.trim().is_empty() {
                    Err("命令正文为空".to_string())
                } else {
                    let description = if command.description.trim().is_empty() {
                        format!("能力包“{}”的命令 {}", pack.name, command.name)
                    } else {
                        command.description.clone()
                    };
                    Ok(SkillSource::Text(format!(
                        "---\nname: {}\ndescription: {}\n---\n\n{}\n",
                        command.name,
                        serde_json::Value::String(description.replace('\n', " ")),
                        command.body.trim()
                    )))
                };
                (PackKind::Command, command.name.clone(), source)
            }));
        for (kind, name, source) in entries {
            let source = if let Some(why) = closed(pack, scope) {
                Err(why.to_string())
            } else if !valid_id(&name) {
                Err("名字只能用字母、数字、- 和 _".to_string())
            } else if builtin.contains(&name) {
                Err("和 Aeroric 的内置技能同名，用内置的".to_string())
            } else if let Some((_, by)) = taken.iter().find(|(n, _)| *n == name) {
                Err(format!("同名技能已由能力包“{by}”提供"))
            } else {
                source
            };
            if source.is_ok() {
                taken.push((name.clone(), pack.name.clone()));
            }
            out.push((pack, kind, name, source));
        }
    }
    out
}

/// Put a pack skill in Aeroric's skill store (so links to it count as
/// Aeroric's) under a folder named by its content; returns the offer.
pub fn materialize(
    data_dir: &Path,
    pack: &str,
    name: &str,
    source: &SkillSource,
) -> Result<super::builtin_skills::Offer, String> {
    use sha2::{Digest, Sha256};
    let digest = match source {
        SkillSource::Folder(folder) => {
            Sha256::digest(super::builtin_skills::manifest_of(folder)?.as_bytes())
        }
        SkillSource::Text(text) => Sha256::digest(text.as_bytes()),
    };
    let hash: String = digest[..6].iter().map(|b| format!("{b:02x}")).collect();
    let parent = super::builtin_skills::base_dir(data_dir)
        .join(DIR)
        .join(pack);
    let target = parent.join(format!("{name}-{hash}"));
    let done = parent.join(format!("{name}-{hash}.complete"));
    if !done.is_file() {
        let _ = std::fs::remove_dir_all(&target);
        match source {
            SkillSource::Folder(folder) => super::builtin_skills::copy_tree(folder, &target)?,
            SkillSource::Text(text) => {
                std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
                std::fs::write(target.join("SKILL.md"), text).map_err(|e| e.to_string())?;
            }
        }
        std::fs::write(&done, &hash).map_err(|e| e.to_string())?;
    }
    Ok(super::builtin_skills::Offer {
        id: name.to_string(),
        dir: target,
        version: format!("pack-{hash}"),
    })
}

/// The skills the packs offer in a place read by `scope`; one that cannot be
/// placed is logged and left out.
pub fn skill_offers(data_dir: &Path, scope: Scope) -> Vec<super::builtin_skills::Offer> {
    let (packs, _) = load(data_dir);
    skills(data_dir, &packs, scope)
        .into_iter()
        .filter_map(|(pack, _, name, source)| {
            let source = source.ok()?;
            materialize(data_dir, &pack.id, &name, &source)
                .map_err(|why| {
                    eprintln!("[aeroric] pack skill {}/{name} not placed: {why}", pack.id)
                })
                .ok()
        })
        .collect()
}

/// The packs' roles that join the role library for the harnesses' own
/// subagents in a place read by `scope`: those whose id the library (or an
/// earlier pack) does not have yet.
pub fn roles(
    packs: &[Pack],
    library: &[Role],
    scope: Scope,
) -> Vec<(String, Role, Result<(), String>)> {
    let mut taken: Vec<String> = library.iter().map(|r| r.id.clone()).collect();
    let mut out = Vec::new();
    for pack in packs {
        for role in &pack.roles {
            let state = if let Some(why) = closed(pack, scope) {
                Err(why.to_string())
            } else if taken.contains(&role.id) {
                Err("角色库里已有同 id 的角色".to_string())
            } else {
                taken.push(role.id.clone());
                Ok(())
            };
            out.push((pack.id.clone(), role.clone(), state));
        }
    }
    out
}

fn plan_roles(data_dir: &Path, packs: &[Pack], target: Target, out: &mut Plan) {
    let library =
        crate::sessions::live::delegation::roles::list(Some(&data_dir.join("delegations")));
    for (pack_id, role, state) in roles(packs, &library, target.scope()) {
        let pack = packs
            .iter()
            .find(|p| p.id == pack_id)
            .expect("the role's pack");
        let target_of = match target.family {
            ProtocolFamily::Claude if target.managed => {
                Some(super::native_roles::Target::ClaudeHome)
            }
            ProtocolFamily::Claude => Some(super::native_roles::Target::ClaudePlugin),
            ProtocolFamily::Omp => Some(super::native_roles::Target::OmpHome),
            _ => None,
        };
        let withheld = match (&state, target_of) {
            (Err(why), _) => Some(why.clone()),
            _ if target.remote => Some("远端会话不投影这台 Mac 上的角色".into()),
            (_, None) if target.family == ProtocolFamily::Codex => {
                Some("Codex 的自定义代理不能收窄父会话的沙盒，不投影".into())
            }
            (_, None) => Some(format!("{} 没有原生子代理定义", harness(target.family))),
            (Ok(()), Some(_)) => super::native_roles::not_projected(&role).map(str::to_string),
        };
        out.items.push(match (withheld, target_of) {
            (Some(why), _) => item(pack, PackKind::Role, &role.id, false, why),
            (None, Some(native)) => item(
                pack,
                PackKind::Role,
                &role.id,
                true,
                format!(
                    "写成原生子代理 {}",
                    super::native_roles::shown_name(native, &role)
                ),
            ),
            (None, None) => unreachable!("a role with no native target is withheld"),
        });
    }
}

/// Claude's name for an event, or `None` when it has no such event.
pub(super) fn claude_event(event: &str) -> Option<&'static str> {
    Some(match event {
        "sessionStart" => "SessionStart",
        "sessionEnd" => "SessionEnd",
        "userPromptSubmit" => "UserPromptSubmit",
        "preToolUse" => "PreToolUse",
        "postToolUse" => "PostToolUse",
        "stop" => "Stop",
        "subagentStop" => "SubagentStop",
        "preCompact" => "PreCompact",
        "notification" => "Notification",
        _ => return None,
    })
}

/// What Claude's `event` is limited to: a pack's handler takes every tool.
pub(super) fn claude_matcher(event: &str) -> Option<&'static str> {
    matches!(event, "PreToolUse" | "PostToolUse").then_some("*")
}

fn plan_hooks(packs: &[Pack], target: Target, out: &mut Plan) {
    for pack in packs {
        for hook in &pack.hooks {
            let withheld = if let Some(why) = closed(pack, target.scope()) {
                Some(why.to_string())
            } else if !trusted(pack) {
                Some("能力包的来源还没有确认，会运行命令的事件处理不投影".to_string())
            } else if target.remote {
                Some("远端会话不投影这台 Mac 上的事件处理".to_string())
            } else if hook.command.trim().is_empty() {
                Some("命令为空".to_string())
            } else {
                match (target.family, target.managed) {
                    (ProtocolFamily::Claude, false) => claude_event(&hook.event)
                        .is_none()
                        .then(|| format!("Claude 没有 {} 这个事件", hook.event)),
                    (ProtocolFamily::Claude, true) => Some(
                        "走 Agent 配置的 Claude 没有会话插件，事件处理只投给直连的 Claude"
                            .to_string(),
                    ),
                    (ProtocolFamily::Codex, _) => Some(
                        "Codex 按会话下发的事件处理还没在真实会话里验证过，先不投影".to_string(),
                    ),
                    (ProtocolFamily::Omp, _) => Some(NO_OMP_HOOKS.to_string()),
                    (ProtocolFamily::Dsh, _) => Some(NO_DSH_HOOKS.to_string()),
                }
            };
            out.items.push(match withheld {
                Some(why) => item(pack, PackKind::Hook, &hook.event, false, why),
                None => item(
                    pack,
                    PackKind::Hook,
                    &hook.event,
                    true,
                    "写进会话插件的 hooks/hooks.json".to_string(),
                ),
            });
        }
    }
}

/// The `hooks/hooks.json` a direct Claude session's plugin holds: the handlers
/// of every trusted pack open to `scope`, for the events Claude has. `None`
/// when there are none.
pub fn claude_hooks(packs: &[Pack], scope: Scope) -> Option<serde_json::Value> {
    let mut events = serde_json::Map::new();
    let open = |pack: &&Pack| closed(pack, scope).is_none() && trusted(pack);
    for pack in packs.iter().filter(open) {
        for hook in &pack.hooks {
            let Some(event) = claude_event(&hook.event) else {
                continue;
            };
            if hook.command.trim().is_empty() {
                continue;
            }
            let handler = serde_json::json!({"type": "command", "command": hook.command});
            let group = match claude_matcher(event) {
                Some(matcher) => serde_json::json!({"matcher": matcher, "hooks": [handler]}),
                None => serde_json::json!({"hooks": [handler]}),
            };
            events
                .entry(event)
                .or_insert_with(|| serde_json::json!([]))
                .as_array_mut()
                .expect("an array")
                .push(group);
        }
    }
    (!events.is_empty()).then(|| serde_json::json!({ "hooks": events }))
}

/// The driver did not take the servers: each one planned is not given.
pub fn refused(items: &mut [PackItem], family: ProtocolFamily) {
    let harness = harness(family);
    for item in items
        .iter_mut()
        .filter(|i| i.ready && i.kind == PackKind::McpServer)
    {
        item.ready = false;
        item.basis = format!("{harness} 这次启动不接受 Aeroric 下发的 MCP 服务器");
    }
}

#[cfg(test)]
#[path = "packs_tests.rs"]
mod tests;
