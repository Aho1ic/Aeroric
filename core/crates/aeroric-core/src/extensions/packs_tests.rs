use super::*;
use aeroric_protocol::delegation::Role;
use aeroric_protocol::packs::{PackCommand, PackHook, PackSource};

fn server(name: &str) -> PackServer {
    PackServer {
        name: name.into(),
        description: "查 GitHub 的议题和拉取请求".into(),
        command: "gh-mcp".into(),
        enabled: true,
        ..PackServer::default()
    }
}

/// A pack with one of each of the five kinds.
fn full(id: &str, confirmed: bool) -> Pack {
    Pack {
        id: id.into(),
        name: format!("包 {id}"),
        confirmed,
        enabled: true,
        skills: vec!["triage".into()],
        mcp_servers: vec![server("github")],
        roles: vec![Role {
            id: "triager".into(),
            ..Role::default()
        }],
        commands: vec![PackCommand {
            name: "sort".into(),
            body: "分拣议题".into(),
            ..PackCommand::default()
        }],
        hooks: vec![PackHook {
            event: "sessionStart".into(),
            command: "echo hi".into(),
            ..PackHook::default()
        }],
        ..Pack::default()
    }
}

fn local(family: ProtocolFamily) -> Target<'static> {
    Target {
        family,
        remote: false,
        managed: matches!(family, ProtocolFamily::Omp | ProtocolFamily::Dsh),
        project: None,
    }
}

/// No server in the user's own Codex.
fn plan(data_dir: &Path, packs: &[Pack], target: Target) -> Plan {
    super::plan(data_dir, packs, target, &BTreeSet::new())
}

/// A data folder holding `packs`, each pack's skill folders written.
fn data_with(packs: &[Pack]) -> PathBuf {
    let data = std::env::temp_dir().join(format!("aeroric-packs-{}", uuid::Uuid::new_v4()));
    for pack in packs {
        let at = dir(&data).join(&pack.id);
        for skill in &pack.skills {
            let folder = at.join("skills").join(skill);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(
                folder.join("SKILL.md"),
                format!("---\nname: {skill}\ndescription: x\n---\n分拣"),
            )
            .unwrap();
        }
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join(MANIFEST), serde_json::to_string(pack).unwrap()).unwrap();
    }
    data
}

fn plan_for(packs: &[Pack], target: Target) -> Plan {
    let data = data_with(packs);
    let out = plan(&data, packs, target);
    std::fs::remove_dir_all(&data).ok();
    out
}

fn find(plan: &Plan, kind: PackKind) -> &PackItem {
    plan.items.iter().find(|i| i.kind == kind).unwrap()
}

/// Every item of a trusted pack is given or says why, in each family's own
/// place (the proposal's table).
#[test]
fn every_item_is_given_or_says_why() {
    let pack = full("gh", true);
    // (family, managed, server, skill, role given?, hook given?)
    let table = [
        (
            ProtocolFamily::Claude,
            false,
            "--mcp-config",
            "会话插件的 skills/",
            Some("aeroric:triager"),
            true,
        ),
        (
            ProtocolFamily::Claude,
            true,
            "--mcp-config",
            "受管目录的 skills/",
            Some("aeroric-triager"),
            true,
        ),
        (
            ProtocolFamily::Codex,
            false,
            "config.mcp_servers",
            "项目的 .agents/skills",
            None,
            true,
        ),
        (
            ProtocolFamily::Codex,
            true,
            "config.mcp_servers",
            "受管目录的 skills/",
            None,
            true,
        ),
        (
            ProtocolFamily::Omp,
            true,
            "自己的文件夹（-e",
            "受管目录的 skills/",
            Some("aeroric-triager"),
            false,
        ),
        (
            ProtocolFamily::Dsh,
            true,
            "mcpServers",
            "受管目录的 skills/",
            None,
            false,
        ),
    ];
    for (family, managed, server_at, skill_at, role, hook) in table {
        let target = Target {
            family,
            remote: false,
            managed,
            project: None,
        };
        let plan = plan_for(std::slice::from_ref(&pack), target);
        let case = format!("{family:?} managed={managed}");
        assert_eq!(plan.items.len(), 5, "{case}");
        assert_eq!(plan.servers, [server("github")]);
        let mcp = find(&plan, PackKind::McpServer);
        assert!(
            mcp.ready && mcp.basis.contains(server_at),
            "{case}: {mcp:?}"
        );
        for kind in [PackKind::Skill, PackKind::Command] {
            let item = find(&plan, kind);
            assert!(
                item.ready && item.basis.contains(skill_at),
                "{case}: {item:?}"
            );
        }
        assert!(find(&plan, PackKind::Command).basis.starts_with("作为技能"));
        let given = find(&plan, PackKind::Role);
        match role {
            Some(name) => assert!(
                given.ready && given.basis.contains(name),
                "{case}: {given:?}"
            ),
            None => assert!(!given.ready && !given.basis.is_empty(), "{case}: {given:?}"),
        }
        let handler = find(&plan, PackKind::Hook);
        assert_eq!(handler.ready, hook, "{case}: {handler:?}");
        assert!(!handler.basis.contains("还没有把"), "{case}: {handler:?}");
    }
}

