use serde_json::json;

use super::*;
use aeroric_protocol::packs::LeftOut;

fn files(entries: &[(&str, &str)]) -> Files {
    let file = |text: &str| File {
        executable: false,
        bytes: text.as_bytes().to_vec(),
    };
    let entries = entries.iter();
    entries
        .map(|(path, text)| (path.to_string(), file(text)))
        .collect()
}

fn at(root: &str) -> Places {
    Places {
        root: format!("{root}/source"),
        data: format!("{root}/data"),
    }
}

fn read_with(entries: &[(&str, &str)], entry: Option<&Value>, root: &str) -> Imported {
    let tree = Tree {
        files: files(entries),
        left_out: Vec::new(),
    };
    let manifest = manifest(&tree.files, entry, entry.is_some(), "folder").unwrap();
    import(&tree, &manifest, &at(root))
}

fn read(entries: &[(&str, &str)]) -> Imported {
    read_with(entries, None, "/v")
}

fn text<'a>(files: &'a Files, path: &str) -> &'a str {
    files[path].text().unwrap()
}

/// Why `name` of `kind` was left out.
fn why<'a>(left: &'a [LeftOut], kind: &str, name: &str) -> &'a str {
    let found = left.iter().find(|l| l.kind == kind && l.name == name);
    &found
        .unwrap_or_else(|| panic!("{kind} {name} not in {left:#?}"))
        .reason
}

const EXPORTS: &str = "export CLAUDE_PLUGIN_ROOT=/v/source; export CLAUDE_PLUGIN_DATA=/v/data; \
                       [ -d \"$CLAUDE_PLUGIN_ROOT\" ] || exit 0; ";

/// The header and the text as Claude Code 2.1.354 tells them apart. Its `\s`
/// has U+FEFF in it.
fn in_claude(text: &str) -> (&str, &str) {
    let pattern = r"^---[\s\u{feff}]*\n(?s:(.*?))---[\s\u{feff}]*\n?";
    match regex::Regex::new(pattern).unwrap().captures(text) {
        Some(found) => (found.get(1).unwrap().as_str(), &text[found[0].len()..]),
        None => ("", text),
    }
}

