//! M4 (2026-12-04): 有事要你决定 — what waits on the user across sessions,
//! worked out on the host so the Mac and the phone list the same things
//! (backlog §2.2: business truth lives in core). Three kinds for now: an
//! approval or question a session asked, a delegation whose criteria wait
//! for the user's 通过 / 未通过, and a review loop that stopped for them.
//! The Mac's other 需要我处理 rows stay in the App for now.

use serde::{Deserialize, Serialize};

/// `attention.list {}` → `{items}`, oldest first.
pub const LIST_METHOD: &str = "attention.list";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AttentionKind {
    /// A permission request waits for an answer (`task.respond`).
    Approval,
    /// A question card waits for an answer.
    Question,
    /// A delegation reported and a criterion waits for 通过 / 未通过
    /// (`checkpoint.setObligation` on the child).
    Acceptance,
    /// A review loop stopped for the user, or holds findings until they
    /// send them.
    Review,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttentionItem {
    /// Stable while the same thing waits: it changes when it is a new
    /// thing (another request, another round) — a push goes once per id.
    pub id: String,
    pub kind: AttentionKind,
    /// The session it is about (an acceptance's: the parent's; its card
    /// names the child).
    pub task_id: String,
    /// One line for a list.
    pub summary: String,
    /// When it was first known to wait, when known; 0 otherwise.
    #[serde(default)]
    pub at_ms: u64,
    /// Approval / question: the request id to answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation: Option<crate::delegation::DelegationCard>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<crate::review::ReviewCard>,
}

/// An acceptance's id: the delegation and the criteria still open, so a
/// criterion that goes stale again later is a new thing to decide.
pub fn acceptance_id(card: &crate::delegation::DelegationCard) -> String {
    let open: Vec<&str> = card.open_acceptance().map(|a| a.id.as_str()).collect();
    format!("acceptance:{}:{}", card.delegation_id, open.join("+"))
}

/// A review's id: the loop and its round.
pub fn review_id(task_id: &str, card: &crate::review::ReviewCard) -> String {
    format!("review:{task_id}:{}:{}", card.review_id, card.round)
}

/// M4: the host log's event when something new waits on the user (once
/// per [`AttentionItem::id`]); the phone reads its list again and a push
/// says 有事要你决定.
pub const DECISION_EVENT: &str = "decision-needed";
