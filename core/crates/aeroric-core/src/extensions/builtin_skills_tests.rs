//! All in temporary folders; nothing touches the real home or a real project.

use super::*;

fn temp() -> PathBuf {
    let dir = std::env::temp_dir()
        .join("aeroric-builtin-skills-tests")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// [`super::mount`] for a user with no skills of their own.
fn mount(
    data: &Path,
    harness: &str,
    project: Option<&str>,
    cwd: Option<&Path>,
    mount: Mount,
) -> Result<Option<PathBuf>, String> {
    mount_for(None, data, harness, project, cwd, mount)
}

fn git_init(dir: &Path) {
    let ok = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir)
        .status()
        .unwrap()
        .success();
    assert!(ok);
}

#[test]
fn the_catalog_lists_all_28_skills_and_each_has_a_skill_md() {
    let skills = catalog();
    assert_eq!(skills.len(), 28);
    assert_eq!(skills.iter().filter(|s| s.group == "develop").count(), 15);
    assert_eq!(skills.iter().filter(|s| s.group == "science").count(), 13);
    let data = temp();
    let root = materialize(&data).unwrap();
    for skill in &skills {
        assert!(
            skill_dir(&root, skill).join("SKILL.md").is_file(),
            "{}",
            skill.id
        );
        assert!(
            !skill.title.is_empty() && !skill.detail.is_empty(),
            "{}",
            skill.id
        );
    }
    assert!(root.join("develop/NOTICE.md").is_file());
    assert!(root.join("science/NOTICE.md").is_file());
}

#[cfg(unix)]
#[test]
fn materializing_keeps_scripts_executable_and_is_done_once() {
    use std::os::unix::fs::PermissionsExt;
    let data = temp();
    let root = materialize(&data).unwrap();
    let script = root.join("develop/systematic-debugging/find-polluter.sh");
    assert!(std::fs::metadata(&script).unwrap().permissions().mode() & 0o111 != 0);
    std::fs::write(root.join("develop/brainstorming/SKILL.md"), "touched").unwrap();
    assert_eq!(materialize(&data).unwrap(), root);
    assert_eq!(
        std::fs::read_to_string(root.join("develop/brainstorming/SKILL.md")).unwrap(),
        "touched"
    );
}

#[test]
fn turned_off_and_shadowed_skills_are_not_offered() {
    let data = temp();
    let mut settings = SkillSettings::default();
    settings.disabled.insert("peer-review".into());
    save_settings(&data, &settings).unwrap();
    let user: BTreeSet<String> = ["brainstorming".to_string()].into();
    let ids: Vec<String> = offered(&data, &user).into_iter().map(|s| s.id).collect();
    assert_eq!(ids.len(), 26);
    assert!(!ids.contains(&"peer-review".to_string()));
    assert!(!ids.contains(&"brainstorming".to_string()));
}

#[cfg(unix)]
#[test]
fn the_users_own_skills_are_found_but_aeroric_copies_and_links_are_not() {
    let home = temp();
    let user = home.join(".codex/skills/brainstorming");
    std::fs::create_dir_all(&user).unwrap();
    std::fs::write(user.join("SKILL.md"), "mine").unwrap();
    let cwd = temp();
    let copy = cwd.join(".agents/skills/tdd-copy");
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::write(copy.join("SKILL.md"), "x").unwrap();
    std::fs::write(copy.join(MARKER), "v").unwrap();
    let names = user_skill_names(&user_skill_dirs("codex", Some(&cwd), Some(&home)));
    assert_eq!(names, ["brainstorming".to_string()].into());
}

#[cfg(unix)]
#[test]
fn linking_adds_and_prunes_only_aerorics_links() {
    let data = temp();
    let root = materialize(&data).unwrap();
    let home = temp().join("skills");
    std::fs::create_dir_all(home.join("my-own")).unwrap();
    let all = catalog();
    link_into(&home, &root, &all).unwrap();
    assert_eq!(
        std::fs::read_link(home.join("brainstorming")).unwrap(),
        skill_dir(&root, &all[0])
    );
    link_into(&home, &root, &all[..3]).unwrap();
    assert!(home.join("writing-plans").exists());
    assert!(
        std::fs::symlink_metadata(home.join("peer-review")).is_err(),
        "not wanted any more"
    );
    assert!(home.join("my-own").is_dir(), "the user's folder stays");
}

#[cfg(unix)]
#[test]
fn a_claude_plugin_names_itself_aeroric() {
    let data = temp();
    let root = materialize(&data).unwrap();
    let dir = claude_plugin(&data, &root, &catalog()[..2]).unwrap();
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join(".claude-plugin/plugin.json")).unwrap())
            .unwrap();
    assert_eq!(manifest["name"], "aeroric");
    assert!(dir.join("skills/brainstorming/SKILL.md").is_file());
    assert_ne!(dir, claude_plugin(&data, &root, &catalog()[..3]).unwrap());
}

