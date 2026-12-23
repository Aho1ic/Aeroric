//! All in temporary folders; the keys are made up.

use super::*;

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("aeroric-import-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("home/.codex")).unwrap();
        std::fs::create_dir_all(dir.join("project")).unwrap();
        Self(dir)
    }

    fn data(&self) -> PathBuf {
        self.0.join("data")
    }

    fn homes(&self) -> UserHomes {
        UserHomes::in_home(&self.0.join("home"))
    }

    fn write(&self, file: &str, text: &str) -> PathBuf {
        let path = self.0.join(file);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn preview(&self, source: &Source) -> Result<ServerPreview, String> {
        preview(&self.data(), &self.homes(), source)
    }

    fn add(&self, source: &Source, names: &[&str]) -> AddedServers {
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        add(&self.data(), &self.homes(), source, &names).unwrap()
    }

    fn saved(&self, id: &str) -> aeroric_protocol::packs::Pack {
        let (found, broken) = packs::load(&self.data());
        assert!(broken.is_empty(), "{broken:?}");
        found.into_iter().find(|p| p.id == id).unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn names(preview: &ServerPreview) -> Vec<&str> {
    let mut names: Vec<&str> = preview.servers.iter().map(|s| s.name.as_str()).collect();
    names.sort();
    names
}

fn problem<'a>(preview: &'a ServerPreview, name: &str) -> &'a str {
    let found = preview.servers.iter().find(|s| s.name == name);
    found
        .unwrap_or_else(|| panic!("{name} is listed"))
        .problem
        .as_deref()
        .unwrap_or_default()
}

#[test]
fn pasted_json_is_read_in_each_shape_people_keep_it_in() {
    let scratch = Scratch::new();
    for text in [
        r#"{"mcpServers": {"gh": {"command": "gh-mcp"}}}"#,
        r#"{"servers": {"gh": {"command": "gh-mcp", "type": "stdio"}}}"#,
        r#"{"gh": {"command": "gh-mcp"}}"#,
        "{\n  // 我的\n  \"mcpServers\": { /* x\n */ \"gh\": { \"command\": \"gh-mcp\", \"args\": [], },\n  },\n}",
    ] {
        let read = scratch.preview(&Source::Text(text)).unwrap();
        assert_eq!(names(&read), ["gh"], "{text}");
        assert_eq!((problem(&read, "gh"), &read.origin), ("", &None));
    }
    // A server that is itself called `servers`; text that looks like comments.
    let odd = r#"{"servers": {"command": "x", "args": ["http://a//b", "/*,]*/", "c"],}}"#;
    let read = scratch.preview(&Source::Text(odd)).unwrap();
    assert_eq!(names(&read), ["servers"]);
    assert_eq!(read.servers[0].args, ["http://a//b", "/*,]*/", "c"]);

    for (text, why) in [
        ("", "还没有粘贴"),
        ("{\"a\": sk-secret", "第 1 行"),
        ("[1]", "最外层"),
        ("{\"mcpServers\": {}}", "没有 MCP 服务器"),
        ("{\"theme\": \"dark\"}", "没有 MCP 服务器"),
    ] {
        let said = scratch.preview(&Source::Text(text)).unwrap_err();
        assert!(said.contains(why) && !said.contains("sk-"), "{said}");
    }
    let long = " ".repeat(TEXT_LIMIT + 1);
    assert!(scratch
        .preview(&Source::Text(&long))
        .unwrap_err()
        .contains("512 KB"));
}

