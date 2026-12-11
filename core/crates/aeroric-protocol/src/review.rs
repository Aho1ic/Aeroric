//! B4-1 review loop (2026-10-30): another agent reviews a turn's changes in
//! isolation and read-only; its findings go back to the session that wrote
//! them, which answers each one (frontier-roadmap §5.2 form A, Q-B1–Q-B7).
//!
//! One loop is a [`ReviewCard`]; every step of it appends a `review` session
//! update with the same `reviewId`, and a client shows only the latest.

use serde::{Deserialize, Serialize};

pub const GET_METHOD: &str = "review.get";
pub const SET_METHOD: &str = "review.set";
pub const REQUEST_METHOD: &str = "review.request";
pub const SEND_METHOD: &str = "review.send";
pub const RETRY_METHOD: &str = "review.retry";
pub const REVIEWERS_METHOD: &str = "review.reviewers";
pub const ATTENTION_METHOD: &str = "review.attention";
pub const RULES_METHOD: &str = "review.rules";
pub const FACT_CHECK_EVAL_METHOD: &str = "review.factCheckEval";
/// The task record field holding its [`ReviewSettings`]: written by
/// `review.set`, and by `task.run` when the new-session page asked for a
/// review loop (目检 1204a).
pub const SETTINGS_FIELD: &str = "reviewLoop";

/// Rounds per loop; past this the loop stops and asks the user (P17).
pub const MAX_ROUNDS: u32 = 3;
/// A finding's text beyond this is cut.
pub const MAX_TEXT_CHARS: usize = 600;
/// The reviewer's raw answer kept when it held no readable verdict.
pub const MAX_RAW_CHARS: usize = 4000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReviewState {
    /// The reviewer is working on this round.
    #[default]
    Reviewing,
    /// Findings are in, held back until the user sends them (paused).
    WaitingSend,
    /// Findings were sent; waiting for the writer's answers.
    WaitingCoder,
    /// No blocking finding.
    Passed,
    /// Over without a pass: every blocker rejected, or nothing adopted.
    Settled,
    /// Needs the user: an "ask" answer, or past [`MAX_ROUNDS`].
    Escalated,
    /// The host restarted mid-round.
    Interrupted,
    /// The reviewer could not be started or gave no readable verdict.
    Failed,
}

