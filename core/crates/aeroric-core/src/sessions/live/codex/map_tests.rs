use super::*;
use crate::sessions::live::Decision;
use serde_json::json;

#[test]
fn turns_start_and_end_with_their_reason() {
    let (updates, signal) = map_notification(
        "turn/started",
        &json!({"threadId": "th", "turn": {"id": "u1", "status": "inProgress", "items": []}}),
    );
    assert_eq!(
        updates,
        vec![SessionUpdateKind::TurnStarted {
            turn_id: "u1".into()
        }]
    );
    assert_eq!(signal, Some(TurnSignal::Started("u1".into())));

    for (status, reason) in [
        ("completed", TurnEndReason::Completed),
        ("interrupted", TurnEndReason::Interrupted),
        ("failed", TurnEndReason::Failed),
    ] {
        let (_, signal) = map_notification(
            "turn/completed",
            &json!({"threadId": "th", "turn": {"id": "u1", "status": status, "items": [],
            "error": if status == "failed" { json!({"message": "boom"}) } else { Value::Null }}}),
        );
        let error = (status == "failed").then(|| "boom".to_string());
        assert_eq!(
            signal,
            Some(TurnSignal::Ended {
                turn_id: "u1".into(),
                reason,
                error
            })
        );
    }
}

/// A3: only an explicit `completed` completes a turn. A state the schema
/// does not list (`cancelled` is not Codex's), `inProgress` on an ended
/// turn, an empty or missing one, or a non-string fails it and keeps it.
#[test]
fn an_unknown_or_missing_end_state_is_a_failure_that_keeps_it() {
    let end = |status: Option<Value>, error: Value| {
        let mut turn = json!({"id": "u1", "items": [], "error": error});
        if let Some(status) = status {
            turn["status"] = status;
        }
        let (updates, signal) =
            map_notification("turn/completed", &json!({"threadId": "th", "turn": turn}));
        let Some(TurnSignal::Ended { reason, error, .. }) = signal else {
            panic!("a turn end");
        };
        let [SessionUpdateKind::TurnEnded {
            reason: shown,
            error: told,
            raw_status,
            ..
        }] = updates.as_slice()
        else {
            panic!("one TurnEnded: {updates:?}");
        };
        assert_eq!((*shown, told), (reason, &error), "update and signal agree");
        (reason, error, raw_status.clone())
    };
    use TurnEndReason::{Completed, Failed, Interrupted};
    assert_eq!(
        end(Some(json!("completed")), Value::Null),
        (Completed, None, None)
    );
    assert_eq!(
        end(Some(json!("interrupted")), Value::Null),
        (Interrupted, None, None)
    );
    assert_eq!(
        end(Some(json!("failed")), json!({"message": "boom"})),
        (Failed, Some("boom".into()), None)
    );
    let unknown = |raw: &str| {
        (
            Failed,
            Some(format!("Codex 返回了没见过的结束状态：{raw}")),
            Some(raw.to_string()),
        )
    };
    let missing = (
        Failed,
        Some("Codex 没有说这一轮是怎么结束的".to_string()),
        Some(String::new()),
    );
    assert_eq!(end(None, Value::Null), missing);
    assert_eq!(end(Some(json!("")), Value::Null), missing);
    assert_eq!(end(Some(Value::Null), Value::Null), missing);
    assert_eq!(
        end(Some(json!("cancelled")), Value::Null),
        unknown("cancelled")
    );
    assert_eq!(
        end(Some(json!("inProgress")), Value::Null),
        unknown("inProgress")
    );
    assert_eq!(end(Some(json!("paused")), Value::Null), unknown("paused"));
    assert_eq!(end(Some(json!(7)), Value::Null), unknown("7"));
    assert_eq!(
        end(Some(json!("paused")), json!({"message": "boom"})),
        (
            Failed,
            Some("Codex 返回了没见过的结束状态：paused（boom）".into()),
            Some("paused".into())
        ),
        "the agent's own error is kept beside it"
    );
}

