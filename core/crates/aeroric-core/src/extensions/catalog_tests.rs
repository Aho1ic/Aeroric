//! All in temporary folders; nothing reads the real home or a real project.

use std::path::{Path, PathBuf};

use aeroric_protocol::skills::{MountReason, SkillSource};

use super::*;
use crate::extensions::builtin_skills::{
    self as builtin, LearnedEntry, LearnedIndex, SkillSettings,
};

fn temp() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aeroric-catalog-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn skill(dir: &Path, description: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: x\ndescription: \"{description}\"\n---\n\n# body\n"),
    )
    .unwrap();
}

/// A launch of project `p1` with an Agent configuration.
fn launch(family: ProtocolFamily) -> Target<'static> {
    Target {
        family,
        remote: false,
        managed: true,
        project: Some("p1"),
    }
}

/// The projects Aeroric has, by id.
fn register(data: &Path, projects: &[(&str, &Path)]) {
    let listed = projects
        .iter()
        .map(|(id, path)| serde_json::json!({"id": id, "path": path}));
    let listed = serde_json::Value::Array(listed.collect());
    std::fs::write(data.join("projects.json"), listed.to_string()).unwrap();
}

fn learned(data: &Path, name: &str, version: u32, project: Option<&Path>) {
    let dir = builtin::learned_dir(data)
        .join(name)
        .join(format!("v{version}"));
    skill(&dir, &format!("{name} 第 {version} 版"));
    builtin::write_learned_index(
        data,
        &LearnedIndex {
            skills: vec![LearnedEntry {
                name: name.into(),
                dir,
                version,
                global: project.is_none(),
                project_path: project.map(Path::to_path_buf),
            }],
        },
    )
    .unwrap();
}

/// Four sources, each projected with its own version, hash and place; a
/// built-in skill lives in the App and says so.
#[test]
fn every_source_is_listed_with_its_version() {
    let (data, home, project) = (temp(), temp(), temp());
    learned(&data, "csv-bom", 2, None);
    skill(&home.join(".claude/skills/my-review"), "我自己的审查清单");
    let plugin_root = home.join("plugin-cache/tools/1.2.0");
    skill(&plugin_root.join("skills/lint"), "插件里的 lint");
    std::fs::create_dir_all(home.join(".claude/plugins")).unwrap();
    std::fs::write(
        home.join(".claude/plugins/installed_plugins.json"),
        serde_json::to_vec(&serde_json::json!({
            "version": 2,
            "plugins": {"tools@market": [{"installPath": plugin_root, "version": "1.2.0"}]}
        }))
        .unwrap(),
    )
    .unwrap();

    let all = catalog(&data, Some(("p1", &project)), &[], Some(&home));
    let of = |source| all.iter().filter(move |s| s.source == source);
    assert_eq!(of(SkillSource::Builtin).count(), builtin::catalog().len());
    let first = of(SkillSource::Builtin)
        .find(|s| s.id == "brainstorming")
        .unwrap();
    assert!(first.embedded && first.path.is_none() && first.active);
    // H2: the command-line skill is for a harness with no tools; all four
    // have them, so it goes to none and says so.
    let cli = of(SkillSource::Builtin)
        .find(|s| s.id == builtin::CLI_SKILL)
        .unwrap();
    assert!(!cli.active && cli.harnesses.is_empty(), "{cli:?}");
    assert!(cli.note.as_deref().unwrap().contains("没有 Aeroric 工具"));
    assert_eq!(first.version, BUILTIN_VERSION);
    assert_eq!(first.content_hash, builtin::content_hash());

    let csv = of(SkillSource::Learned).next().unwrap();
    assert_eq!((csv.id.as_str(), csv.version.as_str()), ("csv-bom", "v2"));
    assert_eq!(csv.summary, "csv-bom 第 2 版");
    assert_eq!(csv.content_hash.len(), 12);
    assert!(csv.active);

    let mine = of(SkillSource::User).next().unwrap();
    assert_eq!(mine.id, "my-review");
    assert_eq!(mine.harnesses, vec!["claude"]);
    assert_eq!(mine.summary, "我自己的审查清单");

    let lint = of(SkillSource::Plugin).next().unwrap();
    assert_eq!(
        (lint.id.as_str(), lint.version.as_str()),
        ("tools:lint", "1.2.0")
    );

    // What a Claude launch is given: all four; Codex gets no plugin.
    let claude = plan(
        &data,
        "claude",
        Scope::Managed(Some("p1")),
        Some(&project),
        Some(&home),
    );
    let reasons: BTreeSet<(SkillSource, MountReason)> =
        claude.iter().map(|m| (m.source, m.reason)).collect();
    assert_eq!(
        reasons,
        BTreeSet::from([
            (SkillSource::Builtin, MountReason::Default),
            (SkillSource::Learned, MountReason::Accepted),
            (SkillSource::User, MountReason::UserFolder),
            (SkillSource::Plugin, MountReason::Plugin),
        ])
    );
    let codex = plan(
        &data,
        "codex",
        Scope::Managed(Some("p1")),
        Some(&project),
        Some(&home),
    );
    assert!(codex
        .iter()
        .all(|m| m.source != SkillSource::Plugin && m.source != SkillSource::User));
}

