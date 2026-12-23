use std::sync::{OnceLock, Weak};

use super::*;
use crate::sessions::live::codex::fake::{asking, launched, launcher, until, Peer, Sink};
use crate::sessions::live::update::{Replay, SessionUpdate, ToolKind};

struct Harness {
    session: Arc<CodexSession>,
    sink: Arc<Sink>,
    log: SharedLog,
    peers: mpsc::UnboundedReceiver<Peer>,
}

fn spec() -> CodexSessionSpec {
    CodexSessionSpec {
        extra_dirs: Vec::new(),
        task_id: "t1".into(),
        project_id: "p1".into(),
        generation: 3,
        agent: "codex".into(),
        cwd: "/w".into(),
        permission: "auto_edit".into(),
        model: Some("gpt-5".into()),
        effort: None,
        thread_id: None,
    }
}

fn start(spec: CodexSessionSpec) -> Harness {
    let (launcher, peers) = launcher();
    let sink = Arc::new(Sink::default());
    let log = SharedLog::new(&spec.task_id);
    let session = CodexSession::start(
        spec,
        CodexServer::new(launcher),
        Arc::clone(&sink) as Arc<dyn LiveStatusSink>,
        log.clone(),
        &tokio::runtime::Handle::current(),
    );
    Harness {
        session,
        sink,
        log,
        peers,
    }
}

/// Launch → thread/start → turn/start → turn/started, as a first prompt does.
async fn running(h: &mut Harness) -> Peer {
    h.session.prompt("hi".into()).unwrap();
    let mut peer = launched(&mut h.peers).await;
    peer.handshake().await;
    let start = peer.expect("thread/start").await;
    assert_eq!(
        start["params"],
        json!({"cwd": "/w", "approvalPolicy": "on-request", "sandbox": "workspace-write", "model": "gpt-5"})
    );
    peer.reply(
        &start,
        json!({"thread": {"id": "th1", "path": "/s/th1.jsonl"}}),
    );
    let turn = peer.expect("turn/start").await;
    assert_eq!(turn["params"]["threadId"], "th1");
    assert_eq!(
        turn["params"]["input"],
        json!([{"type": "text", "text": "hi", "text_elements": []}])
    );
    assert_eq!(
        turn["params"]["sandboxPolicy"],
        json!({"type": "workspaceWrite"})
    );
    assert_eq!(turn["params"]["model"], "gpt-5");
    peer.reply(&turn, json!({"turn": {"id": "u1"}}));
    peer.notify(
        "turn/started",
        json!({"threadId": "th1", "turn": {"id": "u1"}}),
    );
    let sink = Arc::clone(&h.sink);
    until("running", move || {
        sink.last_status() == Some(TaskStatus::Running)
    })
    .await;
    peer
}

fn complete(peer: &Peer, status: &str) {
    peer.notify(
        "turn/completed",
        json!({"threadId": "th1", "turn": {"id": "u1", "status": status}}),
    );
}

