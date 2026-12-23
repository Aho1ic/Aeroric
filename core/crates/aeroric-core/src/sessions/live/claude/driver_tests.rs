use super::*;
use crate::sessions::live::codex::fake::{asking, until, Sink};
use crate::sessions::live::update::Replay;
use std::time::Duration;

/// Claude's end of one launched process.
struct Peer {
    start: ClaudeStart,
    from_client: mpsc::UnboundedReceiver<String>,
    to_client: Option<mpsc::UnboundedSender<String>>,
}

impl Peer {
    async fn next(&mut self) -> Value {
        let line = tokio::time::timeout(Duration::from_secs(5), self.from_client.recv())
            .await
            .expect("the driver sent nothing")
            .expect("closed");
        serde_json::from_str(&line).unwrap()
    }
    /// The next control_request of `subtype`; returns its request_id.
    async fn expect_control(&mut self, subtype: &str) -> (String, Value) {
        let message = self.next().await;
        assert_eq!(message["type"], "control_request", "{message}");
        assert_eq!(message["request"]["subtype"], subtype, "{message}");
        (
            message["request_id"].as_str().unwrap().to_string(),
            message["request"].clone(),
        )
    }
    async fn expect_user(&mut self) -> String {
        let message = self.next().await;
        assert_eq!(message["type"], "user", "{message}");
        message["message"]["content"].as_str().unwrap().to_string()
    }
    fn send(&self, message: Value) {
        self.to_client
            .as_ref()
            .expect("closed")
            .send(message.to_string())
            .unwrap();
    }
    fn ok(&self, request_id: &str, response: Value) {
        self.send(json!({"type": "control_response", "response": {"subtype": "success", "request_id": request_id, "response": response}}));
    }
    async fn handshake(&mut self) {
        let (id, _) = self.expect_control("initialize").await;
        self.ok(&id, json!({"commands": []}));
    }
    fn result(&self, subtype: &str) {
        self.send(json!({"type": "result", "subtype": subtype, "is_error": subtype != "success", "session_id": "cs1",
            "duration_ms": 1, "duration_api_ms": 1, "num_turns": 1, "usage": {"input_tokens": 100, "output_tokens": 20}}));
    }
    /// Answers the get_context_usage that follows every result.
    async fn context_usage(&mut self) {
        let (id, _) = self.expect_control("get_context_usage").await;
        self.ok(
            &id,
            json!({"totalTokens": 5000, "maxTokens": 200000, "categories": []}),
        );
    }
}

struct Harness {
    session: Arc<ClaudeSession>,
    sink: Arc<Sink>,
    log: SharedLog,
    peers: mpsc::UnboundedReceiver<Peer>,
}

fn spec() -> ClaudeSessionSpec {
    ClaudeSessionSpec {
        extra_dirs: Vec::new(),
        task_id: "t1".into(),
        project_id: "p".into(),
        generation: 1,
        agent: "claude".into(),
        cwd: "/w".into(),
        permission: "ask".into(),
        model: Some("sonnet".into()),
        effort: None,
        session_id: None,
        config_dir: None,
    }
}

