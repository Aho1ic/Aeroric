//! All in temporary folders; nothing runs the hooks or a harness.

use aeroric_protocol::packs::{Pack, PackHook};
use serde_json::json;

use super::*;

const PLACES: [&str; 6] = [
    "Claude",
    "Claude（Agent 预设）",
    "Codex",
    "Codex（Agent 预设）",
    "OMP",
    "DSH",
];

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("aeroric-hooks-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("project")).unwrap();
        Self(dir)
    }

    fn write(&self, file: &str, text: impl ToString) -> PathBuf {
        let path = self.0.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text.to_string()).unwrap();
        path
    }

    fn pack(&self, pack: Pack) {
        self.write(
            &format!("data/packs/{}/pack.json", pack.id),
            serde_json::to_string(&pack).unwrap(),
        );
    }

    fn homes(&self) -> UserHomes {
        UserHomes::in_home(&self.0.join("home"))
    }

    fn list(&self) -> Vec<HookGroup> {
        self.ask(None)
    }

    fn list_in_project(&self) -> Vec<HookGroup> {
        self.ask(Some(("p1", &self.0.join("project"))))
    }

    /// With the projects `p1` and `p2` in Aeroric.
    fn ask(&self, project: Option<(&str, &Path)>) -> Vec<HookGroup> {
        let registered = ["p1".to_string(), "p2".to_string()];
        let (data, homes) = (self.0.join("data"), self.homes());
        list(&data, &homes, project, &registered).groups
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn hooks(event: &str, command: &str) -> Value {
    json!({ event: [{"hooks": [{"type": "command", "command": command}]}] })
}

/// The places that run it, in the page's order; every place says why.
fn run_by(hook: &ListedHook) -> Vec<&str> {
    let places: Vec<&str> = hook.runs.iter().map(|r| r.place.as_str()).collect();
    assert_eq!(places, PLACES);
    assert!(hook.runs.iter().all(|r| !r.why.is_empty()), "{hook:?}");
    let runs = hook.runs.iter().filter(|r| r.runs);
    runs.map(|r| r.place.as_str()).collect()
}

/// The groups of the packs that are for `harness`.
fn packs_of<'a>(groups: &'a [HookGroup], harness: &str) -> Vec<&'a HookGroup> {
    let of = |g: &&HookGroup| g.source == HookSource::Pack && g.harness == harness;
    groups.iter().filter(of).collect()
}

fn why<'a>(hook: &'a ListedHook, place: &str) -> &'a str {
    &hook.runs.iter().find(|r| r.place == place).unwrap().why
}

