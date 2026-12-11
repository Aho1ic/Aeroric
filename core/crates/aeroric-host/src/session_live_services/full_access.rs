//! 2026-12-11 (user): 设置 › 电脑和浏览器完全权限. When on, the Agent's
//! desktop and browser actions are approved without a card (see
//! [`crate::browser::service::FullAccessApprovals`]); off by default, and the
//! App asks for a second confirmation before turning it on.

use std::sync::Arc;

use aeroric_core::context::CoreContext;
use aeroric_core::settings::preferences;
use aeroric_protocol::envelope::{Frame, Request};
use aeroric_protocol::error::ErrorCode;
use serde_json::json;

use super::{blocking, failure, ok, params, Live};
use crate::dispatcher::ServiceSet;

pub const GET_METHOD: &str = "agent.fullAccess.get";
pub const SET_METHOD: &str = "agent.fullAccess.set";

/// Reads the switch each time, so a change applies to the next card.
pub(super) fn switch(context: &Arc<CoreContext>) -> Arc<dyn Fn() -> bool + Send + Sync> {
    let context = Arc::clone(context);
    Arc::new(move || enabled(&context))
}

fn enabled(context: &CoreContext) -> bool {
    let fields = aeroric_core::storage::load_settings(context)
        .ok()
        .and_then(|outcome| outcome.found());
    preferences::agent_full_access(fields.as_ref())
}

pub(super) fn install(set: &mut ServiceSet, live: &Arc<Live>) {
    set.register(GET_METHOD, blocking(live, get));
    set.register(SET_METHOD, blocking(live, update));
}

fn get(live: &Live, request: &Request) -> Frame {
    ok(request, json!({ "enabled": enabled(&live.context) }))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SetParams {
    enabled: bool,
}

fn update(live: &Live, request: &Request) -> Frame {
    let p: SetParams = match params(request) {
        Ok(p) => p,
        Err(frame) => return *frame,
    };
    match preferences::update_preference(
        &live.context,
        preferences::PreferenceUpdate::AgentFullAccess(p.enabled),
    ) {
        Ok(_) => {
            eprintln!(
                "[aeroric-host] 电脑和浏览器完全权限：{}",
                if p.enabled { "打开" } else { "关闭" }
            );
            ok(request, json!({ "enabled": p.enabled }))
        }
        Err(error) => failure(request.id.clone(), ErrorCode::IoError, &error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use crate::browser::service::FullAccessApprovals;
    use aeroric_core::sessions::live::Decision;

    fn options(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// Off asks as before; on takes the widest allow the card offers; a
    /// payment is still asked, bringing an App forward is not.
    #[test]
    fn full_access_answers_every_card_but_payments() {
        let app = options(&["allowOnce", "allowForSession", "deny"]);
        let auto = FullAccessApprovals::auto_decision;
        assert!(auto(false, "computer.app", &app).is_none());
        assert!(matches!(
            auto(true, "computer.app", &app),
            Some(Decision::AllowForSession)
        ));
        assert!(matches!(
            auto(true, "browser.commit", &options(&["allowOnce", "deny"])),
            Some(Decision::AllowOnce)
        ));
        let mac_only = options(&["allowOnce", "deny", "macOnly"]);
        assert!(auto(true, "browser.commit", &mac_only).is_none());
        assert!(auto(true, "computer.commit", &mac_only).is_none());
        assert!(matches!(
            auto(true, "computer.foreground", &mac_only),
            Some(Decision::AllowOnce)
        ));
    }
}
