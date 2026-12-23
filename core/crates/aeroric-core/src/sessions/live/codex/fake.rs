//! Test support: a scripted in-process `codex app-server` peer and a sink that
//! records what a driver reported.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use super::rpc::Transport;
use super::server::Launcher;
use crate::sessions::live::update::SessionUpdate;
use crate::sessions::live::LiveStatusSink;
use crate::tasks::{ProtocolFamily, TaskStatus};

const WAIT: Duration = Duration::from_secs(5);

/// The server's side of one launched process. Everything the driver sends,
/// and every notification and request the test plays as Codex, is checked
/// against the Codex schema snapshots (E9, [`super::contract`]).
pub struct Peer {
    from_client: mpsc::UnboundedReceiver<String>,
    to_client: Option<mpsc::UnboundedSender<String>>,
    /// The id → method of each request this peer sent, so an answer is
    /// checked against the request it answers.
    asked: Mutex<HashMap<String, String>>,
}

impl Peer {
    pub async fn next(&mut self) -> Value {
        let line = tokio::time::timeout(WAIT, self.from_client.recv())
            .await
            .expect("the client sent nothing")
            .expect("the client closed");
        let message: Value = serde_json::from_str(&line).expect("a JSON line");
        super::contract::assert_fits(&message, &self.asked.lock());
        message
    }

    pub async fn expect(&mut self, method: &str) -> Value {
        let message = self.next().await;
        assert_eq!(message["method"], method, "unexpected message {message}");
        message
    }

    /// Nothing more arrives within a short wait.
    pub async fn silent(&mut self) {
        let next = tokio::time::timeout(Duration::from_millis(100), self.from_client.recv()).await;
        assert!(next.is_err(), "unexpected message {next:?}");
    }

    fn send(&self, message: Value) {
        self.to_client
            .as_ref()
            .expect("peer closed")
            .send(message.to_string())
            .expect("client gone");
    }

    pub fn reply(&self, request: &Value, result: Value) {
        self.send(json!({"jsonrpc": "2.0", "id": request["id"], "result": result}));
    }

    pub fn reply_error(&self, request: &Value, code: i64, message: &str) {
        self.send(json!({"jsonrpc": "2.0", "id": request["id"], "error": {"code": code, "message": message}}));
    }

    /// A notification as Codex sends it: checked against every snapshot
    /// (fields may be left out, but each one named must be one Codex sends).
    pub fn notify(&self, method: &str, params: Value) {
        let message = json!({"jsonrpc": "2.0", "method": method, "params": params});
        super::contract::assert_codex_sends(&message);
        self.send(message);
    }

    /// A notification no snapshot has, for a case about what a later Codex
    /// might send (an end state the driver does not know).
    pub fn notify_unlike_any_snapshot(&self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// A server request as Codex sends it, checked like [`Self::notify`].
    pub fn request(&self, id: i64, method: &str, params: Value) {
        self.asked.lock().insert(id.to_string(), method.to_string());
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        super::contract::assert_codex_sends(&message);
        self.send(message);
    }

    pub async fn handshake(&mut self) {
        let initialize = self.expect("initialize").await;
        assert_eq!(initialize["params"]["clientInfo"]["name"], "aeroric");
        self.reply(&initialize, json!({"userAgent": "fake"}));
        self.expect("initialized").await;
    }

    /// A2 fault: the process stops reading its input (every write fails)
    /// while its output still flows.
    pub fn deafen(&mut self) {
        self.from_client.close();
    }

    /// The process exits.
    pub fn close(&mut self) {
        self.to_client = None;
    }
}

/// Every launch hands the test a new [`Peer`].
pub fn launcher() -> (Launcher, mpsc::UnboundedReceiver<Peer>) {
    let (peers_tx, peers) = mpsc::unbounded_channel();
    let launcher: Launcher = Arc::new(move || {
        let (transport, from_client, to_client) = Transport::pair();
        let _ = peers_tx.send(Peer {
            from_client,
            to_client: Some(to_client),
            asked: Mutex::default(),
        });
        Ok((transport, None))
    });
    (launcher, peers)
}

pub async fn launched(peers: &mut mpsc::UnboundedReceiver<Peer>) -> Peer {
    tokio::time::timeout(WAIT, peers.recv())
        .await
        .expect("nothing was launched")
        .expect("launcher gone")
}

#[derive(Default)]
pub struct Sink {
    pub statuses: Mutex<Vec<(TaskStatus, Option<String>, u64)>>,
    pub sessions: Mutex<Vec<(String, Option<String>)>>,
    /// How many updates had arrived when each of `sessions` was reported.
    pub sessions_after: Mutex<Vec<usize>>,
    pub updates: Mutex<Vec<SessionUpdate>>,
}

impl Sink {
    pub fn last_status(&self) -> Option<TaskStatus> {
        self.statuses.lock().last().map(|(status, _, _)| *status)
    }

    pub fn statuses(&self) -> Vec<TaskStatus> {
        self.statuses
            .lock()
            .iter()
            .map(|(status, _, _)| *status)
            .collect()
    }

    pub fn update_types(&self) -> Vec<String> {
        self.updates
            .lock()
            .iter()
            .map(|u| {
                serde_json::to_value(u).unwrap()["type"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect()
    }
}

impl LiveStatusSink for Sink {
    fn status(
        &self,
        _project: &str,
        _task: &str,
        generation: u64,
        status: TaskStatus,
        reason: Option<String>,
    ) {
        self.statuses.lock().push((status, reason, generation));
    }

    fn session(
        &self,
        _project: &str,
        _task: &str,
        _family: ProtocolFamily,
        _agent: &str,
        id: &str,
        path: Option<&str>,
    ) {
        self.sessions_after.lock().push(self.updates.lock().len());
        self.sessions
            .lock()
            .push((id.to_string(), path.map(str::to_string)));
    }

    fn update(&self, update: &SessionUpdate) {
        self.updates.lock().push(update.clone());
    }
}

/// The session does nothing but wait for an answer.
pub fn asking(activity: crate::sessions::live::Activity) -> bool {
    matches!(activity, crate::sessions::live::Activity::Asking(_))
}

/// Wait (bounded) until `condition` holds.
pub async fn until(what: &str, condition: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + WAIT;
    while !condition() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