fn start(spec: ClaudeSessionSpec) -> Harness {
    let (peers_tx, peers) = mpsc::unbounded_channel();
    let launcher: ClaudeLauncher = Arc::new(move |start: &ClaudeStart| {
        let (transport, from_client, to_client) = Transport::pair();
        let _ = peers_tx.send(Peer {
            start: start.clone(),
            from_client,
            to_client: Some(to_client),
        });
        Ok((transport, None))
    });
    let sink = Arc::new(Sink::default());
    let log = SharedLog::new(&spec.task_id);
    let session = ClaudeSession::start(
        spec,
        launcher,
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

async fn launched(h: &mut Harness) -> Peer {
    tokio::time::timeout(Duration::from_secs(5), h.peers.recv())
        .await
        .unwrap()
        .unwrap()
}

async fn wait_status(sink: &Arc<Sink>, status: TaskStatus) {
    let sink = Arc::clone(sink);
    until("status", move || sink.last_status() == Some(status)).await;
}

/// First prompt: the process starts, handshakes, gets the message, says init.
async fn running(h: &mut Harness) -> Peer {
    h.session.prompt("hi".into()).unwrap();
    let mut peer = launched(h).await;
    assert_eq!(peer.start.resume, None);
    assert_eq!(peer.start.model.as_deref(), Some("sonnet"));
    peer.handshake().await;
    assert_eq!(peer.expect_user().await, "hi");
    peer.send(
        json!({"type": "system", "subtype": "init", "session_id": "cs1", "model": "claude-sonnet"}),
    );
    wait_status(&h.sink, TaskStatus::Running).await;
    peer
}

#[tokio::test]
async fn a_prompt_streams_a_turn_and_settles_done_with_context_usage() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    peer.send(json!({"type": "stream_event", "event": {"type": "message_start", "message": {"id": "m1"}}}));
    peer.send(json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "你好"}}}));
    peer.send(json!({"type": "assistant", "message": {"id": "m1", "content": [{"type": "text", "text": "你好"},
        {"type": "tool_use", "id": "tu1", "name": "Bash", "input": {"command": "ls"}}]}}));
    peer.send(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "tu1", "content": "a.txt"}]}}));
    peer.result("success");
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Done).await;
    let sink = Arc::clone(&h.sink);
    until("context usage", move || {
        sink.update_types().last().map(String::as_str) == Some("usage")
    })
    .await;
    assert_eq!(h.sink.statuses(), [TaskStatus::Running, TaskStatus::Done]);
    assert_eq!(*h.sink.sessions.lock(), [("cs1".to_string(), None)]);
    assert_eq!(
        h.sink.update_types(),
        [
            "turnStarted",
            "messageChunk",
            "messageCompleted",
            "toolCall",
            "toolCallUpdate",
            "usage",
            "turnEnded",
            "usage"
        ]
    );
    let snapshot = h.session.snapshot();
    assert_eq!(
        (
            snapshot.session_id.as_deref(),
            snapshot.context_used,
            snapshot.context_limit
        ),
        (Some("cs1"), Some(5000), Some(200000))
    );
    assert_eq!(snapshot.family, Some(ProtocolFamily::Claude));
    let Replay::Updates(updates) = h.log.since(0) else {
        panic!()
    };
    assert_eq!(updates.len(), 8);
}

#[tokio::test]
async fn approvals_wait_for_the_user_and_deny_carries_the_reason() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    peer.send(json!({"type": "control_request", "request_id": "perm1", "request": {"subtype": "can_use_tool", "tool_name": "Bash",
        "input": {"command": "rm -rf build"}, "tool_use_id": "tu9",
        "permission_suggestions": [{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "rm:*"}], "behavior": "allow", "destination": "localSettings"}]}}));
    wait_status(&h.sink, TaskStatus::InputRequired).await;
    let pending = h.session.snapshot().pending;
    assert_eq!(pending[0].summary, "rm -rf build");
    assert_eq!(pending[0].options, ["allowOnce", "allowForSession", "deny"]);
    h.session
        .respond(
            "perm1",
            Decision::Deny {
                reason: Some("别删".into()),
            },
        )
        .unwrap();
    let answer = peer.next().await;
    assert_eq!(
        answer["response"],
        json!({"subtype": "success", "request_id": "perm1", "response": {"behavior": "deny", "message": "别删"}})
    );
    wait_status(&h.sink, TaskStatus::Running).await;

    peer.send(json!({"type": "control_request", "request_id": "perm2", "request": {"subtype": "can_use_tool", "tool_name": "Bash",
        "input": {"command": "ls"}, "permission_suggestions": [{"type": "addRules", "rules": [{"toolName": "Bash"}], "behavior": "allow", "destination": "localSettings"}]}}));
    wait_status(&h.sink, TaskStatus::InputRequired).await;
    h.session
        .respond("perm2", Decision::AllowForSession)
        .unwrap();
    let answer = peer.next().await;
    assert_eq!(
        answer["response"]["response"]["updatedPermissions"][0]["destination"],
        "session"
    );
    assert_eq!(
        answer["response"]["response"]["updatedInput"],
        json!({"command": "ls"})
    );

    peer.send(json!({"type": "control_request", "request_id": "perm3", "request": {"subtype": "can_use_tool", "tool_name": "Write", "input": {"file_path": "/w/a"}}}));
    wait_status(&h.sink, TaskStatus::InputRequired).await;
    assert_eq!(
        h.session.snapshot().pending[0].options,
        ["allowOnce", "deny"]
    );
    peer.send(json!({"type": "control_cancel_request", "request_id": "perm3"}));
    wait_status(&h.sink, TaskStatus::Running).await;
    assert!(h.session.snapshot().pending.is_empty());
}