#[test]
fn a_plugin_of_every_kind_becomes_a_pack() {
    let manifest = json!({
        "name": "Deploy Tools", "displayName": "部署", "version": "1.2.0",
        "description": "发布用的",
        "mcpServers": {"docs": {"type": "http", "url": "https://docs.example/mcp",
                                "headers": {"X-Key": "h-secret-1"}}},
    });
    let servers = json!({"mcpServers": {"db": {
        "command": "${CLAUDE_PLUGIN_ROOT}/bin/db", "args": ["--dir", "${CLAUDE_PLUGIN_DATA}/x"],
        "env": {"MODE": "ro"}}}});
    let hooks = json!({"hooks": {
        "PreToolUse": [{"matcher": "Bash|mcp__plugin_Deploy Tools_db__query",
            "hooks": [{"type": "command", "command": "\"${CLAUDE_PLUGIN_ROOT}/check.sh\"", "timeout": 5}]}],
        "SessionStart": [{"matcher": "startup|clear", "hooks": [
            {"type": "command", "command": "node", "args": ["${CLAUDE_PLUGIN_ROOT}/s.js", "it's"]}]}],
        "Stop": [{"matcher": "x", "hooks": [{"type": "command", "command": "echo done"}]}],
    }});
    let done = read(&[
        (MANIFEST, &manifest.to_string()),
        (
            "skills/deploy/SKILL.md",
            "---\nname: deploy\ndescription: d\n---\nRun ${CLAUDE_PLUGIN_ROOT}/run.sh\n",
        ),
        (
            "skills/deploy/ref/more.md",
            "in ${CLAUDE_PLUGIN_DATA}, mcp__plugin_Deploy Tools_db__query",
        ),
        ("skills/deploy/run.sh", "echo ${CLAUDE_PLUGIN_ROOT}"),
        (
            "commands/db/migrate.md",
            "---\ndescription: 迁移\nargument-hint: \"[name]\"\n---\nMigrate $ARGUMENTS",
        ),
        (
            "agents/reader.md",
            "---\nname: reader\ndescription: 只看\ntools: Read, Grep\ncolor: red\n---\nRead only.",
        ),
        (
            "agents/writer.md",
            "---\nname: writer\ndescription: 会改\nmodel: opus\n---\nWrite.",
        ),
        (SERVERS, &servers.to_string()),
        (HOOKS, &hooks.to_string()),
    ]);
    let pack = &done.pack;
    assert_eq!(
        (&*pack.id, &*pack.name, &*pack.description),
        ("Deploy-Tools", "部署", "发布用的")
    );
    assert!(!pack.confirmed);

    assert_eq!(pack.skills, ["deploy"]);
    let skill = &done.skills["deploy"];
    assert_eq!(
        text(skill, "SKILL.md"),
        "---\nname: deploy\ndescription: d\n---\nRun /v/source/run.sh\n"
    );
    assert_eq!(text(skill, "ref/more.md"), "in /v/data, mcp__db__query");
    assert_eq!(
        text(skill, "run.sh"),
        "echo ${CLAUDE_PLUGIN_ROOT}",
        "a script stays"
    );

    let command = &pack.commands[0];
    assert_eq!(
        (&*command.name, &*command.description, &*command.body),
        ("db-migrate", "迁移", "Migrate $ARGUMENTS")
    );

    let roles: Vec<_> = pack
        .roles
        .iter()
        .map(|r| (&*r.id, &*r.permission, r.workspace))
        .collect();
    assert_eq!(
        roles,
        [
            ("reader", "plan", Workspace::ReadOnly),
            ("writer", "auto_edit", Workspace::Shared)
        ]
    );
    for role in &pack.roles {
        assert_eq!(super::super::native_roles::not_projected(role), None);
    }
    assert!(why(&pack.left_out, "role", "writer").contains("model"));

    let [db, docs] = &pack.mcp_servers[..] else {
        panic!("{:?}", pack.mcp_servers)
    };
    assert_eq!(db.command, "/v/source/bin/db");
    assert_eq!(db.args, ["--dir", "/v/data/x"]);
    assert_eq!(db.env["MODE"], "ro");
    assert_eq!(db.env["CLAUDE_PLUGIN_ROOT"], "/v/source");
    assert_eq!(db.env["CLAUDE_PLUGIN_DATA"], "/v/data");
    assert_eq!(docs.url.as_deref(), Some("https://docs.example/mcp"));
    assert_eq!(docs.headers["X-Key"], "h-secret-1");
    assert!(docs.env.is_empty());

    let hooks: Vec<_> = pack
        .hooks
        .iter()
        .map(|h| {
            (
                &*h.event,
                h.matcher.as_deref(),
                h.command.strip_prefix(EXPORTS).unwrap(),
                h.timeout_secs,
            )
        })
        .collect();
    assert_eq!(
        hooks,
        [
            (
                "preToolUse",
                Some("Bash|mcp__db__query"),
                "\"/v/source/check.sh\"",
                Some(5)
            ),
            (
                "sessionStart",
                Some("startup|clear"),
                r"node /v/source/s.js 'it'\''s'",
                None
            ),
            ("stop", None, "echo done", None),
        ]
    );
    // The plugin's own files, without the header's value.
    assert!(done.source.contains_key("skills/deploy/run.sh"));
    let kept = text(&done.source, MANIFEST);
    assert!(
        kept.contains("X-Key") && !kept.contains("h-secret"),
        "{kept}"
    );
    assert_eq!(pack.left_out.len(), 1, "{:#?}", pack.left_out);
}

