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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

/// One MCP server a pack brings (a local command; stdio).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackServer {
    pub name: String,
    /// What it is for, in a sentence.
    #[serde(default)]
    pub description: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Kept in the pack's private file; never shown back unmasked.
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
    #[serde(default = "yes")]
    pub enabled: bool,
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
    /// The command has not been started.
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
