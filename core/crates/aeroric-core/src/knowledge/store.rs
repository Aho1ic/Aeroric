//! One project's `wiki.db`: whole pages as JSON, revisions only appended
//! (C2: except that forgotten memories are scrubbed out of them), issues, an
//! FTS5 index, and the Markdown projection beside it.

use std::path::{Path, PathBuf};

use aeroric_protocol::wiki::{
    RevisionReason, WikiHit, WikiIssue, WikiIssueKind, WikiPage, WikiPageKind, WikiRevision,
    SEARCH_LIMIT,
};
use rusqlite::{params, Connection, OptionalExtension};

use super::{render, WikiError};
use crate::notebook::rag::cjk;

pub(super) struct Store {
    conn: Connection,
    pages_dir: PathBuf,
}

impl Store {
    pub(super) fn open(dir: &Path) -> Result<Self, WikiError> {
        std::fs::create_dir_all(dir.join("pages"))
            .map_err(|e| WikiError::Unavailable(e.to_string()))?;
        let conn = Connection::open(dir.join("wiki.db"))?;
        conn.pragma_update(None, "journal_mode", "wal")?;
        conn.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS pages(slug TEXT PRIMARY KEY, body TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS revisions(slug TEXT NOT NULL, n INTEGER NOT NULL, body TEXT NOT NULL,
                PRIMARY KEY(slug, n));
             CREATE TABLE IF NOT EXISTS issues(id TEXT PRIMARY KEY, slug TEXT NOT NULL, body TEXT NOT NULL,
                open INTEGER NOT NULL, at_ms INTEGER NOT NULL);
             CREATE VIRTUAL TABLE IF NOT EXISTS pages_fts USING fts5(slug UNINDEXED, body, tokenize = '{}');
             CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS explanations(module_id TEXT PRIMARY KEY, body TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS explain_runs(at_ms INTEGER NOT NULL, auto INTEGER NOT NULL,
                body TEXT NOT NULL);",
            cjk::FTS_TOKENIZER
        ))?;
        Ok(Self {
            conn,
            pages_dir: dir.join("pages"),
        })
    }

    pub(super) fn page(&self, slug: &str) -> Result<Option<WikiPage>, WikiError> {
        let body: Option<String> = self
            .conn
            .query_row("SELECT body FROM pages WHERE slug = ?1", [slug], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(body.and_then(|b| serde_json::from_str(&b).ok()))
    }

    /// Index first, then the runbook, then decisions by category and title.
    pub(super) fn pages(&self) -> Result<Vec<WikiPage>, WikiError> {
        let mut statement = self.conn.prepare("SELECT body FROM pages")?;
        let mut pages: Vec<WikiPage> = statement
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?
            .iter()
            .filter_map(|b| serde_json::from_str(b).ok())
            .collect();
        let rank = |p: &WikiPage| match p.kind {
            WikiPageKind::Index => 0,
            WikiPageKind::Runbook => 1,
            WikiPageKind::Module => 2,
            WikiPageKind::Decision => 3,
        };
        pages.sort_by(|a, b| {
            (rank(a), a.category.clone(), a.title.clone()).cmp(&(
                rank(b),
                b.category.clone(),
                b.title.clone(),
            ))
        });
        Ok(pages)
    }

    /// Store a page as its next revision; the index and Markdown follow.
    /// A page that was removed and comes back (1202b: the runbook after its
    /// experiences were withdrawn and a new one confirmed) starts from 0
    /// while its old revisions stay, so the number goes on from the last one
    /// stored.
    pub(super) fn save(
        &mut self,
        mut page: WikiPage,
        reason: RevisionReason,
        now: u64,
    ) -> Result<WikiPage, WikiError> {
        let last: Option<u32> = self.conn.query_row(
            "SELECT MAX(n) FROM revisions WHERE slug = ?1",
            [&page.slug],
            |r| r.get(0),
        )?;
        page.revision = page.revision.max(last.unwrap_or(0)) + 1;
        page.updated_ms = now;
        let markdown = render(&page);
        let revision = WikiRevision {
            slug: page.slug.clone(),
            n: page.revision,
            reason,
            markdown: markdown.clone(),
            at_ms: now,
        };
        let body = serde_json::to_string(&page).map_err(|e| WikiError::Storage(e.to_string()))?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO pages(slug, body) VALUES (?1, ?2) ON CONFLICT(slug) DO UPDATE SET body = excluded.body",
            params![page.slug, body],
        )?;
        tx.execute(
            "INSERT INTO revisions(slug, n, body) VALUES (?1, ?2, ?3)",
            params![
                page.slug,
                page.revision,
                serde_json::to_string(&revision).unwrap_or_default()
            ],
        )?;
        tx.execute("DELETE FROM pages_fts WHERE slug = ?1", [&page.slug])?;
        tx.execute(
            "INSERT INTO pages_fts(slug, body) VALUES (?1, ?2)",
            params![page.slug, cjk::segment(&markdown)],
        )?;
        tx.commit()?;
        std::fs::write(self.pages_dir.join(format!("{}.md", page.slug)), markdown)
            .map_err(|e| WikiError::Storage(e.to_string()))?;
        Ok(page)
    }

