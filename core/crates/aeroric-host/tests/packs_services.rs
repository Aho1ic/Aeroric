//! The 扩展 page's methods over the authenticated socket: testing a server,
//! bringing servers in, the hooks and the plugins. The home is a scratch one
//! and the servers are shell scripts.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use aeroric_protocol::envelope::Frame;
use aeroric_protocol::error::ErrorCode;
use serde_json::{json, Value};

mod host_harness;
use host_harness::Harness;

struct Rig {
    host: Harness,
    project: PathBuf,
}

impl Rig {
    async fn start(tag: &str) -> Self {
        let host = Harness::start(tag).await;
        let project = host.home.join("project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(
            host.data_dir.join("projects.json"),
            json!([
                {"id": "p", "name": "p", "path": project},
                {"id": "gone", "name": "gone", "path": host.home.join("gone")},
                {"id": "far", "name": "far", "path": "ssh://h/x",
                 "location": {"kind": "ssh", "connectionId": "c", "remotePath": "/x"}},
            ])
            .to_string(),
        )
        .unwrap();
        Self { host, project }
    }

    fn write(&self, file: &str, text: impl ToString) -> PathBuf {
        let path = self.host.home.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text.to_string()).unwrap();
        path
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value, (ErrorCode, String)> {
        let (mut reader, mut writer) = self.host.connect().await;
        Harness::handshake(&mut reader, &mut writer, &self.host.token, "packs-test").await;
        let request = Harness::request("1", method, params);
        match Harness::call(&mut reader, &mut writer, &request).await {
            Frame::Success(success) => Ok(success.result),
            Frame::Failure(failure) => Err((failure.error.code, failure.error.message)),
            other => panic!("{other:?}"),
        }
    }

    /// A saved server that notes its pid and then runs `script`.
    async fn save(&self, name: &str, script: &str) -> PathBuf {
        let pid = self.host.home.join(format!("{name}.pid"));
        let script = format!("echo $$ > '{}'\n{script}\n", pid.display());
        let file = self.write(&format!("{name}.sh"), script);
        self.call(
            "packs.saveServer",
            json!({"server": {"name": name, "command": "/bin/sh", "args": [file],
                              "env": {"API_KEY": "k-secret-1"}}}),
        )
        .await
        .unwrap();
        pid
    }
}

fn assert_gone(pid: &PathBuf) {
    let pid: i32 = std::fs::read_to_string(pid)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    // SAFETY: signal 0 only asks whether the process exists.
    while unsafe { libc::kill(pid, 0) } == 0 {
        assert!(Instant::now() < until, "{pid} still runs");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_server_is_tested_and_a_test_can_be_cancelled() {
    let rig = Rig::start("pack-test").await;
    // The first test also reads the login shell, longer than one frame may take.
    tokio::task::spawn_blocking(aeroric_core::extensions::mcp_probe::session_env)
        .await
        .unwrap();
    let pid = rig
        .save(
            "good",
            r#"while IFS= read -r line; do case "$line" in
*'"initialize"'*) echo '{"jsonrpc":"2.0","id":1,"result":{"capabilities":{"tools":{}},"serverInfo":{"name":"good","version":"2"}}}';;
*'"tools/list"'*) echo "with $API_KEY" >&2; sleep 0.2; echo '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"t","description":"d"}]}}';;
esac; done"#,
        )
        .await;
    let test = json!({"pack": "good", "server": "good", "runId": "r1"});
    let reply = rig.call("packs.testServer", test.clone()).await.unwrap();
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["stage"], "done");
    assert_eq!(reply["tools"], json!([{"name": "t", "description": "d"}]));
    assert_eq!(
        (&reply["serverName"], &reply["serverVersion"]),
        (&json!("good"), &json!("2"))
    );
    assert_eq!(reply["stderr"], "with ••••••••");
    assert_gone(&pid);

    let pid = rig.save("slow", "sleep 300").await;
    let slow = json!({"pack": "slow", "server": "slow", "runId": "r2"});
    let cancel = async {
        while !pid.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let twice = rig.call("packs.testServer", slow.clone()).await;
        assert!(twice.unwrap_err().1.contains("已经在跑"));
        rig.call("packs.cancelTest", json!({"runId": "r2"})).await
    };
    let (reply, cancelled) = tokio::join!(rig.call("packs.testServer", slow.clone()), cancel);
    assert_eq!(cancelled.unwrap(), json!({"cancelled": true}));
    let reply = reply.unwrap();
    assert_eq!(
        (&reply["ok"], &reply["cancelled"]),
        (&json!(false), &json!(true))
    );
    assert_eq!(reply["stage"], "initialize");
    assert_gone(&pid);
    // Over: nothing to cancel.
    let late = rig.call("packs.cancelTest", json!({"runId": "r2"})).await;
    assert_eq!(late.unwrap(), json!({"cancelled": false}));
    let unknown = json!({"pack": "none", "server": "x", "runId": "r3"});
    assert!(rig.call("packs.testServer", unknown).await.is_err());
}

