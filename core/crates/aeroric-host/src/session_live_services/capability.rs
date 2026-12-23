//! R1-3a (2026-11-03): the capability table and the expired logins for the
//! App (Q-S11), and how a task's login is named.

use std::sync::Arc;

use aeroric_core::sessions::live::capabilities;
use aeroric_core::sessions::live::login::LoginKey;
use aeroric_core::tasks::executor::WorkingDirectory;
use aeroric_core::tasks::launch_plan::working_directory;
use aeroric_core::tasks::session_owner::launch_family_of;
use aeroric_protocol::envelope::{Frame, Request};
use aeroric_protocol::live_capability::{self as wire, CapabilitiesParams, Place};
use aeroric_protocol::task::ProtocolFamily;
use serde_json::{json, Value};

use super::{blocking, ok, params, Live};
use crate::dispatcher::ServiceSet;

pub(super) fn install(set: &mut ServiceSet, live: &Arc<Live>) {
    let logins = live.executor.logins();
    logins.set_dir(live.context.paths.data_dir());
    // C8: each launch's tools are kept beside the data.
    live.executor
        .tool_log()
        .set_dir(live.context.paths.data_dir().to_path_buf());
    // H1: and what each launch had on each surface.
    live.executor
        .surface_log()
        .set_dir(live.context.paths.data_dir().to_path_buf());
    // H4: per-message recall keeps its mode and decisions beside the data.
    live.executor
        .recall()
        .set_dir(live.context.paths.data_dir().to_path_buf());
    set.register(RECALL_MODE_METHOD, blocking(live, recall_mode));
    set.register(RECALL_DECISIONS_METHOD, blocking(live, recall_decisions));
    // H8: the tiers of the automatic behaviours, and 退回.
    set.register(ROLLOUT_LIST_METHOD, blocking(live, rollout_list));
    set.register(ROLLOUT_SET_METHOD, blocking(live, rollout_set));
    set.register(ROLLOUT_REVERT_METHOD, blocking(live, rollout_revert));
    // H6: each launch on this Mac is given the capability packs' servers.
    live.executor.set_packs(
        live.context.paths.data_dir().to_path_buf(),
        Arc::clone(&live.context.secrets),
    );
    let weak = Arc::downgrade(live);
    logins.set_resolver(move |task| weak.upgrade().and_then(|live| login_key(&live, task)));
    set.register(
        wire::CAPABILITIES_METHOD,
        blocking(live, session_capabilities),
    );
    set.register(wire::LOGIN_STATE_METHOD, blocking(live, login_state));
}

