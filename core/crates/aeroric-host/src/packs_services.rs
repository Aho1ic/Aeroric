//! H6 step 3 (2026-11-21): the 能力包 page's methods (`packs.*`). What each
//! launch gets is decided in core (`extensions::packs`); these only read and
//! change the packs on disk.
//!
//! 2026-12-22: the 扩展 page's other methods too — testing a server, bringing
//! servers in from elsewhere (`packs.*`), and the hooks and Claude Code plugins
//! it lists (`extensions.*`). The user's own Claude Code and Codex files are
//! read when one of these asks, never before and never written; `packs.list`
//! takes only names, of the servers in the user's Codex and of the variables an
//! omp would have.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use aeroric_core::context::CoreContext;
use aeroric_core::extensions::mcp_import::{self, Source};
use aeroric_core::extensions::user_config::UserHomes;
use aeroric_core::extensions::{builtin_skills, hook_list, mcp_probe, pack_store, plugin_list};
use aeroric_core::projects::mutations;
use aeroric_protocol::envelope::{Frame, Request};
use aeroric_protocol::error::ErrorCode;
use aeroric_protocol::packs::{PackScope, PackServer, ServerSource, ServerTest, TestStage};
use aeroric_protocol::ProjectTarget;
use parking_lot::Mutex;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::dispatcher::{failure, Handler, ServiceSet};
use crate::services::ok;

pub const LIST_METHOD: &str = "packs.list";
pub const SAVE_SERVER_METHOD: &str = "packs.saveServer";
pub const SAVE_HOOK_METHOD: &str = "packs.saveHook";
pub const IMPORT_METHOD: &str = "packs.import";
pub const SET_ENABLED_METHOD: &str = "packs.setEnabled";
pub const SET_CONFIRMED_METHOD: &str = "packs.setConfirmed";
pub const SET_SCOPE_METHOD: &str = "packs.setScope";
pub const REMOVE_METHOD: &str = "packs.remove";
pub const TEST_SERVER_METHOD: &str = "packs.testServer";
pub const CANCEL_TEST_METHOD: &str = "packs.cancelTest";
pub const PREVIEW_SERVERS_METHOD: &str = "packs.previewServers";
pub const ADD_SERVERS_METHOD: &str = "packs.addServers";
pub const HOOKS_METHOD: &str = "extensions.hooks";
pub const PLUGINS_METHOD: &str = "extensions.plugins";

/// `external_home`: the user's home, as for the settings services; the shared
/// context's own is `/` in the app.
pub fn register_pack_services(
    set: &mut ServiceSet,
    context: Arc<CoreContext>,
    external_home: Option<PathBuf>,
) {
    let home = external_home.unwrap_or_else(|| context.paths.user_home().to_path_buf());
    let tests = Arc::new(Tests::default());
    set.register(
        TEST_SERVER_METHOD,
        test_server(&context, &home, Arc::clone(&tests)),
    );
    set.register(
        CANCEL_TEST_METHOD,
        Arc::new(move |request, _call| {
            let frame = cancel_test(&request, &tests);
            Box::pin(async move { frame })
        }),
    );
    let at_home = |run: fn(&Request, &CoreContext, &Path) -> Frame| {
        let home = home.clone();
        blocking(&context, move |request, context| {
            run(&request, &context, &home)
        })
    };
    set.register(PREVIEW_SERVERS_METHOD, at_home(preview_servers));
    set.register(ADD_SERVERS_METHOD, at_home(add_servers));
    set.register(HOOKS_METHOD, at_home(hooks));
    set.register(PLUGINS_METHOD, at_home(plugins));
    set.register(LIST_METHOD, at_home(list));
    set.register(SAVE_SERVER_METHOD, blocking(&context, save_server));
    set.register(SAVE_HOOK_METHOD, blocking(&context, save_hook));
    set.register(IMPORT_METHOD, blocking(&context, import));
    set.register(SET_ENABLED_METHOD, blocking(&context, set_enabled));
    set.register(SET_CONFIRMED_METHOD, blocking(&context, set_confirmed));
    set.register(SET_SCOPE_METHOD, blocking(&context, set_scope));
    set.register(REMOVE_METHOD, blocking(&context, remove));
}