#[test]
fn project_copies_are_marked_updated_removed_and_kept_out_of_git() {
    let data = temp();
    let root = materialize(&data).unwrap();
    let cwd = temp();
    git_init(&cwd);
    let mine = cwd.join(".agents/skills/writing-plans");
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::write(mine.join("SKILL.md"), "the user's").unwrap();
    let all = catalog();
    let removed = std::sync::Mutex::new(Vec::new());
    let remove = |path: &Path| {
        removed.lock().unwrap().push(path.to_path_buf());
        std::fs::remove_dir_all(path).map_err(|e| e.to_string())
    };
    sync_project(&cwd, &root, &all[..3], &remove).unwrap();
    assert!(cwd.join(".agents/skills/brainstorming/SKILL.md").is_file());
    assert_eq!(
        std::fs::read_to_string(mine.join("SKILL.md")).unwrap(),
        "the user's"
    );
    assert_eq!(project_copies(&cwd).len(), 2);
    let status = std::process::Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=all"])
        .current_dir(&cwd)
        .output()
        .unwrap();
    let status = String::from_utf8_lossy(&status.stdout);
    assert!(!status.contains("brainstorming"), "{status}");
    assert!(
        status.contains("writing-plans"),
        "the user's own skill is not hidden: {status}"
    );
    // Outdated copy is replaced; a turned-off one goes to `remove`.
    std::fs::write(cwd.join(".agents/skills/brainstorming").join(MARKER), "old").unwrap();
    sync_project(&cwd, &root, &all[..1], &remove).unwrap();
    assert_eq!(
        std::fs::read_to_string(cwd.join(".agents/skills/brainstorming").join(MARKER)).unwrap(),
        content_hash()
    );
    assert_eq!(removed.lock().unwrap().len(), 1);
    assert_eq!(remove_from_project(&cwd, &remove).unwrap(), 1);
    let exclude = std::fs::read_to_string(cwd.join(".git/info/exclude")).unwrap();
    assert!(!exclude.contains("Aeroric"), "{exclude}");
}

#[test]
fn a_project_without_skills_is_left_untouched() {
    let data = temp();
    let root = materialize(&data).unwrap();
    let cwd = temp();
    sync_project(&cwd, &root, &[], &|_| Ok(())).unwrap();
    assert!(!cwd.join(".agents").exists());
}

#[test]
fn the_exclude_block_is_replaced_and_the_rest_kept() {
    let lines = |ids: &[&str]| -> BTreeSet<String> {
        let line = |id: &&str| format!("/.agents/skills/{id}/");
        ids.iter().map(line).collect()
    };
    let once = exclude_with("# git default\n*.log\n", &lines(&["a", "b"]));
    assert!(once.starts_with("# git default\n*.log\n\n# >>> Aeroric"));
    assert!(once.contains("/.agents/skills/a/\n/.agents/skills/b/\n"));
    let twice = exclude_with(&once, &lines(&["b"]));
    assert!(!twice.contains("/skills/a/"));
    assert_eq!(
        exclude_with(&twice, &BTreeSet::new()),
        "# git default\n*.log\n"
    );
}

#[test]
fn invocations_follow_each_harness() {
    assert_eq!(
        invocation("codex", "systematic-debugging", false),
        "$systematic-debugging"
    );
    assert_eq!(
        invocation("claude", "systematic-debugging", true),
        "/aeroric:systematic-debugging"
    );
    assert_eq!(
        invocation("claude", "systematic-debugging", false),
        "/systematic-debugging"
    );
    assert_eq!(invocation("omp", "peer-review", false), "/peer-review");
}

/// C 批 (2026-11-08): an update is swapped in whole; a copy someone edited
/// goes to the Trash instead of being lost; a copy that fails halfway
/// leaves the old one as it was, and the next sync finishes the job.
#[test]
fn copies_are_replaced_whole_and_edited_ones_go_to_the_trash() {
    use std::os::unix::fs::PermissionsExt;
    let project = temp();
    git_init(&project);
    let source = temp();
    std::fs::write(source.join("SKILL.md"), "v1").unwrap();
    let offer = |version: &str| Offer {
        id: "probe".into(),
        dir: source.clone(),
        version: version.into(),
        limited: false,
    };
    let trashed = std::sync::Mutex::new(Vec::new());
    let trash = |path: &Path| {
        trashed
            .lock()
            .unwrap()
            .push(std::fs::read_to_string(path.join("SKILL.md")).unwrap());
        std::fs::remove_dir_all(path).map_err(|e| e.to_string())
    };
    let copy = project.join(".agents/skills/probe");

    sync_offers(&project, &[offer("v1")], &trash).unwrap();
    sync_offers(&project, &[offer("v2")], &trash).unwrap();
    assert!(
        trashed.lock().unwrap().is_empty(),
        "an untouched copy is just replaced"
    );

    std::fs::write(copy.join("SKILL.md"), "我改过").unwrap();
    sync_offers(&project, &[offer("v3")], &trash).unwrap();
    assert_eq!(*trashed.lock().unwrap(), vec!["我改过".to_string()]);
    assert_eq!(
        std::fs::read_to_string(copy.join("SKILL.md")).unwrap(),
        "v1"
    );
    assert_eq!(std::fs::read_to_string(copy.join(MARKER)).unwrap(), "v3");

    let locked = source.join("locked.md");
    std::fs::write(&locked, "x").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(sync_offers(&project, &[offer("v4")], &trash).is_err());
    assert_eq!(
        std::fs::read_to_string(copy.join(MARKER)).unwrap(),
        "v3",
        "the old copy stays"
    );
    assert!(!project.join(".agents/.aeroric-staging").exists());
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
    sync_offers(&project, &[offer("v4")], &trash).unwrap();
    assert_eq!(std::fs::read_to_string(copy.join(MARKER)).unwrap(), "v4");
    assert!(copy.join("locked.md").is_file());
    assert!(project_copies(&project).contains("probe"));
}

