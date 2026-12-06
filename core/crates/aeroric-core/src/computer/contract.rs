//! 桌面工作区：控制代次、当前快照和元素引用。
//!
//! 元素引用是 cua-driver 的 `element_token`（`<快照 id>:<行号>`）。只有最近一次观察的快照有效，
//! 任何一次动作之后、或者代次变了（用户接管、交回、置前），旧引用全部作废，要重新观察。

use aeroric_protocol::computer::{ComputerWorkspace, Controller, PauseReason};

/// 最近一次观察。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// cua-driver 给的快照 id（`s0000002a`）。
    pub id: String,
    pub pid: i64,
    pub window_id: u64,
    /// 读树时的树版本，动作带上它，树变了 driver 会拒。
    pub revision: Option<u64>,
    pub generation: u64,
    /// 这份快照里每一行的“角色 标题”，按行号查（R1 判断、回执里写目标用）。
    pub rows: std::collections::HashMap<u32, (String, String)>,
}

/// 解析出来、可以用的一个元素引用。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bound {
    pub token: String,
    pub row: u32,
    pub pid: i64,
    pub window_id: u64,
    pub revision: Option<u64>,
    pub ax_role: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActError {
    /// 还没观察过这个窗口。
    NoSnapshot,
    /// 引用写法不对。
    BadRef(String),
    /// 引用来自旧快照（之后做过动作，或者代次变了）。
    Stale,
    /// 快照里没有这一行。
    NoSuchRow(u32),
    /// 用户正在操作。
    UserControls,
}

impl ActError {
    pub fn message(&self) -> String {
        match self {
            Self::NoSnapshot => {
                "还没有观察这个窗口：先用 computer_observe 读一次，再用里面的元素引用。".into()
            }
            Self::BadRef(r) => {
                format!("元素引用 {r} 写法不对，应该是 computer_observe 给的 <快照>:<行号>。")
            }
            Self::Stale => {
                "这个元素引用来自旧快照（之后做过动作，或者用户接管过），请重新 computer_observe。"
                    .into()
            }
            Self::NoSuchRow(n) => format!("快照里没有第 {n} 行，请重新 computer_observe。"),
            Self::UserControls => "用户正在操作这个 App，等用户交还后再继续。".into(),
        }
    }
}

pub struct Contract {
    workspace: ComputerWorkspace,
    snapshot: Option<Snapshot>,
}

impl Contract {
    pub fn new(task_id: &str, project_id: &str) -> Self {
        Self {
            workspace: ComputerWorkspace {
                task_id: task_id.into(),
                project_id: project_id.into(),
                controller: Controller::Agent,
                generation: 1,
                bundle_id: None,
                app_name: None,
                window_title: None,
                running: false,
                paused: None,
                user_requested: None,
            },
            snapshot: None,
        }
    }

    pub fn workspace(&self) -> &ComputerWorkspace {
        &self.workspace
    }

    pub fn workspace_mut(&mut self) -> &mut ComputerWorkspace {
        &mut self.workspace
    }

    pub fn generation(&self) -> u64 {
        self.workspace.generation
    }

    pub fn current(&self, generation: u64) -> bool {
        self.workspace.generation == generation
    }

    pub fn set_paused(&mut self, reason: Option<PauseReason>) {
        self.workspace.paused = reason;
    }

    /// 用户接管、交回、置前执行过：代次加一，旧引用作废。
    pub fn bump(&mut self, controller: Controller) -> u64 {
        self.workspace.controller = controller;
        self.workspace.generation += 1;
        self.snapshot = None;
        self.workspace.generation
    }