/// `session.capabilities {family, place?, taskId?}`: the whole table; C8:
/// with a task, the tools its latest launch had (none kept: no `tools`);
/// H1: and its surfaces (none kept: no `surfaces`).
fn session_capabilities(live: &Live, request: &Request) -> Frame {
    let p: CapabilitiesParams = match params(request) {
        Ok(p) => p,
        Err(frame) => return *frame,
    };
    let table = capabilities::table(p.family, p.place.unwrap_or(Place::Local));
    let mut reply = json!({"family": p.family, "capabilities": table});
    if let Some(tools) = p
        .task_id
        .as_deref()
        .and_then(|task| live.executor.tool_log().latest(task))
    {
        reply["tools"] = json!(tools);
    }
    if let Some(surfaces) = p
        .task_id
        .as_deref()
        .and_then(|task| live.executor.surface_log().latest(task))
    {
        reply["surfaces"] = json!(surfaces);
    }
    ok(request, reply)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LoginParams {
    #[serde(default)]
    task_id: Option<String>,
}

/// `login.state {taskId?}`: expired logins; with a task, only its own.
fn login_state(live: &Live, request: &Request) -> Frame {
    let p: LoginParams = match params(request) {
        Ok(p) => p,
        Err(frame) => return *frame,
    };
    let logins = live.executor.logins();
    let mut expired: Vec<wire::ExpiredLogin> = match p.task_id {
        Some(task) => logins.of_task(&task).into_iter().collect(),
        None => logins.list(),
    };
    for login in &mut expired {
        relabel(live, login);
    }
    ok(request, json!({ "expired": expired }))
}

/// 目检 1202b: the label is written when the login fails; one recorded
/// before the Agent config was named (or renamed since) shows the name it
/// has now.
fn relabel(live: &Live, login: &mut wire::ExpiredLogin) {
    let Some(id) = login.config_id.as_deref() else {
        return;
    };
    if !login.label.ends_with("· Agent 配置）") {
        return;
    }
    let (Some(name), Some(at)) = (config_label(live, id), login.label.rfind('（')) else {
        return;
    };
    login.label = format!("{name}{}", &login.label[at..]);
}

/// A task's login: family, where it runs, and whose credentials.
/// The Agent config's own name, so the bar says which one to fix.
fn config_label(live: &Live, id: &str) -> Option<String> {
    use aeroric_core::agent_connections::store;
    let doc = store::load(&store::document_path(live.context.paths.data_dir())).ok()?;
    // 目检 1202a: `config` also knows the derived `via-<harness>-…` ids the
    // new-session picker offers per connection, which are never stored.
    doc.config(id)
        .map(|c| c.label)
        .filter(|label| !label.trim().is_empty())
}

fn login_key(live: &Live, task_id: &str) -> Option<LoginKey> {
    let (project, record) = live.record(task_id)?;
    let family = launch_family_of(&record, live.families.as_ref());
    let name = match family {
        ProtocolFamily::Codex => "Codex",
        ProtocolFamily::Claude => "Claude",
        ProtocolFamily::Omp => "omp",
        ProtocolFamily::Dsh => return None,
    };
    let config = record
        .get("agentConfigId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string);
    let connection = match working_directory(&record, &project) {
        Some(WorkingDirectory::Ssh { connection_id, .. }) => Some(connection_id),
        _ => None,
    };
    let place = connection
        .as_deref()
        .map_or_else(|| "本机".to_string(), |c| format!("远程 {c}"));
    // R2-1 目检: `via-<agent>-login` is the agent's own login through the
    // gateway — named and fixed like the own login.
    let own_via_gateway = config.as_deref() == Some(&format!("via-{}-login", name.to_lowercase()));
    let label = match config.as_deref() {
        Some(_) if own_via_gateway => format!("{name}（{place} · 本机登录经网关）"),
        Some(id) => format!(
            "{}（{place} · Agent 配置）",
            config_label(live, id).unwrap_or_else(|| name.to_string())
        ),
        None => format!("{name}（{place}）"),
    };
    // The agent's own login: what to run to sign in again (it opens a
    // browser or asks in its own screen; Aeroric never sees the credentials).
    let command = (config.is_none() || own_via_gateway).then(|| {
        match family {
            ProtocolFamily::Codex => "codex login",
            ProtocolFamily::Claude => "claude",
            _ => "omp",
        }
        .to_string()
    });
    Some(LoginKey {
        id: format!(
            "{}|{}|{}",
            name.to_lowercase(),
            connection.as_deref().unwrap_or("local"),
            config.as_deref().unwrap_or("own")
        ),
        family,
        label,
        command,
        config_id: config,
        connection_id: connection,
    })
}

/// H4: `recall.mode {mode?}` reads (or sets: `off`, `candidate`,
/// `described`, `on`) per-message recall's mode — H8: its tier.
pub const RECALL_MODE_METHOD: &str = "recall.mode";
/// H4: `recall.decisions {taskId}`: what recall decided for each message.
pub const RECALL_DECISIONS_METHOD: &str = "recall.decisions";

fn recall_mode(live: &Live, request: &Request) -> Frame {
    use aeroric_core::sessions::live::recall::RecallMode;
    let log = live.executor.recall();
    if let Some(value) = request.params.get("mode") {
        let Ok(mode) = serde_json::from_value::<RecallMode>(value.clone()) else {
            return crate::dispatcher::failure(
                request.id.clone(),
                aeroric_protocol::error::ErrorCode::InvalidArgument,
                "recall.mode takes off, candidate, described or on",
            );
        };
        if let Err(why) = log.set_mode(mode) {
            return crate::dispatcher::failure(
                request.id.clone(),
                aeroric_protocol::error::ErrorCode::IoError,
                &why,
            );
        }
    }
    ok(request, serde_json::json!({ "mode": log.mode() }))
}

fn recall_decisions(live: &Live, request: &Request) -> Frame {
    let Some(task) = request
        .params
        .get("taskId")
        .and_then(serde_json::Value::as_str)
    else {
        return crate::dispatcher::failure(
            request.id.clone(),
            aeroric_protocol::error::ErrorCode::InvalidArgument,
            "recall.decisions requires taskId",
        );
    };
    ok(
        request,
        serde_json::json!({ "decisions": live.executor.recall().decisions(task) }),
    )
}

/// H8: `rollout.list {}` — every automatic behaviour with a tier: recall,
/// each accepted learned skill, and any other moved or counted.
pub const ROLLOUT_LIST_METHOD: &str = "rollout.list";
/// H8: `rollout.set {id, tier}` (`off`, `candidate`, `described`,
/// `default`); the tier left is kept for 退回.
pub const ROLLOUT_SET_METHOD: &str = "rollout.set";
/// H8: `rollout.revert {id}`: back to the tier before the last move, or one
/// tier down.
pub const ROLLOUT_REVERT_METHOD: &str = "rollout.revert";

fn rollout_list(live: &Live, request: &Request) -> Frame {
    use aeroric_core::sessions::live::rollout;
    let tiers = live.executor.recall().rollout();
    let data_dir = live.context.paths.data_dir();
    let mut ids = vec![rollout::RECALL.to_string()];
    ids.extend(
        aeroric_core::extensions::builtin_skills::learned_described(data_dir)
            .into_iter()
            .map(|(name, _)| rollout::skill_id(&name)),
    );
    ids.extend(tiers.features().into_iter().map(|f| f.id));
    let mut seen = std::collections::HashSet::new();
    let features: Vec<_> = ids
        .into_iter()
        .filter(|id| seen.insert(id.clone()))
        .map(|id| tiers.feature(&id))
        .collect();
    ok(request, serde_json::json!({ "features": features }))
}

fn rollout_id(request: &Request) -> Result<String, Box<Frame>> {
    request
        .params
        .get("id")
        .and_then(serde_json::Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            Box::new(crate::dispatcher::failure(
                request.id.clone(),
                aeroric_protocol::error::ErrorCode::InvalidArgument,
                "需要 id",
            ))
        })
}

fn rollout_answer(request: &Request, result: Result<impl serde::Serialize, String>) -> Frame {
    match result {
        Ok(feature) => ok(request, serde_json::json!({ "feature": feature })),
        Err(why) => crate::dispatcher::failure(
            request.id.clone(),
            aeroric_protocol::error::ErrorCode::InvalidArgument,
            &why,
        ),
    }
}

fn rollout_set(live: &Live, request: &Request) -> Frame {
    use aeroric_core::sessions::live::rollout::Tier;
    let id = match rollout_id(request) {
        Ok(id) => id,
        Err(frame) => return *frame,
    };
    let Some(tier) = request
        .params
        .get("tier")
        .and_then(|v| serde_json::from_value::<Tier>(v.clone()).ok())
    else {
        return crate::dispatcher::failure(
            request.id.clone(),
            aeroric_protocol::error::ErrorCode::InvalidArgument,
            "tier 取 off、candidate、described 或 default",
        );
    };
    rollout_answer(
        request,
        live.executor
            .recall()
            .rollout()
            .set(&id, tier, super::now_ms()),
    )
}

fn rollout_revert(live: &Live, request: &Request) -> Frame {
    let id = match rollout_id(request) {
        Ok(id) => id,
        Err(frame) => return *frame,
    };
    rollout_answer(request, live.executor.recall().rollout().revert(&id))
}