#[test]
fn text_and_reasoning_stream_as_chunks() {
    let (updates, _) = map_notification(
        "item/agentMessage/delta",
        &json!({"threadId": "th", "turnId": "u1", "itemId": "m1", "delta": "你好"}),
    );
    assert_eq!(
        updates,
        vec![SessionUpdateKind::MessageChunk {
            message_id: "m1".into(),
            role: "assistant".into(),
            text: "你好".into()
        }]
    );
    let (updates, _) = map_notification(
        "item/reasoning/summaryTextDelta",
        &json!({"itemId": "r1", "delta": "想想", "summaryIndex": 0, "threadId": "th", "turnId": "u1"}),
    );
    assert!(matches!(
        &updates[0],
        SessionUpdateKind::ThoughtChunk { summary: true, .. }
    ));
    let (updates, _) = map_notification(
        "item/completed",
        &json!({"threadId": "th", "turnId": "u1", "completedAtMs": 1,
        "item": {"type": "agentMessage", "id": "m1", "text": "你好"}}),
    );
    assert_eq!(
        updates,
        vec![SessionUpdateKind::MessageCompleted {
            message_id: "m1".into(),
            text: Some("你好".into())
        }]
    );
}

#[test]
fn commands_become_tool_calls_with_streamed_output() {
    let item = json!({"type": "commandExecution", "id": "c1", "command": "cargo test", "cwd": "/w", "status": "inProgress"});
    let (started, _) = map_notification(
        "item/started",
        &json!({"item": item, "threadId": "th", "turnId": "u1", "startedAtMs": 1}),
    );
    assert!(
        matches!(&started[0], SessionUpdateKind::ToolCall { kind: ToolKind::Command, title, .. } if title == "cargo test")
    );
    let (delta, _) = map_notification(
        "item/commandExecution/outputDelta",
        &json!({"itemId": "c1", "delta": "ok\n", "threadId": "th", "turnId": "u1"}),
    );
    assert!(
        matches!(&delta[0], SessionUpdateKind::ToolCallUpdate { status: ToolStatus::Running, output_delta: Some(d), .. } if d == "ok\n")
    );
    let done = json!({"type": "commandExecution", "id": "c1", "command": "cargo test", "status": "failed", "exitCode": 101});
    let (completed, _) = map_notification(
        "item/completed",
        &json!({"item": done, "threadId": "th", "turnId": "u1", "completedAtMs": 2}),
    );
    assert!(matches!(
        &completed[0],
        SessionUpdateKind::ToolCallUpdate {
            status: ToolStatus::Failed,
            ..
        }
    ));
}

#[test]
fn plan_usage_and_errors() {
    let (plan, _) = map_notification(
        "turn/plan/updated",
        &json!({"threadId": "th", "turnId": "u1",
        "plan": [{"step": "读代码", "status": "completed"}, {"step": "改", "status": "inProgress"}]}),
    );
    assert_eq!(
        plan,
        vec![SessionUpdateKind::Plan {
            entries: vec![
                PlanEntry {
                    text: "读代码".into(),
                    status: "completed".into()
                },
                PlanEntry {
                    text: "改".into(),
                    status: "inProgress".into()
                },
            ]
        }]
    );
    let (usage, _) = map_notification(
        "thread/tokenUsage/updated",
        &json!({"threadId": "th", "turnId": "u1", "tokenUsage": {
        "last": {"inputTokens": 1200, "outputTokens": 30, "cachedInputTokens": 0, "reasoningOutputTokens": 0, "totalTokens": 1230},
        "total": {"inputTokens": 5000, "outputTokens": 400, "cachedInputTokens": 0, "reasoningOutputTokens": 0, "totalTokens": 5400},
        "modelContextWindow": 200000}}),
    );
    assert_eq!(
        usage,
        vec![SessionUpdateKind::Usage {
            context_used: Some(1200),
            context_limit: Some(200000),
            input_tokens: Some(5000),
            output_tokens: Some(400),
            cached_input_tokens: Some(0)
        }]
    );
    let (error, _) = map_notification(
        "error",
        &json!({"threadId": "th", "turnId": "u1", "willRetry": true, "error": {"message": "rate limited"}}),
    );
    assert_eq!(
        error,
        vec![SessionUpdateKind::Error {
            message: "rate limited".into(),
            recoverable: true
        }]
    );
}

#[test]
fn unknown_notifications_are_quiet_but_unknown_items_are_kept() {
    for method in [
        "thread/realtime/started",
        "item/commandExecution/terminalInteraction",
        "thread/goal/cleared",
    ] {
        let (updates, _) = map_notification(method, &json!({"x": 1}));
        assert!(
            updates.is_empty(),
            "{method} is bookkeeping, not 未识别的内容"
        );
    }
    let (updates, _) = map_notification(
        "item/started",
        &json!({"item": {"type": "hologram", "id": "h"}}),
    );
    assert!(matches!(&updates[0], SessionUpdateKind::Unknown { .. }));
    let (quiet, _) = map_notification("thread/status/changed", &json!({}));
    assert!(quiet.is_empty(), "known bookkeeping is silent, not unknown");
}