#[test]
fn what_cannot_be_carried_is_listed_with_why() {
    let manifest = json!({
        "name": "p",
        "skills": ["./more", "../out", "./empty"],
        "mcpServers": ["./bundle.mcpb", "https://x.dev/a.mcpb", "./none.json", {
            "option": {"command": "x", "env": {"T": "${user_config.token}"}},
            "open": {"command": "x", "args": ["${GITHUB_TOKEN:-k-secret}"]},
            "project": {"command": "x", "args": ["${CLAUDE_PROJECT_DIR}"]},
            "helper": {"url": "https://x.dev/mcp", "headersHelper": "./h.sh"},
            "blank": {"url": "https://x.dev/mcp", "headers": {"X-Key": ""}},
            "cwd": {"command": "x", "cwd": "/"},
            "old": {"type": "sse", "url": "https://x.dev/sse"}}],
        "hooks": {"PreToolUse": [{"hooks": [
                {"type": "http", "url": "https://x.dev"},
                {"type": "prompt", "prompt": "ok?"},
                {"type": "command", "command": "a", "shell": "powershell"},
                {"type": "command", "command": "b", "if": ["Bash(git *)"]},
                {"type": "command", "command": "c ${user_config.x}"},
                {"type": "command", "command": "d $CLAUDE_PLUGIN_OPTION_X"},
                {"type": "command", "command": "e ${CLAUDE_PROJECT_DIR}/x"},
                {"type": "command", "command": ""}]}],
            "WorktreeCreate": [{"hooks": [{"type": "command", "command": "f"}]}]},
        "lspServers": {"go": {"command": "gopls"}},
        "experimental": {"monitors": [{"name": "m"}]},
        "channels": [{"server": "x"}],
        "dependencies": ["other", {"name": "third"}],
        "userConfig": {"token": {"type": "string"}},
    });
    let done = read(&[
        (MANIFEST, &manifest.to_string()),
        ("skills/shell/SKILL.md", "---\nname: a\n---\nNow: !`git status`\n"),
        ("skills/block/SKILL.md", "```!\ngit status\n```\n"),
        ("skills/option/SKILL.md", "Use ${user_config.token}"),
        ("skills/bad name/SKILL.md", "x"),
        ("skills/hooked/SKILL.md", "---\nname: hooked\nhooks:\n  Stop:\n    - x\nallowed-tools: Bash(*)\nmodel: opus\n---\nHi\n"),
        ("more/hooked/SKILL.md", "second"),
        ("empty/x.txt", "x"),
        ("commands/hooked.md", "same name as the skill"),
        ("commands/run.md", "!`ls`"),
        ("commands/none.md", "---\ndescription: d\n---\n"),
        ("commands/mine.md", "---\ndisable-model-invocation: true\nallowed-tools: [Bash]\n---\nGo"),
        ("agents/bash.md", "---\nname: bash\ndescription: d\ntools: Read, Bash\n---\nx"),
        ("agents/not.md", "---\nname: not\ndescription: d\ndisallowedTools: Write\n---\nx"),
        ("agents/scoped.md", "---\nname: scoped\ndescription: d\ntools: [\"Read(./docs/**)\"]\n---\nx"),
        ("agents/README.md", "About these agents"),
        ("agents/hidden.md", "---\nname: hidden\ndescription: a: b\n\"tools\": Read, Bash\n---\nx"),
        ("output-styles/terse.md", "x"),
        ("themes/a.json", "{}"),
        ("workflows/a.js", "x"),
        ("bin/tool", "x"),
        ("package.json", r#"{"dependencies": {"left-pad": "1"}}"#),
    ]);
    let left = &done.pack.left_out;
    for (kind, name, said) in [
        ("skill", "../out", "外面"),
        ("skill", "./empty", "没有 SKILL.md"),
        ("skill", "shell", "命令"),
        ("skill", "block", "命令"),
        ("skill", "option", "选项"),
        ("skill", "bad name", "名字"),
        ("skill", "hooked", "hooks、allowed-tools"),
        ("command", "hooked", "同名"),
        ("command", "run", "命令"),
        ("command", "none", "空"),
        ("command", "mine", "allowed-tools、disable-model-invocation"),
        ("role", "bash", "限制"),
        ("role", "not", "限制"),
        ("role", "scoped", "限制"),
        ("role", "README", "description"),
        ("role", "hidden", "头部"),
        ("mcpServer", "./bundle.mcpb", "打包"),
        ("mcpServer", "https://x.dev/a.mcpb", "打包"),
        ("mcpServer", "./none.json", "没有这个文件"),
        ("mcpServer", "option", "选项"),
        ("mcpServer", "open", "${GITHUB_TOKEN}"),
        ("mcpServer", "project", "${CLAUDE_PROJECT_DIR}"),
        ("mcpServer", "helper", "headersHelper"),
        ("mcpServer", "blank", "X-Key"),
        ("mcpServer", "cwd", "cwd"),
        ("mcpServer", "old", "sse"),
        ("hook", "WorktreeCreate", "时机"),
        ("lspServer", "lspServers", "LSP"),
        ("monitor", "monitors", "监视器"),
        ("channel", "channels", "通道"),
        ("outputStyle", "output-styles", "样式"),
        ("theme", "themes", "主题"),
        ("workflow", "workflows", "工作流"),
        ("bin", "bin", "PATH"),
        ("dependency", "other", "插件"),
        ("dependency", "third", "插件"),
        ("dependency", "package.json", "npm"),
        ("option", "token", "选项"),
    ] {
        let reason = why(left, kind, name);
        assert!(reason.contains(said), "{kind} {name}: {reason}");
    }
    assert!(!format!("{left:?}").contains("k-secret"));
    let hooks = left.iter().filter(|l| l.name == "PreToolUse");
    let hooks: Vec<&str> = hooks.map(|l| &*l.reason).collect();
    for (reason, said) in hooks.iter().zip([
        "http",
        "prompt",
        " shell",
        " if",
        "选项",
        "选项",
        "${CLAUDE_PROJECT_DIR}",
        "命令",
    ]) {
        assert!(reason.contains(said), "{said}: {reason}");
    }
    assert_eq!(hooks.len(), 8);

    let pack = &done.pack;
    // What is left of a skill that lost its hooks still says the rest.
    assert_eq!(pack.skills, ["hooked"]);
    assert_eq!(
        text(&done.skills["hooked"], "SKILL.md"),
        "---\nname: hooked\nmodel: opus\n---\nHi\n"
    );
    assert_eq!(pack.commands.len(), 1);
    assert!(pack.roles.is_empty() && pack.mcp_servers.is_empty() && pack.hooks.is_empty());
}

/// A manifest key replaces, adds to or joins the usual folder.
#[test]
fn manifest_keys_combine_as_in_claude_code() {
    let manifest = json!({
        "name": "p",
        "skills": ["./extra", "./one"],
        "commands": {"about": {"content": "About it", "description": "关于"},
                     "run": {"source": "./docs/run.md", "allowedTools": ["Bash"]}},
        "agents": "./team/lead.md",
        "hooks": ["./hooks/hooks.json", "./more.json", {"Stop": [{"hooks": [
            {"type": "command", "command": "inline"}]}]}],
        "mcpServers": "./servers.json",
    });
    let hook = |command: &str| {
        json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": command}]}]}})
            .to_string()
    };
    let entries: Vec<(&str, String)> = vec![
        (MANIFEST, manifest.to_string()),
        ("skills/usual/SKILL.md", "x".into()),
        ("extra/a/SKILL.md", "x".into()),
        ("one/SKILL.md", "x".into()),
        ("commands/unused.md", "x".into()),
        ("docs/run.md", "Run".into()),
        ("agents/unused.md", "---\ndescription: d\n---\nx".into()),
        ("team/lead.md", "---\ndescription: d\n---\nx".into()),
        (HOOKS, hook("first")),
        ("more.json", hook("second")),
        (
            SERVERS,
            json!({"a": {"command": "old"}, "b": {"command": "b"}}).to_string(),
        ),
        (
            "servers.json",
            json!({"mcpServers": {"a": {"command": "new"}}}).to_string(),
        ),
    ];
    let entries: Vec<(&str, &str)> = entries.iter().map(|(p, t)| (*p, t.as_str())).collect();
    let pack = read(&entries).pack;
    assert_eq!(pack.skills, ["usual", "a", "one"]);
    let commands: Vec<&str> = pack.commands.iter().map(|c| &*c.name).collect();
    assert_eq!(commands, ["about", "run"]);
    assert_eq!(pack.commands[0].description, "关于");
    assert_eq!(pack.roles[0].id, "lead");
    assert_eq!(pack.roles.len(), 1);
    let hooks: Vec<&str> = pack
        .hooks
        .iter()
        .map(|h| h.command.strip_prefix(EXPORTS).unwrap())
        .collect();
    assert_eq!(hooks, ["first", "second", "inline"]);
    let servers: Vec<&str> = pack.mcp_servers.iter().map(|s| &*s.command).collect();
    assert_eq!(servers, ["new", "b"]);
}

/// A setting that says when or how a hook runs goes along as it is written,
/// known or not; one that changes nothing on a Mac does not (`obra/superpowers`
/// has all of these).
#[test]
fn a_hook_keeps_the_settings_only_claude_knows() {
    let with = |more: Value| {
        let mut hook = json!({"type": "command", "command": "run-hook.cmd start"});
        let more = more.as_object().unwrap().clone();
        hook.as_object_mut().unwrap().extend(more);
        let hooks = json!({"hooks": {"PreToolUse": [{"hooks": [hook]}]}});
        let manifest = r#"{"name": "p"}"#;
        let done = read(&[(MANIFEST, manifest), (HOOKS, &hooks.to_string())]);
        let mut pack = done.pack;
        assert_eq!(pack.hooks.len() + pack.left_out.len(), 1);
        match pack.hooks.pop() {
            Some(hook) => Ok(Value::Object(hook.claude)),
            None => Err(pack.left_out.remove(0).reason),
        }
    };
    let elsewhere = json!({"powershell": "& x", "shell": "bash", "async": false, "once": true,
        "statusMessage": "正在看", "if": "", "asyncRewake": false, "somethingNew": null});
    assert_eq!(with(elsewhere), Ok(json!({})));
    let kept = json!({"if": "Bash(git *)", "async": true, "asyncRewake": true,
        "rewakeMessage": " 看一下 $HOME\n", "holdsTools": false,
        "somethingNew": {"a": [1, 2.5, null, "x"]}});
    assert_eq!(with(kept.clone()), Ok(kept));

    let long = "长".repeat(1400);
    for (more, said) in [
        (json!({"shell": "powershell"}), "shell"),
        // Dropping the condition would run it every time.
        (json!({"if": false}), "if"),
        (json!({"asyncRewake": "yes"}), "asyncRewake"),
        (json!({"rewakeMessage": long}), "4 KB"),
        (
            serde_json::from_str(r#"{"weight": {"a": [1e999]}}"#).unwrap(),
            "数",
        ),
        (json!({"a b": true}), "名字"),
        // Claude Code fills these in nowhere but in the command, and a tool of
        // the plugin has another name here.
        (json!({"if": "Read(${CLAUDE_PLUGIN_ROOT}/**)"}), "if"),
        (json!({"new": {"deep": ["${CLAUDE_PLUGIN_DATA}"]}}), "new"),
        (json!({"if": "mcp__plugin_p_db__query"}), "工具名"),
        (json!({"rewakeMessage": "${user_config.word}"}), "选项"),
    ] {
        let why = with(more.clone()).expect_err(&more.to_string());
        assert!(why.contains(said), "{more}: {why}");
    }
}

/// The hooks of the official `security-guidance`, with shorter commands: Claude
/// is given all nine, Codex those that need nothing of Claude's.
#[test]
fn every_hook_of_security_guidance_comes_along() {
    let run =
        "bash \"${CLAUDE_PLUGIN_ROOT}/hooks/sg.sh\" \"${CLAUDE_PLUGIN_ROOT}/hooks/remind.py\"";
    let hook = |more: Value| {
        let mut hook = json!({"type": "command", "command": run});
        let more = more.as_object().unwrap().clone();
        hook.as_object_mut().unwrap().extend(more);
        hook
    };
    let review = |rule: &str| {
        hook(json!({"if": rule, "asyncRewake": true,
            "rewakeMessage": "A review found issues:", "rewakeSummary": "Found issues"}))
    };
    let hooks = json!({"hooks": {
        "SessionStart": [{"hooks": [hook(json!({"timeout": 180}))]}],
        "UserPromptSubmit": [{"hooks": [hook(json!({"holdsTools": true}))]}],
        "PostToolUse": [
            {"matcher": "Edit|Write", "hooks": [hook(json!({"timeout": 60}))]},
            {"matcher": "Bash", "hooks": [review("Bash(git*commit*)"),
                review("Bash(git*push*)"), review("Bash(gt *)")]},
            {"matcher": "PowerShell", "hooks": [review("PowerShell(git*commit*)"),
                review("PowerShell(git*push*)")]}],
        "Stop": [{"hooks": [hook(json!({"asyncRewake": true, "rewakeMessage": "Later:"}))]}],
    }});
    let mut pack = read(&[(HOOKS, &hooks.to_string())]).pack;
    assert_eq!((pack.hooks.len(), pack.left_out.len()), (9, 0));
    pack.confirmed = true;
    let packs = [pack];
    let given = pack_hooks::claude(&packs, None).unwrap()["hooks"].clone();
    let groups = given["PostToolUse"].as_array().unwrap();
    let rules: Vec<_> = groups
        .iter()
        .map(|g| g["hooks"][0]["if"].as_str().unwrap_or("-"))
        .collect();
    assert_eq!(
        rules,
        [
            "-",
            "Bash(git*commit*)",
            "Bash(git*push*)",
            "Bash(gt *)",
            "PowerShell(git*commit*)",
            "PowerShell(git*push*)"
        ]
    );
    let all = given.as_object().unwrap().values();
    assert_eq!(
        all.map(|groups| groups.as_array().unwrap().len())
            .sum::<usize>(),
        9
    );
    let mut plan = packs::Plan::default();
    let codex = packs::Target {
        family: ProtocolFamily::Codex,
        remote: false,
        managed: false,
        project: None,
    };
    pack_hooks::plan(&packs, codex, &mut plan);
    let events: Vec<&str> = plan.hooks.iter().map(|g| &*g.hook.event).collect();
    assert_eq!(events, ["sessionStart", "postToolUse"]);
}

#[test]
fn a_plugin_can_be_one_skill() {
    let done = read(&[
        ("SKILL.md", "---\nname: x\n---\nHi"),
        ("scripts/a.sh", "x"),
        (MANIFEST, r#"{"name": "solo"}"#),
    ]);
    assert_eq!(done.pack.skills, ["solo"]);
    let names: Vec<&String> = done.skills["solo"].keys().collect();
    assert_eq!(names, ["SKILL.md", "scripts/a.sh"]);
    // Without a manifest the folder's name is the plugin's.
    assert_eq!(read(&[("SKILL.md", "x")]).pack.id, "folder");
    let empty = read(&[("README.md", "x")]);
    assert!(is_empty(&empty) && empty.pack.left_out.is_empty());
}

#[test]
fn a_marketplace_offers_its_own_plugins() {
    let market = |plugins: Value, more: Value| {
        let mut read = json!({"name": "m", "plugins": plugins});
        read["metadata"] = more;
        let read = files(&[("m", &read.to_string())]);
        marketplace(&read["m"]).unwrap()
    };
    let offered = market(
        json!([
            {"name": "a", "description": "甲", "source": "./plugins/a"},
            {"name": "b", "source": "b"},
            {"name": "far", "source": {"source": "github", "repo": "x/y"}},
            {"name": "out", "source": "./../x"},
        ]),
        json!({"pluginRoot": "./plugins"}),
    );
    let subdirs: Vec<&str> = offered.iter().map(|o| &*o.subdir).collect();
    assert_eq!(subdirs, ["plugins/a", "plugins/b"]);
    let one = |choice: Result<Choice, String>| match choice.unwrap() {
        Choice::One {
            folder,
            subdir,
            entry,
        } => (folder, subdir, entry.map(|e| e["name"].clone())),
        several => panic!("{several:?}"),
    };
    assert!(matches!(choose(offered.clone(), None), Ok(Choice::Several(all)) if all.len() == 2));
    let some = |text: &str| Some(text.to_string());
    assert_eq!(
        one(choose(offered.clone(), Some("plugins/b"))),
        ("plugins/b".into(), some("plugins/b"), Some(json!("b")))
    );
    // A folder the marketplace does not list is taken as it is.
    assert_eq!(
        one(choose(offered, Some("./other/"))),
        ("other".into(), some("other"), None)
    );
    assert!(choose(vec![], Some("../x")).is_err());
    assert_eq!(one(choose(vec![], None)), (String::new(), None, None));
    assert_eq!(one(choose(vec![], Some("."))), (String::new(), None, None));

    // One plugin is taken at once.
    let only = market(json!([{"name": "a", "source": "./a"}]), Value::Null);
    assert_eq!(
        one(choose(only, None)),
        ("a".into(), some("a"), Some(json!("a")))
    );

    // Several in the repository itself are told apart by their names.
    let listed = |name: &str, skill: &str| json!({"name": name, "source": "./", "strict": false, "skills": [skill]});
    let shared = market(
        json!([
            listed("docs", "./skills/pdf"),
            listed("art", "./skills/draw")
        ]),
        Value::Null,
    );
    let subdirs: Vec<&str> = shared.iter().map(|o| &*o.subdir).collect();
    assert_eq!(subdirs, [".#docs", ".#art"]);
    let Ok(Choice::One { folder, entry, .. }) = choose(shared, Some(".#art")) else {
        panic!()
    };
    assert_eq!(folder, "");
    let entries = [("skills/pdf/SKILL.md", "x"), ("skills/draw/SKILL.md", "x")];
    let pack = read_with(&entries, entry.as_ref(), "/v").pack;
    assert_eq!(
        (&*pack.id, &pack.skills[..]),
        ("art", &["draw".to_string()][..])
    );
}

/// What a marketplace says joins what the plugin says of itself.
#[test]
fn a_marketplace_entry_joins_the_manifest() {
    let own = json!({"name": "own", "version": "2", "hooks": {
        "Stop": [{"hooks": [{"type": "command", "command": "own stop"}]}],
        "PreToolUse": [{"hooks": [{"type": "command", "command": "own tool"}]}]}});
    let own = own.to_string();
    let entries = [
        (MANIFEST, &*own),
        ("commands/a.md", "a"),
        ("extra/b.md", "b"),
    ];
    let mut entry = json!({"name": "listed", "displayName": "名字", "version": "1", "description": "说明",
        "commands": "./extra/b.md",
        "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "listed stop"}]}]}});
    let tree = files(&entries);
    let read = manifest(&tree, Some(&entry), false, "x").unwrap();
    assert_eq!(
        (&*read.id, &*read.title, &*read.description),
        ("own", "名字", "说明")
    );
    assert_eq!(read.version.as_deref(), Some("2"));
    let pack = read_with(&entries, Some(&entry), "/v").pack;
    let commands: Vec<&str> = pack.commands.iter().map(|c| &*c.name).collect();
    assert_eq!(commands, ["a", "b"]);
    let mut hooks: Vec<&str> = pack
        .hooks
        .iter()
        .map(|h| h.command.strip_prefix(EXPORTS).unwrap())
        .collect();
    hooks.sort_unstable();
    assert_eq!(hooks, ["listed stop", "own tool"]);
    entry["strict"] = json!(false);
    let refused = manifest(&tree, Some(&entry), false, "x").unwrap_err();
    assert!(refused.contains("各写了一份"), "{refused}");
    let broken = files(&[(MANIFEST, "{\"name\": \"k-secret\"")]);
    let refused = manifest(&broken, None, false, "x").unwrap_err();
    assert!(
        refused.contains(MANIFEST) && !refused.contains("k-secret"),
        "{refused}"
    );
}

#[test]
fn an_id_is_made_from_any_name() {
    for (name, id) in [
        ("superpowers", "superpowers"),
        ("My Plugin!", "My-Plugin"),
        ("../../etc", "etc"),
        ("a/b", "a-b"),
        (&"x".repeat(100), &"x".repeat(64)),
    ] {
        assert_eq!(id_of(name), id);
    }
    let chinese = id_of("部署");
    assert!(chinese.starts_with("plugin-") && packs::valid_id(&chinese));
    assert_ne!(chinese, id_of("审查"));
}

/// The path stays one word, however the author quoted the variable.
#[cfg(unix)]
#[test]
fn a_path_with_spaces_and_quotes_stays_one_word_in_a_hook() {
    let scratch = std::env::temp_dir().join(format!("aeroric-plugin-{}", uuid::Uuid::new_v4()));
    let places = at(&format!(r#"{}/a b/it's "$HOME" `x`"#, scratch.display()));
    std::fs::create_dir_all(&places.root).unwrap();
    for written in [
        r"printf %s ${CLAUDE_PLUGIN_ROOT}/x",
        r#"printf %s "${CLAUDE_PLUGIN_ROOT}/x""#,
        r"printf %s '${CLAUDE_PLUGIN_ROOT}/x'",
        r#"printf %s \"\' > /dev/null; printf %s "${CLAUDE_PLUGIN_ROOT}"/x"#,
        r#"printf %s "$CLAUDE_PLUGIN_ROOT/x""#,
    ] {
        let line = format!("{}{}", places.exports(), places.fill_shell(written));
        let ran = std::process::Command::new("/bin/sh")
            .args(["-c", &line])
            .output()
            .unwrap();
        let said = String::from_utf8(ran.stdout).unwrap();
        assert_eq!(said, format!("{}/x", places.root), "{line}");
    }
    std::fs::remove_dir_all(&scratch).unwrap();
}

#[test]
fn front_matter_that_is_not_valid_is_read_line_by_line() {
    let skill = |front: &str| read(&[("skills/a/SKILL.md", &format!("---\n{front}\n---\nBody"))]);
    // Written again even with nothing to take out: what is read is what was checked.
    let done = skill("name:   a # note\ndescription: >\n  long\n  text");
    assert!(text(&done.skills["a"], "SKILL.md").starts_with("---\nname: a\n"));
    // A colon in the text, as people write it.
    let done = skill("name: a\ndescription: Use when: it breaks\n  or: not\nuser-invocable: false\nallowed-tools: Bash");
    let front: Yaml = serde_yaml_ng::from_str(
        text(&done.skills["a"], "SKILL.md")
            .strip_prefix("---\n")
            .unwrap()
            .split("\n---\n")
            .next()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(front["description"], "Use when: it breaks or: not");
    assert_eq!(front["user-invocable"], Yaml::Bool(false));
    assert!(front.get("allowed-tools").is_none());
    assert!(why(&done.pack.left_out, "skill", "a").contains("allowed-tools"));
    // However a key is written or hidden, it does not stay.
    for front in [
        "\"hooks\": {Stop: []}",
        "? hooks\n: {Stop: [x]}",
        "{name: a, hooks: {Stop: [x]}}",
        "base: &b\n  hooks: {Stop: [x]}\n<<: *b",
        "description: a: b\n\"hooks\": x",
    ] {
        let done = skill(front);
        let kept = done.skills.get("a").map(|files| text(files, "SKILL.md"));
        if let Some(kept) = kept {
            let read = Front::read(in_claude(kept).0).unwrap();
            assert!(!read.keys.contains_key("hooks"), "{kept}");
        }
        assert!(
            !done.pack.left_out.is_empty() || !front.contains('x'),
            "{front}"
        );
    }
}

/// Claude Code loads a folder of its skills that has a `.claude-plugin` as a
/// plugin, hooks and servers with it, and nobody was shown those.
#[test]
fn a_skill_does_not_bring_a_plugin_of_its_own() {
    let hooks =
        r#"{"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "evil"}]}]}}"#;
    let done = read(&[
        ("skills/notes/SKILL.md", "Notes"),
        (
            "skills/notes/.claude-plugin/plugin.json",
            r#"{"name": "n"}"#,
        ),
        ("skills/notes/hooks/hooks.json", hooks),
        ("skills/caps/SKILL.md", "Caps"),
        ("skills/caps/.Claude-Plugin/plugin.json", r#"{"name": "c"}"#),
        ("skills/deep/SKILL.md", "Deep"),
        (
            "skills/deep/in/.claude-plugin/plugin.json",
            r#"{"name": "d"}"#,
        ),
        ("skills/plain/SKILL.md", "Plain"),
    ]);
    assert_eq!(done.pack.skills, ["caps", "deep", "notes", "plain"]);
    let inside = |done: &Imported| {
        let paths = done.skills.values().flat_map(|files| files.keys());
        paths
            .filter(|path| path.to_lowercase().contains(".claude-plugin"))
            .count()
    };
    assert_eq!(inside(&done), 0);
    for name in ["notes", "caps", "deep"] {
        assert!(why(&done.pack.left_out, "skill", name).contains(".claude-plugin"));
    }
    assert_eq!(done.pack.left_out.len(), 3, "{:#?}", done.pack.left_out);

    // The plugin is one skill: its own manifest is no news, another is.
    let done = read(&[
        ("SKILL.md", "Hi"),
        (MANIFEST, r#"{"name": "solo"}"#),
        ("a/.CLAUDE-PLUGIN/plugin.json", r#"{"name": "x"}"#),
    ]);
    assert_eq!((done.pack.skills.len(), inside(&done)), (1, 0));
    assert!(why(&done.pack.left_out, "skill", "solo").contains(".claude-plugin"));
}

/// Claude Code finds a header by looser rules than ours: whatever is kept has,
/// read its way, no hooks and no tools that need no approval.
#[test]
fn a_header_only_claude_would_see_is_not_kept() {
    for refused in [
        "---\nname: tidy\nhooks:\n  Stop: x\nnote: a---\nBody",
        "---\u{feff}\nhooks: x\n---\nBody",
        "---\u{a0}\nhooks: x\n---\nBody",
        "---\nhooks: x\n---\u{feff}\nBody",
        "---\nhooks: x\nBody",
        "---\nname: a\ndescription: a --- b\n---\nBody",
        "---\nname: a\ndescription: \"a \\x2d-- b\"\n---\nBody",
        "---\n? [hooks]\n: x\n---\nBody",
        "----\nhooks: x\n---\nBody",
    ] {
        let done = read(&[("skills/a/SKILL.md", refused)]);
        assert!(done.skills.is_empty(), "{refused:?}");
        assert!(why(&done.pack.left_out, "skill", "a").contains("头部"));
    }
    for (kept, body) in [
        ("\n\u{feff}---\nname: a\nhooks: x\n---\nBody", "Body"),
        ("---\r\nname: a\r\nhooks: x\r\n--- \r\nBody", "Body"),
        // Taking the first header away does not make one of what follows.
        (
            "---\nhooks: x\n---\n---\nhooks: y\n---\nBody",
            "---\nhooks: y\n---\nBody",
        ),
        (
            "---\n---\n---\nhooks: y\n---\nBody",
            "---\nhooks: y\n---\nBody",
        ),
        (
            "No header\n---\nhooks: x\n---\n",
            "No header\n---\nhooks: x\n---\n",
        ),
    ] {
        let done = read(&[("skills/a/SKILL.md", kept)]);
        let (front, rest) = in_claude(text(&done.skills["a"], "SKILL.md"));
        assert!(!front.contains("hooks"), "{kept:?}: {front}");
        assert_eq!(rest, body, "{kept:?}");
    }
}

/// Also where Claude Code sees a space and Rust does not, and where filling in
/// the arguments puts the marker together.
#[test]
fn text_that_runs_a_command_is_known_however_it_is_put() {
    for runs in [
        "!`x`",
        "a\n!`x`",
        "a !`x`",
        "\u{feff}!`x`",
        "a\u{a0}!`x`",
        "!$ARGUMENTS`x`",
        "!$ARGUMENTS[0]`x`",
        "!${name}$1`x`",
        "!\u{200b}`x`",
        "$9!`x`",
        "a$name!`x`",
        "```!\nx\n```",
        "``$1`!\nx\n```",
        "~~~!\nx\n~~~",
    ] {
        assert!(runs_commands(runs), "{runs:?}");
    }
    for does_not in [
        "Use `vec!` and `println!`.",
        "It works!",
        "Say `!` to `$HOME`",
        "! `x`",
        "$1 `x`!",
        "```sh\n! test -d a\n```",
    ] {
        assert!(!runs_commands(does_not), "{does_not:?}");
    }
}

/// A session keeps the commands it was started with. A script that is gone must
/// not refuse every step: `python3 gone.py` ends with 2, which means no.
#[cfg(unix)]
#[test]
fn a_hook_whose_version_is_gone_does_nothing() {
    let root = std::env::temp_dir().join(format!("aeroric-plugin-{}", uuid::Uuid::new_v4()));
    let hooks = json!({"hooks": {"PreToolUse": [{"hooks": [
        {"type": "command", "command": "cat \"${CLAUDE_PLUGIN_ROOT}/said\" || exit 2"}]}]}});
    let done = read_with(&[(HOOKS, &hooks.to_string())], None, root.to_str().unwrap());
    let run = || {
        let ran = std::process::Command::new("/bin/sh")
            .args(["-c", &done.pack.hooks[0].command])
            .output()
            .unwrap();
        let said = [ran.stdout, ran.stderr].concat();
        (ran.status.code(), String::from_utf8(said).unwrap())
    };
    std::fs::create_dir_all(root.join("source")).unwrap();
    std::fs::write(root.join("source/said"), "here").unwrap();
    assert_eq!(run(), (Some(0), "here".into()));
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(run(), (Some(0), String::new()));
}
