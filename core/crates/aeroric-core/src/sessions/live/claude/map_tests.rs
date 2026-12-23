use super::*;
use crate::sessions::live::update::TurnEndReason;
use serde_json::json;

fn types(updates: &[SessionUpdateKind]) -> Vec<String> {
    updates
        .iter()
        .map(|u| {
            serde_json::to_value(u).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

#[test]
fn init_carries_the_session_id() {
    let mut m = ClaudeMapper::default();
    let (updates, signal) = m.map(
        &json!({"type": "system", "subtype": "init", "session_id": "s1", "model": "claude-x"}),
    );
    assert!(updates.is_empty());
    assert_eq!(
        signal,
        Some(ClaudeSignal::SessionStarted {
            session_id: "s1".into(),
            model: Some("claude-x".into())
        })
    );
}

/// E15: a server `init` reports as failed is said, with the session start.
#[test]
fn init_says_which_mcp_server_failed() {
    let mut m = ClaudeMapper::default();
    let (updates, signal) = m.map(&json!({"type": "system", "subtype": "init",
        "session_id": "s1", "mcp_servers": [{"name": "aeroric_context", "status": "failed"}]}));
    assert_eq!(types(&updates), ["notice"]);
    assert!(signal.is_some());
    let (again, _) = m.map(&json!({"type": "system", "subtype": "init",
        "session_id": "s1", "mcp_servers": [{"name": "aeroric_context", "status": "failed"}]}));
    assert!(again.is_empty());
}

#[test]
fn streamed_text_and_thinking_are_not_repeated_by_the_full_message() {
    let mut m = ClaudeMapper::default();
    m.map(&json!({"type": "stream_event", "event": {"type": "message_start", "message": {"id": "msg1"}}}));
    let (thinking, _) = m.map(&json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "thinking_delta", "thinking": "想"}}}));
    let (text, _) = m.map(&json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "你好"}}}));
    assert_eq!(
        thinking,
        vec![SessionUpdateKind::ThoughtChunk {
            id: "msg1.thinking".into(),
            text: "想".into(),
            summary: false
        }]
    );
    assert_eq!(
        text,
        vec![SessionUpdateKind::MessageChunk {
            message_id: "msg1".into(),
            role: "assistant".into(),
            text: "你好".into()
        }]
    );
    let (full, _) = m.map(
        &json!({"type": "assistant", "message": {"id": "msg1", "content": [
        {"type": "thinking", "thinking": "想"}, {"type": "text", "text": "你好"}]}}),
    );
    assert_eq!(
        full,
        vec![SessionUpdateKind::MessageCompleted {
            message_id: "msg1".into(),
            text: Some("你好".into())
        }]
    );
}

#[test]
fn unstreamed_messages_arrive_whole() {
    let mut m = ClaudeMapper::default();
    let (updates, _) = m.map(&json!({"type": "assistant", "message": {"id": "m2", "content": [{"type": "text", "text": "全文"}]}}));
    assert_eq!(types(&updates), ["messageChunk", "messageCompleted"]);
}

#[test]
fn tools_become_cards_and_results_close_them() {
    let mut m = ClaudeMapper::default();
    let (calls, _) = m.map(
        &json!({"type": "assistant", "message": {"id": "m", "content": [
        {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "ls -la"}},
        {"type": "tool_use", "id": "t2", "name": "Edit", "input": {"file_path": "/w/a.rs"}},
        {"type": "tool_use", "id": "t3", "name": "mcp__github__issue", "input": {}}]}}),
    );
    assert_eq!(
        calls[0],
        SessionUpdateKind::ToolCall {
            id: "t1".into(),
            kind: ToolKind::Command,
            title: "ls -la".into(),
            input: json!({"command": "ls -la"})
        }
    );
    assert!(
        matches!(&calls[1], SessionUpdateKind::ToolCall { kind: ToolKind::FileChange, title, .. } if title == "Edit /w/a.rs")
    );
    assert!(matches!(
        &calls[2],
        SessionUpdateKind::ToolCall {
            kind: ToolKind::Mcp,
            ..
        }
    ));
    let (results, _) = m.map(&json!({"type": "user", "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": "t1", "content": "a\nb"},
        {"type": "tool_result", "tool_use_id": "t2", "content": [{"type": "text", "text": "no such file"}], "is_error": true}]}}));
    assert_eq!(
        results[0],
        SessionUpdateKind::ToolCallUpdate {
            id: "t1".into(),
            status: ToolStatus::Completed,
            output_delta: None,
            result: Some(json!({"output": "a\nb"}))
        }
    );
    assert!(matches!(
        &results[1],
        SessionUpdateKind::ToolCallUpdate {
            status: ToolStatus::Failed,
            ..
        }
    ));
}