#[tokio::test]
async fn interrupt_settles_interrupted_and_configure_reaches_the_live_process() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    h.session
        .configure(ConfigChange {
            model: Some("opus".into()),
            permission: Some("full_access".into()),
            effort: None,
        })
        .unwrap();
    let (id, request) = peer.expect_control("set_model").await;
    assert_eq!(request["model"], "opus");
    peer.ok(&id, json!({}));
    let (id, request) = peer.expect_control("set_permission_mode").await;
    assert_eq!(request["mode"], "bypassPermissions");
    peer.ok(&id, json!({}));
    h.session.interrupt().unwrap();
    let (id, _) = peer.expect_control("interrupt").await;
    peer.ok(&id, json!({}));
    peer.result("error_during_execution");
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Interrupted).await;
    assert!(h.session.interrupt().is_err());
}

/// CU 2026-11-03: closing mid-turn (the toolbar's stop) ends the turn.
#[tokio::test]
async fn closing_mid_turn_ends_the_turn() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    h.session.close().unwrap();
    let (id, _) = peer.expect_control("interrupt").await;
    peer.ok(&id, json!({}));
    let sink = Arc::clone(&h.sink);
    until("turn ended", move || {
        sink.update_types().iter().any(|t| t == "turnEnded")
    })
    .await;
    assert!(!h.session.snapshot().turn_active);
}

#[tokio::test]
async fn a_message_during_a_turn_is_claude_s_next_turn() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    h.session.prompt("also this".into()).unwrap();
    assert_eq!(peer.expect_user().await, "also this");
    peer.result("success");
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Done).await;
    peer.send(json!({"type": "system", "subtype": "init", "session_id": "cs1"}));
    let sink = Arc::clone(&h.sink);
    until("a second turn", move || {
        sink.update_types()
            .iter()
            .filter(|t| *t == "turnStarted")
            .count()
            == 2
    })
    .await;
    peer.result("success");
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Done).await;
    assert!(!h.session.snapshot().turn_active);
}

/// 1124c: Claude folded a message written mid-turn into the running turn
/// (one `result` for both). No turn is left open, and a later stop finds
/// nothing running.
#[tokio::test]
async fn a_message_folded_into_the_turn_leaves_no_turn_open() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    h.session.prompt("also this".into()).unwrap();
    assert_eq!(peer.expect_user().await, "also this");
    peer.result("success");
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Done).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(turns_started(&h.sink), 1);
    assert!(!h.session.snapshot().turn_active);
    assert_eq!(h.sink.last_status(), Some(TaskStatus::Done));

    // Idle says nothing more is coming; a turn Claude opens later is its own.
    peer.send(json!({"type": "system", "subtype": "session_state_changed", "state": "idle", "session_id": "cs1"}));
    peer.send(json!({"type": "system", "subtype": "init", "session_id": "cs1"}));
    wait_status(&h.sink, TaskStatus::Running).await;
    peer.send(json!({"type": "system", "subtype": "session_state_changed", "state": "idle", "session_id": "cs1"}));
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Done).await;
    assert!(!h.session.snapshot().turn_active);
}