impl ReviewState {
    pub fn is_open(self) -> bool {
        matches!(
            self,
            Self::Reviewing | Self::WaitingSend | Self::WaitingCoder
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Blocker,
    Major,
    #[default]
    Minor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    Adopt,
    Reject,
    Ask,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub id: String,
    pub severity: Severity,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
    /// The writer's answer, once it gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// E2 (2026-11-19): the code the finding is about, as the reviewer
    /// quoted it; it finds the right line again when the number drifts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    /// E2: `bug` `security` `performance` `maintainability` `test` `style`
    /// `documentation` `other`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// E2: the line the reviewer wrote, when its snippet sits elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_from: Option<u64>,
    /// E2: the snippet is nowhere in the file: the place is the reviewer's
    /// word alone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unlocated: bool,
    /// E2: how many findings saying the same were folded into this one.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub merged: u32,
    /// E3 (2026-11-19): the id of the previous round's finding this one
    /// says again. From round 2 on, a finding without it is new.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeats: Option<String>,
    /// E4 (2026-11-19): the review rule the finding says was broken, one of
    /// those the round's prompt carried.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewCard {
    pub review_id: String,
    pub round: u32,
    pub state: ReviewState,
    /// The turn this round reviews.
    pub turn_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer_task_id: Option<String>,
    /// "Claude Code · sonnet".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reviewer_label: String,
    /// No other family was available, so the reviewer is the writer's own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub same_family: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<Finding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The reviewer's answer when it held no readable verdict, or why the
    /// round failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
    /// E1: which of the round's changed files the reviewer accounted for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage: Option<ReviewCoverage>,
    /// E3: this round against the one before, from round 2 on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compare: Option<RoundCompare>,
    /// E2 (2026-11-26): the fact check of this round's findings, when the
    /// task turned it on and the round had a blocker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fact_check: Option<FactCheck>,
    /// 目检 1211e: which review of the task this loop is (1, 2, …). Every
    /// loop starts at round 1, so two loops of one task both read "第 1 轮";
    /// 0 for a loop saved before this was kept.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub sequence: u32,
}

/// E2 (2026-11-26): an analysis model checked the findings against the diff
/// before they went to the writer. Only a finding whose code is not in the
/// change, or that a line of the diff refutes word for word, is taken out;
/// the protected topics never are.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactCheck {
    pub state: FactCheckState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Taken out, each with its ground; not sent to the writer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filtered: Vec<FilteredFinding>,
    /// The model would have taken these out; a guard kept them.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub guarded: u32,
    /// Why the check did not run or failed (every finding was kept).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FactCheckState {
    #[default]
    Running,
    Done,
    /// Did not run, or its answer could not be read: every finding kept.
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilteredFinding {
    pub finding: Finding,
    pub ground: FilterGround,
    /// The diff line that refutes it, as quoted; or what was looked for.
    pub evidence: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FilterGround {
    /// The code it quotes is nowhere in the change.
    NotInDiff,
    /// A line of the diff says the opposite, word for word.
    Refuted,
}

/// E3 (2026-11-19): what became of the previous round's adopted findings
/// that this round did not raise again. A finding raised again carries
/// [`Finding::repeats`]; one the writer rejected and the reviewer let go is
/// in neither list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundCompare {
    pub previous_round: u32,
    /// Its file was reviewed this round, and the finding was not raised again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resolved: Vec<Finding>,
    /// Its file was not in front of the reviewer this round (the writer did
    /// not change it, or the reviewer skipped it): not counted as resolved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<Finding>,
}

/// E1 (2026-11-19): every changed file of a round ends one way. The round's
/// coverage is worked out from these alone, never from the verdict.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewCoverage {
    pub state: CoverageState,
    pub files: Vec<CoveredFile>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CoverageState {
    /// Every file in scope was reviewed or at least in front of the reviewer.
    Complete,
    /// Some were, some were skipped or never seen.
    Partial,
    /// None was: the verdict rests on nothing ("没有审查").
    #[default]
    Unreviewed,
    /// No changed file was in scope (all excluded).
    Empty,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoveredFile {
    pub path: String,
    pub state: FileCoverage,
    /// Why it was skipped or excluded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileCoverage {
    /// The reviewer said it reviewed it.
    Reviewed,
    /// The reviewer said it skipped it, with a reason.
    Skipped,
    /// The reviewer did not say, but the file was in its prompt or it
    /// opened it: seen, not vouched for.
    Seen,
    /// Neither said nor seen.
    Missed,
    /// Left out by the host (a secret, a binary); never sent.
    Excluded,
}

impl ReviewCard {
    /// Stopped for the user: escalated, or settled with a blocker the
    /// writer rejected.
    pub fn needs_user(&self) -> bool {
        self.state == ReviewState::Escalated
            || (self.state == ReviewState::Settled
                && self.findings.iter().any(|f| {
                    f.severity == Severity::Blocker && f.decision == Some(Decision::Reject)
                }))
    }

    /// M4: what 有事要你决定 lists — [`Self::needs_user`], or findings held
    /// until the user sends them.
    pub fn waits_on_user(&self) -> bool {
        self.needs_user() || self.state == ReviewState::WaitingSend
    }

    pub fn blockers(&self) -> impl Iterator<Item = &Finding> {
        self.findings
            .iter()
            .filter(|f| f.severity == Severity::Blocker)
    }
}

/// E4 (2026-11-19): a review rule. It applies to the changed files its
/// `paths` globs match; every matching rule applies, built-in and project
/// rules alike (OCR #1177), and says at which level a breach is reported
/// (OCR #96).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRule {
    pub id: String,
    pub source: RuleSource,
    /// Globs from the repository's top: `**` any directories, `*` and `?`
    /// within a name, `{a,b}` either. One without `/` matches the file name
    /// in any directory.
    pub paths: Vec<String>,
    pub severity: Severity,
    pub text: String,
    /// A built-in rule the project file turned off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RuleSource {
    Builtin,
    /// The project's rules file; a rule with a built-in's id replaces it.
    Project,
}

/// E4: the project rules file as it was read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RulesFileState {
    #[default]
    Missing,
    Loaded,
    /// Unreadable or not the expected shape; the built-in rules apply alone.
    Invalid,
    /// Not a local project: no file can be read.
    Unavailable,
}

/// `review.rules {taskId}`: the rules in force for a task's project.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRules {
    /// The rules file, from the repository's top.
    pub file: String,
    pub state: RulesFileState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub rules: Vec<ReviewRule>,
}

