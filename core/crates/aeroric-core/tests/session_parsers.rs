//! P3-04 首片金样测试：Claude/Codex 转录解析 + 旧客户端 serde 形状 + 损坏反例。
//!
//! fixture 来源：`~/.aeroric/agent-homes/**` 真实语料（claude 最小/中位、codex 最小/中位），
//! 按 `e3836e62:docs/native/extraction/sessions-corpus.md` §三 的脱敏变换表生成（补记二百四十一）：
//! 自由文本按**原字节长度**替换，`cwd`/`gitBranch`/`sessionId`/时间戳换固定常量，
//! 非 ASCII 与路径形态键值全部清零；入库前后都跑了 corpus §三 的零命中清单。
//! 测试**不得**读本机 `~/.aeroric`（`core-discovers-no-real-home` 守着）。

use aeroric_core::sessions::claude::parse_claude_session;
use aeroric_core::sessions::codex::parse_codex_session;
use aeroric_core::sessions::parser::parse_session_lines;
use aeroric_core::sessions::{SessionContent, SessionMessage};
use std::collections::BTreeMap;

fn fixture_lines(name: &str) -> Vec<String> {
    let path = format!(
        "{}/tests/fixtures/sessions/{name}.jsonl",
        env!("CARGO_MANIFEST_DIR")
    );
    let body =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("fixture {path} must exist: {e}"));
    assert!(
        body.is_ascii(),
        "fixture {name} carries non-ASCII bytes — the sanitizer's guarantee is broken"
    );
    // 探针本身不得含字面斜杠路径——`core-discovers-no-real-home` 扫的是源码文本，
    // 字面量会让守卫扫到自己的哨兵（本文件 2026-09-29 首跑就这么红了一次）。
    // "\x2f" 运行时等价于 '/'，源文本里不出现被禁子串；用户名同样不落地。
    for pat in ["\x2fUsers\x2f", "-Users-", "--Users-", "Downloads", "LYX"] {
        assert!(
            !body.contains(pat),
            "fixture {name} leaks real path fragment {pat:?}"
        );
    }
    body.lines().map(str::to_owned).collect()
}

fn histogram<T: Ord>(items: impl IntoIterator<Item = T>) -> BTreeMap<T, usize> {
    let mut map = BTreeMap::new();
    for item in items {
        *map.entry(item).or_insert(0) += 1;
    }
    map
}

fn type_of(line: &str) -> &str {
    // 只为断言行形状：取第一个 "type":"…" 的值。
    let start = line.find("\"type\":\"").unwrap() + 8;
    let rest = &line[start..];
    &rest[..rest.find('"').unwrap()]
}

fn kind(c: &SessionContent) -> &'static str {
    match c {
        SessionContent::Text { .. } => "text",
        SessionContent::ToolUse { .. } => "tool_use",
        SessionContent::ToolResult { .. } => "tool_result",
        SessionContent::Thinking { .. } => "thinking",
        SessionContent::Attachment { .. } => "attachment",
    }
}

fn shape_of(name: &str, is_codex: bool) -> Vec<(String, Vec<&'static str>)> {
    let lines = fixture_lines(name);
    if is_codex {
        let mut messages = Vec::new();
        parse_session_lines(&lines, true, &mut messages);
        messages
            .into_iter()
            .map(|m| (m.role, m.content.iter().map(kind).collect()))
            .collect()
    } else {
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        parse_claude_session(&refs)
            .into_iter()
            .map(|m| (m.role, m.content.iter().map(kind).collect()))
            .collect()
    }
}