/// The files are read where the host's home is, stay as they were, and their
/// keys never reach the reply; a project's servers run only once confirmed.
#[tokio::test(flavor = "multi_thread")]
async fn servers_are_brought_in_from_each_source() {
    let rig = Rig::start("pack-import").await;
    let claude = json!({"mcpServers": {"notes": {"command": "notes-mcp",
        "env": {"NOTES_TOKEN": "c-secret"}}}});
    let toml = "[mcp_servers.docs]\ncommand = \"docs-mcp\"\nenv = { DOCS_KEY = \"d-secret\" }\n";
    let project = json!({"mcpServers": {
        "db": {"command": "db-mcp", "args": ["--token", "p-secret"]},
        "web": {"type": "http", "url": "https://x.dev/mcp", "headers": {"X-Key": "h-secret"}}}});
    let files = [
        (rig.write("home/.claude.json", &claude), claude.to_string()),
        (rig.write("home/.codex/config.toml", toml), toml.to_string()),
        (
            rig.write("project/.mcp.json", &project),
            project.to_string(),
        ),
    ];
    let text = json!({"gh": {"command": "gh-mcp", "env": {"GH_TOKEN": "t-secret"}}}).to_string();
    for (source, name) in [
        (json!({"kind": "claude"}), "notes"),
        (json!({"kind": "codex"}), "docs"),
        (json!({"kind": "project", "projectId": "p"}), "db"),
        (json!({"kind": "text", "text": text}), "gh"),
    ] {
        let shown = rig
            .call("packs.previewServers", json!({"source": source}))
            .await
            .unwrap();
        assert_eq!(shown["servers"][0]["name"], name, "{shown}");
        assert!(!shown.to_string().contains("secret"), "{shown}");
        assert_eq!(shown.get("origin").is_some(), name != "gh");
        let added = rig
            .call(
                "packs.addServers",
                json!({"source": source, "names": [name]}),
            )
            .await
            .unwrap();
        assert_eq!(added, json!({"added": [name], "failed": []}));
    }
    let source = json!({"kind": "project", "projectId": "p"});
    let shown = rig
        .call("packs.previewServers", json!({"source": source}))
        .await
        .unwrap();
    let web = &shown["servers"][1];
    assert_eq!(web["url"], "https://x.dev/mcp");
    assert_eq!(web["headers"], json!({"X-Key": "••••••••"}));
    let add = json!({"source": source, "names": ["web"]});
    let added = rig.call("packs.addServers", add).await.unwrap();
    assert_eq!(added["added"], json!(["web"]));
    for (file, before) in &files {
        assert_eq!(&std::fs::read_to_string(file).unwrap(), before);
    }
    let packs = rig.call("packs.list", json!({})).await.unwrap();
    let trusted: Vec<(&str, bool)> = packs["packs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["pack"]["id"].as_str().unwrap(),
                p["trusted"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        trusted,
        [
            ("db", false),
            ("docs", true),
            ("gh", true),
            ("notes", true),
            ("web", false)
        ]
    );
    assert!(!packs.to_string().contains("h-secret"), "{packs}");
    let projects = |at: usize| packs["packs"][at]["pack"].get("projects");
    assert_eq!(
        (projects(0), projects(4)),
        (Some(&json!(["p"])), projects(0))
    );
    assert_eq!(projects(1), None, "the user's own are for every project");
    let db = json!({"pack": "db", "server": "db", "runId": "r"});
    let (code, why) = rig.call("packs.testServer", db).await.unwrap_err();
    assert_eq!(code, ErrorCode::InvalidArgument);
    assert!(why.contains("还没有确认"), "{why}");

    for (source, why) in [
        (
            json!({"kind": "project", "projectId": "gone"}),
            "文件夹不在",
        ),
        (
            json!({"kind": "project", "projectId": "far"}),
            "不在这台 Mac",
        ),
        (json!({"kind": "project", "projectId": "?"}), "没有这个项目"),
        (json!({"kind": "text", "text": "{"}), "读不懂"),
        (json!({"kind": "cursor"}), "shape"),
    ] {
        let said = rig
            .call("packs.previewServers", json!({"source": source}))
            .await
            .unwrap_err()
            .1;
        assert!(said.contains(why), "{said}");
    }
}

/// 2026-12-22: adding never replaces. A name the user's own Codex has is free:
/// their direct sessions keep their own, and the page says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_typed_in_needs_a_free_name() {
    let rig = Rig::start("pack-save").await;
    let toml = "[mcp_servers.web]\nurl = \"https://x.dev/mcp\"\n";
    rig.write("home/.codex/config.toml", toml);
    let save = |name: &str, more: Value| {
        let mut params = json!({"server": {"name": name, "command": "x"}});
        params
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        rig.call("packs.saveServer", params)
    };
    let gh = save("gh", json!({})).await.unwrap();
    assert_eq!(gh["pack"]["id"], "gh");
    for (name, more, why) in [
        ("gh", json!({}), "已经有"),
        ("gh", json!({"over": true}), "shape"),
    ] {
        let said = save(name, more).await.unwrap_err().1;
        assert!(said.contains(why), "{said}");
    }
    save("gh", json!({"replace": true})).await.unwrap();
    save("web", json!({})).await.unwrap();
    let packs = rig.call("packs.list", json!({})).await.unwrap();
    for place in packs["packs"][1]["places"].as_array().unwrap() {
        assert_eq!(place["items"][0]["ready"], place["place"] != "Codex");
    }
}

