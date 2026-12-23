//! The methods a host really offers are the rows of `aeroric_protocol::methods`:
//! the host wired as the app's `serve` wires it has the `Product` rows, and
//! one handed every port offers all of them. Both ways round, so a method
//! without a row fails here as much as a row without a method.
//!
//! The hosts run on scratch folders and start no agent, `caffeinate` or sampler.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use aeroric_core::adapters::CapabilityProbe;
use aeroric_core::context::CoreContext;
use aeroric_core::events::EventLog;
use aeroric_core::location::{StorageLocation, StorageLocationProbe, VolumeKind};
use aeroric_core::maintenance::updates::TargetPlatform;
use aeroric_core::maintenance::{GitHubRelease, MaintenanceHost, WeeklyReportTask};
use aeroric_core::paths::AppPaths;
use aeroric_core::runtime::registry::TaskRegistry;
use aeroric_core::sessions::live::claude::driver::ClaudeLauncher;
use aeroric_core::sessions::live::codex::server::Launcher;
use aeroric_core::sessions::live::executor::{
    ClaudeKey, Route, Routing, ServerKey, StructuredExecutor,
};
use aeroric_core::storage_lock::LeaseOwner;
use aeroric_core::tasks::cleanup::LocalCalendar;
use aeroric_core::tasks::{AgentFamilies, ProtocolFamily, TaskService};
use aeroric_core::terminal::pty::TerminalService;
use aeroric_host::adapter_services::AdapterInjection;
use aeroric_host::dispatcher::{HostServices, HostWiring, RemotePlaneInjection};
use aeroric_host::executor::{CliPtyExecutor, RegistryLiveRuns};
use aeroric_host::keep_awake::{HeldAssertion, PowerAssertion};
use aeroric_host::live::TaskServiceSink;
use aeroric_host::lsp_services::LspServerInjection;
use aeroric_protocol::methods::{Offer, METHODS};

struct LocalProbe;

impl StorageLocationProbe for LocalProbe {
    fn probe(&self, data_dir: &Path) -> StorageLocation {
        StorageLocation {
            directory: data_dir.to_path_buf(),
            volume: VolumeKind::Local,
            private_permissions_enforced: true,
        }
    }
}

struct NoAgents;

impl Routing for NoAgents {
    fn route(&self, _family: ProtocolFamily, _agent: &str, _config: Option<&str>) -> Option<Route> {
        None
    }
    fn codex_launcher(&self, _key: &ServerKey) -> Launcher {
        Arc::new(|| Err("no agents in this test".to_string()))
    }
    fn claude_launcher(&self, _key: &ClaudeKey) -> ClaudeLauncher {
        Arc::new(|_| Err("no agents in this test".to_string()))
    }
}

struct NoPower;

impl PowerAssertion for NoPower {
    fn hold(&self) -> Result<Box<dyn HeldAssertion>, String> {
        Err("no power assertion in this test".into())
    }
}

/// Handed over so `maintenance.*` is registered; nothing calls it.
struct NoMaintenance;

#[async_trait::async_trait]
impl MaintenanceHost for NoMaintenance {
    fn app_version(&self) -> String {
        "0.0.0".into()
    }
    fn platform(&self) -> TargetPlatform<'static> {
        unreachable!("only the names are read")
    }
    fn calendar(&self) -> Arc<dyn LocalCalendar> {
        unreachable!("only the names are read")
    }
    async fn fetch_releases(&self) -> Result<Vec<GitHubRelease>, String> {
        unreachable!("only the names are read")
    }
    async fn fetch_release(&self, _tag: &str) -> Result<GitHubRelease, String> {
        unreachable!("only the names are read")
    }
    async fn download_release_assets(
        &self,
        _release: &GitHubRelease,
        _asset_name: &str,
        _tag_name: &str,
    ) -> Result<(String, String), String> {
        unreachable!("only the names are read")
    }
    async fn summarize(&self, _task: &WeeklyReportTask, _locale: &str) -> Option<String> {
        unreachable!("only the names are read")
    }
}