#[test]
fn todo_write_is_the_plan_and_its_result_is_silent() {
    let mut m = ClaudeMapper::default();
    let (plan, _) = m.map(&json!({"type": "assistant", "message": {"id": "m", "content": [{"type": "tool_use", "id": "td", "name": "TodoWrite",
        "input": {"todos": [{"content": "读", "status": "completed"}, {"content": "改", "status": "in_progress"}, {"content": "测", "status": "pending"}]}}]}}));
    assert_eq!(
        plan,
        vec![SessionUpdateKind::Plan {
            entries: vec![
                PlanEntry {
                    text: "读".into(),
                    status: "completed".into()
                },
                PlanEntry {
                    text: "改".into(),
                    status: "inProgress".into()
                },
                PlanEntry {
                    text: "测".into(),
                    status: "pending".into()
                }
            ]
        }]
    );
    let (result, _) = m.map(&json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "td", "content": "ok"}]}}));
    assert!(result.is_empty());
}

#[test]
fn subagent_tasks_and_their_inner_stream() {
    let mut m = ClaudeMapper::default();
    let (started, _) = m.map(&json!({"type": "system", "subtype": "task_started", "task_id": "k1", "description": "检索代码", "uuid": "u", "session_id": "s"}));
    assert_eq!(
        started,
        vec![SessionUpdateKind::Subagent {
            id: "k1".into(),
            title: "检索代码".into(),
            status: "running".into(),
            detail: None,
        }]
    );
    let (done, _) = m.map(&json!({"type": "system", "subtype": "task_notification", "task_id": "k1", "status": "completed", "summary": "找到 3 处"}));
    assert!(
        matches!(&done[0], SessionUpdateKind::Subagent { status, .. } if status == "completed")
    );
    let (inner, _) = m.map(&json!({"type": "assistant", "parent_tool_use_id": "tk", "message": {"id": "x", "content": [{"type": "text", "text": "inner"}]}}));
    assert!(
        inner.is_empty(),
        "a subagent's own messages stay in its card"
    );
}

#[test]
fn a_result_ends_the_turn_with_running_totals() {
    let mut m = ClaudeMapper::default();
    let (first, signal) = m.map(
        &json!({"type": "result", "subtype": "success", "is_error": false, "session_id": "s",
        "usage": {"input_tokens": 10, "cache_read_input_tokens": 90, "output_tokens": 5}}),
    );
    assert_eq!(
        signal,
        Some(ClaudeSignal::TurnResult {
            failed: false,
            error: None
        })
    );
    assert_eq!(
        first,
        vec![SessionUpdateKind::Usage {
            context_used: None,
            context_limit: None,
            input_tokens: Some(100),
            output_tokens: Some(5),
            cached_input_tokens: Some(90)
        }]
    );
    let (second, failed) = m.map(&json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "session_id": "s",
        "usage": {"input_tokens": 1, "output_tokens": 1}, "errors": ["boom"]}));
    assert_eq!(
        failed,
        Some(ClaudeSignal::TurnResult {
            failed: true,
            error: Some("boom".into())
        })
    );
    assert!(matches!(
        &second[0],
        SessionUpdateKind::Usage {
            input_tokens: Some(101),
            output_tokens: Some(6),
            ..
        }
    ));
    let _ = TurnEndReason::Completed;
}

#[test]
fn the_latest_call_usage_stands_in_for_context_size() {
    let mut m = ClaudeMapper::default();
    m.map(
        &json!({"type": "assistant", "session_id": "s", "message": {"id": "m1", "content": [],
        "usage": {"input_tokens": 3, "cache_read_input_tokens": 1000, "output_tokens": 20}}}),
    );
    m.map(&json!({"type": "assistant", "session_id": "s", "message": {"id": "m2", "content": [],
        "usage": {"input_tokens": 5, "cache_read_input_tokens": 1020, "cache_creation_input_tokens": 3, "output_tokens": 7}}}));
    let (updates, _) = m.map(
        &json!({"type": "result", "subtype": "success", "is_error": false,
        "session_id": "s", "usage": {"input_tokens": 8, "output_tokens": 27}}),
    );
    assert!(matches!(
        &updates[0],
        SessionUpdateKind::Usage {
            context_used: Some(1035),
            context_limit: None,
            ..
        }
    ));
}

