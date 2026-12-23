//! 2026-12-23: the event handlers (hooks) of the capability packs, the user's
//! own among them: whether a launch runs each one, and what Claude and Codex
//! are given, in their own forms. Claude reads a plugin's `hooks/hooks.json`;
//! Codex takes them in the thread's `config`. Both are per process or thread,
//! so a pack for some projects reaches a preset's sessions too.
//!
//! Codex skips a hook nobody trusted, without a word, so ours go with the hash
//! Codex works out for them. `bypass_hook_trust` is never sent: it would also
//! run what the user or a project never approved.
//!
//! Tried on Claude Code 2.1.328 and Codex 0.179.0 against a fake model; the
//! facts are in the note `2026-12-23-own-hooks`.

use aeroric_protocol::packs::{Pack, PackHook, PackKind};
use aeroric_protocol::ProtocolFamily;
use serde::Serialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::packs::{self, Plan, Target};
use super::{json_size, secret_text};

/// What a hook's matcher is compared with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Matches {
    Tool,
    /// How the session started, which agent, why it is compacted.
    Cause,
    Nothing,
}

/// The events a pack's hook can name: as the pack writes it, as Claude and
/// Codex both do, whether Codex has it, and what its matcher is about.
const EVENTS: [(&str, &str, bool, Matches); 10] = [
    ("sessionStart", "SessionStart", true, Matches::Cause),
    (
        "userPromptSubmit",
        "UserPromptSubmit",
        true,
        Matches::Nothing,
    ),
    ("preToolUse", "PreToolUse", true, Matches::Tool),
    (
        "permissionRequest",
        "PermissionRequest",
        true,
        Matches::Tool,
    ),
    ("postToolUse", "PostToolUse", true, Matches::Tool),
    ("subagentStop", "SubagentStop", true, Matches::Cause),
    ("preCompact", "PreCompact", true, Matches::Cause),
    ("stop", "Stop", true, Matches::Nothing),
    ("notification", "Notification", false, Matches::Cause),
    ("sessionEnd", "SessionEnd", true, Matches::Cause),
];

fn named(event: &str) -> Option<&'static (&'static str, &'static str, bool, Matches)> {
    EVENTS.iter().find(|(name, ..)| *name == event)
}

/// The harness's name for a pack's event, or `None` when it has no such event.
pub(super) fn event_in(family: ProtocolFamily, event: &str) -> Option<&'static str> {
    let (_, name, codex, _) = named(event)?;
    match family {
        ProtocolFamily::Claude => Some(name),
        ProtocolFamily::Codex => codex.then_some(name),
        ProtocolFamily::Omp | ProtocolFamily::Dsh => None,
    }
}

/// Whether `family` can be given the hook at all: it has the event, and knows
/// every setting. Only Claude Code knows those in [`PackHook::claude`]; without
/// them the hook would run when its author did not want it.
pub(super) fn takes(family: ProtocolFamily, hook: &PackHook) -> bool {
    let knows = family == ProtocolFamily::Claude || hook.claude.is_empty();
    knows && event_in(family, &hook.event).is_some()
}

/// How much a hook's settings may hold, as JSON.
const MOST_SETTINGS: usize = 4 * 1024;

/// Whether the app can read every number in `value`. Apple's parser gives up on
/// one that is too large for it, and the app then drops its connection to the
/// host. With an exponent that is hard to tell: it refuses some a double holds.
pub(super) fn numbers_fit(value: &Value) -> bool {
    match value {
        Value::Number(number) => {
            let written = number.to_string();
            written.len() <= 32 && !written.contains(['e', 'E'])
        }
        Value::Array(all) => all.iter().all(numbers_fit),
        Value::Object(fields) => fields.values().all(numbers_fit),
        _ => true,
    }
}

/// Whether the names in `fields`, and in what they hold, are plain: the page takes
/// two that look the same for one, and shows one of them.
fn names_fit(fields: &Map<String, Value>) -> bool {
    fn within(value: &Value) -> bool {
        match value {
            Value::Array(all) => all.iter().all(within),
            Value::Object(fields) => names_fit(fields),
            _ => true,
        }
    }
    let in_name = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let fits = |name: &str| (1..=40).contains(&name.len()) && name.chars().all(in_name);
    fields
        .iter()
        .all(|(name, value)| fits(name) && within(value))
}

