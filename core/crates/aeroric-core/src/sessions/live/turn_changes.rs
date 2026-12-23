//! A05: what the working tree changed during each turn, for any agent family.
//!
//! When a turn starts the session's repository is snapshotted to a tree
//! object through a *temporary copy* of its index (`git add -A` then
//! `git write-tree`): the real index, HEAD and working tree are never touched,
//! and copying the index keeps git's stat cache so unchanged files are not
//! re-hashed. When the turn ends a second snapshot is diffed against the
//! first and a `turnChanges` update is appended to the session's log. Git runs
//! on its own threads so streaming is never held up; a directory that is not
//! a git repository simply produces nothing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::auto_check::{AutoChecker, CheckTrigger, NOT_COMPARABLE, NO_FILE_CHANGES};
use super::update::{SessionUpdate, SessionUpdateKind, TurnEndReason, TurnFileChange};
use super::{now_ms, DriverRegistry, LiveStatusSink};
use crate::tasks::{ProtocolFamily, TaskStatus};

/// Files listed per turn; the totals still count every file.
pub const MAX_FILES: usize = 200;
/// A snapshot that takes longer than this is abandoned (huge untracked trees).
const GIT_TIMEOUT: Duration = Duration::from_secs(20);

type Snapshot = mpsc::Receiver<Option<Tree>>;

/// B4-1: what a turn changed, with the two tree ids it was diffed between
/// (`git diff <before> <after>` in `top` shows it).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnDiff {
    pub top: PathBuf,
    pub before: String,
    pub after: String,
    pub files: Vec<TurnFileChange>,
    pub additions: u64,
    pub deletions: u64,
}

/// B4-1: a watched turn's snapshot is done — `diff` is what it changed
/// (`None`: nothing, or not a repository), `checking` whether the project's
/// checks run on it next.
#[derive(Clone, Debug)]
pub struct TurnSettled {
    pub task_id: String,
    pub turn_id: String,
    pub reason: TurnEndReason,
    /// The agent's error when the turn failed, as `TurnEnded` carried it.
    pub error: Option<String>,
    pub diff: Option<TurnDiff>,
    pub checking: bool,
}

pub type TurnHook = Arc<dyn Fn(TurnSettled) + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Tree {
    top: PathBuf,
    id: String,
    /// R2-1: HEAD when the snapshot was taken (`None` before the first commit).
    head: Option<String>,
}

/// Wraps the host's sink: every call passes through unchanged; turn
/// boundaries additionally start or finish a snapshot.
pub struct TurnChangeTracker {
    inner: Arc<dyn LiveStatusSink>,
    registry: Arc<DriverRegistry>,
    /// task → (project, working directory).
    cwds: Mutex<HashMap<String, (String, PathBuf)>>,
    started: Mutex<HashMap<String, (Snapshot, u64)>>,
    /// R2-1: every turn that changed files, for accepting and undoing.
    pub ledger: Arc<super::turn_ledger::TurnLedger>,
    /// B6: the files each task delivered, a version per turn that changed one.
    pub artifacts: Arc<super::artifacts::ArtifactRegistry>,
    /// Runs the project's checks after a completed turn that changed files.
    pub checks: Arc<AutoChecker>,
    /// B4-1: told when each watched turn's snapshot is done.
    hook: Mutex<Option<TurnHook>>,
}

impl TurnChangeTracker {
    pub fn new(inner: Arc<dyn LiveStatusSink>, registry: Arc<DriverRegistry>) -> Arc<Self> {
        let checks = AutoChecker::new(
            Arc::clone(&inner),
            Arc::clone(&registry),
            crate::platform::login_shell_env().to_vec(),
            super::auto_check::CHECK_TIMEOUT,
        );
        let ledger: Arc<super::turn_ledger::TurnLedger> = Arc::default();
        checks.record_into(Arc::clone(&ledger));
        let artifacts = Arc::new(super::artifacts::ArtifactRegistry::new(Arc::clone(&ledger)));
        Arc::new(Self {
            inner,
            registry,
            cwds: Mutex::default(),
            started: Mutex::default(),
            checks,
            ledger,
            artifacts,
            hook: Mutex::new(None),
        })
    }

