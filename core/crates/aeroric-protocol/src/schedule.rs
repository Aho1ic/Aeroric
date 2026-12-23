//! A12 第一批 (2026-11-14): 定时任务. A rule opens a new session in a
//! project at set times with a set prompt; a shell pre-check (§3.8) can keep
//! the model asleep when there is nothing to do. The Mac host fires them;
//! a missed time is caught up once, the latest only.
//!
//! 2026-12-22 按事件触发: a rule with a [`Trigger`] fires on what happens in
//! its project instead of at a time. An older build does not know the field:
//! it reads such a rule as once at 0, which never comes due, so nothing that
//! would fire it there (a put-off run, a held one) is kept in the fields that
//! build knows — only in [`EventCursor`].

use serde::{Deserialize, Serialize};

pub const LIST_METHOD: &str = "schedule.list";
pub const SAVE_METHOD: &str = "schedule.save";
pub const DELETE_METHOD: &str = "schedule.delete";
pub const RUN_NOW_METHOD: &str = "schedule.runNow";
pub const RUNS_METHOD: &str = "schedule.runs";

/// Sessions one rule may open in a local day.
pub const DAILY_MAX: u32 = 24;
/// The pre-check's time limit, and how much of its output reaches the prompt.
pub const CHECK_TIMEOUT_MS: u64 = 30_000;
pub const CHECK_OUTPUT_CHARS: usize = 2000;
/// Runs kept per rule.
pub const RUNS_KEPT: usize = 50;
/// A run this late after its time is marked 补跑.
pub const CATCH_UP_AFTER_MS: u64 = 2 * 60 * 1000;
/// How often the host looks for due rules.
pub const TICK_MS: u64 = 30_000;
/// 配额感知调度 (2026-11-14): a quota reading older than this is not trusted;
/// the host reads the subscription again, and runs as usual when it can't.
pub const QUOTA_FRESH_MS: u64 = 15 * 60 * 1000;
/// A run put off by a used-up quota is caught up this long after the reset.
pub const QUOTA_RETRY_AFTER_MS: u64 = 60_000;

/// 2026-11-14 第二批: what a time does that comes due while the rule's last
/// session still runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WhenBusy {
    /// Skipped (the first batch's only way).
    #[default]
    Skip,
    /// Run once that session ends; one at most is held.
    After,
}

impl WhenBusy {
    pub fn is_skip(&self) -> bool {
        *self == WhenBusy::Skip
    }
}

/// 2026-11-14 活跃时段: a rule runs only between these local times, minutes
/// after midnight; an end before the start crosses midnight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveHours {
    pub start_minute: u32,
    pub end_minute: u32,
}

/// When a rule fires. Times of day are minutes after local midnight.
///
/// What a rule may ask for besides the default. Not 完全权限: nobody is
/// watching. Not `plan`: the host denies such a session every command it asks
/// about, so a check that runs anything would do nothing.
pub const PERMISSION_MODES: &[&str] = &["ask", "auto_edit"];

/// 2026-11-15 目检: fields are camelCase on the wire like everything else
/// (`atMs`, `fromMs`); before, only the variant names were, so the App's
/// once and every rules were refused. The old spellings still read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Repeat {
    Once {
        #[serde(alias = "at_ms")]
        at_ms: u64,
    },
    Daily {
        minute: u32,
    },
    /// `weekdays`: 1 is Monday … 7 is Sunday.
    Weekly {
        weekdays: Vec<u8>,
        minute: u32,
    },
    /// Every `hours`, counted from `from_ms`.
    Every {
        hours: u32,
        #[serde(alias = "from_ms")]
        from_ms: u64,
    },
}

/// What has to happen in a rule's project for it to fire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TriggerKind {
    /// 会话做完: a session's last turn ended normally and no other followed
    /// for a minute.
    SessionDone,
    /// 会话没跑成: its last turn did not run, and no automatic retry is coming.
    SessionFailed,
    /// 有新提交: the project's current branch moved forward.
    NewCommit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trigger {
    pub kind: TriggerKind,
}

/// A session that ended, as a rule's run names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventSession {
    pub task_id: String,
    pub title: String,
    /// 会话没跑成: why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// Commits a branch moved forward by.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitRange {
    pub branch: String,
    /// `None`: the branch had no commit before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub to: String,
    pub count: u32,
}