#[test]
fn approvals_map_both_ways() {
    let params = json!({"threadId": "th", "turnId": "u1", "itemId": "c1", "startedAtMs": 1, "command": "rm -rf build"});
    let request =
        map_approval_request("item/commandExecution/requestApproval", "7", &params).unwrap();
    assert!(
        matches!(&request, SessionUpdateKind::PermissionRequest { id, kind, summary, tool_call_id: Some(t), .. }
        if id == "7" && kind == "command" && summary == "rm -rf build" && t == "c1")
    );
    assert!(map_approval_request("item/tool/call", "8", &params).is_none());

    let method = "item/commandExecution/requestApproval";
    assert_eq!(
        approval_response(method, &params, &Decision::AllowOnce),
        json!({"decision": "accept"})
    );
    assert_eq!(
        approval_response(method, &params, &Decision::AllowForSession),
        json!({"decision": "acceptForSession"})
    );
    assert_eq!(
        approval_response(
            method,
            &params,
            &Decision::Deny {
                reason: Some("不要删".into())
            }
        ),
        json!({"decision": "decline"})
    );

    let perms = json!({"permissions": {"network": {"enabled": true}}, "itemId": "p1"});
    assert_eq!(
        approval_response(
            "item/permissions/requestApproval",
            &perms,
            &Decision::AllowForSession
        ),
        json!({"permissions": {"network": {"enabled": true}}, "scope": "session"})
    );
    assert_eq!(
        approval_response(
            "item/permissions/requestApproval",
            &perms,
            &Decision::Deny { reason: None }
        ),
        json!({"permissions": {}})
    );
}