/// Why Claude is not given a hook with these settings. What runs, how and for
/// how long is said by the pack's own fields. Of a file with a bad value Claude
/// Code can refuse the whole, and every pack's hooks are in one.
pub(super) fn settings_problem(claude: &Map<String, Value>) -> Option<String> {
    if !names_fit(claude) {
        return Some("有一个设置的名字看不懂".into());
    }
    for (name, value) in claude {
        if !numbers_fit(value) {
            return Some(format!("设置 {name} 里有一个数带了指数，或者太长"));
        }
        let fits = match name.as_str() {
            // One with either of the last two is a guard it cannot load to Claude
            // Code, whatever the event.
            "type" | "command" | "args" | "timeout" | "shell" | "PreToolUse"
            | "PermissionRequest" => return Some(format!("写了还不支持的设置 {name}")),
            "if" | "statusMessage" => value.is_string(),
            "async" | "asyncRewake" | "once" | "holdsTools" => value.is_boolean(),
            "rewakeMessage" | "rewakeSummary" => value.as_str().is_some_and(|t| !t.is_empty()),
            "onFailure" => value == "continue" || value == "block",
            _ => true,
        };
        if !fits {
            return Some(format!("设置 {name} 的值，Claude 不认"));
        }
    }
    let long = json_size(claude) > MOST_SETTINGS;
    long.then(|| "它的设置加起来超过 4 KB".into())
}

pub(super) fn about_a_tool(event: &str) -> bool {
    named(event).is_some_and(|(.., matches)| *matches == Matches::Tool)
}

/// What the hook is limited to, as it is written for the harness: every tool
/// when nothing is said, and nothing for an event that takes no matcher.
pub(super) fn matcher(hook: &PackHook) -> Option<String> {
    let written = hook.matcher.as_deref().map(as_list);
    let written = written.filter(|matcher| !matcher.is_empty());
    match named(&hook.event)?.3 {
        Matches::Tool => Some(written.unwrap_or_else(|| "*".into())),
        Matches::Cause => written,
        Matches::Nothing => None,
    }
}

/// Claude Code takes a matcher of letters, digits, `_`, `-`, spaces, `,` and `|`
/// for a list of names. To Codex a space or a comma makes it a pattern, which
/// `Bash | Edit` as such never fits. With `|` alone between the names it is the
/// same list to both; any other matcher is a pattern to both and stays.
fn as_list(matcher: &str) -> String {
    let matcher = matcher.trim();
    let listed = |c: char| c.is_ascii_alphanumeric() || "_-, |".contains(c);
    let names = matcher.split([',', '|']).map(str::trim);
    let names: Vec<&str> = names.filter(|name| !name.is_empty()).collect();
    if names.is_empty() || !matcher.chars().all(listed) {
        return matcher.to_string();
    }
    names.join("|")
}

/// The moment an event is, for the user. Takes a pack's name for it, a
/// harness's, and one neither the page nor a pack has.
pub fn moment(event: &str) -> &str {
    let is = |name: &str| name.eq_ignore_ascii_case(event);
    let known = [
        ("sessionStart", "会话开始"),
        ("userPromptSubmit", "发出消息时"),
        ("preToolUse", "工具运行前"),
        ("permissionRequest", "请求批准时"),
        ("postToolUse", "工具运行后"),
        ("postToolUseFailure", "工具失败后"),
        ("subagentStart", "子代理开始"),
        ("subagentStop", "子代理结束"),
        ("preCompact", "压缩上下文前"),
        ("postCompact", "压缩上下文后"),
        ("stop", "回合结束"),
        ("notification", "发通知时"),
        ("sessionEnd", "会话结束"),
    ];
    let found = known.iter().find(|(name, _)| is(name));
    found.map_or(event, |(_, moment)| moment)
}

// ── What a launch runs ──────────────────────────────────────────────────

