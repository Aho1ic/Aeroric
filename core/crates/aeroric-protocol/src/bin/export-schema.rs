//! Generates `contracts/native/v1/` from the Rust DTOs, the method table
//! (`aeroric_protocol::methods`) and the two event inventories in `docs/native/`.
//! Rust is the source: the Swift decoders and tests read what this prints, and
//! `scripts/native/contracts.mjs --check` fails on drift without ever writing
//! into the repository.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use aeroric_protocol::terminal::MAX_TERMINAL_CHUNK_BYTES;
use aeroric_protocol::{
    built_in_agents, detail_allowed_keys, error_codes, handshake_allows_peer, methods,
    permission_modes, protocol_families, task_intent_ops, task_intent_ops_of, task_statuses,
    MAX_FRAME_BYTES, PROTOCOL_VERSION,
};
use serde_json::{json, Value};

/// The shape of a method name: dotted words, or the bare `handshake`.
const METHOD_PATTERN: &str = "^[A-Za-z0-9_]+(\\.[A-Za-z0-9_]+)*$";

/// Where a v1 event topic's name comes from. ADR-007 moved the authority into
/// `docs/native/event-topics.json`: a `mapped` row must name a document line there,
/// so the fixture check below validates provenance through the table instead of a
/// second list that could drift out of agreement with it.
const TOPIC_SOURCE_PATTERN: &str = "§";

/// Names a fixture uses *because* no host knows them: the forward-compatibility
/// cases. The generator refuses one that turns out to be published, and refuses one
/// no fixture uses.
const NEGATIVE_NAMES: &[&str] = &["some.newer.topic", "terminal.frobnicate_task"];

/// Collect every `"method"` and `"event"` string in a document tree.
fn collect_names(value: &Value, found: &mut BTreeMap<String, Vec<String>>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                if key == "method" || key == "event" {
                    if let Some(name) = child.as_str() {
                        found.entry(key.clone()).or_default().push(name.to_string());
                    }
                }
                collect_names(child, found);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_names(item, found);
            }
        }
        _ => {}
    }
}

/// A fixture is executable input for three decoders, not prose: a name in it that
/// nothing publishes is a client being taught to send a call that gets refused.
fn fixtures_are_sourced(
    documents: &[(String, Value)],
    methods: &[Value],
    topics: &[Value],
) -> Result<(), String> {
    let published_methods: Vec<&str> = methods.iter().filter_map(|m| m["name"].as_str()).collect();
    let published_events: Vec<&str> = topics.iter().filter_map(|t| t["topic"].as_str()).collect();
    let mut used: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, document) in documents {
        if !name.contains("fixtures/") {
            continue;
        }
        collect_names(document, &mut used);
    }
    let mut seen = Vec::new();
    for (key, names) in &used {
        for name in names {
            seen.push(name.as_str());
            let allowed = if key == "method" {
                published_methods.contains(&name.as_str())
            } else {
                // A topic must be in the ADR-007 table, or be a channel the bridge
                // has not renamed yet — never a name invented inside a fixture.
                published_events.contains(&name.as_str())
            } || NEGATIVE_NAMES.contains(&name.as_str());
            if !allowed {
                return Err(format!(
                    "fixture {key} {name:?} is published by nothing and sourced from nowhere: add the real name, or name its provenance in the const above"
                ));
            }
            if NEGATIVE_NAMES.contains(&name.as_str())
                && (published_events.contains(&name.as_str())
                    || published_methods.contains(&name.as_str()))
            {
                return Err(format!("{name:?} is declared negative but now published"));
            }
        }
    }
    for name in NEGATIVE_NAMES {
        if !seen.contains(name) {
            return Err(format!("{name:?} is declared but no fixture uses it"));
        }
    }
    // Q12: the published allowlist must actually describe the fixtures. A detail key
    // nobody declared would otherwise ship in the artifact and reach a log.
    let allowed = detail_allowed_keys();
    let mut details = Vec::new();
    for (name, document) in documents {
        if name.contains("fixtures/") {
            collect_detail_keys(document, &mut details);
        }
    }
    for key in details {
        if !allowed.contains(&key) {
            return Err(format!(
                "a fixture puts {key:?} into an error detail, which is not in the allowlist: {allowed:?}"
            ));
        }
    }
    Ok(())
}

/// Every object key that appears under a `"detail"` member of a document tree.
fn collect_detail_keys(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                if key == "detail" {
                    if let Some(fields) = child.as_object() {
                        found.extend(fields.keys().cloned());
                    }
                }
                collect_detail_keys(child, found);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_detail_keys(item, found);
            }
        }
        _ => {}
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

