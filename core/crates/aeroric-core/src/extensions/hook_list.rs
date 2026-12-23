//! 2026-12-22: the hooks of the Hook tab — the commands that run by themselves
//! in the user's sessions, whoever put them there: capability packs, the user's
//! own Claude Code and Codex settings, Claude Code plugins, a project's files —
//! and whether each of the six kinds of session runs them, and why.
//!
//! The rules, and where they come from:
//! - A pack's: [`packs::plan`], the same as a launch. Claude's own switch,
//!   `disableAllHooks`, stops them too, and in a direct session Codex's.
//! - Claude's: a direct session is started with none of the flags that leave
//!   settings out (`live.rs`, `claude_args`), so Claude reads the user's and the
//!   project's files and its plugins. An Agent preset runs with its own
//!   `CLAUDE_CONFIG_DIR`: no user settings and no plugins, but the project's
//!   files, which Claude finds from the folder it runs in.
//! - Codex's: `codex-rs/hooks/src/engine/discovery.rs`. A hook runs only once the
//!   user trusted it, and that is kept in the user's `config.toml`; a preset's
//!   own folder has no such record.
//!
//! Only reads. Not listed: a managed machine's policy files, and hooks written
//! in the front matter of a skill or an agent.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use aeroric_protocol::packs::{
    HookGroup, HookList, HookRun, HookSource, ListedHook, Pack, PackHook, PackItem, PackKind,
};
use aeroric_protocol::ProtocolFamily;
use serde_json::Value;

use super::pack_store::targets;
use super::packs::Target;
use super::secret_text::{self, cut};
use super::user_config::{self, UserHomes};
use super::{catalog, json_size, pack_hooks, packs, plugin_list, REPLY_LIMIT};

/// More than this in one file is not shown.
const GROUP_LIMIT: usize = 200;
const COMMAND_CHARS: usize = 600;
/// An event, a matcher, a reason.
const TEXT_CHARS: usize = 300;

/// Every hook, by source: packs, the user's own, plugins, the project's.
/// `project`: the id and the folder of the one asked about. `registered`: the
/// ids of the projects in Aeroric.
pub fn list(
    data_dir: &Path,
    homes: &UserHomes,
    project: Option<(&str, &Path)>,
    registered: &[String],
) -> HookList {
    let (id, folder) = project.unzip();
    let claude = Claude::read(homes, folder);
    let codex = Codex::read(homes, folder);
    let mut groups = pack_groups(data_dir, id, registered, &claude, &codex);
    groups.extend(claude.user_group());
    groups.extend(codex.user_groups());
    groups.extend(claude.plugin_groups());
    groups.extend(codex.plugin_notice());
    groups.extend(claude.project_groups());
    groups.extend(codex.project_groups());
    fit(&mut groups, REPLY_LIMIT);
    HookList { groups }
}

/// Keep the hooks that fit in `limit` bytes. A project can bring files of any
/// size; its groups come last, so the user's own are not the ones left out.
fn fit(groups: &mut [HookGroup], limit: usize) {
    let mut left = limit;
    for group in groups {
        group.title = cut(&group.title, TEXT_CHARS);
        group.problem = group.problem.take().map(|why| cut(&why, TEXT_CHARS));
        let total = group.hooks.len();
        let fitting = group.hooks.iter().take_while(|hook| {
            let rest = left.checked_sub(json_size(hook));
            left = rest.unwrap_or(left);
            rest.is_some()
        });
        let shown = fitting.count();
        if shown < total {
            group.hooks.truncate(shown);
            let why = format!("一次显示不下，有 {} 个没有列出", total - shown);
            group.problem = join_notes(Some(why), group.problem.take());
        }
    }
}

/// How many handlers a plugin's hooks file holds.
pub(super) fn count(file: &Value) -> usize {
    of_plugin(file).0.len()
}

/// Runs, or does not; and why.
type Verdict = Result<String, String>;

fn runs(verdict: impl Fn(ProtocolFamily, bool) -> Verdict) -> Vec<HookRun> {
    targets(None)
        .into_iter()
        .map(|(place, target)| {
            let verdict = verdict(target.family, target.managed);
            HookRun {
                place: place.to_string(),
                runs: verdict.is_ok(),
                why: verdict.unwrap_or_else(|why| why),
            }
        })
        .collect()
}