/// A copy someone edited, whose way to the Trash fails, is kept where it
/// waited rather than cleared with the staging area (夜间自查 2026-11-09).
#[test]
fn an_edited_copy_that_cannot_go_to_the_trash_is_kept() {
    let project = temp();
    git_init(&project);
    let source = temp();
    std::fs::write(source.join("SKILL.md"), "v1").unwrap();
    let offer = |version: &str| Offer {
        id: "probe".into(),
        dir: source.clone(),
        version: version.into(),
        limited: false,
    };
    let keep = |_: &Path| Ok(());
    sync_offers(&project, &[offer("v1")], &keep).unwrap();
    std::fs::write(project.join(".agents/skills/probe/SKILL.md"), "我改过").unwrap();
    let no_trash = |_: &Path| Err("废纸篓不可用".to_string());
    let error = sync_offers(&project, &[offer("v2")], &no_trash).unwrap_err();
    assert!(error.contains("改过的旧副本留在"), "{error}");
    let kept = error.rsplit("留在 ").next().unwrap();
    assert_eq!(
        std::fs::read_to_string(Path::new(kept).join("SKILL.md")).unwrap(),
        "我改过"
    );
}

/// H2 (2026-11-20): the command-line skill goes only to a harness that is
/// not given the context tools — today none of the four on this Mac, so a
/// shell-only harness stands in — and it names the environment the
/// executor's `shell_env` gives and only tools the server has.
#[test]
fn the_command_line_skill_goes_only_where_the_tools_do_not() {
    use crate::sessions::live::context_server::{CLI_ENV, DATA_DIR_ENV, TOKEN_ENV};
    for harness in ["claude", "codex", "omp", "dsh"] {
        assert!(has_context_tools(harness), "{harness}");
        assert!(
            !for_harness(catalog(), harness)
                .iter()
                .any(|s| s.id == CLI_SKILL),
            "{harness} has the tools: no second way in"
        );
    }
    assert!(!has_context_tools("shell"));
    let shell = for_harness(catalog(), "shell");
    assert!(shell.iter().any(|s| s.id == CLI_SKILL));
    assert_eq!(shell.len(), catalog().len());

    let data = temp();
    let root = materialize(&data).unwrap();
    let info = catalog().into_iter().find(|s| s.id == CLI_SKILL).unwrap();
    let text = std::fs::read_to_string(skill_dir(&root, &info).join("SKILL.md")).unwrap();
    assert!(text.starts_with("---\nname: aeroric\n"), "{text}");
    for env in [CLI_ENV, DATA_DIR_ENV, TOKEN_ENV] {
        assert!(text.contains(env), "{env}");
    }
    let known: Vec<&str> = aeroric_protocol::tools::AERORIC_TOOLS
        .iter()
        .map(|(name, _, _)| *name)
        .collect();
    let named: Vec<&str> = text
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|w| w.chars().all(|c| c.is_ascii_lowercase() || c == '_') && w.contains('_'))
        .collect();
    assert!(!named.is_empty());
    for name in named {
        assert!(
            known.contains(&name) || name == "idempotency_key",
            "the skill names a tool the server does not have: {name}"
        );
    }
    std::fs::remove_dir_all(&data).ok();
}

/// What git shows of the skill folders in `dir`.
fn untracked(dir: &Path) -> Vec<String> {
    let status = std::process::Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=all"])
        .current_dir(dir)
        .output()
        .unwrap();
    let status = String::from_utf8(status.stdout).unwrap();
    let lines = status.lines().filter(|line| line.contains("skills"));
    lines.map(str::to_string).collect()
}

/// The projects Aeroric has, by id.
fn register(data: &Path, projects: &[(&str, &Path)]) {
    let listed = projects
        .iter()
        .map(|(id, path)| serde_json::json!({"id": id, "path": path}));
    let listed = serde_json::Value::Array(listed.collect());
    std::fs::write(data.join("projects.json"), listed.to_string()).unwrap();
}

fn write_pack(data: &Path, id: &str, projects: Option<&[&str]>, more: serde_json::Value) {
    let pack = data.join("packs").join(id);
    let mut manifest = serde_json::json!({"id": id, "name": id, "confirmed": true});
    for (key, value) in more.as_object().unwrap() {
        manifest[key] = value.clone();
    }
    if let Some(projects) = projects {
        manifest["projects"] = serde_json::json!(projects);
    }
    for skill in manifest["skills"].as_array().into_iter().flatten() {
        let folder = pack.join("skills").join(skill.as_str().unwrap());
        std::fs::create_dir_all(&folder).unwrap();
        let text = format!("---\nname: {}\ndescription: x\n---\n{id}", skill);
        std::fs::write(folder.join("SKILL.md"), text).unwrap();
    }
    std::fs::create_dir_all(&pack).unwrap();
    std::fs::write(pack.join("pack.json"), manifest.to_string()).unwrap();
}

/// A pack with one of everything that is mounted, for the project `p1` only.
fn limited_pack(data: &Path) {
    let more = serde_json::json!({
        "skills": ["triage"],
        "commands": [{"name": "standup", "body": "写日报"}],
        "roles": [{"id": "triager", "name": "分拣", "permission": "ask"}],
        "hooks": [{"event": "sessionStart", "command": "echo hi"}],
    });
    write_pack(data, "team", Some(&["p1"]), more);
}