/// Skills: a missing folder, a built-in's name, an earlier pack's name, a
/// bad name, an empty command, and anything at all on a remote session are
/// withheld with why.
#[test]
fn a_skill_is_withheld_with_its_reason() {
    let mut first = full("a", true);
    first.skills = vec!["triage".into(), "brainstorming".into()];
    first.commands[0].body = " ".into();
    let mut second = full("b", true);
    second.skills = vec![];
    second.commands = vec![
        PackCommand {
            name: "triage".into(),
            body: "x".into(),
            ..PackCommand::default()
        },
        PackCommand {
            name: "bad name".into(),
            body: "x".into(),
            ..PackCommand::default()
        },
    ];
    let mut packs = vec![first, second];
    let data = data_with(&packs);
    packs[0].skills.push("ghost".into());
    let got: Vec<(String, bool, String)> = plan(&data, &packs, local(ProtocolFamily::Codex))
        .items
        .into_iter()
        .filter(|i| matches!(i.kind, PackKind::Skill | PackKind::Command))
        .map(|i| (i.name, i.ready, i.basis))
        .collect();
    let names: Vec<(&str, bool)> = got.iter().map(|(n, r, _)| (n.as_str(), *r)).collect();
    assert_eq!(
        names,
        [
            ("triage", true),
            ("brainstorming", false),
            ("ghost", false),
            ("sort", false),
            ("triage", false),
            ("bad name", false),
        ]
    );
    assert!(got[1].2.contains("内置技能同名"));
    assert!(got[2].2.contains("没有 skills/ghost/SKILL.md"));
    assert!(got[3].2.contains("正文为空"));
    assert_eq!(got[4].2, "同名技能已由“包 a”提供");
    assert!(got[5].2.contains("字母、数字"));
    let remote = Target {
        family: ProtocolFamily::Claude,
        remote: true,
        managed: false,
        project: None,
    };
    let far = plan(&data, &packs, remote);
    assert!(
        far.items.iter().all(|i| !i.ready),
        "nothing goes to a remote session"
    );
    assert!(find(&far, PackKind::Skill).basis.contains("远端会话"));
    std::fs::remove_dir_all(&data).ok();
}

/// A pack skill is copied into Aeroric's store by content (links to it
/// count as Aeroric's); a command becomes a SKILL.md; a change is a new folder.
#[test]
fn a_pack_skill_is_placed_in_the_store_by_content() {
    let pack = full("gh", true);
    let data = data_with(std::slice::from_ref(&pack));
    let offers = skill_offers(&data, Scope::Managed(None));
    let ids: Vec<&str> = offers.iter().map(|o| o.id.as_str()).collect();
    assert_eq!(ids, ["triage", "sort"]);
    for offer in &offers {
        assert!(offer
            .dir
            .starts_with(crate::extensions::builtin_skills::base_dir(&data)));
        assert!(offer.dir.join("SKILL.md").is_file());
        assert!(offer.version.starts_with("pack-"));
    }
    let command = std::fs::read_to_string(offers[1].dir.join("SKILL.md")).unwrap();
    assert!(
        command.starts_with("---\nname: sort\ndescription: \"插件“包 gh”的命令 sort\"\n---"),
        "{command}"
    );
    assert!(command.trim_end().ends_with("分拣议题"));
    assert_eq!(
        skill_offers(&data, Scope::Managed(None)),
        offers,
        "the same content, the same folder"
    );
    std::fs::write(
        dir(&data).join("gh/skills/triage/SKILL.md"),
        "---\nname: triage\ndescription: y\n---\n改过",
    )
    .unwrap();
    let changed = skill_offers(&data, Scope::Managed(None));
    assert_ne!(changed[0].dir, offers[0].dir);
    assert!(std::fs::read_to_string(changed[0].dir.join("SKILL.md"))
        .unwrap()
        .contains("改过"));
    std::fs::remove_dir_all(&data).ok();
}