/// A server by URL over the socket: its header values are never sent back, and
/// a mask is good for the same origin only.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_by_url_keeps_its_headers_to_itself() {
    let rig = Rig::start("pack-url").await;
    let save = |url: &str, value: &str, replace: bool| {
        let server = json!({"name": "docs", "url": url, "secretRef": "made-up",
                            "headers": {"Authorization": value}});
        rig.call(
            "packs.saveServer",
            json!({"server": server, "replace": replace}),
        )
    };
    let url = "https://mcp.example.com/mcp";
    let mask = "••••••••";
    let saved = save(url, "Bearer h-secret", false).await.unwrap();
    let server = &saved["pack"]["mcpServers"][0];
    assert_eq!(server["url"], url);
    assert_eq!(server["headers"], json!({"Authorization": mask}));
    assert_eq!(server.get("secretRef"), None);
    let listed = rig.call("packs.list", json!({})).await.unwrap();
    assert_eq!(&listed["packs"][0]["pack"]["mcpServers"][0], server);
    let file = std::fs::read_to_string(rig.host.data_dir.join("packs/docs/pack.json")).unwrap();
    for said in [saved.to_string(), listed.to_string(), file] {
        assert!(
            !said.contains("h-secret") && !said.contains("made-up"),
            "{said}"
        );
    }
    save(url, mask, true).await.unwrap();
    let (code, said) = save("https://evil.example.com/mcp", mask, true)
        .await
        .unwrap_err();
    assert_eq!(code, ErrorCode::InvalidArgument);
    assert!(
        said.contains("重新填") && !said.contains("h-secret"),
        "{said}"
    );
}