pub(crate) fn blocking(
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

fn invalid(request: &Request, message: &str) -> Frame {
    failure(request.id.clone(), ErrorCode::InvalidArgument, message)
}

pub(crate) fn done(request: &Request, result: Result<Value, String>) -> Frame {
    match result {
        Ok(value) => ok(request, value),
        Err(message) => failure(request.id.clone(), ErrorCode::InvalidArgument, &message),
    }
}

/// `packs.list` → `{packs: [{pack, trusted, places: [{place, items}]}], broken}`.
fn list(request: &Request, context: &CoreContext, home: &Path) -> Frame {
    let view = project_ids(context).map(|registered| {
        let omp = match is_users(home) {
            true => crate::live::omp_variables(None, None),
            false => BTreeSet::new(),
        };
        pack_store::overview(
            context.paths.data_dir(),
            context.secrets.as_ref(),
            &user_homes(home),
            &registered,
            &omp,
        )
    });
    reply(request, view)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SaveParams {
    server: PackServer,
    #[serde(default)]
    replace: bool,
    #[serde(default)]
    scope: Option<PackScope>,
}

/// `packs.saveServer {server, replace?, scope?}`: add a server of the user's
/// own, or with `replace` change the one of that name. Without `scope` a new
/// one is for every project, and one that exists stays for those it had.
fn save_server(request: Request, context: Arc<CoreContext>) -> Frame {
    let p: SaveParams = match read(&request) {
        Ok(p) => p,
        Err(frame) => return *frame,
    };
    let result = project_ids(&context).and_then(|registered| {
        pack_store::save_server(
            context.paths.data_dir(),
            context.secrets.as_ref(),
            p.server,
            p.replace,
            p.scope.as_ref(),
            &registered,
        )
    });
    done(&request, result.map(|pack| json!({ "pack": pack })))
}

/// `packs.saveHook {id?, name, events, matcher?, command, timeoutSecs?, scope?}`
/// → `{pack}`: add a hook of the user's own, or with `id` replace that one. It
/// stays on or off, and without `scope` for the projects it had.
fn save_hook(request: Request, context: Arc<CoreContext>) -> Frame {
    let hook: pack_store::OwnHook = match read(&request) {
        Ok(hook) => hook,
        Err(frame) => return *frame,
    };
    let result = project_ids(&context)
        .and_then(|registered| pack_store::save_hook(context.paths.data_dir(), hook, &registered));
    done(&request, result.map(|pack| json!({ "pack": pack })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScopeParams {
    id: String,
    scope: PackScope,
}

/// `packs.setScope {id, scope}` → `{projects}`: the ids of the only projects
/// the pack is for, null for every project.
fn set_scope(request: Request, context: Arc<CoreContext>) -> Frame {
    let p: ScopeParams = match read(&request) {
        Ok(p) => p,
        Err(frame) => return *frame,
    };
    let result = project_ids(&context).and_then(|registered| {
        pack_store::set_scope(context.paths.data_dir(), &p.id, &p.scope, &registered)
    });
    done(&request, result.map(|ids| json!({ "projects": ids })))
}

/// `packs.import {path}`: copy a pack folder in, unconfirmed.
fn import(request: Request, context: Arc<CoreContext>) -> Frame {
    let Some(path) = request.params.get("path").and_then(Value::as_str) else {
        return invalid(&request, "packs.import requires a path");
    };
    let path = PathBuf::from(path);
    if !path.is_absolute() || !path.is_dir() {
        return invalid(&request, "packs.import requires an existing folder");
    }
    let result = pack_store::import(context.paths.data_dir(), context.secrets.as_ref(), &path)
        .map(|pack| json!({ "pack": pack }));
    done(&request, result)
}

fn id_and_flag(request: &Request, flag: &str) -> Option<(String, bool)> {
    let id = request.params.get("id").and_then(Value::as_str)?;
    let on = request.params.get(flag).and_then(Value::as_bool)?;
    Some((id.to_string(), on))
}

/// `packs.setEnabled {id, enabled}`.
fn set_enabled(request: Request, context: Arc<CoreContext>) -> Frame {
    let Some((id, enabled)) = id_and_flag(&request, "enabled") else {
        return invalid(&request, "packs.setEnabled requires id and enabled");
    };
    let result = pack_store::set_enabled(context.paths.data_dir(), &id, enabled)
        .map(|()| json!({ "enabled": enabled }));
    done(&request, result)
}

/// `packs.setConfirmed {id, confirmed}`: the user confirms (or withdraws)
/// a pack's source; its servers and handlers run only when confirmed.
fn set_confirmed(request: Request, context: Arc<CoreContext>) -> Frame {
    let Some((id, confirmed)) = id_and_flag(&request, "confirmed") else {
        return invalid(&request, "packs.setConfirmed requires id and confirmed");
    };
    let result = pack_store::set_confirmed(context.paths.data_dir(), &id, confirmed)
        .map(|()| json!({ "confirmed": confirmed }));
    done(&request, result)
}

/// `packs.remove {id}`: the pack's folder goes to the Trash, and its keys leave
/// the vault.
fn remove(request: Request, context: Arc<CoreContext>) -> Frame {
    let Some(id) = request.params.get("id").and_then(Value::as_str) else {
        return invalid(&request, "packs.remove requires an id");
    };
    let result = pack_store::remove(
        context.paths.data_dir(),
        context.secrets.as_ref(),
        id,
        &builtin_skills::move_to_trash,
    )
    .map(|()| json!({ "removed": id }));
    done(&request, result)
}

pub(crate) fn read<T: DeserializeOwned>(request: &Request) -> Result<T, Box<Frame>> {
    serde_json::from_value(request.params.clone()).map_err(|_| {
        Box::new(invalid(
            request,
            &format!("{}: the parameters do not have its shape", request.method),
        ))
    })
}

pub(crate) fn reply<T: Serialize>(request: &Request, result: Result<T, String>) -> Frame {
    done(
        request,
        result.and_then(|value| serde_json::to_value(value).map_err(|e| e.to_string())),
    )
}

/// The login shell is the user's: it is asked only about their own home, and
/// never about one a test made up.
pub(crate) fn is_users(home: &Path) -> bool {
    aeroric_core::settings::home_dir().as_deref() == Some(home)
}

/// Where the user's own Claude Code and Codex keep their settings. The login
/// shell can move them.
fn user_homes(home: &Path) -> UserHomes {
    if is_users(home) {
        UserHomes::in_login_shell(home, aeroric_core::settings::get_login_shell_env())
    } else {
        UserHomes::in_home(home)
    }
}

/// The ids of the registered projects.
pub(crate) fn project_ids(context: &CoreContext) -> Result<Vec<String>, String> {
    let projects = aeroric_core::storage::load_projects(context).map_err(|e| e.to_string())?;
    let ids = projects
        .iter()
        .filter_map(|record| mutations::text(record, "id"));
    Ok(ids.map(str::to_string).collect())
}

/// A registered project's folder on this Mac; never a path the caller makes up.
fn project_dir(context: &CoreContext, id: &str) -> Result<PathBuf, String> {
    let projects = aeroric_core::storage::load_projects(context).map_err(|e| e.to_string())?;
    let record = projects
        .iter()
        .find(|record| mutations::text(record, "id") == Some(id))
        .ok_or("没有这个项目")?;
    match mutations::resolve_location(record) {
        ProjectTarget::Local { path } if Path::new(&path).is_dir() => Ok(PathBuf::from(path)),
        ProjectTarget::Local { path } => Err(format!("项目的文件夹不在了：{path}")),
        _ => Err("项目不在这台 Mac 上，读不到它的文件".into()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SourceParams {
    source: ServerSource,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AddParams {
    source: ServerSource,
    names: Vec<String>,
}

/// Run `then` on what `source` names.
fn with_source<T>(
    context: &CoreContext,
    source: &ServerSource,
    then: impl FnOnce(&Source) -> Result<T, String>,
) -> Result<T, String> {
    match source {
        ServerSource::Text { text } => then(&Source::Text(text)),
        ServerSource::Claude => then(&Source::Claude),
        ServerSource::Codex => then(&Source::Codex),
        ServerSource::Project { project_id } => then(&Source::Project {
            id: project_id,
            folder: &project_dir(context, project_id)?,
        }),
    }
}

/// `packs.previewServers {source}` → `{servers, origin?}`, keys masked.
fn preview_servers(request: &Request, context: &CoreContext, home: &Path) -> Frame {
    let p: SourceParams = match read(request) {
        Ok(p) => p,
        Err(frame) => return *frame,
    };
    let result = with_source(context, &p.source, |source| {
        mcp_import::preview(context.paths.data_dir(), &user_homes(home), source)
    });
    reply(request, result)
}

/// `packs.addServers {source, names}` → `{added, failed}`.
fn add_servers(request: &Request, context: &CoreContext, home: &Path) -> Frame {
    let p: AddParams = match read(request) {
        Ok(p) => p,
        Err(frame) => return *frame,
    };
    let result = with_source(context, &p.source, |source| {
        mcp_import::add(
            context.paths.data_dir(),
            context.secrets.as_ref(),
            &user_homes(home),
            source,
            &p.names,
        )
    });
    reply(request, result)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HooksParams {
    #[serde(default)]
    project_id: Option<String>,
}

/// `extensions.hooks {projectId?}` → `{groups}`: with a project, its files too.
fn hooks(request: &Request, context: &CoreContext, home: &Path) -> Frame {
    let p: HooksParams = match read(request) {
        Ok(p) => p,
        Err(frame) => return *frame,
    };
    let id = p.project_id.as_deref();
    let folder = id.map(|id| project_dir(context, id)).transpose();
    let result = folder.and_then(|folder| {
        Ok(hook_list::list(
            context.paths.data_dir(),
            &user_homes(home),
            id.zip(folder.as_deref()),
            &project_ids(context)?,
        ))
    });
    reply(request, result)
}

/// `extensions.plugins {}` → `{plugins, problem?}`.
fn plugins(request: &Request, _context: &CoreContext, home: &Path) -> Frame {
    reply(request, Ok(plugin_list::list(&user_homes(home))))
}

/// The tests running now, by the page's `runId`.
#[derive(Default)]
struct Tests {
    running: Mutex<HashMap<String, watch::Sender<bool>>>,
}

/// One running test; leaves the list when it ends, however it ends.
struct Running {
    tests: Arc<Tests>,
    id: String,
    cancel: watch::Receiver<bool>,
}

impl Tests {
    fn begin(self: &Arc<Self>, id: &str) -> Option<Running> {
        let mut running = self.running.lock();
        if running.contains_key(id) {
            return None;
        }
        let (stop, cancel) = watch::channel(false);
        running.insert(id.to_string(), stop);
        Some(Running {
            tests: Arc::clone(self),
            id: id.to_string(),
            cancel,
        })
    }

    fn cancel(&self, id: &str) -> bool {
        self.running
            .lock()
            .get(id)
            .is_some_and(|stop| stop.send(true).is_ok())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.tests.running.lock().remove(&self.id);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TestParams {
    pack: String,
    server: String,
    run_id: String,
}

/// `packs.testServer {pack, server, runId}` → [`ServerTest`]. A server that
/// fails is an answer; one that may not be started is refused.
fn test_server(context: &Arc<CoreContext>, home: &Path, tests: Arc<Tests>) -> Handler {
    let context = Arc::clone(context);
    let home = home.to_path_buf();
    Arc::new(move |request: Request, _call| {
        let (context, home, tests) = (Arc::clone(&context), home.clone(), Arc::clone(&tests));
        Box::pin(async move {
            let p: TestParams = match read(&request) {
                Ok(p) => p,
                Err(frame) => return *frame,
            };
            let Some(running) = tests.begin(&p.run_id) else {
                return invalid(&request, "这次测试已经在跑");
            };
            let mut cancel = running.cancel.clone();
            // The first read of the login shell can take seconds.
            let ready = tokio::task::spawn_blocking(move || {
                let secrets = context.secrets.as_ref();
                pack_store::server_to_test(context.paths.data_dir(), secrets, &p.pack, &p.server)
                    .map(|server| (server, mcp_probe::session_env()))
            });
            let (server, env) = tokio::select! {
                ready = ready => match ready {
                    Ok(Ok(ready)) => ready,
                    Ok(Err(why)) => return invalid(&request, &why),
                    Err(e) => return failure(request.id, ErrorCode::IoError, &e.to_string()),
                },
                _ = cancel.changed() => return reply(&request, Ok(cancelled_before_start())),
            };
            let limit = mcp_probe::TIME_LIMIT;
            let test = mcp_probe::probe(&server, &env, &home, limit, cancel).await;
            reply(&request, Ok(test))
        })
    })
}

fn cancelled_before_start() -> ServerTest {
    ServerTest {
        ok: false,
        stage: TestStage::Start,
        elapsed_ms: 0,
        tools: Vec::new(),
        server_name: None,
        server_version: None,
        error: None,
        stderr: None,
        cancelled: true,
    }
}

/// `packs.cancelTest {runId}` → `{cancelled}`: false when it is not running.
fn cancel_test(request: &Request, tests: &Tests) -> Frame {
    let Some(id) = request.params.get("runId").and_then(Value::as_str) else {
        return invalid(request, "packs.cancelTest requires a runId");
    };
    ok(request, json!({ "cancelled": tests.cancel(id) }))
}
