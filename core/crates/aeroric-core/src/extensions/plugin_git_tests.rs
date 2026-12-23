#![cfg(unix)]

use super::*;

/// A folder of its own: a home, a repository, and an `ssh` that runs what the
/// other machine would, here.
pub struct Scratch(pub PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

impl Scratch {
    pub fn new() -> Self {
        let name = format!("aeroric-plugin-git-{}", uuid::Uuid::new_v4().simple());
        // Without the links of macOS, as Git prints it.
        let root = std::env::temp_dir().canonicalize().unwrap().join(name);
        std::fs::create_dir_all(root.join("home")).unwrap();
        let scratch = Self(root);
        scratch.git(&["init", "--quiet", "-b", "main", "repo"]);
        scratch.ssh("");
        scratch
    }

    fn at(&self, path: &str) -> PathBuf {
        self.0.join(path)
    }

    pub fn write(&self, path: &str, text: &str) {
        let file = self.at(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    /// `first` runs before each connection.
    pub fn ssh(&self, first: &str) {
        use std::os::unix::fs::PermissionsExt;
        let script = format!("#!/bin/sh\n{first}\nfor last; do :; done\nexec sh -c \"$last\"\n");
        self.write("bin/ssh", &script);
        std::fs::set_permissions(self.at("bin/ssh"), PermissionsExt::from_mode(0o755)).unwrap();
        let config = format!("[core]\n\tsshCommand = {}\n", self.at("bin/ssh").display());
        self.write("home/.gitconfig", &config);
    }

    fn also_in_config(&self, more: &str) {
        let config = std::fs::read_to_string(self.at("home/.gitconfig")).unwrap();
        self.write("home/.gitconfig", &format!("{config}{more}"));
    }

    fn git_with(&self, args: &[&str], input: &str) -> String {
        let dir = self.at("repo");
        let dir = if dir.exists() { dir } else { self.0.clone() };
        let mut child = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.test"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let done = child.wait_with_output().unwrap();
        assert!(done.status.success(), "git {args:?}");
        String::from_utf8(done.stdout).unwrap().trim().to_string()
    }

    pub fn git(&self, args: &[&str]) -> String {
        self.git_with(args, "")
    }

    /// All of the repository's folder as a new commit.
    pub fn commit(&self) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "--quiet", "--allow-empty", "-m", "c"]);
        self.git(&["rev-parse", "HEAD"])
    }

    pub fn network(&self) -> Network {
        Network::new(&self.at("home"), &[])
    }

    pub fn url(&self) -> String {
        format!("ssh://git@plugins.test{}", self.at("repo").display())
    }
}

/// Look `reference` up and read `folder` of it.
fn fetched(scratch: &Scratch, reference: Option<&str>, folder: &str) -> Result<Tree, String> {
    let network = scratch.network();
    let url = network.address(&scratch.url())?;
    let dir = scratch.at(&uuid::Uuid::new_v4().to_string());
    let talk = Talk::new(&network, &url, &dir, Arc::default())?;
    let tip = talk.tip(reference)?;
    talk.fetch(&tip)?.tree(folder)
}

fn text(tree: &Tree, path: &str) -> String {
    tree.files[path].text().unwrap().to_string()
}

#[test]
fn only_https_and_ssh_addresses_are_taken() {
    let network = Network::new(Path::new("/nonexistent"), &[]);
    let github = "https://github.com/obra/superpowers.git";
    for (written, address) in [
        ("obra/superpowers", github),
        (" obra/superpowers.git ", github),
        (github, github),
        (
            "https://git.example:8443/a/b",
            "https://git.example:8443/a/b",
        ),
        (
            "git@github.com:obra/superpowers.git",
            "git@github.com:obra/superpowers.git",
        ),
        ("ssh://git@host.example/a/b", "ssh://git@host.example/a/b"),
    ] {
        assert_eq!(network.address(written).as_deref(), Ok(address));
    }
    for written in [
        "",
        "-oProxyCommand=x",
        "--upload-pack=x",
        "ext::sh -c x",
        "ext::sh",
        "a@b::c",
        "file:///tmp/x",
        "/tmp/x",
        "./x",
        "../x",
        "~/x/y",
        "x",
        "a/b/c",
        "http://host.example/a/b",
        "git://host.example/a/b",
        "ftp://host.example/a",
        "https://",
        "https://host.example",
        "https://user:pass@host.example/a",
        "https://token@host.example/a",
        "https://host.example/a?token=abcdefgh",
        "https://host.example/a#b",
        "ssh://-oProxyCommand=x/a",
        "ssh://-ox@host.example/a",
        "ssh://git:pass@host.example/a",
        "git@-oProxyCommand=x:a",
        "-x@host:a",
        "git@host:-x",
        "git@host:",
        "a b/c",
        "obra/super\npowers",
    ] {
        let said = network.address(written);
        assert!(said.is_err(), "{written:?}: {said:?}");
        assert!(!said.unwrap_err().contains("pass"), "{written}");
    }
    for name in ["main", "v1.2.0", "feature/x", "dev-2"] {
        assert_eq!(check_reference(name), Ok(()));
    }
    for name in [
        "",
        "-x",
        "--upload-pack=x",
        "a b",
        "a..b",
        "a:b",
        "a^{}",
        "*",
        "/x",
        "a@{1}",
    ] {
        assert!(check_reference(name).is_err(), "{name}");
    }
}

