//! B4-2 (2026-10-31): delegation. The parent session's agent (through the
//! context server) or the user hands work to a child session under a
//! contract; the child's answer comes back as a result card, and results the
//! agent asked for go back to it in one message once all are in
//! (frontier-roadmap §5.2 form C, §5.3, Q-B8–Q-B16).
//!
//! [`Delegations`] sits between the host's sink and the review loop, so it
//! sees every child's text and the `autoCheck` it waits for. The turn-change
//! tracker tells it when a child's turn is settled ([`Delegations::turn_settled`]).
//! Checks that need the host — the parent's permission, starting the child,
//! messages — go through [`DelegationHost`], and anything that may wait on a
//! session runs off the caller's thread.

pub mod audit;
pub mod plan;
pub mod plans;
pub mod prompt;
pub mod roles;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Duration;

use parking_lot::Mutex;

use aeroric_protocol::checkpoint::{
    Acceptance, HandoffReason, Obligation, ObligationSource, ObligationState,
};
use aeroric_protocol::delegation::{
    permission_rank, AcceptanceResult, AgentChoice, AuditAction, AuditEntry, Contract,
    DelegationCard, DelegationState, ExpertChoice, Origin, ReputationRow, Resolved, ReturnDelivery,
    Role, Workspace, DEFAULT_MINUTES, EXPERT_ROLE, MAX_RESULT_CHARS,
};
use aeroric_protocol::delivery::{Delivery, DeliveryKind, DeliveryMode, DeliveryState};

use super::delivery::{Action, Deliveries, DeliveryError};
pub use super::turn_changes::TurnSettled;
use super::update::{SessionUpdate, SessionUpdateKind, TurnEndReason};
use super::{now_ms, DriverRegistry, LiveStatusSink};
use crate::tasks::{ProtocolFamily, TaskStatus};

/// What the host knows of a would-be parent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParentInfo {
    pub permission: String,
    /// A child, reviewer or side branch: it may not delegate (depth 1).
    pub nested: bool,
}

/// The child the host started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Child {
    pub task_id: String,
    pub label: String,
    pub agent: String,
    pub model: Option<String>,
}

/// What delegation needs from the host. Called off the sink's thread.
pub trait DelegationHost: Send + Sync {
    fn parent(&self, task_id: &str) -> Option<ParentInfo>;
    /// Start `card`'s child with `prompt` as its first message.
    fn start_child(&self, card: &DelegationCard, prompt: String) -> Result<Child, String>;
    /// Send `text` to a task as a user message, reopening its session if
    /// needed (a rework note to the child). Results for the parent go
    /// through the delivery queue instead (A1, [`Delegations::follow`]).
    fn prompt(&self, task_id: &str, text: String) -> Result<(), String>;
    fn interrupt(&self, task_id: &str);
    /// No turn is running (or no session is open).
    fn idle(&self, task_id: &str) -> bool;
    /// Input plus output tokens the task's session has used.
    fn tokens(&self, task_id: &str) -> Option<u64>;
    /// R1-1: other local sessions now writing in the task's real directory.
    fn writers_beside(&self, _task_id: &str) -> Vec<WriterRef> {
        Vec::new()
    }
}

/// A session writing in a directory another one wants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriterRef {
    pub task_id: String,
    pub title: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DelegationError {
    #[error("没有这个会话")]
    NoParent,
    #[error("这个目录正被「{0}」写入。等它结束，或改成只读委派。")]
    DirectoryBusy(String),
    #[error("子会话、审查会话和侧支不能再委派（委派深度为 1）")]
    Nested,
    #[error("委派指令不能为空")]
    EmptyInstruction,
    #[error("没有这个角色：{0}")]
    UnknownRole(String),
    #[error("没有这个权限档：{0}")]
    BadPermission(String),
    #[error("子会话的权限（{child}）不能高于主会话（{parent}）")]
    PermissionAbove { child: String, parent: String },
    #[error("只读工作区只能用只读权限（plan）")]
    ReadOnlyWrites,
    #[error("已经有一个可写的子会话在运行；同一时刻只能有一个写者")]
    SecondWriter,
    #[error("没有这项委派")]
    NotFound,
    #[error("这项委派不在运行")]
    NotOpen,
    #[error("这项委派还没有结果可发")]
    NothingToSend,
    #[error("这项委派没有子会话可以退回")]
    NoChild,
}

#[derive(Clone, Debug, Default)]
struct Entry {
    card: DelegationCard,
    /// The child's turn whose checks it waits for.
    awaiting_checks: Option<String>,
    /// The child's text of its last ended turn.
    last_text: String,
    /// When the current run began (start or redo), for the time budget.
    run_started_ms: u64,
    /// The child's tool calls of its current turn (B4-3 repeat probe).
    calls: Vec<String>,
}

/// Record a probe unless the same kind is already waiting for the user.
fn add_probe(card: &mut DelegationCard, kind: &str, detail: String) -> bool {
    if card
        .probes
        .iter()
        .any(|p| p.kind == kind && !p.acknowledged)
    {
        return false;
    }
    card.probes.push(aeroric_protocol::delegation::Probe {
        kind: kind.into(),
        detail,
        at_ms: now_ms(),
        acknowledged: false,
    });
    true
}

#[derive(Default)]
struct State {
    /// Parents whose delegations are in memory.
    loaded: HashSet<String>,
    by_parent: HashMap<String, Vec<Entry>>,
    /// child task → (parent, delegation id).
    children: HashMap<String, (String, String)>,
    /// The assistant's text of each child's current turn, by message.
    text: HashMap<String, Vec<(String, String)>>,
    /// Parents with results to send once they are idle.
    pending_return: HashSet<String>,
    /// In-memory audit when no directory is set (tests).
    audit: Vec<AuditEntry>,
    /// When each session's current turn began (expert questions per turn).
    turn_started: HashMap<String, u64>,
}

/// What `ask_expert` gets back when it looks again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExpertAnswer {
    /// The expert is still at it.
    Pending,
    /// The whole answer; the card counts as sent, so it is not sent again.
    Answered { text: String, label: String },
    /// It did not answer; the card counts as sent too.
    Failed(String),
}

pub struct Delegations {
    inner: Arc<dyn LiveStatusSink>,
    registry: Mutex<Option<Arc<DriverRegistry>>>,
    host: Mutex<Option<Arc<dyn DelegationHost>>>,
    checkpoints: Mutex<Option<Weak<super::checkpoint::CheckpointSink>>>,
    /// B3: the turns' snapshots, to tell when a passed criterion went stale.
    ledger: Mutex<Option<Arc<super::turn_ledger::TurnLedger>>>,
    /// B6: what each child delivered, named in its result.
    artifacts: Mutex<Option<Arc<super::artifacts::ArtifactRegistry>>>,
    /// M2: what each child was handed or found from memory, counted on its card.
    memory: Mutex<Option<Weak<crate::memory::Memory>>>,
    dir: Mutex<Option<PathBuf>>,
    watch_every: Mutex<Duration>,
    /// A1: the queue that carries results to the parent; unset, a result
    /// cannot be handed over and its card says so.
    deliveries: Mutex<Option<Weak<Deliveries>>>,
    state: Mutex<State>,
    me: Mutex<Weak<Delegations>>,
    /// B5-3: one save of a parent's cards at a time, of the newest state.
    writes: Mutex<()>,
    /// D5: parents whose plans are being advanced; `true` asks for one more
    /// round (a card changed meanwhile).
    plan_rounds: Mutex<std::collections::HashMap<String, bool>>,
}

/// B6: a result names at most this many deliverables.
const MAX_RESULT_ARTIFACTS: usize = 20;

/// A1: the source of the delivery carrying `ids`' results to `parent`.
pub fn source_ref(parent: &str, ids: &[String]) -> String {
    let mut ids = ids.to_vec();
    ids.sort();
    format!("{SOURCE_PREFIX}{parent}/{}", ids.join("+"))
}