#[tokio::test]
async fn a_prompt_runs_one_turn_and_settles_done() {
    let mut h = start(spec());
    let peer = running(&mut h).await;
    peer.notify(
        "item/agentMessage/delta",
        json!({"threadId": "th1", "itemId": "m1", "delta": "你好"}),
    );
    complete(&peer, "completed");
    let sink = Arc::clone(&h.sink);
    until("done", move || sink.last_status() == Some(TaskStatus::Done)).await;

    assert_eq!(
        h.sink.statuses(),
        vec![TaskStatus::Running, TaskStatus::Done]
    );
    assert!(h
        .sink
        .statuses
        .lock()
        .iter()
        .all(|(_, _, generation)| *generation == 3));
    assert_eq!(
        *h.sink.sessions.lock(),
        vec![("th1".to_string(), Some("/s/th1.jsonl".to_string()))]
    );
    assert_eq!(
        h.sink.update_types(),
        vec!["turnStarted", "messageChunk", "turnEnded"]
    );
    let Replay::Updates(updates) = h.log.since(0) else {
        panic!("no gap expected")
    };
    assert_eq!(
        updates.iter().map(|u| u.seq).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    let snapshot = h.session.snapshot();
    assert_eq!(snapshot.session_id.as_deref(), Some("th1"));
    assert!(!snapshot.turn_active);
    assert!(h.session.idle_since_ms().is_some());
}

/// Reads the driver's own snapshot the moment a turn update arrives, as the
/// delegation return and the delivery queue do (their `idle()` is
/// `!snapshot().turn_active`).
struct Witness {
    sink: Arc<Sink>,
    session: OnceLock<Weak<CodexSession>>,
    seen: Mutex<Vec<(&'static str, Option<bool>)>>,
}

impl LiveStatusSink for Witness {
    fn status(
        &self,
        project: &str,
        task: &str,
        generation: u64,
        status: TaskStatus,
        reason: Option<String>,
    ) {
        self.sink.status(project, task, generation, status, reason);
    }

    fn session(
        &self,
        project: &str,
        task: &str,
        family: ProtocolFamily,
        agent: &str,
        id: &str,
        path: Option<&str>,
    ) {
        self.sink.session(project, task, family, agent, id, path);
    }

    fn update(&self, update: &SessionUpdate) {
        let turn = match update.kind {
            SessionUpdateKind::TurnStarted { .. } => Some("started"),
            SessionUpdateKind::TurnEnded { .. } => Some("ended"),
            _ => None,
        };
        if let Some(turn) = turn {
            let active = self
                .session
                .get()
                .and_then(Weak::upgrade)
                .map(|session| session.snapshot().turn_active);
            self.seen.lock().push((turn, active));
        }
        self.sink.update(update);
    }
}

/// 2026-12-21 (M5): whoever hears TurnEnded must already read the session as
/// idle. The delegation return read it too early and kept the results for one
/// more turn.
#[tokio::test]
async fn a_turns_start_and_end_are_seen_with_the_snapshot_agreeing() {
    let (launcher, peers) = launcher();
    let sink = Arc::new(Sink::default());
    let witness = Arc::new(Witness {
        sink: Arc::clone(&sink),
        session: OnceLock::new(),
        seen: Mutex::new(Vec::new()),
    });
    let spec = spec();
    let log = SharedLog::new(&spec.task_id);
    let session = CodexSession::start(
        spec,
        CodexServer::new(launcher),
        Arc::clone(&witness) as Arc<dyn LiveStatusSink>,
        log.clone(),
        &tokio::runtime::Handle::current(),
    );
    let _ = witness.session.set(Arc::downgrade(&session));
    let mut h = Harness {
        session,
        sink,
        log,
        peers,
    };
    let peer = running(&mut h).await;
    complete(&peer, "completed");
    let sink = Arc::clone(&h.sink);
    until("done", move || sink.last_status() == Some(TaskStatus::Done)).await;

    assert_eq!(
        *witness.seen.lock(),
        vec![("started", Some(true)), ("ended", Some(false))]
    );
    assert_eq!(
        h.sink.statuses(),
        vec![TaskStatus::Running, TaskStatus::Done]
    );
}

#[tokio::test]
async fn a_repeated_warning_is_shown_once_per_session() {
    let mut h = start(spec());
    let peer = running(&mut h).await;
    for message in [
        "Model metadata not found",
        "Model metadata not found",
        "Other",
    ] {
        peer.notify("warning", json!({"threadId": "th1", "message": message}));
    }
    complete(&peer, "completed");
    let sink = Arc::clone(&h.sink);
    until("done", move || sink.last_status() == Some(TaskStatus::Done)).await;
    let Replay::Updates(updates) = h.log.since(0) else {
        panic!("no gap expected")
    };
    let notices: Vec<String> = updates
        .iter()
        .filter_map(|u| match &u.kind {
            SessionUpdateKind::Error { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(notices, ["Model metadata not found", "Other"]);
}

/// E15: a server Codex could not start is named in the session.
#[tokio::test]
async fn a_failed_mcp_start_is_said_in_the_session() {
    let mut h = start(spec());
    let peer = running(&mut h).await;
    peer.notify(
        "mcpServer/startupStatus/updated",
        json!({"threadId": "th1", "name": "aeroric_context", "status": "starting"}),
    );
    peer.notify(
        "mcpServer/startupStatus/updated",
        json!({"threadId": "th1", "name": "aeroric_context", "status": "failed",
            "error": "tools/list timed out"}),
    );
    complete(&peer, "completed");
    let sink = Arc::clone(&h.sink);
    until("done", move || sink.last_status() == Some(TaskStatus::Done)).await;
    let Replay::Updates(updates) = h.log.since(0) else {
        panic!("no gap expected")
    };
    let notices: Vec<(String, String)> = updates
        .iter()
        .filter_map(|u| match &u.kind {
            SessionUpdateKind::Notice { level, message } => Some((level.clone(), message.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0].0, "error");
    assert!(
        notices[0].1.contains("aeroric_context") && notices[0].1.contains("tools/list timed out")
    );
}

/// E15 (review 2026-11-22): Codex starts the servers during `thread/start`,
/// so their status names the thread before its id is known here; it was
/// taken for a subagent's and dropped. A subagent thread's own server is
/// still not the session's.
#[tokio::test]
async fn an_mcp_status_during_thread_start_is_the_sessions() {
    let mut h = start(spec());
    h.session.prompt("hi".into()).unwrap();
    let mut peer = launched(&mut h.peers).await;
    peer.handshake().await;
    let start = peer.expect("thread/start").await;
    peer.notify(
        "mcpServer/startupStatus/updated",
        json!({"threadId": "th1", "name": "cu-broken-mcp", "status": "starting"}),
    );
    peer.notify(
        "mcpServer/startupStatus/updated",
        json!({"threadId": "th1", "name": "cu-broken-mcp", "status": "failed",
            "error": "No such file or directory"}),
    );
    peer.reply(
        &start,
        json!({"thread": {"id": "th1", "path": "/s/th1.jsonl"}}),
    );
    let turn = peer.expect("turn/start").await;
    peer.reply(&turn, json!({"turn": {"id": "u1"}}));
    peer.notify(
        "turn/started",
        json!({"threadId": "th1", "turn": {"id": "u1"}}),
    );
    peer.notify(
        "mcpServer/startupStatus/updated",
        json!({"threadId": "th-child", "name": "child-only", "status": "failed"}),
    );
    complete(&peer, "completed");
    let sink = Arc::clone(&h.sink);
    until("done", move || sink.last_status() == Some(TaskStatus::Done)).await;
    let Replay::Updates(updates) = h.log.since(0) else {
        panic!("no gap expected")
    };
    let notices: Vec<String> = updates
        .iter()
        .filter_map(|u| match &u.kind {
            SessionUpdateKind::Notice { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("cu-broken-mcp") && notices[0].contains("No such file"));
}

#[tokio::test]
async fn an_approval_waits_for_the_user_and_a_reasoned_denial_steers() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    peer.request(
        7,
        "item/commandExecution/requestApproval",
        json!({"threadId": "th1", "itemId": "c1", "command": "rm -rf x"}),
    );
    let sink = Arc::clone(&h.sink);
    until("input required", move || {
        sink.last_status() == Some(TaskStatus::InputRequired)
    })
    .await;
    let pending = h.session.snapshot().pending;
    assert_eq!(pending.len(), 1);
    assert_eq!(
        (pending[0].id.as_str(), pending[0].summary.as_str()),
        ("7", "rm -rf x")
    );
    assert_eq!(
        h.session.respond("8", Decision::AllowOnce),
        Err(DriverError::UnknownRequest("8".into()))
    );

    h.session
        .respond(
            "7",
            Decision::Deny {
                reason: Some("别删".into()),
            },
        )
        .unwrap();
    assert_eq!(
        peer.next().await,
        json!({"jsonrpc": "2.0", "id": 7, "result": {"decision": "decline"}})
    );
    let steer = peer.expect("turn/steer").await;
    assert_eq!(steer["params"]["expectedTurnId"], "u1");
    assert!(steer["params"]["input"][0]["text"]
        .as_str()
        .unwrap()
        .contains("别删"));
    peer.reply(&steer, json!({"turnId": "u1"}));
    let sink = Arc::clone(&h.sink);
    until("running again", move || {
        sink.last_status() == Some(TaskStatus::Running)
    })
    .await;
    assert!(h.session.snapshot().pending.is_empty());
    assert!(h
        .sink
        .update_types()
        .contains(&"permissionResolved".to_string()));
}

#[tokio::test]
async fn an_allowance_is_answered_in_codex_terms_without_a_steer() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    peer.request(
        8,
        "item/fileChange/requestApproval",
        json!({"threadId": "th1", "itemId": "f1"}),
    );
    let sink = Arc::clone(&h.sink);
    until("input required", move || {
        sink.last_status() == Some(TaskStatus::InputRequired)
    })
    .await;
    h.session.respond("8", Decision::AllowForSession).unwrap();
    assert_eq!(
        peer.next().await["result"],
        json!({"decision": "acceptForSession"})
    );
    peer.silent().await;
}

#[tokio::test]
async fn interrupting_settles_interrupted_and_configuration_applies_to_the_next_turn() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    h.session
        .configure(ConfigChange {
            model: Some("gpt-x".into()),
            permission: Some("full_access".into()),
            effort: Some("high".into()),
        })
        .unwrap();
    h.session.interrupt().unwrap();
    let interrupt = peer.expect("turn/interrupt").await;
    assert_eq!(
        interrupt["params"],
        json!({"threadId": "th1", "turnId": "u1"})
    );
    peer.reply(&interrupt, json!({}));
    complete(&peer, "interrupted");
    let sink = Arc::clone(&h.sink);
    until("interrupted", move || {
        sink.last_status() == Some(TaskStatus::Interrupted)
    })
    .await;
    assert!(h.session.interrupt().is_err(), "nothing left to interrupt");

    h.session.prompt("next".into()).unwrap();
    let turn = peer.expect("turn/start").await;
    assert_eq!(turn["params"]["model"], "gpt-x");
    assert_eq!(turn["params"]["effort"], "high");
    assert_eq!(turn["params"]["approvalPolicy"], "never");
    assert_eq!(
        turn["params"]["sandboxPolicy"],
        json!({"type": "dangerFullAccess"})
    );
    assert_eq!(h.session.snapshot().model.as_deref(), Some("gpt-x"));
}

#[tokio::test]
async fn a_failed_turn_carries_codex_s_reason() {
    let mut h = start(spec());
    let peer = running(&mut h).await;
    peer.notify(
        "turn/completed",
        json!({"threadId": "th1", "turn": {"id": "u1", "status": "failed", "error": {"message": "quota"}}}),
    );
    let sink = Arc::clone(&h.sink);
    until("failed", move || {
        sink.last_status() == Some(TaskStatus::Failed)
    })
    .await;
    assert_eq!(
        h.sink.statuses.lock().last().unwrap().1.as_deref(),
        Some("quota")
    );
}

#[tokio::test]
async fn a_crash_fails_the_turn_and_the_next_prompt_resumes_on_a_new_process() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    peer.request(
        9,
        "item/commandExecution/requestApproval",
        json!({"threadId": "th1", "command": "ls"}),
    );
    let sink = Arc::clone(&h.sink);
    until("input required", move || {
        sink.last_status() == Some(TaskStatus::InputRequired)
    })
    .await;
    peer.close();
    let sink = Arc::clone(&h.sink);
    until("failed", move || {
        sink.last_status() == Some(TaskStatus::Failed)
    })
    .await;
    assert_eq!(
        h.sink.statuses.lock().last().unwrap().1.as_deref(),
        Some("Codex 进程已退出")
    );
    assert!(h.session.snapshot().pending.is_empty());

    h.session.prompt("again".into()).unwrap();
    let mut second = launched(&mut h.peers).await;
    second.handshake().await;
    let resume = second.expect("thread/resume").await;
    assert_eq!(resume["params"], json!({"threadId": "th1"}));
    second.reply(&resume, json!({"thread": {"id": "th1"}}));
    let turn = second.expect("turn/start").await;
    assert_eq!(turn["params"]["input"][0]["text"], "again");
}

#[tokio::test]
async fn suspending_an_idle_session_unsubscribes_and_a_prompt_resumes_it() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    complete(&peer, "completed");
    let sink = Arc::clone(&h.sink);
    until("done", move || sink.last_status() == Some(TaskStatus::Done)).await;

    h.session.suspend();
    let unsubscribe = peer.expect("thread/unsubscribe").await;
    assert_eq!(unsubscribe["params"], json!({"threadId": "th1"}));
    peer.reply(&unsubscribe, json!({"status": "unsubscribed"}));
    let session = Arc::clone(&h.session);
    until("released", move || session.idle_since_ms().is_none()).await;

    h.session.prompt("back".into()).unwrap();
    let resume = peer.expect("thread/resume").await;
    peer.reply(&resume, json!({"thread": {"id": "th1"}}));
    peer.expect("turn/start").await;
    assert!(
        h.peers.try_recv().is_err(),
        "the same process serves the resume"
    );
}

#[tokio::test]
async fn a_request_the_driver_does_not_handle_is_refused_and_kept_as_unknown() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    peer.request(
        11,
        "item/tool/requestUserInput",
        json!({"threadId": "th1", "questions": []}),
    );
    let refused = peer.next().await;
    assert_eq!(
        (refused["id"].clone(), refused["error"]["code"].clone()),
        (json!(11), json!(-32601))
    );
    let sink = Arc::clone(&h.sink);
    until("unknown kept", move || {
        sink.update_types().contains(&"unknown".to_string())
    })
    .await;
}

/// 2026-12-22: an MCP server's own question cannot be answered here: it is
/// declined at once, not left waiting, and the page says what was asked.
#[tokio::test]
async fn a_servers_own_question_is_declined_and_said() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    peer.request(
        12,
        "mcpServer/elicitation/request",
        json!({"threadId": "th1", "serverName": "linear", "mode": "form", "message": "哪个团队？",
            "requestedSchema": {"type": "object", "properties": {"team": {"type": "string"}}}}),
    );
    let answered = peer.next().await;
    assert_eq!(
        (answered["id"].clone(), answered["result"].clone()),
        (json!(12), json!({"action": "decline"}))
    );
    let sink = Arc::clone(&h.sink);
    until("said", move || {
        sink.update_types().contains(&"notice".to_string())
    })
    .await;
    let Replay::Updates(updates) = h.log.since(0) else {
        panic!("no gap expected")
    };
    assert!(updates.iter().any(|u| {
        matches!(&u.kind, SessionUpdateKind::Notice { message, .. }
            if message.contains("linear") && message.contains("哪个团队？"))
    }));
    assert!(h.session.snapshot().pending.is_empty());
}

/// The same request as a tool approval waits for the user, and their answer
/// goes back in the shape Codex reads.
#[tokio::test]
async fn an_mcp_tool_waits_for_the_user_and_gets_their_answer() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    peer.request(
        13,
        "mcpServer/elicitation/request",
        json!({"threadId": "th1", "serverName": "linear", "mode": "form", "message": "Allow?",
            "requestedSchema": {"type": "object", "properties": {}},
            "_meta": {"codex_approval_kind": "mcp_tool_call", "tool_name": "create_issue"}}),
    );
    let session = Arc::clone(&h.session);
    until("asked", move || !session.snapshot().pending.is_empty()).await;
    let asked = h.session.snapshot().pending[0].clone();
    assert_eq!(asked.kind, "mcpTool");
    h.session.respond(&asked.id, Decision::AllowOnce).unwrap();
    let answered = peer.next().await;
    assert_eq!(
        (answered["id"].clone(), answered["result"].clone()),
        (json!(13), json!({"action": "accept", "content": {}}))
    );
}

#[tokio::test]
async fn a_launcher_refusal_fails_the_task_with_its_reason() {
    let sink = Arc::new(Sink::default());
    let launcher: super::super::server::Launcher =
        Arc::new(|| Err("Codex 0.100.0 太旧，请升级 Codex".to_string()));
    let session = CodexSession::start(
        spec(),
        CodexServer::new(launcher),
        Arc::clone(&sink) as Arc<dyn LiveStatusSink>,
        SharedLog::new("t1"),
        &tokio::runtime::Handle::current(),
    );
    session.prompt("hi".into()).unwrap();
    let waiting = Arc::clone(&sink);
    until("failed", move || {
        waiting.last_status() == Some(TaskStatus::Failed)
    })
    .await;
    assert!(sink.statuses.lock()[0]
        .1
        .as_deref()
        .unwrap()
        .contains("请升级"));
}

#[tokio::test]
async fn a_resumed_session_opens_its_thread_and_settles_done() {
    let mut h = start(CodexSessionSpec {
        extra_dirs: Vec::new(),
        thread_id: Some("th1".into()),
        ..spec()
    });
    h.session.attach().unwrap();
    let mut peer = launched(&mut h.peers).await;
    peer.handshake().await;
    let resume = peer.expect("thread/resume").await;
    peer.reply(
        &resume,
        json!({"thread": {"id": "th1", "path": "/s/th1.jsonl"}}),
    );
    let sink = Arc::clone(&h.sink);
    until("done", move || sink.last_status() == Some(TaskStatus::Done)).await;
    assert_eq!(h.sink.sessions.lock()[0].0, "th1");
    h.session.rebind(4);
    h.session.close().unwrap();
    peer.expect("thread/unsubscribe").await;
    assert!(h.session.prompt("x".into()).is_err(), "closed");
}

/// CU 2026-11-03: closing mid-turn (the toolbar's stop) ends the turn as
/// interrupted; unsubscribed, Codex's own end of it never arrives.
#[tokio::test]
async fn closing_mid_turn_ends_the_turn_as_interrupted() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    h.session.close().unwrap();
    let interrupt = peer.expect("turn/interrupt").await;
    peer.reply(&interrupt, json!({}));
    let unsubscribe = peer.expect("thread/unsubscribe").await;
    peer.reply(&unsubscribe, json!({}));
    let sink = Arc::clone(&h.sink);
    until("interrupted", move || {
        sink.updates.lock().iter().any(|u| {
            matches!(
                u.kind,
                SessionUpdateKind::TurnEnded {
                    reason: TurnEndReason::Interrupted,
                    ..
                }
            )
        })
    })
    .await;
    assert!(!h.session.snapshot().turn_active);
}

