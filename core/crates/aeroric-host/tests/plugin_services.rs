//! Installing a plugin over the authenticated socket: from a folder, and from a
//! repository on this Mac that an `ssh` of the test's leads to. The home is a
//! scratch one, and so are its Git settings.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use aeroric_protocol::envelope::Frame;
use serde_json::{json, Value};

mod host_harness;
use host_harness::Harness;

struct Rig {
    host: Harness,
}

impl Rig {
    async fn start(tag: &str) -> Self {
        let host = Harness::start(tag).await;
        let project = json!([{"id": "p", "name": "p", "path": host.home}]);
        std::fs::write(host.data_dir.join("projects.json"), project.to_string()).unwrap();
        Self { host }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.host.home.join(path)
    }

    fn write(&self, file: &str, text: impl ToString) {
        let path = self.at(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text.to_string()).unwrap();
    }

    /// The user's `ssh` runs `script`; its last argument is what the other
    /// machine is to run.
    fn ssh(&self, script: &str) {
        use std::os::unix::fs::PermissionsExt;
        self.write(
            "bin/ssh",
            format!("#!/bin/sh\nfor last; do :; done\n{script}\n"),
        );
        let ssh = self.at("bin/ssh");
        std::fs::set_permissions(&ssh, PermissionsExt::from_mode(0o755)).unwrap();
        let config = format!("[core]\n\tsshCommand = {}\n", ssh.display());
        self.write("home/.gitconfig", config);
    }

    fn git(&self, args: &[&str]) {
        let done = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.test"])
            .args(args)
            .current_dir(self.at("repo"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(done.success(), "git {args:?}");
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let (mut reader, mut writer) = self.host.connect().await;
        Harness::handshake(&mut reader, &mut writer, &self.host.token, "plugins-test").await;
        let request = Harness::request("1", method, params);
        match Harness::call(&mut reader, &mut writer, &request).await {
            Frame::Success(success) => Ok(success.result),
            Frame::Failure(failure) => Err(failure.error.message),
            other => panic!("{other:?}"),
        }
    }

    async fn install(&self, shown: &Value) -> Result<Value, String> {
        let params = json!({"previewId": shown["previewId"], "contentHash": shown["contentHash"],
                            "scope": {"kind": "projects", "ids": ["p"]}});
        self.call("plugins.install", params).await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_is_looked_at_installed_updated_and_taken_back() {
    let rig = Rig::start("plugins").await;
    let hooks = json!({"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [
        {"type": "command", "command": "check", "timeout": 5}]}]}});
    rig.write("tool/hooks/hooks.json", &hooks);
    rig.write("tool/skills/a/SKILL.md", "one");
    let source = json!({"kind": "folder", "path": rig.at("tool")});
    let shown = rig
        .call("plugins.preview", json!({"source": source, "runId": "r1"}))
        .await
        .unwrap();
    assert_eq!(shown["id"], "tool", "{shown}");
    assert_eq!(shown["skills"], json!(["a"]));
    let hook = &shown["hooks"][0];
    assert_eq!(
        (&hook["event"], &hook["matcher"], &hook["timeoutSecs"]),
        (&json!("preToolUse"), &json!("Bash"), &json!(5))
    );
    let pack = &rig.install(&shown).await.unwrap()["pack"];
    assert_eq!(pack["projects"], json!(["p"]));
    let first = pack["version"].clone();
    let listed = rig.call("packs.list", json!({})).await.unwrap();
    assert_eq!(listed["packs"][0]["trusted"], true, "{listed}");
    assert_eq!(listed["packs"][0]["pack"]["version"], first);

    rig.write("tool/run.sh", "x");
    let update = json!({"source": {"kind": "update", "id": "tool"}, "runId": "r2"});
    let shown = rig.call("plugins.preview", update.clone()).await.unwrap();
    assert_eq!(
        shown["changes"],
        json!({"added": ["文件 run.sh"], "removed": [], "changed": [], "files": 1, "needsConfirm": true})
    );
    let pack = &rig.install(&shown).await.unwrap()["pack"];
    assert_ne!(pack["version"], first);
    let listed = rig.call("packs.list", json!({})).await.unwrap();
    assert_eq!(listed["packs"][0]["previous"], first, "{listed}");
    let same = rig.call("plugins.preview", update).await.unwrap();
    assert_eq!(same["upToDate"], true);
    let back = rig.call("plugins.rollBack", json!({"id": "tool"})).await;
    assert_eq!(back.unwrap()["pack"]["version"], first);

    for (method, params) in [
        (
            "plugins.preview",
            json!({"source": {"kind": "npm"}, "runId": "r"}),
        ),
        ("plugins.preview", json!({"source": source})),
        ("plugins.install", json!({"previewId": "x"})),
        ("plugins.rollBack", json!({})),
        ("plugins.cancel", json!({})),
    ] {
        let said = rig.call(method, params).await.unwrap_err();
        assert!(said.contains("shape"), "{method}: {said}");
    }
}

fn gone(pid: &Path) -> bool {
    let pid: i32 = std::fs::read_to_string(pid)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    // SAFETY: signal 0 only asks whether the process exists.
    while unsafe { libc::kill(pid, 0) } == 0 {
        if Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_is_fetched_with_the_users_own_ssh_and_can_be_cancelled() {
    let rig = Rig::start("plugins-git").await;
    rig.write("repo/commands/go.md", "Go");
    rig.git(&["init", "--quiet"]);
    rig.git(&["add", "-A"]);
    rig.git(&["commit", "--quiet", "-m", "c"]);
    rig.ssh("exec sh -c \"$last\"");
    let url = format!("ssh://git@plugins.test{}", rig.at("repo").display());
    let look = |run: &str| json!({"source": {"kind": "git", "url": url}, "runId": run});
    let shown = rig.call("plugins.preview", look("r1")).await.unwrap();
    assert_eq!(shown["commands"], json!(["go"]), "{shown}");
    assert_eq!(shown["source"]["kind"], "git");
    assert_eq!(shown["source"]["revision"].as_str().unwrap().len(), 40);
    // Closed without installing: it is let go.
    let cancel = json!({"runId": "r1"});
    let cancelled = rig.call("plugins.cancel", cancel.clone()).await.unwrap();
    assert_eq!(cancelled, json!({"cancelled": true}));
    assert!(rig.install(&shown).await.unwrap_err().contains("过期"));
    let late = rig.call("plugins.cancel", cancel).await.unwrap();
    assert_eq!(late, json!({"cancelled": false}));

    let pid = rig.at("pid");
    rig.ssh(&format!("echo $$ > '{}'\nsleep 300", pid.display()));
    let stop = async {
        while !std::fs::read_to_string(&pid).is_ok_and(|text| text.ends_with('\n')) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let twice = rig.call("plugins.preview", look("r2")).await;
        assert!(twice.unwrap_err().contains("还没有结束"));
        rig.call("plugins.cancel", json!({"runId": "r2"})).await
    };
    let (shown, stopped) = tokio::join!(rig.call("plugins.preview", look("r2")), stop);
    assert_eq!(stopped.unwrap(), json!({"cancelled": true}));
    assert_eq!(shown.unwrap_err(), "已取消");
    assert!(gone(&pid));
    let refused = json!({"source": {"kind": "git", "url": "file:///x"}, "runId": "r3"});
    assert!(rig.call("plugins.preview", refused).await.is_err());
}