#[test]
fn a_branch_a_tag_and_a_commit_are_fetched_as_they_were() {
    let scratch = Scratch::new();
    scratch.write("repo/a.md", "one");
    scratch.write("repo/plugins/x/run.sh", "x");
    let first = scratch.commit();
    scratch.git(&["tag", "-a", "v1", "-m", "first"]);
    scratch.git(&["branch", "next"]);
    scratch.write("repo/a.md", "two");
    scratch.commit();
    for (reference, says) in [
        (None, "two"),
        (Some("main"), "two"),
        (Some("next"), "one"),
        (Some("v1"), "one"),
        (Some(&*first), "one"),
    ] {
        let tree = fetched(&scratch, reference, "").unwrap();
        assert_eq!(text(&tree, "a.md"), says, "{reference:?}");
    }
    let tree = fetched(&scratch, None, "plugins/x").unwrap();
    assert_eq!(tree.files.keys().collect::<Vec<_>>(), ["run.sh"]);
    let said = fetched(&scratch, Some("none"), "").unwrap_err();
    assert!(said.contains("none"), "{said}");
    let said = fetched(&scratch, None, "plugins/y").unwrap_err();
    assert!(said.contains("plugins/y"), "{said}");
}

/// The user's filter, hooks and templates are theirs, and nothing of a stranger's
/// repository goes through them; their `ssh` is how it is reached.
#[test]
fn no_filter_or_hook_of_the_user_runs() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let mark = scratch.at("ran");
    let touch = format!("#!/bin/sh\ntouch '{}'\ncat\n", mark.display());
    for hook in [
        "evil",
        "hooks/reference-transaction",
        "hooks/post-checkout",
        "template/hooks/reference-transaction",
    ] {
        scratch.write(hook, &touch);
        std::fs::set_permissions(scratch.at(hook), PermissionsExt::from_mode(0o755)).unwrap();
    }
    let root = scratch.0.display();
    scratch.also_in_config(&format!(
        "\thooksPath = {root}/hooks\n[filter \"evil\"]\n\tsmudge = {root}/evil\n\trequired = true\n\
         [init]\n\ttemplateDir = {root}/template\n[safe]\n\tbareRepository = explicit\n"
    ));
    scratch.write("repo/.gitattributes", "* filter=evil\n");
    scratch.write("repo/a.md", "as stored");
    scratch.commit();
    let tree = fetched(&scratch, None, "").unwrap();
    assert_eq!(text(&tree, "a.md"), "as stored");
    assert!(!mark.exists());
}

/// Even when the user's settings lead an address elsewhere.
#[test]
fn a_local_path_is_never_fetched() {
    let scratch = Scratch::new();
    scratch.commit();
    scratch.also_in_config(&format!(
        "[url \"file://{}/\"]\n\tinsteadOf = https://plugins.test/\n",
        scratch.0.display()
    ));
    let mut network = scratch.network();
    let url = "https://plugins.test/repo";
    let look = |network: &Network, dir: &str| {
        let dir = scratch.at(dir);
        let talk = Talk::new(network, url, &dir, Arc::default()).unwrap();
        talk.tip(None)
    };
    assert_eq!(look(&network, "t1").unwrap_err(), ACCEPTED);
    // The refusal is the list's doing.
    network.protocols = "file";
    assert!(look(&network, "t2").is_ok());
}