/// Who reviews: `"auto"` (another family when there is one) or a named agent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ReviewerChoice {
    #[default]
    Auto,
    Named {
        agent: String,
        agent_config_id: Option<String>,
        model: Option<String>,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NamedReviewer {
    agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent_config_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
}

impl Serialize for ReviewerChoice {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Auto => s.serialize_str("auto"),
            Self::Named {
                agent,
                agent_config_id,
                model,
            } => NamedReviewer {
                agent: agent.clone(),
                agent_config_id: agent_config_id.clone(),
                model: model.clone(),
            }
            .serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for ReviewerChoice {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        match serde_json::Value::deserialize(d)? {
            serde_json::Value::String(tag) if tag == "auto" => Ok(Self::Auto),
            value @ serde_json::Value::Object(_) => {
                let named: NamedReviewer =
                    serde_json::from_value(value).map_err(D::Error::custom)?;
                Ok(Self::Named {
                    agent: named.agent,
                    agent_config_id: named.agent_config_id,
                    model: named.model,
                })
            }
            _ => Err(D::Error::custom(
                "reviewer is \"auto\" or {agent, agentConfigId?, model?}",
            )),
        }
    }
}

/// A task's review settings (its record's `reviewLoop` field).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub reviewer: ReviewerChoice,
    /// Hold findings until the user sends them.
    #[serde(default)]
    pub paused: bool,
    /// E2 (2026-11-26): check blocking rounds' findings against the diff
    /// with the analysis model before they go to the writer. Off by default.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fact_check: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// M4 (2026-12-04): 有事要你决定 lists an escalated loop, one settled
    /// with a rejected blocker, and findings held for the user to send.
    #[test]
    fn a_review_waits_on_the_user_when_it_stopped_or_holds_findings() {
        let mut card = ReviewCard {
            review_id: "rv-1".into(),
            round: 2,
            state: ReviewState::Escalated,
            ..ReviewCard::default()
        };
        assert!(card.needs_user() && card.waits_on_user());
        card.state = ReviewState::WaitingSend;
        assert!(!card.needs_user() && card.waits_on_user());
        card.state = ReviewState::Settled;
        assert!(!card.waits_on_user());
        card.findings.push(Finding {
            id: "r1".into(),
            severity: Severity::Blocker,
            decision: Some(Decision::Reject),
            ..Finding::default()
        });
        assert!(card.waits_on_user());
        card.state = ReviewState::Passed;
        assert!(!card.waits_on_user());
        assert_eq!(
            crate::attention::review_id("task-1", &card),
            "review:task-1:rv-1:2"
        );
    }

    #[test]
    fn settings_read_auto_and_named_reviewers() {
        let auto: ReviewSettings = serde_json::from_value(json!({"enabled": true})).unwrap();
        assert_eq!(auto.reviewer, ReviewerChoice::Auto);
        assert_eq!(
            serde_json::to_value(&auto).unwrap(),
            json!({"enabled": true, "reviewer": "auto", "paused": false})
        );
        let named: ReviewSettings =
            serde_json::from_value(json!({"reviewer": {"agent": "claude", "model": "sonnet"}}))
                .unwrap();
        assert_eq!(
            named.reviewer,
            ReviewerChoice::Named {
                agent: "claude".into(),
                agent_config_id: None,
                model: Some("sonnet".into())
            }
        );
        assert!(serde_json::from_value::<ReviewSettings>(json!({"reviewer": "manual"})).is_err());
    }

    #[test]
    fn a_card_round_trips_with_only_what_it_has() {
        let card = ReviewCard {
            review_id: "rv-1".into(),
            round: 1,
            state: ReviewState::WaitingCoder,
            turn_id: "u1".into(),
            findings: vec![Finding {
                id: "r1".into(),
                severity: Severity::Blocker,
                text: "重试没有上限".into(),
                file: Some("src/client.rs".into()),
                line: Some(88),
                decision: Some(Decision::Adopt),
                reason: None,
                ..Finding::default()
            }],
            ..ReviewCard::default()
        };
        let value = serde_json::to_value(&card).unwrap();
        assert_eq!(value["state"], "waitingCoder");
        assert_eq!(value["findings"][0]["decision"], "adopt");
        assert!(value.get("raw").is_none());
        assert_eq!(serde_json::from_value::<ReviewCard>(value).unwrap(), card);
        assert_eq!(card.blockers().count(), 1);
    }
}