/// Why `target` does not run this hook of `pack`.
fn withheld(pack: &Pack, hook: &PackHook, target: Target) -> Option<String> {
    if let Some(why) = packs::closed(pack, packs::Scope::Session(target.project)) {
        return Some(why.into());
    }
    if !packs::trusted(pack) {
        return Some("来源还没有确认，先不运行它的命令".into());
    }
    if target.remote {
        return Some("远端会话不运行这台 Mac 上的 Hook".into());
    }
    if hook.command.trim().is_empty() {
        return Some("命令为空".into());
    }
    match target.family {
        ProtocolFamily::Omp => Some(packs::NO_OMP_HOOKS.into()),
        ProtocolFamily::Dsh => Some(packs::NO_DSH_HOOKS.into()),
        family if event_in(family, &hook.event).is_none() => Some(format!(
            "{} 没有 {} 这个事件",
            packs::harness(family),
            hook.event
        )),
        ProtocolFamily::Claude => settings_problem(&hook.claude),
        ProtocolFamily::Codex if !takes(target.family, hook) => {
            let names: Vec<&str> = hook.claude.keys().map(String::as_str).collect();
            let names = secret_text::cut(&names.join("、"), 100);
            Some(format!("写了只有 Claude 认识的设置 {names}"))
        }
        ProtocolFamily::Codex => None,
    }
}

pub(super) fn plan(all: &[Pack], target: Target, out: &mut Plan) {
    for pack in all {
        for hook in &pack.hooks {
            let (ready, basis) = match withheld(pack, hook, target) {
                Some(why) => (false, why),
                None => {
                    out.hooks.push(GivenHook {
                        pack: pack.name.clone(),
                        hook: hook.clone(),
                    });
                    let place = match target.family {
                        ProtocolFamily::Codex => "写进本次会话的 config.hooks，带信任记录",
                        _ => "写进会话插件的 hooks/hooks.json",
                    };
                    (true, place.into())
                }
            };
            out.items
                .push(packs::item(pack, PackKind::Hook, &hook.event, ready, basis));
        }
    }
}

/// A hook one launch is given, and the name of the pack it is from: for one the
/// user added, what they wrote it is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GivenHook {
    pub pack: String,
    pub hook: PackHook,
}

/// Add a group with the one `handler` to the groups of `event`; its place among
/// them.
fn add(
    events: &mut Map<String, Value>,
    event: &str,
    matcher: Option<&str>,
    handler: Value,
) -> usize {
    let mut group = json!({ "hooks": [handler] });
    if let Some(matcher) = matcher {
        group["matcher"] = json!(matcher);
    }
    let groups = events.entry(event).or_insert_with(|| json!([]));
    let groups = groups.as_array_mut().expect("an array");
    groups.push(group);
    groups.len() - 1
}

// ── Claude ──────────────────────────────────────────────────────────────

/// The `hooks/hooks.json` of the plugin a Claude session of `project` is
/// started with, direct or not: what [`plan`] gives it. `None` when that is
/// nothing.
pub fn claude(all: &[Pack], project: Option<&str>) -> Option<Value> {
    let target = Target {
        family: ProtocolFamily::Claude,
        remote: false,
        managed: false,
        project,
    };
    let mut events = Map::new();
    for pack in all {
        for hook in &pack.hooks {
            if withheld(pack, hook, target).is_some() {
                continue;
            }
            let Some(event) = event_in(target.family, &hook.event) else {
                continue;
            };
            // The pack's own fields last: no setting takes their place.
            let mut handler = Value::Object(hook.claude.clone());
            handler["type"] = json!("command");
            handler["command"] = json!(hook.command);
            if let Some(seconds) = hook.timeout_secs {
                handler["timeout"] = json!(seconds);
            }
            add(&mut events, event, matcher(hook).as_deref(), handler);
        }
    }
    (!events.is_empty()).then(|| json!({ "hooks": events }))
}

// ── Codex ───────────────────────────────────────────────────────────────

/// What a Codex thread is opened with, and how to ask about it afterwards.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CodexHooks {
    /// The thread's `config.hooks`, the trust records in `state`.
    pub config: Value,
    /// The key Codex lists each one under, and which it is, for the user.
    pub keys: Vec<(String, String)>,
}

/// The file Codex says a thread's own hooks are written in.
const CODEX_FILE: &str = "/<session-flags>/config.toml";

