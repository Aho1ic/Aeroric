//! M4 (2026-12-04): `attention.list` — 有事要你决定, the same list for the
//! Mac and the phone: approvals and questions the open sessions asked,
//! delegations whose criteria wait for 通过 / 未通过, and review loops that
//! stopped for the user (or hold findings until they send them).

use std::sync::Arc;

use aeroric_protocol::attention::{self as wire, AttentionItem, AttentionKind};
use aeroric_protocol::delegation::DelegationCard;
use aeroric_protocol::envelope::{Frame, Request};
use aeroric_protocol::review::{ReviewCard, ReviewState};
use serde_json::json;

use super::{blocking, ok, Live};
use crate::dispatcher::ServiceSet;

pub(super) fn install(set: &mut ServiceSet, live: &Arc<Live>) {
    set.register(wire::LIST_METHOD, blocking(live, attention_list));
}

/// `attention.list {}`: `{items}`, approvals first (they hold an agent up),
/// then acceptances and reviews.
fn attention_list(live: &Live, request: &Request) -> Frame {
    ok(request, json!({ "items": items(live) }))
}

pub(super) fn items(live: &Live) -> Vec<AttentionItem> {
    let mut out = Vec::new();
    let mut drivers = live.executor.registry().all();
    drivers.sort_by(|a, b| a.0.cmp(&b.0));
    for (task_id, driver) in drivers {
        let state = driver.snapshot();
        // 浏览器操作 v1：宿主自己发起的审批卡一起列出。
        let pending = state
            .pending
            .into_iter()
            .chain(live.executor.host_approvals().of(&task_id));
        for pending in pending {
            out.push(AttentionItem {
                id: format!("approval:{task_id}:{}", pending.id),
                kind: AttentionKind::Approval,
                task_id: task_id.clone(),
                summary: pending.summary.clone(),
                at_ms: 0,
                request_id: Some(pending.id),
                delegation: None,
                review: None,
            });
        }
        for question in state.questions {
            out.push(AttentionItem {
                id: format!("question:{task_id}:{}", question.id),
                kind: AttentionKind::Question,
                task_id: task_id.clone(),
                summary: question.title.clone(),
                at_ms: 0,
                request_id: Some(question.id),
                delegation: None,
                review: None,
            });
        }
    }
    for card in live.executor.delegations().awaiting_acceptance() {
        out.push(acceptance(card));
    }
    for (task_id, card) in live.executor.reviews().waiting() {
        out.push(review(task_id, card));
    }
    out
}

fn acceptance(card: DelegationCard) -> AttentionItem {
    let open = card.open_acceptance().count();
    AttentionItem {
        id: wire::acceptance_id(&card),
        kind: AttentionKind::Acceptance,
        task_id: card.parent_task_id.clone(),
        summary: format!("{} 做完了，{open} 条验收等你确认", who(&card)),
        at_ms: card.finished_ms.unwrap_or(card.created_ms),
        request_id: None,
        delegation: Some(card),
        review: None,
    }
}

/// The role, else the start of the instruction.
fn who(card: &DelegationCard) -> String {
    if let Some(role) = card.role_name.as_deref().filter(|r| !r.is_empty()) {
        return format!("委派「{role}」");
    }
    let first: String = card
        .contract
        .instruction
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .chars()
        .take(20)
        .collect();
    if first.is_empty() {
        "委派".to_string()
    } else {
        format!("委派「{first}」")
    }
}

fn review(task_id: String, card: ReviewCard) -> AttentionItem {
    let why = match card.state {
        ReviewState::WaitingSend => "审查意见等你发给写代码的会话",
        ReviewState::Escalated => "审查停下来等你决定",
        _ => "审查结束，写代码的会话拒绝了阻断问题",
    };
    AttentionItem {
        id: wire::review_id(&task_id, &card),
        kind: AttentionKind::Review,
        task_id,
        summary: format!("第 {} 轮 · {why}", card.round),
        at_ms: 0,
        request_id: None,
        delegation: None,
        review: Some(card),
    }
}