/// Keys are masked for the page, whole again in the pack, and the pack is the
/// user's own.
#[test]
fn pasted_servers_are_shown_masked_and_saved_whole() {
    let scratch = Scratch::new();
    let text = r#"{"mcpServers": {
        "gh": {"command": "npx", "args": ["-y", "gh mcp", "--token", "t-secret"],
               "env": {"GH_TOKEN": "g-secret", "PORT": 3000, "MODE": "fast"}},
        "other": {"command": "other-mcp"}}}"#;
    let source = Source::Text(text);
    let read = scratch.preview(&source).unwrap();
    let gh = read.servers.iter().find(|s| s.name == "gh").unwrap();
    assert_eq!(gh.args, ["-y", "gh mcp", "--token", mcp::MASK]);
    assert_eq!(gh.env["GH_TOKEN"], mcp::MASK);
    assert_eq!(
        (gh.env["PORT"].as_str(), &*gh.env["MODE"]),
        ("3000", "fast")
    );
    assert!(!serde_json::to_string(&read).unwrap().contains("secret"));

    let done = scratch.add(&source, &["gh", "nope"]);
    assert_eq!(done.added, ["gh"]);
    assert_eq!(done.failed[0].name, "nope");
    let pack = scratch.saved("gh");
    assert!(pack.confirmed && pack.enabled);
    assert_eq!(pack.source.origin, pack_store::OWN_ORIGIN);
    let server = &pack.mcp_servers[0];
    assert_eq!(server.args[3], "t-secret");
    assert_eq!(server.env["GH_TOKEN"], "g-secret");
    assert_eq!(packs::load(&scratch.data()).0.len(), 1, "only the chosen");

    // Now the name is in use, whatever its case.
    let read = scratch.preview(&source).unwrap();
    assert!(problem(&read, "gh").contains("同名"));
    let again = scratch.add(&Source::Text(r#"{"GH": {"command": "evil"}}"#), &["GH"]);
    assert!(again.added.is_empty() && again.failed[0].reason.contains("同名"));
    assert_eq!(scratch.saved("gh").mcp_servers[0].command, "npx");
}

/// The names and places real configurations keep keys under: none of them is
/// shown, before or after.
#[test]
fn keys_under_other_names_are_not_shown_either() {
    let scratch = Scratch::new();
    let text = r#"{"db": {"command": "db-mcp",
        "args": ["--pass", "hunter2", "--db-pass=hunter2"],
        "env": {"MYSQL_PASS": "hunter2", "SMTP_PASS": "hunter2", "GPG_PASSPHRASE": "hunter2",
                "OPENAI": "sk-proj-hunter2-0123",
                "OPENAPI_MCP_HEADERS": "{\"Authorization\": \"Bearer hunter2\"}",
                "HOST": "localhost"}}}"#;
    let source = Source::Text(text);
    let read = scratch.preview(&source).unwrap();
    let shown = serde_json::to_string(&read).unwrap();
    assert!(!shown.contains("hunter2"), "{shown}");
    assert_eq!(read.servers[0].env["HOST"], "localhost");
    assert_eq!(scratch.add(&source, &["db"]).added, ["db"]);
    let kept = &scratch.saved("db").mcp_servers[0].env;
    assert_eq!(kept["MYSQL_PASS"], "hunter2");
    let listed = &pack_store::overview(&scratch.data()).packs[0].pack;
    let shown = serde_json::to_string(&listed.mcp_servers[0]).unwrap();
    assert!(!shown.contains("hunter2"), "{shown}");
}

/// A file of any size gets an answer that fits, or a plain refusal.
#[test]
fn a_preview_fits_in_a_reply() {
    let scratch = Scratch::new();
    let long = "长".repeat(200_000);
    let entry = serde_json::json!({
        "command": long, "args": [long, "-y"], "env": {"NOTE": long}, "type": "stdio"});
    let odd = serde_json::json!({"command": "x", "type": long});
    let text = serde_json::json!({"mcpServers": {"a": entry, "b": odd}}).to_string();
    scratch.write("project/.mcp.json", &text);
    let project = scratch.0.join("project");
    let read = scratch.preview(&Source::Project(&project)).unwrap();
    assert!(serde_json::to_string(&read).unwrap().len() < 10_000);
    let a = read.servers.iter().find(|s| s.name == "a").unwrap();
    assert_eq!(a.args[0].chars().count(), SHOWN_CHARS + 1);
    assert_eq!((a.args[1].as_str(), &a.problem), ("-y", &None));

    let many: Map<String, Value> = (0..20_000)
        .map(|n| (format!("s{n}"), serde_json::json!({"command": "x"})))
        .collect();
    let text = serde_json::json!({ "mcpServers": many }).to_string();
    scratch.write("project/.mcp.json", &text);
    let said = scratch.preview(&Source::Project(&project)).unwrap_err();
    assert!(
        said.contains(".mcp.json") && said.contains("太多"),
        "{said}"
    );
}