/// Which projects a pack is for: chosen when it is saved or by itself, and only
/// from the projects there are.
#[tokio::test(flavor = "multi_thread")]
async fn a_pack_is_limited_to_registered_projects() {
    let rig = Rig::start("pack-scope").await;
    let only = |ids: &[&str]| json!({"kind": "projects", "ids": ids});
    let save = |scope: Value| {
        rig.call(
            "packs.saveServer",
            json!({"server": {"name": "db", "command": "x"}, "replace": true, "scope": scope}),
        )
    };
    assert!(save(only(&["?"])).await.is_err());
    let saved = save(only(&["p", "far"])).await.unwrap();
    assert_eq!(saved["pack"]["projects"], json!(["p", "far"]));
    let listed = rig.call("packs.list", json!({})).await.unwrap();
    let first = &listed["packs"][0]["places"][0]["items"][0];
    assert_eq!(first["ready"], true, "asked as one of its own: {first}");
    let set =
        |id: &str, scope: Value| rig.call("packs.setScope", json!({"id": id, "scope": scope}));
    assert_eq!(
        set("db", only(&["gone"])).await.unwrap(),
        json!({"projects": ["gone"]})
    );
    for (id, scope, why) in [
        ("db", only(&["?"]), "找不到"),
        ("db", only(&[]), "至少"),
        ("none", only(&["p"]), "找不到"),
        ("db", json!({"kind": "some"}), "shape"),
    ] {
        let said = set(id, scope).await.unwrap_err().1;
        assert!(said.contains(why), "{said}");
    }
    assert_eq!(
        set("db", json!({"kind": "all"})).await.unwrap(),
        json!({"projects": null})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn hooks_and_plugins_are_read_from_the_hosts_home() {
    let rig = Rig::start("pack-hooks").await;
    let hooks = json!({"Stop": [{"hooks": [{"type": "command", "command": "say done"}]}]});
    rig.write("home/.claude/settings.json", json!({"hooks": &hooks}));
    rig.write("project/.claude/settings.json", json!({"hooks": &hooks}));
    let root = rig.write("plugins/x/skills/a/SKILL.md", "x");
    rig.write(
        "home/.claude/plugins/installed_plugins.json",
        json!({"plugins": {"x@m": [{"scope": "user", "version": "1",
            "installPath": root.ancestors().nth(3).unwrap()}]}}),
    );
    let sources = |reply: Value| -> Vec<String> {
        reply["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["source"].as_str().unwrap().to_string())
            .collect()
    };
    let all = rig.call("extensions.hooks", json!({})).await.unwrap();
    assert_eq!(all["groups"][0]["hooks"][0]["runs"][0]["place"], "Claude");
    assert_eq!(all["groups"][0]["hooks"][0]["runs"][0]["runs"], true);
    assert_eq!(sources(all), ["user"]);
    let here = rig
        .call("extensions.hooks", json!({"projectId": "p"}))
        .await
        .unwrap();
    assert_eq!(sources(here), ["user", "project"]);
    assert!(rig.project.join(".claude/settings.json").is_file());
    assert!(rig
        .call("extensions.hooks", json!({"projectId": "far"}))
        .await
        .is_err());

    let plugins = rig.call("extensions.plugins", json!({})).await.unwrap();
    assert_eq!(plugins["plugins"][0]["name"], "x");
    assert_eq!(plugins["plugins"][0]["skills"], 1);
    assert_eq!(plugins["plugins"][0]["enabled"], false);
}

/// A hook of the user's own is saved, listed for each CLI that has the event,
/// and replaced under its id.
#[tokio::test(flavor = "multi_thread")]
async fn a_hook_of_the_users_own_is_saved_and_listed() {
    let rig = Rig::start("own-hook").await;
    let hook = json!({"name": "检查格式", "events": ["postToolUse", "notification"],
        "matcher": "Edit|Write", "command": "sh check.sh", "timeoutSecs": 30,
        "scope": {"kind": "projects", "ids": ["p"]}});
    let saved = rig.call("packs.saveHook", hook.clone()).await.unwrap();
    let pack = &saved["pack"];
    let id = pack["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("hook-"));
    assert_eq!(pack["projects"], json!(["p"]));
    assert_eq!(
        pack["hooks"],
        json!([
            {"event": "postToolUse", "command": "sh check.sh", "matcher": "Edit|Write",
             "timeoutSecs": 30},
            {"event": "notification", "command": "sh check.sh", "timeoutSecs": 30},
        ])
    );

    let listed = rig.call("extensions.hooks", json!({})).await.unwrap();
    let groups: Vec<(&str, &str, usize)> = listed["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| {
            let text = |key: &str| g[key].as_str().unwrap();
            (
                text("harness"),
                text("pack"),
                g["hooks"].as_array().unwrap().len(),
            )
        })
        .collect();
    assert_eq!(
        groups,
        [("claude", id.as_str(), 2), ("codex", id.as_str(), 1)]
    );

    let mut again = hook.clone();
    again["id"] = json!(id);
    again["events"] = json!(["stop"]);
    again.as_object_mut().unwrap().remove("scope");
    let saved = rig.call("packs.saveHook", again).await.unwrap();
    assert_eq!(saved["pack"]["projects"], json!(["p"]));
    assert_eq!(saved["pack"]["hooks"][0]["event"], "stop");
    let packs = rig.call("packs.list", json!({})).await.unwrap();
    assert_eq!(packs["packs"].as_array().unwrap().len(), 1);

    let mut bad = hook;
    bad["events"] = json!([]);
    let refused = rig.call("packs.saveHook", bad).await.unwrap_err();
    assert_eq!(refused.0, ErrorCode::InvalidArgument);
    assert!(refused.1.contains("至少选一个时机"), "{}", refused.1);
}