/// What fired a run: everything of one kind seen since the run before it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleEvent {
    pub kind: TriggerKind,
    /// The latest ones, oldest first; `more_sessions` counts the rest.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sessions: Vec<EventSession>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more_sessions: u32,
    /// One entry per branch, oldest first: a put-off run may cover several.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commits: Vec<CommitRange>,
}

/// A session's turn that ended: `ended_ms` is the record's `completedAt`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndedTurn {
    pub task_id: String,
    pub turn_ms: u64,
    /// The turn's own end in the transcript. An Agent whose background work
    /// reported goes on in the same turn, and ends it later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_end_ms: Option<u64>,
    pub ended_ms: u64,
}

/// Events whose run was put off; they merge into one catch-up.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PutOff {
    pub event: ScheduleEvent,
    /// `QuotaOut`, `OutsideHours`, `Limited`, or `Queued` (until the rule's
    /// last session ends).
    pub reason: RunOutcome,
    pub since_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_ms: Option<u64>,
}

/// How far a rule with a trigger has looked, kept so that a host restart
/// neither loses an event nor fires one twice. Made afresh by a save: what
/// happened before it does not count.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventCursor {
    /// Sessions that ended up to here were looked at; for commits, when the
    /// position below was taken.
    #[serde(default)]
    pub seen_ms: u64,
    /// Turns that ended before this do not count.
    #[serde(default)]
    pub since_ms: u64,
    /// Ends that may not be the last word: an automatic retry may follow, or
    /// the session still works in the background.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<EndedTurn>,
    /// The latest turns counted: reopening a session ends it anew without a
    /// new turn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub counted: Vec<EndedTurn>,
    /// The current branch and its commit (`None`: no commit on it yet).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// A rule's own session was at work: take the position afresh once it
    /// ends, without firing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rebase: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub put_off: Option<PutOff>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleRule {
    pub id: String,
    pub name: String,
    pub project_id: String,
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// 2026-11-22: a configuration of the project's session catalog (an
    /// Agent configuration is `agent-config:<id>`), checked as 交办 checks
    /// one; `agent` is its Agent. `None` runs the Agent's own source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration_id: Option<String>,
    pub prompt: String,
    /// 2026-12-22: the permission mode its sessions run in, one of
    /// [`PERMISSION_MODES`]; `None` is 每次询问.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    /// Once at 0 with a `trigger`.
    pub repeat: Repeat,
    /// 按事件触发: fires on this instead of at `repeat`'s times.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<Trigger>,
    /// Kept by the host for a rule with a `trigger`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub events: Option<EventCursor>,
    /// §3.8: a shell command run in the project first; exit 0 wakes the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    #[serde(default, skip_serializing_if = "WhenBusy::is_skip")]
    pub when_busy: WhenBusy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_hours: Option<ActiveHours>,
    /// E16 (2026-11-21): the JSON structure (a part of JSON Schema) the
    /// session's last reply must give its result in; a run whose result
    /// does not fit is failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_schema: Option<serde_json::Value>,
    pub enabled: bool,
    #[serde(default)]
    pub created_ms: u64,
    #[serde(default)]
    pub updated_ms: u64,
    /// The last due time handled (fired, skipped or caught up).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_due_ms: Option<u64>,
    /// 配额感知调度: the quota was used up at `last_due_ms`; it is caught up
    /// once at this time (just after the reset). Cleared by a save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_retry_ms: Option<u64>,
    /// 活跃时段: a time outside the hours is caught up once at this time
    /// (the hours' next start). Cleared by a save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours_retry_ms: Option<u64>,
    /// [`WhenBusy::After`]: a time came due while the last session ran; it
    /// runs once that session ends. Cleared by a save.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub busy_pending: bool,
    /// Set by the host on reads: when it fires next (a rule with a trigger:
    /// when a put-off run is caught up).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunOutcome {
    /// A session was opened.
    Started,
    /// The pre-check did not pass: no model was woken.
    CheckFailed,
    /// The rule's last session was still running.
    Busy,
    /// The last session was still running; this runs once it ends
    /// ([`WhenBusy::After`]).
    Queued,
    /// Outside the rule's active hours: put off to `retry_ms`.
    OutsideHours,
    /// The day's `DAILY_MAX` was reached (events are put off to `retry_ms`,
    /// the next day).
    Limited,
    /// 配额感知调度: the Codex subscription was used up; put off to
    /// `retry_ms` (a manual run is not put off).
    QuotaOut,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleRun {
    pub id: String,
    pub rule_id: String,
    /// The time it was due (the moment 立即运行 was asked, for a manual run).
    pub due_ms: u64,
    pub at_ms: u64,
    pub outcome: RunOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// The pre-check's output, or why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Fired late (the host was off or asleep): 补跑.
    #[serde(default)]
    pub catch_up: bool,
    /// 立即运行.
    #[serde(default)]
    pub manual: bool,
    /// 按事件触发: what fired it; none for a manual run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<ScheduleEvent>,
    /// [`RunOutcome::QuotaOut`] or [`RunOutcome::OutsideHours`]: when it is
    /// caught up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_ms: Option<u64>,
    /// E16: the session was asked for a structured result; it is judged
    /// once the session ends — `result` when it fits, `result_error`
    /// (the run failed) when it does not or never came.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub result_expected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-11-15 目检: the App sends `atMs` / `fromMs`; files saved before
    /// with `at_ms` / `from_ms` still read.
    #[test]
    fn repeat_fields_are_camel_case_and_old_files_still_read() {
        let every = Repeat::Every {
            hours: 2,
            from_ms: 7,
        };
        let json = serde_json::to_value(&every).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"kind": "every", "hours": 2, "fromMs": 7})
        );
        let from_app: Repeat =
            serde_json::from_value(serde_json::json!({"kind": "once", "atMs": 9})).unwrap();
        assert_eq!(from_app, Repeat::Once { at_ms: 9 });
        let old: Repeat =
            serde_json::from_value(serde_json::json!({"kind": "every", "hours": 2, "from_ms": 7}))
                .unwrap();
        assert_eq!(old, every);
    }

    /// 2026-12-22: a rule saved before triggers reads as it was; one with a
    /// trigger reads in a build without the field as once at 0, never due.
    #[test]
    fn a_trigger_is_optional_and_harmless_to_an_older_build() {
        let old = serde_json::json!({
            "id": "s1", "name": "早报", "projectId": "p1", "agent": "codex", "prompt": "看看",
            "repeat": {"kind": "daily", "minute": 540}, "enabled": true, "lastDueMs": 5
        });
        let mut rule: ScheduleRule = serde_json::from_value(old).unwrap();
        assert_eq!((rule.trigger, rule.events.clone()), (None, None));
        let plain = serde_json::to_value(&rule).unwrap();
        assert!(plain.get("trigger").is_none() && plain.get("events").is_none());

        rule.repeat = Repeat::Once { at_ms: 0 };
        rule.trigger = Some(Trigger {
            kind: TriggerKind::SessionDone,
        });
        rule.events = Some(EventCursor {
            seen_ms: 9,
            put_off: Some(PutOff {
                event: ScheduleEvent {
                    kind: TriggerKind::SessionDone,
                    sessions: vec![EventSession {
                        task_id: "t1".into(),
                        title: "修登录".into(),
                        why: None,
                    }],
                    more_sessions: 0,
                    commits: Vec::new(),
                },
                reason: RunOutcome::QuotaOut,
                since_ms: 8,
                retry_ms: Some(10),
            }),
            ..EventCursor::default()
        });
        let wire = serde_json::to_value(&rule).unwrap();
        assert_eq!(wire["trigger"], serde_json::json!({"kind": "sessionDone"}));
        assert_eq!(
            wire["repeat"],
            serde_json::json!({"kind": "once", "atMs": 0})
        );
        assert_eq!(
            wire["events"]["putOff"]["event"]["sessions"][0],
            serde_json::json!({"taskId": "t1", "title": "修登录"})
        );
        for known in ["quotaRetryMs", "hoursRetryMs", "busyPending"] {
            assert!(
                wire.get(known).is_none(),
                "{known} would fire it in an older build"
            );
        }
        assert_eq!(serde_json::from_value::<ScheduleRule>(wire).unwrap(), rule);
    }
}