#[test]
fn golden_fixture_shapes_are_pinned() {
    // 行数与 type 直方图来自脱敏前原文件（与解析器无关的语料形状）。
    let claude_min = fixture_lines("claude-min");
    assert_eq!(claude_min.len(), 7);
    assert_eq!(
        histogram(claude_min.iter().map(|l| type_of(l).to_owned())),
        BTreeMap::from([
            ("mode".to_owned(), 1),
            ("permission-mode".to_owned(), 1),
            ("file-history-snapshot".to_owned(), 1),
            ("user".to_owned(), 3),
            ("last-prompt".to_owned(), 1),
        ])
    );

    assert_eq!(fixture_lines("claude-mid").len(), 12);

    let codex_min = fixture_lines("codex-min");
    assert_eq!(codex_min.len(), 9);
    assert_eq!(
        histogram(codex_min.iter().map(|l| type_of(l).to_owned())),
        BTreeMap::from([
            ("session_meta".to_owned(), 1),
            ("event_msg".to_owned(), 3),
            ("response_item".to_owned(), 3),
            ("world_state".to_owned(), 1),
            ("turn_context".to_owned(), 1),
        ])
    );

    assert_eq!(fixture_lines("codex-mid").len(), 23);
}

#[test]
fn golden_claude_parses_to_expected_message_shape() {
    // 期望值＝迁移后的 core 解析器对金样的读数，2026-09-29 首片实测钉死；
    // 同一行为另由宿主 40 条既有测试经 re-export 复跑兜底（`--lib` 2465 不降）。
    assert_eq!(
        shape_of("claude-min", false),
        vec![
            ("user".to_owned(), vec!["text"]),
            ("user".to_owned(), vec!["text"]),
            ("user".to_owned(), vec!["text"]),
        ],
        "三条 user 行各产一条消息；mode/permission-mode/file-history-snapshot/last-prompt 全部静默跳过"
    );
    assert_eq!(
        shape_of("claude-mid", false),
        vec![
            ("user".to_owned(), vec!["text"]),
            ("assistant".to_owned(), vec!["text"]),
        ],
        "agent_listing/skill_listing/token_reminder/system 等噪声型 top-level 行不产消息"
    );
}

#[test]
fn golden_codex_parses_to_expected_message_shape() {
    assert_eq!(
        shape_of("codex-min", true),
        vec![
            ("user".to_owned(), vec!["text"]),
            ("user".to_owned(), vec!["text"]),
        ]
    );
    assert_eq!(
        shape_of("codex-mid", true),
        vec![
            ("user".to_owned(), vec!["text", "text"]),
            ("user".to_owned(), vec!["text"]),
            ("user".to_owned(), vec!["text"]),
        ],
        "event_msg 与 response_item 双写的重复文本按宿主原行为归并"
    );
}

