//! 浏览器操作 v1（笔记 `2026-12-04-browser-use-v1` 不变量 4）：宿主自己发起的
//! 审批。和 Harness 的审批卡同一种 `PermissionRequest`，同一个更新流，所以
//! Mac、手机、“有事要你决定”都不用另认一种卡片；区别只在回答交给谁：id 带
//! 某个前缀的，交给登记了这个前缀的宿主服务，不交给 driver。

use std::collections::HashMap;
use std::sync::Arc;

use aeroric_protocol::session_live::{PendingPermission, SessionUpdateKind};
use parking_lot::Mutex;

use super::Decision;

/// 回答宿主审批的一方（浏览器服务）。`by` 是 `mac` 或 `phone`。
pub trait HostResponder: Send + Sync {
    fn respond(
        &self,
        task_id: &str,
        request_id: &str,
        decision: &Decision,
        by: &str,
    ) -> Result<(), String>;
}

#[derive(Default)]
pub struct HostApprovals {
    pending: Mutex<HashMap<String, Vec<PendingPermission>>>,
    responders: Mutex<Vec<(String, Arc<dyn HostResponder>)>>,
}

impl HostApprovals {
    pub fn register(&self, prefix: &str, responder: Arc<dyn HostResponder>) {
        self.responders.lock().push((prefix.to_string(), responder));
    }

    pub(super) fn add(&self, task_id: &str, pending: PendingPermission) {
        let mut all = self.pending.lock();
        let list = all.entry(task_id.to_string()).or_default();
        list.retain(|p| p.id != pending.id);
        list.push(pending);
    }

    /// 拿走一条（回答了、撤回了）；没有就是 `None`。
    pub(super) fn take(&self, task_id: &str, request_id: &str) -> Option<PendingPermission> {
        let mut all = self.pending.lock();
        let list = all.get_mut(task_id)?;
        let at = list.iter().position(|p| p.id == request_id)?;
        let taken = list.remove(at);
        if list.is_empty() {
            all.remove(task_id);
        }
        Some(taken)
    }

    pub fn of(&self, task_id: &str) -> Vec<PendingPermission> {
        self.pending
            .lock()
            .get(task_id)
            .cloned()
            .unwrap_or_default()
    }

    pub fn has(&self, task_id: &str, request_id: &str) -> bool {
        self.pending
            .lock()
            .get(task_id)
            .is_some_and(|l| l.iter().any(|p| p.id == request_id))
    }

    pub fn responder(&self, request_id: &str) -> Option<Arc<dyn HostResponder>> {
        self.responders
            .lock()
            .iter()
            .find(|(prefix, _)| request_id.starts_with(prefix.as_str()))
            .map(|(_, r)| Arc::clone(r))
    }
}

/// 发出去的更新：审批卡。
pub(super) fn request_kind(p: &PendingPermission) -> SessionUpdateKind {
    SessionUpdateKind::PermissionRequest {
        id: p.id.clone(),
        tool_call_id: p.tool_call_id.clone(),
        kind: p.kind.clone(),
        summary: p.summary.clone(),
        options: p.options.clone(),
        subagent: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Yes;
    impl HostResponder for Yes {
        fn respond(&self, _: &str, _: &str, _: &Decision, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    fn pending(id: &str) -> PendingPermission {
        PendingPermission {
            id: id.into(),
            kind: "browser.commit".into(),
            summary: "提交表单".into(),
            tool_call_id: None,
            options: vec!["allowOnce".into(), "deny".into()],
            subagent: None,
        }
    }

    #[test]
    fn pending_is_kept_per_task_and_taken_once() {
        let a = HostApprovals::default();
        a.add("t", pending("aeroric-browser:1"));
        a.add("t", pending("aeroric-browser:1"));
        a.add("t", pending("aeroric-browser:2"));
        assert_eq!(a.of("t").len(), 2);
        assert!(a.has("t", "aeroric-browser:2"));
        assert!(a.take("t", "aeroric-browser:2").is_some());
        assert!(a.take("t", "aeroric-browser:2").is_none());
        assert!(a.of("other").is_empty());
    }

    #[test]
    fn responders_are_found_by_prefix() {
        let a = HostApprovals::default();
        a.register("aeroric-browser:", Arc::new(Yes));
        assert!(a.responder("aeroric-browser:x").is_some());
        assert!(a.responder("7").is_none());
    }
}