    pub fn set_hook(&self, hook: TurnHook) {
        *self.hook.lock() = Some(hook);
    }

    /// B6: the project `task_id` was watched under.
    pub fn project_of(&self, task_id: &str) -> Option<String> {
        self.cwds
            .lock()
            .get(task_id)
            .map(|(project, _)| project.clone())
    }

    /// B6: where `task_id`'s agent works, once its session started.
    pub fn cwd_of(&self, task_id: &str) -> Option<PathBuf> {
        self.cwds.lock().get(task_id).map(|(_, cwd)| cwd.clone())
    }

    /// Where `task_id`'s agent works; set when its session starts.
    pub fn watch(&self, task_id: &str, project_id: &str, cwd: &str) {
        self.cwds.lock().insert(
            task_id.to_string(),
            (project_id.to_string(), PathBuf::from(cwd)),
        );
    }

    fn turn_started(&self, task_id: &str) {
        self.checks.cancel(task_id);
        let Some((_, cwd)) = self.cwds.lock().get(task_id).cloned() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.started
            .lock()
            .insert(task_id.to_string(), (rx, now_ms()));
        std::thread::spawn(move || {
            let _ = tx.send(snapshot(&cwd));
        });
    }

    fn turn_ended(
        self: &Arc<Self>,
        task_id: &str,
        turn_id: &str,
        reason: TurnEndReason,
        error: Option<String>,
    ) {
        let Some((before, started_ms)) = self.started.lock().remove(task_id) else {
            return;
        };
        let watched = self.cwds.lock().get(task_id).cloned();
        let this = Arc::clone(self);
        let task_id = task_id.to_string();
        let turn_id = turn_id.to_string();
        std::thread::spawn(move || {
            let mut diff = None;
            let mut checking = false;
            // B2: whether there was a work tree to compare at all.
            let mut compared = false;
            let found = (|| {
                let before = before.recv_timeout(GIT_TIMEOUT).ok()??;
                let after = snapshot(&before.top)?;
                compared = true;
                let kind = changes(&before, &after, &turn_id)?;
                Some((before, after, kind))
            })();
            let changed = found.is_some();
            let mut revision = None;
            if let Some((before, after, kind)) = found {
                revision = Some(after.id.clone());
                if let SessionUpdateKind::TurnChanges {
                    files,
                    additions,
                    deletions,
                    ..
                } = &kind
                {
                    diff = Some(TurnDiff {
                        top: before.top.clone(),
                        before: before.id.clone(),
                        after: after.id.clone(),
                        files: files.clone(),
                        additions: *additions,
                        deletions: *deletions,
                    });
                    let record = aeroric_protocol::turn_ledger::TurnRecord {
                        turn_id: turn_id.clone(),
                        started_ms,
                        ended_ms: now_ms(),
                        top: before.top.to_string_lossy().to_string(),
                        before: before.id.clone(),
                        after: after.id.clone(),
                        head_before: before.head.clone(),
                        head_after: after.head.clone(),
                        files: files.clone(),
                        additions: *additions,
                        deletions: *deletions,
                        state: Default::default(),
                        undone_ms: None,
                        undo_group: None,
                        state_before_undo: None,
                        check: None,
                    };
                    this.ledger.record(&task_id, record.clone());
                    // B6: what it left on disk is a version, even when the
                    // turn was cut short.
                    this.artifacts.register(&task_id, &record);
                }
                if let Some(log) = this.registry.log(&task_id) {
                    let update = log.push(kind, now_ms());
                    this.inner.update(&update);
                }
            }
            // B2: a completed turn is checked whether or not it changed files;
            // without changes only the task's command checks run.
            if let (TurnEndReason::Completed, Some((project_id, cwd))) = (reason, watched) {
                let trigger = match (changed, revision) {
                    (true, Some(revision)) => CheckTrigger::FileChanges { revision },
                    _ if compared => CheckTrigger::CommandsOnly {
                        note: NO_FILE_CHANGES.into(),
                    },
                    _ => CheckTrigger::CommandsOnly {
                        note: NOT_COMPARABLE.into(),
                    },
                };
                checking = this
                    .checks
                    .start(&task_id, &project_id, &turn_id, &cwd, trigger);
            }
            let hook = this.hook.lock().clone();
            if let Some(hook) = hook {
                hook(TurnSettled {
                    task_id,
                    turn_id,
                    reason,
                    error,
                    diff,
                    checking,
                });
            }
        });
    }
}