// ── Reading ─────────────────────────────────────────────────────────────

/// One handler as its file has it.
struct Handler {
    event: String,
    matcher: Option<String>,
    /// Its place among the event's groups, and in its group.
    at: (usize, usize),
    kind: String,
    /// What runs, for the page: keys masked, cut.
    command: String,
    note: Option<String>,
}

/// `{event: [{matcher?, hooks: [handler]}]}`, as Claude and Codex both write
/// it; and what in it could not be read.
fn handlers(events: &Value) -> (Vec<Handler>, Option<String>) {
    let mut out = Vec::new();
    let mut odd = Vec::new();
    for (event, groups) in events.as_object().into_iter().flatten() {
        let Some(groups) = groups.as_array() else {
            odd.push(event.as_str());
            continue;
        };
        for (group_at, group) in groups.iter().enumerate() {
            let Some(hooks) = group.get("hooks").and_then(Value::as_array) else {
                odd.push(event);
                continue;
            };
            for (hook_at, hook) in hooks.iter().enumerate() {
                let (kind, command, note) = described(hook);
                out.push(Handler {
                    event: cut(event, TEXT_CHARS),
                    matcher: text(group, "matcher").map(|m| cut(m, TEXT_CHARS)),
                    at: (group_at, hook_at),
                    kind,
                    command,
                    note,
                });
            }
        }
    }
    odd.dedup();
    let problem = if !events.is_object() {
        Some("hooks 的写法看不懂".to_string())
    } else if !odd.is_empty() {
        Some(format!("有几项的写法看不懂，没有列出：{}", odd.join("、")))
    } else if out.len() > GROUP_LIMIT {
        Some(format!("超过 {GROUP_LIMIT} 个，后面的没有列出"))
    } else {
        None
    };
    out.truncate(GROUP_LIMIT);
    (out, problem)
}

/// A plugin's hooks file: `{"hooks": {…}}`, the events by themselves when
/// written in the manifest, or `modules` — code that takes events itself.
fn of_plugin(file: &Value) -> (Vec<Handler>, Option<String>) {
    let modules = file.get("modules").and_then(Value::as_array);
    let (mut out, problem) = match (file.get("hooks"), modules) {
        (Some(events), _) => handlers(events),
        (None, Some(_)) => (Vec::new(), None),
        (None, None) => handlers(file),
    };
    for (at, module) in modules.into_iter().flatten().enumerate() {
        if let Some(module) = module.as_str() {
            out.push(Handler {
                event: "modules".into(),
                matcher: None,
                at: (at, 0),
                kind: "module".into(),
                command: cut(&shown(module), COMMAND_CHARS),
                note: Some("插件自己的代码，处理哪些事件写在代码里".into()),
            });
        }
    }
    (out, problem)
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
}

/// The kind of a handler, what it runs, and what else there is to say of it.
fn described(hook: &Value) -> (String, String, Option<String>) {
    let kind = text(hook, "type").unwrap_or("command");
    let field = |key: &str| text(hook, key).unwrap_or_default();
    let (command, about) = match kind {
        "command" => {
            let args: Vec<String> = hook
                .get("args")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|arg| arg.as_str().map(str::to_string))
                .collect();
            let mut command = shown(field("command"));
            for arg in secret_text::mask_args(&args) {
                command.push(' ');
                command.push_str(&arg);
            }
            (command, None)
        }
        "http" => (
            shown(&format!("POST {}", field("url"))),
            Some("发到网址，不是命令"),
        ),
        "mcp_tool" => (
            format!("{} · {}", field("server"), field("tool")),
            Some("调用 MCP 工具，不是命令"),
        ),
        "prompt" | "agent" => (shown(field("prompt")), Some("交给模型判断，不是命令")),
        other => (other.to_string(), Some("不认识的类型")),
    };
    let only = text(hook, "if").map(|rule| format!("只在 {} 时", cut(rule, TEXT_CHARS)));
    let notes: Vec<String> = about.map(str::to_string).into_iter().chain(only).collect();
    (
        kind.to_string(),
        cut(&command, COMMAND_CHARS),
        (!notes.is_empty()).then(|| notes.join("；")),
    )
}

fn shown(command: &str) -> String {
    secret_text::mask_command(command.trim())
}