/// B4′: the handoff brief goes out as `developerInstructions` on thread/start.
#[tokio::test]
async fn the_brief_is_sent_as_developer_instructions() {
    let mut h = start(spec());
    assert!(h.session.set_instructions("# 交接清单".into()));
    h.session.prompt("hi".into()).unwrap();
    let mut peer = launched(&mut h.peers).await;
    peer.handshake().await;
    let start = peer.expect("thread/start").await;
    assert_eq!(start["params"]["developerInstructions"], "# 交接清单");
}

/// CU F1 (2026-10-31): the context server is required, so Codex waits for it
/// instead of leaving the Aeroric tools out of a new session's first turn.
#[tokio::test]
async fn the_context_server_is_required() {
    let mut h = start(spec());
    assert!(h
        .session
        .set_context_server(crate::sessions::live::context_server::ContextServer {
            command: "aeroric-cli".into(),
            args: vec!["mcp-context".into()],
            env: vec![("AERORIC_CONTEXT_TOKEN".into(), "t".into())],
        }));
    h.session.prompt("hi".into()).unwrap();
    let mut peer = launched(&mut h.peers).await;
    peer.handshake().await;
    let start = peer.expect("thread/start").await;
    let server = &start["params"]["config"]["mcp_servers"]["aeroric_context"];
    assert_eq!(server["required"], true, "{start}");
    assert_eq!(server["default_tools_approval_mode"], "approve");
    assert_eq!(server["command"], "aeroric-cli");
}