pub fn constants() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "taskStatuses": task_statuses(),
        "protocolFamilies": protocol_families(),
        "permissionModes": permission_modes(),
        "builtInAgents": built_in_agents(),
        "errorCodes": error_codes(),
        "storageRejections": storage_rejections(),
        "errorDetailAllowedKeys": detail_allowed_keys(),
        "taskIntents": {
            "ops": task_intent_ops(),
            "metadata": task_intent_ops_of("metadata"),
            "state": task_intent_ops_of("state"),
            "rule": "the save queue carries named intents, never whole-project snapshots (ADR-022); on a rejected write metadata ops replay exactly once and state ops never replay (ADR-026); delete-empty deletes tasks.json (ADR-037)",
            "authority": "aeroric_protocol::task_intents(); the authoritative enum is core's tasks::service::TaskIntent and a core test pins the two lists together"
        },
        "limits": { "maxFrameBytes": MAX_FRAME_BYTES, "maxTerminalChunkRawBytes": MAX_TERMINAL_CHUNK_BYTES,
                    "replay": { "maxEvents": 4096, "maxBytes": 8388608 } }
    })
}

/// ADR-011: how the three storage refusals look on the wire. Built from the Rust enum and
/// *validated* against ADR-008's allowlist here, so an unmappable key stops the contract
/// from being written rather than reaching a client as a detail nobody declared.
fn storage_rejections() -> Value {
    let allowed = aeroric_protocol::ErrorDetail::allowed_keys();
    let rows: Vec<Value> = aeroric_protocol::StorageRejection::ALL
        .iter()
        .map(|rejection| {
            let keys = rejection.detail_keys();
            for key in &keys {
                assert!(
                    allowed.iter().any(|allowed| allowed == *key),
                    "storage rejection {:?} declares detail key {key:?}, which is not in the ADR-008 allowlist",
                    rejection.as_str()
                );
            }
            json!({
                "rejection": rejection.as_str(),
                "code": rejection.error_code().as_str(),
                "detailKeys": keys,
                "retryable": rejection.retryable(),
            })
        })
        .collect();
    Value::Array(rows)
}

/// Task P2-03's parity table, published verbatim as a fixture. The rows were produced by
/// the shipping client's own TypeScript (`src/test/project-core-parity.test.ts` asserts
/// them every run), so this generator carries them into the artifact without inventing a
/// second copy of the expectations — and `contracts.mjs --check` fails if the committed
/// artifact and this embedded table ever disagree.
fn project_parity_cases() -> Value {
    let text = include_str!("../../knowledge/project-parity-cases.json");
    serde_json::from_str(text).expect("knowledge/project-parity-cases.json must be valid JSON")
}

/// Task P2-04's status/handoff/retention parity table, same rule as above: the shipped
/// client's own functions produced it, so the committed fixture cannot be quietly rewritten.
fn task_parity_cases() -> Value {
    let text = include_str!("../../knowledge/task-parity-cases.json");
    serde_json::from_str(text).expect("knowledge/task-parity-cases.json must be valid JSON")
}

fn quantity() -> Value {
    json!({
        "type": "string",
        "pattern": "^[0-9]+$",
        "reason": "decimal string: JS numbers lose precision past 2^53-1, and a wrapped seq or revision is silent data loss"
    })
}

/// One row per method of the table. `schemas` are the files that also describe
/// some methods' parameters and replies; one that describes a method the host
/// does not have stops the generation.
fn methods_from_table(schemas: &[(&str, &Value)]) -> Result<Vec<Value>, String> {
    let mut described: BTreeMap<&str, &str> = BTreeMap::new();
    for (file, schema) in schemas {
        let names = schema["methods"]
            .as_object()
            .ok_or_else(|| format!("{file} has no `methods`"))?;
        for name in names.keys() {
            if methods::offer(name).is_none() {
                return Err(format!(
                    "{file} describes {name:?}, which src/methods.rs does not list"
                ));
            }
            if let Some(other) = described.insert(name, file) {
                return Err(format!("{name:?} is described by both {other} and {file}"));
            }
        }
    }
    Ok(methods::METHODS
        .iter()
        .map(|(name, offer)| {
            let mut row = json!({ "name": name, "offered": offer.as_str() });
            if let Some(file) = described.get(name) {
                row["schema"] = json!(file);
            }
            row
        })
        .collect())
}