/// A settings file, read once.
struct File {
    path: PathBuf,
    value: Value,
    problem: Option<String>,
}

impl File {
    fn read(path: PathBuf, how: fn(&Path) -> Result<Option<Value>, String>) -> Self {
        let (value, problem) = match how(&path) {
            Ok(value) => (value.unwrap_or(Value::Null), None),
            Err(why) => (Value::Null, Some(why)),
        };
        Self {
            path,
            value,
            problem,
        }
    }

    /// The group of this file's hooks; none when it has none to show.
    fn group(
        &self,
        source: HookSource,
        harness: &str,
        title: &str,
        events: Option<&Value>,
        listed: impl Fn(Handler) -> ListedHook,
    ) -> Option<HookGroup> {
        let (found, odd) = events.map(handlers).unwrap_or_default();
        let problem = self.problem.clone().or(odd);
        (!found.is_empty() || problem.is_some()).then(|| HookGroup {
            source,
            harness: harness.into(),
            title: title.into(),
            pack: None,
            path: Some(self.path.display().to_string()),
            problem,
            hooks: found.into_iter().map(listed).collect(),
        })
    }
}

fn join_notes(first: Option<String>, second: Option<String>) -> Option<String> {
    match (first, second) {
        (Some(first), Some(second)) => Some(format!("{first}；{second}")),
        (first, second) => first.or(second),
    }
}

// ── Packs ───────────────────────────────────────────────────────────────

/// Which projects a pack is limited to, in a few words.
fn limit(pack: &Pack, registered: &[String]) -> Option<String> {
    if pack.projects.as_ref()?.is_empty() {
        return Some("没有选中任何项目".into());
    }
    Some(match packs::own_projects(pack, registered).count() {
        0 => packs::ALL_REMOVED.into(),
        left => format!("只在 {left} 个项目里用"),
    })
}

/// The packs' hooks as a session of `project` gets them; without one, as a
/// session of the pack's own. A pack is a group of each harness that has the
/// event of one of its hooks, with those; one that neither has is Claude's.
fn pack_groups(
    data_dir: &Path,
    project: Option<&str>,
    registered: &[String],
    claude: &Claude,
    codex: &Codex,
) -> Vec<HookGroup> {
    use ProtocolFamily as Family;
    let (found, _) = packs::load(data_dir);
    let mut groups = Vec::new();
    for pack in found.iter().filter(|pack| !pack.hooks.is_empty()) {
        let project = project.or_else(|| packs::own_project(pack, registered));
        let plans: Vec<_> = targets(project)
            .into_iter()
            .map(|(place, target)| {
                let plan = packs::plan(data_dir, &found, target, &BTreeSet::new());
                let ours = |i: &PackItem| i.kind == PackKind::Hook && i.pack == pack.id;
                // The plan lists a pack's hooks in its own order.
                let items: Vec<_> = plan.items.into_iter().filter(ours).collect();
                (place, target, items)
            })
            .collect();
        let waits = if !pack.enabled {
            Some(packs::OFF.to_string())
        } else if !packs::trusted(pack) {
            Some("来源还没有确认".to_string())
        } else {
            None
        };
        for (family, harness, other) in [
            (
                Family::Claude,
                "claude",
                "这一行是给 Claude 的，给 Codex 的另有一行",
            ),
            (
                Family::Codex,
                "codex",
                "这一行是给 Codex 的，给 Claude 的另有一行",
            ),
        ] {
            // What the user's settings stop here, in a session that is direct
            // and in one with an Agent configuration.
            let off = |managed| match (family, managed) {
                (Family::Claude, _) => claude.off(managed),
                (_, false) if codex.feature_off() => Some(FEATURE_OFF.to_string()),
                _ => None,
            };
            let listed = |(at, hook): (usize, &PackHook)| {
                let event = pack_hooks::event_in(family, &hook.event);
                if event.is_none() && family != Family::Claude {
                    return None;
                }
                let run = |(place, target, items): &(&str, Target, Vec<PackItem>)| {
                    let item = items.get(at)?;
                    let listed_there = target.family != family
                        && pack_hooks::event_in(target.family, &hook.event).is_some();
                    let verdict = if listed_there {
                        Err(other.to_string())
                    } else if !item.ready {
                        Err(item.basis.clone())
                    } else {
                        off(target.managed).map_or(Ok(item.basis.clone()), Err)
                    };
                    Some(HookRun {
                        place: place.to_string(),
                        runs: verdict.is_ok(),
                        why: cut(&verdict.unwrap_or_else(|why| why), TEXT_CHARS),
                    })
                };
                let note = waits.clone().or_else(|| off(false));
                Some(ListedHook {
                    event: cut(event.unwrap_or(&hook.event), TEXT_CHARS),
                    matcher: pack_hooks::matcher(hook).map(|m| cut(&m, TEXT_CHARS)),
                    command: cut(&shown(&hook.command), COMMAND_CHARS),
                    enabled: pack.enabled && (off(false).is_none() || off(true).is_none()),
                    note: join_notes(note, limit(pack, registered)),
                    runs: plans.iter().filter_map(run).collect(),
                })
            };
            let hooks: Vec<_> = pack.hooks.iter().enumerate().filter_map(listed).collect();
            if hooks.is_empty() {
                continue;
            }
            let file = packs::dir(data_dir).join(&pack.id).join(packs::MANIFEST);
            groups.push(HookGroup {
                source: HookSource::Pack,
                harness: harness.into(),
                title: pack.name.clone(),
                pack: Some(pack.id.clone()),
                path: Some(file.display().to_string()),
                problem: None,
                hooks,
            });
        }
    }
    groups
}