/// Packs, the user's own, plugins, the project's: in that order, each with
/// its file, and each run by the sessions that read that file.
#[test]
fn hooks_are_grouped_by_who_put_them_there() {
    let scratch = Scratch::new();
    assert!(scratch.list_in_project().is_empty());
    scratch.pack(Pack {
        id: "team".into(),
        name: "团队包".into(),
        confirmed: true,
        enabled: true,
        hooks: vec![
            PackHook {
                event: "preToolUse".into(),
                command: "check --token t-secret".into(),
                ..PackHook::default()
            },
            PackHook {
                event: "noSuchEvent".into(),
                command: "x".into(),
                ..PackHook::default()
            },
            PackHook {
                event: "notification".into(),
                command: "x".into(),
                ..PackHook::default()
            },
        ],
        ..Pack::default()
    });
    let user = scratch.write(
        "home/.claude/settings.json",
        json!({"hooks": {"Stop": [{"matcher": "", "hooks": [
            {"type": "command", "command": "API_KEY=a-secret say done", "if": "Bash(git *)"},
            {"type": "http", "url": "https://me:p-secret@x.dev/h"},
        ]}]}, "enabledPlugins": {"tools@m": true, "off@m": false}}),
    );
    for (name, module) in [("tools", json!(["./register.ts"])), ("off", json!([]))] {
        scratch.write(
            &format!("cache/{name}/hooks/hooks.json"),
            json!({"hooks": hooks("SessionStart", "sh start.sh"), "modules": module}),
        );
    }
    scratch.write(
        "home/.claude/plugins/installed_plugins.json",
        json!({"plugins": {
            "tools@m": [{"scope": "user", "installPath": scratch.0.join("cache/tools")}],
            "off@m": [{"scope": "user", "installPath": scratch.0.join("cache/off")}],
        }}),
    );
    scratch.write(
        "project/.claude/settings.json",
        json!({"hooks": hooks("Stop", "shared")}),
    );
    scratch.write(
        "project/.claude/settings.local.json",
        json!({"hooks": hooks("Stop", "local")}),
    );

    let groups = scratch.list_in_project();
    let titles: Vec<(HookSource, &str)> = groups
        .iter()
        .map(|g| (g.source, g.title.as_str()))
        .collect();
    assert_eq!(
        titles,
        [
            (HookSource::Pack, "团队包"),
            (HookSource::Pack, "团队包"),
            (HookSource::User, "你的 Claude 设置"),
            (HookSource::Plugin, "off"),
            (HookSource::Plugin, "tools"),
            (HookSource::Project, "项目的 Claude 设置"),
            (HookSource::Project, "项目的 Claude 设置（只在这台 Mac 上）"),
        ]
    );
    assert!(groups.iter().all(|g| g.problem.is_none()));
    let harnesses: Vec<&str> = groups.iter().map(|g| g.harness.as_str()).collect();
    assert_eq!(harnesses[..3], ["claude", "codex", "claude"]);
    for (at, group) in groups.iter().enumerate() {
        assert_eq!(group.pack.as_deref(), (at < 2).then_some("team"));
    }
    assert_eq!(groups[2].path, Some(user.display().to_string()));
    let said = serde_json::to_string(&groups).unwrap();
    assert!(!said.contains("secret"), "{said}");

    // A pack's follow the launch plan, item by item: a line for each harness
    // that has the event, which the sessions of that harness run.
    let (pack, codex) = (&groups[0].hooks, &groups[1].hooks);
    assert_eq!(pack[0].event, "PreToolUse");
    assert_eq!(pack[0].matcher.as_deref(), Some("*"));
    assert_eq!(pack[0].command, "check --token ••••••••");
    assert_eq!(run_by(&pack[0]), ["Claude", "Claude（Agent 预设）"]);
    assert!(why(&pack[0], "Codex").contains("另有一行"));
    assert!(run_by(&pack[1]).is_empty());
    for place in ["Claude", "Codex"] {
        assert!(why(&pack[1], place).contains("noSuchEvent"), "{place}");
    }
    assert_eq!(run_by(&pack[2]).len(), 2);
    assert!(why(&pack[2], "Codex").contains("没有 notification"));
    assert_eq!(codex.len(), 1, "{codex:?}");
    assert_eq!(codex[0].event, "PreToolUse");
    assert_eq!(run_by(&codex[0]), ["Codex", "Codex（Agent 预设）"]);
    assert!(why(&codex[0], "Claude").contains("另有一行"));
    assert!(why(&codex[0], "OMP").contains("JS/TS"));

    let own = &groups[2].hooks;
    assert_eq!(own[0].command, "API_KEY=•••••••• say done");
    assert_eq!((own[0].matcher.as_deref(), own[0].enabled), (None, true));
    assert!(own[0].note.as_deref().unwrap().contains("Bash(git *)"));
    assert_eq!(run_by(&own[0]), ["Claude"]);
    assert!(why(&own[0], "Claude（Agent 预设）").contains("Aeroric 管的目录"));
    assert_eq!(own[1].command, "POST https://me:••••••••@x.dev/h");

    let off = &groups[3].hooks[0];
    assert!(!off.enabled && run_by(off).is_empty());
    assert!(off.note.as_deref().unwrap().contains("没有启用"));
    let tools = &groups[4].hooks;
    assert_eq!(run_by(&tools[0]), ["Claude"]);
    assert_eq!(tools[1].command, "./register.ts");

    // The project's files are found from the folder, whatever the home.
    assert_eq!(
        run_by(&groups[5].hooks[0]),
        ["Claude", "Claude（Agent 预设）"]
    );
    assert_eq!(scratch.list().len(), 5, "no project asked about");
}