/// 1127e: a session moved to another source is forked; the fork carries
/// the opening and the context server, as a resume does. The peer checks
/// the request against every snapshot in `contracts/codex/`.
#[tokio::test]
async fn a_fork_carries_the_opening_and_the_context_server() {
    let mut h = start(CodexSessionSpec {
        thread_id: Some(format!("{}th0", crate::sessions::live::FORK_PREFIX)),
        ..spec()
    });
    assert!(h.session.set_instructions("# Aeroric 能做什么".into()));
    assert!(h
        .session
        .set_context_server(crate::sessions::live::context_server::ContextServer {
            command: "aeroric-cli".into(),
            args: vec!["mcp-context".into()],
            env: vec![("AERORIC_CONTEXT_TOKEN".into(), "t".into())],
        }));
    h.session.prompt("hi".into()).unwrap();
    let mut peer = launched(&mut h.peers).await;
    peer.handshake().await;
    let fork = peer.expect("thread/fork").await;
    assert_eq!(fork["params"]["threadId"], "th0");
    assert_eq!(
        fork["params"]["developerInstructions"],
        "# Aeroric 能做什么"
    );
    let server = &fork["params"]["config"]["mcp_servers"]["aeroric_context"];
    assert_eq!(server["command"], "aeroric-cli", "{fork}");
    peer.reply(&fork, json!({"thread": {"id": "th1"}}));
    peer.expect("turn/start").await;
}

/// E9: `/compact` and `/review` go out in Codex's terms. The peer checks
/// both requests against every snapshot in `contracts/codex/`.
#[tokio::test]
async fn slash_commands_reach_codex_in_every_snapshot_s_terms() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    complete(&peer, "completed");
    let sink = Arc::clone(&h.sink);
    until("done", move || sink.last_status() == Some(TaskStatus::Done)).await;

    h.session.command(SlashCommand::Compact).unwrap();
    let compact = peer.expect("thread/compact/start").await;
    assert_eq!(compact["params"], json!({"threadId": "th1"}));
    peer.reply(&compact, json!({}));

    h.session.command(SlashCommand::Review).unwrap();
    let review = peer.expect("review/start").await;
    assert_eq!(
        review["params"]["target"],
        json!({"type": "uncommittedChanges"})
    );
    peer.reply(&review, json!({}));
}

/// R1-2: the delivery receipts the driver pushed.
fn receipts(sink: &Sink) -> Vec<(String, ReceiptOutcome)> {
    sink.updates
        .lock()
        .iter()
        .filter_map(|u| match &u.kind {
            SessionUpdateKind::DeliveryReceipt { id, outcome, .. } => Some((id.clone(), *outcome)),
            _ => None,
        })
        .collect()
}

/// M3: the turn the driver said a delivered message went into.
fn landed(sink: &Sink, id: &str) -> Option<aeroric_protocol::delivery::DeliveredTurn> {
    sink.updates.lock().iter().find_map(|u| match &u.kind {
        SessionUpdateKind::DeliveryReceipt {
            id: got,
            outcome: ReceiptOutcome::Delivered,
            turn,
            ..
        } if got == id => turn.clone(),
        _ => None,
    })
}

async fn receipt(sink: &Arc<Sink>, outcome: ReceiptOutcome) {
    let sink = Arc::clone(sink);
    until("receipt", move || {
        receipts(&sink).contains(&("dv-1".to_string(), outcome))
    })
    .await;
}

/// Notes whether the session counted its turn as running when the receipt
/// arrived.
#[derive(Default)]
struct Probe {
    session: std::sync::OnceLock<std::sync::Weak<CodexSession>>,
    busy_at_receipt: parking_lot::Mutex<Option<bool>>,
}

impl LiveStatusSink for Probe {
    fn status(&self, _: &str, _: &str, _: u64, _: TaskStatus, _: Option<String>) {}

    fn session(&self, _: &str, _: &str, _: ProtocolFamily, _: &str, _: &str, _: Option<&str>) {}

    fn update(&self, update: &SessionUpdate) {
        if matches!(update.kind, SessionUpdateKind::DeliveryReceipt { .. }) {
            let busy = self
                .session
                .get()
                .and_then(std::sync::Weak::upgrade)
                .map(|s| s.snapshot().turn_active);
            *self.busy_at_receipt.lock() = busy;
        }
    }
}

/// CU 2026-11-03 (C13): a message that starts a turn is receipted only once
/// that turn counts as running, so the queue holds the next one back.
#[tokio::test]
async fn a_receipt_comes_after_the_turn_it_started() {
    let (launcher, mut peers) = launcher();
    let probe = Arc::new(Probe::default());
    let session = CodexSession::start(
        spec(),
        CodexServer::new(launcher),
        Arc::clone(&probe) as Arc<dyn LiveStatusSink>,
        SharedLog::new("t1"),
        &tokio::runtime::Handle::current(),
    );
    probe.session.set(Arc::downgrade(&session)).ok();
    session.deliver("dv-1".into(), "委派的结果".into()).unwrap();
    let mut peer = launched(&mut peers).await;
    peer.handshake().await;
    let start = peer.expect("thread/start").await;
    peer.reply(
        &start,
        json!({"thread": {"id": "th1", "path": "/s/th1.jsonl"}}),
    );
    let turn = peer.expect("turn/start").await;
    peer.reply(&turn, json!({"turn": {"id": "u1"}}));
    let seen = Arc::clone(&probe);
    until("receipt", move || seen.busy_at_receipt.lock().is_some()).await;
    assert_eq!(*probe.busy_at_receipt.lock(), Some(true));
}

/// R1-2: Codex's answer to the steer is the receipt.
#[tokio::test]
async fn a_delivered_message_is_receipted_by_codexs_answer() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    assert!(h.session.receipts());
    h.session
        .deliver("dv-1".into(), "委派的结果".into())
        .unwrap();
    let steer = peer.expect("turn/steer").await;
    assert_eq!(steer["params"]["input"][0]["text"], "委派的结果");
    peer.reply(&steer, json!({}));
    receipt(&h.sink, ReceiptOutcome::Delivered).await;
    // M3: it went into the running turn.
    let turn = landed(&h.sink, "dv-1").expect("a turn");
    assert_eq!((turn.turn_id.as_str(), turn.steered), ("u1", true));
    h.session.prompt("plain".into()).unwrap();
    let plain = peer.expect("turn/steer").await;
    peer.reply(&plain, json!({}));
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    assert_eq!(receipts(&h.sink).len(), 1, "a plain prompt has no receipt");
}

// 2026-11-07 (A14b): a command still running after its turn is a background
// terminal; the session stays up until it completes.

fn background_command(peer: &Peer) {
    peer.notify(
        "item/started",
        json!({"threadId": "th1", "turnId": "u1", "item": {"type": "commandExecution", "id": "c1",
            "command": "npm run dev", "cwd": "/w", "status": "inProgress", "processId": "p1",
            "commandActions": []}}),
    );
}

