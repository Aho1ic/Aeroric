//! All in temporary folders; the keys are made up.

use super::*;
use crate::context::MemorySecrets;

struct Scratch(PathBuf, MemorySecrets);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("aeroric-import-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("home/.codex")).unwrap();
        std::fs::create_dir_all(dir.join("project")).unwrap();
        Self(dir, MemorySecrets::default())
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
        add(&self.data(), &self.1, &self.homes(), source, &names).unwrap()
    }

    fn overview(&self) -> pack_store::Overview {
        let registered = ["p1".to_string()];
        let omp = Default::default();
        pack_store::overview(&self.data(), &self.1, &self.homes(), &registered, &omp)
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

fn at(folder: &Path) -> Source<'_> {
    Source::Project { id: "p1", folder }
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
    let listed = &scratch.overview().packs[0].pack;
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
    let read = scratch.preview(&at(&project)).unwrap();
    assert!(serde_json::to_string(&read).unwrap().len() < 10_000);
    let a = read.servers.iter().find(|s| s.name == "a").unwrap();
    assert_eq!(a.args[0].chars().count(), SHOWN_CHARS + 1);
    assert_eq!((a.args[1].as_str(), &a.problem), ("-y", &None));

    let many: Map<String, Value> = (0..20_000)
        .map(|n| (format!("s{n}"), serde_json::json!({"command": "x"})))
        .collect();
    let text = serde_json::json!({ "mcpServers": many }).to_string();
    scratch.write("project/.mcp.json", &text);
    let said = scratch.preview(&at(&project)).unwrap_err();
    assert!(
        said.contains(".mcp.json") && said.contains("太多"),
        "{said}"
    );
}

/// A server by URL is brought in from each shape it is written in; its header
/// values are masked for the page and go to the vault.
#[test]
fn a_server_by_url_is_brought_in() {
    let scratch = Scratch::new();
    let text = r#"{"mcpServers": {
        "plain": {"url": "https://a.dev/mcp"},
        "claude": {"type": "http", "url": "https://b.dev/mcp?room=2",
                   "headers": {"Authorization": "Bearer h-secret", "X-Team": "h-secret-2"}},
        "gemini": {"httpUrl": " https://c.dev/mcp ", "type": "Streamable-HTTP", "headers": {}},
        "windsurf": {"serverUrl": "http://localhost:3000/mcp", "headers": {"X-Port": 80}}}}"#;
    let source = Source::Text(text);
    let read = scratch.preview(&source).unwrap();
    let shown = serde_json::to_string(&read).unwrap();
    assert!(!shown.contains("h-secret"), "{shown}");
    let of = |name: &str| read.servers.iter().find(|s| s.name == name).unwrap();
    assert_eq!(
        of("claude").url.as_deref(),
        Some("https://b.dev/mcp?room=2")
    );
    assert_eq!(of("claude").headers["X-Team"], mcp::MASK);
    assert_eq!(of("windsurf").headers["X-Port"], mcp::MASK);
    let all = ["plain", "claude", "gemini", "windsurf"];
    assert!(all.iter().all(|name| problem(&read, name).is_empty()));
    assert_eq!(scratch.add(&source, &all).added, all);
    let claude = scratch.saved("claude");
    assert!(claude.confirmed && claude.projects.is_none());
    assert_eq!(claude.mcp_servers[0].headers["Authorization"], "");
    let url = |id: &str| scratch.saved(id).mcp_servers[0].url.clone().unwrap();
    assert_eq!(url("gemini"), "https://c.dev/mcp");
    assert_eq!(url("windsurf"), "http://localhost:3000/mcp");
    assert_eq!(scratch.1.keys().len(), 2);
    let test = pack_store::server_to_test(&scratch.data(), &scratch.1, "claude", "claude");
    assert_eq!(test.unwrap().headers["Authorization"], "Bearer h-secret");
}

