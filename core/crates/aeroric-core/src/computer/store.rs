//! `<data>/computer/computer.db`：项目开关、按项目保存的 App 授权（总是 / 拒绝）、回执；
//! 关键帧放 `<data>/computer/frames/<taskId>/`，能力清单放 `<data>/computer/manifests/`。
//! “本任务允许”和“允许一次”不落盘，由宿主随工作区放在内存里（[`TaskApps`]）。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use aeroric_protocol::computer::{
    AppGrant, GrantScope, ProjectComputer, Receipt, FRAME_RETENTION_DAYS,
};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("桌面操作数据库出错：{0}")]
    Sql(#[from] rusqlite::Error),
    #[error("桌面操作数据目录出错：{0}")]
    Io(#[from] std::io::Error),
    #[error("数据格式不对：{0}")]
    Json(#[from] serde_json::Error),
}

/// 光标浮层（Agent 动作时在目标窗口上画的光标，owner 2026-12-05 决定默认留着）全机一个开关：
/// 关掉时 `<root>/no-overlay` 这个文件存在。宿主每次启动 driver 时读它，改了下一次启动生效。
pub const NO_OVERLAY_FILE: &str = "no-overlay";

pub fn overlay_on(root: &Path) -> bool {
    !root.join(NO_OVERLAY_FILE).exists()
}

pub struct ComputerStore {
    root: PathBuf,
    conn: Mutex<Connection>,
}

fn scope_str(scope: GrantScope) -> &'static str {
    match scope {
        GrantScope::Once => "once",
        GrantScope::Task => "task",
        GrantScope::Always => "always",
        GrantScope::Deny => "deny",
    }
}

fn scope_of(s: &str) -> Option<GrantScope> {
    match s {
        "once" => Some(GrantScope::Once),
        "task" => Some(GrantScope::Task),
        "always" => Some(GrantScope::Always),
        "deny" => Some(GrantScope::Deny),
        _ => None,
    }
}

/// 文件名片段只留字母数字和 `-_`。
fn safe(part: &str) -> String {
    part.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}

impl ComputerStore {
    /// `root` 一般是 `<data>/computer`。
    pub fn open(root: &Path) -> Result<Self, StoreError> {
        std::fs::create_dir_all(root.join("frames"))?;
        std::fs::create_dir_all(root.join("manifests"))?;
        let conn = Connection::open(root.join("computer.db"))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS projects(
                project_id TEXT PRIMARY KEY, enabled INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS grants(
                project_id TEXT NOT NULL, bundle_id TEXT NOT NULL, name TEXT NOT NULL,
                scope TEXT NOT NULL, decided_by TEXT NOT NULL, at_ms INTEGER NOT NULL,
                PRIMARY KEY(project_id, bundle_id));
             CREATE TABLE IF NOT EXISTS receipts(
                id TEXT PRIMARY KEY, task_id TEXT NOT NULL, at_ms INTEGER NOT NULL, body TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS receipts_task ON receipts(task_id, at_ms);",
        )?;
        Ok(Self {
            root: root.to_path_buf(),
            conn: Mutex::new(conn),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 一个任务的能力清单文件（宿主每次启动 driver 前重写）。
    pub fn manifest_path(&self, task_id: &str, foreground: bool) -> PathBuf {
        self.root.join("manifests").join(format!(
            "{}{}.yaml",
            safe(task_id),
            if foreground { "-foreground" } else { "" }
        ))
    }

    pub fn overlay(&self) -> bool {
        overlay_on(&self.root)
    }

    pub fn set_overlay(&self, on: bool) -> Result<(), StoreError> {
        let marker = self.root.join(NO_OVERLAY_FILE);
        if on {
            match std::fs::remove_file(&marker) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        } else {
            std::fs::write(&marker, b"")?;
        }
        Ok(())
    }

    // ── 项目开关和授权 ──

    /// 全机默认（2026-12-08），和浏览器一样：id 为空的一行，没设过就是开。
    pub const DEFAULT_PROJECT: &'static str = "";

    pub fn settings(&self, project_id: &str) -> Result<ProjectComputer, StoreError> {
        let conn = self.conn.lock();
        let switch = |id: &str| {
            conn.query_row(
                "SELECT enabled FROM projects WHERE project_id = ?1",
                params![id],
                |r| r.get::<_, i64>(0),
            )
            .optional()
        };
        let enabled = match switch(project_id)? {
            Some(own) => own,
            None => switch(Self::DEFAULT_PROJECT)?.unwrap_or(1),
        };
        let mut stmt = conn.prepare(
            "SELECT bundle_id, name, scope, decided_by, at_ms FROM grants WHERE project_id = ?1 ORDER BY at_ms",
        )?;
        let grants = stmt
            .query_map(params![project_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })?
            .filter_map(Result::ok)
            .filter_map(|(bundle_id, name, scope, decided_by, at_ms)| {
                Some(AppGrant {
                    bundle_id,
                    name,
                    scope: scope_of(&scope)?,
                    decided_by,
                    at_ms: at_ms as u64,
                })
            })
            .collect();
        Ok(ProjectComputer {
            enabled: enabled != 0,
            grants,
        })
    }

    pub fn set_enabled(
        &self,
        project_id: &str,
        enabled: bool,
    ) -> Result<ProjectComputer, StoreError> {
        self.conn.lock().execute(
            "INSERT INTO projects(project_id, enabled) VALUES(?1, ?2)
             ON CONFLICT(project_id) DO UPDATE SET enabled = excluded.enabled",
            params![project_id, enabled as i64],
        )?;
        self.settings(project_id)
    }

    pub fn saved_grant(
        &self,
        project_id: &str,
        bundle_id: &str,
    ) -> Result<Option<GrantScope>, StoreError> {
        let scope: Option<String> = self
            .conn
            .lock()
            .query_row(
                "SELECT scope FROM grants WHERE project_id = ?1 AND bundle_id = ?2",
                params![project_id, bundle_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(scope.as_deref().and_then(scope_of))
    }

    /// 只保存“总是”和“拒绝”；其余作用域不落盘。
    pub fn save_grant(&self, project_id: &str, grant: &AppGrant) -> Result<(), StoreError> {
        if !matches!(grant.scope, GrantScope::Always | GrantScope::Deny) {
            return Ok(());
        }
        self.conn.lock().execute(
            "INSERT INTO grants(project_id, bundle_id, name, scope, decided_by, at_ms) VALUES(?1,?2,?3,?4,?5,?6)
             ON CONFLICT(project_id, bundle_id) DO UPDATE SET name = excluded.name, scope = excluded.scope,
               decided_by = excluded.decided_by, at_ms = excluded.at_ms",
            params![
                project_id,
                grant.bundle_id,
                grant.name,
                scope_str(grant.scope),
                grant.decided_by,
                grant.at_ms as i64
            ],
        )?;
        Ok(())
    }

    pub fn revoke_grant(&self, project_id: &str, bundle_id: &str) -> Result<bool, StoreError> {
        let n = self.conn.lock().execute(
            "DELETE FROM grants WHERE project_id = ?1 AND bundle_id = ?2",
            params![project_id, bundle_id],
        )?;
        Ok(n > 0)
    }

    /// 项目里“总是允许”的 App（启动 driver 时先放进清单）。
    pub fn always_apps(&self, project_id: &str) -> Result<Vec<String>, StoreError> {
        Ok(self
            .settings(project_id)?
            .grants
            .into_iter()
            .filter(|g| g.scope == GrantScope::Always)
            .map(|g| g.bundle_id)
            .collect())
    }

    // ── 回执和关键帧 ──

    pub fn put_receipt(&self, receipt: &Receipt) -> Result<(), StoreError> {
        self.conn.lock().execute(
            "INSERT INTO receipts(id, task_id, at_ms, body) VALUES(?1,?2,?3,?4)
             ON CONFLICT(id) DO UPDATE SET body = excluded.body",
            params![
                receipt.id,
                receipt.task_id,
                receipt.at_ms as i64,
                serde_json::to_string(receipt)?
            ],
        )?;
        Ok(())
    }

    pub fn receipt(&self, id: &str) -> Result<Option<Receipt>, StoreError> {
        let body: Option<String> = self
            .conn
            .lock()
            .query_row(
                "SELECT body FROM receipts WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(body.and_then(|b| serde_json::from_str(&b).ok()))
    }

    /// 最近的在前，最多 `limit` 条。
    pub fn receipts(&self, task_id: &str, limit: usize) -> Result<Vec<Receipt>, StoreError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT body FROM receipts WHERE task_id = ?1 ORDER BY at_ms DESC, rowid DESC LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![task_id, limit as i64], |r| r.get::<_, String>(0))?
            .filter_map(Result::ok)
            .filter_map(|b| serde_json::from_str(&b).ok())
            .collect();
        Ok(rows)
    }

    fn frame_path(&self, task_id: &str, receipt_id: &str, after: bool) -> PathBuf {
        self.root.join("frames").join(safe(task_id)).join(format!(
            "{}-{}.jpg",
            safe(receipt_id),
            if after { "after" } else { "before" }
        ))
    }

    pub fn write_frame(
        &self,
        task_id: &str,
        receipt_id: &str,
        after: bool,
        jpeg: &[u8],
    ) -> Result<(), StoreError> {
        let path = self.frame_path(task_id, receipt_id, after);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, jpeg)?;
        Ok(())
    }

    pub fn read_frame(&self, task_id: &str, receipt_id: &str, after: bool) -> Option<Vec<u8>> {
        std::fs::read(self.frame_path(task_id, receipt_id, after)).ok()
    }

    /// 删掉一个任务的全部关键帧，回执里的标记一并清掉。
    pub fn delete_frames(&self, task_id: &str) -> Result<usize, StoreError> {
        let dir = self.root.join("frames").join(safe(task_id));
        let n = std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0);
        if dir.exists() {
            std::fs::remove_dir_all(&dir)?;
        }
        for mut r in self.receipts(task_id, usize::MAX >> 1)? {
            if r.frame_before || r.frame_after {
                r.frame_before = false;
                r.frame_after = false;
                self.put_receipt(&r)?;
            }
        }
        Ok(n)
    }

    /// 存储维护：删掉超过保留期的关键帧（30 天）。回执本身留着。
    pub fn prune_frames(&self, now_ms: u64) -> Result<usize, StoreError> {
        let cutoff = now_ms.saturating_sub(FRAME_RETENTION_DAYS * 24 * 60 * 60 * 1000);
        let old: Vec<String> = {
            let conn = self.conn.lock();
            let mut stmt = conn.prepare("SELECT body FROM receipts WHERE at_ms < ?1")?;
            let rows = stmt
                .query_map(params![cutoff as i64], |r| r.get::<_, String>(0))?
                .filter_map(Result::ok)
                .collect();
            rows
        };
        let mut removed = 0;
        for body in old {
            let Ok(mut r) = serde_json::from_str::<Receipt>(&body) else {
                continue;
            };
            if !(r.frame_before || r.frame_after) {
                continue;
            }
            for after in [false, true] {
                if std::fs::remove_file(self.frame_path(&r.task_id, &r.id, after)).is_ok() {
                    removed += 1;
                }
            }
            r.frame_before = false;
            r.frame_after = false;
            self.put_receipt(&r)?;
        }
        Ok(removed)
    }
}

/// “本任务允许”和用掉一次就失效的“允许一次”，按 bundle id。
#[derive(Default)]
pub struct TaskApps {
    task: HashSet<String>,
    once: HashSet<String>,
}

/// 一次操作某个 App 的授权结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    /// 放行，带依据（写进回执）。
    Allowed(String),
    Denied(String),
    /// 要问用户。
    Ask,
}

impl TaskApps {
    pub fn grant(&mut self, bundle_id: &str, scope: GrantScope) {
        match scope {
            GrantScope::Task => {
                self.task.insert(bundle_id.into());
            }
            GrantScope::Once => {
                self.once.insert(bundle_id.into());
            }
            GrantScope::Always | GrantScope::Deny => {}
        }
    }

    /// 先看硬拒，再看项目保存的（拒绝优先），再看本任务的，再看一次性的（用掉即删）。
    pub fn decide(&mut self, saved: Option<GrantScope>, bundle_id: &str, name: &str) -> Access {
        if let Some(why) = super::rules::hard_denied(bundle_id) {
            return Access::Denied(format!("{name}（{why}）不能由 Agent 操作"));
        }
        match saved {
            Some(GrantScope::Deny) => return Access::Denied(format!("项目设置里拒绝了 {name}")),
            Some(GrantScope::Always) => return Access::Allowed(format!("总是允许操作 {name}")),
            _ => {}
        }
        if self.task.contains(bundle_id) {
            return Access::Allowed(format!("本任务允许操作 {name}"));
        }
        if self.once.remove(bundle_id) {
            return Access::Allowed(format!("允许一次操作 {name}"));
        }
        Access::Ask
    }

    /// 本任务已经放行的 App（写进常规清单）。“允许一次”的也算，用完后下次重启 driver 时去掉。
    pub fn granted(&self) -> Vec<String> {
        let mut v: Vec<String> = self.task.iter().chain(self.once.iter()).cloned().collect();
        v.sort();
        v.dedup();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aeroric_protocol::computer::{ParamSummary, ReceiptLayer};

    fn tmp() -> (PathBuf, ComputerStore) {
        let dir =
            std::env::temp_dir().join(format!("aeroric-computer-store-{}", uuid::Uuid::new_v4()));
        let s = ComputerStore::open(&dir).unwrap();
        (dir, s)
    }

    fn grant(bundle: &str, scope: GrantScope) -> AppGrant {
        AppGrant {
            bundle_id: bundle.into(),
            name: "文本编辑".into(),
            scope,
            decided_by: "mac".into(),
            at_ms: 1,
        }
    }

    #[test]
    fn projects_follow_the_machine_default_and_only_always_or_deny_are_saved() {
        let (dir, s) = tmp();
        assert!(s.settings("p").unwrap().enabled, "on unless turned off");
        s.set_enabled(ComputerStore::DEFAULT_PROJECT, false)
            .unwrap();
        assert!(!s.settings("p").unwrap().enabled);
        assert!(s.set_enabled("p", true).unwrap().enabled);
        s.save_grant("p", &grant("com.apple.TextEdit", GrantScope::Always))
            .unwrap();
        s.save_grant("p", &grant("com.apple.Notes", GrantScope::Task))
            .unwrap();
        s.save_grant("p", &grant("com.apple.Mail", GrantScope::Deny))
            .unwrap();
        let g = s.settings("p").unwrap().grants;
        assert_eq!(g.len(), 2);
        assert_eq!(
            s.saved_grant("p", "com.apple.Mail").unwrap(),
            Some(GrantScope::Deny)
        );
        assert_eq!(
            s.always_apps("p").unwrap(),
            vec!["com.apple.TextEdit".to_string()]
        );
        assert!(s.revoke_grant("p", "com.apple.TextEdit").unwrap());
        assert!(s.always_apps("p").unwrap().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn task_grants_follow_the_four_answers_and_hard_deny_wins() {
        let mut t = TaskApps::default();
        assert_eq!(
            t.decide(None, "com.apple.TextEdit", "文本编辑"),
            Access::Ask
        );
        t.grant("com.apple.TextEdit", GrantScope::Once);
        assert!(matches!(
            t.decide(None, "com.apple.TextEdit", "文本编辑"),
            Access::Allowed(_)
        ));
        assert_eq!(
            t.decide(None, "com.apple.TextEdit", "文本编辑"),
            Access::Ask
        );
        t.grant("com.apple.TextEdit", GrantScope::Task);
        assert!(matches!(
            t.decide(None, "com.apple.TextEdit", "文本编辑"),
            Access::Allowed(_)
        ));
        assert!(matches!(
            t.decide(Some(GrantScope::Deny), "com.apple.TextEdit", "文本编辑"),
            Access::Denied(_)
        ));
        assert!(matches!(
            t.decide(Some(GrantScope::Always), "com.apple.Notes", "备忘录"),
            Access::Allowed(_)
        ));
        t.grant("com.apple.Terminal", GrantScope::Task);
        assert!(matches!(
            t.decide(Some(GrantScope::Always), "com.apple.Terminal", "终端"),
            Access::Denied(_)
        ));
        assert_eq!(
            t.granted(),
            vec![
                "com.apple.Terminal".to_string(),
                "com.apple.TextEdit".to_string()
            ]
        );
    }

    #[test]
    fn the_overlay_is_on_until_switched_off_and_back() {
        let (dir, s) = tmp();
        assert!(s.overlay());
        s.set_overlay(false).unwrap();
        assert!(!s.overlay());
        assert!(!overlay_on(s.root()));
        s.set_overlay(false).unwrap();
        s.set_overlay(true).unwrap();
        s.set_overlay(true).unwrap();
        assert!(s.overlay());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn frames_are_kept_thirty_days_and_deletable_per_task() {
        let (dir, s) = tmp();
        let now: u64 = 100 * 24 * 60 * 60 * 1000;
        let mk = |id: &str, at_ms: u64| Receipt {
            id: id.into(),
            task_id: "t".into(),
            generation: 1,
            action: "commit".into(),
            host: "com.apple.TextEdit".into(),
            target: Some("文档 · AXButton 发送".into()),
            commit_class: None,
            params: ParamSummary::default(),
            layer: ReceiptLayer::Confirmed,
            basis: "用户批准".into(),
            approval: None,
            frame_before: true,
            frame_after: true,
            at_ms,
        };
        for (id, at) in [("old", now - 31 * 24 * 60 * 60 * 1000), ("new", now - 1000)] {
            s.put_receipt(&mk(id, at)).unwrap();
            s.write_frame("t", id, false, b"jpg").unwrap();
            s.write_frame("t", id, true, b"jpg").unwrap();
        }
        assert_eq!(s.prune_frames(now).unwrap(), 2);
        assert!(s.read_frame("t", "old", true).is_none());
        assert!(s.read_frame("t", "new", true).is_some());
        assert!(!s.receipt("old").unwrap().unwrap().frame_after);
        assert_eq!(s.delete_frames("t").unwrap(), 2);
        assert!(!s.receipt("new").unwrap().unwrap().frame_before);
        assert!(s
            .manifest_path("t/../x", true)
            .ends_with("tx-foreground.yaml"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