#[test]
fn a_repository_cannot_lead_out_or_be_too_much() {
    let scratch = Scratch::new();
    scratch.write("repo/plugin/a.md", "a");
    std::os::unix::fs::symlink("a.md", scratch.at("repo/plugin/b.md")).unwrap();
    std::os::unix::fs::symlink("../../secret", scratch.at("repo/plugin/out")).unwrap();
    let commit = scratch.commit();
    assert!(fetched(&scratch, None, "plugin")
        .unwrap_err()
        .contains("外面"));

    scratch.git(&["rm", "--quiet", "plugin/out"]);
    let module = format!("160000,{commit},plugin/lib");
    scratch.git(&["update-index", "--add", "--cacheinfo", &module]);
    scratch.git(&["commit", "--quiet", "-m", "c"]);
    let tree = fetched(&scratch, None, "plugin").unwrap();
    assert_eq!(text(&tree, "b.md"), "a");
    assert_eq!(tree.left_out.len(), 1);
    assert_eq!(
        (&*tree.left_out[0].kind, &*tree.left_out[0].name),
        ("submodule", "lib")
    );

    let blob = scratch.git_with(&["hash-object", "-w", "--stdin"], "x");
    let point_main_at = |entries: &str| {
        let tree = scratch.git_with(&["mktree"], entries);
        let commit = scratch.git(&["commit-tree", &tree, "-m", "c"]);
        scratch.git(&["update-ref", "refs/heads/main", &commit]);
    };
    let many: String = (0..5001)
        .map(|n| format!("100644 blob {blob}\t{n}\n"))
        .collect();
    point_main_at(&many);
    assert!(fetched(&scratch, None, "").unwrap_err().contains("5000"));
    let tree = scratch.git_with(&["mktree"], &format!("100644 blob {blob}\tx\n"));
    point_main_at(&format!("040000 tree {tree}\t..\n"));
    assert!(fetched(&scratch, None, "").is_err());
}

/// A host that gives out no commit by its number is asked by name, and what
/// comes has to be the commit that was looked up.
#[test]
fn a_commit_that_cannot_be_asked_for_is_fetched_by_name() {
    let scratch = Scratch::new();
    scratch.write("repo/a.md", "a");
    scratch.commit();
    let count = scratch.at("count");
    let count = count.display();
    let second_fails = format!("echo x >> '{count}'\n[ $(wc -l < '{count}') = 2 ] && exit 1");
    scratch.ssh(&second_fails);
    let tree = fetched(&scratch, Some("main"), "").unwrap();
    assert_eq!(text(&tree, "a.md"), "a");

    std::fs::remove_file(scratch.at("count")).unwrap();
    let moved = format!(
        "{second_fails}\n[ $(wc -l < '{count}') = 3 ] && git -C '{}' -c user.name=t \
         -c user.email=t@example.test commit --quiet --allow-empty -m later >&2",
        scratch.at("repo").display()
    );
    scratch.ssh(&moved);
    let said = fetched(&scratch, Some("main"), "").unwrap_err();
    assert!(said.contains("新的提交"), "{said}");
}

fn is_gone(pid: &Path) -> bool {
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

#[test]
fn stopping_leaves_no_process() {
    let scratch = Scratch::new();
    scratch.commit();
    let root = scratch.0.display().to_string();
    scratch.ssh(&format!(
        "sleep 300 &\necho $! > '{root}/child'\necho $$ > '{root}/pid'\nsleep 300"
    ));
    let mut network = scratch.network();
    let url = scratch.url();
    let stop = Arc::new(AtomicBool::new(false));
    let (dir, pid) = (scratch.at("talk"), scratch.at("pid"));
    std::thread::scope(|threads| {
        let talk = Talk::new(&network, &url, &dir, Arc::clone(&stop)).unwrap();
        let asked = threads.spawn(move || talk.tip(None));
        while !std::fs::read_to_string(&pid).is_ok_and(|text| text.ends_with('\n')) {
            std::thread::sleep(Duration::from_millis(10));
        }
        stop.store(true, Ordering::SeqCst);
        assert_eq!(asked.join().unwrap().unwrap_err(), CANCELLED);
    });
    assert!(is_gone(&scratch.at("pid")) && is_gone(&scratch.at("child")));

    network.limit = Duration::from_secs(1);
    let talk = Talk::new(&network, &url, &dir, Arc::default()).unwrap();
    assert!(talk.tip(None).unwrap_err().contains("1 秒内"));
    assert!(is_gone(&scratch.at("pid")) && is_gone(&scratch.at("child")));
}
