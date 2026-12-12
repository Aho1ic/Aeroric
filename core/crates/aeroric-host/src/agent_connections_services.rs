//! `agentConnections.*`: connections, model catalog, pools and agent configs (B1 step 3).
//!
//! Every mutation is one read-modify-write of `agent-connections.json` under
//! [`DOC_LOCK`]; the document is validated before it is written. Credentials go to
//! the keychain through `context.secrets` and are never returned — reads only
//! report whether one is stored.

use std::sync::Arc;

use aeroric_core::agent_connections::login_credentials;
use aeroric_core::agent_connections::model::{
    AgentConfig, Connection, ConnectionsDocument, Harness, ModelEntry, Pool,
};
use aeroric_core::agent_connections::{
    fetch, legacy_cleanup, routing, service, store, test_record,
};
use aeroric_core::context::CoreContext;
use aeroric_protocol::envelope::{Frame, Request};
use aeroric_protocol::error::ErrorCode;
use aeroric_protocol::legacy_cleanup as wire;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::dispatcher::{failure, Handler, ServiceSet};
use crate::services::ok;

static DOC_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

fn doc_path(context: &CoreContext) -> std::path::PathBuf {
    store::document_path(context.paths.data_dir())
}

fn param<T: DeserializeOwned>(request: &Request, name: &str) -> Result<T, String> {
    let value = request
        .params
        .get(name)
        .cloned()
        .ok_or_else(|| format!("missing `{name}`"))?;
    serde_json::from_value(value).map_err(|e| format!("invalid `{name}`: {e}"))
}

