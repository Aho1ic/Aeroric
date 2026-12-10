//! `<data>/browser/browser.db`：项目开关和阻止清单、按项目保存的站点授权
//! （总是 / 拒绝）、回执；关键帧放 `<data>/browser/frames/<taskId>/`。
//! “本任务允许”和“允许一次”不落盘，由宿主随工作区放在内存里（[`TaskGrants`]）。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use aeroric_protocol::browser::{
    GrantKind, GrantScope, ProjectBrowser, Receipt, SiteGrant, FRAME_RETENTION_DAYS,
};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("浏览器数据库出错：{0}")]
    Sql(#[from] rusqlite::Error),
    #[error("浏览器数据目录出错：{0}")]
    Io(#[from] std::io::Error),
    #[error("数据格式不对：{0}")]
    Json(#[from] serde_json::Error),
}

pub struct BrowserStore {
    root: PathBuf,
    conn: Mutex<Connection>,
}

fn enc<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn dec<T: serde::de::DeserializeOwned>(s: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(s.into())).ok()
}

/// 安全的文件名片段：任务 id、回执 id 只留字母数字和 `-_`。
fn safe(part: &str) -> String {
    part.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}

impl BrowserStore {
    /// `root` 一般是 `<data>/browser`。
    pub fn open(root: &Path) -> Result<Self, StoreError> {
        std::fs::create_dir_all(root.join("frames"))?;
        let conn = Connection::open(root.join("browser.db"))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS projects(
                project_id TEXT PRIMARY KEY, enabled INTEGER NOT NULL, blocked_json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS grants(
                project_id TEXT NOT NULL, host TEXT NOT NULL, kind TEXT NOT NULL,
                scope TEXT NOT NULL, decided_by TEXT NOT NULL, at_ms INTEGER NOT NULL,
                PRIMARY KEY(project_id, host, kind));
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

    /// 项目的 profile 目录（按项目分，登录状态在里面）。
    pub fn profile_dir(&self, project_id: &str) -> PathBuf {
        self.root.join("profiles").join(safe(project_id))
    }

    // ── 项目设置 ──

    /// 全机默认（2026-12-08）：没单独设过的项目跟它走；它自己没设过就是开。
    /// 存成 id 为空的一行，设置页用空的 projectId 读写。
    pub const DEFAULT_PROJECT: &'static str = "";

    pub fn settings(&self, project_id: &str) -> Result<ProjectBrowser, StoreError> {
        let conn = self.conn.lock();
        let row: Option<(i64, String)> = conn
            .query_row(
                "SELECT enabled, blocked_json FROM projects WHERE project_id = ?1",
                params![project_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (enabled, blocked) = match row {
            Some(row) => row,
            None => (
                conn.query_row(
                    "SELECT enabled FROM projects WHERE project_id = ?1",
                    params![Self::DEFAULT_PROJECT],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or(1),
                "[]".into(),
            ),
        };
        let mut stmt = conn.prepare(
            "SELECT host, kind, scope, decided_by, at_ms FROM grants WHERE project_id = ?1 ORDER BY host, kind",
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
            .filter_map(|(host, kind, scope, by, at)| {
                Some(SiteGrant {
                    host,
                    kind: dec(&kind)?,
                    scope: dec(&scope)?,
                    decided_by: by,
                    at_ms: at as u64,
                })
            })
            .collect();
        Ok(ProjectBrowser {
            enabled: enabled != 0,
            blocked_hosts: serde_json::from_str(&blocked).unwrap_or_default(),
            grants,
        })
    }

    pub fn set_settings(
        &self,
        project_id: &str,
        enabled: Option<bool>,
        blocked_hosts: Option<Vec<String>>,
    ) -> Result<ProjectBrowser, StoreError> {
        let current = self.settings(project_id)?;
        let enabled = enabled.unwrap_or(current.enabled);
        let blocked: Vec<String> = blocked_hosts
            .unwrap_or(current.blocked_hosts)
            .into_iter()
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty())
            .collect();
        self.conn.lock().execute(
            "INSERT INTO projects(project_id, enabled, blocked_json) VALUES(?1, ?2, ?3)
             ON CONFLICT(project_id) DO UPDATE SET enabled = excluded.enabled, blocked_json = excluded.blocked_json",
            params![project_id, enabled as i64, serde_json::to_string(&blocked)?],
        )?;
        self.settings(project_id)
    }

    // ── 按项目保存的授权 ──

    pub fn saved_grant(
        &self,
        project_id: &str,
        host: &str,
        kind: GrantKind,
    ) -> Result<Option<GrantScope>, StoreError> {
        let scope: Option<String> = self
            .conn
            .lock()
            .query_row(
                "SELECT scope FROM grants WHERE project_id = ?1 AND host = ?2 AND kind = ?3",
                params![project_id, host, enc(&kind)],
                |r| r.get(0),
            )
            .optional()?;
        Ok(scope.and_then(|s| dec(&s)))
    }

    /// 只存“总是”和“拒绝”；其他作用域不落盘。
    pub fn save_grant(&self, project_id: &str, grant: &SiteGrant) -> Result<(), StoreError> {
        if !matches!(grant.scope, GrantScope::Always | GrantScope::Deny) {
            return Ok(());
        }
        self.conn.lock().execute(
            "INSERT INTO grants(project_id, host, kind, scope, decided_by, at_ms) VALUES(?1,?2,?3,?4,?5,?6)
             ON CONFLICT(project_id, host, kind) DO UPDATE SET scope = excluded.scope,
               decided_by = excluded.decided_by, at_ms = excluded.at_ms",
            params![
                project_id,
                grant.host,
                enc(&grant.kind),
                enc(&grant.scope),
                grant.decided_by,
                grant.at_ms as i64
            ],
        )?;
        Ok(())
    }

    pub fn revoke_grant(
        &self,
        project_id: &str,
        host: &str,
        kind: GrantKind,
    ) -> Result<bool, StoreError> {
        let n = self.conn.lock().execute(
            "DELETE FROM grants WHERE project_id = ?1 AND host = ?2 AND kind = ?3",
            params![project_id, host, enc(&kind)],
        )?;
        Ok(n > 0)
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

    /// 存储维护：删掉超过保留期的关键帧（Q-N5g，30 天）。回执本身留着。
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

/// “本任务允许”和用掉一次就失效的“允许一次”。
#[derive(Default)]
pub struct TaskGrants {
    task: HashSet<(String, GrantKind)>,
    once: HashSet<(String, GrantKind)>,
    /// 2026-12-09（目检 1209a V6 d）：“允许一次”的访问管到离开这个站点为止。
    /// 之前打开时就用掉了，Agent 再读同一页、等它加载又各弹一张卡，批准了
    /// 也读不到。
    visit: Option<String>,
}

/// 一次访问的授权结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    /// 放行，带依据（写进回执）。
    Allowed(String),
    Denied(String),
    /// 要问用户。
    Ask,
}

impl TaskGrants {
    pub fn grant(&mut self, host: &str, kind: GrantKind, scope: GrantScope) {
        match scope {
            GrantScope::Task => {
                self.task.insert((host.into(), kind));
            }
            GrantScope::Once => {
                self.once.insert((host.into(), kind));
            }
            GrantScope::Always | GrantScope::Deny => {}
        }
    }

    /// 先看项目保存的（拒绝优先），再看本任务的，再看一次性的（用掉即删）。
    pub fn decide(&mut self, saved: Option<GrantScope>, host: &str, kind: GrantKind) -> Access {
        let label = kind_label(kind);
        match saved {
            Some(GrantScope::Deny) => {
                return Access::Denied(format!("项目设置里拒绝了 {host} 的{label}"))
            }
            Some(GrantScope::Always) => {
                return Access::Allowed(format!("总是允许 {host} 的{label}"))
            }
            _ => {}
        }
        if kind == GrantKind::Access {
            if self.visit.as_deref() == Some(host) {
                return Access::Allowed(format!("这次访问 {host} 用户已允许"));
            }
            // 换了站点，上一次的访问就结束了。
            self.visit = None;
        }
        let key = (host.to_string(), kind);
        if self.task.contains(&key) {
            return Access::Allowed(format!("本任务允许 {host} 的{label}"));
        }
        if self.once.remove(&key) {
            if kind == GrantKind::Access {
                self.visit = Some(host.to_string());
            }
            return Access::Allowed(format!("允许一次 {host} 的{label}"));
        }
        Access::Ask
    }
}

pub fn kind_label(kind: GrantKind) -> &'static str {
    match kind {
        GrantKind::Access => "访问",
        GrantKind::Download => "下载",
        GrantKind::Upload => "上传",
        GrantKind::Script => "执行脚本",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aeroric_protocol::browser::{ParamSummary, ReceiptLayer};

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp() -> (Dir, BrowserStore) {
        let dir = std::env::temp_dir().join(format!("aeroric-browser-{}", uuid::Uuid::new_v4()));
        let store = BrowserStore::open(&dir.join("browser")).unwrap();
        (Dir(dir), store)
    }

    fn receipt(id: &str, at_ms: u64) -> Receipt {
        Receipt {
            id: id.into(),
            task_id: "t1".into(),
            generation: 1,
            action: "commit".into(),
            host: "example.com".into(),
            target: Some("button 提交".into()),
            commit_class: None,
            params: ParamSummary::default(),
            layer: ReceiptLayer::Confirmed,
            basis: "本任务允许".into(),
            approval: None,
            frame_before: true,
            frame_after: true,
            at_ms,
        }
    }

    #[test]
    fn settings_follow_the_machine_default_until_set_and_round_trip() {
        let (_d, s) = temp();
        assert!(s.settings("p").unwrap().enabled, "on unless turned off");
        s.set_settings(BrowserStore::DEFAULT_PROJECT, Some(false), None)
            .unwrap();
        assert!(!s.settings("p").unwrap().enabled);
        let set = s
            .set_settings("p", Some(true), Some(vec![" Bank.COM ".into(), "".into()]))
            .unwrap();
        assert!(set.enabled);
        assert_eq!(set.blocked_hosts, vec!["bank.com".to_string()]);
        // 只改开关，阻止清单不丢
        assert_eq!(
            s.set_settings("p", Some(false), None)
                .unwrap()
                .blocked_hosts,
            vec!["bank.com".to_string()]
        );
    }

    #[test]
    fn only_always_and_deny_are_saved() {
        let (_d, s) = temp();
        for scope in [GrantScope::Once, GrantScope::Task] {
            s.save_grant(
                "p",
                &SiteGrant {
                    host: "a.com".into(),
                    kind: GrantKind::Access,
                    scope,
                    decided_by: "mac".into(),
                    at_ms: 1,
                },
            )
            .unwrap();
        }
        assert_eq!(
            s.saved_grant("p", "a.com", GrantKind::Access).unwrap(),
            None
        );
        s.save_grant(
            "p",
            &SiteGrant {
                host: "a.com".into(),
                kind: GrantKind::Access,
                scope: GrantScope::Always,
                decided_by: "mac".into(),
                at_ms: 2,
            },
        )
        .unwrap();
        assert_eq!(
            s.saved_grant("p", "a.com", GrantKind::Access).unwrap(),
            Some(GrantScope::Always)
        );
        assert_eq!(
            s.saved_grant("other", "a.com", GrantKind::Access).unwrap(),
            None
        );
        assert_eq!(s.settings("p").unwrap().grants.len(), 1);
        assert!(s.revoke_grant("p", "a.com", GrantKind::Access).unwrap());
        assert_eq!(
            s.saved_grant("p", "a.com", GrantKind::Access).unwrap(),
            None
        );
    }

    #[test]
    fn task_grants_follow_the_four_scopes() {
        let mut g = TaskGrants::default();
        assert_eq!(g.decide(None, "a.com", GrantKind::Access), Access::Ask);
        g.grant("a.com", GrantKind::Access, GrantScope::Once);
        assert!(matches!(
            g.decide(None, "a.com", GrantKind::Access),
            Access::Allowed(_)
        ));
        assert!(
            matches!(
                g.decide(None, "a.com", GrantKind::Access),
                Access::Allowed(_)
            ),
            "reading the page it was allowed to open is the same visit"
        );
        assert_eq!(g.decide(None, "b.com", GrantKind::Access), Access::Ask);
        assert_eq!(
            g.decide(None, "a.com", GrantKind::Access),
            Access::Ask,
            "once is used up when the visit moves to another site"
        );
        g.grant("a.com", GrantKind::Access, GrantScope::Task);
        assert!(matches!(
            g.decide(None, "a.com", GrantKind::Access),
            Access::Allowed(_)
        ));
        assert!(matches!(
            g.decide(None, "a.com", GrantKind::Access),
            Access::Allowed(_)
        ));
        assert_eq!(
            g.decide(None, "a.com", GrantKind::Download),
            Access::Ask,
            "kinds are separate"
        );
        assert!(matches!(
            g.decide(Some(GrantScope::Deny), "a.com", GrantKind::Access),
            Access::Denied(_)
        ));
        assert!(matches!(
            g.decide(Some(GrantScope::Always), "b.com", GrantKind::Access),
            Access::Allowed(_)
        ));
    }

    #[test]
    fn receipts_and_frame_retention() {
        let (_d, s) = temp();
        let day = 24 * 60 * 60 * 1000;
        s.put_receipt(&receipt("old", 1_000)).unwrap();
        s.put_receipt(&receipt("new", 40 * day)).unwrap();
        for id in ["old", "new"] {
            s.write_frame("t1", id, false, b"jpg").unwrap();
            s.write_frame("t1", id, true, b"jpg").unwrap();
        }
        assert_eq!(s.receipts("t1", 10).unwrap()[0].id, "new");
        assert_eq!(s.prune_frames(40 * day).unwrap(), 2);
        assert!(s.read_frame("t1", "old", false).is_none());
        assert!(s.read_frame("t1", "new", true).is_some());
        assert!(!s.receipt("old").unwrap().unwrap().frame_before);
        s.delete_frames("t1").unwrap();
        assert!(s.read_frame("t1", "new", true).is_none());
        assert!(!s.receipt("new").unwrap().unwrap().frame_after);
    }

    #[test]
    fn ids_cannot_escape_the_frames_dir() {
        let (_d, s) = temp();
        s.write_frame("../../etc", "../x", false, b"j").unwrap();
        assert!(s
            .root()
            .join("frames")
            .join("etc")
            .join("x-before.jpg")
            .exists());
    }
}
