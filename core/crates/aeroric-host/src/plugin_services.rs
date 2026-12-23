//! 2026-12-23: installing Claude Code plugins from the 扩展 page (`plugins.*`):
//! looking at one, installing or updating to what was shown, going back to the
//! version before. The work is core's (`extensions::plugin_store`). Turning a
//! plugin on and off, its projects, its confirmation and removing it are the
//! packs' (`packs.*`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use aeroric_core::context::CoreContext;
use aeroric_core::extensions::mcp_probe;
use aeroric_core::extensions::plugin_git::Network;
use aeroric_core::extensions::plugin_store::{self, PluginSource, Plugins, Store};
use aeroric_protocol::envelope::{Frame, Request};
use aeroric_protocol::packs::PackScope;
use serde::Deserialize;
use serde_json::json;

use crate::dispatcher::ServiceSet;
use crate::packs_services::{blocking, done, is_users, project_ids, read, reply};

pub const PREVIEW_METHOD: &str = "plugins.preview";
pub const INSTALL_METHOD: &str = "plugins.install";
pub const ROLL_BACK_METHOD: &str = "plugins.rollBack";
pub const CANCEL_METHOD: &str = "plugins.cancel";

/// `external_home`: the user's home, as for the pack services.
pub fn register_plugin_services(
    set: &mut ServiceSet,
    context: Arc<CoreContext>,
    external_home: Option<PathBuf>,
) {
    let home = external_home.unwrap_or_else(|| context.paths.user_home().to_path_buf());
    let plugins = Arc::new(Plugins::default());
    let on = |run: fn(&Request, &CoreContext, &Plugins, &Path) -> Frame| {
        let (plugins, home) = (Arc::clone(&plugins), home.clone());
        blocking(&context, move |request, context| {
            run(&request, &context, &plugins, &home)
        })
    };
    set.register(PREVIEW_METHOD, on(preview));
    set.register(INSTALL_METHOD, on(install));
    set.register(ROLL_BACK_METHOD, on(roll_back));
    set.register(CANCEL_METHOD, on(cancel));
}

fn store(context: &CoreContext) -> Store<'_> {
    Store {
        data_dir: context.paths.data_dir(),
        secrets: context.secrets.as_ref(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PreviewParams {
    source: PluginSource,
    run_id: String,
}

/// `plugins.preview {source, runId}` → [`plugin_store::PluginPreview`].
fn preview(request: &Request, context: &CoreContext, plugins: &Plugins, home: &Path) -> Frame {
    let p: PreviewParams = match read(request) {
        Ok(p) => p,
        Err(frame) => return *frame,
    };
    // The first read of the login shell can take seconds; a folder needs none.
    let online = !matches!(p.source, PluginSource::Folder { .. }) && is_users(home);
    let env = if online {
        mcp_probe::session_env()
    } else {
        Vec::new()
    };
    let network = Network::new(home, &env);
    reply(
        request,
        plugins.preview(store(context), &network, &p.source, &p.run_id),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InstallParams {
    preview_id: String,
    content_hash: String,
    #[serde(default)]
    scope: Option<PackScope>,
}

/// `plugins.install {previewId, contentHash, scope?}` → `{pack}`: the user
/// confirms what was shown.
fn install(request: &Request, context: &CoreContext, plugins: &Plugins, _home: &Path) -> Frame {
    let p: InstallParams = match read(request) {
        Ok(p) => p,
        Err(frame) => return *frame,
    };
    let result = project_ids(context).and_then(|registered| {
        plugins.install(
            store(context),
            &p.preview_id,
            &p.content_hash,
            p.scope.as_ref(),
            &registered,
        )
    });
    done(request, result.map(|pack| json!({ "pack": pack })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IdParams {
    id: String,
}

/// `plugins.rollBack {id}` → `{pack}`.
fn roll_back(request: &Request, context: &CoreContext, _plugins: &Plugins, _home: &Path) -> Frame {
    let p: IdParams = match read(request) {
        Ok(p) => p,
        Err(frame) => return *frame,
    };
    let result = plugin_store::roll_back(store(context), &p.id);
    done(request, result.map(|pack| json!({ "pack": pack })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RunParams {
    run_id: String,
}

/// `plugins.cancel {runId}` → `{cancelled}`: stops that preview, or lets go of
/// what it found; false when there is neither.
fn cancel(request: &Request, _context: &CoreContext, plugins: &Plugins, _home: &Path) -> Frame {
    let p: RunParams = match read(request) {
        Ok(p) => p,
        Err(frame) => return *frame,
    };
    done(
        request,
        Ok(json!({ "cancelled": plugins.cancel(&p.run_id) })),
    )
}