/// Holds an `Arc<Self>` for the threads; the sink trait takes `&self`.
pub struct TrackingSink(pub Arc<TurnChangeTracker>);

impl LiveStatusSink for TrackingSink {
    fn status(
        &self,
        project_id: &str,
        task_id: &str,
        generation: u64,
        status: TaskStatus,
        reason: Option<String>,
    ) {
        self.0
            .inner
            .status(project_id, task_id, generation, status, reason);
    }

    fn session(
        &self,
        project_id: &str,
        task_id: &str,
        family: ProtocolFamily,
        agent: &str,
        session_id: &str,
        session_path: Option<&str>,
    ) {
        self.0
            .inner
            .session(project_id, task_id, family, agent, session_id, session_path);
    }

    fn update(&self, update: &SessionUpdate) {
        match &update.kind {
            SessionUpdateKind::TurnStarted { .. } => self.0.turn_started(&update.task_id),
            SessionUpdateKind::TurnEnded {
                turn_id,
                reason,
                error,
                ..
            } => self
                .0
                .turn_ended(&update.task_id, turn_id, *reason, error.clone()),
            _ => {}
        }
        self.0.inner.update(update);
    }
}

/// The repository's working tree as a tree id, or `None` when `cwd` is not in
/// a git repository or git fails.
fn snapshot(cwd: &Path) -> Option<Tree> {
    let top = PathBuf::from(git(cwd, &["rev-parse", "--show-toplevel"], None)?.trim());
    let real_index = git(&top, &["rev-parse", "--git-path", "index"], None)?;
    let real_index = top.join(real_index.trim());
    let scratch = tempfile_dir()?;
    let index = scratch.join("index");
    if real_index.is_file() {
        std::fs::copy(&real_index, &index).ok()?;
    }
    let result = (|| {
        git(&top, &["add", "-A", "--", "."], Some(&index))?;
        git(&top, &["write-tree"], Some(&index))
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    let head =
        git(&top, &["rev-parse", "--verify", "-q", "HEAD"], None).map(|h| h.trim().to_string());
    Some(Tree {
        top,
        id: result?.trim().to_string(),
        head,
    })
}

/// R2-1: `(top, tree id)` of the working tree as `git add -A` would see it.
pub(super) fn snapshot_tree(cwd: &Path) -> Option<(PathBuf, String)> {
    snapshot(cwd).map(|t| (t.top, t.id))
}

fn changes(before: &Tree, after: &Tree, turn_id: &str) -> Option<SessionUpdateKind> {
    if before.id == after.id {
        return None;
    }
    let raw = git(
        &before.top,
        &[
            "diff",
            "--numstat",
            "-z",
            "--no-renames",
            &before.id,
            &after.id,
        ],
        None,
    )?;
    let files = parse_numstat_z(&raw);
    if files.is_empty() {
        return None;
    }
    let additions = files.iter().filter_map(|f| f.additions).sum();
    let deletions = files.iter().filter_map(|f| f.deletions).sum();
    let truncated = files.len() > MAX_FILES;
    Some(SessionUpdateKind::TurnChanges {
        turn_id: turn_id.to_string(),
        files: files.into_iter().take(MAX_FILES).collect(),
        additions,
        deletions,
        truncated,
    })
}

/// `git diff --numstat -z`: `<add>\t<del>\t<path>\0` per file; binary files
/// report `-` for both counts.
pub fn parse_numstat_z(raw: &str) -> Vec<TurnFileChange> {
    raw.split('\0')
        .filter(|entry| !entry.is_empty())
        .filter_map(|entry| {
            let mut parts = entry.splitn(3, '\t');
            let additions = parts.next()?.parse().ok();
            let deletions = parts.next()?.parse().ok();
            let path = parts.next()?.to_string();
            Some(TurnFileChange {
                path,
                additions,
                deletions,
            })
        })
        .collect()
}

fn tempfile_dir() -> Option<PathBuf> {
    let dir = std::env::temp_dir().join(format!(
        "aeroric-turn-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// R2-1: a blob's raw bytes (`git cat-file blob`), binary-safe.
pub(super) fn git_bytes(cwd: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// Run git with a deadline; stdout on success.
pub(super) fn git(cwd: &Path, args: &[&str], index: Option<&Path>) -> Option<String> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(cwd)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        std::io::Read::read_to_string(&mut stdout, &mut out).ok()?;
        Some(out)
    });
    let deadline = Instant::now() + GIT_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let out = reader.join().ok()??;
                return status.success().then_some(out);
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    fn repo() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aeroric-turn-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        run(&dir, &["init", "-q"]);
        std::fs::write(dir.join("src/a.rs"), "one\ntwo\n").unwrap();
        std::fs::write(dir.join(".gitignore"), "target/\n").unwrap();
        run(&dir, &["add", "-A"]);
        run(&dir, &["commit", "-q", "-m", "init"]);
        dir
    }

    struct Quiet;
    impl LiveStatusSink for Quiet {
        fn status(&self, _: &str, _: &str, _: u64, _: TaskStatus, _: Option<String>) {}
        fn session(&self, _: &str, _: &str, _: ProtocolFamily, _: &str, _: &str, _: Option<&str>) {}
    }

    /// A3: a turn the agent ended on a state Aeroric does not know arrives
    /// as `failed` with its raw state; it changed files, yet only the turn
    /// that explicitly completed starts the checks.
    #[test]
    fn only_an_explicitly_completed_turn_starts_the_checks() {
        let dir = repo();
        let tracker = TurnChangeTracker::new(Arc::new(Quiet), Arc::default());
        tracker.checks.set_extra(Arc::new(|_| {
            vec![super::super::auto_check::CheckSpec {
                kind: "tests",
                profile: "shell".into(),
                label: "Shell".into(),
                program: "sh".into(),
                args: vec!["-c".into(), "true".into()],
                optional: false,
            }]
        }));
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        tracker.set_hook(Arc::new(move |settled| {
            let _ = tx.lock().send(settled);
        }));
        tracker.watch("t", "p", dir.to_str().unwrap());
        let sink = TrackingSink(Arc::clone(&tracker));
        let update = |seq: u64, kind| SessionUpdate {
            task_id: "t".into(),
            seq,
            at_ms: seq,
            kind,
        };
        let mut seq = 0;
        let mut turn = |reason: TurnEndReason, raw: Option<&str>| {
            seq += 1;
            let turn_id = format!("u{seq}");
            sink.update(&update(
                seq,
                SessionUpdateKind::TurnStarted {
                    turn_id: turn_id.clone(),
                },
            ));
            // Wait for the turn's first snapshot before changing a file.
            let (before, started) = tracker.started.lock().remove("t").unwrap();
            let tree = before.recv_timeout(GIT_TIMEOUT).unwrap();
            let (again, before) = mpsc::channel();
            again.send(tree).unwrap();
            tracker.started.lock().insert("t".into(), (before, started));
            std::fs::write(dir.join("src/a.rs"), format!("turn {seq}\n")).unwrap();
            sink.update(&update(
                seq,
                SessionUpdateKind::TurnEnded {
                    turn_id,
                    reason,
                    error: raw.map(|raw| format!("Codex 返回了没见过的结束状态：{raw}")),
                    raw_status: raw.map(str::to_string),
                },
            ));
            rx.recv_timeout(Duration::from_secs(30)).unwrap()
        };
        for raw in ["paused", ""] {
            let settled = turn(TurnEndReason::Failed, Some(raw));
            assert!(settled.diff.is_some(), "the turn changed a file");
            assert!(!settled.checking, "{raw:?}: no checks on an unknown end");
        }
        let settled = turn(TurnEndReason::Completed, None);
        assert!(settled.diff.is_some());
        assert!(settled.checking, "an explicit completion starts them");
        tracker.checks.cancel("t");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A driver that does nothing: the registry needs one to hold the log.
    struct Idle;
    impl super::super::SessionDriver for Idle {
        fn family(&self) -> ProtocolFamily {
            ProtocolFamily::Codex
        }
        fn attach(&self) -> Result<(), super::super::DriverError> {
            Ok(())
        }
        fn prompt(&self, _: String) -> Result<(), super::super::DriverError> {
            Ok(())
        }
        fn interrupt(&self) -> Result<(), super::super::DriverError> {
            Ok(())
        }
        fn respond(
            &self,
            _: &str,
            _: super::super::Decision,
        ) -> Result<(), super::super::DriverError> {
            Ok(())
        }
        fn configure(
            &self,
            _: super::super::ConfigChange,
        ) -> Result<(), super::super::DriverError> {
            Ok(())
        }
        fn command(&self, _: super::super::SlashCommand) -> Result<(), super::super::DriverError> {
            Ok(())
        }
        fn close(&self) -> Result<(), super::super::DriverError> {
            Ok(())
        }
        fn snapshot(&self) -> super::super::SessionState {
            super::super::SessionState::default()
        }
        fn activity(&self) -> super::super::Activity {
            super::super::Activity::Working
        }
        fn suspend(&self) {}
        fn rebind(&self, _: u64) {}
    }

    /// B2: a completed turn that changed no file (or ran outside a Git work
    /// tree) still runs the task's command checks, and says why only those;
    /// a task without commands starts nothing.
    #[test]
    fn a_turn_without_file_changes_still_runs_the_tasks_commands() {
        let plain = std::env::temp_dir().join(format!(
            "aeroric-turn-plain-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&plain).unwrap();
        for (dir, note, commands) in [
            (repo(), NO_FILE_CHANGES, true),
            (plain.clone(), NOT_COMPARABLE, true),
            (repo(), NO_FILE_CHANGES, false),
        ] {
            let registry: Arc<DriverRegistry> = Arc::default();
            let log = super::super::SharedLog::new("t");
            registry.insert("t", Arc::new(Idle), log.clone());
            let tracker = TurnChangeTracker::new(Arc::new(Quiet), Arc::clone(&registry));
            tracker.checks.set_extra(Arc::new(move |_| {
                if !commands {
                    return Vec::new();
                }
                vec![super::super::auto_check::CheckSpec {
                    kind: "tests",
                    profile: "acceptance:a1".into(),
                    label: "true".into(),
                    program: "sh".into(),
                    args: vec!["-c".into(), "true".into()],
                    optional: false,
                }]
            }));
            let (tx, rx) = mpsc::channel();
            let tx = Mutex::new(tx);
            tracker.set_hook(Arc::new(move |settled| {
                let _ = tx.lock().send(settled);
            }));
            tracker.watch("t", "p", dir.to_str().unwrap());
            let sink = TrackingSink(Arc::clone(&tracker));
            let update = |seq: u64, kind| SessionUpdate {
                task_id: "t".into(),
                seq,
                at_ms: seq,
                kind,
            };
            sink.update(&update(
                1,
                SessionUpdateKind::TurnStarted {
                    turn_id: "u1".into(),
                },
            ));
            sink.update(&update(
                2,
                SessionUpdateKind::TurnEnded {
                    turn_id: "u1".into(),
                    reason: TurnEndReason::Completed,
                    error: None,
                    raw_status: None,
                },
            ));
            let settled = rx.recv_timeout(Duration::from_secs(30)).unwrap();
            assert!(settled.diff.is_none(), "nothing changed");
            assert_eq!(settled.checking, commands, "{note}");
            if commands {
                let deadline = Instant::now() + Duration::from_secs(30);
                let verdict = loop {
                    let super::super::update::Replay::Updates(updates) = log.since(0) else {
                        panic!("gap");
                    };
                    let found = updates.into_iter().find_map(|u| match u.kind {
                        SessionUpdateKind::AutoCheck {
                            state,
                            trigger,
                            note,
                            input_revision,
                            ..
                        } if state != "running" => Some((state, trigger, note, input_revision)),
                        _ => None,
                    });
                    if let Some(found) = found {
                        break found;
                    }
                    assert!(Instant::now() < deadline, "no verdict");
                    std::thread::sleep(Duration::from_millis(50));
                };
                assert_eq!(
                    verdict,
                    (
                        "passed".to_string(),
                        Some("commandsOnly".to_string()),
                        Some(note.to_string()),
                        None
                    )
                );
                // Review 2026-11-22: kept for a page opened afterwards.
                let kept = tracker.checks.latest("t").expect("the latest check");
                assert!(matches!(
                    kept.kind,
                    SessionUpdateKind::AutoCheck { note: Some(ref n), .. } if n == note
                ));
            }
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn numstat_parses_text_and_binary_entries() {
        let files = parse_numstat_z("3\t1\tsrc/a.rs\0-\t-\timg.png\0");
        assert_eq!(
            files,
            vec![
                TurnFileChange {
                    path: "src/a.rs".into(),
                    additions: Some(3),
                    deletions: Some(1)
                },
                TurnFileChange {
                    path: "img.png".into(),
                    additions: None,
                    deletions: None
                },
            ]
        );
    }

    #[test]
    fn a_turn_reports_edits_and_new_files_and_leaves_the_repo_untouched() {
        let dir = repo();
        let staged_before = std::fs::read(dir.join(".git/index")).unwrap();
        let before = snapshot(&dir.join("src")).expect("a repository snapshots");
        std::fs::write(dir.join("src/a.rs"), "one\nTWO\nthree\n").unwrap();
        std::fs::write(dir.join("src/new.rs"), "fn x() {}\n").unwrap();
        std::fs::create_dir_all(dir.join("target")).unwrap();
        std::fs::write(dir.join("target/ignored.o"), "bin").unwrap();
        let after = snapshot(&dir).unwrap();
        let Some(SessionUpdateKind::TurnChanges {
            files,
            additions,
            deletions,
            truncated,
            turn_id,
        }) = changes(&before, &after, "t1")
        else {
            panic!("changes expected");
        };
        assert_eq!(turn_id, "t1");
        assert!(!truncated);
        let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["src/a.rs", "src/new.rs"], "ignored files stay out");
        assert_eq!((additions, deletions), (3, 1));
        assert_eq!(
            std::fs::read(dir.join(".git/index")).unwrap(),
            staged_before,
            "the real index is not touched"
        );
        let status = Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["status", "--porcelain"])
            .output()
            .unwrap();
        let status = String::from_utf8_lossy(&status.stdout);
        assert!(
            status.contains("?? src/new.rs"),
            "new file still untracked: {status}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn no_change_and_no_repository_produce_nothing() {
        let dir = repo();
        let a = snapshot(&dir).unwrap();
        let b = snapshot(&dir).unwrap();
        assert!(changes(&a, &b, "t").is_none());
        let plain = std::env::temp_dir().join(format!(
            "aeroric-turn-plain-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&plain).unwrap();
        assert!(snapshot(&plain).is_none());
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&plain).ok();
    }
}