#[test]
fn serde_wire_shape_is_pinned_for_every_content_variant() {
    // 旧客户端 JSON 的形状契约：tag 名、snake_case、messageId/mediaType 改名、
    // message_id=None 时字段整个缺席。任何一处变形，React 会话视图就渲染不出。
    let cases = [
        SessionContent::Text {
            text: "hello".into(),
        },
        SessionContent::ToolUse {
            id: "t1".into(),
            name: "Read".into(),
            input: "{}".into(),
        },
        SessionContent::ToolResult {
            id: "t1".into(),
            output: "ok".into(),
            failed: false,
        },
        SessionContent::Thinking {
            thinking: "hmm".into(),
        },
        SessionContent::Attachment {
            name: "f.md".into(),
            media_type: "text/markdown".into(),
            source: "data:text/markdown;base64,AAA".into(),
        },
    ];
    let rendered: Vec<String> = cases
        .iter()
        .map(|c| serde_json::to_string(c).unwrap())
        .collect();
    assert_eq!(rendered[0], r#"{"type":"text","text":"hello"}"#);
    assert_eq!(
        rendered[1],
        r#"{"type":"tool_use","id":"t1","name":"Read","input":"{}"}"#
    );
    assert_eq!(
        rendered[2],
        r#"{"type":"tool_result","id":"t1","output":"ok"}"#
    );
    assert_eq!(rendered[3], r#"{"type":"thinking","thinking":"hmm"}"#);
    assert_eq!(
        rendered[4],
        r#"{"type":"attachment","name":"f.md","mediaType":"text/markdown","source":"data:text/markdown;base64,AAA"}"#
    );

    let with_id = SessionMessage {
        role: "user".into(),
        content: vec![cases[0].clone()],
        message_id: Some("m-1".into()),
    };
    assert_eq!(
        serde_json::to_string(&with_id).unwrap(),
        r#"{"role":"user","content":[{"type":"text","text":"hello"}],"messageId":"m-1"}"#
    );
    let without_id = SessionMessage {
        role: "assistant".into(),
        content: vec![cases[3].clone()],
        message_id: None,
    };
    assert_eq!(
        serde_json::to_string(&without_id).unwrap(),
        r#"{"role":"assistant","content":[{"type":"thinking","thinking":"hmm"}]}"#,
        "messageId must vanish, not serialize as null"
    );
}

#[test]
fn corrupted_and_off_dialect_lines_produce_no_messages_and_no_panic() {
    // corpus §一：自然损坏在真实语料里 0 例，反例必须自己合成——四种形态。
    let long_text = "y".repeat(300_000);
    let mut messages: Vec<SessionMessage> = Vec::new();
    parse_session_lines(
        &[
            r#"{"type":"user","message":{"content":"半条"#.to_owned(), // 截断的 JSON
            r#"[1,2,3]"#.to_owned(),                                   // 非 object 行
            r#"{"no_type":"x"}"#.to_owned(),                           // type 缺失
            format!(r#"{{"type":"user","message":{{"content":"{long_text}"}}}}"#), // 超长单行
        ],
        false,
        &mut messages,
    );
    assert_eq!(messages.len(), 1, "only the long valid line may survive");
    let SessionContent::Text { text } = &messages[0].content[0] else {
        panic!("long line must parse as one text block");
    };
    assert_eq!(text.len(), 300_000);

    let mut codex_messages: Vec<SessionMessage> = Vec::new();
    parse_session_lines(
        &[
            r#"{"type":"event_ms"#.to_owned(), // codex 侧同样不 panic
            "not json at all".to_owned(),
            r#"{"type":"response_item","payload":{"type":"unknown_kind"}}"#.to_owned(),
        ],
        true,
        &mut codex_messages,
    );
    assert!(codex_messages.is_empty());
}

#[test]
fn codex_merges_assistant_parts_and_dedups_adjacent_user_text() {
    // 去重规则只对**紧邻的上一条 user 消息**生效（宿主
    // `parse_session_messages_preserves_codex_tool_output_for_handoff` 依赖的行为）；
    // 间隔了 assistant 之后的重复 user 行按原行为另起一条，不得"顺手"合并。
    let lines = vec![
        r#"{"type":"event_msg","payload":{"type":"user_message","message":"same prompt"}}"#.to_owned(),
        r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"same prompt"}]}}"#.to_owned(),
        r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"part one"}]}}"#.to_owned(),
        r#"{"type":"response_item","payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"thinking alpha"}]}}"#.to_owned(),
        r#"{"type":"event_msg","payload":{"type":"user_message","message":"same prompt"}}"#.to_owned(),
        r#"{"type":"response_item","payload":{"type":"reasoning","summary":["plain string instead of object"]}}"#.to_owned(),
    ];
    let mut messages = Vec::new();
    parse_session_lines(&lines, true, &mut messages);
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.role.clone(), m.content.iter().map(kind).collect::<Vec<_>>()))
            .collect::<Vec<_>>(),
        vec![
            ("user".to_owned(), vec!["text"]),
            ("assistant".to_owned(), vec!["text", "thinking"]),
            ("user".to_owned(), vec!["text"]),
        ],
        "第 2 行并入第 1 行（紧邻 user）；reasoning 并入 assistant；第 5 行因上一条是 assistant 而另起；第 6 行字符串形 summary 如实丢弃"
    );

    let bare = parse_codex_session(&[
        r#"{"type":"event_msg","payload":{"type":"user_message","message":"solo"}}"#,
        r#"{"type":"event_msg","payload":{"type":"user_message","message":"solo"}}"#,
    ]);
    assert_eq!(bare.len(), 1);
    assert_eq!(bare[0].content.len(), 1);

    let mut noise = Vec::new();
    parse_session_lines(
        &[
            r#"{"type":"response_item","payload":{"type":"reasoning","summary":["plain string instead of object"]}}"#.to_owned(),
        ],
        true,
        &mut noise,
    );
    assert!(
        noise.is_empty(),
        "string-array summary joins to empty thinking and is dropped —不产空块"
    );
}