fn events_from_inventory(map: &Value) -> Vec<Value> {
    map["events"]
        .as_array()
        .map(|events| {
            events
                .iter()
                .map(|event| {
                    let count = |field: &str| event[field].as_array().map(Vec::len).unwrap_or(0);
                    json!({
                        "name": event["name"],
                        "disposition": event["disposition"],
                        "orphan": event["orphan"],
                        "emitters": count("emitters"),
                        "listeners": count("listeners")
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn envelope_schema() -> Value {
    let open =
        "Carried forward unchanged: an addition by a newer host must not fail to parse here.";
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "aeroric-local-protocol-v1-envelope",
        "constants": constants(),
        "transport": {
            "socket": "unix domain socket",
            "framing": "UTF-8 JSONL, one frame per line",
            "maxFrameBytes": MAX_FRAME_BYTES,
            "maxTerminalChunkRawBytes": MAX_TERMINAL_CHUNK_BYTES,
            "controlQueue": { "maxItems": 256, "maxBytes": 4194304 },
            "replay": { "maxEvents": 4096, "maxBytes": 8388608, "beyond": "SNAPSHOT_REQUIRED" }
        },
        "frameKinds": {
            "request": {
                "required": ["v", "id", "method", "params"],
                "properties": {
                    "v": { "const": PROTOCOL_VERSION },
                    "id": { "type": "string" },
                    "method": { "type": "string", "pattern": METHOD_PATTERN },
                    "params": { "type": "object" },
                    "idempotencyKey": { "type": "string", "purpose": "retry deduplication" }
                },
                "openContent": open
            },
            "success": {
                "required": ["v", "id", "ok", "result"],
                "properties": { "ok": { "const": true }, "result": { "type": "object" } },
                "openContent": open
            },
            "failure": {
                "required": ["v", "id", "ok", "error"],
                "properties": {
                    "ok": { "const": false },
                    "error": {
                        "required": ["code", "message", "retryable"],
                        "properties": {
                            "code": { "enum": error_codes(), "unknownFallback": "UNKNOWN" },
                            "retryable": { "type": "boolean" },
                            "detail": {
                                "type": "object",
                                "mustNotContain": ["token", "password", "passphrase", "api key", "connection string", "raw session content"]
                            }
                        }
                    }
                },
                "openContent": open
            },
            "event": {
                "required": ["v", "event", "epoch", "seq", "data"],
                "properties": {
                    "event": { "type": "string" },
                    "epoch": { "type": "string", "note": "changes on host restart; seq never carries over" },
                    "seq": quantity(),
                    "data": { "type": "object" }
                },
                "openContent": open
            }
        },
        "versionPolicy": {
            "local": "the `v` in every frame must equal constants.protocolVersion exactly; `handshake_allows_peer` is the one implementation of that rule",
            "mismatch": "refuse at the handshake with a stated reason; never degrade to a partial connection",
            "compatibilityInsideMajor": "carried by named capabilities in HostCapabilities, never inferred from a version number — the same rule P7-02 fixed for OS assumptions (ADR-003)",
            "newMajor": "introducing v2 requires its own ADR first: method, topic and enum names become frozen by whatever replaces this",
            "acceptsSameMajor": handshake_allows_peer(PROTOCOL_VERSION),
            "rejectsAnyOtherVersion": !handshake_allows_peer(PROTOCOL_VERSION + 1)
                && !handshake_allows_peer(PROTOCOL_VERSION - 1)
                && !handshake_allows_peer(0),
            "remote": "the relay/mobile protocol is a separate version space: `packages/remote-contracts` declares no version constant today, so any bridge must name the pairs it maps (P8-03) instead of assuming the two move together"
        },
        "errorDetail": {
            "keys": detail_allowed_keys(),
            "rule": "closed set (Q12): a host builds `detail` from ErrorDetail, so an unregistered key cannot reach the wire without a diff-visible change to that type",
            "whyClosed": "frames keep unknown content for forward compatibility, but `detail` is where diagnostics go, and diagnostics get pasted into review evidence and .artifacts logs — from P7-04 real connection strings live nearby",
            "mustNotContain": ["token", "password", "passphrase", "api key", "connection string", "raw session content"]
        },
        "quantities": {
            "seq": quantity(),
            "revision": quantity(),
            "generation": quantity(),
            "byteOffset": quantity(),
            "timestamps": { "type": "integer", "unit": "epoch milliseconds" }
        },
        "terminal": {
            "identity": ["taskId", "generation"],
            "bytesField": "bytesBase64",
            "note": "raw PTY bytes travel as base64 inside JSON; remote/mobile keep their own binary framing behind an explicit adapter"
        },
        "ownership": {
            "singleWriter": "one data directory has exactly one business writer (INV-03)",
            "alreadyInUse": "must report the lock holder and a safe exit; never kill a PID automatically"
        },
        "cancellation": {
            "rpcCancel": "abandons the local wait only",
            "taskCancel": "task.cancel is what stops an agent",
            "disconnect": "a socket close is not a task end"
        },
        "resync": {
            "startAfterCrash": "an uncertain task.run is reconciled by querying the task's generation, never replayed blindly",
            "bufferTruncation": "emit an explicit reset plus truncated flag; do not resume feeding bytes mid escape sequence"
        }
    })
}

fn methods_schema(methods: &[Value]) -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "aeroric-local-protocol-v1-methods",
        "protocolVersion": PROTOCOL_VERSION,
        "source": "aeroric-protocol/src/methods.rs",
        "count": methods.len(),
        "contract": {
            "offered": {
                "product": "the host in the app answers it",
                "injected": "only a host handed the port behind it answers it; the one in the app answers UNSUPPORTED_CAPABILITY"
            },
            "schema": "the file that also fixes the method's parameters and reply; a row without one is fixed by the host's service tests and the client's decoder",
            "unlistedMethod": "no host answers it: UNSUPPORTED_CAPABILITY",
            "renameIsProtocolChange": "adding, renaming or dropping a method is a protocol change"
        },
        "methods": methods
    })
}

/// A migration task id: `P<phase>-<n>` or `AP<phase>-<n>`.
fn is_task_id(task: &str) -> bool {
    let rest = task.strip_prefix("AP").or_else(|| task.strip_prefix('P'));
    let Some((phase, n)) = rest.and_then(|rest| rest.split_once('-')) else {
        return false;
    };
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    digits(phase) && digits(n)
}

/// ADR-007: the v1 topic plane. Every legacy channel must be covered exactly once,
/// every `mapped` row must say where its name comes from, and every `pending` row
/// must name a migration task id (`P3-05`, `AP7-1`) — otherwise "we will decide
/// later" is indistinguishable from "we forgot", which is how the 38 channels would
/// drift. See .agents/notes/implemented/architecture/2026-09-22-event-topic-namespace.md.
fn event_topics(table: &Value, map: &Value) -> Result<Vec<Value>, String> {
    let rows = table["topics"]
        .as_array()
        .ok_or("event-topics.json has no `topics` array")?;
    let mut seen_channels: BTreeMap<&str, usize> = BTreeMap::new();
    let mut seen_topics: BTreeSet<&str> = BTreeSet::new();
    let dotted = |text: &str| {
        text.contains('.')
            && text
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_'))
    };
    for row in rows {
        let topic = row["topic"].as_str().ok_or("topic row without a topic")?;
        if !dotted(topic) {
            return Err(format!(
                "topic {topic:?} is not `<domain>.<name>` (ADR-007)"
            ));
        }
        if !seen_topics.insert(topic) {
            return Err(format!("topic {topic:?} is declared twice"));
        }
        let status = row["status"].as_str().unwrap_or_default();
        if status == "mapped" {
            let source = row["source"].as_str().unwrap_or_default();
            if !source.contains(TOPIC_SOURCE_PATTERN) {
                return Err(format!(
                    "mapped topic {topic:?} names no document line as its source (ADR-007)"
                ));
            }
        } else if let Some(task) = status.strip_prefix("pending: ") {
            if !is_task_id(task) {
                return Err(format!(
                    "topic {topic:?} is pending on {task}, which is not a Task"
                ));
            }
        } else if !status.starts_with("not-forwarded: ") {
            return Err(format!(
                "topic {topic:?} status {status:?} must be mapped / pending: <Task> / not-forwarded: <reason>"
            ));
        }
        let legacy_direction = row["legacyDirection"].as_str().unwrap_or_default();
        if ![
            "core-to-client",
            "client-to-core",
            "both",
            "unproven",
            "none",
        ]
        .contains(&legacy_direction)
        {
            return Err(format!("topic {topic:?} has an unusable legacyDirection"));
        }
        // A `mapped` row is a promise the bridge can actually keep: it must state
        // which way v1 sends the frame and what happens to the payload. An unmapped
        // row is not allowed to look decided.
        let payload = row["payload"].as_str().unwrap_or_default();
        let planned = row["plannedDirection"].as_str().unwrap_or_default();
        if status == "mapped" {
            if !["core-to-client", "client-to-core", "both"].contains(&planned) {
                return Err(format!(
                    "mapped topic {topic:?} does not state a planned direction"
                ));
            }
            if !(payload.starts_with("verbatim") || payload.starts_with("reshaped:")) {
                return Err(format!(
                    "mapped topic {topic:?} must say whether the payload is verbatim or reshaped, and how"
                ));
            }
        } else if !(planned.starts_with("pending") && payload.starts_with("pending")) {
            return Err(format!(
                "topic {topic:?} is {status:?} yet already states a direction or payload shape — that decision belongs to the pending task"
            ));
        }
        // `&[]` is const-promoted, so the fallback slice is 'static and the borrow
        // of `channel` can outlive the statement.
        let channels: &[Value] = row["legacyChannels"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        for channel in channels {
            let name = channel.as_str().unwrap_or_default();
            *seen_channels.entry(name).or_insert(0) += 1;
        }
    }
    let legacy: &[Value] = map["events"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    // `events[]` 混着两种名字：**旧通道**（要由某个 v1 topic 承接）与**直接以 v1
    // 主题名发出的字面量**（P8-03 刀六起的双发接线——`aeroric.app_settings_changed`
    // 这类）。后者本身就是 v1 一侧，要求"被某个 v1 topic 承接"等于要求它承接自己，
    // 是一个永远不成立的判据。所以先把主题名从"旧通道"里滤掉，再逐条对账。
    let channels: Vec<&str> = legacy
        .iter()
        .filter_map(|e| e["name"].as_str())
        .filter(|name| !seen_topics.contains(name))
        .collect();
    for name in &channels {
        match seen_channels.get(name).copied().unwrap_or(0) {
            0 => return Err(format!("legacy channel {name:?} is covered by no v1 topic")),
            1 => {}
            n => return Err(format!("legacy channel {name:?} is claimed by {n} topics")),
        }
    }
    if let Some(unknown) = seen_channels.keys().find(|n| !channels.contains(n)) {
        return Err(format!(
            "topic table names an unknown legacy channel {unknown:?}"
        ));
    }
    Ok(rows.clone())
}

fn topics_schema(rows: &[Value], table: &Value) -> Value {
    let by_status = |want: &str| {
        rows.iter()
            .filter(|r| r["status"].as_str().unwrap_or_default() == want)
            .count()
    };
    let shaped = rows
        .iter()
        .filter(|r| {
            r["payload"]
                .as_str()
                .unwrap_or_default()
                .starts_with("reshaped:")
        })
        .count();
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "aeroric-local-protocol-v1-event-topics",
        "protocolVersion": PROTOCOL_VERSION,
        "adr": "ADR-007: v1 owns its dotted topic names; the 38 legacy Tauri channels are bridged by this table, not republished verbatim",
        "derivation": table["derivation"].clone(),
        "topics": rows.len(),
        "legacyChannels": rows.iter().map(|r| r["legacyChannels"].as_array().map(Vec::len).unwrap_or(0)).sum::<usize>(),
        "mapped": by_status("mapped"),
        "pending": rows.iter().filter(|r| r["status"].as_str().unwrap_or_default().starts_with("pending")).count(),
        "notForwarded": by_status("not-forwarded"),
        "reshapedPayloads": shaped,
        "legacyDirectionUnproven": rows.iter().filter(|r| r["legacyDirection"] == json!("unproven")).count(),
        "contract": {
            "unknownTopic": "a client keeps the frame and must not fail the stream",
            "pending": "a pending topic may not be wired by a host until the named task resolves it",
            "renameIsProtocolChange": "topics are wire names: adding, renaming or dropping one is a protocol change; editing this table's mappings is not"
        },
        "rows": rows
    })
}

fn events_schema(events: &[Value]) -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "aeroric-local-protocol-v1-events",
        "count": events.len(),
        "contract": {
            "seq": "assigned at one ordered publish point; a gap is reported, never absorbed",
            "unknownEvent": "clients keep the frame and must not fail the stream on an unrecognised topic",
            "controlQueue": "control events are never dropped to make room; a slow terminal subscriber loses its subscription first"
        },
        "events": events
    })
}