/// The learned skills, each of a project's folder or for every project.
fn learn(data: &Path, skills: &[(&str, u32, Option<&Path>)]) {
    let entry = |(name, version, project): &(&str, u32, Option<&Path>)| {
        let dir = learned_dir(data).join(name).join(format!("v{version}"));
        std::fs::create_dir_all(&dir).unwrap();
        let text = format!("---\nname: {name}\ndescription: x\n---\nv{version}");
        std::fs::write(dir.join("SKILL.md"), text).unwrap();
        LearnedEntry {
            name: name.to_string(),
            dir,
            version: *version,
            global: project.is_none(),
            project_path: project.map(Path::to_path_buf),
        }
    };
    let skills = skills.iter().map(entry).collect();
    write_learned_index(data, &LearnedIndex { skills }).unwrap();
}

/// The six places a session can be: its harness, and whether it has a home that
/// others read.
const PLACES: [(&str, bool); 6] = [
    ("claude", false),
    ("claude", true),
    ("codex", false),
    ("codex", true),
    ("omp", true),
    ("dsh", true),
];

/// A session: where it looks for skills besides the built-in ones.
struct Session {
    home: Option<PathBuf>,
    plugin: Option<PathBuf>,
    cwd: PathBuf,
}

/// Start a session of `project` in `cwd`; the homes are under `data`.
fn start(data: &Path, (harness, managed): (&str, bool), project: &str, cwd: &Path) -> Session {
    let home = data.join("agent-homes").join(harness);
    let place = match (harness, managed) {
        (_, true) => Mount::Home(&home),
        ("claude", _) => Mount::ClaudePlugin,
        _ => Mount::CodexProject,
    };
    let plugin = mount(data, harness, Some(project), Some(cwd), place).unwrap();
    Session {
        home: managed.then_some(home),
        plugin,
        cwd: cwd.to_path_buf(),
    }
}

impl Session {
    /// The skills in its home, and those that are its own.
    fn reads(&self, harness: &str) -> [BTreeSet<String>; 2] {
        let builtin: BTreeSet<String> = catalog().into_iter().map(|skill| skill.id).collect();
        let in_dir = |dir: Option<PathBuf>| -> BTreeSet<String> {
            let entries = dir.and_then(|dir| std::fs::read_dir(dir).ok());
            let entries = entries.into_iter().flatten().flatten();
            // A link that leads nowhere is not read.
            let found = entries.filter(|entry| entry.path().join("SKILL.md").is_file());
            found
                .map(|entry| entry.file_name().into_string().unwrap())
                .filter(|name| !builtin.contains(name))
                .collect()
        };
        let own = match harness {
            "claude" => self.plugin.as_ref().map(|plugin| plugin.join("skills")),
            _ => Some(self.cwd.join(".agents/skills")),
        };
        [
            in_dir(self.home.as_ref().map(|home| home.join("skills"))),
            in_dir(own),
        ]
    }
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| name.to_string()).collect()
}

/// What one project learned and a pack for it reach its sessions in all six
/// places, and no session of another project, which changes nothing for one
/// that runs. A home holds the same whoever starts, and no name is given twice.
#[test]
fn what_is_limited_to_a_project_reaches_its_sessions_alone() {
    let (data, one, two) = (temp(), temp(), temp());
    register(&data, &[("p1", &one), ("p2", &two)]);
    limited_pack(&data);
    write_pack(&data, "all", None, serde_json::json!({"skills": ["tidy"]}));
    learn(
        &data,
        &[("learned-one", 1, Some(&one)), ("learned-all", 1, None)],
    );
    for dir in [&one, &two] {
        git_init(dir);
    }
    let limited = set(&["learned-one", "standup", "triage"]);
    let everyones = set(&["learned-all", "tidy"]);
    for place in PLACES {
        let harness = place.0;
        // An earlier version put it in the home; the next launch takes it out.
        let skills = data.join("agent-homes").join(harness).join("skills");
        std::fs::create_dir_all(&skills).unwrap();
        let old = skills.join("learned-one");
        let _ = symlink_dir(&learned_dir(&data).join("learned-one/v1"), &old);

        let own = start(&data, place, "p1", &one);
        let expected = match place.1 {
            true => [everyones.clone(), limited.clone()],
            false => [set(&[]), &everyones | &limited],
        };
        assert_eq!(own.reads(harness), expected, "{place:?}");
        let other = start(&data, place, "p2", &two);
        let expected_there = match place.1 {
            true => [everyones.clone(), set(&[])],
            false => [set(&[]), everyones.clone()],
        };
        assert_eq!(other.reads(harness), expected_there, "{place:?}");
        assert_eq!(own.reads(harness), expected, "{place:?}: still");

        // Claude's roles and hooks go the same way; no other home gets a role.
        let has = |session: &Session, at: &str| {
            let plugin = session.plugin.as_ref();
            plugin.is_some_and(|plugin| plugin.join(at).is_file())
        };
        for at in ["agents/triager.md", "hooks/hooks.json"] {
            assert_eq!(has(&own, at), harness == "claude", "{place:?} {at}");
            assert!(!has(&other, at), "{place:?} {at}");
        }
        let home = data.join("agent-homes").join(harness).join("agents");
        assert!(!home.join("aeroric-triager.md").exists(), "{place:?}");
        if place.1 {
            let library = home.join("aeroric-researcher.md").is_file();
            assert_eq!(library, matches!(harness, "claude" | "omp"), "{place:?}");
        }
        // Nothing of it shows in git. The next place begins without it.
        for dir in [&one, &two] {
            assert_eq!(untracked(dir), Vec::<String>::new());
            clear_copies(dir);
        }
    }
    for dir in [&data, &one, &two] {
        std::fs::remove_dir_all(dir).ok();
    }
}