#[tokio::test]
async fn a_background_command_keeps_the_session_until_it_completes() {
    let mut h = start(spec());
    let peer = running(&mut h).await;
    background_command(&peer);
    complete(&peer, "completed");
    let sink = Arc::clone(&h.sink);
    until("done", move || sink.last_status() == Some(TaskStatus::Done)).await;
    assert_eq!(h.session.idle_since_ms(), None, "c1 still runs");
    assert_eq!(h.session.activity(), Activity::Working);
    peer.notify(
        "item/completed",
        json!({"threadId": "th1", "turnId": "u1", "item": {"type": "commandExecution", "id": "c1",
            "command": "npm run dev", "cwd": "/w", "status": "completed", "exitCode": 0,
            "commandActions": []}}),
    );
    let session = Arc::clone(&h.session);
    until("idle", move || session.idle_since_ms().is_some()).await;
}

#[tokio::test]
async fn a_server_exit_between_turns_says_its_background_commands_ended() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    background_command(&peer);
    complete(&peer, "completed");
    let sink = Arc::clone(&h.sink);
    until("done", move || sink.last_status() == Some(TaskStatus::Done)).await;
    peer.close();
    let sink = Arc::clone(&h.sink);
    until("notice", move || {
        sink.updates.lock().iter().any(|u| matches!(&u.kind,
            SessionUpdateKind::Error { message, .. } if message == "Codex 进程已退出，1 个后台命令随之结束"))
    })
    .await;
    assert_eq!(h.sink.last_status(), Some(TaskStatus::Done));
    assert_eq!(h.session.activity(), Activity::NotOpen);
}

/// The command that asks is an item already; another one, or a subagent at
/// work, means the session still does something.
#[tokio::test]
async fn a_session_that_asks_is_told_apart_from_one_at_work() {
    let mut h = start(spec());
    assert_eq!(h.session.activity(), Activity::NotOpen, "not started");
    let peer = running(&mut h).await;
    assert_eq!(h.session.activity(), Activity::Working);
    background_command(&peer);
    peer.request(
        7,
        "item/commandExecution/requestApproval",
        json!({"threadId": "th1", "itemId": "c1", "command": "npm run dev"}),
    );
    let session = Arc::clone(&h.session);
    until("asks", move || asking(session.activity())).await;
    spawn_worker(&peer);
    let session = Arc::clone(&h.session);
    until("the subagent runs", move || {
        session.activity() == Activity::Working
    })
    .await;
    peer.request(
        8,
        "item/fileChange/requestApproval",
        json!({"threadId": "th-kid", "turnId": "ku1", "itemId": "kf1"}),
    );
    let session = Arc::clone(&h.session);
    until("both ask", move || asking(session.activity())).await;
}

// 2026-11-07: Codex's own subagents. Their threads are routed here; their
// approvals are asked here and answered to them; their progress is a line on
// the collab card that spawned them.

fn spawn_worker(peer: &Peer) {
    peer.notify(
        "item/started",
        json!({"threadId": "th1", "turnId": "u1", "item": {"type": "collabAgentToolCall", "id": "col1",
            "tool": "spawnAgent", "status": "inProgress", "senderThreadId": "th1",
            "receiverThreadIds": ["th-kid"], "prompt": "跑测试", "agentsStates": {}}}),
    );
    peer.notify(
        "thread/started",
        json!({"thread": {"id": "th-kid", "parentThreadId": "th1", "agentNickname": "worker"}}),
    );
    peer.notify(
        "turn/started",
        json!({"threadId": "th-kid", "turn": {"id": "ku1"}}),
    );
}

/// H5: the `Subagent` updates, as `(id, title, status)`.
fn subagents(sink: &Sink) -> Vec<(String, String, String)> {
    sink.updates
        .lock()
        .iter()
        .filter_map(|u| match &u.kind {
            SessionUpdateKind::Subagent {
                id, title, status, ..
            } => Some((id.clone(), title.clone(), status.clone())),
            _ => None,
        })
        .collect()
}

fn card_lines(sink: &Sink) -> Vec<(ToolStatus, String)> {
    lines_on(sink, "col1")
}

fn lines_on(sink: &Sink, card: &str) -> Vec<(ToolStatus, String)> {
    sink.updates
        .lock()
        .iter()
        .filter_map(|u| match &u.kind {
            SessionUpdateKind::ToolCallUpdate {
                id,
                status,
                output_delta: Some(line),
                ..
            } if id == card => Some((*status, line.clone())),
            _ => None,
        })
        .collect()
}

/// Multi-agent v2 as Codex 0.163 / 0.166 send it (2026-11-08 wire capture):
/// the spawn is a `subAgentActivity`, the child gets no `thread/started`.
fn spawn_v2_probe(peer: &Peer) {
    let activity = json!({"type": "subAgentActivity", "id": "call1", "kind": "started",
        "agentPath": "/root/probe", "agentThreadId": "th-v2"});
    for method in ["item/started", "item/completed"] {
        peer.notify(
            method,
            json!({"threadId": "th1", "turnId": "u1", "item": activity}),
        );
    }
    peer.notify(
        "turn/started",
        json!({"threadId": "th-v2", "turn": {"id": "ku2"}}),
    );
}

#[tokio::test]
async fn a_v2_subagent_is_named_by_its_activity_and_a_refused_reason_goes_to_the_session() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    spawn_v2_probe(&peer);
    let sink = Arc::clone(&h.sink);
    until("started line", move || !lines_on(&sink, "call1").is_empty()).await;
    assert_eq!(
        lines_on(&h.sink, "call1")[0],
        (ToolStatus::Running, "子代理 probe 开始\n".to_string())
    );
    assert!(h.sink.updates.lock().iter().any(|u| matches!(&u.kind,
        SessionUpdateKind::ToolCall { id, kind: ToolKind::Subagent, title, .. }
            if id == "call1" && title == "子代理 probe")));

    peer.request(
        9,
        "item/commandExecution/requestApproval",
        json!({"threadId": "th-v2", "turnId": "ku2", "itemId": "kc1", "command": "touch probe.txt"}),
    );
    let sink = Arc::clone(&h.sink);
    until("input required", move || {
        sink.last_status() == Some(TaskStatus::InputRequired)
    })
    .await;
    assert_eq!(
        h.session.snapshot().pending[0].subagent.as_deref(),
        Some("probe")
    );
    h.session
        .respond(
            "9",
            Decision::Deny {
                reason: Some("别建文件".into()),
            },
        )
        .unwrap();
    assert_eq!(
        peer.next().await,
        json!({"jsonrpc": "2.0", "id": 9, "result": {"decision": "decline"}})
    );
    let to_child = peer.expect("turn/steer").await;
    assert_eq!(to_child["params"]["threadId"], "th-v2");
    peer.reply_error(
        &to_child,
        -32600,
        "direct app-server input is not allowed for multi-agent v2 sub-agents",
    );
    let to_session = peer.expect("turn/steer").await;
    assert_eq!(
        (
            to_session["params"]["threadId"].clone(),
            to_session["params"]["expectedTurnId"].clone(),
            to_session["params"]["input"][0]["text"].clone()
        ),
        (
            json!("th1"),
            json!("u1"),
            json!("用户拒绝了子代理 probe 的这一步：别建文件")
        )
    );
    peer.reply(&to_session, json!({"turnId": "u1"}));

    let finished = json!({"type": "subAgentActivity", "id": "subagent-completed-ku2",
        "kind": "completed", "agentPath": "/root/probe", "agentThreadId": "th-v2"});
    for method in ["item/started", "item/completed"] {
        peer.notify(
            method,
            json!({"threadId": "th1", "turnId": "u1", "item": finished}),
        );
    }
    peer.notify(
        "turn/completed",
        json!({"threadId": "th-v2", "turn": {"id": "ku2", "status": "completed"}}),
    );
    let sink = Arc::clone(&h.sink);
    until("finished line", move || lines_on(&sink, "call1").len() == 2).await;
    assert_eq!(
        lines_on(&h.sink, "call1")[1],
        (ToolStatus::Completed, "子代理 probe 完成\n".to_string())
    );
    assert!(
        !h.sink.updates.lock().iter().any(|u| matches!(&u.kind,
            SessionUpdateKind::ToolCall { id, .. } | SessionUpdateKind::ToolCallUpdate { id, .. }
                if id == "subagent-completed-ku2")),
        "the child's end is a line on its card, not a card of its own"
    );
}