// ── Claude Code ─────────────────────────────────────────────────────────

struct Claude<'a> {
    homes: &'a UserHomes,
    project: Option<&'a Path>,
    user: File,
    /// The project's `settings.json`, then its `settings.local.json`.
    shared: Option<File>,
    local: Option<File>,
}

impl<'a> Claude<'a> {
    fn read(homes: &'a UserHomes, project: Option<&'a Path>) -> Self {
        let of_project = |name: &str| {
            project.map(|p| File::read(p.join(".claude").join(name), user_config::json))
        };
        Self {
            homes,
            project,
            user: File::read(homes.claude.join("settings.json"), user_config::json),
            shared: of_project("settings.json"),
            local: of_project("settings.local.json"),
        }
    }

    /// Why Claude runs no hook at all: `disableAllHooks`, by the most
    /// particular file that says. An Agent preset does not read the user's.
    fn off(&self, preset: bool) -> Option<String> {
        let user = (!preset).then_some(&self.user);
        let (file, off) = [self.local.as_ref(), self.shared.as_ref(), user]
            .into_iter()
            .flatten()
            .find_map(|file| Some((file, file.value.get("disableAllHooks")?.as_bool()?)))?;
        off.then(|| {
            format!(
                "disableAllHooks 开着（{}），Claude 一个 Hook 都不跑",
                file.path.display()
            )
        })
    }

    fn runs(&self, direct: &Verdict, preset: &Verdict) -> Vec<HookRun> {
        runs(|family, managed| match (family, managed) {
            (ProtocolFamily::Claude, false) => direct.clone(),
            (ProtocolFamily::Claude, true) => preset.clone(),
            (ProtocolFamily::Codex, _) => Err("Codex 不读 Claude 的设置和插件".into()),
            (ProtocolFamily::Omp, _) => Err(packs::NO_OMP_HOOKS.into()),
            (ProtocolFamily::Dsh, _) => Err(packs::NO_DSH_HOOKS.into()),
        })
    }

    fn user_group(&self) -> Option<HookGroup> {
        let off = self.off(false);
        self.user.group(
            HookSource::User,
            "claude",
            "你的 Claude 设置",
            self.user.value.get("hooks"),
            |hook| {
                let direct = match &off {
                    Some(why) => Err(why.clone()),
                    None => Ok("直连的 Claude 自己读这个文件".into()),
                };
                let preset = Err("Agent 预设用 Aeroric 管的目录，不读你自己的 Claude 设置".into());
                ListedHook {
                    enabled: off.is_none(),
                    runs: self.runs(&direct, &preset),
                    note: join_notes(off.clone(), hook.note),
                    event: hook.event,
                    matcher: hook.matcher,
                    command: hook.command,
                }
            },
        )
    }