/// 目检 1129a：被拒的一轮只留下用户消息、没有回答；同一句再发一次是另一条
/// 消息。两条各带自己 id 的 user 项不合并，否则历史少了几轮，每轮的用时和
/// “没跑成”从后往前对，就对到了更早的一轮上。
#[test]
fn codex_user_items_with_their_own_ids_stay_apart_even_with_the_same_text() {
    let ask = |id: &str| {
        format!(
            r#"{{"type":"response_item","payload":{{"type":"message","id":"{id}","role":"user","content":[{{"type":"input_text","text":"Call list_roles"}}]}}}}"#
        )
    };
    let started = r#"{"type":"event_msg","payload":{"type":"task_started"}}"#;
    let lines = [
        started.to_owned(),
        ask("msg_1"),
        started.to_owned(),
        ask("msg_2"),
        // Codex's own event for the same turn has no id: still folded in.
        r#"{"type":"event_msg","payload":{"type":"user_message","message":"Call list_roles"}}"#.to_owned(),
        r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"6"}]}}"#.to_owned(),
    ];
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let messages = parse_codex_session(&refs);
    let shape: Vec<(String, Option<String>, usize)> = messages
        .iter()
        .map(|m| (m.role.clone(), m.message_id.clone(), m.content.len()))
        .collect();
    assert_eq!(
        shape,
        vec![
            ("user".to_owned(), Some("msg_1".to_owned()), 1),
            ("user".to_owned(), Some("msg_2".to_owned()), 1),
            ("assistant".to_owned(), None, 1),
        ]
    );
}