#[tokio::test]
async fn a_subagent_s_approval_is_asked_here_and_its_denial_reason_goes_to_it() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    spawn_worker(&peer);
    peer.request(
        9,
        "item/commandExecution/requestApproval",
        json!({"threadId": "th-kid", "turnId": "ku1", "itemId": "kc1", "command": "npm test"}),
    );
    let sink = Arc::clone(&h.sink);
    until("input required", move || {
        sink.last_status() == Some(TaskStatus::InputRequired)
    })
    .await;
    let pending = h.session.snapshot().pending;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].subagent.as_deref(), Some("worker"));
    assert!(h.sink.updates.lock().iter().any(|u| matches!(&u.kind,
        SessionUpdateKind::PermissionRequest { subagent: Some(label), .. } if label == "worker")));

    h.session
        .respond(
            "9",
            Decision::Deny {
                reason: Some("先别跑全量".into()),
            },
        )
        .unwrap();
    assert_eq!(
        peer.next().await,
        json!({"jsonrpc": "2.0", "id": 9, "result": {"decision": "decline"}})
    );
    let steer = peer.expect("turn/steer").await;
    assert_eq!(
        (
            steer["params"]["threadId"].clone(),
            steer["params"]["expectedTurnId"].clone()
        ),
        (json!("th-kid"), json!("ku1")),
        "the reason goes to the subagent's turn"
    );
    peer.reply(&steer, json!({"turnId": "ku1"}));
    let sink = Arc::clone(&h.sink);
    until("running again", move || {
        sink.last_status() == Some(TaskStatus::Running)
    })
    .await;
}

#[tokio::test]
async fn a_subagent_s_turn_is_a_line_on_its_card_and_leaves_the_session_s_status() {
    let mut h = start(spec());
    let peer = running(&mut h).await;
    spawn_worker(&peer);
    let sink = Arc::clone(&h.sink);
    until("started line", move || !card_lines(&sink).is_empty()).await;
    assert_eq!(
        card_lines(&h.sink)[0],
        (ToolStatus::Running, "子代理 worker 开始\n".to_string())
    );
    peer.notify(
        "item/completed",
        json!({"threadId": "th-kid", "turnId": "ku1", "item": {"type": "fileChange", "id": "kf1",
            "status": "completed", "changes": [{"path": "src/a.rs", "kind": {"type": "update"}}]}}),
    );
    // v1's wait names the same child; its lines stay on the spawn's card.
    peer.notify(
        "item/started",
        json!({"threadId": "th1", "turnId": "u1", "item": {"type": "collabAgentToolCall", "id": "col2",
            "tool": "wait", "status": "inProgress", "senderThreadId": "th1",
            "receiverThreadIds": ["th-kid"], "agentsStates": {}}}),
    );
    peer.notify(
        "turn/completed",
        json!({"threadId": "th-kid", "turn": {"id": "ku1", "status": "completed"}}),
    );
    let sink = Arc::clone(&h.sink);
    until("finished line", move || card_lines(&sink).len() == 2).await;
    assert_eq!(
        card_lines(&h.sink)[1],
        (
            ToolStatus::Completed,
            "子代理 worker 完成 · 改了 src/a.rs\n".to_string()
        )
    );
    // H5: the same child, listed with the delegations.
    let worker = |status: &str| {
        (
            "th-kid".to_string(),
            "子代理 worker".to_string(),
            status.to_string(),
        )
    };
    assert_eq!(subagents(&h.sink), [worker("running"), worker("completed")]);
    assert_eq!(
        h.sink.last_status(),
        Some(TaskStatus::Running),
        "the session's own turn still runs"
    );
    assert!(!h.sink.update_types().contains(&"turnEnded".to_string()));
}

/// A3: a subagent's turn that ended on a state the schema does not list, or
/// on none, is not "完成" on its card.
#[tokio::test]
async fn a_subagent_s_unknown_end_state_is_not_done_on_its_card() {
    let mut h = start(spec());
    let peer = running(&mut h).await;
    spawn_worker(&peer);
    let sink = Arc::clone(&h.sink);
    until("started line", move || !card_lines(&sink).is_empty()).await;
    // No Codex sends "paused" yet; the case is about one that might.
    peer.notify_unlike_any_snapshot(
        "turn/completed",
        json!({"threadId": "th-kid", "turn": {"id": "ku1", "status": "paused"}}),
    );
    let sink = Arc::clone(&h.sink);
    until("finished line", move || card_lines(&sink).len() == 2).await;
    assert_eq!(
        card_lines(&h.sink)[1],
        (
            ToolStatus::Failed,
            "子代理 worker 结束状态不明（paused）\n".to_string()
        )
    );
    peer.notify(
        "turn/started",
        json!({"threadId": "th-kid", "turn": {"id": "ku2"}}),
    );
    peer.notify(
        "turn/completed",
        json!({"threadId": "th-kid", "turn": {"id": "ku2"}}),
    );
    let sink = Arc::clone(&h.sink);
    until("missing state line", move || card_lines(&sink).len() == 4).await;
    assert_eq!(
        card_lines(&h.sink)[3],
        (
            ToolStatus::Failed,
            "子代理 worker 结束状态不明\n".to_string()
        )
    );
    let statuses: Vec<String> = subagents(&h.sink).into_iter().map(|(_, _, s)| s).collect();
    assert_eq!(
        statuses,
        ["running", "failed", "running", "failed"],
        "not done"
    );
}

/// H5: a subagent still working when Codex exits does not stay "running".
#[tokio::test]
async fn a_working_subagent_ends_with_the_codex_process() {
    let mut h = start(spec());
    let peer = running(&mut h).await;
    spawn_worker(&peer);
    let sink = Arc::clone(&h.sink);
    until("started", move || !subagents(&sink).is_empty()).await;
    drop(peer);
    let sink = Arc::clone(&h.sink);
    until("ended", move || subagents(&sink).len() == 2).await;
    assert_eq!(
        subagents(&h.sink)[1],
        (
            "th-kid".to_string(),
            "子代理 worker".to_string(),
            "cancelled".to_string()
        )
    );
}

#[tokio::test]
async fn a_running_subagent_keeps_the_session_up_and_its_late_approval_returns_to_done() {
    let mut h = start(spec());
    let peer = running(&mut h).await;
    spawn_worker(&peer);
    complete(&peer, "completed");
    let sink = Arc::clone(&h.sink);
    until("done", move || sink.last_status() == Some(TaskStatus::Done)).await;
    assert_eq!(h.session.idle_since_ms(), None, "the subagent still runs");

    peer.request(
        10,
        "item/fileChange/requestApproval",
        json!({"threadId": "th-kid", "turnId": "ku1", "itemId": "kf2"}),
    );
    let sink = Arc::clone(&h.sink);
    until("input required", move || {
        sink.last_status() == Some(TaskStatus::InputRequired)
    })
    .await;
    h.session.respond("10", Decision::AllowOnce).unwrap();
    let sink = Arc::clone(&h.sink);
    until("done again", move || {
        sink.last_status() == Some(TaskStatus::Done)
    })
    .await;

    peer.notify(
        "turn/completed",
        json!({"threadId": "th-kid", "turn": {"id": "ku1", "status": "completed"}}),
    );
    let session = Arc::clone(&h.session);
    until("idle", move || session.idle_since_ms().is_some()).await;
}

