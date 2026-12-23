//! H6 (2026-11-21): a capability pack — skills, MCP servers, roles,
//! commands and event handlers described once in Aeroric, projected into
//! each harness's own form at launch. A pack lives at
//! `<data>/packs/<id>/pack.json`, its skill folders beside it.
//!
//! 2026-12-22: also what the 扩展 page asks for beside the packs — testing one
//! server, bringing servers in from elsewhere, and the hooks and Claude Code
//! plugins it lists.

use serde::{Deserialize, Serialize};

use crate::delegation::Role;

/// Where a pack came from, for the trust decision.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackSource {
    /// `builtin`, `official-marketplace`, `local`, `git`, `url`…
    pub kind: String,
    #[serde(default)]
    pub origin: String,
    /// For `git`, the full commit it was installed at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// For `git`: the branch or tag that is asked for updates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// The folder of the plugin in its repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subdir: Option<String>,
}

/// One MCP server a pack brings: a local command (stdio), or with a `url` one
/// reached over Streamable HTTP.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackServer {
    pub name: String,
    /// What it is for, in a sentence.
    #[serde(default)]
    pub description: String,
    /// Empty for a server reached by URL, and still written: a version that
    /// knows only commands then reads the pack and leaves the server out.
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Kept in the pack's private file; never shown back unmasked.
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Request headers. In the pack's file the values are empty: they are in
    /// the credential vault under `secret_ref`. Shown back masked.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub headers: std::collections::BTreeMap<String, String>,
    /// Names the vault entry; the host makes it up and never takes one given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_ref: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

/// Without its values: arguments, variables and headers can hold keys, and what
/// is printed for a developer ends up in logs.
impl std::fmt::Debug for PackServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PackServer")
            .field("name", &self.name)
            .field("args", &self.args.len())
            .field("env", &self.env.keys())
            .field("by_url", &self.url.is_some())
            .field("headers", &self.headers.keys())
            .field("enabled", &self.enabled)
            .finish_non_exhaustive()
    }
}

/// A slash command: Claude takes it as a plugin command, the others as a skill.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackCommand {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub body: String,
}

/// An event handler: a command run when the harness reaches `event`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackHook {
    /// `sessionStart`, `preToolUse`, `postToolUse`, `stop`…
    pub event: String,
    pub command: String,
    /// The tools an event about a tool is limited to, as the harness writes
    /// it (`Bash|Edit`); none for every tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matcher: Option<String>,
    /// How long it may take; none for the harness's own limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    /// Its other settings as the author wrote them (`if`, `asyncRewake`), known
    /// by name or not. Only Claude Code has them, so only it is given the hook.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub claude: serde_json::Map<String, serde_json::Value>,
}

/// Something a plugin has that a pack cannot carry, and why.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeftOut {
    /// `skill`, `command`, `role`, `mcpServer`, `hook`, or what else it is.
    pub kind: String,
    pub name: String,
    pub reason: String,
}

/// `pack.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pack {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub source: PackSource,
    /// The user confirmed its source: its MCP servers and event handlers
    /// may run.
    #[serde(default)]
    pub confirmed: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// The ids of the only projects it is for; none for every project. An
    /// empty list is for no project, never for all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects: Option<Vec<String>>,
    /// An installed plugin: which folder of the pack's `versions/` is in use.
    /// Its skills are there, and nothing in it changes once it is written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// An installed plugin: what the user confirmed, as a digest of all it
    /// runs and connects to. `confirmed` counts only while the two agree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed_runs: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<LeftOut>,
    /// Folder names under the pack's `skills/`, each with a `SKILL.md`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp_servers: Vec<PackServer>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<Role>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<PackCommand>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hooks: Vec<PackHook>,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PackKind {
    Skill,
    McpServer,
    Role,
    Command,
    Hook,
}

/// One item of one pack at one launch: given to the harness, or why not.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackItem {
    pub pack: String,
    pub kind: PackKind,
    pub name: String,
    pub ready: bool,
    /// Where it went, or why it did not.
    pub basis: String,
}

/// Which projects a pack is for, as the page sends it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PackScope {
    All,
    Projects { ids: Vec<String> },
}

/// Where servers are brought in from. The host reads the source itself, once
/// to show it and once more to save, so a key never passes through the page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ServerSource {
    /// Pasted `mcpServers` JSON.
    Text { text: String },
    /// The user's own servers in Claude Code.
    Claude,
    /// The user's own servers in Codex.
    Codex,
    /// A project's `.mcp.json`.
    Project { project_id: String },
}

/// One server found in a source.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundServer {
    pub name: String,
    pub command: String,
    /// Keys written in them are masked.
    pub args: Vec<String>,
    /// Masked as in `packs.list`.
    pub env: std::collections::BTreeMap<String, String>,
    /// For a server reached by URL, instead of a command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Names with masked values.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub headers: std::collections::BTreeMap<String, String>,
    /// Why it cannot be added; none when it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// The reply of `packs.previewServers`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerPreview {
    pub servers: Vec<FoundServer>,
    /// The file that was read; none for pasted text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotAdded {
    pub name: String,
    pub reason: String,
}

/// The reply of `packs.addServers`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddedServers {
    pub added: Vec<String>,
    pub failed: Vec<NotAdded>,
}

/// How far a test of a server got.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TestStage {
    /// The command has not been started, or the URL not reached.
    Start,
    /// It runs and has not answered `initialize`.
    Initialize,
    /// It has not listed its tools.
    Tools,
    Done,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestedTool {
    pub name: String,
    /// One line.
    pub description: String,
}