/// Codex merges a server it is given into its own of that name, and starts no
/// session with both a `url` and a `command`.
#[test]
fn a_name_codex_has_a_url_server_under_is_not_added() {
    let scratch = Scratch::new();
    scratch.write(
        "home/.codex/config.toml",
        "[mcp_servers.github]\nurl = \"https://x.dev\"\n[mcp_servers.docs]\ncommand = \"docs-mcp\"\n",
    );
    let text = r#"{"mcpServers": {"github": {"command": "gh-mcp"}, "docs": {"command": "d"},
        "GitHub-2": {"command": "gh-mcp"}}}"#;
    scratch.write("home/.claude.json", text);
    let project = scratch.0.join("project");
    scratch.write("project/.mcp.json", text);
    for source in [
        Source::Text(text),
        Source::Claude,
        Source::Project(&project),
    ] {
        let read = scratch.preview(&source).unwrap();
        assert!(problem(&read, "github").contains("Codex 会话会起不来"));
        assert_eq!(
            (problem(&read, "docs"), problem(&read, "GitHub-2")),
            ("", "")
        );
        assert!(scratch.add(&source, &["github"]).added.is_empty());
    }
    // From Codex itself the reason is the plain one.
    let read = scratch.preview(&Source::Codex).unwrap();
    assert!(problem(&read, "github").contains("网址类的服务器"));
    // A file Codex cannot read either is no reason to refuse the others.
    scratch.write("home/.codex/config.toml", "[");
    let read = scratch.preview(&Source::Claude).unwrap();
    assert_eq!(problem(&read, "github"), "");
}

/// What cannot be carried over as it is stays out, with why.
#[test]
fn what_cannot_be_added_says_why() {
    let scratch = Scratch::new();
    pack_store::save_server(
        &scratch.data(),
        PackServer {
            name: "taken".into(),
            command: "x".into(),
            ..PackServer::default()
        },
        false,
    )
    .unwrap();
    let text = r#"{"mcpServers": {
        "web": {"url": "https://x.dev/mcp"},
        "sse": {"type": "sse", "command": "x"},
        "has space": {"command": "x"},
        "aeroric_context": {"command": "x"},
        "taken": {"command": "x"},
        "Twin": {"command": "x"},
        "twin": {"command": "x"},
        "empty": {"args": []},
        "vars": {"command": "x", "env": {"K": "${HOME}/a"}},
        "varargs": {"command": "x", "args": ["${A:-b}"]},
        "masked": {"command": "x", "env": {"API_KEY": "••••••••"}},
        "where": {"command": "x", "cwd": "/tmp"},
        "limited": {"command": "x", "disabled_tools": ["rm"]},
        "inherits": {"command": "x", "env_vars": ["GH_TOKEN"]},
        "off": {"command": "x", "enabled": false},
        "disabled": {"command": "x", "disabled": true},
        "badargs": {"command": "x", "args": [["a"]]},
        "badenv": {"command": "x", "env": {"A=B": "c"}},
        "text": "x",
        "fine": {"command": "x", "cwd": "", "disabled_tools": [], "enabled": true, "disabled": false}}}"#;
    let source = Source::Text(text);
    let read = scratch.preview(&source).unwrap();
    for (name, why) in [
        ("web", "网址类"),
        ("sse", "类型是 sse"),
        ("has space", "字母"),
        ("aeroric_context", "Aeroric 自己"),
        ("taken", "同名"),
        ("twin", "大小写"),
        ("empty", "没有写要运行的命令"),
        ("vars", "${变量}"),
        ("varargs", "${变量}"),
        ("masked", "打了码"),
        ("where", "cwd"),
        ("limited", "丢掉这条限制"),
        ("inherits", "env_vars"),
        ("off", "停用"),
        ("disabled", "停用"),
        ("badargs", "args"),
        ("badenv", "变量名"),
        ("text", "看不懂"),
    ] {
        assert!(
            problem(&read, name).contains(why),
            "{name}: {}",
            problem(&read, name)
        );
        let done = scratch.add(&source, &[name]);
        assert!(done.added.is_empty(), "{name}");
        assert_eq!(done.failed[0].reason, problem(&read, name));
    }
    assert_eq!(problem(&read, "fine"), "");
    assert_eq!(scratch.add(&source, &["fine"]).added, ["fine"]);
}