/// A hook with settings only Claude knows is Claude's alone: it has no line for
/// Codex, and Claude's line says why Codex does not run it.
#[test]
fn a_hook_only_claude_can_be_given_says_so() {
    let scratch = Scratch::new();
    let hook = |command: &str| PackHook {
        event: "postToolUse".into(),
        matcher: Some("Bash".into()),
        command: command.into(),
        ..PackHook::default()
    };
    let mut limited = hook("review");
    limited.claude.insert("if".into(), json!("Bash(git *)"));
    scratch.pack(Pack {
        id: "guard".into(),
        name: "guard".into(),
        confirmed: true,
        enabled: true,
        hooks: vec![limited, hook("format")],
        ..Pack::default()
    });
    let groups = scratch.list();
    let (claude, codex) = (&groups[0].hooks, &groups[1].hooks);
    assert_eq!((claude.len(), codex.len()), (2, 1));
    assert_eq!(run_by(&claude[0]), ["Claude", "Claude（Agent 预设）"]);
    for place in ["Codex", "Codex（Agent 预设）"] {
        assert_eq!(why(&claude[0], place), "写了只有 Claude 认识的设置 if");
        assert!(why(&claude[1], place).contains("另有一行"));
    }
    assert_eq!(codex[0].command, "format");
}

/// `disableAllHooks` stops a pack's too; the most particular file wins, and a
/// preset never reads the user's. Codex's own switch is the user's as well.
#[test]
fn a_switch_that_stops_every_hook_is_said() {
    let scratch = Scratch::new();
    scratch.pack(Pack {
        id: "p".into(),
        name: "p".into(),
        confirmed: true,
        enabled: true,
        hooks: vec![PackHook {
            event: "stop".into(),
            command: "x".into(),
            ..PackHook::default()
        }],
        ..Pack::default()
    });
    scratch.write(
        "home/.claude/settings.json",
        json!({"disableAllHooks": true, "hooks": hooks("Stop", "x")}),
    );
    let shared = json!({"hooks": hooks("Stop", "x")});
    scratch.write("project/.claude/settings.json", &shared);
    let preset = "Claude（Agent 预设）";
    let groups = scratch.list_in_project();
    let (pack, user, project) = (
        &groups[0].hooks[0],
        &groups[2].hooks[0],
        &groups[3].hooks[0],
    );
    assert!(!user.enabled && run_by(user).is_empty(), "{user:?}");
    for hook in [pack, user] {
        assert!(hook.note.as_deref().unwrap().contains("disableAllHooks"));
        assert!(why(hook, "Claude").contains("settings.json"));
    }
    for hook in [pack, project] {
        assert!(hook.enabled);
        assert_eq!(run_by(hook), [preset]);
    }
    assert_eq!(
        run_by(&groups[1].hooks[0]).len(),
        2,
        "Codex reads another file"
    );

    scratch.write(
        "project/.claude/settings.local.json",
        json!({"disableAllHooks": false}),
    );
    let groups = scratch.list_in_project();
    assert_eq!(run_by(&groups[0].hooks[0]), ["Claude", preset]);
    assert_eq!(run_by(&groups[3].hooks[0]).len(), 2);
    scratch.write(
        "project/.claude/settings.local.json",
        json!({"disableAllHooks": true}),
    );
    let groups = scratch.list_in_project();
    for hook in [&groups[0].hooks[0], &groups[3].hooks[0]] {
        assert!(!hook.enabled && run_by(hook).is_empty(), "{hook:?}");
    }

    scratch.write("home/.codex/config.toml", "[features]\nhooks = false\n");
    let hook = &scratch.list_in_project()[1].hooks[0];
    assert!(hook.note.as_deref().unwrap().contains("hooks 功能关着"));
    assert_eq!(run_by(hook), ["Codex（Agent 预设）"]);
}

