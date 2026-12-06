//! R5-1 (2026-11-11): how a turn ended, told apart so a comparison of runs
//! never counts "the API refused" as "the model got it wrong".
//!
//! - **Not run**: the turn ended on the agent's API error (quota, login,
//!   a model the route does not serve, the service down, the network, a
//!   rejected request). Read from the transcript: Codex's `task_complete`
//!   with `error`, Claude's turn whose last assistant line is an API error.
//!   An error the agent retried past is only counted (`apiErrors`).
//! - **Product failure**: the turn ran, but the user undid it or the
//!   project's checks failed on it. Read from the turn ledger.
//! - Otherwise it completed, or the user stopped it (`interrupted`).

use aeroric_protocol::turn_ledger::{TurnRecord, TurnState};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::transcript_stats::TurnStat;

/// Kept of an error's text; enough to say what failed.
const MESSAGE_CHARS: usize = 300;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum NotRunReason {
    /// Out of quota, or rate limited.
    Quota,
    /// Not logged in, or the login or key is no longer valid.
    Login,
    /// The route does not serve the chosen model.
    Model,
    /// The service failed or is overloaded.
    Service,
    /// The agent could not reach the service.
    Network,
    /// The service rejected the request itself.
    Rejected,
    /// 2026-11-14: Aeroric's host restarted while the turn ran.
    HostRestart,
    /// A3 (2026-11-17): the agent ended the turn on a state Aeroric does not
    /// know, or on none; the message keeps what it sent.
    UnknownEnd,
    Other,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NotRun {
    pub reason: NotRunReason,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    pub message: String,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProductFailure {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub undone: bool,
    /// The failed check's summary, e.g. `测试 3 项失败`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
}

/// Codex's `task_complete.error`: `{message, codex_error_info}`, the info a
/// word (`usage_limit_exceeded`) or `{http_connection_failed: {http_status_code}}`.
pub fn codex_not_run(error: &Value) -> NotRun {
    let info = &error["codex_error_info"];
    let status = info["http_connection_failed"]["http_status_code"]
        .as_u64()
        .and_then(|code| u16::try_from(code).ok());
    let hint = info.as_str().unwrap_or_default();
    let message = error["message"].as_str().unwrap_or_default();
    not_run(status, hint, message)
}

/// Claude's API error line: `error` names the kind, `apiErrorStatus` the
/// status, and the message's text says the rest.
pub fn claude_not_run(line: &Value) -> NotRun {
    let status = line["apiErrorStatus"]
        .as_u64()
        .and_then(|code| u16::try_from(code).ok());
    let hint = line["error"].as_str().unwrap_or_default();
    let text: String = line["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|block| block["text"].as_str())
        .collect();
    not_run(status, hint, &text)
}

fn not_run(status: Option<u16>, hint: &str, message: &str) -> NotRun {
    NotRun {
        reason: classify(status, hint, message),
        status,
        message: message.chars().take(MESSAGE_CHARS).collect(),
    }
}

/// 目检 1202a: an upstream that does not take the request's API — `This
/// gateway only supports /v1/responses; /v1/chat/completions is disabled`.
/// Claude Code files every 403 as `authentication_failed` ("Failed to
/// authenticate"), but signing in again will not help: the channel wants
/// another protocol. Checked before the login words.
pub fn endpoint_unsupported(text: &str) -> bool {
    let text = text.to_lowercase();
    text.contains("/v1/")
        && [
            "only supports",
            "is disabled",
            "not supported",
            "unsupported",
        ]
        .iter()
        .any(|word| text.contains(word))
}

/// The login words come first: a gateway reports an expired login upstream as
/// its own 503 (`auth_unavailable … Please log in again`). Quota words come
/// before the 401/403 status: a gateway out of credit answers 403
/// (`Insufficient account balance`).
fn classify(status: Option<u16>, hint: &str, message: &str) -> NotRunReason {
    let text = format!("{hint} {message}").to_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| text.contains(word));
    if endpoint_unsupported(&text) {
        return NotRunReason::Rejected;
    }
    let quota_words = [
        "usage_limit",
        "rate_limit",
        "quota",
        "usage limit",
        "insufficient account balance",
        "insufficient balance",
        "余额不足",
    ];
    if says(&[
        "authentication",
        "unauthorized",
        "auth_unavailable",
        "log in again",
        "/login",
        "没有可用的登录",
        "无效的令牌",
        "分组已停用",
    ]) {
        NotRunReason::Login
    } else if status == Some(429) || says(&quota_words) {
        NotRunReason::Quota
    } else if matches!(status, Some(401 | 403)) {
        NotRunReason::Login
    } else if status == Some(404) || says(&["model_not_found", "不支持所选模型"]) {
        NotRunReason::Model
    } else if says(&[
        "econnrefused",
        "econnreset",
        "eproto",
        "unable to connect",
        "connection refused",
        "connection dropped",
        "timed out",
    ]) {
        // Before the status: Claude files these under `server_error`.
        NotRunReason::Network
    } else if status.is_some_and(|code| code >= 500)
        || says(&["overloaded", "server_error", "at capacity", "high demand"])
    {
        NotRunReason::Service
    } else if status == Some(400) || says(&["invalid_request", "unsupported_value"]) {
        NotRunReason::Rejected
    } else {
        NotRunReason::Other
    }
}

/// The times a host restart cut the task (`hostRestarts` on its record).
pub fn host_restarts(record: &crate::storage::Record) -> Vec<u64> {
    record
        .get(crate::tasks::reducer::HOST_RESTARTS_FIELD)
        .and_then(Value::as_array)
        .map(|cuts| cuts.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default()
}

/// 2026-11-14: a turn that never ended and had started when the host
/// restarted did not run to its end because of Aeroric, not the model.
///
/// 目检 2026-11-15: Codex writes the turn as aborted (`interrupted`, with an
/// end time) when its process goes down with the host, so the turn running
/// at a cut — the last one started before it — counts too, and is no longer
/// "stopped by the person". A cut is only recorded for a session that was
/// running, so a turn the person stopped earlier is never the one at a cut.
pub fn mark_restarts(turns: &mut [TurnStat], cuts: &[u64]) {
    let at_cut: Vec<usize> = cuts
        .iter()
        .filter_map(|cut| turns.iter().rposition(|t| t.started_at <= *cut))
        .collect();
    for (index, turn) in turns.iter_mut().enumerate() {
        if turn.not_run.is_some() {
            continue;
        }
        let never_ended = turn.ended_at.is_none() && cuts.iter().any(|cut| *cut >= turn.started_at);
        let aborted = turn.interrupted && at_cut.contains(&index);
        if never_ended || aborted {
            turn.interrupted = false;
            // Not run, so not graded: an undo of it is no product failure.
            turn.product_failure = None;
            turn.not_run = Some(NotRun {
                reason: NotRunReason::HostRestart,
                status: None,
                message: "Aeroric 重启时这一轮还在跑，被打断了".into(),
            });
        }
    }
}

/// A3: the turns the agent ended on a state Aeroric does not know
/// (`unknownTurnEnds` on the task's record, written as the turn ended): the
/// turn running then — the last one started by that time — did not run to a
/// known end. A turn the transcript already says did not run keeps that,
/// more specific, reason.
pub fn mark_unknown_ends(turns: &mut [TurnStat], ends: &[UnknownEnd]) {
    for end in ends {
        let Some(turn) = turns.iter_mut().rev().find(|t| t.started_at <= end.at) else {
            continue;
        };
        if turn.not_run.is_some() {
            continue;
        }
        turn.interrupted = false;
        turn.failed = true;
        turn.product_failure = None;
        turn.not_run = Some(NotRun {
            reason: NotRunReason::UnknownEnd,
            status: None,
            message: end.message.chars().take(MESSAGE_CHARS).collect(),
        });
    }
}

/// A3: one `unknownTurnEnds` entry on a task's record.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UnknownEnd {
    /// When the turn ended, in ms.
    pub at: u64,
    /// The state as the agent sent it; empty when it sent none.
    pub status: String,
    /// What the user reads: `Codex 返回了没见过的结束状态：paused`.
    pub message: String,
}

/// The unknown ends recorded on the task (`unknownTurnEnds`).
pub fn unknown_ends(record: &crate::storage::Record) -> Vec<UnknownEnd> {
    record
        .get(crate::tasks::reducer::UNKNOWN_TURN_ENDS_FIELD)
        .and_then(Value::as_array)
        .map(|ends| {
            ends.iter()
                .filter_map(|end| serde_json::from_value(end.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// The times this task's turns ended failed (`failedTurnEnds` on its record).
pub fn failed_ends(record: &crate::storage::Record) -> Vec<u64> {
    record
        .get(crate::tasks::reducer::FAILED_TURN_ENDS_FIELD)
        .and_then(Value::as_array)
        .map(|ends| ends.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default()
}

/// 1205e: the turn running when the host saw a turn end failed — the last one
/// started by then — failed, whatever its transcript says. OMP and DSH write
/// nothing of a failure, so without this a failed turn read 已完成 as soon as
/// a later turn ran (the page's own mark covers only the latest turn). A turn
/// already graded keeps its more specific reason.
pub fn mark_failed_ends(turns: &mut [TurnStat], ends: &[u64]) {
    for at in ends {
        let Some(turn) = turns.iter_mut().rev().find(|t| t.started_at <= *at) else {
            continue;
        };
        if turn.failed || turn.not_run.is_some() {
            continue;
        }
        turn.failed = true;
        turn.interrupted = false;
        turn.unfinished = false;
    }
}

/// Mark the turns the user undid or whose checks failed, matched to the
/// ledger by start time as the change cost is.
pub fn grade(turns: &mut [TurnStat], records: &[TurnRecord]) {
    for turn in turns {
        if turn.not_run.is_some() || turn.interrupted {
            continue;
        }
        let Some(record) = super::change_cost::nearest(turn.started_at, records) else {
            continue;
        };
        let undone = record.state == TurnState::Undone;
        let check = record
            .check
            .as_ref()
            .filter(|check| !check.passed)
            .map(|check| check.summary.clone());
        if undone || check.is_some() {
            turn.product_failure = Some(ProductFailure { undone, check });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::transcript_stats::{claude, codex};
    use aeroric_protocol::turn_ledger::TurnCheck;
    use serde_json::json;

    fn lines(raw: &[Value]) -> Vec<String> {
        raw.iter().map(Value::to_string).collect()
    }

    fn t(s: &str) -> String {
        format!("2026-11-11T01:00:{s}Z")
    }

    /// The failures seen in real rollouts and transcripts (2026-11-10/11).
    #[test]
    fn real_errors_are_told_apart() {
        let codex_error = |info: Value, message: &str| {
            codex_not_run(&json!({"message": message, "codex_error_info": info})).reason
        };
        let http = |code: u64| json!({"http_connection_failed": {"http_status_code": code}});
        assert_eq!(
            codex_error(
                json!("usage_limit_exceeded"),
                "You've hit your usage limit."
            ),
            NotRunReason::Quota
        );
        assert_eq!(
            codex_error(
                http(404),
                "unexpected status 404 Not Found: ANY: 当前 API 不支持所选模型 gpt-6.1-sol"
            ),
            NotRunReason::Model
        );
        assert_eq!(
            codex_error(
                http(401),
                "unexpected status 401 Unauthorized: 本机没有可用的登录"
            ),
            NotRunReason::Login
        );
        assert_eq!(
            codex_error(
                http(503),
                "unexpected status 503 Service Unavailable: auth_unavailable: no auth available \
                 (… \"Your session has ended. Please log in again.\")"
            ),
            NotRunReason::Login,
            "a gateway's 503 for an expired login upstream"
        );
        assert_eq!(
            codex_error(json!("server_overloaded"), "Selected model is at capacity."),
            NotRunReason::Service
        );
        // R5 目检 (2026-11-12): a gateway out of credit answers 403.
        assert_eq!(
            codex_error(
                http(403),
                "unexpected status 403 Forbidden: Chatflow: Insufficient account balance"
            ),
            NotRunReason::Quota
        );
        assert_eq!(
            codex_error(
                json!("other"),
                r#"{"error":{"message":"Codex: X-OpenAI-Internal-Codex-Responses-Lite requires `reasoning.context` to be `all_turns`.","type":"invalid_request_error"}}"#
            ),
            NotRunReason::Rejected
        );
        let claude_error = |kind: &str, status: Option<u64>, text: &str| {
            claude_not_run(
                &json!({"isApiErrorMessage": true, "error": kind, "apiErrorStatus": status,
                "message": {"content": [{"type": "text", "text": text}]}}),
            )
        };
        let rate = claude_error(
            "rate_limit",
            Some(429),
            "API Error: Request rejected (429) · Service Unavailable",
        );
        assert_eq!((rate.reason, rate.status), (NotRunReason::Quota, Some(429)));
        assert_eq!(
            claude_error(
                "server_error",
                None,
                "API Error: Unable to connect to API (EPROTO)"
            )
            .reason,
            NotRunReason::Network
        );
        assert_eq!(
            claude_error(
                "authentication_failed",
                Some(401),
                "Not logged in · Please run /login"
            )
            .reason,
            NotRunReason::Login
        );
        assert_eq!(
            claude_error(
                "server_error",
                Some(502),
                "API Error: 502 Chat Completions upstream"
            )
            .reason,
            NotRunReason::Service
        );
        // 目检 1202a: Claude Code files this 403 under the login; the channel
        // wants another protocol, which signing in again does not change.
        let wrong_api = "Failed to authenticate. API Error: 403 Chatflow: This gateway only \
             supports /v1/responses; /v1/chat/completions is disabled (HTTP 403, \
             permission_error, request id 1c277b50)";
        assert_eq!(
            claude_error("authentication_failed", Some(403), wrong_api).reason,
            NotRunReason::Rejected
        );
        assert!(!crate::sessions::live::delivery::state::auth_failure(
            wrong_api
        ));
        assert!(crate::sessions::live::delivery::state::auth_failure(
            "Failed to authenticate. API Error: 403 API Key 所属分组已停用"
        ));
        let long = claude_error("unknown", Some(400), &"x".repeat(1000));
        assert_eq!(long.message.chars().count(), MESSAGE_CHARS);
    }

    #[test]
    fn a_codex_turn_that_ended_on_an_error_did_not_run() {
        let rollout = lines(&[
            json!({"timestamp": t("00.000"), "type": "event_msg", "payload": {"type": "task_started"}}),
            json!({"timestamp": t("02.000"), "type": "event_msg", "payload": {"type": "task_complete",
                "error": {"message": "unexpected status 404 Not Found: ANY: 当前 API 不支持所选模型 gpt-6.1-sol",
                          "codex_error_info": {"http_connection_failed": {"http_status_code": 404}}}}}),
            json!({"timestamp": t("10.000"), "type": "event_msg", "payload": {"type": "task_started"}}),
            json!({"timestamp": t("12.000"), "type": "event_msg", "payload": {"type": "task_complete"}}),
        ]);
        let stats = codex(&rollout).unwrap();
        let not_run = stats.turns[0]
            .not_run
            .as_ref()
            .expect("the first turn did not run");
        assert_eq!(
            (not_run.reason, not_run.status),
            (NotRunReason::Model, Some(404))
        );
        assert!(stats.turns[0].failed);
        assert!(stats.turns[1].not_run.is_none() && !stats.turns[1].failed);
    }

    #[test]
    fn a_claude_error_retried_past_is_only_counted() {
        let error = |at: &str| {
            json!({"timestamp": t(at), "type": "assistant", "isApiErrorMessage": true, "error": "rate_limit",
                "apiErrorStatus": 429, "message": {"role": "assistant", "content": [{"type": "text", "text": "API Error: 429"}]}})
        };
        let user = |at: &str| json!({"timestamp": t(at), "type": "user", "message": {"role": "user", "content": "hi"}});
        let raw = [
            user("00.000"),
            error("01.000"),
            error("02.000"),
            json!({"timestamp": t("05.000"), "type": "assistant", "message": {"id": "m1", "role": "assistant",
                "content": [{"type": "text", "text": "done"}]}}),
            user("10.000"),
            error("11.000"),
        ];
        let stats = claude(&lines(&raw)).unwrap();
        let (first, second) = (&stats.turns[0], &stats.turns[1]);
        assert!(!first.failed && first.not_run.is_none());
        assert_eq!(first.api_errors, 2);
        assert!(second.failed);
        assert_eq!(second.not_run.as_ref().unwrap().reason, NotRunReason::Quota);
    }

    #[test]
    fn undone_turns_and_failed_checks_are_product_failures() {
        let record =
            |turn: &str, started_ms: u64, state: TurnState, check: Option<TurnCheck>| TurnRecord {
                turn_id: turn.into(),
                started_ms,
                ended_ms: started_ms + 1,
                top: String::new(),
                before: String::new(),
                after: String::new(),
                head_before: None,
                head_after: None,
                files: vec![],
                additions: 0,
                deletions: 0,
                state,
                undone_ms: None,
                undo_group: None,
                state_before_undo: None,
                check,
            };
        let failed = TurnCheck {
            passed: false,
            summary: "测试 3 项失败".into(),
            items: Vec::new(),
            incomplete: false,
        };
        let records = [
            record("a", 1_000, TurnState::Undone, None),
            record("b", 100_000, TurnState::Pending, Some(failed)),
            record(
                "c",
                200_000,
                TurnState::Accepted,
                Some(TurnCheck {
                    passed: true,
                    summary: String::new(),
                    items: Vec::new(),
                    incomplete: false,
                }),
            ),
        ];
        let turn = |started_at: u64| TurnStat {
            started_at,
            ..TurnStat::default()
        };
        let mut turns = vec![turn(1_500), turn(100_500), turn(200_500), turn(400_000)];
        turns.push(TurnStat {
            interrupted: true,
            ..turn(1_200)
        });
        grade(&mut turns, &records);
        assert_eq!(
            turns[0].product_failure,
            Some(ProductFailure {
                undone: true,
                check: None
            })
        );
        assert_eq!(
            turns[1].product_failure,
            Some(ProductFailure {
                undone: false,
                check: Some("测试 3 项失败".into())
            })
        );
        assert_eq!(turns[2].product_failure, None, "accepted and passed");
        assert_eq!(
            turns[3].product_failure, None,
            "no record: changed no files"
        );
        assert_eq!(turns[4].product_failure, None, "the user stopped it");
    }

    /// 2026-11-14: the turn a host restart cut is not run (宿主重启); one
    /// that ended, or started after the restart, is not.
    #[test]
    fn the_turn_a_restart_cut_did_not_run() {
        let turn = |started_at: u64, ended_at: Option<u64>| TurnStat {
            started_at,
            ended_at,
            ..TurnStat::default()
        };
        let mut turns = vec![turn(100, Some(150)), turn(200, None), turn(900, None)];
        mark_restarts(&mut turns, &[500]);
        assert!(turns[0].not_run.is_none(), "ended before");
        assert_eq!(
            turns[1].not_run.as_ref().map(|n| n.reason),
            Some(NotRunReason::HostRestart)
        );
        assert!(turns[2].not_run.is_none(), "the one running now");

        // 目检 2026-11-15: Codex wrote the cut turn as aborted, with an end.
        let stopped = |started_at: u64, ended_at: u64| TurnStat {
            started_at,
            ended_at: Some(ended_at),
            interrupted: true,
            ..TurnStat::default()
        };
        let mut turns = vec![
            stopped(100, 120),
            turn(200, Some(260)),
            stopped(300, 318),
            turn(600, Some(700)),
        ];
        mark_restarts(&mut turns, &[400]);
        assert!(
            turns[0].interrupted && turns[0].not_run.is_none(),
            "the person stopped it, before another turn"
        );
        assert!(turns[1].not_run.is_none(), "it ended");
        assert_eq!(
            (
                turns[2].interrupted,
                turns[2].not_run.as_ref().map(|n| n.reason)
            ),
            (false, Some(NotRunReason::HostRestart))
        );
        assert!(turns[3].not_run.is_none(), "after the restart");

        let record = crate::storage::Record(
            json!({ "id": "t", "hostRestarts": [5, "x", 7] })
                .as_object()
                .unwrap()
                .clone(),
        );
        assert_eq!(host_restarts(&record), vec![5, 7]);
    }

    /// A3: the turn running when the agent ended on a state Aeroric does not
    /// know did not run; a turn already graded from the transcript keeps
    /// its reason, and turns after it are untouched.
    #[test]
    fn a_turn_that_ended_on_an_unknown_state_did_not_run() {
        let turn = |started_at: u64| TurnStat {
            started_at,
            ended_at: Some(started_at + 50),
            ..TurnStat::default()
        };
        let mut turns = vec![
            turn(100),
            TurnStat {
                interrupted: true,
                product_failure: Some(ProductFailure {
                    undone: true,
                    check: None,
                }),
                ..turn(200)
            },
            TurnStat {
                not_run: Some(codex_not_run(&json!({
                    "message": "429", "codex_error_info": "usage_limit_exceeded"
                }))),
                failed: true,
                ..turn(300)
            },
            turn(400),
        ];
        let end = |at: u64, status: &str, message: &str| UnknownEnd {
            at,
            status: status.into(),
            message: message.into(),
        };
        mark_unknown_ends(
            &mut turns,
            &[
                end(260, "paused", "Codex 返回了没见过的结束状态：paused"),
                end(360, "", "Codex 没有说这一轮是怎么结束的"),
                end(50, "x", "before any turn"),
            ],
        );
        assert!(turns[0].not_run.is_none() && !turns[0].failed);
        let unknown = turns[1].not_run.as_ref().unwrap();
        assert_eq!(unknown.reason, NotRunReason::UnknownEnd);
        assert_eq!(unknown.message, "Codex 返回了没见过的结束状态：paused");
        assert!(turns[1].failed && !turns[1].interrupted);
        assert_eq!(turns[1].product_failure, None, "not run, not graded");
        assert_eq!(
            turns[2].not_run.as_ref().map(|n| n.reason),
            Some(NotRunReason::Quota),
            "the transcript's reason is more specific"
        );
        assert!(turns[3].not_run.is_none());

        let record = crate::storage::Record(
            json!({ "id": "t", "unknownTurnEnds": [
                {"at": 5, "status": "paused", "message": "m"},
                {"at": "bad"},
            ] })
            .as_object()
            .unwrap()
            .clone(),
        );
        assert_eq!(unknown_ends(&record), vec![end(5, "paused", "m")]);
        assert_eq!(
            serde_json::to_value(NotRunReason::UnknownEnd).unwrap(),
            json!("unknownEnd")
        );
    }

    /// 1205e: an OMP or DSH turn that failed (0.1 s, no answer) stays failed
    /// once the next turn has run; the transcript alone reads it as done.
    #[test]
    fn a_failed_turn_stays_failed_after_the_next_turn() {
        use crate::sessions::transcript_stats::{dsh, omp};
        let user =
            |s: &str| json!({"type": "message", "timestamp": t(s), "message": {"role": "user"}});
        let omp_lines = lines(&[
            user("00.000"),
            user("05.000"),
            json!({"type": "message", "timestamp": t("06.000"), "message": {
                "role": "assistant", "content": [{"type": "text", "text": "好"}],
                "usage": {"input": 10, "output": 2}}}),
        ]);
        let dsh_lines = lines(&[
            json!({"time": 1_000, "type": "turn/start", "data": {}}),
            json!({"time": 1_100, "type": "turn/end", "data": {}}),
            json!({"time": 5_000, "type": "turn/start", "data": {}}),
            json!({"time": 5_500, "type": "assistant/message", "data": {
                "usage": {"inputTokens": 10, "outputTokens": 2}}}),
            json!({"time": 6_000, "type": "turn/end", "data": {}}),
        ]);
        let omp_turns = omp(&omp_lines).unwrap().turns;
        let omp_failed_at = omp_turns[0].started_at + 100;
        for (mut turns, failed_at) in [
            (omp_turns, omp_failed_at),
            (dsh(&dsh_lines).unwrap().turns, 1_100),
        ] {
            assert_eq!(turns.len(), 2);
            assert!(
                !turns[0].failed,
                "the transcript says nothing of the failure"
            );
            mark_failed_ends(&mut turns, &[failed_at]);
            assert!(turns[0].failed && !turns[0].interrupted);
            assert!(turns[0].not_run.is_none());
            assert!(!turns[1].failed, "the next turn completed");
        }

        // A turn already graded keeps its reason; an end before any turn
        // marks nothing; a stopped turn the host saw fail reads failed.
        let mut turns = vec![
            TurnStat {
                started_at: 100,
                not_run: Some(codex_not_run(&json!({
                    "message": "429", "codex_error_info": "usage_limit_exceeded"
                }))),
                failed: true,
                ..TurnStat::default()
            },
            TurnStat {
                started_at: 200,
                interrupted: true,
                unfinished: true,
                ..TurnStat::default()
            },
        ];
        mark_failed_ends(&mut turns, &[50, 150, 250]);
        assert_eq!(
            turns[0].not_run.as_ref().map(|n| n.reason),
            Some(NotRunReason::Quota)
        );
        assert!(turns[1].failed && !turns[1].interrupted && !turns[1].unfinished);

        let record = crate::storage::Record(
            json!({ "id": "t", "failedTurnEnds": [5, "bad", 9] })
                .as_object()
                .unwrap()
                .clone(),
        );
        assert_eq!(failed_ends(&record), vec![5, 9]);
    }

    /// B1-7: a turn graded "not run" at a restart carries no product
    /// failure.
    #[test]
    fn restarts_clear_the_product_failure() {
        let mut turns = vec![TurnStat {
            started_at: 100,
            ended_at: None,
            product_failure: Some(ProductFailure {
                undone: true,
                check: None,
            }),
            ..TurnStat::default()
        }];
        mark_restarts(&mut turns, &[150]);
        assert_eq!(
            turns[0].not_run.as_ref().map(|n| n.reason),
            Some(NotRunReason::HostRestart)
        );
        assert_eq!(turns[0].product_failure, None);
    }
}