/// Whatever is refused is shown without the key that may be in it.
#[test]
fn a_url_that_cannot_be_added_says_why() {
    let scratch = Scratch::new();
    let text = r#"{"mcpServers": {
        "sse": {"type": "sse", "url": "https://x.dev/sse"},
        "ws": {"type": "ws", "url": "wss://x.dev"},
        "stdio": {"type": "stdio", "url": "https://x.dev"},
        "nourl": {"type": "http"},
        "both": {"url": "https://x.dev", "command": "x"},
        "bearer": {"url": "https://x.dev", "bearer_token_env_var": "TOKEN"},
        "envheaders": {"url": "https://x.dev", "env_http_headers": {"X-Key": "TOKEN"}},
        "helper": {"url": "https://x.dev", "headersHelper": "print-headers"},
        "codexhelper": {"url": "https://x.dev", "http_headers_helper": "print-headers"},
        "oauth": {"url": "https://x.dev", "oauth": {"clientId": "a"}},
        "auth": {"url": "https://x.dev", "auth": "chatgpt"},
        "scopes": {"url": "https://x.dev", "scopes": ["a"]},
        "resource": {"url": "https://x.dev", "oauth_resource": "a"},
        "limited": {"url": "https://x.dev", "enabled_tools": ["a"]},
        "off": {"url": "https://x.dev", "enabled": false},
        "vars": {"url": "https://x.dev", "headers": {"X-Key": "${K:-h-secret}"}},
        "login": {"url": "https://me:h-secret@x.dev"},
        "param": {"url": "https://x.dev?api_key=h-secret"},
        "plain": {"url": "http://x.dev", "headers": {"X-Key": "h-secret"}},
        "line": {"url": "https://x.dev", "headers": {"Authorization: Bearer h-secret": ""}},
        "empty": {"url": "https://x.dev", "headers": {"X-Key": ""}},
        "masked": {"url": "https://x.dev", "headers": {"X-Key": "••••••••"}},
        "list": {"url": "https://x.dev", "headers": ["X-Key: h-secret"]},
        "twice": {"url": "https://x.dev", "headers": {"X-Key": "a"}, "http_headers": {"X-Key": "b"}},
        "number": {"url": 5}}}"#;
    let source = Source::Text(text);
    let read = scratch.preview(&source).unwrap();
    let shown = serde_json::to_string(&read).unwrap();
    assert!(!shown.contains("h-secret"), "{shown}");
    let reasons = [
        ("sse", "sse"),
        ("ws", "类型是 ws"),
        ("stdio", "类型是 stdio"),
        ("nourl", "没有写网址"),
        ("both", "只能留一个"),
        ("bearer", "bearer_token_env_var"),
        ("envheaders", "env_http_headers"),
        ("helper", "headersHelper"),
        ("codexhelper", "http_headers_helper"),
        ("oauth", "网页登录"),
        ("auth", "网页登录"),
        ("scopes", "网页登录"),
        ("resource", "网页登录"),
        ("limited", "丢掉这条限制"),
        ("off", "停用"),
        ("vars", "${变量}"),
        ("login", "请求头里"),
        ("param", "请求头里"),
        ("plain", "https"),
        ("line", "名字只能用"),
        ("empty", "没有写值"),
        ("masked", "打了码"),
        ("list", "headers"),
        ("twice", "同名的请求头"),
        ("number", "不是文字"),
    ];
    assert_eq!(read.servers.len(), reasons.len());
    for (name, why) in reasons {
        let said = problem(&read, name);
        assert!(said.contains(why), "{name}: {said}");
        let done = scratch.add(&source, &[name]);
        assert_eq!(done.failed[0].reason, said);
    }
    assert!(scratch.1.keys().is_empty());
}

/// What cannot be carried over as it is stays out, with why.
#[test]
fn what_cannot_be_added_says_why() {
    let scratch = Scratch::new();
    let taken = Source::Text(r#"{"taken": {"command": "x"}}"#);
    assert_eq!(scratch.add(&taken, &["taken"]).added, ["taken"]);
    let text = r#"{"mcpServers": {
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
    let codex = "model = \"x\"\n\n[mcp_servers.docs]\ncommand = \"npx\"\nargs = [\"-y\", \"docs mcp\"]\nstartup_timeout_sec = 20.0\n\n[mcp_servers.docs.env]\nDOCS_TOKEN = \"d-secret\"\n\n[mcp_servers.web]\nurl = \"https://x.dev\"\nhttp_headers = { X-Key = \"d-secret\" }\n\n[mcp_servers.login]\nurl = \"https://y.dev\"\nscopes = [\"a\"]\n";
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
    assert_eq!(names(&read), ["docs", "login", "web"]);
    assert!(!serde_json::to_string(&read).unwrap().contains("d-secret"));
    let done = scratch.add(&Source::Codex, &["docs", "web", "login"]);
    assert_eq!((done.added.len(), done.failed.len()), (2, 1));
    // The page says that the user's own Codex keeps its own.
    for pack in &scratch.overview().packs {
        if pack.pack.id == "mine" {
            continue;
        }
        for place in pack.places.iter().filter(|p| p.place.starts_with("Codex")) {
            assert_eq!(place.items[0].ready, place.place != "Codex");
        }
    }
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

/// A project's file is one others can change: its servers are for that project,
/// wait for the user to confirm where they come from, and are not tested before
/// that.
#[test]
fn a_projects_servers_wait_for_confirmation() {
    let scratch = Scratch::new();
    let project = scratch.0.join("project");
    let source = at(&project);
    assert!(scratch.preview(&source).is_err());
    let text = r#"{"mcpServers": {"db": {"command": "db-mcp"},
        "web": {"type": "http", "url": "https://x.dev", "headers": {"X-Key": "h-secret"}}}}"#;
    let file = scratch.write("project/.mcp.json", text);
    assert_eq!(scratch.add(&source, &["db", "web"]).added, ["db", "web"]);
    let web = scratch.saved("web");
    assert!(!web.confirmed && web.projects == Some(vec!["p1".into()]));
    assert_eq!(web.mcp_servers[0].headers["X-Key"], "");
    assert_eq!(scratch.1.keys().len(), 1);
    let pack = scratch.saved("db");
    assert!(!pack.confirmed && !packs::trusted(&pack));
    assert_eq!(pack.projects, Some(vec!["p1".to_string()]));
    assert_eq!(pack.source.origin, file.display().to_string());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);

    let test =
        |id: &str, name: &str| pack_store::server_to_test(&scratch.data(), &scratch.1, id, name);
    assert!(test("db", "db").unwrap_err().contains("还没有确认"));
    pack_store::set_confirmed(&scratch.data(), "db", true).unwrap();
    assert_eq!(test("db", "db").unwrap().command, "db-mcp");
    assert!(test("db", "other").unwrap_err().contains("没有服务器"));
    assert!(test("nope", "db").unwrap_err().contains("没有能力包"));
}