/// A plugin installed for one project is loaded there and nowhere else.
#[test]
fn a_plugin_of_one_project_runs_only_there() {
    let scratch = Scratch::new();
    let theirs = scratch.0.join("theirs");
    scratch.write(
        "theirs/.claude/settings.json",
        json!({"enabledPlugins": {"x@m": true}}),
    );
    scratch.write(
        "cache/x/hooks/hooks.json",
        json!({"hooks": hooks("Stop", "x")}),
    );
    scratch.write(
        "home/.claude/plugins/installed_plugins.json",
        json!({"plugins": {"x@m": [{"scope": "project", "projectPath": theirs,
            "installPath": scratch.0.join("cache/x")}]}}),
    );
    let hook = |project: Option<&Path>| {
        let project = project.map(|folder| ("p1", folder));
        let groups = scratch.ask(project);
        groups[0].hooks[0].clone()
    };
    let here = hook(Some(&scratch.0.join("project")));
    assert!(here.enabled && run_by(&here).is_empty(), "{here:?}");
    assert!(why(&here, "Claude").contains("只在项目"));
    // Written another way, it is the same folder.
    let there = hook(Some(&scratch.0.join("project/../theirs")));
    assert_eq!(run_by(&there), ["Claude"]);
    assert!(!why(&there, "Claude").contains("项目"));
    let anywhere = hook(None);
    assert_eq!(run_by(&anywhere), ["Claude"]);
    assert!(why(&anywhere, "Claude").contains("theirs"));
}

/// A project's files can be of any size; the reply still fits one frame, the
/// user's own hooks are in it, and each group that was cut says so.
#[test]
fn the_list_fits_in_a_reply() {
    let scratch = Scratch::new();
    scratch.write(
        "home/.claude/settings.json",
        json!({"hooks": hooks("Stop", "mine")}),
    );
    let long = "长".repeat(200_000);
    let mut odd = hooks(&long, "x");
    odd[&long][0]["matcher"] = json!(long);
    odd[&long][0]["hooks"][0]["if"] = json!(long);
    odd[&format!("{long}2")] = json!("not a list");
    scratch.write("project/.codex/hooks.json", json!({ "hooks": odd }));
    let groups = scratch.list_in_project();
    assert_eq!(groups[1].hooks[0].event.chars().count(), TEXT_CHARS + 1);
    assert!(serde_json::to_vec(&groups).unwrap().len() < 20_000);

    let handler = json!({"type": "command", "command": "字".repeat(700)});
    let many = json!({"hooks": {"Stop": [{"hooks": vec![handler; 250]}]}});
    for file in ["settings.json", "settings.local.json"] {
        scratch.write(&format!("project/.claude/{file}"), &many);
    }
    let groups = scratch.list_in_project();
    let size = serde_json::to_vec(&groups).unwrap().len();
    assert!(
        size < aeroric_protocol::envelope::MAX_FRAME_BYTES * 3 / 4,
        "{size}"
    );
    assert_eq!(groups[0].hooks[0].command, "mine");
    assert_eq!((groups[0].hooks.len(), &groups[0].problem), (1, &None));
    let said = |at: usize| groups[at].problem.as_deref().unwrap_or_default();
    assert_eq!(groups[1].hooks.len(), GROUP_LIMIT);
    assert!(said(1).contains("超过 200 个"), "{}", said(1));
    let shown = groups[2].hooks.len();
    assert!((1..GROUP_LIMIT).contains(&shown), "{shown}");
    let left = format!("有 {} 个没有列出", GROUP_LIMIT - shown);
    assert!(said(2).contains(&left), "{}", said(2));
    // One with no room left still says what it holds.
    assert!(said(3).contains("有 1 个没有列出"), "{}", said(3));
}