const SOURCE_PREFIX: &str = "delegation:";

impl Delegations {
    pub fn new(inner: Arc<dyn LiveStatusSink>) -> Arc<Self> {
        let this = Arc::new(Self {
            inner,
            registry: Mutex::new(None),
            host: Mutex::new(None),
            checkpoints: Mutex::new(None),
            ledger: Mutex::new(None),
            artifacts: Mutex::new(None),
            memory: Mutex::new(None),
            dir: Mutex::new(None),
            watch_every: Mutex::new(Duration::from_secs(5)),
            deliveries: Mutex::new(None),
            state: Mutex::default(),
            me: Mutex::new(Weak::new()),
            writes: Mutex::new(()),
            plan_rounds: Mutex::default(),
        });
        *this.me.lock() = Arc::downgrade(&this);
        this
    }

    pub fn set_registry(&self, registry: Arc<DriverRegistry>) {
        *self.registry.lock() = Some(registry);
    }

    /// Unset (tests, hosts that opt out): every start fails with no parent.
    pub fn set_host(&self, host: Arc<dyn DelegationHost>) {
        *self.host.lock() = Some(host);
    }

    pub fn set_checkpoints(&self, checkpoints: Weak<super::checkpoint::CheckpointSink>) {
        *self.checkpoints.lock() = Some(checkpoints);
    }

    pub fn set_ledger(&self, ledger: Arc<super::turn_ledger::TurnLedger>) {
        *self.ledger.lock() = Some(ledger);
    }

    pub fn set_artifacts(&self, artifacts: Arc<super::artifacts::ArtifactRegistry>) {
        *self.artifacts.lock() = Some(artifacts);
    }

    pub fn set_memory(&self, memory: Weak<crate::memory::Memory>) {
        *self.memory.lock() = Some(memory);
    }

    /// M2: how many memory items the child was handed or found so far.
    fn memory_uses_of(&self, child: &str) -> u32 {
        let Some(memory) = self.memory.lock().as_ref().and_then(Weak::upgrade) else {
            return 0;
        };
        memory.uses_of(child).map(|u| u.len() as u32).unwrap_or(0)
    }

    /// B6: the child's deliverables at the versions that stand now, the
    /// latest changed first; files the user said do not count are left out.
    fn artifacts_of(&self, child: &str) -> Vec<aeroric_protocol::artifacts::ArtifactRef> {
        let Some(registry) = self.artifacts.lock().clone() else {
            return Vec::new();
        };
        registry
            .list(child, None)
            .artifacts
            .into_iter()
            .filter(|a| !a.excluded && !a.removed)
            .filter_map(|a| {
                let current = a.current?;
                Some(aeroric_protocol::artifacts::ArtifactRef {
                    artifact_id: a.id,
                    version: current.version,
                    path: a.path,
                })
            })
            .take(MAX_RESULT_ARTIFACTS)
            .collect()
    }

    /// B3: the child's criteria as they stand: state, evidence, and whether a
    /// pass rests on files that changed since (`staleness`, R2-3a).
    fn acceptance_of(&self, child: &str) -> Vec<AcceptanceResult> {
        let checkpoints = self.checkpoints.lock().clone().and_then(|w| w.upgrade());
        let Some(cp) = checkpoints.and_then(|c| c.get(child)) else {
            return Vec::new();
        };
        let ledger = self.ledger.lock().clone();
        let any_passed = cp.obligations.iter().any(|o| {
            o.source == ObligationSource::Acceptance && o.state == ObligationState::Passed
        });
        let stale: HashSet<String> = match ledger {
            Some(ledger) if any_passed => super::staleness::stale(child, &cp, &ledger)
                .into_iter()
                .filter(|s| s.kind == "obligation")
                .map(|s| s.key)
                .collect(),
            _ => HashSet::new(),
        };
        cp.obligations
            .iter()
            .filter(|o| o.source == ObligationSource::Acceptance)
            .map(|o| AcceptanceResult {
                id: o.id.clone(),
                text: o.text.clone(),
                state: o.state,
                evidence: o.evidence.clone(),
                checked_revision: o.checked_revision.clone(),
                stale: o.state == ObligationState::Passed && stale.contains(&o.id),
            })
            .collect()
    }

