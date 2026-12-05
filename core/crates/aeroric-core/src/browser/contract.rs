//! 一个任务的浏览器工作区：控制者、控制代次、当前快照和它的 ref。
//!
//! 不变量（spike 报告结论 3）：
//! - ref 只在发出它的那份快照里有效；任何一次动作、接管或交回之后，旧快照作废；
//! - ref 绑定节点（`backend_node_id`），执行前宿主再核对节点还在、角色和名字没变；
//! - 用户控制时，Agent 的动作一律拒绝。

use std::collections::HashMap;

use aeroric_protocol::browser::{ActKind, CommitClass, Controller, Workspace};

/// 快照里一个 ref 指向的节点。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundRef {
    pub backend_node_id: i64,
    pub role: String,
    pub name: String,
    /// 在第几个 iframe 里；主文档为空。
    pub frame: Option<u32>,
    /// R1 认出的对外动作类别。
    pub commit: Option<CommitClass>,
    /// 输入框的 type（`password` 要脱敏）。
    pub field_type: Option<String>,
    /// 输入框在表单里：在它上面按回车会提交表单，按这个类别走 commit。
    pub enter_commit: Option<CommitClass>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActError {
    /// 用户在控制，Agent 不能动。
    UserControls,
    /// 快照不是最新的那份（做过动作、页面换了、接管过）。
    StaleSnapshot,
    /// 快照里没有这个 ref。
    UnknownRef(String),
    /// 普通点击落在对外动作控件上，要改用 commit。
    NeedsCommit(CommitClass),
    /// 页面上的节点已经不是快照里那个（宿主核对后报的）。
    NodeChanged,
}

impl ActError {
    pub fn message(&self) -> String {
        match self {
            Self::UserControls => "用户正在操作浏览器，等用户交还后再继续".into(),
            Self::StaleSnapshot => {
                "这份快照已经过期（之后做过动作，或者有人接管过）；请先 browser_observe 取新快照"
                    .into()
            }
            Self::UnknownRef(r) => format!("快照里没有 {r}；请先 browser_observe 取新快照"),
            Self::NeedsCommit(c) => format!(
                "这是“{}”类的对外动作控件，普通点击不能执行；请用 action: \"commit\"，会请用户批准",
                c.label()
            ),
            Self::NodeChanged => {
                "页面上这个元素已经变了（被替换或者删掉）；请先 browser_observe 取新快照".into()
            }
        }
    }
}

struct SnapshotBinding {
    id: String,
    refs: HashMap<String, BoundRef>,
}

pub struct Contract {
    workspace: Workspace,
    snapshot: Option<SnapshotBinding>,
    snapshots: u64,
}