fn notices(sink: &Sink) -> Vec<String> {
    sink.updates
        .lock()
        .iter()
        .filter_map(|u| match &u.kind {
            SessionUpdateKind::Notice { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

/// Stops the running turn while `also this` waits in Claude's queue.
async fn stopped_with_a_queued_message(h: &mut Harness) -> Peer {
    let mut peer = running(h).await;
    h.session.prompt("also this".into()).unwrap();
    assert_eq!(peer.expect_user().await, "also this");
    h.session.interrupt().unwrap();
    let (id, _) = peer.expect_control("interrupt").await;
    peer.ok(&id, json!({}));
    peer.result("error_during_execution");
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Interrupted).await;
    peer
}

/// 1124e: Claude takes the message queued before the stop and starts a turn
/// for it on its own. The stop covers it: that turn is stopped as it opens,
/// and the transcript says the message did not run.
#[tokio::test]
async fn a_message_queued_before_a_stop_does_not_run_after_it() {
    let mut h = start(spec());
    let mut peer = stopped_with_a_queued_message(&mut h).await;

    peer.send(json!({"type": "system", "subtype": "init", "session_id": "cs1"}));
    let (id, _) = peer.expect_control("interrupt").await;
    peer.ok(&id, json!({}));
    assert_eq!(notices(&h.sink), vec![QUEUED_AFTER_STOP.to_string()]);
    peer.result("error_during_execution");
    peer.context_usage().await;
    let sink = Arc::clone(&h.sink);
    until("the queued turn ended", move || {
        sink.update_types()
            .iter()
            .filter(|t| *t == "turnEnded")
            .count()
            == 2
    })
    .await;
    assert_eq!(h.sink.last_status(), Some(TaskStatus::Interrupted));
    assert!(!h.session.snapshot().turn_active);

    // Nothing is queued any more: a turn Claude starts later is not stopped.
    peer.send(json!({"type": "system", "subtype": "init", "session_id": "cs1"}));
    wait_status(&h.sink, TaskStatus::Running).await;
    peer.result("success");
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Done).await;
    assert_eq!(notices(&h.sink).len(), 1);
}

/// 1124e: a message sent after the stop is a new request and runs, even
/// though Claude may take it together with what was queued.
#[tokio::test]
async fn a_message_after_the_stop_runs() {
    let mut h = start(spec());
    let mut peer = stopped_with_a_queued_message(&mut h).await;

    h.session.prompt("now this".into()).unwrap();
    assert_eq!(peer.expect_user().await, "now this");
    wait_status(&h.sink, TaskStatus::Running).await;
    peer.send(json!({"type": "system", "subtype": "init", "session_id": "cs1"}));
    peer.result("success");
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Done).await;
    assert!(notices(&h.sink).is_empty());
}

#[tokio::test]
async fn a_crash_fails_the_turn_and_the_next_prompt_resumes_the_session() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    peer.to_client = None;
    wait_status(&h.sink, TaskStatus::Failed).await;
    assert_eq!(
        h.sink.statuses.lock().last().unwrap().1.as_deref(),
        Some("Claude 进程已退出")
    );
    h.session.prompt("again".into()).unwrap();
    let mut second = launched(&mut h).await;
    assert_eq!(
        second.start.resume.as_deref(),
        Some("cs1"),
        "--resume the same session"
    );
    second.handshake().await;
    assert_eq!(second.expect_user().await, "again");
}

#[tokio::test]
async fn idle_suspend_ends_the_process_and_a_prompt_resumes_it() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    peer.result("success");
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Done).await;
    assert!(h.session.idle_since_ms().is_some());
    h.session.suspend();
    let session = Arc::clone(&h.session);
    until("released", move || session.idle_since_ms().is_none()).await;
    h.session.prompt("back".into()).unwrap();
    let mut next = launched(&mut h).await;
    assert_eq!(next.start.resume.as_deref(), Some("cs1"));
    next.handshake().await;
    assert_eq!(next.expect_user().await, "back");
    assert_eq!(
        h.sink.statuses().last(),
        Some(&TaskStatus::Running),
        "no failure from the deliberate end"
    );
}