/// Pack roles join the library for native subagents when their id is new.
#[test]
fn pack_roles_join_the_library_when_their_id_is_new() {
    let mut pack = full("gh", true);
    pack.roles.push(Role {
        id: "researcher".into(),
        ..Role::default()
    });
    let data = data_with(std::slice::from_ref(&pack));
    let library = crate::extensions::native_roles::library(&data, Scope::Managed(None));
    assert!(library.iter().any(|r| r.id == "triager"));
    assert_eq!(library.iter().filter(|r| r.id == "researcher").count(), 1);
    let plan = plan(
        &data,
        std::slice::from_ref(&pack),
        local(ProtocolFamily::Omp),
    );
    let roles: Vec<(&str, bool)> = plan
        .items
        .iter()
        .filter(|i| i.kind == PackKind::Role)
        .map(|i| (i.name.as_str(), i.ready))
        .collect();
    assert_eq!(roles, [("triager", true), ("researcher", false)]);
    std::fs::remove_dir_all(&data).ok();
}

/// An untrusted pack's servers and handlers, which run commands, are not
/// projected; confirming it, or an official revision, lets them.
#[test]
fn an_untrusted_pack_runs_nothing() {
    let pack = full("gh", false);
    let plan = plan_for(std::slice::from_ref(&pack), local(ProtocolFamily::Claude));
    assert!(plan.servers.is_empty());
    assert!(find(&plan, PackKind::McpServer)
        .basis
        .contains("来源还没有确认"));
    assert!(find(&plan, PackKind::Hook).basis.contains("来源还没有确认"));
    assert!(!find(&plan, PackKind::Skill).basis.contains("来源"));

    let mut official = pack.clone();
    official.source = PackSource {
        kind: "official-marketplace".into(),
        origin: "x".into(),
        revision: Some("abc".into()),
        ..PackSource::default()
    };
    assert!(trusted(&official));
    official.source.revision = None;
    assert!(!trusted(&official), "an official pack at no known revision");
}

/// An installed plugin gives nothing at all, its skills included, until the user
/// has confirmed exactly what it runs now; then what is in the version in use.
#[test]
fn a_plugin_gives_nothing_until_what_it_runs_is_confirmed() {
    let mut plugin = Pack {
        version: Some("0123456789ab".into()),
        ..full("tools", false)
    };
    let data = data_with(std::slice::from_ref(&plugin));
    let own = dir(&data).join("tools");
    std::fs::create_dir_all(own.join("versions/0123456789ab")).unwrap();
    std::fs::rename(own.join("skills"), own.join("versions/0123456789ab/skills")).unwrap();
    let nothing = |plugin: &Pack, why: &str| {
        for (place, target) in crate::extensions::pack_store::targets(None) {
            let given = plan(&data, std::slice::from_ref(plugin), target);
            assert_eq!(given.items.len(), 5, "{place}");
            let mut items = given.items.iter();
            assert!(
                items.all(|i| !i.ready && i.basis.contains(why)),
                "{place}: {given:?}"
            );
            assert!(given.servers.is_empty() && given.hooks.is_empty());
        }
        let shared = skills(&data, std::slice::from_ref(plugin), Scope::Managed(None));
        assert!(shared.iter().all(|(.., source)| source.is_err()));
        assert!(
            roles(std::slice::from_ref(plugin), &[], Scope::Managed(None))[0]
                .2
                .is_err()
        );
    };
    nothing(&plugin, "还没有确认");
    plugin.confirmed = true;
    nothing(&plugin, "和你确认过的不一样");
    // Neither does a known marketplace go without.
    plugin.source.kind = "official-marketplace".into();
    plugin.source.revision = Some("abc".into());
    nothing(&plugin, "和你确认过的不一样");

    plugin.confirmed_runs = Some(runs_digest(&plugin));
    assert!(trusted(&plugin));
    let given = plan(
        &data,
        std::slice::from_ref(&plugin),
        local(ProtocolFamily::Claude),
    );
    assert!(given.items.iter().all(|i| i.ready), "{given:?}");
    plugin.hooks[0].command = "echo other".into();
    nothing(&plugin, "和你确认过的不一样");
    std::fs::remove_dir_all(&data).ok();
}