impl Contract {
    pub fn new(task_id: &str, project_id: &str) -> Self {
        Self {
            workspace: Workspace {
                task_id: task_id.into(),
                project_id: project_id.into(),
                controller: Controller::Agent,
                generation: 1,
                url: String::new(),
                title: String::new(),
                running: false,
                user_requested: None,
            },
            snapshot: None,
            snapshots: 0,
        }
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    pub fn workspace_mut(&mut self) -> &mut Workspace {
        &mut self.workspace
    }

    pub fn generation(&self) -> u64 {
        self.workspace.generation
    }

    pub fn controller(&self) -> Controller {
        self.workspace.controller
    }

    /// 用户接管：代次加一，快照作废，Agent 的请求清掉。
    pub fn take_over(&mut self) -> u64 {
        self.workspace.controller = Controller::User;
        self.workspace.user_requested = None;
        self.bump()
    }

    /// 交还 Agent：代次再加一，用户操作期间的快照（如果有）作废。
    pub fn hand_back(&mut self) -> u64 {
        self.workspace.controller = Controller::Agent;
        self.bump()
    }

    fn bump(&mut self) -> u64 {
        self.workspace.generation += 1;
        self.snapshot = None;
        self.workspace.generation
    }

    /// 记下一份新快照，返回它的 id。ref 从 `e1` 起编号，由调用方给出。
    pub fn record_snapshot(&mut self, refs: HashMap<String, BoundRef>) -> String {
        self.snapshots += 1;
        let id = format!("s{}g{}", self.snapshots, self.workspace.generation);
        self.snapshot = Some(SnapshotBinding {
            id: id.clone(),
            refs,
        });
        id
    }

    pub fn snapshot_id(&self) -> Option<&str> {
        self.snapshot.as_ref().map(|s| s.id.as_str())
    }

    /// Agent 要对 `reference` 做 `kind`：核对控制者、快照、ref 和 R1。
    pub fn resolve(
        &self,
        snapshot_id: &str,
        reference: &str,
        kind: ActKind,
    ) -> Result<BoundRef, ActError> {
        if self.workspace.controller == Controller::User {
            return Err(ActError::UserControls);
        }
        let Some(snapshot) = self.snapshot.as_ref().filter(|s| s.id == snapshot_id) else {
            return Err(ActError::StaleSnapshot);
        };
        let bound = snapshot
            .refs
            .get(reference.trim_start_matches('@'))
            .ok_or_else(|| ActError::UnknownRef(reference.into()))?;
        if let (ActKind::Click, Some(class)) = (kind, bound.commit) {
            return Err(ActError::NeedsCommit(class));
        }
        Ok(bound.clone())
    }

    /// 按键：在对外动作控件上按键，或者在表单输入框里按回车，都要走 commit。
    pub fn press_needs_commit(bound: &BoundRef, key: &str) -> Option<CommitClass> {
        let enter = matches!(key, "Enter" | "Return" | "NumpadEnter");
        match (bound.commit, bound.enter_commit) {
            (Some(class), _) if enter || key == " " || key == "Space" => Some(class),
            (_, Some(class)) if enter => Some(class),
            _ => None,
        }
    }

    /// 一次动作发出去之后调用：旧快照的 ref 全部失效。
    pub fn after_action(&mut self) {
        self.snapshot = None;
    }

    /// 这个代次还是当前代次吗（在途动作回来时核对）。
    pub fn current(&self, generation: u64) -> bool {
        self.workspace.generation == generation
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refs() -> HashMap<String, BoundRef> {
        let mut m = HashMap::new();
        m.insert(
            "e1".into(),
            BoundRef {
                backend_node_id: 11,
                role: "button".into(),
                name: "继续".into(),
                frame: None,
                commit: None,
                field_type: None,
                enter_commit: None,
            },
        );
        m.insert(
            "e2".into(),
            BoundRef {
                backend_node_id: 12,
                role: "button".into(),
                name: "提交".into(),
                frame: None,
                commit: Some(CommitClass::Submit),
                field_type: None,
                enter_commit: None,
            },
        );
        m
    }

    #[test]
    fn refs_die_after_any_action() {
        let mut c = Contract::new("t", "p");
        let s = c.record_snapshot(refs());
        assert_eq!(
            c.resolve(&s, "e1", ActKind::Click).unwrap().backend_node_id,
            11
        );
        c.after_action();
        assert_eq!(
            c.resolve(&s, "e1", ActKind::Click),
            Err(ActError::StaleSnapshot)
        );
    }

    #[test]
    fn an_older_snapshot_is_stale() {
        let mut c = Contract::new("t", "p");
        let old = c.record_snapshot(refs());
        let new = c.record_snapshot(refs());
        assert_ne!(old, new);
        assert_eq!(
            c.resolve(&old, "e1", ActKind::Click),
            Err(ActError::StaleSnapshot)
        );
        assert!(c.resolve(&new, "@e1", ActKind::Click).is_ok());
        assert_eq!(
            c.resolve(&new, "e9", ActKind::Click),
            Err(ActError::UnknownRef("e9".into()))
        );
    }

    #[test]
    fn take_over_blocks_the_agent_and_bumps_generation() {
        let mut c = Contract::new("t", "p");
        let s = c.record_snapshot(refs());
        let g0 = c.generation();
        let g1 = c.take_over();
        assert_eq!(g1, g0 + 1);
        assert!(!c.current(g0));
        assert_eq!(
            c.resolve(&s, "e1", ActKind::Click),
            Err(ActError::UserControls)
        );
        let g2 = c.hand_back();
        assert_eq!(g2, g1 + 1);
        // 接管前的快照不能再用
        assert_eq!(
            c.resolve(&s, "e1", ActKind::Click),
            Err(ActError::StaleSnapshot)
        );
    }

    #[test]
    fn a_plain_click_on_a_commit_control_is_refused() {
        let mut c = Contract::new("t", "p");
        let s = c.record_snapshot(refs());
        assert_eq!(
            c.resolve(&s, "e2", ActKind::Click),
            Err(ActError::NeedsCommit(CommitClass::Submit))
        );
        assert!(c.resolve(&s, "e2", ActKind::Commit).is_ok());
        assert!(ActError::NeedsCommit(CommitClass::Submit)
            .message()
            .contains("commit"));
    }

    #[test]
    fn enter_in_a_form_field_is_a_commit() {
        let field = BoundRef {
            backend_node_id: 3,
            role: "textbox".into(),
            name: "密码".into(),
            frame: None,
            commit: None,
            field_type: Some("password".into()),
            enter_commit: Some(CommitClass::Login),
        };
        assert_eq!(
            Contract::press_needs_commit(&field, "Enter"),
            Some(CommitClass::Login)
        );
        assert_eq!(Contract::press_needs_commit(&field, "a"), None);
        let button = BoundRef {
            commit: Some(CommitClass::Send),
            enter_commit: None,
            ..field
        };
        assert_eq!(
            Contract::press_needs_commit(&button, " "),
            Some(CommitClass::Send)
        );
    }
}