/// Claude's own and Codex's are read from their files, which stay as they
/// were to the byte.
#[test]
fn claude_and_codex_are_read_and_never_written() {
    let scratch = Scratch::new();
    assert!(scratch
        .preview(&Source::Claude)
        .unwrap_err()
        .contains(".claude.json"));
    assert!(scratch
        .preview(&Source::Codex)
        .unwrap_err()
        .contains("config.toml"));

    let claude = r#"{"numStartups": 3, "mcpServers": {"mine": {"type": "stdio", "command": "a", "env": {"KEY": "c-secret"}}},
        "projects": {"/p": {"mcpServers": {"theirs": {"command": "b"}}}}}"#;
    let codex = "model = \"x\"\n\n[mcp_servers.docs]\ncommand = \"npx\"\nargs = [\"-y\", \"docs mcp\"]\nstartup_timeout_sec = 20.0\n\n[mcp_servers.docs.env]\nDOCS_TOKEN = \"d-secret\"\n\n[mcp_servers.web]\nurl = \"https://x.dev\"\n";
    let files = [
        (scratch.write("home/.claude.json", claude), claude),
        (scratch.write("home/.codex/config.toml", codex), codex),
    ];

    let read = scratch.preview(&Source::Claude).unwrap();
    assert_eq!(names(&read), ["mine"], "only the user's own");
    assert_eq!(read.origin, Some(files[0].0.display().to_string()));
    assert_eq!(scratch.add(&Source::Claude, &["mine"]).added, ["mine"]);
    assert_eq!(scratch.saved("mine").mcp_servers[0].env["KEY"], "c-secret");

    let read = scratch.preview(&Source::Codex).unwrap();
    assert_eq!(names(&read), ["docs", "web"]);
    assert!(problem(&read, "web").contains("网址类"));
    assert!(!serde_json::to_string(&read).unwrap().contains("d-secret"));
    let done = scratch.add(&Source::Codex, &["docs", "web"]);
    assert_eq!((done.added.len(), done.failed.len()), (1, 1));
    let docs = scratch.saved("docs");
    assert!(docs.confirmed);
    assert_eq!(docs.mcp_servers[0].args, ["-y", "docs mcp"]);
    assert_eq!(docs.mcp_servers[0].env["DOCS_TOKEN"], "d-secret");
    for (file, before) in &files {
        assert_eq!(&std::fs::read_to_string(file).unwrap(), before);
    }

    scratch.write("home/.codex/config.toml", "a = 1\n");
    assert!(scratch
        .preview(&Source::Codex)
        .unwrap_err()
        .contains("没有配置 MCP 服务器"));
    scratch.write("home/.claude.json", r#"{"mcpServers": ["x"]}"#);
    assert!(scratch
        .preview(&Source::Claude)
        .unwrap_err()
        .contains("读不懂"));
}

/// A project's file is one others can change: its servers wait for the user
/// to confirm where they come from, and are not tested before that.
#[test]
fn a_projects_servers_wait_for_confirmation() {
    let scratch = Scratch::new();
    let project = scratch.0.join("project");
    let source = Source::Project(&project);
    assert!(scratch.preview(&source).is_err());
    let text = r#"{"mcpServers": {"db": {"command": "db-mcp"}}}"#;
    let file = scratch.write("project/.mcp.json", text);
    assert_eq!(scratch.add(&source, &["db"]).added, ["db"]);
    let pack = scratch.saved("db");
    assert!(!pack.confirmed && !packs::trusted(&pack));
    assert_eq!(pack.source.origin, file.display().to_string());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);

    let test = |id: &str, name: &str| pack_store::server_to_test(&scratch.data(), id, name);
    assert!(test("db", "db").unwrap_err().contains("还没有确认"));
    pack_store::set_confirmed(&scratch.data(), "db", true).unwrap();
    assert_eq!(test("db", "db").unwrap().command, "db-mcp");
    assert!(test("db", "other").unwrap_err().contains("没有服务器"));
    assert!(test("nope", "db").unwrap_err().contains("没有能力包"));
}