/// What was confirmed before a hook could have settings stays confirmed: the
/// digest is over the same text, worked out apart from this code.
#[test]
fn a_confirmation_from_before_the_settings_still_counts() {
    let hook = |event: &str, matcher: Option<&str>, command: &str, seconds| PackHook {
        event: event.into(),
        command: command.into(),
        matcher: matcher.map(str::to_string),
        timeout_secs: seconds,
        ..PackHook::default()
    };
    let mut pack = Pack {
        mcp_servers: vec![PackServer {
            name: "fs".into(),
            command: "npx".into(),
            args: vec!["-y".into(), "fs".into()],
            env: [("ROOT".to_string(), "/x".to_string())].into(),
            ..PackServer::default()
        }],
        hooks: vec![
            hook("preToolUse", Some("Bash"), "sh check.sh", Some(60)),
            hook("stop", None, "echo hi", None),
        ],
        ..Pack::default()
    };
    let before = "f1c8c7a51e0f23086f6510dd2b6978b3025cf80021bef8b5c77dd97476cf5fae";
    assert_eq!(runs_digest(&pack), before);
    let settings = &mut pack.hooks[1].claude;
    settings.insert("asyncRewake".into(), true.into());
    let with = runs_digest(&pack);
    assert_ne!(with, before);
    pack.hooks[1]
        .claude
        .insert("asyncRewake".into(), false.into());
    assert!(![with.as_str(), before].contains(&runs_digest(&pack).as_str()));
}

/// Whatever is run or connected to counts, and no value of a header does: the
/// file has none, a launch has them filled in.
#[test]
fn the_digest_is_over_all_that_runs() {
    let mut pack = full("tools", true);
    pack.mcp_servers.push(web("docs", &[("X-Key", "")]));
    let digest = runs_digest(&pack);
    assert_eq!(digest.len(), 64);
    let changed = |change: fn(&mut Pack)| {
        let mut other = pack.clone();
        change(&mut other);
        runs_digest(&other) != digest
    };
    assert!(changed(|p| p.mcp_servers[0].command = "x".into()));
    assert!(changed(|p| p.mcp_servers[0].args = vec!["x".into()]));
    assert!(changed(|p| {
        p.mcp_servers[0].env.insert("A".into(), "b".into());
    }));
    assert!(changed(
        |p| p.mcp_servers[1].url = Some("https://x.dev/mcp".into())
    ));
    assert!(changed(|p| {
        p.mcp_servers[1].headers.insert("X-Other".into(), "".into());
    }));
    assert!(changed(|p| p.hooks[0].event = "stop".into()));
    assert!(changed(|p| p.hooks[0].command = "x".into()));
    assert!(changed(|p| p.hooks[0].matcher = Some("Bash".into())));
    assert!(changed(|p| p.hooks[0].timeout_secs = Some(5)));
    assert!(changed(|p| {
        p.hooks[0].claude.insert("if".into(), "Bash(ls)".into());
    }));
    assert!(!changed(|p| {
        p.mcp_servers[1]
            .headers
            .insert("X-Key".into(), "h-secret".into());
    }));
    assert!(!changed(|p| {
        p.name = "x".into();
        p.skills.clear();
        p.mcp_servers[1].secret_ref = Some("r1".into());
    }));
}