/// Sessions that start at once: two of one project, and one of another. Each
/// finds all of its own, and nothing is left half done.
#[test]
fn sessions_that_start_at_once_do_not_disturb_each_other() {
    let (data, one, two) = (temp(), temp(), temp());
    register(&data, &[("p1", &one), ("p2", &two)]);
    limited_pack(&data);
    learn(
        &data,
        &[
            ("learned-one", 1, Some(&one)),
            ("learned-two", 1, Some(&two)),
        ],
    );
    for dir in [&one, &two] {
        git_init(dir);
    }
    let sessions = [("p1", &one), ("p2", &two), ("p1", &one)];
    std::thread::scope(|scope| {
        for (project, cwd) in sessions {
            for place in PLACES {
                let data = &data;
                scope.spawn(move || start(data, place, project, cwd));
            }
        }
    });
    let copies = |dir: &Path| {
        let copies = project_copies(dir);
        let ours = |id: &&String| id.starts_with("learned-") || limited_names().contains(*id);
        copies.iter().filter(ours).cloned().collect::<BTreeSet<_>>()
    };
    assert_eq!(copies(&one), &limited_names() | &set(&["learned-one"]));
    assert_eq!(copies(&two), set(&["learned-two"]));
    for dir in [&one, &two] {
        assert!(!dir.join(STAGING).exists());
        assert_eq!(untracked(dir), Vec::<String>::new());
    }
    for dir in [&data, &one, &two] {
        std::fs::remove_dir_all(dir).ok();
    }
}

fn clear_copies(cwd: &Path) {
    for id in project_copies(cwd) {
        std::fs::remove_dir_all(cwd.join(".agents/skills").join(id)).unwrap();
    }
}

fn limited_names() -> BTreeSet<String> {
    set(&["standup", "triage"])
}

/// It goes by the session's project and not by where the session runs: an
/// isolated copy lies outside a project that is a folder of its repository, and
/// one project can lie in another's folder. DSH reads only the repository's top,
/// which is not that project's alone, and is given nothing of it.
#[test]
fn a_project_in_a_folder_of_its_repository_has_its_own_skills() {
    let (data, repo) = (temp(), temp());
    let app = repo.join("app");
    let copy = repo.join(".aeroric/worktrees/t1/app");
    git_init(&repo);
    for dir in [&app, &copy] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(repo.join(".aeroric/worktrees/t1/.git"), "gitdir: x").unwrap();
    register(&data, &[("top", &repo), ("p1", &app)]);
    limited_pack(&data);
    learn(
        &data,
        &[
            ("learned-app", 1, Some(&app)),
            ("learned-top", 1, Some(&repo)),
        ],
    );
    let limited = &limited_names() | &set(&["learned-app"]);
    for place in PLACES {
        for cwd in [&app, &copy] {
            let [home, own] = start(&data, place, "p1", cwd).reads(place.0);
            assert_eq!(home, set(&[]), "{place:?}");
            let given = match place.0 {
                "dsh" => set(&[]),
                _ => limited.clone(),
            };
            assert_eq!(own, given, "{place:?} {}", cwd.display());
            clear_copies(cwd);
        }
        // The sessions of `p1` read the copies in the folder above theirs, too:
        // only a direct Codex session still puts one there.
        let [_, own] = start(&data, place, "top", &repo).reads(place.0);
        let given = match place {
            ("claude", _) | (_, false) => set(&["learned-top"]),
            _ => set(&[]),
        };
        assert_eq!(own, given, "{place:?}");
        clear_copies(&repo);
    }
    // A project Aeroric no longer has learned nothing.
    assert!(learned_offers(&data, Scope::Session(Some("gone"))).is_empty());
    for dir in [&data, &repo] {
        std::fs::remove_dir_all(dir).ok();
    }
}

/// `~/.agents/skills` is read in every project: when the user's own folder is
/// one, what is limited to it is not copied there.
#[test]
fn nothing_limited_is_copied_to_the_users_own_folder() {
    let (data, user) = (temp(), temp());
    register(&data, &[("p1", &user)]);
    limited_pack(&data);
    learn(&data, &[("learned-one", 1, Some(&user))]);
    for harness in ["codex", "omp", "dsh"] {
        let home = data.join("agent-homes").join(harness);
        let (p1, cwd) = (Some("p1"), Some(user.as_path()));
        mount_for(Some(&user), &data, harness, p1, cwd, Mount::Home(&home)).unwrap();
        assert!(!user.join(".agents").exists(), "{harness}");
        assert!(!home.join("skills/triage").exists(), "{harness}");
    }
    // Claude's go with the launch.
    let home = data.join("agent-homes/claude");
    let place = Mount::Home(&home);
    let plugin = mount_for(Some(&user), &data, "claude", Some("p1"), Some(&user), place);
    assert!(plugin.unwrap().unwrap().join("skills/triage").exists());
    for dir in [&data, &user] {
        std::fs::remove_dir_all(dir).ok();
    }
}