/// 2026-11-08：Codex 原生多代理在落盘记录里是普通函数调用。形状取自 0.163 的
/// 真实记录（v2 的 spawn 消息是加密串）和同版本 v1 的探针记录。
#[test]
fn codex_code_mode_exec_cells_are_named_by_the_mcp_tools_they_call() {
    let messages = parse_codex_session(&[
        r#"{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"c1","input":"text(await tools.mcp__aeroric_context__read_reference({repo:\"r\",path:\"a.go\"}));"}}"#,
        r#"{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"c2","input":"text(await tools.exec_command({cmd:\"ls\"}));"}}"#,
        r#"{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"c3","input":"a(tools.mcp__aeroric_context__search_wiki({})); b(tools.mcp__aeroric_context__read_wiki({})); c(tools.mcp__aeroric_context__search_wiki({}))"}}"#,
    ]);
    let names: Vec<String> = messages
        .iter()
        .flat_map(|m| m.content.iter())
        .filter_map(|c| match c {
            SessionContent::ToolUse { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        names,
        [
            "aeroric_context.read_reference",
            "exec",
            "aeroric_context.search_wiki, aeroric_context.read_wiki"
        ]
    );
}

#[test]
fn codex_multi_agent_calls_become_subagent_cards_with_their_child_s_report() {
    let tool_uses = |messages: &[SessionMessage]| -> Vec<(String, String, String)> {
        messages
            .iter()
            .flat_map(|m| m.content.iter())
            .filter_map(|c| match c {
                SessionContent::ToolUse { id, name, input } => {
                    Some((id.clone(), name.clone(), input.clone()))
                }
                _ => None,
            })
            .collect()
    };
    let result_of = |messages: &[SessionMessage], wanted: &str| -> String {
        messages
            .iter()
            .flat_map(|m| m.content.iter())
            .find_map(|c| match c {
                SessionContent::ToolResult { id, output, .. } if id == wanted => {
                    Some(output.clone())
                }
                _ => None,
            })
            .unwrap_or_default()
    };

    let v2 = parse_codex_session(&[
        r#"{"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","namespace":"collaboration","arguments":"{\"task_name\":\"subagent_probe\",\"message\":\"gAAAAABq71aAz2tYwXpuq_cBLthUldACzjzjly4Aspqk2VPEMAiLyLfbC0UB2_f3LCmE64cqzSz\"}","call_id":"c-spawn"}}"#,
        r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"SubAgentActivity","id":"c-spawn","kind":"started","agent_thread_id":"th-kid","agent_path":"/root/subagent_probe"}}}"#,
        r#"{"type":"response_item","payload":{"type":"function_call_output","id":"fco_1","call_id":"c-spawn","output":"{\"task_name\":\"/root/subagent_probe\"}"}}"#,
        // 2026-11-08 review: a delivered `send_message` is recorded with an empty output.
        r#"{"type":"response_item","payload":{"type":"function_call","name":"send_message","namespace":"collaboration","arguments":"{\"target\":\"subagent_probe\",\"message\":\"gAAAAABq72qSBoro1nvKvbfr0hF1O-qVG7xtbSKOHAW8qL04vMj1KRE4i1VXH8_BTx5WrLkro\"}","call_id":"c-send"}}"#,
        r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"SubAgentActivity","id":"c-send","kind":"interacted","agent_thread_id":"th-kid","agent_path":"/root/subagent_probe"}}}"#,
        r#"{"type":"response_item","payload":{"type":"function_call_output","id":"fco_3","call_id":"c-send","output":""}}"#,
        r#"{"type":"response_item","payload":{"type":"function_call","name":"wait_agent","namespace":"collaboration","arguments":"{\"timeout_ms\":10000}","call_id":"c-wait"}}"#,
        r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"SubAgentActivity","id":"subagent-completed-ku1","kind":"completed","agent_thread_id":"th-kid","agent_path":"/root/subagent_probe"}}}"#,
        r#"{"type":"response_item","payload":{"type":"function_call_output","id":"fco_2","call_id":"c-wait","output":"{\"message\":\"Wait completed.\",\"timed_out\":false}"}}"#,
        r#"{"type":"response_item","payload":{"type":"agent_message","author":"/root/subagent_probe","recipient":"/root","content":[{"type":"input_text","text":"Message Type: FINAL_ANSWER\nTask name: /root\nSender: /root/subagent_probe\nPayload:\ntouch failed: Operation not permitted"}]}}"#,
    ]);
    let uses = tool_uses(&v2);
    assert_eq!(
        uses.iter()
            .map(|(id, name, _)| (id.as_str(), name.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("c-spawn", "Agent"),
            ("c-send", "Agent"),
            ("c-wait", "Agent")
        ],
        "多代理调用都显示成子代理卡，和 Claude 的 Agent 工具同名（人形图标）"
    );
    assert!(uses[0]
        .2
        .contains("\"description\": \"子代理 subagent_probe\""));
    assert!(
        !uses[0].2.contains("gAAAAA"),
        "加密的 spawn 消息不显示：{}",
        uses[0].2
    );
    assert!(uses[1].2.contains("\"description\": \"给子代理发消息\""));
    assert!(!uses[1].2.contains("gAAAAA"));
    assert!(
        v2.iter().flat_map(|m| m.content.iter()).any(
            |c| matches!(c, SessionContent::ToolResult { id, output, .. } if id == "c-send" && output.is_empty())
        ),
        "输出为空也有结果记录，调用算完成而不是未完成"
    );
    assert!(uses[2].2.contains("\"description\": \"等待子代理\""));
    assert_eq!(
        result_of(&v2, "c-spawn"),
        "子代理 subagent_probe 开始\n子代理 subagent_probe 完成\n回报：touch failed: Operation not permitted"
    );
    assert!(
        !v2.iter()
            .flat_map(|m| m.content.iter())
            .any(|c| matches!(c, SessionContent::Text { text } if text.contains("FINAL_ANSWER"))),
        "代理之间的消息不当作对话显示"
    );

    let v1 = parse_codex_session(&[
        r#"{"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","namespace":"multi_agent_v1","arguments":"{\"message\": \"run the tests\"}","call_id":"p-spawn"}}"#,
        r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CollabAgentToolCall","id":"p-spawn","tool":"spawn_agent","status":"completed","receiver_thread_ids":["th-v1"]}}}"#,
        r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"p-spawn","output":"{\"agent_id\":\"th-v1\",\"nickname\":\"Volta\"}"}}"#,
        r#"{"type":"response_item","payload":{"type":"function_call","name":"wait","arguments":"{}","call_id":"other-wait"}}"#,
    ]);
    let uses = tool_uses(&v1);
    assert!(uses[0].2.contains("\"description\": \"子代理 Volta\""));
    assert!(
        uses[0].2.contains("\"message\": \"run the tests\""),
        "明文的任务照常显示"
    );
    assert!(uses[0].2.contains("\"thread\": \"th-v1\""));
    assert_eq!(result_of(&v1, "p-spawn"), "子代理 Volta 开始");
    assert_eq!(
        uses[1].1, "wait",
        "没有多代理命名空间的同名工具不当作子代理"
    );
}