fn optional_str(request: &Request, name: &str) -> Option<String> {
    request
        .params
        .get(name)
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Document plus, per connection, whether a credential is stored (never the value).
fn snapshot(context: &CoreContext, doc: &ConnectionsDocument) -> Value {
    let mut keys: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let credentials: serde_json::Map<String, Value> = doc
        .connections
        .iter()
        .map(|c| {
            let state = match store::get_credential(context.secrets.as_ref(), &c.id) {
                Ok(Some(key)) => {
                    keys.insert(c.id.clone(), key);
                    "stored"
                }
                Ok(None) => "missing",
                Err(_) => "unreadable",
            };
            (c.id.clone(), Value::String(state.to_string()))
        })
        .collect();
    // C5: each kept test, judged against the exit its connection takes now.
    // The global settings are read only when a connection opts into them.
    let global = if doc.connections.iter().any(|c| c.use_global_proxy) {
        aeroric_core::settings::model_detect::global_proxy_settings()
    } else {
        Default::default()
    };
    let tests = test_record::views(context.paths.data_dir(), &doc.connections, &global, |id| {
        keys.get(id).cloned()
    });
    json!({ "document": doc, "credentials": credentials, "tests": tests })
}

/// Load → mutate → validate+save, all under the lock. Returns the new snapshot.
fn mutate(
    request: &Request,
    context: &CoreContext,
    update: impl FnOnce(&mut ConnectionsDocument) -> Result<(), String>,
) -> Frame {
    let _guard = DOC_LOCK.lock();
    let path = doc_path(context);
    let mut doc = match store::load(&path) {
        Ok(doc) => doc,
        Err(e) => return failure(request.id.clone(), ErrorCode::IoError, &e),
    };
    if let Err(e) = update(&mut doc) {
        return failure(request.id.clone(), ErrorCode::InvalidArgument, &e);
    }
    if let Err(e) = store::save(&path, &doc) {
        return failure(request.id.clone(), ErrorCode::InvalidArgument, &e);
    }
    ok(request, snapshot(context, &doc))
}

fn blocking(
    context: &Arc<CoreContext>,
    run: impl Fn(Request, Arc<CoreContext>) -> Frame + Send + Sync + 'static,
) -> Handler {
    let context = Arc::clone(context);
    let run = Arc::new(run);
    Arc::new(move |request: Request, _call| {
        let context = Arc::clone(&context);
        let run = Arc::clone(&run);
        Box::pin(async move {
            let id = request.id.clone();
            match tokio::task::spawn_blocking(move || run(request, context)).await {
                Ok(frame) => frame,
                Err(e) => failure(id, ErrorCode::IoError, &e.to_string()),
            }
        })
    })
}

fn load(request: Request, context: Arc<CoreContext>) -> Frame {
    let _guard = DOC_LOCK.lock();
    match store::load(&doc_path(&context)) {
        Ok(doc) => ok(&request, snapshot(&context, &doc)),
        Err(e) => failure(request.id.clone(), ErrorCode::IoError, &e),
    }
}

fn put_connection(request: Request, context: Arc<CoreContext>) -> Frame {
    let connection: Connection = match param(&request, "connection") {
        Ok(c) => c,
        Err(e) => return failure(request.id.clone(), ErrorCode::InvalidArgument, &e),
    };
    // Credential first: a saved connection that silently lost its key is worse than
    // a failed save the user can retry.
    if let Some(secret) = optional_str(&request, "credential") {
        if let Err(e) = store::set_credential(context.secrets.as_ref(), &connection.id, &secret) {
            return failure(
                request.id.clone(),
                ErrorCode::IoError,
                &format!("keychain: {e}"),
            );
        }
    }
    let id = connection.id.clone();
    let frame = mutate(&request, &context, |doc| {
        service::put_connection(doc, connection);
        Ok(())
    });
    // R5: a new key or edited endpoint may fix auth/credit/missing-model
    // failures; keep only the rate-limit rests.
    if frame_is_ok(&frame) {
        aeroric_core::local_router::config_routes::connection_changed(&id);
    }
    frame
}

fn set_credential(request: Request, context: Arc<CoreContext>) -> Frame {
    let (id, secret) = match (
        param::<String>(&request, "connectionId"),
        param::<String>(&request, "credential"),
    ) {
        (Ok(id), Ok(secret)) => (id, secret),
        (Err(e), _) | (_, Err(e)) => {
            return failure(request.id.clone(), ErrorCode::InvalidArgument, &e)
        }
    };
    let _guard = DOC_LOCK.lock();
    let doc = match store::load(&doc_path(&context)) {
        Ok(doc) => doc,
        Err(e) => return failure(request.id.clone(), ErrorCode::IoError, &e),
    };
    if !doc.connections.iter().any(|c| c.id == id) {
        return failure(
            request.id.clone(),
            ErrorCode::NotFound,
            "connection not found",
        );
    }
    // Empty string deletes (Q27: revoking a key takes effect immediately).
    if let Err(e) = store::set_credential(context.secrets.as_ref(), &id, &secret) {
        return failure(
            request.id.clone(),
            ErrorCode::IoError,
            &format!("keychain: {e}"),
        );
    }
    aeroric_core::local_router::config_routes::connection_changed(&id);
    ok(&request, snapshot(&context, &doc))
}

fn delete_connection(request: Request, context: Arc<CoreContext>) -> Frame {
    let id: String = match param(&request, "id") {
        Ok(id) => id,
        Err(e) => return failure(request.id.clone(), ErrorCode::InvalidArgument, &e),
    };
    let frame = mutate(&request, &context, |doc| {
        service::delete_connection(doc, &id)
    });
    // Only drop the key once the document no longer references the connection.
    if frame_is_ok(&frame) {
        let _ = store::delete_credential(context.secrets.as_ref(), &id);
        // C5: its tests go with it.
        let _ = test_record::forget(context.paths.data_dir(), &id);
    }
    frame
}

fn frame_is_ok(frame: &Frame) -> bool {
    matches!(frame, Frame::Success(_))
}

fn put_pool(request: Request, context: Arc<CoreContext>) -> Frame {
    let pool: Pool = match param(&request, "pool") {
        Ok(p) => p,
        Err(e) => return failure(request.id.clone(), ErrorCode::InvalidArgument, &e),
    };
    mutate(&request, &context, |doc| {
        service::put_pool(doc, pool);
        Ok(())
    })
}

fn delete_pool(request: Request, context: Arc<CoreContext>) -> Frame {
    let id: String = match param(&request, "id") {
        Ok(id) => id,
        Err(e) => return failure(request.id.clone(), ErrorCode::InvalidArgument, &e),
    };
    mutate(&request, &context, |doc| service::delete_pool(doc, &id))
}

fn put_config(request: Request, context: Arc<CoreContext>) -> Frame {
    let config: AgentConfig = match param(&request, "config") {
        Ok(c) => c,
        Err(e) => return failure(request.id.clone(), ErrorCode::InvalidArgument, &e),
    };
    mutate(&request, &context, |doc| service::put_config(doc, config))
}

fn delete_config(request: Request, context: Arc<CoreContext>) -> Frame {
    let id: String = match param(&request, "id") {
        Ok(id) => id,
        Err(e) => return failure(request.id.clone(), ErrorCode::InvalidArgument, &e),
    };
    mutate(&request, &context, |doc| service::delete_config(doc, &id))
}

/// For the new-session picker: models a config offers, and for one model which
/// channels can serve it and why the others cannot.
fn candidates(request: Request, context: Arc<CoreContext>) -> Frame {
    let config_id: String = match param(&request, "configId") {
        Ok(id) => id,
        Err(e) => return failure(request.id.clone(), ErrorCode::InvalidArgument, &e),
    };
    let _guard = DOC_LOCK.lock();
    let doc = match store::load(&doc_path(&context)) {
        Ok(doc) => doc,
        Err(e) => return failure(request.id.clone(), ErrorCode::IoError, &e),
    };
    let Some(config) = doc.config(&config_id) else {
        return failure(request.id.clone(), ErrorCode::NotFound, "config not found");
    };
    let config = &config;
    let models = routing::offered_models(&doc, config);
    let model = optional_str(&request, "model").unwrap_or_else(|| config.default_model.clone());
    let (available, excluded) = if model.trim().is_empty() {
        (Vec::new(), Vec::new())
    } else {
        routing::candidates(&doc, config, &model)
    };
    let excluded: Vec<Value> = excluded
        .into_iter()
        .map(|(id, reason)| json!({ "id": id, "reason": reason }))
        .collect();
    ok(
        &request,
        json!({ "models": models, "model": model, "candidates": available, "excluded": excluded }),
    )
}

/// Q134: reads the catalog only. Fetch runs outside the lock (network); the merge
/// re-reads the document under it so a concurrent edit is not overwritten.
fn fetch_models_handler(context: &Arc<CoreContext>) -> Handler {
    let context = Arc::clone(context);
    Arc::new(move |request: Request, _call| {
        let context = Arc::clone(&context);
        Box::pin(async move {
            if request.params.get("connection").is_some() {
                return fetch_models_for_draft(&context, &request).await;
            }
            let id: String = match param(&request, "connectionId") {
                Ok(id) => id,
                Err(e) => return failure(request.id.clone(), ErrorCode::InvalidArgument, &e),
            };
            let ctx = Arc::clone(&context);
            let lookup = id.clone();
            let prepared = tokio::task::spawn_blocking(move || {
                let _guard = DOC_LOCK.lock();
                let doc = store::load(&doc_path(&ctx))?;
                let connection = doc
                    .connections
                    .iter()
                    .find(|c| c.id == lookup)
                    .cloned()
                    .ok_or_else(|| "connection not found".to_string())?;
                let secret = store::get_credential(ctx.secrets.as_ref(), &lookup)?
                    .ok_or_else(|| "no credential stored for this connection".to_string())?;
                Ok::<_, String>((connection, secret))
            })
            .await;
            let (connection, secret) = match prepared {
                Ok(Ok(pair)) => pair,
                Ok(Err(e)) => return failure(request.id.clone(), ErrorCode::InvalidArgument, &e),
                Err(e) => return failure(request.id.clone(), ErrorCode::IoError, &e.to_string()),
            };
            let fetched = match fetch::fetch_models(&connection, &secret).await {
                Ok(models) => models,
                // A failed fetch never touches the saved catalog (Q134).
                Err(e) => return failure(request.id.clone(), ErrorCode::IoError, &e),
            };
            let ctx = Arc::clone(&context);
            let merged = tokio::task::spawn_blocking(move || {
                let _guard = DOC_LOCK.lock();
                let path = doc_path(&ctx);
                let mut doc = store::load(&path)?;
                let connection = doc
                    .connections
                    .iter_mut()
                    .find(|c| c.id == id)
                    .ok_or_else(|| "connection was deleted during fetch".to_string())?;
                let (added, kept) = service::merge_fetched_models(connection, &fetched);
                store::save(&path, &doc)?;
                Ok::<_, String>((snapshot(&ctx, &doc), added, kept, fetched.len()))
            })
            .await;
            match merged {
                Ok(Ok((snap, added, kept, total))) => ok(
                    &request,
                    json!({ "snapshot": snap, "fetched": total, "added": added, "kept": kept }),
                ),
                Ok(Err(e)) => failure(request.id.clone(), ErrorCode::IoError, &e),
                Err(e) => failure(request.id.clone(), ErrorCode::IoError, &e.to_string()),
            }
        })
    })
}

/// The editor's unsaved connection (cc-switch `fetch_models_for_config`):
/// fetch with the typed base URL and key, merge into the draft and hand it
/// back. Nothing is saved — the user still clicks 保存. An empty key falls
/// back to the one stored for this connection id.
async fn fetch_models_for_draft(context: &Arc<CoreContext>, request: &Request) -> Frame {
    let mut draft: Connection = match param(request, "connection") {
        Ok(draft) => draft,
        Err(e) => return failure(request.id.clone(), ErrorCode::InvalidArgument, &e),
    };
    let typed = optional_str(request, "credential").filter(|key| !key.trim().is_empty());
    let key = match typed {
        Some(key) => key,
        None => {
            let ctx = Arc::clone(context);
            let id = draft.id.clone();
            match tokio::task::spawn_blocking(move || {
                store::get_credential(ctx.secrets.as_ref(), &id)
            })
            .await
            {
                Ok(Ok(Some(key))) => key,
                Ok(Ok(None)) => {
                    return failure(
                        request.id.clone(),
                        ErrorCode::InvalidArgument,
                        "先填 API Key",
                    )
                }
                Ok(Err(e)) => return failure(request.id.clone(), ErrorCode::IoError, &e),
                Err(e) => return failure(request.id.clone(), ErrorCode::IoError, &e.to_string()),
            }
        }
    };
    let fetched = match fetch::fetch_models(&draft, &key).await {
        Ok(models) => models,
        Err(e) => return failure(request.id.clone(), ErrorCode::IoError, &e),
    };
    let (added, kept) = service::merge_fetched_models(&mut draft, &fetched);
    ok(
        request,
        json!({
            "connection": draft,
            "models": fetched,
            "fetched": fetched.len(),
            "added": added,
            "kept": kept,
        }),
    )
}

/// G: live cooldowns from the gateway (same process), for the pool page; R8:
/// tasks whose last answer came from a fallback model, for the session page;
/// R7: connections that refused replayed thinking, for the connection page.
/// `{connectionId}` → `{cleared}` (2026-10-29, 立即恢复).
fn login_harness(request: &Request) -> Option<Harness> {
    match request.params.get("harness").and_then(Value::as_str)? {
        "codex" => Some(Harness::Codex),
        "claude" => Some(Harness::Claude),
        _ => None,
    }
}

/// The login's model list for the session pickers: Codex asks its own
/// app-server (on the real login); Claude Code takes its stable aliases.
fn login_models(harness: Harness) -> Vec<ModelEntry> {
    let names: Vec<String> = match harness {
        Harness::Codex => aeroric_core::sessions::live::codex::models::builtin_models("codex")
            .and_then(Result::ok)
            .map(|models| {
                let mut models = models;
                models.sort_by_key(|m| !m.is_default);
                models.into_iter().map(|m| m.model).collect()
            })
            .unwrap_or_default(),
        _ => vec!["opus".into(), "sonnet".into(), "haiku".into()],
    };
    names
        .into_iter()
        .filter_map(|name| {
            serde_json::from_value(json!({"upstream_id": name, "enabled": true})).ok()
        })
        .collect()
}

/// 2026-10-30 (D4/D5): turn a harness's local login through the gateway on
/// or off. Turning it on the first time needs `accept: true` (the owner saw
/// the terms-and-risk notice); without it nothing changes and the answer
/// says `needsConsent`.
fn set_login_gateway(request: Request, context: Arc<CoreContext>) -> Frame {
    let Some(harness) = login_harness(&request) else {
        return failure(
            request.id.clone(),
            ErrorCode::InvalidArgument,
            "agentConnections.setLoginGateway requires params.harness: codex | claude",
        );
    };
    let enabled = request
        .params
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let accept = request
        .params
        .get("accept")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let path = doc_path(&context);
    let mut doc = match store::load(&path) {
        Ok(doc) => doc,
        Err(e) => return failure(request.id.clone(), ErrorCode::IoError, &e),
    };
    let Some(state) = doc.login_gateway.state_mut(harness) else {
        return failure(
            request.id.clone(),
            ErrorCode::InvalidArgument,
            "此 Harness 没有本机登录",
        );
    };
    if enabled && state.accepted_at.is_none() && !accept {
        return ok(&request, json!({ "needsConsent": true, "enabled": false }));
    }
    if enabled {
        if accept && state.accepted_at.is_none() {
            state.accepted_at = Some(chrono::Utc::now().to_rfc3339());
        }
        let models = login_models(harness);
        if !models.is_empty() {
            state.models = models;
        }
        if state.models.is_empty() {
            return failure(
                request.id.clone(),
                ErrorCode::Busy,
                "读不到本机登录的模型列表；请先确认 CLI 已登录，再重试",
            );
        }
    }
    state.enabled = enabled;
    if let Err(e) = store::save(&path, &doc) {
        return failure(request.id.clone(), ErrorCode::IoError, &e);
    }
    ok(
        &request,
        json!({ "needsConsent": false, "enabled": enabled }),
    )
}

/// What the details page shows for a login on the gateway: on or off, and
/// when its token expires. The login is only read while it is on (reading
/// Claude's keychain item asks macOS for access).
fn login_gateway_status(request: Request, context: Arc<CoreContext>) -> Frame {
    let Some(harness) = login_harness(&request) else {
        return failure(
            request.id.clone(),
            ErrorCode::InvalidArgument,
            "agentConnections.loginGatewayStatus requires params.harness: codex | claude",
        );
    };
    let doc = store::load(&doc_path(&context)).unwrap_or_default();
    let state = doc
        .login_gateway
        .state(harness)
        .cloned()
        .unwrap_or_default();
    let active = doc.login_gateway.active(harness);
    let (expires_at, problem) = if active {
        let credentials = login_credentials::shared();
        let peeked = tokio::runtime::Handle::try_current()
            .map(|h| h.block_on(login_credentials::peek(&credentials, harness)));
        match peeked {
            Ok(Ok(token)) => (token.expires_at_ms, None),
            Ok(Err(e)) => (None, Some(e.to_string())),
            Err(_) => (None, None),
        }
    } else {
        (None, None)
    };
    ok(
        &request,
        json!({
            "enabled": state.enabled,
            "accepted": state.accepted_at.is_some(),
            "active": active,
            "expiresAt": expires_at,
            "problem": problem,
            "models": state.models.iter().map(|m| m.upstream_id.clone()).collect::<Vec<_>>(),
        }),
    )
}

fn clear_cooldown(request: Request, _context: Arc<CoreContext>) -> Frame {
    let Some(id) = request
        .params
        .get("connectionId")
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
    else {
        return failure(
            request.id.clone(),
            ErrorCode::InvalidArgument,
            "agentConnections.clearCooldown requires params.connectionId",
        );
    };
    let cleared = aeroric_core::local_router::config_routes::clear_cooldowns(id);
    ok(&request, json!({ "cleared": cleared }))
}

fn status(request: Request, _context: Arc<CoreContext>) -> Frame {
    use aeroric_core::local_router::config_routes::{
        cooldown_report, downgrade_report, reasoning_stripped_report,
    };
    ok(
        &request,
        json!({
            "cooldowns": cooldown_report(),
            "downgrades": downgrade_report(),
            "reasoningStripped": reasoning_stripped_report(),
        }),
    )
}

/// G1: the user's own Codex / Claude Code login, read on demand; never tokens.
fn official_status(request: Request, _context: Arc<CoreContext>) -> Frame {
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else {
        return failure(request.id.clone(), ErrorCode::IoError, "HOME is not set");
    };
    let status = aeroric_core::agent_connections::official::detect(
        &home,
        |cli| !aeroric_core::platform::detect_path(cli).trim().is_empty(),
        claude_keychain_item_exists,
    );
    ok(&request, json!(status))
}

/// Whether the Claude Code credential item exists. Attributes only: without
/// `-w` the secret is never read, so no keychain prompt appears.
fn claude_keychain_item_exists() -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    std::process::Command::new("/usr/bin/security")
        .args(["find-generic-password", "-s", "Claude Code-credentials"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// G2: one tiny request through a connection, to prove key, URL and model.
fn test_connection_handler(context: &Arc<CoreContext>) -> Handler {
    let context = Arc::clone(context);
    Arc::new(move |request: Request, _call| {
        let context = Arc::clone(&context);
        Box::pin(async move {
            let (id, model) = match (
                param::<String>(&request, "connectionId"),
                param::<String>(&request, "model"),
            ) {
                (Ok(id), Ok(model)) => (id, model),
                (Err(e), _) | (_, Err(e)) => {
                    return failure(request.id.clone(), ErrorCode::InvalidArgument, &e)
                }
            };
            let ctx = Arc::clone(&context);
            let prepared = tokio::task::spawn_blocking(move || {
                let doc = store::load(&doc_path(&ctx))?;
                let connection = doc
                    .connections
                    .iter()
                    .find(|c| c.id == id)
                    .cloned()
                    .ok_or_else(|| "connection not found".to_string())?;
                let secret = store::get_credential(ctx.secrets.as_ref(), &id)?
                    .ok_or_else(|| "no credential stored for this connection".to_string())?;
                Ok::<_, String>((connection, secret))
            })
            .await;
            let (connection, secret) = match prepared {
                Ok(Ok(pair)) => pair,
                Ok(Err(e)) => return failure(request.id.clone(), ErrorCode::InvalidArgument, &e),
                Err(e) => return failure(request.id.clone(), ErrorCode::IoError, &e.to_string()),
            };
            // Chat Completions when offered (cheapest to read back), else the first.
            let protocol = test_record::test_protocol(&connection);
            // C5: the exit is decided once, as the gateway decides it; the
            // request goes out through it and the result is kept with it.
            let global = if connection.use_global_proxy {
                tokio::task::spawn_blocking(
                    aeroric_core::settings::model_detect::global_proxy_settings,
                )
                .await
                .unwrap_or_default()
            } else {
                Default::default()
            };
            let egress = test_record::Egress::of(&connection, protocol, &secret, &global);
            let proxy = aeroric_core::settings::model_detect::connection_proxy(
                connection.use_global_proxy,
                &global,
            );
            let (result, tools) = match proxy {
                Ok(proxy) => {
                    let result = aeroric_core::settings::model_detect::probe_connection_via(
                        &connection.base_url,
                        &secret,
                        &proxy,
                        protocol,
                        &model,
                    )
                    .await;
                    // 2026-12-12: only a connection that answers is asked to
                    // call a tool, once per protocol an Agent speaks.
                    let mut tools = Vec::new();
                    if result
                        .as_ref()
                        .is_ok_and(|p| (200..300).contains(&p.status))
                    {
                        for tool_protocol in test_record::tool_protocols(&connection) {
                            tools.push(
                                aeroric_core::settings::model_detect::probe_tool_call_via(
                                    &connection.base_url,
                                    &secret,
                                    &proxy,
                                    tool_protocol,
                                    &model,
                                )
                                .await,
                            );
                        }
                    }
                    (result, tools)
                }
                Err(e) => (Err(e), Vec::new()),
            };
            let record = test_record::TestRecord {
                connection_id: connection.id.clone(),
                model: model.clone(),
                at_ms: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or_default(),
                status: result.as_ref().map(|p| p.status).unwrap_or(0),
                elapsed_ms: result.as_ref().map(|p| p.elapsed_ms).unwrap_or(0),
                excerpt: match &result {
                    Ok(probe) => probe.excerpt.clone(),
                    Err(e) => e.chars().take(200).collect(),
                },
                egress: egress.unwrap_or_else(|_| test_record::Egress {
                    base_url: connection.base_url.trim().to_string(),
                    protocol: protocol.to_string(),
                    ..Default::default()
                }),
                tools: tools.clone(),
            };
            let data_dir = context.paths.data_dir().to_path_buf();
            let kept = record.clone();
            let _ = tokio::task::spawn_blocking(move || test_record::save(&data_dir, kept)).await;
            match result {
                Ok(probe) => ok(
                    &request,
                    json!({ "protocol": protocol, "probe": probe, "tools": tools, "test": record }),
                ),
                Err(e) => failure(request.id.clone(), ErrorCode::IoError, &e),
            }
        })
    })
}

fn wire_step(step: legacy_cleanup::CleanupStep) -> wire::CleanupStep {
    match step {
        legacy_cleanup::CleanupStep::RemoveProfile => wire::CleanupStep::RemoveProfile,
        legacy_cleanup::CleanupStep::QuarantineSidecar => wire::CleanupStep::QuarantineSidecar,
        legacy_cleanup::CleanupStep::QuarantineWrapper => wire::CleanupStep::QuarantineWrapper,
        legacy_cleanup::CleanupStep::DeleteOldSecrets => wire::CleanupStep::DeleteOldSecrets,
    }
}

fn wire_report(
    candidates: Vec<legacy_cleanup::CleanupCandidate>,
    quarantine_dir: Option<std::path::PathBuf>,
) -> Value {
    let candidates = candidates
        .into_iter()
        .map(|candidate| wire::Candidate {
            source: candidate.source,
            state: match candidate.state {
                legacy_cleanup::CandidateState::Eligible => wire::CandidateState::Eligible {},
                legacy_cleanup::CandidateState::Blocked { reason } => {
                    wire::CandidateState::Blocked { reason }
                }
                legacy_cleanup::CandidateState::Partial { remaining, reason } => {
                    wire::CandidateState::Partial {
                        remaining: remaining.into_iter().map(wire_step).collect(),
                        reason,
                    }
                }
                legacy_cleanup::CandidateState::Done => wire::CandidateState::Done {},
            },
        })
        .collect();
    // Only the batch name crosses the wire, never an absolute path (D4).
    let quarantine_batch = quarantine_dir
        .as_deref()
        .and_then(std::path::Path::file_name)
        .map(|name| name.to_string_lossy().into_owned());
    serde_json::to_value(wire::CleanupReport {
        schema_version: wire::SCHEMA_VERSION,
        candidates,
        quarantine_batch,
    })
    .unwrap_or(Value::Null)
}

/// Read-only. Holds `DOC_LOCK` so a concurrent config edit cannot interleave with
/// the verification it reports.
fn legacy_cleanup_plan(request: Request, context: Arc<CoreContext>) -> Frame {
    if !request.params.is_null() && request.params != json!({}) {
        return failure(
            request.id.clone(),
            ErrorCode::InvalidArgument,
            "agentConnections.legacyCleanup.plan takes no parameters",
        );
    }
    let _guard = DOC_LOCK.lock();
    match legacy_cleanup::plan_legacy_cleanup(&context) {
        Ok(plan) => ok(&request, wire_report(plan.candidates, None)),
        Err(e) => failure(request.id.clone(), ErrorCode::IoError, &e),
    }
}

/// Acts only on the confirmed ids that still verify (Q10/Q11). `DOC_LOCK` also
/// serializes applies: the cleanup journal is a single file.
fn legacy_cleanup_apply(request: Request, context: Arc<CoreContext>) -> Frame {
    let ids = match serde_json::from_value::<wire::ApplyRequest>(request.params.clone())
        .map_err(|e| format!("invalid legacy cleanup request: {e}"))
        .and_then(|parsed| parsed.validated_ids())
    {
        Ok(ids) => ids,
        Err(e) => return failure(request.id.clone(), ErrorCode::InvalidArgument, &e),
    };
    let _guard = DOC_LOCK.lock();
    match legacy_cleanup::apply_legacy_cleanup(&context, &ids) {
        Ok(outcome) => ok(
            &request,
            wire_report(outcome.candidates, outcome.quarantine_dir),
        ),
        Err(e) => failure(request.id.clone(), ErrorCode::IoError, &e),
    }
}

pub fn register_agent_connection_services(set: &mut ServiceSet, context: Arc<CoreContext>) {
    set.register("agentConnections.load", blocking(&context, load));
    set.register("agentConnections.status", blocking(&context, status));
    set.register(
        "agentConnections.clearCooldown",
        blocking(&context, clear_cooldown),
    );
    set.register(
        "agentConnections.setLoginGateway",
        blocking(&context, set_login_gateway),
    );
    set.register(
        "agentConnections.loginGatewayStatus",
        blocking(&context, login_gateway_status),
    );
    set.register(
        "agentConnections.officialStatus",
        blocking(&context, official_status),
    );
    set.register(
        "agentConnections.testConnection",
        test_connection_handler(&context),
    );
    set.register(
        "agentConnections.putConnection",
        blocking(&context, put_connection),
    );
    set.register(
        "agentConnections.setCredential",
        blocking(&context, set_credential),
    );
    set.register(
        "agentConnections.deleteConnection",
        blocking(&context, delete_connection),
    );
    set.register("agentConnections.putPool", blocking(&context, put_pool));
    set.register(
        "agentConnections.deletePool",
        blocking(&context, delete_pool),
    );
    set.register("agentConnections.putConfig", blocking(&context, put_config));
    set.register(
        "agentConnections.deleteConfig",
        blocking(&context, delete_config),
    );
    set.register(
        "agentConnections.candidates",
        blocking(&context, candidates),
    );
    set.register(
        "agentConnections.fetchModels",
        fetch_models_handler(&context),
    );
    set.register(wire::PLAN_METHOD, blocking(&context, legacy_cleanup_plan));
    set.register(wire::APPLY_METHOD, blocking(&context, legacy_cleanup_apply));
}
