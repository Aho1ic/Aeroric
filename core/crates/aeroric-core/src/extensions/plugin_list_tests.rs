//! All in temporary folders; the plugins are made up.

use serde_json::json;

use super::*;

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("aeroric-plugins-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        // As the manifest's paths are compared, `/var` is `/private/var`.
        Self(dir.canonicalize().unwrap())
    }

    fn homes(&self) -> UserHomes {
        UserHomes::in_home(&self.0)
    }

    fn write(&self, file: &str, text: impl ToString) -> PathBuf {
        let path = self.0.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text.to_string()).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// Every install is a row with its version, scope and switch, and how much of
/// each kind its folder holds: the usual places and those the manifest names.
#[test]
fn installed_plugins_are_listed_with_what_they_hold() {
    let scratch = Scratch::new();
    assert_eq!(list(&scratch.homes()), PluginList::default(), "none yet");

    let tools = scratch.0.join("cache/tools/1.2.0");
    for file in [
        "skills/lint/SKILL.md",
        "skills/empty/notes.txt",
        "extra/fmt/SKILL.md",
        "commands/a.md",
        "commands/deep/b.md",
        "agents/reviewer.md",
        "more/c.md",
    ] {
        scratch.write(&format!("cache/tools/1.2.0/{file}"), "x");
    }
    scratch.write("outside.md", "x");
    scratch.write(
        "cache/tools/1.2.0/.claude-plugin/plugin.json",
        json!({
            "name": "tools",
            "skills": "./extra",
            "commands": ["./more", "../../../outside.md", "./commands/a.md"],
            "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "x"}]}]},
            "mcpServers": {"inline": {"command": "y"}},
        }),
    );
    scratch.write(
        "cache/tools/1.2.0/hooks/hooks.json",
        json!({"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [
            {"type": "command", "command": "a"}, {"type": "prompt", "prompt": "b"}]}]}}),
    );
    scratch.write(
        "cache/tools/1.2.0/.mcp.json",
        json!({"mcpServers": {"web": {"url": "https://x.dev"}, "inline": {"command": "y"}}}),
    );
    let bare = scratch.write("cache/bare/0.1/README.md", "x");
    scratch.write(
        ".claude/plugins/installed_plugins.json",
        json!({"version": 2, "plugins": {
            "tools@market": [{"scope": "user", "installPath": tools, "version": "1.2.0"}],
            "bare@other": [
                {"scope": "project", "projectPath": scratch.0.join("p"),
                 "installPath": bare.parent(), "version": "0.1"},
                {"scope": "user", "installPath": "/nowhere/at/all", "version": "0.2"},
            ],
        }}),
    );
    scratch.write(
        ".claude/settings.json",
        json!({"enabledPlugins": {"tools@market": true, "bare@other": false}}),
    );
    scratch.write(
        "p/.claude/settings.json",
        json!({"enabledPlugins": {"bare@other": true}}),
    );

    let read = list(&scratch.homes());
    assert_eq!(read.problem, None);
    let rows: Vec<(&str, &str, &str, &str, bool)> = read
        .plugins
        .iter()
        .map(|p| {
            (
                p.name.as_str(),
                p.marketplace.as_str(),
                p.version.as_str(),
                p.scope.as_str(),
                p.enabled,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("bare", "other", "0.1", "project", true),
            ("bare", "other", "0.2", "user", false),
            ("tools", "market", "1.2.0", "user", true),
        ]
    );
    assert!(read.plugins[1].problem.as_deref().unwrap().contains("不在"));
    let held = |p: &InstalledPlugin| (p.skills, p.commands, p.agents, p.hooks, p.mcp_servers);
    assert_eq!(held(&read.plugins[0]), (0, 0, 0, 0, 0));
    assert_eq!(
        held(&read.plugins[2]),
        (2, 3, 1, 3, 2),
        "{:?}",
        read.plugins[2]
    );
    assert_eq!(read.plugins[2].problem, None);
    assert_eq!(read.plugins[2].path, tools.display().to_string());
}

/// A list, a switch or a plugin's own file that cannot be read says so.
#[test]
fn what_cannot_be_read_is_said() {
    let scratch = Scratch::new();
    let root = scratch.write("cache/x/1/skills/a/SKILL.md", "x");
    let root = root.ancestors().nth(3).unwrap().to_path_buf();
    scratch.write(
        ".claude/plugins/installed_plugins.json",
        json!({"plugins": {"x@m": {"installPath": root, "version": "1"}}}),
    );
    // No record of its switch: not counted as on, and said.
    let read = list(&scratch.homes());
    assert_eq!(
        (read.plugins[0].enabled, read.plugins[0].skills),
        (false, 1)
    );
    assert!(read.plugins[0].problem.as_deref().unwrap().contains("启用"));

    scratch.write("cache/x/1/.mcp.json", "{ nope");
    let read = list(&scratch.homes());
    assert!(read.plugins[0]
        .problem
        .as_deref()
        .unwrap()
        .contains(".mcp.json"));
    scratch.write(".claude/settings.json", "{ nope");
    assert!(list(&scratch.homes())
        .problem
        .unwrap()
        .contains("不知道哪些插件开着"));
    scratch.write(
        ".claude/plugins/installed_plugins.json",
        r#"{"plugins": 1}"#,
    );
    let read = list(&scratch.homes());
    assert!(read.plugins.is_empty() && read.problem.unwrap().contains("读不懂"));
}