#[test]
fn counts_move_while_a_turn_runs() {
    let mut m = ClaudeMapper::default();
    m.map(
        &json!({"type": "result", "subtype": "success", "is_error": false, "session_id": "s",
        "usage": {"input_tokens": 10, "output_tokens": 5}}),
    );
    let usage = |updates: &[SessionUpdateKind]| {
        updates.iter().find_map(|u| match u {
            SessionUpdateKind::Usage {
                input_tokens,
                output_tokens,
                cached_input_tokens,
                context_used,
                ..
            } => Some((
                *input_tokens,
                *output_tokens,
                *cached_input_tokens,
                *context_used,
            )),
            _ => None,
        })
    };
    let (first, _) = m.map(
        &json!({"type": "assistant", "session_id": "s", "message": {"id": "m1",
        "content": [{"type": "thinking", "thinking": "hm"}],
        "usage": {"input_tokens": 3, "cache_read_input_tokens": 100, "output_tokens": 2}}}),
    );
    assert_eq!(
        usage(&first),
        Some((Some(113), Some(7), Some(100), Some(105)))
    );
    // The same call's next block repeats its usage: no new figures.
    let (again, _) = m.map(
        &json!({"type": "assistant", "session_id": "s", "message": {"id": "m1",
        "content": [{"type": "text", "text": "ok"}],
        "usage": {"input_tokens": 3, "cache_read_input_tokens": 100, "output_tokens": 2}}}),
    );
    assert_eq!(usage(&again), None);
    let (second, _) = m.map(&json!({"type": "assistant", "session_id": "s", "message": {"id": "m2",
        "content": [], "usage": {"input_tokens": 4, "cache_read_input_tokens": 110, "output_tokens": 6}}}));
    assert_eq!(
        usage(&second),
        Some((Some(227), Some(13), Some(210), Some(120)))
    );
    // The result's own totals replace the calls' running sum.
    let (end, _) = m.map(
        &json!({"type": "result", "subtype": "success", "is_error": false, "session_id": "s",
        "usage": {"input_tokens": 7, "cache_read_input_tokens": 210, "output_tokens": 8}}),
    );
    assert_eq!(
        usage(&end),
        Some((Some(227), Some(13), Some(210), Some(120)))
    );
    // A result without usage keeps what the calls said.
    m.map(
        &json!({"type": "assistant", "session_id": "s", "message": {"id": "m3",
        "content": [], "usage": {"input_tokens": 1, "output_tokens": 1}}}),
    );
    let (bare, _) = m.map(
        &json!({"type": "result", "subtype": "success", "is_error": false, "session_id": "s"}),
    );
    assert_eq!(
        usage(&bare),
        Some((Some(228), Some(14), Some(210), Some(2)))
    );
}

#[test]
fn unknown_messages_are_kept() {
    let mut m = ClaudeMapper::default();
    let (updates, _) = m.map(&json!({"type": "future_thing", "x": 1}));
    assert!(
        matches!(&updates[0], SessionUpdateKind::Unknown { kind, .. } if kind == "future_thing")
    );
    let (system, _) = m.map(&json!({"type": "system", "subtype": "brand_new"}));
    let (estimate, _) = m.map(
        &json!({"type": "system", "subtype": "thinking_tokens", "estimated_tokens": 3, "estimated_tokens_delta": 1}),
    );
    assert!(estimate.is_empty(), "a per-token estimate is not an update");
    assert!(
        system.is_empty(),
        "an unknown system subtype is bookkeeping"
    );
    let (tasks, _) =
        m.map(&json!({"type": "system", "subtype": "background_tasks_changed", "tasks": []}));
    assert!(tasks.is_empty(), "background_tasks_changed is bookkeeping");
    assert!(m.map(&json!({"type": "rate_limit_event"})).0.is_empty());
}

#[test]
fn api_retries_are_said_once_and_a_refused_login_stops_the_turn() {
    let mut m = ClaudeMapper::default();
    let retry = |attempt: u64, status: Option<u64>, error: &str| {
        json!({"type": "system", "subtype": "api_retry", "attempt": attempt, "max_retries": 10,
               "retry_delay_ms": 500, "error_status": status, "error": error})
    };
    let (first, signal) = m.map(&retry(1, Some(529), "overloaded"));
    assert!(signal.is_none());
    assert!(
        matches!(&first[0], SessionUpdateKind::Error { message, recoverable: true } if message.contains("529 overloaded"))
    );
    assert!(m.map(&retry(2, Some(529), "overloaded")).0.is_empty());
    let (updates, signal) = m.map(&retry(1, Some(401), "authentication_failed"));
    assert!(updates.is_empty());
    assert!(
        matches!(signal, Some(ClaudeSignal::AuthRefused { reason }) if reason.contains("401 authentication_failed"))
    );
}