    /// B3: recompute `parent`'s criteria before someone reads them (the
    /// parent agent, the app): a pass may have gone stale since the report.
    pub fn refresh_acceptance(&self, parent: &str) {
        let children: Vec<(String, String)> = {
            let mut state = self.state.lock();
            self.ensure_loaded(&mut state, parent);
            state
                .by_parent
                .get(parent)
                .map(|v| {
                    v.iter()
                        .filter(|e| {
                            !e.card.contract.acceptance.is_empty() || !e.card.acceptance.is_empty()
                        })
                        .filter_map(|e| {
                            Some((e.card.delegation_id.clone(), e.card.child_task_id.clone()?))
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let fresh: Vec<(String, Vec<AcceptanceResult>)> = children
            .into_iter()
            .map(|(id, child)| (id, self.acceptance_of(&child)))
            .collect();
        let mut changed = Vec::new();
        {
            let mut state = self.state.lock();
            for (id, acceptance) in fresh {
                if acceptance.is_empty() {
                    continue;
                }
                if let Some(entry) = find_mut(&mut state, parent, &id) {
                    if entry.card.acceptance != acceptance {
                        entry.card.acceptance = acceptance;
                        // Review 2026-11-23 (1123 A5): "done with criteria
                        // unchecked" stops being true once they all pass
                        // (the user confirmed them, say); left up it keeps
                        // the delegation waiting on the user.
                        if entry.card.acceptance_passed() {
                            entry.card.probes.retain(|p| p.kind != "unverifiedDone");
                        }
                        changed.push(id);
                    }
                }
            }
        }
        for id in changed {
            self.publish(parent, &id);
        }
    }

    /// A1: results go to the parent through `deliveries`, and each result
    /// card follows the record that carries it.
    pub fn follow(&self, deliveries: &Arc<Deliveries>) {
        *self.deliveries.lock() = Some(Arc::downgrade(deliveries));
        let me = self.me.lock().clone();
        deliveries.set_watcher(Arc::new(move |item: &Delivery| {
            if let Some(this) = me.upgrade() {
                this.on_delivery(item);
            }
        }));
    }

    fn queue(&self) -> Option<Arc<Deliveries>> {
        self.deliveries.lock().as_ref().and_then(Weak::upgrade)
    }

    /// `<data>/delegations`: `tasks/<parent>.json`, `audit.jsonl`, `roles.json`.
    pub fn set_dir(&self, dir: PathBuf) {
        *self.dir.lock() = Some(dir);
    }

    /// How often a running delegation's budget is looked at.
    pub fn set_watch_every(&self, every: Duration) {
        *self.watch_every.lock() = every;
    }

    fn dir(&self) -> Option<PathBuf> {
        self.dir.lock().clone()
    }

    fn tasks_dir(&self) -> Option<PathBuf> {
        self.dir().map(|d| d.join("tasks"))
    }

    // MARK: roles

    pub fn roles(&self) -> Vec<Role> {
        roles::list(self.dir().as_deref())
    }

    pub fn save_role(&self, role: Role) -> Result<Role, String> {
        let dir = self.dir().ok_or("角色库没有存放位置")?;
        roles::save(&dir, role)
    }

    pub fn delete_role(&self, id: &str) -> Result<(), String> {
        let dir = self.dir().ok_or("角色库没有存放位置")?;
        roles::delete(&dir, id)
    }

    // MARK: expert (2026-11-13, Smart Friend)

    /// The model `ask_expert` consults; `None` until the user sets one.
    pub fn expert(&self) -> Option<ExpertChoice> {
        let path = self.dir()?.join("expert.json");
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    }

    /// Set (or, with `None`, clear) the expert.
    pub fn set_expert(&self, choice: Option<ExpertChoice>) -> Result<(), String> {
        let dir = self.dir().ok_or("委派没有存放位置")?;
        let path = dir.join("expert.json");
        let Some(choice) = choice else {
            return match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            };
        };
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let tmp = dir.join(".expert.json.tmp");
        let bytes = serde_json::to_vec_pretty(&choice).map_err(|e| e.to_string())?;
        std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }

    /// The expert questions `parent`'s agent asked since its turn began.
    pub fn expert_asks_this_turn(&self, parent: &str) -> usize {
        let mut state = self.state.lock();
        self.ensure_loaded(&mut state, parent);
        let since = state.turn_started.get(parent).copied().unwrap_or(0);
        state.by_parent.get(parent).map_or(0, |entries| {
            entries
                .iter()
                .filter(|e| {
                    e.card.origin == Origin::Session
                        && e.card.contract.role.as_deref() == Some(EXPERT_ROLE)
                        && e.card.created_ms >= since
                })
                .count()
        })
    }

    /// The expert's answer to delegation `id`, once it is in. Taking it
    /// marks the card sent: the answer went back as the tool's result, so
    /// it is not sent again as a delegation message.
    pub fn take_expert_answer(
        &self,
        parent: &str,
        id: &str,
    ) -> Result<ExpertAnswer, DelegationError> {
        let mut state = self.state.lock();
        self.ensure_loaded(&mut state, parent);
        let entry = find_mut(&mut state, parent, id).ok_or(DelegationError::NotFound)?;
        if entry.card.state.is_open() {
            return Ok(ExpertAnswer::Pending);
        }
        let answer = match entry.card.state {
            DelegationState::Reported => {
                let text = Some(entry.last_text.trim().to_string())
                    .filter(|t| !t.is_empty())
                    .or_else(|| entry.card.result.clone())
                    .unwrap_or_default();
                if text.is_empty() {
                    ExpertAnswer::Failed("专家没有给出回答".into())
                } else {
                    ExpertAnswer::Answered {
                        text,
                        label: entry.card.harness_label.clone(),
                    }
                }
            }
            other => ExpertAnswer::Failed(
                entry
                    .card
                    .error
                    .clone()
                    .unwrap_or_else(|| format!("专家没有答完（{other:?}）")),
            ),
        };
        if !entry.card.sent {
            clear_unsent(&mut entry.card);
            entry.card.sent = true;
            let audit = audit_of(&entry.card, AuditAction::Send, "ask_expert", "");
            self.record(&mut state, audit);
            drop(state);
            self.publish(parent, id);
        }
        Ok(answer)
    }

    // MARK: reads

    /// The parent's delegations, oldest first.
    pub fn list(&self, parent: &str) -> Vec<DelegationCard> {
        let mut state = self.state.lock();
        self.ensure_loaded(&mut state, parent);
        state
            .by_parent
            .get(parent)
            .map(|v| v.iter().map(|e| e.card.clone()).collect())
            .unwrap_or_default()
    }

    /// `(parent, delegation id)` of a child this host started.
    pub fn parent_of(&self, child: &str) -> Option<(String, String)> {
        self.state.lock().children.get(child).cloned()
    }

    fn all(&self) -> Vec<DelegationCard> {
        let mut state = self.state.lock();
        if let Some(dir) = self.tasks_dir() {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if let Some(parent) = name.strip_suffix(".json") {
                        if !parent.starts_with('.') {
                            self.ensure_loaded(&mut state, parent);
                        }
                    }
                }
            }
        }
        state
            .by_parent
            .values()
            .flat_map(|v| v.iter().map(|e| e.card.clone()))
            .collect()
    }

    /// M4: cards whose criteria wait for the user's 通过 / 未通过, their
    /// criteria read again first (one settled by hand, a pass gone stale).
    pub fn awaiting_acceptance(&self) -> Vec<DelegationCard> {
        let mut parents: Vec<String> = self
            .all()
            .into_iter()
            .filter(DelegationCard::awaits_acceptance)
            .map(|c| c.parent_task_id)
            .collect();
        parents.sort();
        parents.dedup();
        for parent in &parents {
            self.refresh_acceptance(parent);
        }
        let mut out: Vec<DelegationCard> = parents
            .iter()
            .flat_map(|parent| self.list(parent))
            .filter(DelegationCard::awaits_acceptance)
            .collect();
        out.sort_by_key(|c| c.created_ms);
        out
    }

    /// Delegations that need the user ("需要我处理").
    pub fn attention(&self) -> Vec<DelegationCard> {
        let mut out: Vec<DelegationCard> =
            self.all().into_iter().filter(|c| c.needs_user()).collect();
        out.sort_by_key(|c| c.created_ms);
        out
    }

    /// Q-B16: track record per harness × model × role (shown, never used to pick).
    pub fn stats(&self) -> Vec<ReputationRow> {
        let mut rows: Vec<ReputationRow> = Vec::new();
        for card in self.all() {
            if card.agent.is_empty() {
                continue;
            }
            let at = match rows.iter().position(|r| {
                r.agent == card.agent && r.model == card.model && r.role == card.contract.role
            }) {
                Some(at) => at,
                None => {
                    rows.push(ReputationRow {
                        agent: card.agent.clone(),
                        model: card.model.clone(),
                        role: card.contract.role.clone(),
                        ..ReputationRow::default()
                    });
                    rows.len() - 1
                }
            };
            let row = &mut rows[at];
            row.total += 1;
            match card.state {
                DelegationState::Reported => row.reported += 1,
                DelegationState::Failed | DelegationState::OverBudget => row.failed += 1,
                _ => {}
            }
            if !card.acceptance.is_empty() {
                row.with_acceptance += 1;
                if card.acceptance_passed() {
                    row.accepted += 1;
                }
            }
            row.reworks += card.reworks;
        }
        rows.sort_by(|a, b| (&a.agent, &a.role, &a.model).cmp(&(&b.agent, &b.role, &b.model)));
        rows
    }

    /// The audit log, oldest first; only `parent`'s entries when given.
    pub fn audit(&self, parent: Option<&str>) -> Vec<AuditEntry> {
        let entries = match self.dir() {
            Some(dir) => audit::read(&dir),
            None => self.state.lock().audit.clone(),
        };
        entries
            .into_iter()
            .filter(|e| parent.is_none_or(|p| e.parent_task_id == p))
            .collect()
    }

    fn record(&self, state: &mut State, entry: AuditEntry) {
        match self.dir() {
            Some(dir) => {
                if let Err(error) = audit::append(&dir, &entry) {
                    eprintln!("delegation: audit append failed: {error}");
                }
            }
            None => state.audit.push(entry),
        }
    }

    // MARK: start

    /// The contract with the role's defaults (clamped to the parent's
    /// permission) and the rules applied.
    pub fn resolve(
        &self,
        contract: &Contract,
        parent_permission: &str,
    ) -> Result<(Resolved, Option<Role>), DelegationError> {
        let instruction = contract.instruction.trim().to_string();
        if instruction.is_empty() {
            return Err(DelegationError::EmptyInstruction);
        }
        let role = match &contract.role {
            Some(key) if !key.trim().is_empty() => Some(
                roles::find(self.dir().as_deref(), key)
                    .ok_or_else(|| DelegationError::UnknownRole(key.clone()))?,
            ),
            _ => None,
        };
        let parent_rank = permission_rank(parent_permission).unwrap_or(1);
        let workspace = contract
            .workspace
            .or(role.as_ref().map(|r| r.workspace))
            .unwrap_or_default();
        let permission = match &contract.permission {
            Some(p) => {
                let rank =
                    permission_rank(p).ok_or_else(|| DelegationError::BadPermission(p.clone()))?;
                if rank > parent_rank {
                    return Err(DelegationError::PermissionAbove {
                        child: p.clone(),
                        parent: parent_permission.to_string(),
                    });
                }
                if workspace == Workspace::ReadOnly && p != "plan" {
                    return Err(DelegationError::ReadOnlyWrites);
                }
                p.clone()
            }
            None if workspace == Workspace::ReadOnly => "plan".into(),
            None => {
                let wanted = role
                    .as_ref()
                    .and_then(|r| permission_rank(&r.permission))
                    .unwrap_or(parent_rank);
                aeroric_protocol::delegation::PERMISSIONS[wanted.min(parent_rank)].to_string()
            }
        };
        let mut acceptance = contract.acceptance.clone();
        if acceptance.is_empty() {
            acceptance = role
                .as_ref()
                .map(|r| r.acceptance.clone())
                .unwrap_or_default();
        }
        acceptance.retain(|a| !a.text.trim().is_empty());
        let resolved = Resolved {
            instruction,
            role: role.as_ref().map(|r| r.id.clone()),
            agent: contract
                .agent
                .clone()
                .or(role.as_ref().map(|r| r.agent.clone()))
                .unwrap_or(AgentChoice::Same),
            context_mode: contract
                .context_mode
                .or(role.as_ref().map(|r| r.context_mode))
                .unwrap_or_default(),
            context_refs: contract
                .context_refs
                .iter()
                .map(|r| r.trim().to_string())
                .filter(|r| !r.is_empty())
                .collect(),
            permission,
            workspace,
            acceptance,
            budget: contract
                .budget
                .clone()
                .or(role.as_ref().map(|r| r.budget.clone()))
                .unwrap_or_default(),
        };
        Ok((resolved, role))
    }

    /// Start a delegation of `parent`. `actor` is `"user"` or the task that asked.
    pub fn start(
        &self,
        parent: &str,
        contract: Contract,
        origin: Origin,
        actor: &str,
    ) -> Result<DelegationCard, DelegationError> {
        let host = self.host.lock().clone().ok_or(DelegationError::NoParent)?;
        let refuse = |this: &Self, error: DelegationError| {
            let mut state = this.state.lock();
            this.record(
                &mut state,
                AuditEntry {
                    at_ms: now_ms(),
                    actor: actor.to_string(),
                    action: AuditAction::Refuse,
                    delegation_id: String::new(),
                    parent_task_id: parent.to_string(),
                    child_task_id: None,
                    agent: String::new(),
                    permission: contract.permission.clone().unwrap_or_default(),
                    detail: error.to_string(),
                },
            );
            error
        };
        let Some(info) = host.parent(parent) else {
            return Err(DelegationError::NoParent);
        };
        if info.nested {
            return Err(refuse(self, DelegationError::Nested));
        }
        let (resolved, role) = match self.resolve(&contract, &info.permission) {
            Ok(r) => r,
            Err(error) => return Err(refuse(self, error)),
        };
        let writes = resolved.workspace == Workspace::Shared && resolved.permission != "plan";
        // Asked before taking `state`: the host reads the task files.
        let beside = if writes {
            host.writers_beside(parent)
        } else {
            Vec::new()
        };
        let mut state = self.state.lock();
        self.ensure_loaded(&mut state, parent);
        if writes
            && state.by_parent.get(parent).is_some_and(|v| {
                v.iter().any(|e| {
                    e.card.state.is_open()
                        && e.card.contract.workspace == Workspace::Shared
                        && e.card.contract.permission != "plan"
                })
            })
        {
            drop(state);
            return Err(refuse(self, DelegationError::SecondWriter));
        }
        if let Some(writer) = beside.first() {
            drop(state);
            return Err(refuse(
                self,
                DelegationError::DirectoryBusy(writer.title.clone()),
            ));
        }
        let brief = (resolved.context_mode == aeroric_protocol::delegation::ContextMode::Brief)
            .then(|| self.brief_of(parent))
            .flatten();
        let card = DelegationCard {
            delegation_id: format!("dg-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]),
            parent_task_id: parent.to_string(),
            // Known before the child exists, so its first words are heard.
            child_task_id: Some(format!("task-{}", uuid::Uuid::new_v4().simple())),
            origin,
            role_name: role.as_ref().map(|r| r.name.clone()),
            contract: resolved.clone(),
            state: DelegationState::Starting,
            created_ms: now_ms(),
            ..DelegationCard::default()
        };
        let text = prompt::child(
            &card,
            role.as_ref().map(|r| r.instruction.as_str()).unwrap_or(""),
            brief.as_deref(),
        );
        self.record(
            &mut state,
            AuditEntry {
                at_ms: card.created_ms,
                actor: actor.to_string(),
                action: AuditAction::Start,
                delegation_id: card.delegation_id.clone(),
                parent_task_id: parent.to_string(),
                child_task_id: None,
                agent: String::new(),
                permission: resolved.permission.clone(),
                detail: resolved.instruction.chars().take(200).collect(),
            },
        );
        state
            .by_parent
            .entry(parent.to_string())
            .or_default()
            .push(Entry {
                card: card.clone(),
                run_started_ms: card.created_ms,
                ..Entry::default()
            });
        if let Some(child) = &card.child_task_id {
            state.children.insert(
                child.clone(),
                (parent.to_string(), card.delegation_id.clone()),
            );
        }
        drop(state);
        self.publish(parent, &card.delegation_id);
        let me = self.me.lock().clone();
        let id = card.delegation_id.clone();
        let parent_id = parent.to_string();
        let for_host = card.clone();
        std::thread::spawn(move || {
            let Some(this) = me.upgrade() else {
                return;
            };
            // B1: the criteria become the child's obligations before its
            // first input, so a child that ends at once is still held to them.
            let planned = for_host.child_task_id.clone();
            let obligations = acceptance_obligations(&for_host.contract.acceptance);
            let cp = this.checkpoints.lock().clone().and_then(|w| w.upgrade());
            let installed = match (&cp, &planned) {
                (Some(cp), Some(planned)) if !obligations.is_empty() => {
                    if let Err(error) = cp.install_obligations(planned, obligations.clone()) {
                        this.fail_start(
                            &parent_id,
                            &id,
                            format!("没能启动：验收条件没存下来（{error}）"),
                        );
                        return;
                    }
                    true
                }
                _ => false,
            };
            let ids: Vec<String> = obligations.iter().map(|o| o.id.clone()).collect();
            let outcome = host.start_child(&for_host, text);
            if let (true, Some(cp), Some(planned)) = (installed, &cp, &planned) {
                match &outcome {
                    // The id may be retried later: leave nothing behind.
                    Err(_) => cp.remove_obligations(planned, &ids),
                    Ok(child) if child.task_id != *planned => {
                        if let Err(error) = cp.install_obligations(&child.task_id, obligations) {
                            eprintln!("delegation {id}: obligations not moved: {error}");
                        }
                        cp.remove_obligations(planned, &ids);
                    }
                    Ok(_) => {}
                }
            }
            let mut state = this.state.lock();
            let Some(entry) = find_mut(&mut state, &parent_id, &id) else {
                return;
            };
            match outcome {
                Ok(child) => {
                    let old = entry.card.child_task_id.replace(child.task_id.clone());
                    if let Some(old) = old.filter(|o| *o != child.task_id) {
                        state.children.remove(&old);
                    }
                    let Some(entry) = find_mut(&mut state, &parent_id, &id) else {
                        return;
                    };
                    entry.card.harness_label = child.label;
                    entry.card.agent = child.agent.clone();
                    entry.card.model = child.model;
                    let reported = entry.card.state != DelegationState::Starting;
                    if !reported {
                        entry.card.state = DelegationState::Running;
                    }
                    state
                        .children
                        .insert(child.task_id.clone(), (parent_id.clone(), id.clone()));
                    drop(state);
                    if !reported {
                        this.watch(&parent_id, &id);
                    }
                }
                Err(error) => {
                    drop(state);
                    this.fail_start(&parent_id, &id, error);
                    return;
                }
            }
            this.publish(&parent_id, &id);
        });
        Ok(card)
    }

    /// The child did not start: the card fails with `error` and the parent
    /// hears about it.
    fn fail_start(&self, parent_id: &str, id: &str, error: String) {
        let mut state = self.state.lock();
        let Some(entry) = find_mut(&mut state, parent_id, id) else {
            return;
        };
        entry.card.state = DelegationState::Failed;
        entry.card.error = Some(error.clone());
        entry.card.finished_ms = Some(now_ms());
        let audit = audit_of(&entry.card, AuditAction::Fail, "aeroric", &error);
        self.record(&mut state, audit);
        drop(state);
        self.try_return(parent_id);
        self.publish(parent_id, id);
    }

    fn brief_of(&self, parent: &str) -> Option<String> {
        let cp = self.checkpoints.lock().clone()?.upgrade()?.get(parent)?;
        Some(super::checkpoint::brief::handoff_brief(
            &cp,
            HandoffReason::Delegate,
        ))
    }

    // MARK: actions

    pub fn stop(&self, parent: &str, id: &str, actor: &str) -> Result<(), DelegationError> {
        let host = self.host.lock().clone();
        let mut state = self.state.lock();
        self.ensure_loaded(&mut state, parent);
        let entry = find_mut(&mut state, parent, id).ok_or(DelegationError::NotFound)?;
        if !entry.card.state.is_open() {
            return Err(DelegationError::NotOpen);
        }
        entry.card.state = DelegationState::Stopped;
        entry.card.finished_ms = Some(now_ms());
        let child = entry.card.child_task_id.clone();
        let audit = audit_of(&entry.card, AuditAction::Stop, actor, "");
        self.record(&mut state, audit);
        drop(state);
        if let (Some(host), Some(child)) = (host, child) {
            std::thread::spawn(move || host.interrupt(&child));
        }
        self.publish(parent, id);
        self.try_return(parent);
        Ok(())
    }

    /// Send a result to the parent now (the user's own delegations; or any
    /// the user wants sent before the rest are in).
    ///
    /// A1: a card whose delivery failed or was paused sends that same
    /// delivery again (a batch goes again whole); one whose delivery is
    /// unknown or was withdrawn gets a new delivery of its own, the old one
    /// left as it is.
    pub fn send(&self, parent: &str, id: &str, actor: &str) -> Result<(), DelegationError> {
        self.host.lock().clone().ok_or(DelegationError::NoParent)?;
        let mut state = self.state.lock();
        self.ensure_loaded(&mut state, parent);
        let entry = find_mut(&mut state, parent, id).ok_or(DelegationError::NotFound)?;
        if entry.card.state.is_open() {
            return Err(DelegationError::NothingToSend);
        }
        let again = match &entry.card.return_delivery {
            // Before A1 a sent card kept no record: it went, as far as anyone knows.
            None if entry.card.sent => return Err(DelegationError::NothingToSend),
            None => None,
            Some(r) => match r.state {
                DeliveryState::Failed => Some((r.id.clone(), Action::Resend)),
                DeliveryState::Paused => Some((r.id.clone(), Action::Resume)),
                DeliveryState::Unknown | DeliveryState::Withdrawn => None,
                _ if !entry.card.sent => None,
                _ => return Err(DelegationError::NothingToSend),
            },
        };
        clear_unsent(&mut entry.card);
        entry.card.sent = true;
        let card = entry.card.clone();
        let audit = audit_of(&card, AuditAction::Send, actor, "");
        self.record(&mut state, audit);
        drop(state);
        self.publish(parent, id);
        if let Some((delivery, action)) = again {
            match self.queue().map(|q| q.act(&delivery, action)) {
                // The queue's own change moves the cards (`on_delivery`).
                Some(Ok(_)) => return Ok(()),
                // Already on its way again, or settled meanwhile.
                Some(Err(DeliveryError::WrongState)) => return Ok(()),
                Some(Err(DeliveryError::NotFound)) | None => {}
            }
        }
        self.hand_over(parent, vec![card]);
        Ok(())
    }

    /// A1: queue `cards`' results for `parent` as one delivery and bind each
    /// card to it. Asking again while that delivery is on its way gets the
    /// same one back. Called with no lock held: the queue tells
    /// [`Self::on_delivery`] of its changes right away.
    fn hand_over(&self, parent: &str, cards: Vec<DelegationCard>) {
        let ids: Vec<String> = cards.iter().map(|c| c.delegation_id.clone()).collect();
        let Some(queue) = self.queue() else {
            self.unsend(parent, &ids, "投递队列不可用");
            return;
        };
        let queued = queue.enqueue_once(
            parent,
            DeliveryKind::Delegation,
            DeliveryMode::AfterTurn,
            &result_label(&cards),
            &prompt::results(&cards),
            &source_ref(parent, &ids),
        );
        let delivery = match queued {
            Ok(delivery) => delivery,
            Err(error) => {
                self.unsend(parent, &ids, &error);
                return;
            }
        };
        let mut state = self.state.lock();
        // Read under the lock: a change after this waits for it in
        // `on_delivery`, one before it is already here.
        let now = queue.get(&delivery.id).unwrap_or(delivery);
        for id in &ids {
            if let Some(entry) = find_mut(&mut state, parent, id) {
                entry.card.return_delivery = Some(ReturnDelivery::of(&now));
            }
        }
        drop(state);
        for id in &ids {
            self.publish(parent, id);
        }
    }

    /// A1: a delivery changed; the cards that follow it take its state.
    /// Only a card's current delivery counts: one it left (sent again,
    /// reworked) no longer moves it.
    fn on_delivery(&self, item: &Delivery) {
        if item.kind != DeliveryKind::Delegation
            || !item
                .source_ref
                .as_deref()
                .is_some_and(|s| s.starts_with(SOURCE_PREFIX))
        {
            return;
        }
        let parent = item.task_id.as_str();
        let mut state = self.state.lock();
        self.ensure_loaded(&mut state, parent);
        // The queue's state now, not the one this call was made with: two
        // changes may be told out of order.
        let mut now = self
            .queue()
            .and_then(|q| q.get(&item.id))
            .unwrap_or_else(|| item.clone());
        // E5-4: withdrawn because the same content had arrived after all
        // (a late answer to an earlier send): follow the one that arrived,
        // so the card reads delivered and cannot be sent a third time.
        if now.state == DeliveryState::Withdrawn
            && now.reason.as_deref() == Some(super::delivery::ALREADY_DELIVERED)
        {
            let arrived = self.queue().and_then(|q| {
                q.list(parent).into_iter().find(|d| {
                    d.state == DeliveryState::Delivered
                        && d.source_ref == now.source_ref
                        && d.text == now.text
                })
            });
            if let Some(arrived) = arrived {
                now = arrived;
            }
        }
        let follow = ReturnDelivery::of(&now);
        let mut changed = Vec::new();
        if let Some(list) = state.by_parent.get_mut(parent) {
            for entry in list.iter_mut() {
                let mine = entry
                    .card
                    .return_delivery
                    .as_ref()
                    .is_some_and(|r| r.id == item.id);
                if mine && entry.card.return_delivery.as_ref() != Some(&follow) {
                    entry.card.return_delivery = Some(follow.clone());
                    changed.push(entry.card.delegation_id.clone());
                }
            }
        }
        drop(state);
        for id in &changed {
            self.publish(parent, id);
        }
    }

    /// C 批 (2026-11-08): results that did not reach the parent are not
    /// sent after all; the card says why and can be sent again.
    fn unsend(&self, parent: &str, ids: &[String], error: &str) {
        let mut state = self.state.lock();
        for id in ids {
            if let Some(entry) = find_mut(&mut state, parent, id) {
                mark_unsent(&mut entry.card, error);
            }
        }
        drop(state);
        for id in ids {
            self.publish(parent, id);
        }
    }

    /// Send the child back to work with `note`.
    pub fn redo(
        &self,
        parent: &str,
        id: &str,
        note: &str,
        actor: &str,
    ) -> Result<(), DelegationError> {
        let host = self.host.lock().clone().ok_or(DelegationError::NoParent)?;
        let beside = host.writers_beside(parent);
        let mut state = self.state.lock();
        self.ensure_loaded(&mut state, parent);
        let entry = find_mut(&mut state, parent, id).ok_or(DelegationError::NotFound)?;
        if entry.card.state.is_open() {
            return Err(DelegationError::NotOpen);
        }
        let child = entry
            .card
            .child_task_id
            .clone()
            .ok_or(DelegationError::NoChild)?;
        let contract = &entry.card.contract;
        if contract.workspace == Workspace::Shared && contract.permission != "plan" {
            if let Some(writer) = beside.iter().find(|w| w.task_id != child) {
                return Err(DelegationError::DirectoryBusy(writer.title.clone()));
            }
        }
        entry.card.state = DelegationState::Running;
        entry.card.reworks += 1;
        entry.card.sent = false;
        // A1: the old result's delivery is no longer this card's.
        entry.card.return_delivery = None;
        entry.card.finished_ms = None;
        entry.card.error = None;
        // CU 2026-11-02 (F3): the rework's answer replaces the first one; a
        // kept text made the card and the result sent back say the old one.
        entry.last_text.clear();
        entry.run_started_ms = now_ms();
        let audit = audit_of(&entry.card, AuditAction::Redo, actor, note);
        self.record(&mut state, audit);
        state
            .children
            .insert(child.clone(), (parent.to_string(), id.to_string()));
        drop(state);
        self.publish(parent, id);
        self.watch(parent, id);
        let me = self.me.lock().clone();
        let (parent_id, id_owned, text) = (
            parent.to_string(),
            id.to_string(),
            prompt::redo(id, note, actor),
        );
        std::thread::spawn(move || {
            if let Err(error) = host.prompt(&child, text) {
                if let Some(this) = me.upgrade() {
                    this.fail(&parent_id, &id_owned, &error);
                }
            }
        });
        Ok(())
    }

    fn fail(&self, parent: &str, id: &str, error: &str) {
        let mut state = self.state.lock();
        let Some(entry) = find_mut(&mut state, parent, id) else {
            return;
        };
        if !entry.card.state.is_open() {
            return;
        }
        entry.card.state = DelegationState::Failed;
        entry.card.error = Some(error.to_string());
        entry.card.finished_ms = Some(now_ms());
        let audit = audit_of(&entry.card, AuditAction::Fail, "aeroric", error);
        self.record(&mut state, audit);
        drop(state);
        self.publish(parent, id);
        self.try_return(parent);
    }

    /// The user saw the probes on this delegation.
    pub fn ack_probes(&self, parent: &str, id: &str) -> Result<(), DelegationError> {
        let mut state = self.state.lock();
        self.ensure_loaded(&mut state, parent);
        let entry = find_mut(&mut state, parent, id).ok_or(DelegationError::NotFound)?;
        for probe in &mut entry.card.probes {
            probe.acknowledged = true;
        }
        drop(state);
        self.publish(parent, id);
        Ok(())
    }

    /// Whether any of the child's criteria has passed (for the budget probe).
    fn any_accepted(&self, child: &str) -> bool {
        self.checkpoints
            .lock()
            .clone()
            .and_then(|w| w.upgrade())
            .and_then(|cp| cp.get(child))
            .is_some_and(|cp| {
                cp.obligations.iter().any(|o| {
                    o.source == ObligationSource::Acceptance && o.state == ObligationState::Passed
                })
            })
    }

    // MARK: budget

    /// Watch a running delegation's budget until it is no longer open.
    fn watch(&self, parent: &str, id: &str) {
        let (Some(host), me) = (self.host.lock().clone(), self.me.lock().clone()) else {
            return;
        };
        let every = *self.watch_every.lock();
        // A redo starts a watcher of its own; this one ends with its run.
        let run = {
            let state = self.state.lock();
            state
                .by_parent
                .get(parent)
                .and_then(|v| v.iter().find(|e| e.card.delegation_id == id))
                .map(|e| e.card.reworks)
                .unwrap_or_default()
        };
        let (parent, id) = (parent.to_string(), id.to_string());
        std::thread::spawn(move || loop {
            std::thread::sleep(every);
            let Some(this) = me.upgrade() else {
                return;
            };
            let (child, started, budget) = {
                let state = this.state.lock();
                let Some(entry) = state
                    .by_parent
                    .get(&parent)
                    .and_then(|v| v.iter().find(|e| e.card.delegation_id == id))
                else {
                    return;
                };
                if !entry.card.state.is_open() || entry.card.reworks != run {
                    return;
                }
                (
                    entry.card.child_task_id.clone(),
                    entry.run_started_ms,
                    entry.card.contract.budget.clone(),
                )
            };
            let Some(child) = child else {
                continue;
            };
            let tokens = host.tokens(&child);
            let minutes = u64::from(budget.minutes.unwrap_or(DEFAULT_MINUTES));
            let over_time = now_ms().saturating_sub(started) > minutes * 60_000;
            let over_tokens =
                matches!((budget.tokens, tokens), (Some(limit), Some(used)) if used > limit);
            // B4-3 probe: most of the budget gone and nothing accepted yet.
            let near = now_ms().saturating_sub(started) * 10 > minutes * 60_000 * 8
                || matches!((budget.tokens, tokens), (Some(limit), Some(used)) if used * 10 > limit * 8);
            let accepted = near && this.any_accepted(&child);
            let mut state = this.state.lock();
            let Some(entry) = find_mut(&mut state, &parent, &id) else {
                return;
            };
            entry.card.tokens = tokens.or(entry.card.tokens);
            if !(over_time || over_tokens) {
                if near
                    && !accepted
                    && add_probe(
                        &mut entry.card,
                        "nearBudget",
                        "预算已用过八成，还没有通过的验收".into(),
                    )
                {
                    drop(state);
                    this.publish(&parent, &id);
                }
                continue;
            }
            entry.card.state = DelegationState::OverBudget;
            entry.card.finished_ms = Some(now_ms());
            let detail = if over_time {
                format!("超过 {minutes} 分钟")
            } else {
                format!("超过 {} token", budget.tokens.unwrap_or_default())
            };
            entry.card.error = Some(detail.clone());
            let audit = audit_of(&entry.card, AuditAction::OverBudget, "aeroric", &detail);
            this.record(&mut state, audit);
            drop(state);
            host.interrupt(&child);
            this.publish(&parent, &id);
            this.try_return(&parent);
            return;
        });
    }

    // MARK: child turns

    /// The turn-change tracker finished one of a child's turns.
    pub fn turn_settled(&self, settled: TurnSettled) {
        let Some((parent, id)) = self.parent_of(&settled.task_id) else {
            return;
        };
        let mut state = self.state.lock();
        let Some(entry) = find_mut(&mut state, &parent, &id) else {
            return;
        };
        // The child may finish its first turn before its start call returns.
        if !matches!(
            entry.card.state,
            DelegationState::Starting | DelegationState::Running
        ) {
            return;
        }
        entry.card.state = DelegationState::Running;
        if settled.reason != TurnEndReason::Completed {
            drop(state);
            // The child's own error says why (a gateway refusing the model,
            // a lost login); without it the parent and the expert tool only
            // know that it failed.
            let reason = match settled.error.as_deref().map(str::trim) {
                Some(error) if !error.is_empty() => {
                    format!("子会话的回合没有正常结束：{}", cut(error, FAILURE_CHARS))
                }
                _ => "子会话的回合没有正常结束".to_string(),
            };
            self.fail(&parent, &id, &reason);
            return;
        }
        if let Some(diff) = &settled.diff {
            entry.card.files = diff.files.len() as u64;
            entry.card.additions = diff.additions;
            entry.card.deletions = diff.deletions;
        }
        if settled.checking {
            entry.card.state = DelegationState::Checking;
            entry.awaiting_checks = Some(settled.turn_id.clone());
            drop(state);
            self.publish(&parent, &id);
            return;
        }
        drop(state);
        self.report(&parent, &id);
    }

    /// The child answered (and its checks, if any, finished): fill the card.
    fn report(&self, parent: &str, id: &str) {
        let child = self
            .state
            .lock()
            .by_parent
            .get(parent)
            .and_then(|v| v.iter().find(|e| e.card.delegation_id == id))
            .and_then(|e| e.card.child_task_id.clone())
            .unwrap_or_default();
        // B3: outside the lock (it may read git).
        let acceptance = self.acceptance_of(&child);
        let artifacts = self.artifacts_of(&child);
        let memory_uses = self.memory_uses_of(&child);
        let mut state = self.state.lock();
        // The tracker's settle can overtake the turn's end on the sink chain:
        // then the turn's text is still being collected.
        let collecting = state
            .text
            .get(&child)
            .map(|m| final_message(m.iter().map(|(_, t)| t.as_str())))
            .unwrap_or_default();
        let Some(entry) = find_mut(&mut state, parent, id) else {
            return;
        };
        if entry.last_text.trim().is_empty() {
            entry.last_text = collecting;
        }
        entry.card.acceptance = acceptance;
        entry.card.artifacts = artifacts;
        entry.card.memory_uses = memory_uses;
        let checked = entry
            .card
            .acceptance
            .iter()
            .any(|a| matches!(a.state, ObligationState::Passed | ObligationState::Failed));
        entry.card.evidence = checked || entry.card.files > 0;
        // B4-3 probes: done without the criteria, or without anything checkable.
        // CU (2026-10-31): a criterion nobody checked is not one that failed,
        // and a child that read files or ran commands did leave traces.
        if !entry.card.acceptance.is_empty() && !entry.card.acceptance_passed() {
            let failed = entry
                .card
                .acceptance
                .iter()
                .filter(|a| a.state == ObligationState::Failed)
                .count();
            let unchecked = entry
                .card
                .acceptance
                .iter()
                .filter(|a| !matches!(a.state, ObligationState::Passed | ObligationState::Failed))
                .count();
            let detail = match (failed, unchecked) {
                (0, n) => format!("宣告完成，但有 {n} 条验收还没有自动核对"),
                (f, 0) => format!("宣告完成，但有 {f} 条验收没有通过"),
                (f, n) => format!("宣告完成，但有 {f} 条验收没有通过、{n} 条还没有核对"),
            };
            add_probe(&mut entry.card, "unverifiedDone", detail);
        }
        if !entry.card.evidence && entry.calls.is_empty() {
            add_probe(
                &mut entry.card,
                "noEvidence",
                "回报完全没有依据（没有改动、没有核对过的验收，也没有读文件或跑命令）".into(),
            );
        }
        let text = entry.last_text.trim().to_string();
        entry.card.result = (!text.is_empty()).then(|| cut(&text, MAX_RESULT_CHARS));
        entry.card.state = DelegationState::Reported;
        entry.card.finished_ms = Some(now_ms());
        entry.awaiting_checks = None;
        let audit = audit_of(&entry.card, AuditAction::Report, &child, "");
        self.record(&mut state, audit);
        drop(state);
        self.publish(parent, id);
        self.try_return(parent);
    }

    /// The agent's own delegations go back in one message once none is
    /// still running and the parent is idle.
    fn try_return(&self, parent: &str) {
        let Some(host) = self.host.lock().clone() else {
            return;
        };
        let mut state = self.state.lock();
        let Some(entries) = state.by_parent.get(parent) else {
            return;
        };
        let mine = entries.iter().filter(|e| e.card.origin == Origin::Session);
        if mine.clone().any(|e| e.card.state.is_open()) {
            return;
        }
        let ready: Vec<String> = mine
            .filter(|e| !e.card.sent)
            .map(|e| e.card.delegation_id.clone())
            .collect();
        if ready.is_empty() {
            state.pending_return.remove(parent);
            return;
        }
        state.pending_return.insert(parent.to_string());
        drop(state);
        if !host.idle(parent) {
            return;
        }
        let mut state = self.state.lock();
        state.pending_return.remove(parent);
        let mut cards = Vec::new();
        for id in &ready {
            if let Some(entry) = find_mut(&mut state, parent, id) {
                if !entry.card.sent && !entry.card.state.is_open() {
                    clear_unsent(&mut entry.card);
                    entry.card.sent = true;
                    cards.push(entry.card.clone());
                }
            }
        }
        for card in &cards {
            let audit = audit_of(card, AuditAction::Send, "aeroric", "");
            self.record(&mut state, audit);
        }
        drop(state);
        if cards.is_empty() {
            return;
        }
        for card in &cards {
            self.publish(parent, &card.delegation_id);
        }
        self.hand_over(parent, cards);
    }

    fn on_update(&self, update: &SessionUpdate) {
        let task = &update.task_id;
        match &update.kind {
            SessionUpdateKind::TurnStarted { .. } => {
                let mut state = self.state.lock();
                state.text.remove(task);
                state.turn_started.insert(task.clone(), now_ms());
                if let Some((parent, id)) = state.children.get(task).cloned() {
                    if let Some(entry) = find_mut(&mut state, &parent, &id) {
                        entry.calls.clear();
                    }
                }
            }
            SessionUpdateKind::ToolCall { title, input, .. } => {
                let mut state = self.state.lock();
                let Some((parent, id)) = state.children.get(task).cloned() else {
                    return;
                };
                let Some(entry) = find_mut(&mut state, &parent, &id) else {
                    return;
                };
                entry.calls.push(format!("{title}\u{1f}{input}"));
                let calls = &entry.calls;
                let last = calls.last().cloned().unwrap_or_default();
                let n = calls.len();
                let fired = if calls.iter().filter(|c| **c == last).count() == 3 {
                    add_probe(
                        &mut entry.card,
                        "repeat",
                        format!("同一个调用重复了 3 次：{title}"),
                    )
                } else if n >= 4
                    && calls[n - 1] == calls[n - 3]
                    && calls[n - 2] == calls[n - 4]
                    && calls[n - 1] != calls[n - 2]
                {
                    add_probe(
                        &mut entry.card,
                        "oscillation",
                        format!("两个调用来回交替：{title}"),
                    )
                } else {
                    false
                };
                drop(state);
                if fired {
                    self.publish(&parent, &id);
                }
            }
            SessionUpdateKind::MessageChunk {
                message_id,
                role,
                text,
            } if role == "assistant" => {
                let mut state = self.state.lock();
                if state.children.contains_key(task) {
                    let messages = state.text.entry(task.clone()).or_default();
                    match messages.iter_mut().find(|(id, _)| id == message_id) {
                        Some((_, body)) => body.push_str(text),
                        None => messages.push((message_id.clone(), text.clone())),
                    }
                }
            }
            SessionUpdateKind::MessageCompleted {
                message_id,
                text: Some(text),
            } => {
                let mut state = self.state.lock();
                if state.children.contains_key(task) {
                    let messages = state.text.entry(task.clone()).or_default();
                    match messages.iter_mut().find(|(id, _)| id == message_id) {
                        Some((_, body)) => *body = text.clone(),
                        None => messages.push((message_id.clone(), text.clone())),
                    }
                }
            }
            SessionUpdateKind::TurnEnded { .. } => {
                let mut state = self.state.lock();
                if let Some((parent, id)) = state.children.get(task).cloned() {
                    let text = state
                        .text
                        .remove(task)
                        .map(|m| final_message(m.iter().map(|(_, t)| t.as_str())))
                        .unwrap_or_default();
                    if let Some(entry) = find_mut(&mut state, &parent, &id) {
                        if matches!(
                            entry.card.state,
                            DelegationState::Starting | DelegationState::Running
                        ) {
                            entry.last_text = text;
                        }
                    }
                }
                let pending = state.pending_return.contains(task);
                drop(state);
                if pending {
                    // The parent's turn ended: results waiting on it can go.
                    let me = self.me.lock().clone();
                    let parent = task.clone();
                    std::thread::spawn(move || {
                        if let Some(this) = me.upgrade() {
                            this.try_return(&parent);
                        }
                    });
                }
            }
            SessionUpdateKind::AutoCheck {
                turn_id,
                state: run,
                ..
            } if run != "running" => {
                let found = {
                    let mut state = self.state.lock();
                    let Some((parent, id)) = state.children.get(task).cloned() else {
                        return;
                    };
                    find_mut(&mut state, &parent, &id)
                        .filter(|e| {
                            e.card.state == DelegationState::Checking
                                && e.awaiting_checks.as_deref() == Some(turn_id.as_str())
                        })
                        .map(|_| (parent, id))
                };
                if let Some((parent, id)) = found {
                    // The checkpoint sink beneath has already applied the results.
                    let me = self.me.lock().clone();
                    std::thread::spawn(move || {
                        if let Some(this) = me.upgrade() {
                            this.report(&parent, &id);
                        }
                    });
                }
            }
            _ => {}
        }
    }

    // MARK: storage

    fn ensure_loaded(&self, state: &mut State, parent: &str) {
        if !state.loaded.insert(parent.to_string()) {
            return;
        }
        let Some(dir) = self.tasks_dir() else {
            return;
        };
        let Ok(Some(bytes)) = super::checkpoint::store::read_task_file(&dir, parent) else {
            return;
        };
        let Ok(cards) = serde_json::from_slice::<Vec<DelegationCard>>(&bytes) else {
            return;
        };
        let list = state.by_parent.entry(parent.to_string()).or_default();
        for mut card in cards {
            if list
                .iter()
                .any(|e| e.card.delegation_id == card.delegation_id)
            {
                continue;
            }
            // In memory nothing knew of it: the host restarted while it ran.
            if card.state.is_open() {
                card.state = DelegationState::Interrupted;
            }
            // A1: the queue says where its result stands, not the file.
            if let (Some(queue), Some(follow)) = (self.queue(), card.return_delivery.as_mut()) {
                match queue.get(&follow.id) {
                    Some(now) => *follow = ReturnDelivery::of(&now),
                    None if !matches!(
                        follow.state,
                        DeliveryState::Delivered | DeliveryState::Withdrawn
                    ) =>
                    {
                        follow.state = DeliveryState::Unknown;
                        follow.reason = Some(RECORD_GONE.into());
                    }
                    None => {}
                }
            }
            if let Some(child) = &card.child_task_id {
                state.children.insert(
                    child.clone(),
                    (parent.to_string(), card.delegation_id.clone()),
                );
            }
            list.push(Entry {
                card,
                ..Entry::default()
            });
        }
    }

    /// Save the parent's delegations and append the card to its log.
    fn publish(&self, parent: &str, id: &str) {
        let write = self.writes.lock();
        let (cards, card) = {
            let state = self.state.lock();
            let Some(list) = state.by_parent.get(parent) else {
                return;
            };
            let cards: Vec<DelegationCard> = list.iter().map(|e| e.card.clone()).collect();
            let card = cards.iter().find(|c| c.delegation_id == id).cloned();
            (cards, card)
        };
        if let Some(dir) = self.tasks_dir() {
            if let Ok(bytes) = serde_json::to_vec_pretty(&cards) {
                if let Err(error) = super::checkpoint::store::write_task_file(&dir, parent, &bytes)
                {
                    eprintln!("delegation: saving {parent} failed: {error}");
                }
            }
        }
        drop(write);
        // D5: a card changed; a plan of this parent may start its next units.
        if self.has_plans(parent) {
            self.advance_plans(parent);
        }
        let Some(card) = card else {
            return;
        };
        let registry = self.registry.lock().clone();
        if let Some(log) = registry.and_then(|r| r.log(parent)) {
            let appended = log.push(SessionUpdateKind::Delegation { delegation: card }, now_ms());
            self.inner.update(&appended);
        }
    }
}

/// The line a card's error gets when its result could not even be queued
/// for the parent (A1: a queued one that failed says so in its delivery);
/// it sits under any error of the card's own and goes when it is resent.
const UNSENT: &str = "没送到父会话：";
/// A failed child's own error is cut to this many characters on the card.
const FAILURE_CHARS: usize = 300;

/// A1: a card's delivery is not in the queue any more (and had not settled).
pub const RECORD_GONE: &str = "投递记录不见了";

/// What a result delivery is called in the queue: "委派结果 · 查清超时".
fn result_label(cards: &[DelegationCard]) -> String {
    match cards {
        [card] => {
            let first = card
                .contract
                .instruction
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or_default();
            if first.is_empty() {
                "委派结果".into()
            } else {
                format!("委派结果 · {}", cut(first, 24))
            }
        }
        _ => format!("委派结果 · {} 项", cards.len()),
    }
}

fn mark_unsent(card: &mut DelegationCard, error: &str) {
    clear_unsent(card);
    let note = format!("{UNSENT}{error}");
    card.error = Some(match card.error.take() {
        Some(own) => format!("{own}\n{note}"),
        None => note,
    });
    card.sent = false;
}

fn clear_unsent(card: &mut DelegationCard) {
    card.error = card
        .error
        .take()
        .map(|e| {
            e.lines()
                .filter(|line| !line.starts_with(UNSENT))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .filter(|e| !e.is_empty());
}

fn find_mut<'a>(state: &'a mut State, parent: &str, id: &str) -> Option<&'a mut Entry> {
    state
        .by_parent
        .get_mut(parent)?
        .iter_mut()
        .find(|e| e.card.delegation_id == id)
}

fn audit_of(card: &DelegationCard, action: AuditAction, actor: &str, detail: &str) -> AuditEntry {
    AuditEntry {
        at_ms: now_ms(),
        actor: actor.to_string(),
        action,
        delegation_id: card.delegation_id.clone(),
        parent_task_id: card.parent_task_id.clone(),
        child_task_id: card.child_task_id.clone(),
        agent: card.agent.clone(),
        permission: card.contract.permission.clone(),
        detail: detail.chars().take(200).collect(),
    }
}

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

impl LiveStatusSink for Delegations {
    fn status(
        &self,
        project_id: &str,
        task_id: &str,
        generation: u64,
        status: TaskStatus,
        reason: Option<String>,
    ) {
        self.inner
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
        self.inner
            .session(project_id, task_id, family, agent, session_id, session_path);
    }

    fn update(&self, update: &SessionUpdate) {
        self.inner.update(update);
        self.on_update(update);
    }
}

/// B1: a contract's criteria as the child's obligations (`a1`, `a2`, …), so
/// the auto checker runs their commands after its turns.
fn acceptance_obligations(acceptance: &[Acceptance]) -> Vec<Obligation> {
    acceptance
        .iter()
        .enumerate()
        .map(|(i, a)| Obligation {
            id: format!("a{}", i + 1),
            text: a.text.clone(),
            check: a.check.clone(),
            state: ObligationState::Open,
            source: ObligationSource::Acceptance,
            passed_ms: None,
            evidence: Vec::new(),
            checked_revision: None,
        })
        .collect()
}

/// The child's report is its last message of the turn (目检 1210i: the card
/// said "我会先核对…", the preamble, instead of what it found).
fn final_message<'a>(messages: impl Iterator<Item = &'a str>) -> String {
    messages
        .filter(|t| !t.trim().is_empty())
        .last()
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod final_message_tests {
    #[test]
    fn the_report_is_the_last_message() {
        let all = ["我会先核对。", "  ", "结论：三条都写好了。"];
        assert_eq!(
            super::final_message(all.into_iter()),
            "结论：三条都写好了。"
        );
        assert_eq!(super::final_message(std::iter::empty()), "");
    }
}

#[cfg(test)]
mod tests;