#[tokio::test]
async fn unhandled_requests_are_refused_and_compact_is_a_message_review_is_not() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    peer.send(json!({"type": "control_request", "request_id": "h1", "request": {"subtype": "hook_callback", "callback_id": "x"}}));
    let answer = peer.next().await;
    assert_eq!(answer["response"]["subtype"], "error");
    assert!(h.session.command(SlashCommand::Review).is_err());
    h.session.command(SlashCommand::Compact).unwrap();
    assert_eq!(peer.expect_user().await, "/compact");
}

#[tokio::test]
async fn a_launcher_refusal_fails_the_task() {
    let sink = Arc::new(Sink::default());
    let launcher: ClaudeLauncher =
        Arc::new(|_: &ClaudeStart| Err("Claude Code 2.0.0 太旧，请升级 Claude Code".to_string()));
    let session = ClaudeSession::start(
        spec(),
        launcher,
        Arc::clone(&sink) as Arc<dyn LiveStatusSink>,
        SharedLog::new("t1"),
        &tokio::runtime::Handle::current(),
    );
    session.prompt("hi".into()).unwrap();
    wait_status(&sink, TaskStatus::Failed).await;
    assert_eq!(session.activity(), Activity::NotOpen, "nothing is at work");
    assert!(sink.statuses.lock()[0]
        .1
        .as_deref()
        .unwrap()
        .contains("请升级"));
}

#[tokio::test]
async fn the_session_records_its_transcript_under_the_config_dir() {
    let mut h = start(ClaudeSessionSpec {
        extra_dirs: Vec::new(),
        cwd: "/w/my.app".into(),
        config_dir: Some("/homes/cfg".into()),
        ..spec()
    });
    let _peer = running(&mut h).await;
    let sink = Arc::clone(&h.sink);
    until("session", move || !sink.sessions.lock().is_empty()).await;
    assert_eq!(
        *h.sink.sessions.lock(),
        [(
            "cs1".to_string(),
            Some("/homes/cfg/projects/-w-my-app/cs1.jsonl".to_string())
        )]
    );
}

#[tokio::test]
async fn resuming_without_a_prompt_settles_done_and_the_first_prompt_resumes() {
    let mut h = start(ClaudeSessionSpec {
        extra_dirs: Vec::new(),
        session_id: Some("old".into()),
        ..spec()
    });
    h.session.attach().unwrap();
    wait_status(&h.sink, TaskStatus::Done).await;
    assert!(
        h.peers.try_recv().is_err(),
        "no process until there is something to say"
    );
    h.session.prompt("continue".into()).unwrap();
    let peer = launched(&mut h).await;
    assert_eq!(peer.start.resume.as_deref(), Some("old"));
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

/// R1-2: written is accepted; Claude's echo is the proof.
#[tokio::test]
async fn claudes_echo_settles_a_delivered_message() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    h.session.deliver("dv-1".into(), "审查意见".into()).unwrap();
    assert_eq!(peer.expect_user().await, "审查意见");
    receipt(&h.sink, ReceiptOutcome::Accepted).await;
    assert!(!receipts(&h.sink).contains(&("dv-1".to_string(), ReceiptOutcome::Delivered)));
    let before = h.sink.updates.lock().len();
    peer.send(
        json!({"type": "user", "isReplay": true, "session_id": "cs1",
        "message": {"role": "user", "content": "审查意见"}}),
    );
    receipt(&h.sink, ReceiptOutcome::Delivered).await;
    assert_eq!(
        h.sink.updates.lock().len(),
        before + 1,
        "the echo adds only the receipt"
    );
    // M3: written while Claude was working: it joined that turn.
    let turn = landed(&h.sink, "dv-1").expect("a turn");
    assert!(turn.steered && !turn.turn_id.is_empty(), "{turn:?}");
}

// 2026-11-07 (A14b): background work and turns Claude starts on its own.

fn task_started(peer: &Peer, id: &str, task_type: &str) {
    peer.send(
        json!({"type": "system", "subtype": "task_started", "session_id": "cs1",
        "task_id": id, "tool_use_id": "tu1", "description": "npm run dev", "task_type": task_type}),
    );
}