/// `None` when Codex runs none of `hooks`.
pub fn codex(hooks: &[GivenHook]) -> Option<CodexHooks> {
    let mut events = Map::new();
    let mut state = Map::new();
    let mut keys = Vec::new();
    for GivenHook { pack, hook } in hooks {
        let Some(event) = event_in(ProtocolFamily::Codex, &hook.event) else {
            continue;
        };
        let label = snake_case(event);
        let handler = CodexHandler {
            r#async: false,
            command: &hook.command,
            timeout: codex_timeout(event, hook.timeout_secs),
            r#type: "command",
        };
        let written =
            json!({"type": "command", "command": handler.command, "timeout": handler.timeout});
        let matcher = matcher(hook);
        let group = add(&mut events, event, matcher.as_deref(), written);
        let key = format!("{CODEX_FILE}:{label}:{group}:0");
        let hash = trusted_hash(&label, matcher.as_deref(), handler);
        state.insert(key.clone(), json!({ "trusted_hash": hash }));
        keys.push((key, format!("“{pack}”（{}）", moment(event))));
    }
    if keys.is_empty() {
        return None;
    }
    events.insert("state".into(), Value::Object(state));
    Some(CodexHooks {
        config: Value::Object(events),
        keys,
    })
}

/// How long Codex lets it run. Written out even when the pack says nothing: the
/// hash is over the number, whatever this Codex would fill in.
fn codex_timeout(event: &str, seconds: Option<u64>) -> u64 {
    match event {
        "SessionEnd" => seconds.unwrap_or(1).clamp(1, 3),
        _ => seconds.unwrap_or(600).max(1),
    }
}

/// A handler as Codex completes it, its fields sorted by name.
#[derive(Serialize)]
struct CodexHandler<'a> {
    r#async: bool,
    command: &'a str,
    timeout: u64,
    r#type: &'static str,
}

/// The hash Codex keeps of a hook the user trusted, over compact JSON with
/// sorted keys (`hooks/src/engine/discovery.rs`, `hook_hash`).
fn trusted_hash(event: &str, matcher: Option<&str>, handler: CodexHandler) -> String {
    #[derive(Serialize)]
    struct Identity<'a> {
        event_name: &'a str,
        hooks: [CodexHandler<'a>; 1],
        #[serde(skip_serializing_if = "Option::is_none")]
        matcher: Option<&'a str>,
    }
    let identity = Identity {
        event_name: event,
        hooks: [handler],
        matcher,
    };
    let text = serde_json::to_string(&identity).expect("strings and numbers");
    format!("sha256:{:x}", Sha256::digest(text))
}

/// `PreToolUse` as Codex's state keys write it: `pre_tool_use`.
pub(super) fn snake_case(event: &str) -> String {
    let mut out = String::new();
    for c in event.chars() {
        if c.is_ascii_uppercase() && !out.is_empty() {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// Which of `keys` Codex does not run, from its `hooks/list` answer.
pub fn not_run_by_codex<'a>(keys: &'a [(String, String)], listed: &Value) -> Vec<&'a str> {
    let hooks = listed.pointer("/data/0/hooks").and_then(Value::as_array);
    let runs = |key: &str| {
        hooks.into_iter().flatten().any(|hook| {
            let text = |field: &str| hook.get(field).and_then(Value::as_str);
            text("key") == Some(key)
                && matches!(text("trustStatus"), Some("trusted" | "managed"))
                && hook.get("enabled").and_then(Value::as_bool) != Some(false)
        })
    };
    let missing = keys.iter().filter(|(key, _)| !runs(key));
    missing.map(|(_, which)| which.as_str()).collect()
}

// ── What a hook said ────────────────────────────────────────────────────

/// The last line a hook wrote, fit to show: one line, keys masked, cut.
pub(crate) fn last_line(text: &str) -> Option<String> {
    const CHARS: usize = 300;
    let text = crate::tasks::handoff::strip_terminal_control_sequences(text);
    let line = text.lines().rev().map(str::trim).find(|l| !l.is_empty())?;
    let masked = secret_text::mask_said(&secret_text::mask_command(line), &[]);
    Some(secret_text::cut(&masked, CHARS))
}

#[cfg(test)]
#[path = "pack_hooks_tests.rs"]
mod tests;