#[tokio::test]
async fn a_thread_nobody_spawned_is_still_refused() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    peer.request(
        11,
        "item/commandExecution/requestApproval",
        json!({"threadId": "th-stranger", "turnId": "x", "itemId": "c", "command": "rm -rf /"}),
    );
    let answer = peer.next().await;
    assert_eq!(answer["error"]["code"], -32601);
    assert!(h.session.snapshot().pending.is_empty());
}

/// A2: the permission updates the driver pushed, in order.
fn answers(sink: &Sink) -> Vec<SessionUpdateKind> {
    sink.updates
        .lock()
        .iter()
        .filter(|u| {
            matches!(
                u.kind,
                SessionUpdateKind::PermissionResolved { .. }
                    | SessionUpdateKind::PermissionSendFailed { .. }
            )
        })
        .map(|u| u.kind.clone())
        .collect()
}

async fn approval_asked(h: &Harness, peer: &Peer, id: i64) {
    peer.request(
        id,
        "item/commandExecution/requestApproval",
        json!({"threadId": "th1", "itemId": "c1", "command": "rm -rf x"}),
    );
    let sink = Arc::clone(&h.sink);
    until("input required", move || {
        sink.last_status() == Some(TaskStatus::InputRequired)
    })
    .await;
}

/// A2 选了没发出 (返回错误): Codex stops reading; the denial is not written,
/// the request stays open and its reason is not steered.
#[tokio::test]
async fn an_answer_codex_cannot_take_keeps_the_request_open() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    approval_asked(&h, &peer, 7).await;
    peer.deafen();
    h.session
        .respond(
            "7",
            Decision::Deny {
                reason: Some("别删".into()),
            },
        )
        .unwrap();
    let sink = Arc::clone(&h.sink);
    until("send failed", move || !answers(&sink).is_empty()).await;
    let [SessionUpdateKind::PermissionSendFailed { id, state, reason }] = &answers(&h.sink)[..]
    else {
        panic!("{:?}", answers(&h.sink))
    };
    assert_eq!((id.as_str(), *state), ("7", PermissionSendState::Failed));
    assert!(
        reason.starts_with("审批没送出去：写不进 Codex 的输入"),
        "{reason}"
    );
    assert_eq!(h.session.snapshot().pending[0].id, "7");
    assert_eq!(h.sink.last_status(), Some(TaskStatus::InputRequired));
}

/// A2 选了没发出 (连接关闭) and Mac 与手机同时回答: the answer waits behind an
/// interrupt Codex never answers; a second answer is refused; Codex exits
/// before the answer is written, so the request ends unsent.
#[tokio::test]
async fn a_held_answer_wins_once_and_ends_unsent_when_codex_exits() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    approval_asked(&h, &peer, 7).await;
    h.session.interrupt().unwrap();
    let _ = peer.expect("turn/interrupt").await;
    h.session.respond("7", Decision::AllowOnce).unwrap();
    assert_eq!(
        h.session.respond("7", Decision::AllowForSession),
        Err(DriverError::AlreadyAnswered("7".into()))
    );
    peer.silent().await;
    assert!(answers(&h.sink).is_empty(), "nothing is written yet");
    drop(peer);
    let sink = Arc::clone(&h.sink);
    until("failed", move || {
        sink.last_status() == Some(TaskStatus::Failed)
    })
    .await;
    let answers = answers(&h.sink);
    assert_eq!(
        answers.last(),
        Some(&SessionUpdateKind::PermissionSendFailed {
            id: "7".into(),
            state: PermissionSendState::Ended,
            reason: crate::sessions::live::ANSWER_ENDED_WITH_CONNECTION.into(),
        }),
        "{answers:?}"
    );
    assert!(!answers
        .iter()
        .any(|a| matches!(a, SessionUpdateKind::PermissionResolved { .. })));
}

/// H6: the packs' servers go beside the context server in the session config.
#[test]
fn pack_servers_go_beside_the_context_server() {
    let mut config = Some(json!({"mcp_servers": {"aeroric_context": {"required": true}}}));
    super::add_mcp_server(&mut config, "github", json!({"command": "gh"}));
    let config = config.unwrap();
    assert_eq!(config["mcp_servers"]["aeroric_context"]["required"], true);
    assert_eq!(config["mcp_servers"]["github"]["command"], "gh");
}

/// 2026-12-23: the exact entry for a command and for a URL. An `args`, `env` or
/// `type` beside a `url`, even an empty one, would refuse the whole session.
#[test]
fn a_pack_server_is_given_in_the_shape_codex_takes() {
    let web = |headers: &[(&str, &str)]| aeroric_protocol::packs::PackServer {
        name: "web".into(),
        url: Some("https://mcp.example.com/mcp".into()),
        headers: headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
        secret_ref: Some("ref".into()),
        enabled: true,
        ..Default::default()
    };
    let command = aeroric_protocol::packs::PackServer {
        name: "github".into(),
        command: "gh-mcp".into(),
        args: vec!["--stdio".into()],
        env: [("GH_TOKEN".to_string(), "t".to_string())].into(),
        enabled: true,
        ..Default::default()
    };
    assert_eq!(
        super::pack_entry(&command),
        json!({"command": "gh-mcp", "args": ["--stdio"], "env": {"GH_TOKEN": "t"}})
    );
    assert_eq!(
        super::pack_entry(&web(&[("X-Key", "h-secret")])),
        json!({"url": "https://mcp.example.com/mcp",
            "http_headers": {"X-Key": "h-secret"}, "enabled": true})
    );
    assert_eq!(
        super::pack_entry(&web(&[])),
        json!({"url": "https://mcp.example.com/mcp", "http_headers": {}, "enabled": true})
    );
}

/// The user can add a server to their own Codex while a session is released:
/// opened again, it is asked with ours of that name left out, or Codex would
/// refuse it, or send the user's key to our URL. It is said once.
#[tokio::test]
async fn a_name_codex_got_since_the_launch_is_left_out_when_it_resumes() {
    let mut h = start(spec());
    let server = |name: &str| PackServer {
        name: name.into(),
        command: "x-mcp".into(),
        enabled: true,
        ..Default::default()
    };
    h.session
        .set_pack_servers(vec![server("linear"), server("github")]);
    let own: Arc<Mutex<BTreeSet<String>>> = Arc::default();
    let asked = Arc::clone(&own);
    h.session
        .compare_with(Arc::new(move || asked.lock().clone()));
    let given = |request: &Value| -> Vec<String> {
        let servers = request["params"]["config"]["mcp_servers"].as_object();
        let names: BTreeSet<String> = servers
            .into_iter()
            .flat_map(|s| s.keys().cloned())
            .collect();
        names.into_iter().collect()
    };
    let said = |h: &Harness| -> Vec<String> {
        let notices = h.log.recent_notices(9).into_iter();
        let text = notices.filter_map(|update| match update.kind {
            SessionUpdateKind::Notice { message, .. } => Some(message),
            _ => None,
        });
        text.collect()
    };

    h.session.attach().unwrap();
    let mut peer = launched(&mut h.peers).await;
    peer.handshake().await;
    let start = peer.expect("thread/start").await;
    assert_eq!(given(&start), ["github", "linear"]);
    peer.reply(&start, json!({"thread": {"id": "th1"}}));
    let sink = Arc::clone(&h.sink);
    until("open", move || sink.last_status() == Some(TaskStatus::Done)).await;
    assert!(said(&h).is_empty());

    own.lock().insert("linear".into());
    for _ in 0..2 {
        h.session.suspend();
        let released = peer.expect("thread/unsubscribe").await;
        peer.reply(&released, json!({"status": "unsubscribed"}));
        h.session.attach().unwrap();
        let resume = peer.expect("thread/resume").await;
        assert_eq!(given(&resume), ["github"]);
        peer.reply(&resume, json!({"thread": {"id": "th1"}}));
        let notices = said(&h);
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].contains("linear") && notices[0].contains("用你自己的"));
    }
}