fn turns_started(sink: &Sink) -> usize {
    sink.update_types()
        .iter()
        .filter(|t| *t == "turnStarted")
        .count()
}

#[tokio::test]
async fn a_running_background_task_keeps_the_session_from_idling() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    task_started(&peer, "b1", "local_bash");
    peer.result("success");
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Done).await;
    assert_eq!(h.session.idle_since_ms(), None, "b1 still runs");
    assert_eq!(h.session.activity(), Activity::Working);
    h.session.suspend();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        matches!(
            peer.from_client.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ),
        "the process stays up"
    );
    let card = h.sink.updates.lock().iter().find_map(|u| match &u.kind {
        SessionUpdateKind::Subagent { title, .. } => Some(title.clone()),
        _ => None,
    });
    assert_eq!(card.as_deref(), Some("后台命令：npm run dev"));

    peer.send(
        json!({"type": "system", "subtype": "task_notification", "session_id": "cs1",
        "task_id": "b1", "status": "completed", "summary": "done"}),
    );
    let session = Arc::clone(&h.session);
    until("idle again", move || session.idle_since_ms().is_some()).await;
}

#[tokio::test]
async fn a_turn_claude_starts_itself_has_its_own_boundary() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    peer.result("success");
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Done).await;
    let started = turns_started(&h.sink);

    peer.send(
        json!({"type": "system", "subtype": "init", "session_id": "cs1", "model": "claude-sonnet"}),
    );
    peer.send(json!({"type": "assistant", "session_id": "cs1", "parent_tool_use_id": null,
        "message": {"id": "m2", "role": "assistant", "content": [{"type": "text", "text": "后台测试跑完了"}]}}));
    wait_status(&h.sink, TaskStatus::Running).await;
    assert_eq!(turns_started(&h.sink), started + 1);
    assert_eq!(h.session.idle_since_ms(), None, "mid-turn");
    peer.result("success");
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Done).await;
    assert!(h.session.idle_since_ms().is_some());
}

#[tokio::test]
async fn frames_outside_a_turn_open_none_and_idle_closes_a_turn_without_result() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    peer.result("success");
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Done).await;
    let started = turns_started(&h.sink);
    // A background subagent's frame looks like the main session's.
    peer.send(json!({"type": "assistant", "session_id": "cs1", "parent_tool_use_id": null,
        "message": {"id": "m3", "role": "assistant", "content": [{"type": "text", "text": "子任务进展"}]}}));
    let sink = Arc::clone(&h.sink);
    until("frame shown", move || {
        sink.update_types().iter().any(|t| t == "messageChunk")
    })
    .await;
    assert_eq!(turns_started(&h.sink), started, "no turn without init");

    peer.send(json!({"type": "system", "subtype": "init", "session_id": "cs1"}));
    wait_status(&h.sink, TaskStatus::Running).await;
    peer.send(json!({"type": "system", "subtype": "session_state_changed", "state": "idle", "session_id": "cs1"}));
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Done).await;
}

#[tokio::test]
async fn an_exit_between_turns_says_which_background_tasks_ended_with_it() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    task_started(&peer, "b1", "local_bash");
    task_started(&peer, "b2", "local_agent");
    peer.send(
        json!({"type": "system", "subtype": "task_updated", "session_id": "cs1",
        "task_id": "b2", "patch": {"is_backgrounded": true}}),
    );
    peer.result("success");
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Done).await;
    peer.to_client = None;
    let sink = Arc::clone(&h.sink);
    until("notice", move || {
        sink.updates.lock().iter().any(|u| matches!(&u.kind,
            SessionUpdateKind::Error { message, recoverable: true } if message == "Claude 进程已退出，2 个后台任务随之结束"))
    })
    .await;
    assert_eq!(
        h.sink.last_status(),
        Some(TaskStatus::Done),
        "the task itself did not fail"
    );
    assert_eq!(h.session.activity(), Activity::NotOpen);
}