    /// A page whose sources are gone; its revisions stay.
    /// R4-1: a page whose sources moved on (new file versions) while what it
    /// says did not: kept without a revision, so editing code does not
    /// grow the history.
    pub(super) fn refresh(&mut self, page: &WikiPage) -> Result<(), WikiError> {
        let body = serde_json::to_string(page).map_err(|e| WikiError::Storage(e.to_string()))?;
        self.conn.execute(
            "UPDATE pages SET body = ?2 WHERE slug = ?1",
            params![page.slug, body],
        )?;
        Ok(())
    }

    /// R4-2: the modules' generated duties and pitfalls, by module id.
    pub(super) fn explanations(
        &self,
    ) -> Result<std::collections::HashMap<String, super::explain::Explanation>, WikiError> {
        let mut statement = self.conn.prepare("SELECT body FROM explanations")?;
        let bodies = statement
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(bodies
            .iter()
            .filter_map(|b| serde_json::from_str::<super::explain::Explanation>(b).ok())
            .map(|e| (e.module_id.clone(), e))
            .collect())
    }

    pub(super) fn put_explanation(
        &self,
        explanation: &super::explain::Explanation,
    ) -> Result<(), WikiError> {
        let body =
            serde_json::to_string(explanation).map_err(|e| WikiError::Storage(e.to_string()))?;
        self.conn.execute(
            "INSERT INTO explanations(module_id, body) VALUES (?1, ?2)
             ON CONFLICT(module_id) DO UPDATE SET body = excluded.body",
            params![explanation.module_id, body],
        )?;
        Ok(())
    }

    pub(super) fn log_explain(&self, run: &super::explain::ExplainRun) -> Result<(), WikiError> {
        let body = serde_json::to_string(run).map_err(|e| WikiError::Storage(e.to_string()))?;
        self.conn.execute(
            "INSERT INTO explain_runs(at_ms, auto, body) VALUES (?1, ?2, ?3)",
            params![run.at_ms as i64, run.auto as i64, body],
        )?;
        Ok(())
    }

    /// Generations since `since_ms`.
    pub(super) fn explain_runs(
        &self,
        since_ms: u64,
    ) -> Result<Vec<super::explain::ExplainRun>, WikiError> {
        let mut statement = self
            .conn
            .prepare("SELECT body FROM explain_runs WHERE at_ms >= ?1 ORDER BY at_ms")?;
        let bodies = statement
            .query_map([since_ms as i64], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(bodies
            .iter()
            .filter_map(|b| serde_json::from_str(b).ok())
            .collect())
    }

    pub(super) fn remove(&mut self, slug: &str) -> Result<(), WikiError> {
        self.conn
            .execute("DELETE FROM pages WHERE slug = ?1", [slug])?;
        self.conn
            .execute("DELETE FROM pages_fts WHERE slug = ?1", [slug])?;
        let _ = std::fs::remove_file(self.pages_dir.join(format!("{slug}.md")));
        Ok(())
    }

    pub(super) fn revisions(&self, slug: &str) -> Result<Vec<WikiRevision>, WikiError> {
        let mut statement = self
            .conn
            .prepare("SELECT body FROM revisions WHERE slug = ?1 ORDER BY n DESC")?;
        let rows = statement
            .query_map([slug], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .iter()
            .filter_map(|b| serde_json::from_str(b).ok())
            .collect())
    }

    /// C2: the page's Markdown file written again when it is not what the
    /// page says (a save that failed after the database took it).
    pub(super) fn reproject(&self, page: &WikiPage) -> Result<(), WikiError> {
        let path = self.pages_dir.join(format!("{}.md", page.slug));
        let markdown = render(page);
        if std::fs::read_to_string(&path).ok().as_deref() != Some(markdown.as_str()) {
            std::fs::write(&path, markdown).map_err(|e| WikiError::Storage(e.to_string()))?;
        }
        Ok(())
    }

    /// C2: every revision of every page (removed pages' too) loses the
    /// sections whose heading `drop` says to; how many revisions changed.
    pub(super) fn scrub_revisions(&self, drop: &dyn Fn(&str) -> bool) -> Result<u32, WikiError> {
        let mut statement = self.conn.prepare("SELECT slug, n, body FROM revisions")?;
        let rows = statement
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut changed = 0;
        for (slug, n, body) in rows {
            let Ok(mut revision) = serde_json::from_str::<WikiRevision>(&body) else {
                continue;
            };
            let Some(markdown) = drop_sections(&revision.markdown, drop) else {
                continue;
            };
            revision.markdown = markdown;
            self.conn.execute(
                "UPDATE revisions SET body = ?3 WHERE slug = ?1 AND n = ?2",
                params![
                    slug,
                    n,
                    serde_json::to_string(&revision).unwrap_or_default()
                ],
            )?;
            changed += 1;
        }
        Ok(changed)
    }

    pub(super) fn put_issue(&self, issue: &WikiIssue) -> Result<(), WikiError> {
        self.conn.execute(
            "INSERT INTO issues(id, slug, body, open, at_ms) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET body = excluded.body, open = excluded.open",
            params![
                issue.id,
                issue.slug,
                serde_json::to_string(issue).unwrap_or_default(),
                issue.open as i64,
                issue.at_ms as i64
            ],
        )?;
        Ok(())
    }

    /// Open first, newest first.
    pub(super) fn issues(&self) -> Result<Vec<WikiIssue>, WikiError> {
        let mut statement = self
            .conn
            .prepare("SELECT body FROM issues ORDER BY open DESC, at_ms DESC")?;
        let rows = statement
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .iter()
            .filter_map(|b| serde_json::from_str(b).ok())
            .collect())
    }