    fn plugin_groups(&self) -> Vec<HookGroup> {
        let group = |title: &str, path: Option<String>, problem, hooks| HookGroup {
            source: HookSource::Plugin,
            harness: "claude".into(),
            title: title.into(),
            pack: None,
            path,
            problem,
            hooks,
        };
        let mut installs = match catalog::installed_plugins(&self.homes.claude) {
            Ok(installs) => installs,
            Err(why) => return vec![group("Claude Code 插件", None, Some(why), Vec::new())],
        };
        installs.sort_by(|a, b| a.id.cmp(&b.id));
        let mut out = Vec::new();
        for install in &installs {
            let Some(root) = &install.root else { continue };
            let (manifest, unread) = match plugin_list::manifest(root) {
                Ok(manifest) => (manifest, None),
                Err(why) => (Value::Null, Some(why)),
            };
            let written = plugin_list::hooks(root, &manifest);
            let mut problem = unread.or(written.problem);
            let on = plugin_list::switched_on(self.homes, install, self.project);
            let off = match on {
                Some(true) => self.off(false),
                Some(false) => Some("插件没有启用".to_string()),
                None => Some("设置里没有这个插件的启用记录，按没启用算".to_string()),
            };
            let only = install
                .project
                .as_ref()
                .map(|project| format!("插件只装在项目 {} 里", project.display()));
            // Installed for one project, it is loaded in that one alone.
            let direct = match (&off, &install.project, self.project) {
                (Some(why), _, _) => Err(why.clone()),
                (None, Some(theirs), Some(asked))
                    if plugin_list::real(theirs) != plugin_list::real(asked) =>
                {
                    Err(format!("只在项目 {} 里加载", theirs.display()))
                }
                (None, Some(theirs), None) => Ok(format!(
                    "在项目 {} 里直连的 Claude 会加载它",
                    theirs.display()
                )),
                (None, _, _) => Ok("直连的 Claude 自己加载这个插件".into()),
            };
            let preset = Err("Agent 预设用 Aeroric 管的目录，里面没有你装的插件".into());
            let runs = self.runs(&direct, &preset);
            let mut hooks = Vec::new();
            for (_, file) in &written.written {
                let (found, odd) = of_plugin(file);
                problem = problem.or(odd);
                hooks.extend(found.into_iter().map(|hook| ListedHook {
                    enabled: off.is_none(),
                    runs: runs.clone(),
                    note: join_notes(off.clone(), join_notes(only.clone(), hook.note)),
                    event: hook.event,
                    matcher: hook.matcher,
                    command: hook.command,
                }));
            }
            if !hooks.is_empty() || problem.is_some() {
                let path = written.written.first().map(|(file, _)| file.as_path());
                let path = path.unwrap_or(root).display().to_string();
                out.push(group(install.name(), Some(path), problem, hooks));
            }
        }
        out
    }

    fn project_groups(&self) -> Vec<HookGroup> {
        let verdict = |off: Option<String>| match off {
            Some(why) => Err(why),
            None => Ok("在这个项目里启动的 Claude 都会读它".to_string()),
        };
        let direct = verdict(self.off(false));
        let preset = verdict(self.off(true));
        let files = [
            (&self.shared, "项目的 Claude 设置"),
            (&self.local, "项目的 Claude 设置（只在这台 Mac 上）"),
        ];
        files
            .into_iter()
            .filter_map(|(file, title)| {
                let file = file.as_ref()?;
                let events = file.value.get("hooks");
                file.group(HookSource::Project, "claude", title, events, |hook| {
                    ListedHook {
                        enabled: direct.is_ok() || preset.is_ok(),
                        runs: self.runs(&direct, &preset),
                        note: join_notes(direct.clone().err(), hook.note),
                        event: hook.event,
                        matcher: hook.matcher,
                        command: hook.command,
                    }
                })
            })
            .collect()
    }
}

// ── Codex ───────────────────────────────────────────────────────────────

const FEATURE_OFF: &str = "Codex 的 hooks 功能关着";

const CODEX_EVENTS: [&str; 14] = [
    "PreModelRequest",
    "PostModelRequest",
    "PreToolUse",
    "PermissionRequest",
    "PostToolUse",
    "PreCompact",
    "PostCompact",
    "SessionStart",
    "SessionEnd",
    "UserPromptSubmit",
    "SubagentStart",
    "SubagentStop",
    "Stop",
    "Interrupt",
];