fn fixtures() -> Vec<(&'static str, Value)> {
    let epoch = "11111111-1111-4111-8111-111111111111";
    vec![
        // Task P2-03: behaviour, not a frame. Both decoders of this file (Rust core and the
        // shipping TypeScript) must produce the stored `expected` for the stored `input`.
        ("projects.json", project_parity_cases()),
        ("task-transitions.json", task_parity_cases()),
        (
            "success.json",
            json!({
                "comment": "mutating request then authoritative snapshot response: revision 7 -> 8, generation created. The envelope and the method name are normative; params and result only show where they go",
                "request": { "v": 1, "id": "req-1", "method": "task.run", "idempotencyKey": "op-1",
                             "params": { "projectId": "p", "taskId": "t", "expectedRevision": "7" } },
                "response": { "v": 1, "id": "req-1", "ok": true,
                              "result": { "taskId": "t", "generation": "2", "revision": "8" } }
            }),
        ),
        (
            "error.json",
            json!({
                "comment": "revision conflict: the second writer is refused rather than overwriting; retryable is false",
                "request": { "v": 1, "id": "req-2", "method": "task.complete", "idempotencyKey": "op-2",
                             "params": { "taskId": "t", "expectedRevision": "8" } },
                "response": { "v": 1, "id": "req-2", "ok": false,
                              "error": { "code": "REVISION_CONFLICT", "message": "State changed", "retryable": false,
                                         "detail": { "expectedRevision": "8", "actualRevision": "9" } } }
            }),
        ),
        (
            "unknown.json",
            json!({
                "comment": "forward compatibility: unknown fields and an unknown wire code degrade; an unknown mutating method is refused, not executed",
                "frameWithUnknownFields": { "v": 1, "id": "req-3", "ok": true, "result": {}, "hostFeature": { "enabled": true } },
                "unknownCode": { "code": "QUOTA_EXHAUSTED", "message": "from a newer host", "retryable": true },
                "unknownEvent": { "v": 1, "event": "some.newer.topic", "epoch": epoch, "seq": "42", "data": { "kept": 1 } },
                "refusedUnknownMutating": { "method": "terminal.frobnicate_task",
                                            "error": { "code": "INVALID_ARGUMENT", "message": "unknown mutating method", "retryable": false } }
            }),
        ),
        (
            "terminal.json",
            json!({
                "comment": "raw bytes as base64 with per-stream offset/generation; truncation is explicit",
                "output": { "v": 1, "event": "terminal.output", "epoch": epoch, "seq": "19",
                            "data": { "taskId": "t", "generation": "2", "offset": "0", "nextOffset": "3", "bytesBase64": "YWJj" } },
                "gap": { "v": 1, "event": "terminal.gap", "epoch": epoch, "seq": "25",
                         "data": { "taskId": "t", "generation": "2", "reason": "SNAPSHOT_REQUIRED", "reset": true, "truncated": true } },
                "lease": { "taskId": "t", "generation": "2", "holder": "swiftui-window-3", "acquiredAt": 1_760_000_000_000_u64 },
                "base64": {
                    "comment": "one vector list, three decoders: a lenient base64 reader turns a mangled PTY chunk into bytes nobody can see, so accepting where another language refuses is a failure",
                    "valid": [
                        { "text": "", "bytes": [] },
                        { "text": "YQ==", "bytes": [97] },
                        { "text": "YWJj", "bytes": [97, 98, 99] },
                        { "text": "YWJjZGU=", "bytes": [97, 98, 99, 100, 101] },
                        { "text": "+P4=", "bytes": [248, 254] },
                        { "text": "/+A=", "bytes": [255, 224] }
                    ],
                    "invalid": ["!!!", "YWJ", "YWJj=", "a=bc", "YWJj==", "====", "YWJjZGU", "YWJjYWJ", "Y WJj", "YWJjYWJj="]
                },
                "frameVectors": {
                    "comment": "shared strictness table, next to the base64 table: both exist so a fourth reader can check that all three decoders reach the same verdict. Limits come from transport.maxFrameBytes.",
                    "rejected": {
                        "empty": "   ",
                        "noMethod": { "v": 1, "id": "x" },
                        "noVersion": { "id": "x", "ok": true },
                        "numericSeq": { "v": 1, "event": "terminal.output", "epoch": "x", "seq": 9007199254740993_i64, "data": {} },
                        "unknownStatus": { "v": 1, "id": "x", "ok": true, "result": { "status": "vibrating" } }
                    },
                    "accepted": {
                        "maxU64Seq": { "v": 1, "event": "task.updated", "epoch": "e", "seq": "18446744073709551615", "data": {} }
                    }
                }
            }),
        ),
        (
            "session.json",
            json!({
                "comment": "the owner of a session is the recorded agent, not the UI selection; unknown content stays opaque with its source id",
                "owner": { "family": "omp", "sessionId": "s1",
                           "path": "/home/dev/.aeroric/agent-homes/omp/sessions/-home-dev-app/s.jsonl",
                           "source": "native", "recordedBy": "my-codex-like-profile" },
                "handoff": { "family": "codex", "sessionId": "s2", "source": "handoff", "originSessionId": "s1" },
                "page": { "sessionId": "s1", "family": "omp", "hasMore": true, "nextCursor": "opaque-cursor-2",
                          "messages": [ { "id": "m1", "role": "assistant", "blocks": [
                              { "kind": "text", "text": "kept verbatim" },
                              { "kind": "mystery_tool", "sourceId": "b7", "payload": { "raw": 1 }, "originFamily": "claude" } ] } ] }
            }),
        ),
        (
            "legacy-task.json",
            json!({
                "comment": "a task written before sessionFamily existed: absent optionals are not null, and no transcript means no resume",
                "stored": { "id": "old-1", "projectId": "p", "status": "interrupted", "agent": { "builtIn": "codex" },
                           "createdAt": 1_700_000_000_000_u64, "sessionCodexLike": true },
                "expectations": { "canResume": false, "familyFromAgent": "codex", "unknownFieldSurvives": true },
                // ADR-028. One agent, two families: `launchFamily` decides which CLI's
                // argument shape runs it, `sessionFamily` decides which transcript format
                // and config home it reads. They are not interchangeable, and a single
                // field cannot carry both — `claude_gpt55` is the row that proves it.
                //
                // "content-derived" is a deliberate non-value: the shipping host infers
                // claude-vs-codex for that agent by reading its start script
                // (`app_settings/launch_spec.rs:400-406`), so no adapter may replace this
                // row with a constant. Consumers must treat it as "ask the host", never as
                // a family name.
                "familySplit": {
                    "comment": "Rust, Swift and TypeScript all read the same three field names from here; the claude_gpt55 row is the case a single field gets wrong (ADR-028, ADR-029)",
                    "fields": { "launch": "launchFamily", "session": "sessionFamily", "resume": "resumeFamily" },
                    "builtIn": {
                        "claude": { "launch": "claude", "session": "claude", "resume": "claude" },
                        "codex": { "launch": "codex", "session": "codex", "resume": "codex" },
                        "dsh": { "launch": "dsh", "session": "dsh", "resume": "dsh" },
                        "omp": { "launch": "omp", "session": "omp", "resume": "omp" },
                        "claude_gpt55": { "launch": "content-derived", "session": "claude", "resume": "codex" }
                    },
                    "resumeIsNotSession": "claude_gpt55 reads Claude transcripts but its CLI resumes codex ones, so a `claude` task switching to it is a handoff today and must stay one",
                    "missingFieldRule": "derive-from-host then backfill-on-write; never a batch rewrite of stored tasks"
                },
                "resumeRule": {
                    "comment": "mirrors canResumeTask in src/components/task-panel/TaskList.tsx; Rust and TypeScript both assert their predicate against this table",
                    "withTranscript": {
                        "todo": false, "pending": false, "running": false, "input_required": false,
                        "detached": false, "done": true, "failed": true, "cancelled": true, "interrupted": true
                    },
                    "withoutTranscript": { "done": false, "failed": false, "cancelled": false, "interrupted": false },
                    "discardedWorktreeWithTranscript": false
                }
            }),
        ),
    ]
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let Some(index) = args.iter().position(|a| a == "--out") else {
        eprintln!(
            "usage: export-schema --out ROOT  (writes ROOT/contracts/native/v1/**; a repository root, so the tree layout is not duplicated here)\n\
             refusing to write: use `node scripts/native/contracts.mjs --write` to update the committed contract"
        );
        std::process::exit(78);
    };
    let Some(dir) = args.get(index + 1) else {
        eprintln!("export-schema: --out needs a directory");
        std::process::exit(78);
    };
    let base = PathBuf::from(dir);

    let root = repo_root();
    let raw = std::fs::read_to_string(root.join("docs/native/command-map.json"))
        .map_err(|e| format!("cannot read docs/native/command-map.json: {e}"))?;
    let map: Value =
        serde_json::from_str(&raw).map_err(|e| format!("command-map.json is unparseable: {e}"))?;
    let topics_raw = std::fs::read_to_string(root.join("docs/native/event-topics.json"))
        .map_err(|e| format!("cannot read docs/native/event-topics.json (ADR-007): {e}"))?;
    let topic_table: Value =
        serde_json::from_str(&topics_raw).map_err(|e| format!("event-topics.json: {e}"))?;
    let topics = event_topics(&topic_table, &map)?;
    if topic_table["count"].as_u64() != Some(topics.len() as u64) {
        return Err(format!(
            "event-topics.json says count {} but holds {} rows",
            topic_table["count"],
            topics.len()
        ));
    }

    let submission = aeroric_protocol::submission::schema();
    let cleanup = aeroric_protocol::legacy_cleanup::schema();
    let session_live = aeroric_protocol::session_live::schema();
    let methods = methods_from_table(&[
        ("session-submission.schema.json", &submission),
        ("legacy-cleanup.schema.json", &cleanup),
        ("session-live.schema.json", &session_live),
    ])?;
    let events = events_from_inventory(&map);
    let mut documents: Vec<(String, Value)> = vec![
        ("v1/session-submission.schema.json".into(), submission),
        (
            "v1/fixtures/session-submission.json".into(),
            serde_json::json!({
                "contract":"session-submission.schema.json",
                "request":aeroric_protocol::submission::fixture_request()
            }),
        ),
        ("v1/legacy-cleanup.schema.json".into(), cleanup),
        (
            "v1/fixtures/legacy-cleanup.json".into(),
            serde_json::json!({
                "contract":"legacy-cleanup.schema.json",
                "planResult":aeroric_protocol::legacy_cleanup::fixture_plan(),
                "applyRequest":aeroric_protocol::legacy_cleanup::fixture_apply_request(),
                "applyResult":aeroric_protocol::legacy_cleanup::fixture_apply()
            }),
        ),
        ("v1/session-live.schema.json".into(), session_live),
        (
            "v1/fixtures/session-live.json".into(),
            serde_json::json!({
                "contract":"session-live.schema.json",
                "requests":aeroric_protocol::session_live::fixture_requests(),
                "updates":aeroric_protocol::session_live::fixture_batch(),
                "gap":aeroric_protocol::session_live::fixture_gap(),
                "state":aeroric_protocol::session_live::fixture_state()
            }),
        ),
        ("v1/envelope.schema.json".into(), envelope_schema()),
        ("v1/methods.schema.json".into(), methods_schema(&methods)),
        ("v1/events.schema.json".into(), events_schema(&events)),
        (
            "v1/event-topics.schema.json".into(),
            topics_schema(&topics, &topic_table),
        ),
    ];
    for (name, value) in fixtures() {
        documents.push((format!("v1/fixtures/{name}"), value));
    }
    documents.sort_by(|a, b| a.0.cmp(&b.0));
    fixtures_are_sourced(&documents, &methods, &topics)?;

    for (name, value) in &documents {
        let path = base.join("contracts/native").join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{parent:?}: {e}"))?;
        }
        let text = serde_json::to_string_pretty(value).map_err(|e| format!("{name}: {e}"))? + "\n";
        std::fs::write(&path, text).map_err(|e| format!("{path:?}: {e}"))?;
    }
    println!(
        "export-schema: wrote {} documents to {} — {} methods, {} legacy channels, {} v1 topics",
        documents.len(),
        base.display(),
        methods.len(),
        events.len(),
        topics.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_described_method_names_its_schema_file() {
        let schema = json!({ "methods": { "task.run": {} } });
        let rows = methods_from_table(&[("a.schema.json", &schema)]).unwrap();
        assert_eq!(rows.len(), methods::METHODS.len());
        let row = |name: &str| rows.iter().find(|row| row["name"] == name).unwrap();
        assert_eq!(row("task.run")["schema"], json!("a.schema.json"));
        assert_eq!(row("task.run")["offered"], json!("product"));
        assert_eq!(row("session.control")["offered"], json!("injected"));
        assert!(row("handshake").get("schema").is_none());
    }

    #[test]
    fn a_schema_for_a_method_no_host_has_is_refused() {
        let schema = json!({ "methods": { "terminal.run_task": {} } });
        let error = methods_from_table(&[("a.schema.json", &schema)]).unwrap_err();
        assert!(error.contains("terminal.run_task"), "{error}");
    }

    #[test]
    fn two_files_do_not_describe_one_method() {
        let schema = json!({ "methods": { "task.run": {} } });
        let error = methods_from_table(&[("a.json", &schema), ("b.json", &schema)]).unwrap_err();
        assert!(
            error.contains("a.json") && error.contains("b.json"),
            "{error}"
        );
    }
}
