//! R1-2 (2026-11-02): the delivery queue. Everything Aeroric sends into a
//! session on its own — a delegation's result, a review's comments — goes
//! through here instead of straight to the driver, so it survives a stop, a
//! restart or a session that would not start, and says whether it arrived
//! (frontier-roadmap Q-S2–Q-S8).
//!
//! It sits in the sink chain right above the host's sink: it reads the
//! drivers' `deliveryReceipt`s and turn boundaries, and appends `delivery`
//! updates for clients. The host does the sending ([`DeliveryHost`]).

#[cfg(test)]
mod invariants;
pub mod state;
mod store;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Weak};

use aeroric_protocol::delivery::{
    DeliveredTurn, Delivery, DeliveryKind, DeliveryMode, DeliveryState, ReceiptOutcome,
};
use aeroric_protocol::session_live::{SessionUpdate, SessionUpdateKind};
use parking_lot::Mutex;

use self::state::{step, user_fixable, Event, NO_ANSWER, SESSION_DIED};
use self::store::Store;
use super::{now_ms, DriverRegistry, LiveStatusSink};
use crate::tasks::{ProtocolFamily, TaskStatus};

/// What the queue needs from the host.
pub trait DeliveryHost: Send + Sync {
    /// Hand `text` to the session, starting it quietly when it is not
    /// running. `Ok(true)`: its driver answers with a receipt for `id`.
    fn send(&self, task_id: &str, id: &str, text: &str) -> Result<bool, String>;
    /// No turn running (or no session at all).
    fn idle(&self, task_id: &str) -> bool;
    /// Whether the agent's own session record holds `text`; `None` when it
    /// cannot be read.
    fn recorded(&self, task_id: &str, text: &str) -> Option<bool>;
}

/// E5-4: why a waiting copy was withdrawn: the same content had arrived.
pub const ALREADY_DELIVERED: &str = "同一份内容已经送达";

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DeliveryError {
    #[error("没有这条投递")]
    NotFound,
    #[error("这条投递现在不能这样处理")]
    WrongState,
}

/// A1: told of every change to a queued item, after it is kept.
pub type Watcher = Arc<dyn Fn(&Delivery) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Resume,
    Discard,
    Resend,
}

pub struct Deliveries {
    inner: Arc<dyn LiveStatusSink>,
    registry: Mutex<Option<Arc<DriverRegistry>>>,
    host: Mutex<Option<Arc<dyn DeliveryHost>>>,
    store: Mutex<Store>,
    /// Items whose driver gives no receipts: a turn starting is the proof.
    no_receipt: Mutex<HashSet<String>>,
    /// Items inside `DeliveryHost::send` right now: its own answer settles them.
    in_hand: Mutex<HashSet<String>>,
    /// In hand when their session failed: lost unless the send itself fails.
    died_in_hand: Mutex<HashSet<String>>,
    /// R1-4: how long a hand-over may wait for any answer before it is unknown.
    send_timeout: Mutex<std::time::Duration>,
    /// A1: who follows the items (the delegation result cards).
    watcher: Mutex<Option<Watcher>>,
    /// M3: how many turns of a task have ended (the 进度 page's count).
    turns_ended: Mutex<Option<TurnCount>>,
    me: Mutex<Weak<Self>>,
}

/// M3: a task's ended turns, as the checkpoint counts them.
pub type TurnCount = Arc<dyn Fn(&str) -> u64 + Send + Sync>;

/// Default for [`Deliveries::set_send_timeout`].
pub const SEND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);

impl Deliveries {
    pub fn new(inner: Arc<dyn LiveStatusSink>) -> Arc<Self> {
        let this = Arc::new(Self {
            inner,
            registry: Mutex::new(None),
            host: Mutex::new(None),
            store: Mutex::new(Store::default()),
            no_receipt: Mutex::default(),
            in_hand: Mutex::default(),
            died_in_hand: Mutex::default(),
            send_timeout: Mutex::new(SEND_TIMEOUT),
            watcher: Mutex::new(None),
            turns_ended: Mutex::new(None),
            me: Mutex::new(Weak::new()),
        });
        *this.me.lock() = Arc::downgrade(&this);
        this
    }