#[test]
fn approvals_map_both_ways() {
    let request = json!({"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "rm -rf build"}, "tool_use_id": "t9",
        "permission_suggestions": [{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "rm:*"}], "behavior": "allow", "destination": "localSettings"}]});
    assert_eq!(
        map_permission_request("r1", &request),
        SessionUpdateKind::PermissionRequest {
            id: "r1".into(),
            tool_call_id: Some("t9".into()),
            kind: "Bash".into(),
            summary: "rm -rf build".into(),
            options: vec!["allowOnce".into(), "allowForSession".into(), "deny".into()],
            subagent: None,
        }
    );
    let plain = json!({"tool_name": "Write", "input": {"file_path": "/w/a"}});
    assert!(
        matches!(map_permission_request("r2", &plain), SessionUpdateKind::PermissionRequest { options, .. } if options == ["allowOnce", "deny"])
    );

    assert_eq!(
        permission_response(&request, &Decision::AllowOnce),
        json!({"behavior": "allow", "updatedInput": {"command": "rm -rf build"}})
    );
    let session = permission_response(&request, &Decision::AllowForSession);
    assert_eq!(session["updatedPermissions"][0]["destination"], "session");
    assert_eq!(
        session["updatedPermissions"][0]["rules"][0]["ruleContent"],
        "rm:*"
    );
    assert_eq!(
        permission_response(
            &request,
            &Decision::Deny {
                reason: Some("别删".into())
            }
        ),
        json!({"behavior": "deny", "message": "别删"})
    );
    assert_eq!(
        permission_response(&request, &Decision::Deny { reason: None })["message"],
        "用户拒绝了这一步"
    );
}

#[test]
fn modes_and_version_gate() {
    assert_eq!(claude_permission_mode("ask"), "default");
    assert_eq!(claude_permission_mode("auto_edit"), "acceptEdits");
    assert_eq!(claude_permission_mode("full_access"), "bypassPermissions");
    assert!(version_supported("2.1.299 (Claude Code)").is_ok());
    assert!(version_supported("3.0.0 (Claude Code)").is_ok());
    assert!(version_supported("2.0.9 (Claude Code)")
        .unwrap_err()
        .contains("请升级"));
    assert!(version_supported("garbage").is_err());
    assert!(version_supported("2.1 (Claude Code)").is_ok());

    assert!(hooks_supported("2.1.89 (Claude Code)").is_ok());
    assert!(hooks_supported("2.2.0 (Claude Code)").is_ok());
    let old = hooks_supported("2.1.88 (Claude Code)").unwrap_err();
    assert!(old.contains("2.1.89") && old.contains("Hook"), "{old}");
    assert!(hooks_supported("2.0.9 (Claude Code)")
        .unwrap_err()
        .contains("原生会话"));
}

/// 2026-11-07: a background command is not a subagent, Claude's own
/// housekeeping is not shown, and both count until they end.
#[test]
fn background_commands_hidden_tasks_and_what_still_runs() {
    let mut m = ClaudeMapper::default();
    let (shell, _) = m.map(
        &json!({"type": "system", "subtype": "task_started", "task_id": "b1",
        "description": "npm run dev", "task_type": "local_bash"}),
    );
    assert!(
        matches!(&shell[0], SessionUpdateKind::Subagent { title, .. } if title == "后台命令：npm run dev")
    );
    let (hidden, _) = m.map(
        &json!({"type": "system", "subtype": "task_started", "task_id": "h1",
        "task_type": "local_agent", "is_backgrounded": true, "skip_transcript": true}),
    );
    assert!(hidden.is_empty());
    let (foreground, _) = m.map(
        &json!({"type": "system", "subtype": "task_started", "task_id": "k1",
        "description": "检索代码", "task_type": "local_agent"}),
    );
    assert_eq!(foreground.len(), 1);
    assert_eq!(m.background_tasks(), 2);
    assert!(m.background_agent_running());
    m.end_turn();
    assert_eq!(
        m.background_tasks(),
        2,
        "a turn's end leaves background tasks"
    );
    let (gone, _) = m.map(&json!({"type": "system", "subtype": "task_notification", "task_id": "h1", "status": "completed"}));
    assert!(gone.is_empty());
    let (_, _) = m.map(&json!({"type": "system", "subtype": "task_updated", "task_id": "b1", "patch": {"status": "killed"}}));
    assert_eq!(m.background_tasks(), 0);
    let (_, idle) =
        m.map(&json!({"type": "system", "subtype": "session_state_changed", "state": "idle"}));
    assert_eq!(idle, Some(ClaudeSignal::SessionIdle));
}