struct Codex<'a> {
    homes: &'a UserHomes,
    project: Option<&'a Path>,
    /// The user's `config.toml`: hooks, and what the user trusted.
    config: File,
}

impl<'a> Codex<'a> {
    fn read(homes: &'a UserHomes, project: Option<&'a Path>) -> Self {
        Self {
            homes,
            project,
            config: File::read(homes.codex.join("config.toml"), user_config::toml),
        }
    }

    fn runs(&self, direct: &Verdict, source: HookSource) -> Vec<HookRun> {
        let preset = match source {
            HookSource::Project => "Agent 预设的目录里没有对它的信任记录，Codex 不会运行",
            _ => "Agent 预设用 Aeroric 管的目录，不读你自己的 Codex 设置",
        };
        runs(|family, managed| match (family, managed) {
            (ProtocolFamily::Codex, false) => direct.clone(),
            (ProtocolFamily::Codex, true) => Err(preset.into()),
            (ProtocolFamily::Claude, _) => Err("Claude 不读 Codex 的设置".into()),
            (ProtocolFamily::Omp, _) => Err(packs::NO_OMP_HOOKS.into()),
            (ProtocolFamily::Dsh, _) => Err(packs::NO_DSH_HOOKS.into()),
        })
    }

    /// The hooks of `folder`'s `hooks.json` and `config.toml`.
    fn groups(&self, folder: &Path, source: HookSource, title: &str) -> Vec<HookGroup> {
        let json = File::read(folder.join("hooks.json"), user_config::json);
        let own;
        let toml = if source == HookSource::User {
            &self.config
        } else {
            own = File::read(folder.join("config.toml"), user_config::toml);
            &own
        };
        // Codex refuses the whole file over a key it does not know.
        let extra = json
            .value
            .as_object()
            .into_iter()
            .flatten()
            .any(|(key, _)| key != "hooks" && key != "description");
        let mut table = toml.value.get("hooks").cloned();
        if let Some(Value::Object(events)) = &mut table {
            events.remove("state");
        }
        [
            (&json, json.value.get("hooks"), extra),
            (toml, table.as_ref(), false),
        ]
        .into_iter()
        .filter_map(|(file, events, extra)| {
            let refused = extra || events.is_some_and(has_unknown_kind);
            let mut group = file.group(source, "codex", title, events, |hook| {
                self.listed(file, hook, refused, source)
            })?;
            if refused {
                group.problem = Some("里面有 Codex 不认识的写法，整个文件都不会生效".into());
            }
            Some(group)
        })
        .collect()
    }

    fn listed(&self, file: &File, hook: Handler, refused: bool, source: HookSource) -> ListedHook {
        let state = self.state(&file.path, &hook);
        let turned_off = if self.feature_off() {
            Some(FEATURE_OFF)
        } else if state.and_then(|s| s.get("enabled")?.as_bool()) == Some(false) {
            Some("在 Codex 里关掉了")
        } else {
            None
        };
        let trusted = state.is_some_and(|s| text(s, "trusted_hash").is_some());
        let direct = if refused {
            Err("Codex 读不懂这个文件，里面的都不会运行".to_string())
        } else if let Some(why) = turned_off {
            Err(why.to_string())
        } else if source == HookSource::Project && self.project_refused() {
            Err("这个项目在 Codex 里标了不信任".into())
        } else if !CODEX_EVENTS.contains(&hook.event.as_str()) {
            Err(format!("Codex 没有 {} 这个事件", hook.event))
        } else if matches!(hook.kind.as_str(), "prompt" | "agent") {
            Err("Codex 还不支持这一种".into())
        } else if hook.command.is_empty() {
            Err("命令为空".into())
        } else if !trusted {
            Err("Codex 还没有信任它；在 Codex 里用 /hooks 确认之后才会运行".into())
        } else {
            Ok("在 Codex 里信任过；之后改过的话，要重新确认才会运行".into())
        };
        let said = match turned_off {
            Some(why) => Some(why.to_string()),
            None if !trusted => Some("Codex 还没有信任它".to_string()),
            None => None,
        };
        ListedHook {
            enabled: turned_off.is_none(),
            runs: self.runs(&direct, source),
            note: join_notes(said, hook.note),
            event: hook.event,
            matcher: hook.matcher,
            command: hook.command,
        }
    }