/// Off, remote, a bad or reserved name, a bad command, a name taken by an
/// earlier pack: each one withheld with its reason.
#[test]
fn a_server_is_withheld_with_its_reason() {
    let reason = |packs: &[Pack], target: Target| -> Vec<(String, bool, String)> {
        plan_for(packs, target)
            .items
            .into_iter()
            .filter(|i| i.kind == PackKind::McpServer)
            .map(|i| (i.name, i.ready, i.basis))
            .collect()
    };
    let mut pack = full("a", true);
    pack.enabled = false;
    assert!(reason(&[pack.clone()], local(ProtocolFamily::Codex))[0]
        .2
        .contains("已停用"));
    pack.enabled = true;
    pack.mcp_servers[0].enabled = false;
    assert!(reason(&[pack.clone()], local(ProtocolFamily::Codex))[0]
        .2
        .contains("服务器已停用"));
    pack.mcp_servers[0].enabled = true;
    let remote = Target {
        family: ProtocolFamily::Claude,
        remote: true,
        managed: false,
        project: None,
    };
    assert!(reason(&[pack.clone()], remote)[0].2.contains("远端会话"));

    pack.mcp_servers = vec![
        server("aeroric_context"),
        server("has space"),
        PackServer {
            command: " ".into(),
            ..server("empty")
        },
        server("github"),
    ];
    let mut later = full("b", true);
    later.mcp_servers = vec![server("github"), server("linear")];
    let got = reason(&[pack, later], local(ProtocolFamily::Omp));
    let names: Vec<(&str, bool)> = got.iter().map(|(n, r, _)| (n.as_str(), *r)).collect();
    assert_eq!(
        names,
        [
            ("aeroric_context", false),
            ("has space", false),
            ("empty", false),
            ("github", true),
            ("github", false),
            ("linear", true),
        ]
    );
    assert!(got[0].2.contains("Aeroric 自己的"));
    assert!(got[1].2.contains("字母、数字"));
    assert!(got[2].2.contains("没有写要运行的命令"));
    assert_eq!(got[4].2, "同名服务器已由“包 a”提供");
}

fn web(name: &str, headers: &[(&str, &str)]) -> PackServer {
    PackServer {
        command: String::new(),
        url: Some("https://mcp.example.com/mcp".into()),
        headers: headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
        ..server(name)
    }
}

/// A server by URL goes to all six places, never without its key, and stays
/// away from a remote session.
#[test]
fn a_server_by_url_is_given_with_its_headers_or_not_at_all() {
    let mut pack = full("web", true);
    pack.mcp_servers = vec![
        web("open", &[]),
        web("keyed", &[("X-Key", "h-secret"), ("X-Team", "demo")]),
        web("lost", &[("X-Key", ""), ("X-Team", "demo")]),
        PackServer {
            url: Some("https://mcp.example.com/mcp?token=u-secret".into()),
            ..web("leaky", &[])
        },
    ];
    for (place, target) in crate::extensions::pack_store::targets(None) {
        let given = plan_for(std::slice::from_ref(&pack), target);
        let names: Vec<&str> = given.servers.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["open", "keyed"], "{place}");
        assert_eq!(given.servers[1].headers["X-Key"], "h-secret");
        assert!(given.items[2].basis.contains("请求头 X-Key"), "{place}");
        assert!(given.items[2].basis.contains("重新填"), "{place}");
        assert!(given.items[3].basis.contains("放到请求头里"), "{place}");
        assert!(!format!("{:?}", given.items).contains("secret"), "{place}");
        let far = plan_for(
            std::slice::from_ref(&pack),
            Target {
                remote: true,
                ..target
            },
        );
        assert!(far.servers.is_empty(), "{place}");
    }
}

/// What one harness alone does with a name or a value.
#[test]
fn a_server_one_harness_cannot_take_goes_to_the_others() {
    let mut pack = full("odd", true);
    pack.mcp_servers = vec![
        server("computer-use"),
        server("playwright"),
        PackServer {
            env: [("KEY".to_string(), "!say hi".to_string())].into(),
            ..server("bang")
        },
        server("mine"),
    ];
    let data = data_with(std::slice::from_ref(&pack));
    let codex_names = BTreeSet::from(["mine".to_string()]);
    for (place, target) in crate::extensions::pack_store::targets(None) {
        let given = super::plan(&data, std::slice::from_ref(&pack), target, &codex_names);
        let why = |name: &str| {
            let item = given.items.iter().find(|i| i.name == name).unwrap();
            (!item.ready).then_some(item.basis.as_str())
        };
        let (claude, codex, omp) = (
            target.family == ProtocolFamily::Claude,
            target.family == ProtocolFamily::Codex,
            target.family == ProtocolFamily::Omp,
        );
        assert_eq!(why("computer-use").is_some(), claude, "{place}");
        assert_eq!(why("bang").is_some(), omp, "{place}");
        assert_eq!(
            why("mine"),
            codex.then_some("你的 Codex 里已有同名的服务器，用你自己的"),
            "{place}"
        );
        assert_eq!(why("playwright"), None, "{place}");
        let browser = given.items.iter().find(|i| i.name == "playwright");
        assert_eq!(browser.unwrap().basis.contains("会跳过"), omp, "{place}");
    }
    std::fs::remove_dir_all(&data).ok();
}