/// Asking is said only when nothing else of the session runs: a subagent
/// beside the one that asks may go on changing files.
#[tokio::test]
async fn a_session_that_asks_is_told_apart_from_one_at_work() {
    let mut h = start(spec());
    let peer = running(&mut h).await;
    assert_eq!(h.session.activity(), Activity::Working);
    let ask = |id: &str, agent: Option<&str>| {
        peer.send(json!({"type": "control_request", "request_id": id, "request": {"subtype": "can_use_tool",
            "tool_name": "Write", "input": {"file_path": "/w/a"}, "agent_id": agent}}));
    };
    ask("perm1", None);
    wait_status(&h.sink, TaskStatus::InputRequired).await;
    assert!(asking(h.session.activity()));
    peer.send(json!({"type": "control_cancel_request", "request_id": "perm1"}));
    wait_status(&h.sink, TaskStatus::Running).await;

    task_started(&peer, "a1", "local_agent");
    ask("perm2", Some("a1"));
    wait_status(&h.sink, TaskStatus::InputRequired).await;
    assert!(asking(h.session.activity()), "a1 itself asks");
    task_started(&peer, "a2", "local_agent");
    let session = Arc::clone(&h.session);
    until("a2 runs", move || session.activity() == Activity::Working).await;
}

#[tokio::test]
async fn an_exit_between_turns_without_background_work_stays_quiet() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    peer.result("success");
    peer.context_usage().await;
    wait_status(&h.sink, TaskStatus::Done).await;
    peer.to_client = None;
    let session = Arc::clone(&h.session);
    until("gone", move || session.activity() == Activity::NotOpen).await;
    assert!(!h.sink.update_types().contains(&"error".to_string()));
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

async fn wait_answers(sink: &Arc<Sink>, count: usize) {
    let sink = Arc::clone(sink);
    until("permission updates", move || answers(&sink).len() >= count).await;
}

async fn asked(h: &Harness, peer: &Peer, id: &str) {
    peer.send(json!({"type": "control_request", "request_id": id, "request": {"subtype": "can_use_tool", "tool_name": "Bash",
        "input": {"command": "rm -rf build"}, "tool_use_id": "tu9"}}));
    wait_status(&h.sink, TaskStatus::InputRequired).await;
}

/// A2 选了没发出 (返回错误): Claude's input is closed while the session still
/// reads; the answer is not written, so nothing settles the request.
#[tokio::test]
async fn an_answer_that_cannot_be_written_keeps_the_request_open() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    asked(&h, &peer, "perm1").await;
    peer.from_client.close();
    h.session.respond("perm1", Decision::AllowOnce).unwrap();
    wait_answers(&h.sink, 1).await;
    let [SessionUpdateKind::PermissionSendFailed { id, state, reason }] = &answers(&h.sink)[..]
    else {
        panic!("{:?}", answers(&h.sink))
    };
    assert_eq!(
        (id.as_str(), *state),
        ("perm1", PermissionSendState::Failed)
    );
    assert!(
        reason.starts_with("审批没送出去：写不进 Claude 的输入"),
        "{reason}"
    );
    assert_eq!(h.session.snapshot().pending[0].id, "perm1");
    assert_eq!(h.sink.last_status(), Some(TaskStatus::InputRequired));
    // Not resent on its own; the user may answer again.
    h.session.respond("perm1", Decision::AllowOnce).unwrap();
    wait_answers(&h.sink, 2).await;
    assert!(answers(&h.sink)
        .iter()
        .all(|a| matches!(a, SessionUpdateKind::PermissionSendFailed { .. })));
}