/// A name the user has in one project takes nothing from a session of another:
/// Codex and DSH keep the home's skill of that name. Claude and OMP would take
/// it over the project's own, so their home goes without it.
#[test]
fn a_projects_own_skill_leaves_a_shared_home_as_it_was() {
    let (data, one, two) = (temp(), temp(), temp());
    register(&data, &[("p1", &one), ("p2", &two)]);
    limited_pack(&data);
    write_pack(&data, "all", None, serde_json::json!({"skills": ["tidy"]}));
    learn(&data, &[("learned-all", 1, None)]);
    let names = ["brainstorming", "learned-all", "tidy", "triage"];
    for folder in [".agents", ".claude"] {
        for name in names {
            let mine = one.join(folder).join("skills").join(name);
            std::fs::create_dir_all(&mine).unwrap();
            std::fs::write(mine.join("SKILL.md"), "mine").unwrap();
        }
    }
    for place in PLACES.into_iter().filter(|(_, managed)| *managed) {
        let harness = place.0;
        let held = || {
            let skills = data.join("agent-homes").join(harness).join("skills");
            let entries = std::fs::read_dir(skills).unwrap().flatten();
            let names = entries.map(|entry| entry.file_name().into_string().unwrap());
            names.collect::<BTreeSet<_>>()
        };
        start(&data, place, "p2", &two);
        let mut before = held();
        assert!(names[..3].iter().all(|name| before.contains(*name)));
        let session = start(&data, place, "p1", &one);
        if matches!(harness, "claude" | "omp") {
            before.retain(|name| !names.contains(&name.as_str()));
        }
        assert_eq!(held(), before, "{harness}");
        // Beside the home the project's own wins everywhere.
        let [_, own] = session.reads(harness);
        assert_eq!(own.contains("triage"), harness != "claude", "{harness}");
        let mine = std::fs::read_to_string(one.join(".agents/skills/triage/SKILL.md")).unwrap();
        assert_eq!(mine, "mine", "{harness}");
    }
    for dir in [&data, &one, &two] {
        std::fs::remove_dir_all(dir).ok();
    }
}

/// A skill that was limited and is for every project now is in the home. The copy
/// a session with a home had put in the project goes, or the next one would have
/// it twice; one that a direct Codex session reads there stays.
#[test]
fn a_skill_opened_to_every_project_leaves_no_copy_behind() {
    for (harness, direct) in ["codex", "omp", "dsh"]
        .map(|h| [(h, false), (h, true)])
        .concat()
    {
        let (data, project) = (temp(), temp());
        register(&data, &[("p1", &project)]);
        git_init(&project);
        let skills = serde_json::json!({"skills": ["triage"]});
        write_pack(&data, "team", Some(&["p1"]), skills.clone());
        let place = (harness, true);
        let reads = start(&data, place, "p1", &project).reads(harness);
        assert_eq!(reads, [set(&[]), set(&["triage"])], "{harness}");
        if direct {
            start(&data, ("codex", false), "p1", &project);
        }
        write_pack(&data, "team", None, skills);
        let reads = start(&data, place, "p1", &project).reads(harness);
        let left = if direct { set(&["triage"]) } else { set(&[]) };
        assert_eq!(reads, [set(&["triage"]), left], "{harness} {direct}");
        for dir in [&data, &project] {
            std::fs::remove_dir_all(dir).ok();
        }
    }
}

/// The user's own skill of the same name wins, wherever that harness has it: in
/// the project, in their own folder, in the home.
#[test]
fn the_users_own_skill_wins_over_a_limited_one() {
    let (data, project, user) = (temp(), temp(), temp());
    register(&data, &[("p1", &project)]);
    limited_pack(&data);
    learn(&data, &[("learned-one", 1, Some(&project))]);
    git_init(&project);
    let write = |dir: PathBuf| {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), "mine").unwrap();
    };
    for (harness, _) in PLACES {
        write(project.join(format!(".{harness}/skills/triage")));
        write(
            data.join("agent-homes")
                .join(harness)
                .join("skills/standup"),
        );
    }
    for harness in ["claude", "codex"] {
        write(user.join(format!(".{harness}/skills/learned-one")));
    }
    for (harness, managed) in PLACES {
        let home = data.join("agent-homes").join(harness);
        let place = match (harness, managed) {
            (_, true) => Mount::Home(&home),
            ("claude", _) => Mount::ClaudePlugin,
            _ => Mount::CodexProject,
        };
        let (p1, cwd) = (Some("p1"), Some(project.as_path()));
        let plugin = mount_for(Some(&user), &data, harness, p1, cwd, place).unwrap();
        let session = Session {
            home: None,
            plugin,
            cwd: project.clone(),
        };
        let [_, own] = session.reads(harness);
        let expected = match (harness, managed) {
            ("omp" | "dsh", _) => set(&["learned-one"]),
            (_, true) => set(&[]),
            _ => set(&["standup"]),
        };
        assert_eq!(own, expected, "{harness} {managed}");
        let mine = std::fs::read_to_string(home.join("skills/standup/SKILL.md")).unwrap();
        assert_eq!(mine, "mine");
        clear_copies(&project);
    }
    for dir in [&data, &project, &user] {
        std::fs::remove_dir_all(dir).ok();
    }
}