    pub fn record_snapshot(&mut self, mut snapshot: Snapshot) {
        snapshot.generation = self.workspace.generation;
        self.snapshot = Some(snapshot);
    }

    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }

    /// 把 Agent 给的 `<快照>:<行号>` 解析成可以用的引用。
    pub fn resolve(&self, element: &str) -> Result<Bound, ActError> {
        if self.workspace.controller == Controller::User {
            return Err(ActError::UserControls);
        }
        let (snap_id, row) = element
            .rsplit_once(':')
            .ok_or_else(|| ActError::BadRef(element.into()))?;
        let row: u32 = row
            .trim()
            .parse()
            .map_err(|_| ActError::BadRef(element.into()))?;
        let snap = self.snapshot.as_ref().ok_or(ActError::NoSnapshot)?;
        if snap.id != snap_id.trim() || snap.generation != self.workspace.generation {
            return Err(ActError::Stale);
        }
        let (ax_role, title) = snap
            .rows
            .get(&row)
            .cloned()
            .ok_or(ActError::NoSuchRow(row))?;
        Ok(Bound {
            token: format!("{}:{row}", snap.id),
            row,
            pid: snap.pid,
            window_id: snap.window_id,
            revision: snap.revision,
            ax_role,
            title,
        })
    }

    /// 任何一次动作之后：旧快照作废。
    pub fn after_action(&mut self) {
        self.snapshot = None;
    }
}

/// 从 cua-driver 的树文本里抽出每一行的“角色 标题”：`- [17] AXButton "发送" [...]`。
/// 值里带换行时，后面的续行不是元素行，跳过。
pub fn rows_of(tree: &str) -> std::collections::HashMap<u32, (String, String)> {
    let mut out = std::collections::HashMap::new();
    for line in tree.lines() {
        let t = line.trim_start();
        let Some(rest) = t.strip_prefix("- [") else {
            continue;
        };
        let Some((num, rest)) = rest.split_once(']') else {
            continue;
        };
        let Ok(row) = num.parse::<u32>() else {
            continue;
        };
        let rest = rest.trim_start();
        let role: String = rest.chars().take_while(|c| !c.is_whitespace()).collect();
        let after_role = rest[role.len()..].trim_start();
        // 标题：先取引号里的，再取括号里的说明。
        let title = if let Some(q) = after_role.strip_prefix('"') {
            q.split('"').next().unwrap_or_default().to_string()
        } else if let Some(p) = after_role.strip_prefix('(') {
            p.split(')').next().unwrap_or_default().to_string()
        } else {
            String::new()
        };
        out.insert(row, (role, title));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(rows: &str) -> Snapshot {
        Snapshot {
            id: "s0000002a".into(),
            pid: 42,
            window_id: 7,
            revision: Some(99),
            generation: 0,
            rows: rows_of(rows),
        }
    }

    const TREE: &str = "- [0] AXWindow \"Messages\" [actions=[raise]]\n  - [5] AXButton \"发送\" [actions=[press]]\n  - [6] AXButton (删除) [id=Delete]\n  - [17] AXTextArea = \"line one\nline two\" [id=body]\n  - AXStaticText = \"counter=0\"";

    #[test]
    fn rows_come_from_element_lines_only() {
        let rows = rows_of(TREE);
        assert_eq!(rows.get(&5), Some(&("AXButton".into(), "发送".into())));
        assert_eq!(rows.get(&6), Some(&("AXButton".into(), "删除".into())));
        assert_eq!(rows.get(&17).map(|r| r.0.as_str()), Some("AXTextArea"));
        assert_eq!(rows.len(), 4);
    }

    #[test]
    fn refs_die_after_an_action_and_after_a_generation_bump() {
        let mut c = Contract::new("t", "p");
        assert_eq!(c.resolve("s0000002a:5"), Err(ActError::NoSnapshot));
        c.record_snapshot(snap(TREE));
        let b = c.resolve("s0000002a:5").unwrap();
        assert_eq!((b.pid, b.window_id, b.title.as_str()), (42, 7, "发送"));
        assert_eq!(c.resolve("s0000002a:8"), Err(ActError::NoSuchRow(8)));
        assert_eq!(c.resolve("s00000001:5"), Err(ActError::Stale));
        assert!(matches!(c.resolve("nonsense"), Err(ActError::BadRef(_))));
        c.after_action();
        assert_eq!(c.resolve("s0000002a:5"), Err(ActError::NoSnapshot));
        c.record_snapshot(snap(TREE));
        c.bump(Controller::User);
        assert_eq!(c.resolve("s0000002a:5"), Err(ActError::UserControls));
        c.bump(Controller::Agent);
        assert_eq!(c.resolve("s0000002a:5"), Err(ActError::NoSnapshot));
        assert_eq!(c.generation(), 3);
    }
}