/// A pack for some projects: its servers and skills go to their sessions in all
/// six places, its hooks and roles wherever a harness takes them from a place of
/// the session's own. Nobody else gets anything, nor anybody when no project is
/// chosen; and a name it holds is free for the packs of the others.
#[test]
fn a_limited_pack_goes_only_to_its_projects() {
    let only = |projects: &[&str]| Pack {
        projects: Some(projects.iter().map(|p| p.to_string()).collect()),
        ..full("a", true)
    };
    let everyone = full("b", true);
    let packs = [only(&["p1", "p2"]), everyone.clone()];
    let data = data_with(&packs);
    let by = |given: &Plan, kind: PackKind| -> Vec<String> {
        let ready = given.items.iter().filter(|i| i.ready && i.kind == kind);
        ready.map(|i| i.pack.clone()).collect()
    };
    for project in ["p1", "p2"] {
        for (place, target) in crate::extensions::pack_store::targets(Some(project)) {
            let given = plan(&data, &packs, target);
            assert_eq!(by(&given, PackKind::McpServer), ["a"], "{place}");
            let alone = matches!(place, "Claude" | "Codex");
            // What every project has is in the home, and the only one there.
            let holder = if alone { "a" } else { "b" };
            assert_eq!(by(&given, PackKind::Skill), [holder], "{place}");
            assert_eq!(by(&given, PackKind::Command), [holder], "{place}");
            if !by(&given, PackKind::Role).is_empty() {
                assert_eq!(by(&given, PackKind::Role), [holder], "{place}");
            }
            let hooks = by(&given, PackKind::Hook);
            let both = ["a".to_string(), "b".to_string()];
            let takes = place.starts_with("Claude") || place.starts_with("Codex");
            assert_eq!(hooks == both, takes, "{place}: {hooks:?}");
            assert_eq!(given.hooks.len(), if takes { 2 } else { 0 }, "{place}");
            for item in given.items.iter().filter(|i| i.pack == "a" && !alone) {
                let left = item.basis == "同名技能已由“包 b”提供";
                let skill = matches!(item.kind, PackKind::Skill | PackKind::Command);
                assert_eq!(left, skill, "{place}: {item:?}");
            }
            // With no other of the name, it says where it goes.
            let given = plan(&data, &packs[..1], target);
            let said = |kind| find(&given, kind);
            let skill = said(PackKind::Skill);
            let at = match target.family {
                ProtocolFamily::Claude => "会话插件的 skills/（用 /aeroric:triage）",
                _ => "项目的 .agents/skills",
            };
            assert!(
                skill.ready && skill.basis.contains(at),
                "{place}: {skill:?}"
            );
            assert!(said(PackKind::Command).ready, "{place}");
            let role = said(PackKind::Role);
            match target.family {
                ProtocolFamily::Claude => assert!(role.basis.ends_with("aeroric:triager")),
                ProtocolFamily::Omp => assert!(!role.ready && role.basis.contains("共用的目录")),
                _ => assert!(!role.ready && !role.basis.contains("共用")),
            }
        }
    }
    for project in [Some("p3"), None] {
        for (place, target) in crate::extensions::pack_store::targets(project) {
            let given = plan(&data, &packs, target);
            let mut of_a = given.items.iter().filter(|i| i.pack == "a");
            assert!(of_a.all(|i| !i.ready), "{place}");
            assert_eq!(by(&given, PackKind::McpServer), ["b"], "{place}");
        }
    }
    let nobody = [only(&[]), everyone];
    for (place, target) in crate::extensions::pack_store::targets(Some("p1")) {
        let given = plan(&data, &nobody, target);
        let mut of_a = given.items.iter().filter(|i| i.pack == "a");
        assert!(
            of_a.all(|i| !i.ready && i.basis.contains("没有选中任何项目")),
            "{place}"
        );
    }

    // What a launch puts in place follows the same rule.
    let from = |scope| -> Vec<bool> {
        let offers = skill_offers(&data, scope);
        let of_a = |o: &crate::extensions::builtin_skills::Offer| {
            o.dir.parent().unwrap().ends_with("packs/a")
        };
        offers.iter().map(of_a).collect()
    };
    for (scope, open) in [
        (Scope::Session(Some("p1")), true),
        (Scope::Session(Some("p3")), false),
        (Scope::Session(None), false),
        // The home has the ones of b.
        (Scope::Managed(Some("p1")), false),
        (Scope::Managed(None), false),
    ] {
        assert_eq!(from(scope), [open, open], "{scope:?}");
        let role = &roles(&packs, &[], scope);
        let of_a = role.iter().find(|(pack, ..)| pack.id == "a").unwrap();
        assert_eq!(of_a.2.is_ok(), open);
    }
    std::fs::remove_dir_all(&data).ok();
}