/// A name that a home has for every project is not given a second time beside
/// it; a direct session, which reads no home, has the one of the first pack.
#[test]
fn a_name_the_home_has_is_not_given_beside_it() {
    let (data, project) = (temp(), temp());
    register(&data, &[("p1", &project)]);
    git_init(&project);
    let names = serde_json::json!({"skills": ["both", "learned-all", "alone"],
        "roles": [{"id": "both", "name": "x", "permission": "ask"}]});
    write_pack(&data, "a-limited", Some(&["p1"]), names);
    let names = serde_json::json!({"skills": ["both"],
        "roles": [{"id": "both", "name": "y", "permission": "ask"}]});
    write_pack(&data, "b-all", None, names);
    learn(&data, &[("learned-all", 1, None)]);
    for place in PLACES {
        let session = start(&data, place, "p1", &project);
        let [home, own] = session.reads(place.0);
        let all = set(&["alone", "both", "learned-all"]);
        let expected = match place.1 {
            true => [set(&["both", "learned-all"]), set(&["alone"])],
            false => [set(&[]), all],
        };
        assert_eq!([home, own], expected, "{place:?}");
        if place == ("claude", true) {
            let agents = data.join("agent-homes/claude/agents/aeroric-both.md");
            assert!(std::fs::read_to_string(agents).unwrap().contains("y（"));
            assert!(!session.plugin.unwrap().join("agents").exists());
        }
        clear_copies(&project);
    }
    for dir in [&data, &project] {
        std::fs::remove_dir_all(dir).ok();
    }
}

/// Before a session with a home, the copies in its project are brought in line:
/// a renamed, changed, turned off or removed skill, and what a direct Codex
/// session left there, which this one reads too. That session's built-in copies
/// and the user's own folders are not touched.
#[test]
fn the_copies_in_the_project_are_never_stale() {
    for harness in ["codex", "omp", "dsh"] {
        let (data, project) = (temp(), temp());
        register(&data, &[("p1", &project)]);
        git_init(&project);
        limited_pack(&data);
        write_pack(&data, "all", None, serde_json::json!({"skills": ["tidy"]}));
        learn(&data, &[("learned-one", 1, Some(&project))]);
        start(&data, ("codex", false), "p1", &project);
        let mine = project.join(".agents/skills/mine");
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::write(mine.join("SKILL.md"), "x").unwrap();
        let builtin = project_copies(&project).len() - 4;
        let copies = || {
            let session = start(&data, (harness, true), "p1", &project);
            let left = project_copies(&project).len();
            let [_, mut own] = session.reads(harness);
            assert!(own.remove("mine"), "{harness}");
            assert_eq!(left, builtin + own.len(), "{harness}");
            own
        };
        let version = |id: &str| {
            let marker = project.join(".agents/skills").join(id).join(MARKER);
            std::fs::read_to_string(marker).unwrap()
        };
        let all = &limited_names() | &set(&["learned-one", "tidy"]);
        assert_eq!(copies(), all, "{harness}");

        // The one for every project is in the home; the copy is kept current.
        let (tidy, triage) = (version("tidy"), version("triage"));
        for (pack, skill) in [("all", "tidy"), ("team", "triage")] {
            let file = data.join(format!("packs/{pack}/skills/{skill}/SKILL.md"));
            std::fs::write(file, "---\nname: x\n---\nchanged").unwrap();
        }
        learn(&data, &[("learned-one", 2, Some(&project))]);
        assert_eq!(copies(), all, "{harness}");
        assert!(version("tidy") != tidy && version("triage") != triage);
        assert_eq!(version("learned-one"), "learned-v2");

        learn(&data, &[("learned-new", 2, Some(&project))]);
        write_pack(&data, "all", None, serde_json::json!({"enabled": false}));
        let left = &limited_names() | &set(&["learned-new"]);
        assert_eq!(copies(), left, "{harness}: renamed, turned off");
        write_pack(
            &data,
            "team",
            Some(&["p2"]),
            serde_json::json!({"skills": ["triage"]}),
        );
        assert_eq!(
            copies(),
            set(&["learned-new"]),
            "{harness}: for another project"
        );
        limited_pack(&data);
        assert_eq!(copies(), left, "{harness}: back");
        std::fs::remove_dir_all(data.join("packs/team")).unwrap();
        learn(&data, &[]);
        assert_eq!(copies(), set(&[]), "{harness}: removed");
        assert_eq!(untracked(&project), ["?? .agents/skills/mine/SKILL.md"]);
        for dir in [&data, &project] {
            std::fs::remove_dir_all(dir).ok();
        }
    }
}

/// The home of a configured Codex is made by its server: before that one starts,
/// a session is given what is its project's and no home. A project there is
/// nothing for gets no folder.
#[test]
fn a_session_before_its_codex_server_has_the_copies() {
    let (data, project, other) = (temp(), temp(), temp());
    register(&data, &[("p1", &project), ("p2", &other)]);
    limited_pack(&data);
    for (id, dir, given) in [("p1", &project, 2), ("p2", &other, 0)] {
        let plugin = mount(&data, "codex", Some(id), Some(dir), Mount::ProjectCopies);
        assert_eq!(plugin, Ok(None));
        assert_eq!(project_copies(dir).len(), given);
    }
    assert!(!other.join(".agents").exists());
    assert!(!data.join("agent-homes").exists());
    for dir in [&data, &project, &other] {
        std::fs::remove_dir_all(dir).ok();
    }
}