/// Round-5 review (2026-11-18): a tool the host refused (Claude writes
/// `is_error: true`) stays failed in history; a normal result carries no
/// `failed` on the wire.
#[test]
fn a_refused_claude_tool_stays_failed_in_history() {
    let lines = [
        r#"{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"tool_use","id":"t1","name":"ExitPlanMode","input":{"plan":"p"}},{"type":"tool_use","id":"t2","name":"Read","input":{}}]}}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":"这是只读会话：不能改文件、执行命令或交计划。"}]}}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t2","content":"ok"}]}}"#,
    ];
    let messages = parse_claude_session(&lines);
    let results: Vec<(&str, bool)> = messages
        .iter()
        .flat_map(|m| &m.content)
        .filter_map(|c| match c {
            SessionContent::ToolResult { id, failed, .. } => Some((id.as_str(), *failed)),
            _ => None,
        })
        .collect();
    assert_eq!(results, [("t1", true), ("t2", false)]);
    let wire: Vec<serde_json::Value> = messages
        .iter()
        .flat_map(|m| &m.content)
        .filter(|c| matches!(c, SessionContent::ToolResult { .. }))
        .map(|c| serde_json::to_value(c).unwrap())
        .collect();
    assert_eq!(wire[0]["failed"], true);
    assert!(wire[1].get("failed").is_none(), "{}", wire[1]);
    let back: SessionContent = serde_json::from_value(wire[1].clone()).unwrap();
    assert!(matches!(
        back,
        SessionContent::ToolResult { failed: false, .. }
    ));
}

/// 2026-11-18: a Codex call whose process exited non-zero (or the user
/// rejected) is failed in history, by the same rule as the turn bill.
#[test]
fn a_failed_codex_call_stays_failed_in_history() {
    let messages = parse_codex_session(&[
        r#"{"type":"response_item","payload":{"type":"function_call","name":"exec_command","call_id":"c1","arguments":"{\"cmd\":\"cargo test\"}"}}"#,
        r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":"Chunk ID: 1\nProcess exited with code 101\nOutput:\nerror"}}"#,
        r#"{"type":"response_item","payload":{"type":"function_call","name":"exec_command","call_id":"c2","arguments":"{\"cmd\":\"ls\"}"}}"#,
        r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"c2","output":"Chunk ID: 2\nProcess exited with code 0\nOutput:\na.rs"}}"#,
    ]);
    let flags: Vec<(&str, bool)> = messages
        .iter()
        .flat_map(|m| &m.content)
        .filter_map(|c| match c {
            SessionContent::ToolResult { id, failed, .. } => Some((id.as_str(), *failed)),
            _ => None,
        })
        .collect();
    assert_eq!(flags, [("c1", true), ("c2", false)]);
}

/// 2026-12-11: a background task's report that Claude starts a turn on is not
/// something the person typed; after a 402 two of them showed as messages.
#[test]
fn a_claude_task_notification_is_not_a_message_from_the_person() {
    let lines = [
        r#"{"type":"user","message":{"role":"user","content":"先看项目"}}"#,
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"API Error: 402"}]}}"#,
        r#"{"type":"user","origin":{"kind":"task-notification"},"message":{"role":"user","content":"<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n</task-notification>"}}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"<task-notification>\n<task-id>a2</task-id>\n</task-notification>"}]}}"#,
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"API Error: 402"}]}}"#,
    ];
    let messages = parse_claude_session(&lines);
    let users: Vec<_> = messages.iter().filter(|m| m.role == "user").collect();
    assert_eq!(users.len(), 1);
    assert!(matches!(&users[0].content[0], SessionContent::Text { text } if text == "先看项目"));
    assert_eq!(messages.len(), 3);
}