    pub(super) fn open_issue_for(
        &self,
        slug: &str,
        kind: WikiIssueKind,
    ) -> Result<bool, WikiError> {
        Ok(self
            .issues()?
            .iter()
            .any(|i| i.open && i.slug == slug && i.kind == kind && i.block_key.is_none()))
    }

    pub(super) fn search(&self, query: &str) -> Result<Vec<WikiHit>, WikiError> {
        let Some(expr) = cjk::match_expression(query) else {
            return Ok(Vec::new());
        };
        let expr = expr.replace(" AND ", " OR ");
        let mut statement = self.conn.prepare(
            "SELECT slug FROM pages_fts WHERE pages_fts MATCH ?1 ORDER BY bm25(pages_fts) LIMIT ?2",
        )?;
        let slugs = statement
            .query_map(params![expr, SEARCH_LIMIT as i64], |r| {
                r.get::<_, String>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut hits = Vec::new();
        for slug in slugs {
            let Some(page) = self.page(&slug)? else {
                continue;
            };
            let text = render(&page);
            let line = text
                .lines()
                .find(|l| words.iter().any(|w| l.to_lowercase().contains(w)))
                .unwrap_or_else(|| text.lines().nth(2).unwrap_or(""));
            hits.push(WikiHit {
                slug,
                title: page.title,
                excerpt: line.chars().take(160).collect(),
            });
        }
        Ok(hits)
    }

    pub(super) fn fingerprint(&self) -> Result<Option<String>, WikiError> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'fingerprint'",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub(super) fn gaps(&self) -> Result<aeroric_protocol::wiki::WikiSourceGaps, WikiError> {
        let text: Option<String> = self
            .conn
            .query_row("SELECT value FROM meta WHERE key = 'gaps'", [], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(text
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default())
    }

    pub(super) fn set_gaps(
        &self,
        gaps: &aeroric_protocol::wiki::WikiSourceGaps,
    ) -> Result<(), WikiError> {
        self.conn.execute(
            "INSERT INTO meta(key, value) VALUES ('gaps', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [serde_json::to_string(gaps).unwrap_or_default()],
        )?;
        Ok(())
    }

    /// R4-3: whether agents get the Wiki tools on this project (default off).
    pub(super) fn agent_access(&self) -> Result<bool, WikiError> {
        let value: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'agentAccess'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(value.as_deref() == Some("on"))
    }

    pub(super) fn set_agent_access(&self, on: bool) -> Result<(), WikiError> {
        self.conn.execute(
            "INSERT INTO meta(key, value) VALUES ('agentAccess', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [if on { "on" } else { "off" }],
        )?;
        Ok(())
    }

    pub(super) fn set_fingerprint(&self, value: &str) -> Result<(), WikiError> {
        self.conn.execute(
            "INSERT INTO meta(key, value) VALUES ('fingerprint', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [value],
        )?;
        Ok(())
    }
}

/// C2: `markdown` without the `## ` sections whose heading `drop` says to
/// (each up to the next `## `); `None` when none was.
pub(super) fn drop_sections(markdown: &str, drop: &dyn Fn(&str) -> bool) -> Option<String> {
    let mut out = Vec::new();
    let mut skipping = false;
    let mut dropped = false;
    for line in markdown.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            skipping = drop(heading.trim());
            dropped |= skipping;
        } else if line.starts_with("# ") {
            skipping = false;
        }
        if !skipping {
            out.push(line);
        }
    }
    dropped.then(|| {
        let mut text = out.join("\n");
        text.push('\n');
        text
    })
}