/// A session with an Agent configuration is started with a plugin only when
/// there is something for it, which the hooks alone are. One that runs keeps its
/// own while others are given other hooks or roles.
#[test]
fn the_plugin_of_a_preset_session_is_its_own() {
    let data = temp();
    let place = ("claude", true);
    let cwd = temp();
    let plugin = |project: &str| start(&data, place, project, &cwd).plugin;
    let hooks =
        |command: &str| serde_json::json!({"hooks": [{"event": "stop", "command": command}]});
    write_pack(&data, "team", Some(&["p1"]), hooks("echo hi"));
    assert_eq!(plugin("p2"), None);
    let first = plugin("p1").unwrap();
    let mut held: Vec<String> = std::fs::read_dir(&first)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    held.sort();
    assert_eq!(held, [".claude-plugin", "hooks"]);
    let text = |plugin: &Path| std::fs::read_to_string(plugin.join("hooks/hooks.json")).unwrap();
    let direct = start(&data, ("claude", false), "p1", &cwd).plugin.unwrap();
    assert_ne!(direct, first);
    assert_eq!(
        text(&direct),
        text(&first),
        "what a direct session is given"
    );
    assert_eq!(
        plugin("p1").as_ref(),
        Some(&first),
        "the same, the same folder"
    );

    write_pack(&data, "all", None, hooks("say done"));
    let (one, other) = (plugin("p1").unwrap(), plugin("p2").unwrap());
    assert!(one != other && one != first);
    assert!(text(&one).contains("say done") && text(&other).contains("say done"));
    assert!(
        !text(&first).contains("say done"),
        "a running one keeps its own"
    );
    for dir in [&data, &cwd] {
        std::fs::remove_dir_all(dir).ok();
    }
}

/// Two sessions whose roles alone differ do not share a plugin folder: each
/// launch would rewrite the other's `agents/`.
#[test]
fn the_roles_count_in_the_plugins_name() {
    let (data, cwd) = (temp(), temp());
    let write = |name: &str| {
        let roles = serde_json::json!({
            "roles": [{"id": "triager", "name": name, "permission": "ask"}]});
        write_pack(&data, "team", Some(&["p1"]), roles);
    };
    for place in [("claude", false), ("claude", true)] {
        let plugin = |project: &str| start(&data, place, project, &cwd).plugin;
        write("分拣");
        let (first, other) = (plugin("p1").unwrap(), plugin("p2"));
        assert_ne!(Some(&first), other.as_ref());
        assert!(first.join("agents/triager.md").is_file());
        if let Some(other) = other {
            assert!(!other.join("agents/triager.md").exists());
        }
        assert_eq!(plugin("p1").as_ref(), Some(&first));
        write("改了名");
        assert_ne!(plugin("p1").unwrap(), first);
    }
    for dir in [&data, &cwd] {
        std::fs::remove_dir_all(dir).ok();
    }
}

/// `info/exclude` is one for the repository: a sync in one worktree, or in one
/// folder of it, keeps the lines that hide the copies in the others, and drops
/// the ones that hide nothing any more. In a submodule git names the git directory
/// where the working folder is meant; where nothing leads from the one to the
/// other, a line is rather kept than a copy shown.
#[test]
fn the_exclude_file_covers_every_folder_that_has_copies() {
    let (root, source) = (temp(), temp());
    let git = |at: &Path, args: &[&str]| {
        let run = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(["-c", "protocol.file.allow=always"])
            .args(args)
            .current_dir(at)
            .output()
            .unwrap();
        assert!(run.status.success(), "{run:?}");
        String::from_utf8(run.stdout).unwrap()
    };
    let make = |name: &str, more: &[&str]| {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &[&["init", "-q"], more].concat());
        git(&dir, &["commit", "-q", "--allow-empty", "-m", "x"]);
        dir
    };
    let plain = make("plain", &[]);
    let holder = make("holder", &[]);
    let from = plain.to_string_lossy();
    git(&holder, &["submodule", "--quiet", "add", &from, "lib"]);
    let elsewhere = format!("--separate-git-dir={}", root.join("git").display());
    let apart = make("apart", &[&elsewhere]);

    std::fs::write(source.join("SKILL.md"), "x").unwrap();
    let offers = |ids: &[&str]| -> Vec<Offer> {
        let offer = |id: &&str| Offer {
            id: id.to_string(),
            dir: source.clone(),
            version: "v1".into(),
            limited: false,
        };
        ids.iter().map(offer).collect()
    };
    let gone = |path: &Path| std::fs::remove_dir_all(path).map_err(|e| e.to_string());
    for (repo, told) in [(plain, true), (holder.join("lib"), true), (apart, false)] {
        let common = git(&repo, &["rev-parse", "--git-common-dir"]);
        let file = repo.join(common.trim()).join("info/exclude");
        let exclude = || std::fs::read_to_string(&file).unwrap();
        let app = repo.join("app");
        std::fs::create_dir_all(&app).unwrap();
        sync_offers(&repo, &offers(&["a", "b", "e"]), &gone).unwrap();
        sync_offers(&app, &offers(&["c"]), &gone).unwrap();
        sync_offers(&repo, &offers(&["a", "b"]), &gone).unwrap();
        assert!(!exclude().contains("/e/"), "one folder alone is known");

        let copy = repo.join(".aeroric/worktrees/t1");
        let at = copy.to_string_lossy();
        git(&repo, &["worktree", "add", "-q", "--detach", &at]);
        sync_offers(&copy, &offers(&["d"]), &gone).unwrap();
        let shown = (untracked(&repo), untracked(&app), untracked(&copy));
        assert_eq!(shown, (vec![], vec![], vec![]), "{}", repo.display());

        sync_offers(&repo, &offers(&["a"]), &gone).unwrap();
        let exclude = exclude();
        assert_eq!(!exclude.contains("/b/"), told, "{exclude}");
        for kept in ["/.agents/skills/a/", "/app/.agents/skills/c/", "/d/"] {
            assert!(exclude.contains(kept), "{kept}: {exclude}");
        }
    }
    for dir in [&root, &source] {
        std::fs::remove_dir_all(dir).ok();
    }
}