    pub fn set_send_timeout(&self, timeout: std::time::Duration) {
        *self.send_timeout.lock() = timeout;
    }

    pub fn set_registry(&self, registry: Arc<DriverRegistry>) {
        *self.registry.lock() = Some(registry);
    }

    /// M3: number a delivered message's turn with `count` (turns ended + 1).
    pub fn set_turn_count(&self, count: TurnCount) {
        *self.turns_ended.lock() = Some(count);
    }

    /// A1: call `watcher` with every change to an item, outside the
    /// queue's locks. It must not call back into the queue while holding a
    /// lock the queue's callers hold.
    pub fn set_watcher(&self, watcher: Watcher) {
        *self.watcher.lock() = Some(watcher);
    }

    /// Open the queue in `dir` (the data directory). What was in flight
    /// when the host stopped becomes unknown; [`Self::set_host`] then
    /// checks it and sends what was waiting.
    pub fn set_dir(&self, dir: &Path) -> Result<(), String> {
        let now = now_ms();
        let mut store = Store::open(dir, now)?;
        let lost: Vec<Delivery> = store
            .items
            .values()
            .filter(|d| matches!(d.state, DeliveryState::Sending | DeliveryState::Accepted))
            .cloned()
            .collect();
        for mut item in lost {
            step(&mut item, Event::Lost(None), now);
            store.save(&item);
        }
        let unsent: Vec<Delivery> = store
            .in_state(DeliveryState::Waiting)
            .into_iter()
            .filter(|d| d.kind == DeliveryKind::User)
            .collect();
        for mut item in unsent {
            step(&mut item, Event::Restarted, now);
            store.save(&item);
        }
        *self.store.lock() = store;
        Ok(())
    }

    /// Q-S7: after a restart, look up what was lost and send what waits —
    /// unless the user had pressed stop (those stay paused).
    pub fn set_host(&self, host: Arc<dyn DeliveryHost>) {
        *self.host.lock() = Some(host);
        let unknown: Vec<Delivery> = self
            .store
            .lock()
            .in_state(DeliveryState::Unknown)
            .into_iter()
            .filter(|d| d.reason.is_none())
            .collect();
        for item in unknown {
            self.check_record(&item.id);
        }
        let mut tasks: Vec<String> = self
            .store
            .lock()
            .in_state(DeliveryState::Waiting)
            .into_iter()
            .map(|d| d.task_id)
            .collect();
        tasks.sort();
        tasks.dedup();
        for task in tasks {
            self.pump(&task);
        }
    }

    /// Queue `text` for `task_id`. Something new also gives a failed item
    /// of the same session one more try (Q-S8). Fails when the item cannot
    /// be written down: it is then not queued at all.
    pub fn enqueue(
        &self,
        task_id: &str,
        kind: DeliveryKind,
        mode: DeliveryMode,
        label: &str,
        text: &str,
        source_ref: Option<&str>,
    ) -> Result<Delivery, String> {
        self.add(task_id, kind, mode, label, text, source_ref, false)
    }

    /// A1: like [`Self::enqueue`], but while an item of this session with
    /// the same `source_ref` is still on its way (waiting, sending,
    /// accepted, paused) that item is returned and nothing is added: asking
    /// twice for the same thing queues it once. Only for refs that name one
    /// thing (`delegation:<parent>/<id>`); the user's `handoff` is not one.
    pub fn enqueue_once(
        &self,
        task_id: &str,
        kind: DeliveryKind,
        mode: DeliveryMode,
        label: &str,
        text: &str,
        source_ref: &str,
    ) -> Result<Delivery, String> {
        self.add(task_id, kind, mode, label, text, Some(source_ref), true)
    }