fn a_hook(event: &str) -> GivenHook {
    GivenHook {
        pack: "检查".into(),
        hook: aeroric_protocol::packs::PackHook {
            event: event.into(),
            command: "sh check.sh".into(),
            timeout_secs: Some(60),
            ..Default::default()
        },
    }
}

/// What `hooks/list` answers when Codex takes our two as `trust` says.
fn listed(trust: [&str; 2]) -> Value {
    let hook = |at: &str, trust: &str| {
        json!({"key": format!("/<session-flags>/config.toml:{at}:0:0"),
            "eventName": "stop", "source": "sessionFlags", "enabled": true, "trustStatus": trust})
    };
    json!({"data": [{"cwd": "/w", "errors": [], "warnings": [],
        "hooks": [hook("post_tool_use", trust[0]), hook("stop", trust[1])]}]})
}

fn notices(h: &Harness) -> Vec<String> {
    let updates = h.log.recent_notices(99).into_iter();
    let text = updates.filter_map(|update| match update.kind {
        SessionUpdateKind::Notice { message, .. } => Some(message),
        _ => None,
    });
    text.collect()
}

/// 2026-12-23: started, resumed and forked, a thread is given our hooks with
/// the record that has Codex run them, and is asked whether it will. One it
/// does not agree to is said once; the session goes on whatever it answers.
#[tokio::test]
async fn a_thread_is_opened_with_our_hooks_and_asked_about_them() {
    let config = json!({
        "PostToolUse": [{"matcher": "*",
            "hooks": [{"type": "command", "command": "sh check.sh", "timeout": 60}]}],
        "Stop": [{"hooks": [{"type": "command", "command": "sh check.sh", "timeout": 60}]}],
    });
    let given = |request: &Value| {
        let mut hooks = request["params"]["config"]["hooks"].clone();
        let state = hooks.as_object_mut().unwrap().remove("state").unwrap();
        assert_eq!(hooks, config, "{request}");
        assert_eq!(
            state["/<session-flags>/config.toml:post_tool_use:0:0"]["trusted_hash"],
            "sha256:1427766342ad1da1552bddb48c55846b83b964c3fea0af0c599679b10c5cd5f1"
        );
        assert_eq!(state.as_object().unwrap().len(), 2);
        assert!(!request.to_string().contains("bypass"));
    };
    for from in [
        None,
        Some("th0".to_string()),
        Some(format!("{}th0", crate::sessions::live::FORK_PREFIX)),
    ] {
        let method = match from.as_deref() {
            None => "thread/start",
            Some("th0") => "thread/resume",
            Some(_) => "thread/fork",
        };
        let mut h = start(CodexSessionSpec {
            thread_id: from,
            ..spec()
        });
        h.session
            .set_pack_hooks(vec![a_hook("postToolUse"), a_hook("stop")]);
        h.session.prompt("hi".into()).unwrap();
        let mut peer = launched(&mut h.peers).await;
        peer.handshake().await;
        let open = peer.expect(method).await;
        given(&open);
        peer.reply(&open, json!({"thread": {"id": "th1"}}));
        let ask = peer.expect("hooks/list").await;
        assert_eq!(ask["params"], json!({"threadId": "th1"}));
        peer.reply(&ask, listed(["trusted", "modified"]));
        let turn = peer.expect("turn/start").await;
        let said = notices(&h);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("“检查”（回合结束）") && !said[0].contains("工具运行后"));
        peer.reply(&turn, json!({"turn": {"id": "u1"}}));
        complete(&peer, "completed");
        let sink = Arc::clone(&h.sink);
        until("done", move || sink.last_status() == Some(TaskStatus::Done)).await;

        // Released and opened again: given and asked again, not said again.
        for answer in [Some(listed(["trusted", "modified"])), None] {
            h.session.suspend();
            let released = peer.expect("thread/unsubscribe").await;
            peer.reply(&released, json!({"status": "unsubscribed"}));
            h.session.attach().unwrap();
            let resume = peer.expect("thread/resume").await;
            given(&resume);
            peer.reply(&resume, json!({"thread": {"id": "th1"}}));
            let ask = peer.expect("hooks/list").await;
            match answer {
                Some(answer) => peer.reply(&ask, answer),
                None => peer.reply_error(&ask, -32600, "no such thread"),
            }
        }
        let count = h.sink.statuses().len();
        let sink = Arc::clone(&h.sink);
        h.session.attach().unwrap();
        until("open", move || sink.statuses().len() > count).await;
        assert_eq!(notices(&h).len(), 1);
        assert_eq!(h.sink.last_status(), Some(TaskStatus::Done));
    }
}

/// A Codex that cannot list one thread's hooks would list others: not asked. No
/// hook of ours, nothing to ask either.
#[tokio::test]
async fn an_older_codex_is_not_asked_about_the_hooks() {
    for (agent, hooks) in [
        ("aeroric/0.166.9 (Mac OS 26.1; arm64)", 1),
        ("aeroric/0.179.0", 0),
    ] {
        let mut h = start(spec());
        h.session.set_pack_hooks(vec![a_hook("stop"); hooks]);
        h.session.prompt("hi".into()).unwrap();
        let mut peer = launched(&mut h.peers).await;
        let initialize = peer.expect("initialize").await;
        peer.reply(&initialize, json!({ "userAgent": agent }));
        peer.expect("initialized").await;
        let open = peer.expect("thread/start").await;
        assert_eq!(open["params"]["config"]["hooks"].is_object(), hooks > 0);
        peer.reply(&open, json!({"thread": {"id": "th1"}}));
        peer.expect("turn/start").await;
    }
}

/// A hook that failed or refused is said once, a subagent's run of it included;
/// the turn ends as it would.
#[tokio::test]
async fn a_failed_hook_is_said_once_and_the_turn_goes_on() {
    let mut h = start(spec());
    let peer = running(&mut h).await;
    let run = |thread: &str, id: &str, event: &str, status: &str, text: &str| {
        let kind = if status == "blocked" {
            "feedback"
        } else {
            "error"
        };
        let entries = if text.is_empty() {
            json!([])
        } else {
            json!([{"kind": kind, "text": text}])
        };
        let order = id.split(':').nth(1).map(|n| n.parse::<u64>().unwrap());
        let run = json!({"id": id, "eventName": event, "status": status, "entries": entries,
            "displayOrder": order, "sourcePath": "/f"});
        peer.notify("hook/completed", json!({"threadId": thread, "run": run}));
    };
    spawn_worker(&peer);
    run("th1", "stop:9:/f", "stop", "completed", "");
    let failed = "hook exited with code 1";
    for id in ["post-tool-use:0:/f:call_1", "post-tool-use:0:/f:call_2"] {
        run("th1", id, "postToolUse", "failed", failed);
    }
    run(
        "th-kid",
        "post-tool-use:0:/f:call_3",
        "postToolUse",
        "failed",
        failed,
    );
    run(
        "th-kid",
        "pre-tool-use:1:/f:call_4",
        "preToolUse",
        "blocked",
        "不许删",
    );
    complete(&peer, "completed");
    let sink = Arc::clone(&h.sink);
    until("done", move || sink.last_status() == Some(TaskStatus::Done)).await;
    assert_eq!(
        notices(&h),
        [
            "“工具运行后”的 Hook 没跑成（退出码 1）",
            "“工具运行前”的 Hook 拦下了这一步：不许删"
        ]
    );
}
