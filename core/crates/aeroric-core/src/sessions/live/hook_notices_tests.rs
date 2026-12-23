use serde_json::json;

use super::*;

fn said(update: Option<SessionUpdateKind>) -> Option<String> {
    update.map(|update| match update {
        SessionUpdateKind::Notice { level, message } => {
            assert_eq!(level, "warning");
            message
        }
        other => panic!("{other:?}"),
    })
}

/// Claude's `hook_response`, as 2.1.328 sends it.
fn response(event: &str, outcome: &str, code: Option<i64>, stdout: &str, stderr: &str) -> Value {
    let mut message = json!({"type": "system", "subtype": "hook_response", "hook_id": "h",
        "hook_name": format!("{event}:Bash"), "hook_event": event, "outcome": outcome,
        "stdout": stdout, "stderr": stderr, "output": format!("{stdout}{stderr}")});
    if let Some(code) = code {
        message["exit_code"] = json!(code);
    }
    message
}

#[test]
fn a_failed_claude_hook_is_said_once_and_a_good_one_never() {
    let mut notices = HookNotices::default();
    let mut claude = |message: Value| said(notices.claude(&message));
    let failed = response(
        "PostToolUse",
        "error",
        Some(1),
        "",
        "a\nTOKEN=k-secret-1 bad\n",
    );
    assert_eq!(
        claude(failed.clone()).unwrap(),
        "“工具运行后”的 Hook 没跑成（退出码 1）：TOKEN=•••••••• bad"
    );
    assert_eq!(claude(failed), None, "said once");
    assert_eq!(
        claude(response("PostToolUse", "success", Some(0), "ok", "")),
        None
    );
    assert_eq!(
        claude(response("Stop", "success", Some(0), r#"{"a": 1}"#, "")),
        None
    );
    assert_eq!(
        claude(response("Stop", "error", Some(127), "out only", "")).unwrap(),
        "“回合结束”的 Hook 没跑成（退出码 127）：out only"
    );
    assert_eq!(
        claude(response("SessionStart", "cancelled", None, "", "")).unwrap(),
        "“会话开始”的 Hook 没跑成（超时，或被停止）"
    );
    // The user's own can be at a moment a pack cannot name.
    assert_eq!(
        claude(response("CwdChanged", "error", Some(2), "", "x")).unwrap(),
        "“CwdChanged”的 Hook 没跑成（退出码 2）：x"
    );
}

/// By exit code 2 or by what it prints; both say it was a hook.
#[test]
fn a_claude_hook_that_refuses_says_so() {
    let mut notices = HookNotices::default();
    let mut claude = |message: Value| said(notices.claude(&message)).unwrap();
    assert_eq!(
        claude(response("PreToolUse", "error", Some(2), "", "不许删")),
        "“工具运行前”的 Hook 拦下了这一步：不许删"
    );
    assert_eq!(
        claude(response("UserPromptSubmit", "error", Some(2), "", "x")),
        "“发出消息时”的 Hook 拦下了这条消息：x"
    );
    let deny = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse",
        "permissionDecision": "deny", "permissionDecisionReason": "只读"}});
    assert_eq!(
        claude(response(
            "PreToolUse",
            "success",
            Some(0),
            &deny.to_string(),
            ""
        )),
        "“工具运行前”的 Hook 拦下了这一步：只读"
    );
    let deny = json!({"hookSpecificOutput": {"decision": {"behavior": "deny"}}});
    assert_eq!(
        claude(response(
            "PermissionRequest",
            "success",
            Some(0),
            &deny.to_string(),
            ""
        )),
        "“请求批准时”的 Hook 拦下了这一步"
    );
    let block = json!({"decision": "block", "reason": "还有测试没过"});
    assert_eq!(
        claude(response("Stop", "success", Some(0), &block.to_string(), "")),
        "“回合结束”的 Hook 要它接着做：还有测试没过"
    );
    // One that ran in the background, after the turn had ended.
    assert_eq!(
        claude(response("Stop", "error", Some(2), "", "有个漏洞")),
        "“回合结束”的 Hook 要它接着做：有个漏洞"
    );
}

/// Claude does not say which command it was: one that ends another way each
/// time does not fill the page.
#[test]
fn a_moment_is_spoken_of_three_times_at_most() {
    let mut notices = HookNotices::default();
    let count = (0..9)
        .filter(|n| {
            let message = response("PostToolUse", "error", Some(1), "", &format!("line {n}"));
            notices.claude(&message).is_some()
        })
        .count();
    assert_eq!(count, 3);
    assert!(notices
        .claude(&response("Stop", "error", Some(1), "", "x"))
        .is_some());
}

#[test]
fn a_codex_hook_is_said_once_whatever_it_runs_for() {
    let mut notices = HookNotices::default();
    // Codex puts the call at the end of the id where a hook is about a tool.
    let run = |id: &str, event: &str, status: &str, kind: &str, text: &str| {
        let order = id.split(':').nth(1).and_then(|n| n.parse::<u64>().ok());
        json!({"id": id, "eventName": event, "status": status, "displayOrder": order,
            "sourcePath": "/<session-flags>/config.toml",
            "entries": [{"kind": "warning", "text": "x"}, {"kind": kind, "text": text}]})
    };
    let mut codex = |run: Value| said(notices.codex(&run));
    let failed_for = |call: &str, text: &str| {
        let id = format!("post-tool-use:0:/<session-flags>/config.toml:{call}");
        run(&id, "postToolUse", "failed", "error", text)
    };
    let failed = |text: &str| failed_for("call_1", text);
    assert_eq!(
        codex(failed("hook exited with code 1")).unwrap(),
        "“工具运行后”的 Hook 没跑成（退出码 1）"
    );
    assert_eq!(
        codex(failed("hook timed out after 9s")),
        None,
        "the same hook"
    );
    for call in ["call_2", "call_3"] {
        let again = failed_for(call, "hook exited with code 1");
        assert_eq!(codex(again), None, "the same hook, for another call");
    }
    let mut elsewhere = failed_for("call_4", "hook exited with code 1");
    elsewhere["sourcePath"] = json!("/home/.codex/config.toml");
    assert!(codex(elsewhere).is_some(), "another file's first hook");
    assert_eq!(
        codex(run(
            "stop:1:/f",
            "stop",
            "failed",
            "error",
            "hook timed out after 60s"
        ))
        .unwrap(),
        "“回合结束”的 Hook 没跑成（超过 60 秒）"
    );
    assert_eq!(
        codex(run(
            "stop:2:/f",
            "stop",
            "failed",
            "error",
            "hook returned invalid JSON"
        ))
        .unwrap(),
        "“回合结束”的 Hook 没跑成：hook returned invalid JSON"
    );
    assert_eq!(
        codex(run(
            "pre-tool-use:3:/f",
            "preToolUse",
            "blocked",
            "feedback",
            "a\n不许删"
        ))
        .unwrap(),
        "“工具运行前”的 Hook 拦下了这一步：不许删"
    );
    for status in ["completed", "running", "stopped"] {
        assert_eq!(codex(run(status, "stop", status, "context", "x")), None);
    }
}