    #[allow(clippy::too_many_arguments)]
    fn add(
        &self,
        task_id: &str,
        kind: DeliveryKind,
        mode: DeliveryMode,
        label: &str,
        text: &str,
        source_ref: Option<&str>,
        once: bool,
    ) -> Result<Delivery, String> {
        let now = now_ms();
        let mut item = Delivery {
            id: format!("dv-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]),
            task_id: task_id.to_string(),
            kind,
            mode,
            label: label.to_string(),
            text: text.to_string(),
            state: DeliveryState::Waiting,
            attempts: 0,
            reason: None,
            evidence: None,
            blocked: false,
            source_ref: source_ref.map(str::to_string),
            created_ms: now,
            updated_ms: now,
            turn: None,
        };
        let mut changed = Vec::new();
        {
            let mut store = self.store.lock();
            if once {
                let same = store.of_task(task_id).into_iter().find(|d| {
                    d.source_ref.as_deref() == source_ref
                        && matches!(
                            d.state,
                            DeliveryState::Waiting
                                | DeliveryState::Sending
                                | DeliveryState::Accepted
                                | DeliveryState::Paused
                        )
                });
                if let Some(same) = same {
                    return Ok(same);
                }
            }
            item.created_ms = store.next_created(now);
            store
                .add(&item)
                .map_err(|error| format!("没能排上队（写入投递队列失败：{error}）"))?;
            for mut failed in store.of_task(task_id) {
                if step(&mut failed, Event::Retry, now) {
                    store.save(&failed);
                    changed.push(failed);
                }
            }
        }
        changed.push(item.clone());
        for d in &changed {
            self.publish(d);
        }
        self.pump(task_id);
        Ok(item)
    }

    /// This session's queue, oldest first.
    pub fn list(&self, task_id: &str) -> Vec<Delivery> {
        self.store.lock().of_task(task_id)
    }

    pub fn get(&self, id: &str) -> Option<Delivery> {
        self.store.lock().items.get(id).cloned()
    }

    /// Unknown items whose session record could not be read (需要我处理).
    pub fn attention(&self) -> Vec<Delivery> {
        self.store
            .lock()
            .in_state(DeliveryState::Unknown)
            .into_iter()
            .filter(|d| d.reason.as_deref() == Some(state::UNREADABLE))
            .collect()
    }

    /// R1-3a: the user fixed what blocked these (they signed in again): one
    /// more try for the failed items of the sessions `which` picks.
    pub fn retry_blocked(&self, which: impl Fn(&str) -> bool) {
        let blocked: Vec<Delivery> = self
            .store
            .lock()
            .in_state(DeliveryState::Failed)
            .into_iter()
            .filter(|d| d.blocked && which(&d.task_id))
            .collect();
        for item in blocked {
            let _ = self.act(&item.id, Action::Resend);
        }
    }

    /// The stop barrier (Q-S6): what has not gone out stays, paused.
    pub fn pause(&self, task_id: &str) {
        let now = now_ms();
        let changed: Vec<Delivery> = {
            let mut store = self.store.lock();
            let mut changed = Vec::new();
            for mut d in store.of_task(task_id) {
                if step(&mut d, Event::Stop, now) {
                    store.save(&d);
                    changed.push(d);
                }
            }
            changed
        };
        for d in &changed {
            self.publish(d);
        }
    }

    pub fn act(&self, id: &str, action: Action) -> Result<Delivery, DeliveryError> {
        if self.get(id).is_none() {
            return Err(DeliveryError::NotFound);
        }
        let event = match action {
            Action::Resume => Event::Resume,
            Action::Discard => Event::Discard,
            Action::Resend => Event::Resend,
        };
        let item = self.change(id, event).ok_or(DeliveryError::WrongState)?;
        if item.state == DeliveryState::Waiting {
            self.pump(&item.task_id);
        }
        Ok(item)
    }

    /// Apply `event` to `id` and publish; `None` when it does not apply.
    fn change(&self, id: &str, event: Event<'_>) -> Option<Delivery> {
        self.change_into(id, event, None)
    }

    /// [`Self::change`]; M3: when it is delivered with the turn it went
    /// into, that turn is kept on it, numbered.
    fn change_into(
        &self,
        id: &str,
        event: Event<'_>,
        turn: Option<DeliveredTurn>,
    ) -> Option<Delivery> {
        // Outside the store's lock: the count reads the checkpoint.
        let turn = turn.map(|mut turn| {
            let task = self.store.lock().items.get(id).map(|d| d.task_id.clone());
            let count = self.turns_ended.lock().clone();
            if let (Some(task), Some(count)) = (task, count) {
                turn.number = Some(count(&task) + 1);
            }
            turn
        });
        let (item, withdrawn) = {
            let mut store = self.store.lock();
            let mut item = store.items.get(id).cloned()?;
            let now = now_ms();
            if !step(&mut item, event, now) {
                return None;
            }
            if item.state == DeliveryState::Delivered && item.turn.is_none() {
                item.turn = turn;
            }
            store.save(&item);
            // E5-4: the same content just proved delivered (an answer that
            // came back late, after the user sent it again): a copy still
            // waiting is not sent as well. One already handed over cannot
            // be called back.
            let mut withdrawn = Vec::new();
            if item.state == DeliveryState::Delivered && item.source_ref.is_some() {
                for mut copy in store.of_task(&item.task_id) {
                    let same = copy.id != item.id
                        && copy.source_ref == item.source_ref
                        && copy.text == item.text;
                    if same
                        && matches!(copy.state, DeliveryState::Waiting | DeliveryState::Paused)
                        && step(&mut copy, Event::Discard, now)
                    {
                        copy.reason = Some(ALREADY_DELIVERED.into());
                        store.save(&copy);
                        withdrawn.push(copy);
                    }
                }
            }
            (item, withdrawn)
        };
        self.publish(&item);
        for copy in &withdrawn {
            self.publish(copy);
        }
        Some(item)
    }

    /// Send this session's next waiting item, if it may go now: one at a
    /// time per session; ours and "after this turn" wait for the turn to
    /// end (Q-S5). Oldest first (R1-2b Q7), except that the user's own
    /// message during a turn is a steer: it does not wait behind what waits
    /// for the turn to end.
    pub fn pump(&self, task_id: &str) {
        let Some(host) = self.host.lock().clone() else {
            return;
        };
        let idle = host.idle(task_id);
        let next = {
            let store = self.store.lock();
            let list = store.of_task(task_id);
            if list.iter().any(|d| d.state == DeliveryState::Sending) {
                return;
            }
            let Some(next) = list.into_iter().find(|d| {
                d.state == DeliveryState::Waiting
                    && (idle || (d.kind == DeliveryKind::User && d.mode == DeliveryMode::Now))
            }) else {
                return;
            };
            next
        };
        let Some(item) = self.change(&next.id, Event::Send) else {
            return;
        };
        let me = self.me.lock().clone();
        self.watch(&item);
        self.in_hand.lock().insert(item.id.clone());
        std::thread::spawn(move || {
            let result = host.send(&item.task_id, &item.id, &item.text);
            let Some(this) = me.upgrade() else {
                return;
            };
            this.in_hand.lock().remove(&item.id);
            let died = this.died_in_hand.lock().remove(&item.id);
            match result {
                Ok(_) if died => this.lose(&item.id, SESSION_DIED),
                Ok(true) => {}
                Ok(false) => {
                    this.no_receipt.lock().insert(item.id.clone());
                    this.change(&item.id, Event::Receipt(ReceiptOutcome::Accepted, None));
                    this.pump(&item.task_id);
                }
                Err(reason) => {
                    let blocked = user_fixable(&reason);
                    this.change(
                        &item.id,
                        Event::SendFailed {
                            reason: &reason,
                            blocked,
                        },
                    );
                    this.pump(&item.task_id);
                }
            }
        });
    }

    /// R1-4: an item still sending when its timeout runs out never got an
    /// answer; it becomes unknown rather than holding the session's queue.
    fn watch(&self, item: &Delivery) {
        let me = self.me.lock().clone();
        let timeout = *self.send_timeout.lock();
        let (id, attempts) = (item.id.clone(), item.attempts);
        std::thread::spawn(move || {
            std::thread::sleep(timeout);
            let Some(this) = me.upgrade() else {
                return;
            };
            let stale = this
                .get(&id)
                .is_some_and(|d| d.state == DeliveryState::Sending && d.attempts == attempts);
            if stale {
                this.lose(&id, NO_ANSWER);
            }
        });
    }

    /// The answer for `id` will not come: unknown, then looked for in the
    /// agent's record, and the queue moves on.
    fn lose(&self, id: &str, reason: &str) {
        if let Some(item) = self.change(id, Event::Lost(Some(reason))) {
            self.check_record(id);
            self.pump(&item.task_id);
        }
    }

    /// R1-4: the session failed while items were out with no receipt back.
    fn session_failed(&self, task_id: &str) {
        let out: Vec<String> = {
            let in_hand = self.in_hand.lock();
            let mut died = self.died_in_hand.lock();
            self.store
                .lock()
                .of_task(task_id)
                .into_iter()
                .filter(|d| matches!(d.state, DeliveryState::Sending | DeliveryState::Accepted))
                .filter(|d| !in_hand.contains(&d.id) || !died.insert(d.id.clone()))
                .map(|d| d.id)
                .collect()
        };
        for id in out {
            self.no_receipt.lock().remove(&id);
            self.lose(&id, SESSION_DIED);
        }
    }

    /// Q-S4: an unknown item is looked for in the agent's own record.
    fn check_record(&self, id: &str) {
        let Some(host) = self.host.lock().clone() else {
            return;
        };
        let Some(item) = self.get(id) else {
            return;
        };
        let event = match host.recorded(&item.task_id, &item.text) {
            Some(found) => Event::Recorded(found),
            None => Event::Unreadable,
        };
        self.change(id, event);
    }

    fn on_update(&self, update: &SessionUpdate) {
        let task = &update.task_id;
        match &update.kind {
            SessionUpdateKind::DeliveryReceipt {
                id,
                outcome,
                reason,
                turn,
            } => {
                self.change_into(
                    id,
                    Event::Receipt(*outcome, reason.as_deref()),
                    turn.clone(),
                );
                if *outcome != ReceiptOutcome::Accepted {
                    self.pump(task);
                }
            }
            SessionUpdateKind::TurnStarted { turn_id } => {
                let waiting: Vec<String> = {
                    let no_receipt = self.no_receipt.lock();
                    self.store
                        .lock()
                        .of_task(task)
                        .into_iter()
                        .filter(|d| {
                            d.state == DeliveryState::Accepted && no_receipt.contains(&d.id)
                        })
                        .map(|d| d.id)
                        .collect()
                };
                for id in waiting {
                    // M3: it started this turn.
                    let turn = DeliveredTurn {
                        turn_id: turn_id.clone(),
                        steered: false,
                        number: None,
                    };
                    self.change_into(&id, Event::TurnStarted, Some(turn));
                    self.no_receipt.lock().remove(&id);
                }
            }
            SessionUpdateKind::TurnEnded { .. } => self.pump(task),
            _ => {}
        }
    }

    fn publish(&self, item: &Delivery) {
        let watcher = self.watcher.lock().clone();
        if let Some(watcher) = watcher {
            watcher(item);
        }
        let registry = self.registry.lock().clone();
        if let Some(log) = registry.and_then(|r| r.log(&item.task_id)) {
            let appended = log.push(
                SessionUpdateKind::Delivery {
                    delivery: item.clone(),
                },
                now_ms(),
            );
            self.inner.update(&appended);
        }
    }
}

impl LiveStatusSink for Deliveries {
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
        if status == TaskStatus::Failed {
            self.session_failed(task_id);
        }
        // CU 2026-11-02 (F1): Codex pushes `turnEnded` before it clears its
        // running turn, so the pump at the turn's end still saw it busy and
        // nothing went out. A settled status comes after that.
        if !matches!(status, TaskStatus::Running | TaskStatus::InputRequired) {
            self.pump(task_id);
        }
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