/// A pack that is off, or whose source is not confirmed, says so.
#[test]
fn a_pack_that_is_off_or_unconfirmed_runs_nothing() {
    let scratch = Scratch::new();
    for (id, enabled) in [("a", true), ("b", false)] {
        scratch.pack(Pack {
            id: id.into(),
            name: id.into(),
            enabled,
            hooks: vec![PackHook {
                event: "stop".into(),
                command: "x".into(),
                ..PackHook::default()
            }],
            ..Pack::default()
        });
    }
    let groups = scratch.list();
    for harness in ["claude", "codex"] {
        let of = packs_of(&groups, harness);
        let (a, b) = (&of[0].hooks[0], &of[1].hooks[0]);
        assert!(a.enabled && !b.enabled);
        assert!(run_by(a).is_empty() && run_by(b).is_empty());
        assert!(a.note.as_deref().unwrap().contains("还没有确认"));
        assert_eq!(b.note.as_deref(), Some("已停用"));
    }
}

/// A pack for some projects says so, and is asked about as the project the page
/// is at, or else as one of its own.
#[test]
fn a_limited_packs_hooks_run_in_its_projects() {
    let scratch = Scratch::new();
    for (id, projects) in [
        ("a", vec!["p1"]),
        ("b", vec!["gone", "p2", "p1"]),
        ("c", vec![]),
        ("d", vec!["gone"]),
    ] {
        scratch.pack(Pack {
            id: id.into(),
            name: id.into(),
            confirmed: true,
            enabled: true,
            projects: Some(projects.iter().map(|p| p.to_string()).collect()),
            hooks: vec![PackHook {
                event: "stop".into(),
                command: "x".into(),
                ..PackHook::default()
            }],
            ..Pack::default()
        });
    }
    let all = scratch.list();
    let groups = packs_of(&all, "claude");
    let notes: Vec<_> = groups.iter().map(|g| g.hooks[0].note.clone()).collect();
    assert!(notes[0].as_deref().unwrap().contains("1 个项目"));
    assert!(notes[1].as_deref().unwrap().contains("2 个项目"));
    assert!(notes[2].as_deref().unwrap().contains("没有选中"));
    assert_eq!(notes[3].as_deref(), Some("选的项目都已移除"));
    let run = |groups: &[&HookGroup]| -> Vec<usize> {
        groups.iter().map(|g| run_by(&g.hooks[0]).len()).collect()
    };
    // An Agent configuration's sessions too: hooks go with the process.
    assert_eq!(run(&groups), [2, 2, 0, 0]);
    assert_eq!(run(&packs_of(&all, "codex")), [2, 2, 0, 0]);
    assert_eq!(why(&groups[3].hooks[0], "Claude"), "选的项目都已移除");
    let here = scratch.list_in_project();
    let here = packs_of(&here, "claude");
    assert_eq!(run(&here), [2, 2, 0, 0], "a session of p1");
    assert!(why(&here[3].hooks[0], "Claude").contains("不包括这个项目"));
}