/// B1-7: a result that does not say it succeeded is a failure, and its text
/// (the reply) is not passed off as the error.
#[test]
fn a_result_without_a_subtype_fails_the_turn() {
    let mut m = ClaudeMapper::default();
    let (_, signal) = m.map(
        &json!({"type": "result", "is_error": false, "session_id": "s",
        "result": "Here is the answer."}),
    );
    assert_eq!(
        signal,
        Some(ClaudeSignal::TurnResult {
            failed: true,
            error: Some("Claude 结束这一轮时没有说结果（缺少 subtype），按失败记".into())
        })
    );
}

/// Review 1124b: behind the gateway a call starts with 0/0 usage and the
/// assistant messages repeat it; the counts come in the call's
/// `message_delta`. The 统计栏 must move then, not only at the result.
#[test]
fn counts_from_the_stream_when_the_messages_carry_none() {
    let mut m = ClaudeMapper::default();
    let usage = |updates: &[SessionUpdateKind]| {
        updates.iter().find_map(|u| match u {
            SessionUpdateKind::Usage {
                input_tokens,
                output_tokens,
                context_used,
                ..
            } => Some((*input_tokens, *output_tokens, *context_used)),
            _ => None,
        })
    };
    let (start, _) = m.map(
        &json!({"type": "stream_event", "event": {"type": "message_start",
        "message": {"id": "m1", "usage": {"input_tokens": 0, "output_tokens": 0}}}}),
    );
    assert_eq!(usage(&start), None);
    let (block, _) = m.map(
        &json!({"type": "assistant", "session_id": "s", "message": {"id": "m1",
        "content": [{"type": "thinking", "thinking": "hm"}],
        "usage": {"input_tokens": 0, "output_tokens": 0}}}),
    );
    assert_eq!(usage(&block), None);
    let (delta, _) = m.map(
        &json!({"type": "stream_event", "event": {"type": "message_delta",
        "delta": {"stop_reason": "tool_use"},
        "usage": {"input_tokens": 18774, "output_tokens": 274}}}),
    );
    assert_eq!(usage(&delta), Some((Some(18774), Some(274), Some(19048))));

    // The API's own shape: input at the start, only output in the delta.
    let (start, _) = m.map(
        &json!({"type": "stream_event", "event": {"type": "message_start",
        "message": {"id": "m2", "usage": {"input_tokens": 20000, "output_tokens": 1}}}}),
    );
    assert_eq!(usage(&start), Some((Some(38774), Some(275), Some(20001))));
    let (delta, _) = m.map(
        &json!({"type": "stream_event", "event": {"type": "message_delta",
        "delta": {}, "usage": {"output_tokens": 90}}}),
    );
    assert_eq!(usage(&delta), Some((Some(38774), Some(364), Some(20090))));
}

/// 2026-12-23: a hook that failed is one notice; one that ran well, its start
/// and the same end again are none.
#[test]
fn a_failed_hook_is_a_notice() {
    let mut mapper = ClaudeMapper::default();
    let response = |outcome: &str, code: i64| {
        json!({"type": "system", "subtype": "hook_response", "hook_id": "h", "hook_name": "Stop",
            "hook_event": "Stop", "stdout": "", "stderr": "no such file\n",
            "output": "no such file\n", "exit_code": code, "outcome": outcome})
    };
    let started = json!({"type": "system", "subtype": "hook_started", "hook_event": "Stop"});
    assert_eq!(mapper.map(&started), (vec![], None));
    assert_eq!(mapper.map(&response("success", 0)), (vec![], None));
    let (updates, signal) = mapper.map(&response("error", 1));
    assert_eq!(signal, None);
    assert_eq!(
        updates,
        [SessionUpdateKind::Notice {
            level: "warning".into(),
            message: "“回合结束”的 Hook 没跑成（退出码 1）：no such file".into(),
        }]
    );
    assert_eq!(mapper.map(&response("error", 1)), (vec![], None));
}