static SEQ: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// The names a host offers, wired by `HostWiring::product` and then `more`.
async fn offered(more: impl FnOnce(&mut HostWiring)) -> BTreeSet<String> {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let root =
        Scratch(PathBuf::from("/tmp").join(format!("ah-methods-{}-{n}", std::process::id())));
    let home = root.0.join("home");
    std::fs::create_dir_all(home.join(".aeroric")).expect("home");
    let paths = AppPaths::from_user_home(&home);
    let context = Arc::new(
        CoreContext::acquire(
            paths.clone(),
            Arc::new(aeroric_core::clock::SystemClock),
            &LeaseOwner {
                application: "method-table-test".into(),
                version: "0-test".into(),
            },
            &LocalProbe,
        )
        .expect("writer context"),
    );
    let registry = Arc::new(TaskRegistry::default());
    let terminal = Arc::new(TerminalService::new());
    let log = Arc::new(EventLog::default());
    let executor = CliPtyExecutor::new(
        Arc::clone(&context),
        Arc::clone(&registry),
        Arc::clone(&terminal),
        Arc::clone(&log),
    );
    let sink = TaskServiceSink::new(Arc::clone(&log));
    let live = StructuredExecutor::new(
        executor.clone() as Arc<_>,
        Arc::new(NoAgents),
        Arc::clone(&sink) as Arc<_>,
        tokio::runtime::Handle::current(),
    );
    let families: Arc<dyn AgentFamilies> = Arc::new(
        aeroric_host::families::SettingsFamiliesCli::new(Arc::clone(&context)),
    );
    let service = Arc::new(
        TaskService::new(
            Arc::clone(&context),
            Arc::clone(&families),
            live.clone() as Arc<_>,
            Arc::new(RegistryLiveRuns::new(Arc::clone(&registry))),
        )
        .expect("task service"),
    );
    executor.attach(&service);
    sink.attach(&service);
    let approvals = Arc::new(std::sync::Mutex::new(
        aeroric_host::services::HostApprovals::default(),
    ));
    let remote = RemotePlaneInjection {
        state: Arc::new(aeroric_core::remote::state::RemoteState::new_in_memory()),
        handle: Arc::new(aeroric_host::remote_headless::CliRemoteHandle {
            service: Arc::clone(&service),
            context: Arc::clone(&context),
            executor: Arc::clone(&executor),
            terminal: Arc::clone(&terminal),
            registry: Arc::clone(&registry),
            approvals: Arc::clone(&approvals),
            families: Arc::clone(&families),
            push: None,
            push_transport: None,
            relay: None,
            live: Some(Arc::clone(&live)),
            host_services: Default::default(),
        }),
    };
    let mut wiring = HostWiring::product(home, live, remote, approvals, Arc::new(NoPower), false);
    more(&mut wiring);
    let token = aeroric_host::auth::HostToken::load_or_create(&paths.data_dir().join("host.token"))
        .expect("token");
    let host = HostServices::with_tasks_and_wiring(
        Arc::new(token),
        log,
        context,
        service,
        families,
        executor,
        terminal,
        registry,
        wiring,
    );
    assert!(
        host.services.replaced_names().is_empty(),
        "registered twice, so the first handler is gone: {:?}",
        host.services.replaced_names()
    );
    host.services
        .method_names()
        .into_iter()
        .map(str::to_string)
        .collect()
}

fn assert_is_the_table(host: &BTreeSet<String>, want: impl Fn(Offer) -> bool) {
    let table: BTreeSet<String> = METHODS
        .iter()
        .filter(|(_, offer)| want(*offer))
        .map(|(name, _)| name.to_string())
        .collect();
    let no_row: Vec<_> = host.difference(&table).collect();
    let no_method: Vec<_> = table.difference(host).collect();
    assert!(
        no_row.is_empty() && no_method.is_empty(),
        "core/crates/aeroric-protocol/src/methods.rs differs from the host: change it, then \
         `pnpm native:contracts --write`.\n\
         offered by the host, no such row: {no_row:#?}\n\
         listed, not offered by the host: {no_method:#?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_apps_host_offers_the_product_rows() {
    let host = offered(|_| {}).await;
    assert_is_the_table(&host, |offer| offer != Offer::Injected);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_with_every_port_offers_every_row() {
    let host = offered(|wiring| {
        wiring.maintenance = Some(Arc::new(NoMaintenance));
        // `session.control` is registered for an adapter with a control method.
        wiring.adapters = Some(Arc::new(AdapterInjection {
            probe: CapabilityProbe::new("fake").with("session.fork"),
            ..Default::default()
        }));
        wiring.lsp_server = Some(LspServerInjection {
            program: Some("sh".into()),
            ..Default::default()
        });
    })
    .await;
    assert_is_the_table(&host, |_| true);
}