/// Codex runs a hook only once the user trusted it; what `config.toml` says of
/// each one, of the feature and of the project is followed.
#[test]
fn codex_hooks_follow_what_the_user_trusted() {
    let scratch = Scratch::new();
    let file = scratch.write(
        "home/.codex/hooks.json",
        json!({"description": "x", "hooks": {
            "PreToolUse": [{"matcher": "Bash", "hooks": [
                {"type": "command", "command": "trusted"},
                {"type": "command", "command": "new"},
                {"type": "command", "command": "off"},
                {"type": "prompt"},
            ]}],
            "Unknown": [{"hooks": [{"type": "command", "command": "x"}]}],
        }}),
    );
    let key = |file: &Path, at: &str| format!("[hooks.state.\"{}:{at}\"]\n", file.display());
    let project = scratch.write(
        "project/.codex/hooks.json",
        json!({"hooks": hooks("Stop", "in project")}),
    );
    let config = format!(
        "notify = [\"notifier\", \"--token\", \"n-secret\"]\n\
         [[hooks.SessionStart]]\n[[hooks.SessionStart.hooks]]\ntype = \"command\"\ncommand = \"start\"\n\
         {}trusted_hash = \"sha256:1\"\n{}enabled = false\ntrusted_hash = \"sha256:2\"\n\
         {}trusted_hash = \"sha256:3\"\n",
        key(&file, "pre_tool_use:0:0"),
        key(&file, "pre_tool_use:0:2"),
        key(&project.canonicalize().unwrap(), "stop:0:0"),
    );
    let toml = scratch.write("home/.codex/config.toml", &config);

    let groups = scratch.list_in_project();
    assert_eq!(groups.len(), 3, "{groups:?}");
    assert!(groups
        .iter()
        .all(|g| g.harness == "codex" && g.problem.is_none()));
    let of = |name: &str| {
        let all = groups.iter().flat_map(|g| &g.hooks);
        all.into_iter().find(|h| h.command == name).unwrap()
    };
    assert_eq!(run_by(of("trusted")), ["Codex"]);
    assert_eq!(of("trusted").matcher.as_deref(), Some("Bash"));
    let new = of("new");
    assert!(new.enabled && run_by(new).is_empty());
    assert!(new.note.as_deref().unwrap().contains("没有信任"));
    assert!(why(new, "Codex").contains("/hooks"));
    assert!(!of("off").enabled && run_by(of("off")).is_empty());
    assert!(why(of("x"), "Codex").contains("Unknown"));
    assert!(run_by(of("start")).is_empty());
    assert_eq!(groups[1].path, Some(toml.display().to_string()));
    assert_eq!(run_by(of("notifier --token ••••••••")), ["Codex"]);
    // A preset's folder has no record of the trust.
    assert_eq!(run_by(of("in project")), ["Codex"]);
    assert!(why(of("in project"), "Codex（Agent 预设）").contains("信任"));

    let project_path = scratch.0.join("project").display().to_string();
    scratch.write(
        "home/.codex/config.toml",
        format!("{config}[projects.\"{project_path}\"]\ntrust_level = \"untrusted\"\n"),
    );
    let groups = scratch.list_in_project();
    assert!(run_by(&groups[2].hooks[0]).is_empty());
    scratch.write(
        "home/.codex/config.toml",
        format!("{config}[features]\nhooks = false\n"),
    );
    let hook = &scratch.list()[0].hooks[0];
    assert!(!hook.enabled && run_by(hook).is_empty());
}

/// A file that cannot be read, in full or at all, is a group that says so.
#[test]
fn a_source_that_cannot_be_read_is_not_left_out() {
    let scratch = Scratch::new();
    scratch.write("home/.claude/settings.json", "{ \"hooks\": sk-secret");
    scratch.write("home/.claude/plugins/installed_plugins.json", "[");
    scratch.write(
        "home/.codex/hooks.json",
        json!({"hooks": {"Stop": [{"hooks": [
            {"type": "command", "command": "a"}, {"type": "http", "url": "https://x.dev"}]}]}}),
    );
    scratch.write(
        "home/.codex/config.toml",
        "[plugins.\"gh@m\"]\nenabled = true\n[plugins.\"no@m\"]\nenabled = false\n",
    );
    for name in ["gh", "no"] {
        scratch.write(
            &format!("home/.codex/plugins/cache/m/{name}/1.0/hooks/hooks.json"),
            "{}",
        );
    }
    scratch.write(
        "project/.claude/settings.json",
        json!({"hooks": {"Stop": "x", "SessionStart": [{"hooks": [{"command": "fine"}]}]}}),
    );
    let groups = scratch.list_in_project();
    let said: Vec<&str> = groups
        .iter()
        .map(|g| g.problem.as_deref().unwrap_or_default())
        .collect();
    assert_eq!(groups.len(), 5, "{said:?}");
    assert!(said[0].contains("第 1 行") && !said[0].contains("sk-"));
    // Codex refuses the whole file over one handler it cannot parse.
    assert!(said[1].contains("不认识"));
    assert!(groups[1].hooks.iter().all(|h| run_by(h).is_empty()));
    assert!(said[2].contains("installed_plugins.json"));
    assert!(said[3].starts_with("gh 带了 Hook"), "{}", said[3]);
    assert!(said[4].contains("Stop"));
    assert_eq!(groups[4].hooks[0].command, "fine");
}