    /// What the user decided about a hook: `hooks.state."<file>:<event>:<group>:<hook>"`.
    fn state(&self, file: &Path, hook: &Handler) -> Option<&Value> {
        let states = self.config.value.pointer("/hooks/state")?;
        let event = pack_hooks::snake_case(&hook.event);
        let (group, at) = hook.at;
        [Some(file.to_path_buf()), file.canonicalize().ok()]
            .into_iter()
            .flatten()
            .find_map(|file| states.get(format!("{}:{event}:{group}:{at}", file.display())))
    }

    fn feature_off(&self) -> bool {
        ["hooks", "codex_hooks"].iter().any(|name| {
            let feature = self.config.value.get("features").and_then(|f| f.get(*name));
            feature.and_then(Value::as_bool) == Some(false)
        })
    }

    fn project_refused(&self) -> bool {
        let Some(project) = self.project else {
            return false;
        };
        [Some(project.to_path_buf()), project.canonicalize().ok()]
            .into_iter()
            .flatten()
            .find_map(|path| {
                let projects = self.config.value.get("projects")?;
                text(projects.get(path.to_str()?)?, "trust_level")
            })
            == Some("untrusted")
    }

    fn user_groups(&self) -> Vec<HookGroup> {
        let title = "你的 Codex 设置";
        let mut groups = self.groups(&self.homes.codex, HookSource::User, title);
        // The older way: a program run after every turn. It needs no trust.
        let notify: Vec<String> = self
            .config
            .value
            .get("notify")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|word| word.as_str().map(str::to_string))
            .collect();
        if !notify.is_empty() {
            let direct = Ok("每一轮结束时由 Codex 运行".to_string());
            let hook = ListedHook {
                event: "notify".into(),
                matcher: None,
                command: cut(&secret_text::mask_args(&notify).join(" "), COMMAND_CHARS),
                enabled: true,
                note: None,
                runs: self.runs(&direct, HookSource::User),
            };
            let path = self.config.path.display().to_string();
            match groups
                .iter_mut()
                .find(|g| g.path.as_deref() == Some(path.as_str()))
            {
                Some(group) => group.hooks.push(hook),
                None => groups.push(HookGroup {
                    source: HookSource::User,
                    harness: "codex".into(),
                    title: title.into(),
                    pack: None,
                    path: Some(path),
                    problem: None,
                    hooks: vec![hook],
                }),
            }
        }
        groups
    }

    fn project_groups(&self) -> Vec<HookGroup> {
        self.project
            .map(|project| {
                self.groups(
                    &project.join(".codex"),
                    HookSource::Project,
                    "项目的 Codex 设置",
                )
            })
            .unwrap_or_default()
    }

    /// Codex's own plugins are not read here; one that brings hooks is named,
    /// so the list does not look complete when it is not.
    fn plugin_notice(&self) -> Option<HookGroup> {
        let plugins = self.config.value.get("plugins")?.as_object()?;
        let cache = self.homes.codex.join("plugins/cache");
        let with_hooks: Vec<&str> = plugins
            .iter()
            .filter(|(_, set)| set.get("enabled").and_then(Value::as_bool) != Some(false))
            .filter_map(|(id, _)| id.split_once('@'))
            .filter(|(name, market)| {
                std::fs::read_dir(cache.join(market).join(name))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|version| version.path().join("hooks/hooks.json").is_file())
            })
            .map(|(name, _)| name)
            .collect();
        (!with_hooks.is_empty()).then(|| HookGroup {
            source: HookSource::Plugin,
            harness: "codex".into(),
            title: "Codex 插件".into(),
            pack: None,
            path: Some(cache.display().to_string()),
            problem: Some(format!(
                "{} 带了 Hook，这里列不出 Codex 插件的；在 Codex 里用 /hooks 看",
                with_hooks.join("、")
            )),
            hooks: Vec::new(),
        })
    }
}

/// A handler of a type Codex cannot parse, which makes it refuse the file.
fn has_unknown_kind(events: &Value) -> bool {
    handlers(events).0.iter().any(|hook| {
        !matches!(
            hook.kind.as_str(),
            "command" | "mcp_tool" | "prompt" | "agent"
        )
    })
}

#[cfg(test)]
#[path = "hook_list_tests.rs"]
mod tests;