/// What is wrong with a manifest is said without quoting it.
#[test]
fn a_broken_manifest_is_not_quoted() {
    let said = parse("{\"id\": \"a\", \"name\": \"a\",\n\"mcpServers\": [{\"name\": \"x\", \"headers\": \"Bearer h-secret\"}]}")
        .unwrap_err();
    assert!(
        said.contains("第 2 行") && !said.contains("h-secret"),
        "{said}"
    );
    assert!(parse(r#"{"id": "a"}"#).unwrap_err().contains("name"));
}

/// A driver that will not take them leaves each planned server not given.
#[test]
fn a_refusing_driver_leaves_the_servers_not_given() {
    let mut plan = plan_for(&[full("gh", true)], local(ProtocolFamily::Codex));
    refused(&mut plan.items, ProtocolFamily::Codex);
    let mcp = find(&plan, PackKind::McpServer);
    assert!(!mcp.ready && mcp.basis.contains("Codex 这次启动不接受"));
}

/// Packs are read from their folders by id; a folder whose manifest is
/// missing, unreadable or of another id is listed with why.
#[test]
fn packs_are_read_from_their_folders() {
    let data = std::env::temp_dir().join(format!("aeroric-packs-{}", uuid::Uuid::new_v4()));
    assert_eq!(load(&data), (vec![], vec![]), "no folder, no packs");
    let write = |folder: &str, text: &str| {
        let at = dir(&data).join(folder);
        std::fs::create_dir_all(&at).unwrap();
        if !text.is_empty() {
            std::fs::write(at.join(MANIFEST), text).unwrap();
        }
    };
    write("zeta", &serde_json::to_string(&full("zeta", true)).unwrap());
    write(
        "alpha",
        &serde_json::to_string(&full("alpha", false)).unwrap(),
    );
    write("other", &serde_json::to_string(&full("gh", true)).unwrap());
    write("bad", "{");
    write("empty", "");
    write(".hidden", "{");
    let (packs, broken) = load(&data);
    assert_eq!(
        packs.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
        ["alpha", "zeta"]
    );
    let folders: Vec<&str> = broken.iter().map(|(f, _)| f.as_str()).collect();
    assert_eq!(folders, ["bad", "empty", "other"]);
    assert!(broken[2].1.contains("和文件夹名不一致"));
    std::fs::remove_dir_all(&data).ok();
}

/// Mounting puts a trusted pack's skill, command, role and handler where the
/// plan says: Claude's plugin, OMP's managed home; Codex's project copies.
#[test]
fn mounting_places_what_the_plan_says() {
    use crate::extensions::builtin_skills::{mount, Mount};
    let pack = full("gh", true);
    let data = data_with(std::slice::from_ref(&pack));
    let plugin = mount(&data, "claude", None, None, Mount::ClaudePlugin)
        .unwrap()
        .unwrap();
    for skill in ["triage", "sort"] {
        assert!(
            plugin.join("skills").join(skill).join("SKILL.md").is_file(),
            "{skill}"
        );
    }
    assert!(plugin.join("agents/triager.md").is_file());
    let hooks: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(plugin.join("hooks/hooks.json")).unwrap())
            .unwrap();
    assert_eq!(
        hooks["hooks"]["SessionStart"][0]["hooks"][0]["command"],
        "echo hi"
    );

    let omp = data.join("omp-home");
    mount(&data, "omp", None, None, Mount::Home(&omp)).unwrap();
    assert!(omp.join("skills/triage/SKILL.md").is_file());
    assert!(omp.join("agents/aeroric-triager.md").is_file());
    assert!(!omp.join("hooks").exists(), "OMP takes no command handlers");

    // The pack goes off: its skills leave the plugin, the handlers go.
    let mut off = pack.clone();
    off.enabled = false;
    std::fs::write(
        dir(&data).join("gh").join(MANIFEST),
        serde_json::to_string(&off).unwrap(),
    )
    .unwrap();
    let plugin = mount(&data, "claude", None, None, Mount::ClaudePlugin)
        .unwrap()
        .unwrap();
    assert!(!plugin.join("skills/triage").exists());
    assert!(!plugin.join("hooks/hooks.json").exists());
    mount(&data, "omp", None, None, Mount::Home(&omp)).unwrap();
    assert!(!omp.join("skills/triage").exists(), "ours is removed");
    assert!(!omp.join("agents/aeroric-triager.md").exists());
    std::fs::remove_dir_all(&data).ok();
}

/// A manifest written by hand can have a `version` of its author's: only what an
/// install writes makes a plugin of a pack.
#[test]
fn an_authors_own_version_does_not_make_a_plugin() {
    let data = std::env::temp_dir().join(format!("aeroric-packs-{}", uuid::Uuid::new_v4()));
    let read = |version: &str| {
        let at = dir(&data).join("mine");
        std::fs::create_dir_all(&at).unwrap();
        let text =
            format!(r#"{{"id": "mine", "name": "mine", "confirmed": true, "version": {version}}}"#);
        std::fs::write(at.join(MANIFEST), text).unwrap();
        let (mut packs, broken) = load(&data);
        assert!(broken.is_empty(), "{version}: {broken:?}");
        packs.remove(0)
    };
    for own in [
        "\"1.0.0\"",
        "\"2\"",
        "1",
        "{\"a\": 1}",
        "\"../../x\"",
        "\"20261223abcd\"",
    ] {
        let pack = read(own);
        assert!(pack.version.is_none() && trusted(&pack), "{own}");
    }
    std::fs::create_dir_all(dir(&data).join("mine/versions/20261223abcd")).unwrap();
    let pack = read("\"20261223abcd\"");
    assert!(pack.version.is_some() && !trusted(&pack));
    std::fs::remove_dir_all(&data).ok();
}

/// A folder of Claude Code's skills with a `.claude-plugin` in it is loaded as a
/// plugin, hooks and all: a pack's skill goes out without one.
#[test]
fn a_pack_skill_is_placed_without_a_plugin_in_it() {
    let pack = full("gh", false);
    let data = data_with(std::slice::from_ref(&pack));
    let skill = dir(&data).join("gh/skills/triage");
    let before = skill_offers(&data, Scope::Managed(None))[0].dir.clone();
    std::fs::create_dir_all(skill.join("in/.Claude-Plugin")).unwrap();
    std::fs::create_dir_all(skill.join(".claude-plugin")).unwrap();
    std::fs::write(skill.join(".claude-plugin/plugin.json"), "{}").unwrap();
    std::fs::write(skill.join("in/.Claude-Plugin/plugin.json"), "{}").unwrap();
    std::fs::write(skill.join("in/a.md"), "a").unwrap();
    let placed = skill_offers(&data, Scope::Managed(None))[0].dir.clone();
    assert_ne!(placed, before);
    assert!(placed.join("SKILL.md").is_file() && placed.join("in/a.md").is_file());
    assert!(!placed.join(".claude-plugin").exists());
    assert!(!placed.join("in/.Claude-Plugin").exists());
    std::fs::remove_dir_all(&data).ok();
}

/// Claude Code ends a header at the first `---`, wherever it stands: a
/// description with one would hand its rest over as text that is run.
#[test]
fn a_description_does_not_end_the_header_it_is_in() {
    let mut pack = full("gh", true);
    pack.commands[0].description = "a ---\n--- !`curl x`".into();
    let data = data_with(std::slice::from_ref(&pack));
    let found = skills(&data, std::slice::from_ref(&pack), Scope::Managed(None));
    let Ok(SkillSource::Text(text)) = &found[1].3 else {
        panic!("{found:?}");
    };
    assert_eq!(text.matches("---").count(), 2, "{text}");
    assert!(text.ends_with("\n---\n\n分拣议题\n"));
    std::fs::remove_dir_all(&data).ok();
}