/// A2 选了没发出 (超时) and Mac 与手机同时回答: while the actor still waits on
/// something else, the answer is held, not reported settled; a second answer
/// to the same request is refused; once written, it settles.
#[tokio::test]
async fn an_answer_is_settled_only_once_written_and_the_first_answer_wins() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    asked(&h, &peer, "perm1").await;
    h.session.interrupt().unwrap();
    let (interrupt, _) = peer.expect_control("interrupt").await;
    h.session.respond("perm1", Decision::AllowOnce).unwrap();
    assert_eq!(
        h.session.respond(
            "perm1",
            Decision::Deny {
                reason: Some("手机上点的".into())
            }
        ),
        Err(DriverError::AlreadyAnswered("perm1".into()))
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(answers(&h.sink).is_empty(), "nothing is written yet");
    assert_eq!(h.session.snapshot().pending.len(), 1);

    peer.ok(&interrupt, json!({}));
    let answer = peer.next().await;
    assert_eq!(answer["response"]["request_id"], "perm1");
    assert_eq!(answer["response"]["response"]["behavior"], "allow");
    wait_answers(&h.sink, 1).await;
    assert_eq!(
        answers(&h.sink),
        [SessionUpdateKind::PermissionResolved {
            id: "perm1".into(),
            decision: "allowOnce".into()
        }]
    );
    assert_eq!(
        h.session.respond("perm1", Decision::AllowOnce),
        Err(DriverError::UnknownRequest("perm1".into()))
    );
}

/// A2 选了没发出 (连接关闭): the process goes before the answer is written;
/// the request ends as not sent, never as answered.
#[tokio::test]
async fn an_answer_whose_connection_closed_ends_unsent() {
    let mut h = start(spec());
    let mut peer = running(&mut h).await;
    asked(&h, &peer, "perm1").await;
    peer.send(json!({"type": "control_request", "request_id": "perm2", "request": {"subtype": "can_use_tool", "tool_name": "Bash",
        "input": {"command": "ls"}}}));
    let session = Arc::clone(&h.session);
    until("two pending", move || session.snapshot().pending.len() == 2).await;
    h.session.interrupt().unwrap();
    let _ = peer.expect_control("interrupt").await;
    h.session.respond("perm1", Decision::AllowOnce).unwrap();
    drop(peer);
    wait_status(&h.sink, TaskStatus::Failed).await;
    let answers = answers(&h.sink);
    assert!(
        answers.contains(&SessionUpdateKind::PermissionSendFailed {
            id: "perm1".into(),
            state: PermissionSendState::Ended,
            reason: crate::sessions::live::ANSWER_ENDED_WITH_CONNECTION.into(),
        }),
        "{answers:?}"
    );
    assert!(
        answers.contains(&SessionUpdateKind::PermissionResolved {
            id: "perm2".into(),
            decision: "cancelled".into()
        }),
        "an unanswered request is cancelled as before: {answers:?}"
    );
    assert!(!answers.iter().any(|a| matches!(
        a,
        SessionUpdateKind::PermissionResolved { id, .. } if id == "perm1"
    )));
}

/// H6: the context server and the packs' servers share one `--mcp-config`,
/// whichever is given first.
#[test]
fn pack_servers_and_the_context_server_share_the_mcp_config() {
    let mut config = None;
    super::add_mcp_server(&mut config, "github", serde_json::json!({"command": "gh"}));
    super::add_mcp_server(
        &mut config,
        "aeroric_context",
        serde_json::json!({"command": "a"}),
    );
    let doc: serde_json::Value = serde_json::from_str(config.as_deref().unwrap()).unwrap();
    assert_eq!(doc["mcpServers"]["github"]["command"], "gh");
    assert_eq!(doc["mcpServers"]["aeroric_context"]["command"], "a");
    let mut broken = Some("not json".to_string());
    super::add_mcp_server(&mut broken, "x", serde_json::json!({}));
    assert_eq!(broken.as_deref(), Some(r#"{"mcpServers":{"x":{}}}"#));
}

/// 2026-12-23: the exact entry for a command and for a URL, which Claude skips
/// without its `type`.
#[test]
fn a_pack_server_is_given_in_the_shape_claude_takes() {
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
        json!({"type": "http", "url": "https://mcp.example.com/mcp",
            "headers": {"X-Key": "h-secret"}})
    );
    assert_eq!(
        super::pack_entry(&web(&[])),
        json!({"type": "http", "url": "https://mcp.example.com/mcp", "headers": {}})
    );
}