/// The reply of `packs.testServer`: also when the server failed, which is an
/// answer; a refusal (an unknown server, a source not confirmed) is an error.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerTest {
    pub ok: bool,
    /// Where it stopped.
    pub stage: TestStage,
    pub elapsed_ms: u64,
    pub tools: Vec<TestedTool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The last lines of its error output, keys masked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr: Option<String>,
    pub cancelled: bool,
}

/// Who put a hook there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HookSource {
    Pack,
    User,
    Plugin,
    Project,
}

/// Whether one kind of session runs a hook.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookRun {
    /// One of the six places of `packs.list`.
    pub place: String,
    pub runs: bool,
    pub why: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListedHook {
    /// As its harness writes it.
    pub event: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matcher: Option<String>,
    /// Keys written in it are masked.
    pub command: String,
    /// False when a setting turns it off.
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub runs: Vec<HookRun>,
}

/// The hooks of one source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookGroup {
    pub source: HookSource,
    /// `claude` or `codex`.
    pub harness: String,
    pub title: String,
    /// The pack they come from, for the page to manage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack: Option<String>,
    /// The file they are written in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Why the source could not be read in full.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub hooks: Vec<ListedHook>,
}

/// The reply of `extensions.hooks`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookList {
    pub groups: Vec<HookGroup>,
}

/// One copy of a Claude Code plugin on this Mac, with how much its folder holds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPlugin {
    pub name: String,
    pub marketplace: String,
    pub version: String,
    /// `user`, `project` or `local`.
    pub scope: String,
    pub path: String,
    pub enabled: bool,
    pub skills: usize,
    pub commands: usize,
    pub agents: usize,
    pub hooks: usize,
    pub mcp_servers: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// The reply of `extensions.plugins`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginList {
    pub plugins: Vec<InstalledPlugin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_minimal_pack_reads_with_defaults() {
        let pack: Pack = serde_json::from_str(
            r#"{"id": "gh", "name": "GitHub", "mcpServers": [{"name": "github", "command": "gh-mcp"}]}"#,
        )
        .unwrap();
        assert!(pack.enabled && !pack.confirmed);
        assert_eq!(pack.source, PackSource::default());
        assert!(pack.mcp_servers[0].enabled);
        assert!(pack.mcp_servers[0].args.is_empty());
        let back = serde_json::to_value(&pack).unwrap();
        assert!(back.get("skills").is_none(), "{back}");
        assert_eq!(back["mcpServers"][0]["command"], "gh-mcp");
        assert!(back.get("projects").is_none(), "{back}");
        assert!(back["mcpServers"][0].get("url").is_none(), "{back}");
    }

    /// A version that knows only commands needs one to read the pack.
    #[test]
    fn a_server_by_url_still_writes_an_empty_command() {
        let server: PackServer = serde_json::from_str(
            r#"{"name": "docs", "url": "https://docs.example/mcp", "headers": {"X-Key": ""}}"#,
        )
        .unwrap();
        let back = serde_json::to_value(&server).unwrap();
        assert_eq!(back["command"], "");
        assert_eq!(back["url"], "https://docs.example/mcp");
        let none: Pack =
            serde_json::from_str(r#"{"id": "a", "name": "a", "projects": []}"#).unwrap();
        assert_eq!(none.projects, Some(vec![]));
        assert_eq!(
            serde_json::from_str::<PackScope>(r#"{"kind": "projects", "ids": ["p1"]}"#).unwrap(),
            PackScope::Projects {
                ids: vec!["p1".into()]
            }
        );
    }

    #[test]
    fn a_printed_server_shows_no_value() {
        let server = PackServer {
            name: "docs".into(),
            command: "sh v-secret".into(),
            args: vec!["v-secret".into()],
            env: [("TOKEN".to_string(), "v-secret".to_string())].into(),
            url: Some("https://docs.example/v-secret".into()),
            headers: [("X-Key".to_string(), "v-secret".to_string())].into(),
            ..PackServer::default()
        };
        let printed = format!("{server:?}");
        assert!(!printed.contains("v-secret"), "{printed}");
        assert!(printed.contains("X-Key") && printed.contains("docs"));
    }

    /// The names the page reads.
    #[test]
    fn the_extensions_page_shapes_keep_their_names() {
        use serde_json::json;
        let source = |value| serde_json::from_value::<ServerSource>(value);
        assert_eq!(
            source(json!({"kind": "text", "text": "{}"})).unwrap(),
            ServerSource::Text { text: "{}".into() }
        );
        assert_eq!(
            source(json!({"kind": "claude"})).unwrap(),
            ServerSource::Claude
        );
        assert_eq!(
            source(json!({"kind": "project", "projectId": "p1"})).unwrap(),
            ServerSource::Project {
                project_id: "p1".into()
            }
        );
        assert!(source(json!({"kind": "cursor"})).is_err());
        let test = ServerTest {
            ok: false,
            stage: TestStage::Initialize,
            elapsed_ms: 12,
            tools: vec![],
            server_name: None,
            server_version: None,
            error: Some("x".into()),
            stderr: None,
            cancelled: false,
        };
        assert_eq!(
            serde_json::to_value(test).unwrap(),
            json!({"ok": false, "stage": "initialize", "elapsedMs": 12, "tools": [],
                   "error": "x", "cancelled": false})
        );
        let plugin = serde_json::to_value(InstalledPlugin::default()).unwrap();
        assert_eq!(plugin["mcpServers"], 0);
        assert!(plugin.get("problem").is_none());
        assert_eq!(
            serde_json::to_value(HookSource::Project).unwrap(),
            json!("project")
        );
    }
}
