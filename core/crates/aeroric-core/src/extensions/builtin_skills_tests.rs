//! All in temporary folders; nothing touches the real home or a real project.

use super::*;

fn temp() -> PathBuf {
    let dir = std::env::temp_dir()
        .join("aeroric-builtin-skills-tests")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    dir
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
    link_into(&home, &root, &all, &BTreeSet::new()).unwrap();
    assert_eq!(
        std::fs::read_link(home.join("brainstorming")).unwrap(),
        skill_dir(&root, &all[0])
    );
    let skip: BTreeSet<String> = ["brainstorming".to_string()].into();
    link_into(&home, &root, &all[..3], &skip).unwrap();
    assert!(
        std::fs::symlink_metadata(home.join("brainstorming")).is_err(),
        "skipped link removed"
    );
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
    let ids: BTreeSet<String> = ["a".to_string(), "b".to_string()].into();
    let once = exclude_with("# git default\n*.log\n", &ids, "/.agents/skills");
    assert!(once.starts_with("# git default\n*.log\n\n# >>> Aeroric"));
    assert!(once.contains("/.agents/skills/a/\n/.agents/skills/b/\n"));
    let fewer: BTreeSet<String> = ["b".to_string()].into();
    let twice = exclude_with(&once, &fewer, "/.agents/skills");
    assert!(!twice.contains("/skills/a/"));
    assert_eq!(
        exclude_with(&twice, &BTreeSet::new(), "/.agents/skills"),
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

/// B5-3b: an accepted learned skill joins the offers for its project's
/// folders (or everywhere when global) in all three mounts.
#[test]
fn learned_skills_are_offered_where_they_belong() {
    let data = temp();
    let project = temp();
    let elsewhere = temp();
    let skill = learned_dir(&data).join("learned-abc123").join("v2");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: learned-abc123\n---\n# x\n",
    )
    .unwrap();
    write_learned_index(
        &data,
        &LearnedIndex {
            skills: vec![LearnedEntry {
                name: "learned-abc123".into(),
                dir: skill.clone(),
                version: 2,
                global: false,
                project_path: Some(project.clone()),
            }],
        },
    )
    .unwrap();
    let here = learned_offers(&data, Some(&project.join("sub")));
    assert_eq!(here.len(), 1);
    assert_eq!(here[0].version, "learned-v2");
    assert!(learned_offers(&data, Some(&elsewhere)).is_empty());

    let home = temp();
    mount(&data, "omp", Some(&project), Mount::Home(&home)).unwrap();
    assert_eq!(
        std::fs::read_link(home.join("skills/learned-abc123")).unwrap(),
        skill
    );
    let plugin = mount(
        &data,
        "claude",
        Some(&project),
        Mount::ClaudePlugin { project: None },
    )
    .unwrap()
    .unwrap();
    assert!(plugin.join("skills/learned-abc123/SKILL.md").is_file());
    git_init(&project);
    mount(
        &data,
        "codex",
        Some(&project),
        Mount::CodexProject { project: None },
    )
    .unwrap();
    let copy = project.join(".agents/skills/learned-abc123");
    assert_eq!(
        std::fs::read_to_string(copy.join(MARKER)).unwrap(),
        "learned-v2"
    );
    // Elsewhere: not offered, and the link goes away.
    let other_home = temp();
    mount(&data, "omp", Some(&elsewhere), Mount::Home(&other_home)).unwrap();
    assert!(!other_home.join("skills/learned-abc123").exists());
}

/// CU 2026-10-31: a configured Codex server is shared by every project, so
/// its home gets no learned skill; each session's project gets its own as a
/// marked copy, next to (not instead of) the built-in copies.
#[test]
fn a_configured_codex_gets_learned_skills_in_its_project_only() {
    let data = temp();
    let project = temp();
    git_init(&project);
    let skill = learned_dir(&data).join("learned-cfg001").join("v1");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(skill.join("SKILL.md"), "---\nname: learned-cfg001\n---\n").unwrap();
    write_learned_index(
        &data,
        &LearnedIndex {
            skills: vec![LearnedEntry {
                name: "learned-cfg001".into(),
                dir: skill.clone(),
                version: 1,
                global: false,
                project_path: Some(project.clone()),
            }],
        },
    )
    .unwrap();
    let home = temp();
    mount(&data, "codex", None, Mount::Home(&home)).unwrap();
    assert!(
        !home.join("skills/learned-cfg001").exists(),
        "a shared home gets none"
    );
    // A direct Codex session left built-in copies here.
    mount(
        &data,
        "codex",
        Some(&project),
        Mount::CodexProject { project: None },
    )
    .unwrap();
    let builtin = project_copies(&project).len();
    mount(&data, "codex", Some(&project), Mount::CodexProjectLearned).unwrap();
    let copy = project.join(".agents/skills/learned-cfg001");
    assert_eq!(
        std::fs::read_to_string(copy.join(MARKER)).unwrap(),
        "learned-v1"
    );
    assert_eq!(
        project_copies(&project).len(),
        builtin,
        "the built-in copies stay"
    );
    // Disabled (out of the index): the learned copy goes, the rest stays.
    write_learned_index(&data, &LearnedIndex::default()).unwrap();
    mount(&data, "codex", Some(&project), Mount::CodexProjectLearned).unwrap();
    assert!(!copy.exists());
    assert_eq!(project_copies(&project).len(), builtin - 1);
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

/// A pack with one of everything that is mounted, for the project `p1` only.
fn limited_pack(data: &Path) {
    let pack = data.join("packs/team");
    std::fs::create_dir_all(pack.join("skills/triage")).unwrap();
    std::fs::write(
        pack.join("skills/triage/SKILL.md"),
        "---\nname: triage\ndescription: x\n---\n",
    )
    .unwrap();
    std::fs::write(
        pack.join("pack.json"),
        serde_json::json!({
            "id": "team", "name": "团队包", "confirmed": true, "projects": ["p1"],
            "skills": ["triage"],
            "commands": [{"name": "standup", "body": "写日报"}],
            "roles": [{"id": "triager", "name": "分拣", "permission": "ask"}],
            "hooks": [{"event": "sessionStart", "command": "echo hi"}],
        })
        .to_string(),
    )
    .unwrap();
}

/// 2026-12-23: a pack for one project reaches that project's direct sessions and
/// no other's, and never a folder that several projects' sessions read.
#[test]
fn a_limited_pack_is_mounted_for_its_project_only() {
    let data = temp();
    limited_pack(&data);
    let plugin = |project: Option<&str>| {
        mount(&data, "claude", None, Mount::ClaudePlugin { project })
            .unwrap()
            .unwrap()
    };
    let own = plugin(Some("p1"));
    let holds = |plugin: &Path| {
        [
            "skills/triage",
            "skills/standup",
            "agents/triager.md",
            "hooks/hooks.json",
        ]
        .map(|at| plugin.join(at).exists())
    };
    assert_eq!(holds(&own), [true; 4]);
    for other in [Some("p2"), None] {
        assert_eq!(holds(&plugin(other)), [false; 4], "{other:?}");
    }
    assert_eq!(holds(&own), [true; 4], "the other's launch left it alone");

    for harness in ["claude", "codex", "omp", "dsh"] {
        let home = temp();
        let project = (harness != "codex").then(temp);
        mount(&data, harness, project.as_deref(), Mount::Home(&home)).unwrap();
        // Not looked for by name: the user of this Mac can have their own of any.
        assert!(home.join("skills").is_dir(), "{harness}");
        for ours in ["skills/triage", "skills/standup"] {
            assert!(!home.join(ours).exists(), "{harness} {ours}");
        }
        assert!(!home.join("agents/aeroric-triager.md").exists());
    }

    for (project, given) in [("p1", true), ("p2", false)] {
        let folder = temp();
        git_init(&folder);
        let direct = Mount::CodexProject {
            project: Some(project),
        };
        mount(&data, "codex", Some(&folder), direct).unwrap();
        for ours in ["triage", "standup"] {
            assert_eq!(
                project_copies(&folder).contains(ours),
                given,
                "{project} {ours}"
            );
        }
        let preset = temp();
        git_init(&preset);
        mount(&data, "codex", Some(&preset), Mount::CodexProjectLearned).unwrap();
        assert!(!project_copies(&preset).contains("triage"));
    }
    std::fs::remove_dir_all(&data).ok();
}

/// A session with an Agent configuration is started with a plugin that holds the
/// hooks of the packs open to its project and nothing else: the home has the
/// rest. A project with other hooks has another folder, one with none has none.
#[test]
fn a_preset_session_is_given_its_hooks_alone() {
    let data = temp();
    limited_pack(&data);
    let plugin = |project: &str| claude_hooks_plugin(&data, Some(project)).unwrap();
    assert_eq!(plugin("p2"), None);
    let first = plugin("p1").unwrap();
    let mut held: Vec<String> = std::fs::read_dir(&first)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    held.sort();
    assert_eq!(held, [".claude-plugin", "hooks"]);
    let direct = Mount::ClaudePlugin {
        project: Some("p1"),
    };
    let direct = mount(&data, "claude", None, direct).unwrap().unwrap();
    assert_ne!(direct, first);
    let hooks = |plugin: &Path| std::fs::read_to_string(plugin.join("hooks/hooks.json")).unwrap();
    assert_eq!(
        hooks(&direct),
        hooks(&first),
        "what a direct session is given"
    );
    assert_eq!(
        plugin("p1").unwrap(),
        first,
        "the same hooks, the same folder"
    );

    let everyone = data.join("packs/all");
    std::fs::create_dir_all(&everyone).unwrap();
    let text = serde_json::json!({"id": "all", "name": "all", "confirmed": true,
        "hooks": [{"event": "stop", "command": "say done"}]});
    std::fs::write(everyone.join("pack.json"), text.to_string()).unwrap();
    let (one, other) = (plugin("p1").unwrap(), plugin("p2").unwrap());
    assert!(one != other && one != first);
    assert!(hooks(&one).contains("say done") && hooks(&other).contains("say done"));
    assert!(
        !hooks(&first).contains("say done"),
        "a running session keeps its own"
    );
    std::fs::remove_dir_all(&data).ok();
}

/// Two sessions whose roles alone differ do not share a plugin folder: each
/// launch would rewrite the other's `agents/`.
#[test]
fn the_roles_count_in_the_plugins_name() {
    let data = temp();
    let pack = data.join("packs/team");
    std::fs::create_dir_all(&pack).unwrap();
    let write = |name: &str| {
        let text = serde_json::json!({
            "id": "team", "name": "团队包", "projects": ["p1"],
            "roles": [{"id": "triager", "name": name, "permission": "ask"}],
        });
        std::fs::write(pack.join("pack.json"), text.to_string()).unwrap();
    };
    let plugin = |project: &str| {
        let project = Some(project);
        mount(&data, "claude", None, Mount::ClaudePlugin { project })
            .unwrap()
            .unwrap()
    };
    write("分拣");
    let (first, other) = (plugin("p1"), plugin("p2"));
    assert_ne!(first, other);
    assert!(first.join("agents/triager.md").is_file());
    assert!(!other.join("agents/triager.md").exists());
    assert_eq!(plugin("p1"), first, "the same roles, the same folder");
    write("改了名");
    assert_ne!(plugin("p1"), first);
    std::fs::remove_dir_all(&data).ok();
}

/// The copies a direct Codex session made of a pack's skills leave a project the
/// pack is not for; one that is, the built-in ones and the user's own stay.
#[test]
fn copies_of_a_pack_leave_a_project_it_is_not_for() {
    let (data, project) = (temp(), temp());
    limited_pack(&data);
    git_init(&project);
    let direct = Mount::CodexProject {
        project: Some("p1"),
    };
    mount(&data, "codex", Some(&project), direct).unwrap();
    let own = project.join(".agents/skills/mine");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("SKILL.md"), "x").unwrap();
    let all = project_copies(&project);
    let gone = std::cell::RefCell::new(Vec::new());
    let drop_for = |id: &str| {
        let (packs, _) = crate::extensions::packs::load(&data);
        drop_closed_copies(&data, &packs, &project, id, &|dir| {
            let name = dir.file_name().unwrap().to_string_lossy().into_owned();
            gone.borrow_mut().push(name);
            std::fs::remove_dir_all(dir).map_err(|e| e.to_string())
        })
        .unwrap();
    };
    drop_for("p1");
    assert_eq!(
        (project_copies(&project), gone.borrow().len()),
        (all.clone(), 0)
    );
    drop_for("p2");
    assert_eq!(*gone.borrow(), ["standup", "triage"]);
    assert_eq!(project_copies(&project).len(), all.len() - 2);
    assert!(own.join("SKILL.md").is_file());
    let exclude = std::fs::read_to_string(project.join(".git/info/exclude")).unwrap();
    assert!(!exclude.contains("triage"), "{exclude}");

    // A pack that was removed is for nobody.
    let direct = Mount::CodexProject {
        project: Some("p1"),
    };
    mount(&data, "codex", Some(&project), direct).unwrap();
    std::fs::remove_dir_all(data.join("packs/team")).unwrap();
    drop_for("p1");
    assert_eq!(project_copies(&project).len(), all.len() - 2);
    for dir in [&data, &project] {
        std::fs::remove_dir_all(dir).ok();
    }
}