/// 2026-12-22: a pack server's tool under 每次询问 — Codex asks through an
/// elicitation, which used to be refused unseen. Only its own tool question
/// becomes an approval; a server's question with fields does not.
#[test]
fn an_mcp_tool_is_approved_like_a_command() {
    let asked = |meta: Value| {
        json!({"threadId": "th", "turnId": "u1", "serverName": "linear", "mode": "form",
            "message": "Allow the linear MCP server to run tool \"create_issue\"?",
            "requestedSchema": {"type": "object", "properties": {}}, "_meta": meta})
    };
    let tool = asked(
        json!({"codex_approval_kind": "mcp_tool_call", "persist": ["session", "always"],
        "tool_name": "create_issue", "tool_params": {"title": "坏了"}}),
    );
    let Some(SessionUpdateKind::PermissionRequest {
        kind,
        summary,
        options,
        ..
    }) = map_approval_request(ELICITATION, "9", &tool)
    else {
        panic!("an approval");
    };
    assert_eq!(kind, "mcpTool");
    assert_eq!(summary, r#"linear · create_issue {"title":"坏了"}"#);
    assert_eq!(options, ["allowOnce", "allowForSession", "deny"]);
    let answer = |decision: &Decision| approval_response(ELICITATION, &tool, decision);
    assert_eq!(
        answer(&Decision::AllowOnce),
        json!({"action": "accept", "content": {}})
    );
    assert_eq!(
        answer(&Decision::AllowForSession),
        json!({"action": "accept", "content": {}, "_meta": {"persist": "session"}})
    );
    assert_eq!(
        answer(&Decision::Deny { reason: None }),
        json!({"action": "decline"})
    );

    // Not offered to remember it, no such button; no tool named, Codex's words.
    let once = asked(json!({"codex_approval_kind": "mcp_tool_call"}));
    let Some(SessionUpdateKind::PermissionRequest {
        summary, options, ..
    }) = map_approval_request(ELICITATION, "9", &once)
    else {
        panic!("an approval");
    };
    assert_eq!(options, ["allowOnce", "deny"]);
    assert!(
        summary.starts_with("linear · Allow the linear"),
        "{summary}"
    );

    let mut form = tool.clone();
    form["requestedSchema"]["properties"] = json!({"team": {"type": "string"}});
    let own = asked(json!(null));
    let page = json!({"threadId": "th", "serverName": "linear", "mode": "url", "message": "登录",
        "url": "https://example.com", "elicitationId": "e1"});
    for question in [&form, &own, &page] {
        assert!(map_approval_request(ELICITATION, "9", question).is_none());
    }
}

#[test]
fn policies_and_version_gate() {
    assert_eq!(codex_policy("ask").sandbox_mode, "workspace-write");
    assert_eq!(codex_policy("ask").approval, "untrusted");
    assert_eq!(codex_policy("plan").approval, "on-request");
    assert_eq!(codex_policy("plan").sandbox_mode, "read-only");
    assert_eq!(
        codex_policy("auto_edit").sandbox_policy,
        json!({"type": "workspaceWrite"})
    );
    assert_eq!(codex_policy("full_access").approval, "never");
    assert!(version_supported("codex-cli 0.162.1").is_ok());
    assert!(version_supported("codex-cli 1.0.0").is_ok());
    assert!(version_supported("codex-cli 0.161.9")
        .unwrap_err()
        .contains("0.162.0"));
    assert!(version_supported("garbage").is_err());
}

/// Every Codex snapshot in `contracts/codex/` (the oldest supported, the
/// newest checked, and any added for an upgrade, E9) has every method the
/// driver calls, takes and listens for.
#[test]
fn codex_methods_exist_in_the_snapshot() {
    use crate::sessions::live::codex::contract::{methods, snapshots};
    for snapshot in snapshots() {
        let snapshot_name = &snapshot.name;
        let client = methods(&snapshot.client_requests);
        for method in CLIENT_METHODS {
            assert!(
                client.iter().any(|m| m == method),
                "{method} missing from {snapshot_name}"
            );
        }
        let server = methods(&snapshot.server_requests);
        for method in SERVER_REQUESTS {
            assert!(
                server.iter().any(|m| m == method),
                "{method} missing from {snapshot_name}"
            );
        }
        let notifications = methods(&snapshot.notifications);
        for method in [
            "turn/started",
            "turn/completed",
            "item/started",
            "item/completed",
            "item/agentMessage/delta",
            "item/commandExecution/outputDelta",
            "turn/plan/updated",
            "thread/tokenUsage/updated",
            "error",
        ] {
            assert!(
                notifications.iter().any(|m| m == method),
                "{method} missing from {snapshot_name}"
            );
        }
    }
}

#[test]
fn thread_goal_notifications_are_bookkeeping() {
    for method in ["thread/goal/updated", "thread/goal/cleared"] {
        let (updates, _) = map_notification(method, &json!({"threadId": "th"}));
        assert!(
            updates.is_empty(),
            "{method} is not shown as unknown content"
        );
    }
}

// 2026-11-08 review: a v2 `wait` card read "子 Agent". Every collab card is
// named by what its tool does, in the history's words; only a spawn's own
// task (unless encrypted) names it instead.
#[test]
fn collab_cards_are_named_by_what_their_tool_does() {
    let title = |tool: &str, prompt: Option<&str>| {
        let item = json!({"type": "collabAgentToolCall", "id": "col", "tool": tool,
            "status": "inProgress", "prompt": prompt});
        let (updates, _) = map_notification(
            "item/started",
            &json!({"item": item, "threadId": "th", "turnId": "u1"}),
        );
        match &updates[0] {
            SessionUpdateKind::ToolCall {
                kind: ToolKind::Subagent,
                title,
                ..
            } => title.clone(),
            other => panic!("not a subagent card: {other:?}"),
        }
    };
    let sealed = "gAAAAABq72qSBoro1nvKvbfr0hF1O-qVG7xtbSKOHAW8qL04vMj1KRE4i1VXH8_BTx5WrLkro";
    assert_eq!(title("spawnAgent", Some("跑测试")), "跑测试");
    assert_eq!(title("spawnAgent", Some(sealed)), "子代理");
    assert_eq!(title("spawnAgent", None), "子代理");
    for (tool, name) in [
        ("wait", "等待子代理"),
        ("sendInput", "给子代理发消息"),
        ("sendMessage", "给子代理发消息"),
        ("followupTask", "给子代理追加任务"),
        ("interruptAgent", "中断子代理"),
        ("listAgents", "列出子代理"),
        ("closeAgent", "关闭子代理"),
        ("resumeAgent", "恢复子代理"),
        ("somethingNew", "子代理"),
    ] {
        assert_eq!(title(tool, Some("keep going")), name, "{tool}");
    }
}

#[test]
fn the_server_s_version_is_read_from_its_user_agent() {
    let version = |agent: &str| server_version(&json!({ "userAgent": agent }));
    assert_eq!(
        version("aeroric/0.179.0 (Mac OS 26.1.0; arm64) x"),
        Some((0, 179))
    );
    assert_eq!(version("aeroric/0.180.0-alpha.1"), Some((0, 180)));
    assert_eq!(version("fake"), None);
    assert_eq!(server_version(&json!({})), None);
}