/// A name in two sources is listed twice; each says which wins, and what a
/// launch is given follows the same rule as mounting.
/// The page opens the whole of it, so a header over several lines is read as
/// such, and one that is cut says so.
#[test]
fn a_description_is_read_to_its_end() {
    let said = |front: &str| described(format!("---\n{front}\n---\nbody").as_bytes()).0;
    for (front, expected) in [
        ("description: >\n  One\n  two.\nname: x", "One two."),
        ("description: |-\n  One\n\n  two.", "One two."),
        ("description: plain", "plain"),
        ("description: \"quoted: yes\"", "quoted: yes"),
        // No good YAML, and common.
        ("name: x\ndescription: Use when: always", "Use when: always"),
        ("name: x", ""),
    ] {
        assert_eq!(said(front), expected, "{front}");
    }
    let long = said(&format!("description: {}", "字".repeat(SUMMARY_CHARS + 1)));
    assert_eq!(long.chars().count(), SUMMARY_CHARS + 1);
    assert!(long.ends_with('…'));
}

#[test]
fn very_many_skills_are_listed_with_less_of_each() {
    let root = temp();
    let data = root.join("data");
    let mut skills = catalog(&data, None, &[], None);
    let whole = skills.clone();
    fit(&mut skills, json_size(&whole));
    assert_eq!(skills, whole);
    skills[0].summary = "字".repeat(SUMMARY_CHARS);
    fit(&mut skills, json_size(&whole));
    assert_eq!(skills.len(), whole.len());
    assert_eq!(skills[0].summary.chars().count(), SHORT_SUMMARY_CHARS + 1);
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn a_name_in_two_sources_says_which_wins() {
    let (data, home, project) = (temp(), temp(), temp());
    skill(
        &home.join(".claude/skills/brainstorming"),
        "我改过的头脑风暴",
    );
    learned(&data, "systematic-debugging", 1, None);
    let mut off = SkillSettings::default();
    off.disabled.insert("executing-plans".into());
    builtin::save_settings(&data, &off).unwrap();

    let all = catalog(&data, Some(("p1", &project)), &[], Some(&home));
    let named = |id: &str| -> Vec<&SkillDefinition> { all.iter().filter(|s| s.id == id).collect() };
    let brainstorming = named("brainstorming");
    assert_eq!(brainstorming.len(), 2);
    let built = brainstorming
        .iter()
        .find(|s| s.source == SkillSource::Builtin)
        .unwrap();
    assert_eq!(
        built.note.as_deref(),
        Some("在 Claude 里被你自己的同名技能盖过")
    );
    assert!(built.active, "the other harnesses still get it");
    assert!(!built.harnesses.contains(&"claude".to_string()));
    let debugging = named("systematic-debugging");
    let shadowed = debugging
        .iter()
        .find(|s| s.source == SkillSource::Learned)
        .unwrap();
    assert!(!shadowed.active);
    assert_eq!(shadowed.note.as_deref(), Some("被同名的内置技能盖过"));
    let plans = named("executing-plans");
    assert!(!plans[0].active);
    assert_eq!(plans[0].note.as_deref(), Some("已关闭"));

    let claude = plan(
        &data,
        "claude",
        Scope::Managed(Some("p1")),
        Some(&project),
        Some(&home),
    );
    let source = |id: &str| {
        claude
            .iter()
            .filter(|m| m.skill_id == id)
            .map(|m| m.source)
            .collect::<Vec<_>>()
    };
    assert_eq!(source("brainstorming"), vec![SkillSource::User]);
    assert_eq!(source("systematic-debugging"), vec![SkillSource::Builtin]);
    assert!(source("executing-plans").is_empty());
    let codex = plan(
        &data,
        "codex",
        Scope::Managed(Some("p1")),
        Some(&project),
        Some(&home),
    );
    assert_eq!(
        codex
            .iter()
            .filter(|m| m.skill_id == "brainstorming")
            .map(|m| m.source)
            .collect::<Vec<_>>(),
        vec![SkillSource::Builtin]
    );
}

/// A learned skill of one project is listed with where it applies, and a
/// launch of another is not given it, wherever that one lies.
#[test]
fn a_project_skill_applies_in_its_project_only() {
    let (data, home, project) = (temp(), temp(), temp());
    let other = project.join("other");
    std::fs::create_dir_all(other.join(".git")).unwrap();
    register(&data, &[("p1", &project), ("p2", &other)]);
    learned(&data, "deploy-steps", 1, Some(&project));
    let listed = |asked: Option<(&str, &Path)>| {
        let all = catalog(&data, asked, &[], Some(&home));
        all.into_iter().find(|s| s.id == "deploy-steps").unwrap()
    };
    let here = listed(Some(("p1", &project)));
    assert!(here.active && here.limited);
    assert_eq!(here.harnesses, HARNESSES);
    assert!(here.note.as_deref().unwrap().starts_with("只在项目 "));
    assert!(listed(None).active);
    assert!(!listed(Some(("p2", &other))).active);
    let given = |family, managed, id| {
        let target = Target {
            managed,
            project: Some(id),
            ..launch(family)
        };
        let scope = target.scope(&data);
        let all = plan(&data, "omp", scope, Some(&project), Some(&home));
        all.iter().any(|m| m.skill_id == "deploy-steps")
    };
    for family in ProtocolFamily::ALL {
        for managed in [true, false] {
            assert!(given(*family, managed, "p1"), "{family:?}");
            assert!(!given(*family, managed, "p2"), "{family:?}");
        }
    }

    // DSH reads the folder of the repository above the project, not its own.
    let repo = temp();
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let app = repo.join("app");
    register(&data, &[("p1", &app)]);
    learned(&data, "deploy-steps", 1, Some(&app));
    let below = listed(Some(("p1", &app)));
    assert_eq!(below.harnesses, ["claude", "codex", "omp"]);
    assert!(below.note.unwrap().contains("DSH 只读仓库最上层"));
    assert!(!given(ProtocolFamily::Dsh, true, "p1"));
    assert!(given(ProtocolFamily::Omp, true, "p1"));
    for dir in [&data, &home, &project, &repo] {
        std::fs::remove_dir_all(dir).ok();
    }
}

/// Where sessions of other projects would read the copies too, the page says who
/// is not given a limited skill, and the launch is not either.
#[test]
fn a_skill_other_projects_would_read_says_who_goes_without() {
    let (data, home, repo) = (temp(), temp(), temp());
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let app = repo.join("app");
    let pack = packs::dir(&data).join("team");
    skill(&pack.join("skills/triage"), "分拣议题");
    let manifest = serde_json::json!({"id": "team", "name": "team", "projects": ["p1"],
        "skills": ["triage"]});
    std::fs::write(pack.join(packs::MANIFEST), manifest.to_string()).unwrap();
    let rows = |folder: &Path| {
        register(&data, &[("p1", folder), ("p2", &app)]);
        learned(&data, "deploy-steps", 1, Some(folder));
        let all = catalog(
            &data,
            Some(("p1", folder)),
            &["p1".to_string()],
            Some(&home),
        );
        let limited: Vec<_> = all.into_iter().filter(|s| s.limited).collect();
        assert_eq!(limited.len(), 2);
        limited
    };
    for (folder, why) in [(&home, "你的个人文件夹"), (&repo, "还有别的项目")] {
        for row in rows(folder) {
            assert_eq!(row.harnesses, ["claude", "codex"], "{}", row.id);
            let note = row.note.unwrap();
            let who = "Codex 预设、OMP 和 DSH 里没有：";
            assert!(note.contains(who) && note.contains(why), "{note}");
        }
    }
    for family in ProtocolFamily::ALL {
        let scope = launch(*family).scope(&data);
        let shared = matches!(scope, Scope::Shared(_));
        assert_eq!(shared, *family != ProtocolFamily::Claude, "{family:?}");
    }
    // In a repository of its own a session looks no further up.
    std::fs::create_dir_all(app.join(".git")).unwrap();
    for row in rows(&repo) {
        assert_eq!(row.harnesses, HARNESSES, "{}", row.id);
    }
    for dir in [&data, &home, &repo] {
        std::fs::remove_dir_all(dir).ok();
    }
}

/// Each launch keeps what it was given: a skill upgraded mid-session shows
/// the old version for the launch before; a turn reads the launch it ran
/// under; only the last 20 launches stay; no folder, nothing kept.
#[test]
fn each_launch_keeps_the_versions_it_had() {
    let (data, home, project) = (temp(), temp(), temp());
    learned(&data, "csv-bom", 1, None);
    let log = MountLog::default();
    log.note(
        "task-1",
        "claude",
        launch(ProtocolFamily::Claude),
        Some(&project),
        Some(&home),
        10,
    );
    assert!(
        log.launches("task-1").is_empty(),
        "no folder set: nothing kept"
    );

    log.set_dir(data.clone());
    log.note(
        "task-1",
        "claude",
        launch(ProtocolFamily::Claude),
        Some(&project),
        Some(&home),
        10,
    );
    learned(&data, "csv-bom", 2, None);
    log.note(
        "task-1",
        "claude",
        launch(ProtocolFamily::Claude),
        Some(&project),
        Some(&home),
        20,
    );
    let launches = log.launches("task-1");
    let version = |i: usize| {
        launches[i]
            .skills
            .iter()
            .find(|m| m.skill_id == "csv-bom")
            .map(|m| m.version.clone())
    };
    assert_eq!(version(0).as_deref(), Some("v1"));
    assert_eq!(version(1).as_deref(), Some("v2"));
    assert_eq!(launches[0].harness, "claude");
    assert_eq!(log.at("task-1", 15).unwrap().at_ms, 10);
    assert_eq!(log.at("task-1", 25).unwrap().at_ms, 20);
    assert_eq!(
        log.at("task-1", 5).unwrap().at_ms,
        10,
        "none before: the first"
    );
    assert!(log.at("task-2", 5).is_none());
    assert_ne!(
        fingerprint(&launches[0].skills),
        fingerprint(&launches[1].skills)
    );
    assert!(fingerprint(&launches[0].skills)
        .starts_with(&format!("{} 个 · ", launches[0].skills.len())));

    for at in 0..25 {
        log.note(
            "task-1",
            "codex",
            launch(ProtocolFamily::Codex),
            Some(&project),
            Some(&home),
            100 + at,
        );
    }
    assert_eq!(log.launches("task-1").len(), 20);
    // An id that is not a plain file name is kept under its hash.
    let codex = launch(ProtocolFamily::Codex);
    log.note("../evil", "codex", codex, None, Some(&home), 1);
    assert_eq!(log.launches("../evil").len(), 1);
    assert!(!data.join("evil.json").exists());
    assert_eq!(harness_of("claude-code"), "claude");
    assert_eq!(harness_of("codex"), "codex");
}

/// 2026-12-22: what a capability pack brings is mounted, so it is listed and
/// recorded too; its content counts in a rerun's fingerprint. A pack that is
/// off says so and reaches no session; the user's own name wins.
#[test]
fn a_packs_skills_and_commands_are_listed_and_recorded() {
    let (data, home, project) = (temp(), temp(), temp());
    let pack = packs::dir(&data).join("team");
    skill(&pack.join("skills/triage"), "分拣议题");
    let write = |enabled: bool| {
        std::fs::write(
            pack.join(packs::MANIFEST),
            serde_json::to_vec(&serde_json::json!({
                "id": "team", "name": "团队包", "enabled": enabled,
                "skills": ["triage", "gone"],
                "commands": [{"name": "standup", "description": "写日报", "body": "写今天的日报"}],
            }))
            .unwrap(),
        )
        .unwrap();
    };
    write(true);
    let of_pack = |list: Vec<SkillDefinition>| -> Vec<SkillDefinition> {
        list.into_iter()
            .filter(|s| s.source == SkillSource::Pack)
            .collect()
    };
    let listed = of_pack(catalog(&data, Some(("p1", &project)), &[], Some(&home)));
    let row = |id: &str| listed.iter().find(|s| s.id == id).unwrap().clone();
    assert_eq!(listed.len(), 3);
    assert!(row("triage").active && row("standup").active);
    assert_eq!(row("triage").summary, "分拣议题");
    assert_eq!(row("standup").summary, "写日报");
    assert_eq!(row("triage").version, "插件“团队包”");
    assert!(!row("gone").active && row("gone").note.unwrap().contains("SKILL.md"));

    let mounted = |harness: &str| {
        plan(
            &data,
            harness,
            Scope::Managed(Some("p1")),
            Some(&project),
            Some(&home),
        )
        .into_iter()
        .filter(|s| s.reason == MountReason::Pack)
        .map(|s| s.skill_id)
        .collect::<Vec<_>>()
    };
    assert_eq!(mounted("codex"), ["standup", "triage"]);
    let before = fingerprint(&plan(
        &data,
        "codex",
        Scope::Managed(Some("p1")),
        Some(&project),
        Some(&home),
    ));
    skill(&pack.join("skills/triage"), "分拣议题，换了写法");
    let after = fingerprint(&plan(
        &data,
        "codex",
        Scope::Managed(Some("p1")),
        Some(&project),
        Some(&home),
    ));
    assert_ne!(before, after);

    skill(&home.join(".claude/skills/triage"), "我自己的");
    assert_eq!(mounted("claude"), ["standup"]);
    write(false);
    assert!(mounted("codex").is_empty());
    assert!(
        of_pack(catalog(&data, Some(("p1", &project)), &[], Some(&home)))
            .iter()
            .all(|s| !s.active && s.note.is_some())
    );
    for dir in [&data, &home, &project] {
        std::fs::remove_dir_all(dir).ok();
    }
}

/// 2026-12-23: a pack for one project is listed and recorded as it is mounted:
/// for that project's sessions, of every harness, and for nobody else's.
#[test]
fn a_limited_packs_skill_is_listed_where_it_is_mounted() {
    let (data, home, project) = (temp(), temp(), temp());
    let write = |id: &str, projects: Option<&[&str]>| {
        let pack = packs::dir(&data).join(id);
        skill(&pack.join("skills/triage"), "分拣议题");
        let mut manifest = serde_json::json!({
            "id": id, "name": id, "enabled": true, "skills": ["triage"],
        });
        if let Some(projects) = projects {
            manifest["projects"] = serde_json::json!(projects);
        }
        std::fs::write(pack.join(packs::MANIFEST), manifest.to_string()).unwrap();
    };
    write("a-team", Some(&["p1"]));
    let listed = |project: Option<(&str, &Path)>| {
        catalog(&data, project, &["p1".to_string()], Some(&home))
            .into_iter()
            .filter(|s| s.source == SkillSource::Pack)
            .collect::<Vec<_>>()
    };
    for asked in [Some(("p1", project.as_path())), None] {
        let row = &listed(asked)[0];
        assert_eq!(row.harnesses, HARNESSES, "{asked:?}");
        assert!(row.active && row.limited && row.note.is_none(), "{row:?}");
    }
    let row = &listed(Some(("p2", &project)))[0];
    assert!(row.harnesses.is_empty() && !row.active);
    assert!(row.note.as_ref().unwrap().contains("不包括这个项目"));

    // The first of its projects was removed: asked as the one that is left.
    write("a-team", Some(&["gone", "p1"]));
    assert_eq!(listed(None)[0].harnesses, HARNESSES);
    write("a-team", Some(&["gone"]));
    let row = &listed(None)[0];
    assert!(row.harnesses.is_empty() && !row.active);
    assert_eq!(row.note.as_deref(), Some("选的项目都已移除"));
    write("a-team", Some(&["p1"]));

    let given = |scope: Scope| {
        plan(&data, "claude", scope, Some(&project), Some(&home))
            .into_iter()
            .filter(|s| s.source == SkillSource::Pack)
            .map(|s| s.version)
            .collect::<Vec<_>>()
    };
    for own in [Scope::Session(Some("p1")), Scope::Managed(Some("p1"))] {
        assert_eq!(given(own), ["插件“a-team”"]);
    }
    for other in [Scope::Session(Some("p2")), Scope::Managed(Some("p2"))] {
        assert!(given(other).is_empty());
    }

    // One for every project with a skill of the same name: the first has it in
    // the direct sessions of the project, and the home, where this one is for
    // the others, is not given a second.
    write("b-all", None);
    assert_eq!(given(Scope::Session(Some("p1"))), ["插件“a-team”"]);
    assert_eq!(given(Scope::Managed(Some("p1"))), ["插件“b-all”"]);
    let rows = listed(Some(("p1", &project)));
    let said = |id: &str| {
        let row = rows.iter().find(|r| r.version.contains(id)).unwrap();
        (row.harnesses.clone(), row.note.clone().unwrap())
    };
    let (harnesses, note) = said("a-team");
    assert_eq!(harnesses, ["claude", "codex"]);
    assert!(note.starts_with("只给直连的 Claude 和 Codex：同名技能已由“b-all”"));
    let (harnesses, note) = said("b-all");
    assert_eq!(harnesses, ["omp", "dsh"]);
    assert!(note.contains("同名技能已由“a-team”提供"), "{note}");
    for dir in [&data, &home, &project] {
        std::fs::remove_dir_all(dir).ok();
    }
}
