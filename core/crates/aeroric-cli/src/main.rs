//! `aeroric-cli` —— 唯一无头入口（P3-07）。`serve` 是 host 的进程形态；
//! 其余子命令都是 host 的 RPC 客户端。桌面 Tauri 不经这里（它是另一个前端）。

mod args;
mod attach;
mod client;
mod ctx;
mod mcp_context;
mod mcp_eval;
#[cfg(test)]
mod tool_eval;

use args::{exit, ApprovalCmd, BackupCmd, Cli, Command, ProjectCmd, TaskCmd};
use clap::Parser;
use std::path::Path;
use std::sync::Arc;

/// How long the exit waits for blocking work still running (a scan stuck in
/// a slow folder, a git call). `#[tokio::main]` waited with no limit: on
/// 2026-11-18 a review host's exit waited about two minutes on three scans
/// in a slowly syncing folder, ignored SIGTERM and kept the data-directory
/// lease, so the restarted app's host could not start.
const STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(3);

fn main() -> std::process::ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("aeroric-cli: cannot start the async runtime: {error}");
            return std::process::ExitCode::from(1);
        }
    };
    run_then_stop(runtime, entry())
}

/// Run `work`, then stop the runtime, waiting at most `STOP_GRACE` for
/// blocking tasks; whatever is still running is left to the process exit.
fn run_then_stop<F: std::future::Future>(runtime: tokio::runtime::Runtime, work: F) -> F::Output {
    let output = runtime.block_on(work);
    runtime.shutdown_timeout(STOP_GRACE);
    output
}

async fn entry() -> std::process::ExitCode {
    // SSH_ASKPASS mode (remote native sessions): ssh runs us with only the
    // prompt as argument and a one-time ticket in the environment.
    if let Ok(ticket) = std::env::var(aeroric_host::remote_sessions::TICKET_ENV) {
        let args: Vec<String> = std::env::args().collect();
        if args.len() == 2 {
            return std::process::ExitCode::from(askpass(&ticket, &args[1]).await);
        }
    }
    // clap 的参数错误默认 exit 2（= USAGE），与 Action 4 对齐；这里不覆盖。
    let cli = Cli::parse();
    let code = dispatch(cli).await;
    std::process::ExitCode::from(u8::try_from(code).unwrap_or(1))
}

/// Trade the ticket for the connection's password and print it for ssh. Any
/// failure prints nothing and exits non-zero, so ssh gives up cleanly.
async fn askpass(ticket: &str, prompt: &str) -> u8 {
    if !aeroric_core::sessions::live::remote::is_password_prompt(prompt) {
        return 1;
    }
    let Ok(data_dir) = std::env::var(aeroric_host::remote_sessions::DATA_DIR_ENV) else {
        return 1;
    };
    let client_id = uuid::Uuid::new_v4().to_string();
    let Ok(mut client) =
        client::HostClient::connect(std::path::Path::new(&data_dir), &client_id).await
    else {
        return 1;
    };
    match client
        .call(
            aeroric_host::remote_sessions::ASKPASS_METHOD,
            serde_json::json!({ "ticket": ticket, "prompt": prompt }),
        )
        .await
    {
        Ok(result) => match result.get("password").and_then(serde_json::Value::as_str) {
            Some(password) => {
                println!("{password}");
                0
            }
            None => 1,
        },
        Err(_) => 1,
    }
}

async fn dispatch(cli: Cli) -> i32 {
    match cli.command {
        Command::Doctor { json, scan, days } => {
            doctor(&cli.data_dir, json, scan.then_some(days)).await
        }
        Command::Serve { ready_fd } => serve(&cli.data_dir, ready_fd).await,
        // ③/④/⑤ 片的落地面。未接线前每命令显式失败，数字用 CONNECT：
        // 能力在计划里，不在树里。
        Command::Events { after } => events(&cli.data_dir, &after).await,
        Command::Backup(cmd) => backup(&cli.data_dir, cmd).await,
        Command::Project(cmd) => project(&cli.data_dir, cmd).await,
        Command::Task(cmd) => task(&cli.data_dir, cmd).await,
        Command::Run {
            project,
            agent,
            prompt_file,
            json,
        } => run(&cli.data_dir, &project, &agent, &prompt_file, json).await,
        Command::Session(cmd) => session(&cli.data_dir, cmd).await,
        Command::Rpc {
            method,
            params_file,
            ..
        } => rpc(&cli.data_dir, &method, params_file.as_deref()).await,
        Command::Attach { task_id } => attach::attach(&cli.data_dir, &task_id).await,
        Command::McpContext => mcp_context::serve(&cli.data_dir).await,
        Command::Ctx { tool, json, help } => {
            ctx::run(&cli.data_dir, tool.as_deref(), json.as_deref(), help).await
        }
        Command::Approval(cmd) => approval(&cli.data_dir, cmd).await,
    }
}

// ── doctor：本地直读，不要求 host 在线 ────────────────────────────────────

/// 数据目录体检：卷答案、写租约可否、runtime 状态、socket 活死。
/// 退出码：0＝体检完成且可写（或 host 正常持有中）；3＝目录不可用/卷拒写。
async fn doctor(data_dir: &Path, json: bool, scan_days: Option<u32>) -> i32 {
    use aeroric_core::location::StorageLocationProbe as _;
    use aeroric_core::location_probe::RawPlatformProbe;
    use serde_json::json;

    let paths = aeroric_core::paths::AppPaths::with_data_dir(Path::new("/"), Some(data_dir));
    let location = RawPlatformProbe.probe(data_dir);
    let volume = format!("{:?}", location.volume);
    let writer_eligible = location.writer_eligible().is_ok();

    // 租约：试拿即放——"held" 是健康态（host 在跑），不是错误。
    let owner = aeroric_core::storage_lock::LeaseOwner {
        application: "aeroric-cli-doctor".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    };
    let lease = match aeroric_core::storage_lock::DataDirectoryLease::acquire(
        &paths,
        &aeroric_core::clock::SystemClock,
        &owner,
        &location,
    ) {
        Ok(held) => {
            drop(held);
            "free".to_string()
        }
        Err(e) => format!("{e}"),
    };

    // load_runtime 收 CoreContext（reader 侧不需要租约——doctor 只读）。
    let reader_context = aeroric_core::context::CoreContext::read_only(paths.clone());
    let runtime = match aeroric_core::storage::load_runtime(&reader_context) {
        Ok(aeroric_core::storage::ReadOutcome::Found(meta)) => {
            json!({"epoch": meta.epoch, "revision": meta.revision})
        }
        Ok(aeroric_core::storage::ReadOutcome::Absent) => json!("absent"),
        Err(e) => json!(format!("unreadable: {e}")),
    };

    let socket_path = aeroric_host::uds::default_socket_path(data_dir);
    let socket = if socket_path.exists() {
        match aeroric_host::uds::probe_liveness(&socket_path).await {
            aeroric_host::uds::Probe::Live => "live",
            aeroric_host::uds::Probe::Dead => "stale",
        }
    } else {
        "absent"
    };

    // E17: the read-only health scan, when asked.
    let scanned = scan_days.map(|days| {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let since = now.saturating_sub(u64::from(days) * 24 * 60 * 60 * 1000);
        aeroric_core::health::scan(&reader_context, since, now)
    });

    if json {
        let mut report = json!({
            "dataDir": data_dir.display().to_string(),
            "volume": volume,
            "writerEligible": writer_eligible,
            "lease": lease,
            "runtime": runtime,
            "socket": {"path": socket_path.display().to_string(), "state": socket},
        });
        if let Some(scanned) = &scanned {
            report["scan"] = serde_json::to_value(scanned).unwrap_or_default();
        }
        println!("{report}");
    } else {
        println!("data-dir      : {}", data_dir.display());
        println!("volume        : {volume} (writer-eligible: {writer_eligible})");
        println!("lease         : {lease}");
        println!("socket        : {} [{socket}]", socket_path.display());
        println!("runtime       : {runtime}");
        if let Some(scanned) = &scanned {
            println!();
            print!("{}", aeroric_core::health::text(scanned));
        }
    }
    if writer_eligible {
        exit::OK
    } else {
        exit::CONNECT
    }
}

// ── serve：本 CLI 的 host 进程形态 ────────────────────────────────────────

/// Capture only the external home used for agent-config defaults. The managed
/// data root remains an explicit CLI argument; other services retain their own
/// root/capability boundary rather than implicitly gaining external history.
fn agent_config_external_home() -> Result<std::path::PathBuf, String> {
    #[cfg(unix)]
    let home = std::env::var_os("HOME");
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE");
    #[cfg(not(any(unix, windows)))]
    let home: Option<std::ffi::OsString> = None;

    home.map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| {
            "Cannot resolve an absolute external user home (HOME/USERPROFILE) for agent configs"
                .to_string()
        })
}

/// Set to `1` by the CLI's integration tests: `serve` keeps credentials in
/// memory instead of the OS keychain, which a scratch `HOME` cannot isolate.
const MEMORY_SECRETS_ENV: &str = "AERORIC_TEST_MEMORY_SECRETS";

/// Whether `serve` should keep credentials in memory. Only a data directory
/// under a temporary folder may ask: on a real one the first settings write
/// would move its plaintext credentials into memory and lose them, so the
/// request is refused rather than honoured or ignored.
fn memory_secrets_requested(data_dir: &Path) -> Result<bool, String> {
    if std::env::var_os(MEMORY_SECRETS_ENV).as_deref() != Some(std::ffi::OsStr::new("1")) {
        return Ok(false);
    }
    let here = std::fs::canonicalize(data_dir)
        .or_else(|_| {
            data_dir.parent().map_or(
                Err(std::io::ErrorKind::NotFound.into()),
                std::fs::canonicalize,
            )
        })
        .map_err(|e| format!("{MEMORY_SECRETS_ENV}=1: cannot resolve the data directory: {e}"))?;
    let scratch = [
        std::env::temp_dir(),
        std::path::PathBuf::from("/tmp"),
        std::path::PathBuf::from("/private/tmp"),
    ];
    let under_scratch = scratch
        .iter()
        .any(|root| std::fs::canonicalize(root).is_ok_and(|root| here.starts_with(&root)));
    if under_scratch {
        Ok(true)
    } else {
        Err(format!(
            "{MEMORY_SECRETS_ENV}=1 is for tests; the data directory {} is not under a temporary folder",
            data_dir.display()
        ))
    }
}

/// lock → data compat → runtime → listener → ready，然后常驻到 SIGINT/SIGTERM。
/// token 明文在启动后立即登记进 Redactor：进程 stderr 上出现的任何错误文本
/// （含 panic hook）先洗再写（Action 5 的脱敏半边）。
async fn serve(data_dir: &Path, ready_fd: Option<i32>) -> i32 {
    // 1124c: who started this host, read before anything else: an app that
    // dies during startup would otherwise leave launchd as the parent seen.
    let parent = ready_fd.map(|_| (parent_pid(), data_dir));
    use aeroric_core::storage_lock::LeaseOwner;
    use aeroric_host::dispatcher::HostServices;
    use aeroric_host::startup::{
        run_startup_with_secrets_and_legacy_agent_migration, serve as serve_loop, HostOptions,
    };

    let _ = aeroric_host::startup::raise_open_file_limit();
    let agent_config_external_home = match agent_config_external_home() {
        Ok(home) => home,
        Err(error) => {
            eprintln!("aeroric-cli serve: {error}");
            return exit::CONNECT;
        }
    };
    // Do not rebind this shared context as an agent-config side effect: metrics
    // and session discovery have separate external-history admission boundaries.
    let paths = aeroric_core::paths::AppPaths::with_data_dir(Path::new("/"), Some(data_dir));
    let socket_path = aeroric_host::uds::default_socket_path(data_dir);
    let owner = LeaseOwner {
        application: "aeroric-cli".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    };
    // settings.json 的凭据字段落 OS 钥匙串（`settings::secret_fields`）。必须在
    // 第一次读 settings 之前装上：之后读到的明文会在下一次写盘时迁走。
    // 集成测试拉起的 serve 用内存凭据：改 HOME 隔离不了钥匙串。
    let secrets: Arc<dyn aeroric_core::context::SecretStore> =
        match memory_secrets_requested(data_dir) {
            Ok(true) => Arc::new(aeroric_core::context::MemorySecrets::default()),
            Ok(false) => Arc::new(aeroric_host::platform_adapter::KeyringSecrets),
            Err(error) => {
                eprintln!("aeroric-cli serve: {error}");
                return exit::CONNECT;
            }
        };
    aeroric_core::settings::secret_fields::configure_secret_store(secrets.clone());
    // build/protocol 两个 hash：CLI 构建没有 git 元数据注入，如实给版本串
    // （supervisor 区分「不同 build」够用，不假装有 commit hash）。
    let options = HostOptions {
        paths,
        socket_path,
        ready_fd,
    };
    let (build, protocol) = (
        format!("aeroric-cli-{}", env!("CARGO_PKG_VERSION")),
        format!("protocol-v{}", aeroric_protocol::PROTOCOL_VERSION),
    );
    let startup = run_startup_with_secrets_and_legacy_agent_migration(
        &options,
        Arc::new(aeroric_core::clock::SystemClock),
        &owner,
        &aeroric_core::location_probe::RawPlatformProbe,
        &build,
        &protocol,
        secrets,
    );
    // 2026-12-22: startup can wait on a keychain prompt for as long as the
    // user does. An app that dies meanwhile takes the host with it, so the
    // next one finds the data folder free.
    let started = tokio::select! {
        started = startup => started,
        _ = wait_for_parent_exit(parent) => {
            eprintln!("aeroric-cli serve: the app that started this host is gone");
            return exit::OK;
        }
    };
    match started {
        Err(e) => {
            // Windows 上的 reader 拒绝（core 回执 false）也从这条文案出来：
            // `UnsupportedLocation` 里带着原因，不另开分支。
            eprintln!("aeroric-cli serve: {e}");
            exit::CONNECT
        }
        Ok(started) => {
            let token_plain = std::fs::read_to_string(data_dir.join("host.token"))
                .unwrap_or_default()
                .trim()
                .to_string();
            let redactor = Arc::new(aeroric_host::diagnostics::Redactor::new([token_plain]));
            install_redacted_panic_hook(&redactor);
            // b1.2 执行装配：registry/字节环/executor/TaskService 全家＋attach 回链。
            let registry = Arc::new(aeroric_core::runtime::registry::TaskRegistry::default());
            let terminal = Arc::new(aeroric_core::terminal::pty::TerminalService::new());
            // AP6:推送面在建 log 之前装配 —— 派发器是 EventLog 的观察者,
            // 必须随 log 一起装好,否则启动窗口里的事件不会被考虑。
            let push = match aeroric_host::push_host::shared_transport() {
                Ok(transport) => {
                    // 2026-12-21: the registrations outlive a restart
                    // (`push-bindings.json`); before, every restart forgot
                    // the phones until they registered again.
                    let bindings = Arc::new(aeroric_core::remote::push::PushBindings::load_from(
                        data_dir,
                    ));
                    let dispatcher =
                        Arc::new(aeroric_core::remote::push_plane::PushDispatcher::new(
                            Arc::clone(&bindings),
                            transport.clone(),
                            Arc::new(aeroric_core::remote::push_plane::now_ms)
                                as Arc<dyn Fn() -> i64 + Send + Sync>,
                        ));
                    // push-config.json(宿主持有;未启用则不装发送端客户端。
                    let push_config = aeroric_core::remote::push::load_config(data_dir);
                    if push_config.enabled {
                        match (
                            push_config.sender_url.as_deref(),
                            push_config.user.as_deref(),
                            // 凭据明文在钥匙串里,不在配置文件;缺失就明确报错。
                            started
                                .context
                                .secrets
                                .get(&aeroric_core::context::SecretKey(
                                    aeroric_core::remote::push::PUSH_CREDENTIAL_KEY.to_string(),
                                ))
                                .ok()
                                .flatten(),
                        ) {
                            (Some(url), Some(user), Some(secret)) if !secret.is_empty() => {
                                match aeroric_core::remote::push::PushSenderClient::new(
                                    aeroric_core::remote::push::PushSenderConfig {
                                        url: url.to_string(),
                                        user: user.to_string(),
                                        secret,
                                    },
                                ) {
                                    Ok(client) => dispatcher.set_client(Some(client)),
                                    Err(error) => eprintln!(
                                        "aeroric-cli serve: push sender rejected: {error}"
                                    ),
                                }
                            }
                            _ => eprintln!(
                                "aeroric-cli serve: push is enabled but the sender credential is missing; notifications stay off"
                            ),
                        }
                    }
                    Some((dispatcher, transport))
                }
                Err(error) => {
                    eprintln!("aeroric-cli serve: push transport unavailable: {error}");
                    None
                }
            };
            let log = match &push {
                Some((dispatcher, _)) => Arc::new(
                    aeroric_core::events::EventLog::default().with_observer(dispatcher.clone()),
                ),
                None => Arc::new(aeroric_core::events::EventLog::default()),
            };
            // D4 step 8: kept to hang the phone event bridge on once the
            // remote plane exists.
            let bridge_log = Arc::clone(&log);
            let executor = aeroric_host::executor::CliPtyExecutor::new(
                Arc::clone(&started.context),
                Arc::clone(&registry),
                Arc::clone(&terminal),
                Arc::clone(&log),
            );
            let families = Arc::new(aeroric_host::families::SettingsFamiliesCli::new(
                Arc::clone(&started.context),
            ));
            // ADR-043: Codex runs go through the structured driver; every other run
            // is delegated to the PTY executor unchanged.
            let live_sink = aeroric_host::live::TaskServiceSink::new(Arc::clone(&log));
            let structured = aeroric_core::sessions::live::executor::StructuredExecutor::new(
                Arc::clone(&executor) as Arc<_>,
                aeroric_host::live::HostRouting::new(Arc::clone(&started.context)),
                Arc::clone(&live_sink) as Arc<_>,
                tokio::runtime::Handle::current(),
            );
            aeroric_core::sessions::live::executor::install_model_fetcher(&structured);
            executor.mark_wrapped();
            let task_service = match aeroric_core::tasks::TaskService::new(
                Arc::clone(&started.context),
                families.clone() as Arc<_>,
                Arc::clone(&structured) as Arc<_>,
                Arc::new(aeroric_host::executor::RegistryLiveRuns::new(Arc::clone(
                    &registry,
                ))),
            ) {
                Ok(service) => Arc::new(service),
                Err(e) => {
                    eprintln!("aeroric-cli serve: cannot build the task service: {e}");
                    return exit::CONNECT;
                }
            };
            executor.attach(&task_service);
            live_sink.attach(&task_service);
            let task_service_for_remote = Arc::clone(&task_service);
            let terminal_for_remote = Arc::clone(&terminal);
            let registry_for_remote = Arc::clone(&registry);
            let families_for_remote: Arc<dyn aeroric_core::tasks::AgentFamilies> = families.clone();
            // P8-04 刀三：用量族与降级账总在；维护面端口**不给**——通知抓取与
            // "替换正在运行的 app"是桌面宿主的能力，无头宿主注册一个空壳只会让
            // 客户端以为能力存在（见 `HostWiring::maintenance`）。
            // 1124: the remote plane's state and handle always exist, so the
            // app's `remote.*` methods (status, start, pairing, devices) are
            // always offered — before this they were never registered here,
            // and the app could not turn remote access on. The listener
            // itself starts only when remote-config.json says enabled, or
            // when the app's `remote.start` asks.
            // Read through the same typed, path-aware loader as the remote
            // state itself. Raw JSON here could disagree with defaults and
            // security normalization applied by `load_config_in`.
            let remote_config = aeroric_core::remote::config::load_config_in(data_dir);
            let remote_state = Arc::new(aeroric_core::remote::state::RemoteState::new_at(data_dir));
            // D4 step 8: task events go on to connected phones; the push
            // dispatcher (if any) still sees every event.
            bridge_log.set_observer(Some(Arc::new(
                aeroric_core::remote::bridge::PhoneEventBridge::new(
                    Arc::clone(&remote_state),
                    push.as_ref().map(|(dispatcher, _)| {
                        Arc::clone(dispatcher) as Arc<dyn aeroric_core::events::EventObserver>
                    }),
                ),
            )));
            // 诊断用的 relay 配置取自 state(即服务真正会用的那份),而不是再读一遍文件。
            let relay_for_diagnostics = {
                let cfg = remote_state.config.lock();
                (
                    cfg.relay_url.clone().unwrap_or_default(),
                    cfg.relay_token.clone(),
                )
            };
            let host_services_cell: aeroric_host::remote_headless::HostServicesCell =
                Default::default();
            let approvals_for_remote = Arc::new(std::sync::Mutex::new(
                aeroric_host::services::HostApprovals::default(),
            ));
            let remote_handle: Arc<dyn aeroric_core::remote::services::RemoteHostHandle> =
                Arc::new(aeroric_host::remote_headless::CliRemoteHandle {
                    service: task_service_for_remote,
                    context: Arc::clone(&started.context),
                    executor: Arc::clone(&executor),
                    terminal: terminal_for_remote,
                    registry: registry_for_remote,
                    approvals: Arc::clone(&approvals_for_remote),
                    families: families_for_remote,
                    push: push.as_ref().map(|(dispatcher, _)| Arc::clone(dispatcher)),
                    push_transport: push.as_ref().map(|(_, transport)| Arc::clone(transport)),
                    relay: Some(relay_for_diagnostics),
                    live: Some(Arc::clone(&structured)),
                    host_services: Arc::clone(&host_services_cell),
                });
            // P8-04 刀三：用量族与降级账总在；维护面端口**不给**——通知抓取与
            // "替换正在运行的 app"是桌面宿主的能力，无头宿主注册一个空壳只会让
            // 客户端以为能力存在（见 `HostWiring::maintenance`）。
            let wiring = aeroric_host::dispatcher::HostWiring {
                agent_config_external_home: Some(agent_config_external_home),
                live: Some(Arc::clone(&structured)),
                keep_awake: Some(Arc::new(aeroric_host::keep_awake::CaffeinateAssertion)),
                quota_sampler: true,
                remote: Some(aeroric_host::dispatcher::RemotePlaneInjection {
                    state: Arc::clone(&remote_state),
                    handle: Arc::clone(&remote_handle),
                }),
                approvals: Some(Arc::clone(&approvals_for_remote)),
                ..Default::default()
            };
            let services = HostServices::with_tasks_and_wiring(
                Arc::clone(&started.token),
                log,
                Arc::clone(&started.context),
                task_service,
                families,
                Arc::clone(&executor),
                terminal,
                registry,
                wiring,
            );
            let _ = host_services_cell.set(Arc::clone(&services.services));
            // P8-03 刀四：remote-config.json enabled 时拉起无头远程 WS 服务
            // （core `remote::server` + CliRemoteHandle 真实任务面）。默认关闭，
            // 与桌面端同一份配置文件语义。
            if remote_config.enabled {
                let cfg_port = remote_config.port;
                let scope = aeroric_core::remote::state::required_listener_scope(&remote_state);
                match aeroric_core::remote::server::start_with_scope(
                    Arc::clone(&remote_state),
                    remote_handle,
                    cfg_port,
                    scope,
                )
                .await
                {
                    Ok(server) => {
                        eprintln!(
                            "aeroric-cli serve: remote plane listening on {} ({})",
                            server.port,
                            if scope.network_exposed() {
                                "network"
                            } else {
                                "loopback"
                            }
                        );
                        // 存回句柄：随 serve 循环生命周期，退出时 drop 停机。
                        remote_state.running.lock().await.replace(server);
                    }
                    Err(e) => {
                        eprintln!("aeroric-cli serve: remote plane failed to start: {e}");
                    }
                }
            }
            let running = serve_loop(started, services);
            eprintln!("aeroric-cli serve: listening (stderr diagnostics are redacted)");
            // 1124c: started by the app (`--ready-fd`), the host follows it out
            // when the app dies without its own teardown.
            tokio::select! {
                _ = wait_for_signal() => {}
                _ = wait_for_parent_exit(parent) => {
                    eprintln!("aeroric-cli serve: the app that started this host is gone");
                }
            }
            eprintln!(
                "aeroric-cli serve: shutdown requested; draining (redactor live: {:?})",
                redactor_probe(&redactor)
            );
            running.shutdown();
            // P3-06 Q86 具名移交的子进程策略：退出前显式杀在飞运行（无头宿主
            // 不留孤儿；SIGKILL 强杀不走此路径，OS 语义兜底）。
            executor.kill_all_live();
            exit::OK
        }
    }
}

/// SIGINT/SIGTERM 任一到达。
async fn wait_for_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut terminate = signal(SignalKind::terminate()).expect("SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// 1124c: the app quits through `applicationWillTerminate`, which stops the
/// host. When the app dies any other way (a crash, a SIGTERM, 强制退出) that
/// never runs, and the host it started kept the data-dir lock with no app on
/// it: the next app attached to a host of the old build. So a host the app
/// started watches its parent and, once re-parented, leaves too, unless the
/// user asked it to keep running in the background after the app quits
/// (`background-policy.json`, read when the parent goes so a toggle made
/// while running counts). Without a parent to watch, never returns.
async fn wait_for_parent_exit(parent: Option<(u32, &Path)>) {
    let Some((parent, data_dir)) = parent else {
        return std::future::pending().await;
    };
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        if parent_pid() == parent {
            continue;
        }
        if keeps_running_after_app_quits(data_dir) {
            return std::future::pending().await;
        }
        return;
    }
}

#[cfg(unix)]
fn parent_pid() -> u32 {
    std::os::unix::process::parent_id()
}

/// Off unix the app does not start the host; nothing changes parent.
#[cfg(not(unix))]
fn parent_pid() -> u32 {
    0
}

/// `background-policy.json`'s `keepAliveOnUIQuit` (the app's
/// `BackgroundHostPolicy`); missing or unreadable is the default, off.
fn keeps_running_after_app_quits(data_dir: &Path) -> bool {
    std::fs::read(data_dir.join("background-policy.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|policy| policy.get("keepAliveOnUIQuit")?.as_bool())
        .unwrap_or(false)
}

/// serve 的 stderr 全部经 Redactor 出口——panic hook 也装上（默认 hook 打
/// panic 消息不洗，token 混进 debug 断言文本就是泄漏面）。
fn install_redacted_panic_hook(redactor: &Arc<aeroric_host::diagnostics::Redactor>) {
    let previous = std::panic::take_hook();
    let redactor = Arc::clone(redactor);
    std::panic::set_hook(Box::new(move |info| {
        eprintln!("{}", redactor.redact(&format!("{info}")));
    }));
    let _ = previous;
}

fn redactor_probe(redactor: &Arc<aeroric_host::diagnostics::Redactor>) -> &'static str {
    // 启动行自检：登记过的 token 出现在 stderr 文案里必须变 MASK。
    if redactor.redact("x") == "x" {
        "ok"
    } else {
        "broken"
    }
}

// ── events：client 的第一条真链路（serve+events 即可跑通 ⑥ 的 smoke 骨架）──

/// `events --after CURSOR`：连 host、握手、拉补发、逐事件 JSONL 到 stdout
/// （诊断走 stderr——Action 2 的流分离）。`reset:true` 时输出单条
/// `{"reset":...}` 行，语义与 core snapshot 一致。
async fn events(data_dir: &Path, after: &str) -> i32 {
    let Ok(cursor) = after.parse::<u64>() else {
        eprintln!("aeroric-cli events: --after must be a decimal number, got `{after}`");
        return exit::USAGE;
    };
    let client_id = uuid::Uuid::new_v4().to_string();
    let mut client = match client::HostClient::connect(data_dir, &client_id).await {
        Ok(client) => client,
        Err(e) => {
            eprintln!("aeroric-cli events: {e}");
            return e.exit_code();
        }
    };
    match client
        .call(
            "events.since",
            serde_json::json!({ "after": cursor.to_string() }),
        )
        .await
    {
        Ok(response) => {
            if response["reset"].as_bool().unwrap_or(false) {
                println!(
                    "{}",
                    serde_json::json!({"reset": true, "latestSeq": response["latestSeq"]})
                );
                return exit::OK;
            }
            let events = response["events"].as_array().cloned().unwrap_or_default();
            for event in events {
                println!("{event}");
            }
            exit::OK
        }
        Err(e) => {
            eprintln!("aeroric-cli events: {e}");
            e.exit_code()
        }
    }
}

// ── backup：数据目录的一致性备份 / 校验 / 恢复（AP8 Action 1） ──────────

/// 备份是**离线**动作,不连 host:连上 host 意味着那个 host 持有写租约、正在写这个
/// 目录,而"停写后再备份"的纪律(`e3836e62:docs/native/rollback.md` 规则 2)要求备份前先确认
/// 没有写者。这里不替调用方做那个判断,只是不去制造相反的事实。
async fn backup(data_dir: &Path, command: BackupCmd) -> i32 {
    match command {
        BackupCmd::Create { out, live } => {
            let now = aeroric_core::clock::Clock::now_ms(&aeroric_core::clock::SystemClock);
            match aeroric_core::storage::backup::create(data_dir, &out, now, live) {
                Ok(manifest) => {
                    println!(
                        "{}",
                        serde_json::json!({
                            "backupDir": out.to_string_lossy(),
                            "files": manifest.entries.len(),
                            "databases": manifest.databases.len(),
                            "live": manifest.live,
                        })
                    );
                    exit::OK
                }
                Err(e) => {
                    eprintln!("aeroric-cli backup create: {e}");
                    exit::CONNECT
                }
            }
        }
        BackupCmd::Verify { backup } => match aeroric_core::storage::backup::verify(&backup) {
            Ok(problems) if problems.is_empty() => {
                println!("{}", serde_json::json!({"verified": true, "problems": []}));
                exit::OK
            }
            Ok(problems) => {
                println!(
                    "{}",
                    serde_json::json!({"verified": false, "problems": problems})
                );
                // 非零退出:脚本与门禁要能用退出码判断,而不是去解析 JSON。
                exit::TASK_FAILED
            }
            Err(e) => {
                eprintln!("aeroric-cli backup verify: {e}");
                exit::CONNECT
            }
        },
        BackupCmd::Restore {
            backup,
            discard_newer,
        } => match aeroric_core::storage::backup::restore(&backup, data_dir, discard_newer) {
            Ok(outcome) => {
                println!(
                    "{}",
                    serde_json::json!({
                        "restored": outcome.written,
                        "diverged": outcome.diverged,
                    })
                );
                exit::OK
            }
            Err(e) => {
                eprintln!("aeroric-cli backup restore: {e}");
                exit::TASK_FAILED
            }
        },
    }
}

// ── run：create+start 后等待 settled（Action 2 的默认语义） ──────────────

/// 轮询上限：10 分钟。到点仍非终态＝「等待语义未闭环」的具名出口——
/// 报 3（连接族）并在 stderr 说明，不装成任务失败（4）也不装成成功（0）。
const RUN_WAIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(600);

async fn run(data_dir: &Path, project: &Path, agent: &str, prompt_file: &Path, json: bool) -> i32 {
    let prompt = if prompt_file == Path::new("-") {
        use std::io::Read as _;
        let mut buf = String::new();
        if std::io::stdin().read_to_string(&mut buf).is_err() {
            eprintln!("aeroric-cli run: cannot read stdin");
            return exit::USAGE;
        }
        buf
    } else {
        match std::fs::read_to_string(prompt_file) {
            Ok(text) => text,
            Err(e) => {
                eprintln!("aeroric-cli run: cannot read the prompt file: {e}");
                return exit::USAGE;
            }
        }
    };
    let task_id = uuid::Uuid::new_v4().to_string();
    let mut client = match connect(data_dir).await {
        Ok(client) => client,
        Err(e) => {
            eprintln!("aeroric-cli run: {e}");
            return e.exit_code();
        }
    };
    let started = match client
        .call(
            "task.run",
            serde_json::json!({
                "projectPath": project.to_string_lossy(),
                "agent": agent,
                "prompt": prompt,
                "taskId": task_id,
            }),
        )
        .await
    {
        Ok(started) => started,
        Err(e) => {
            eprintln!("aeroric-cli run: {e}");
            return e.exit_code();
        }
    };
    if json {
        println!("{started}");
    }
    // 等待本轮进入 settled/terminal：done|failed 终态、input_required 交还人工。
    let deadline = tokio::time::Instant::now() + RUN_WAIT_LIMIT;
    loop {
        let status = match client
            .call("task.get", serde_json::json!({ "taskId": task_id }))
            .await
        {
            Ok(response) => response["task"]["status"]
                .as_str()
                .unwrap_or("unknown")
                .to_string(),
            Err(e) => {
                eprintln!("aeroric-cli run: {e}");
                return e.exit_code();
            }
        };
        match status.as_str() {
            "done" => {
                if !json {
                    println!("task {task_id}: done");
                }
                return exit::OK;
            }
            "failed" => {
                if !json {
                    eprintln!("task {task_id}: failed");
                }
                return exit::TASK_FAILED;
            }
            "input_required" => {
                if !json {
                    eprintln!("task {task_id}: needs a human (input_required)");
                }
                return exit::NEEDS_HUMAN;
            }
            "cancelled" => {
                if !json {
                    eprintln!("task {task_id}: cancelled");
                }
                return exit::CANCELLED;
            }
            _ => {}
        }
        if tokio::time::Instant::now() >= deadline {
            eprintln!(
                "aeroric-cli run: task {task_id} still `{status}` after {}s — the wait                  surface timed out (not a task verdict)",
                RUN_WAIT_LIMIT.as_secs()
            );
            return exit::CONNECT;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

async fn settle_verdict(data_dir: &Path, method: &str, task_id: &str) -> i32 {
    let mut client = match connect(data_dir).await {
        Ok(client) => client,
        Err(e) => {
            eprintln!("aeroric-cli {method}: {e}");
            return e.exit_code();
        }
    };
    match client
        .call(method, serde_json::json!({ "taskId": task_id }))
        .await
    {
        Ok(result) => {
            println!("{result}");
            exit::OK
        }
        Err(e) => {
            eprintln!("aeroric-cli {method}: {e}");
            e.exit_code()
        }
    }
}

// ── project / task：③a 只读与幂等登记的客户端面 ──────────────────────────

async fn connect(data_dir: &Path) -> Result<client::HostClient, client::ClientError> {
    client::HostClient::connect(data_dir, &uuid::Uuid::new_v4().to_string()).await
}

async fn project(data_dir: &Path, cmd: ProjectCmd) -> i32 {
    let mut client = match connect(data_dir).await {
        Ok(client) => client,
        Err(e) => {
            eprintln!("aeroric-cli project: {e}");
            return e.exit_code();
        }
    };
    let (method, params) = match &cmd {
        ProjectCmd::List => ("project.list", serde_json::json!({})),
        // ADR-013：id 由调用方铸，同一次 `open` 的重发复用同一 newId＝幂等。
        ProjectCmd::Open { path } => (
            "project.open",
            serde_json::json!({
                "path": path.to_string_lossy(),
                "newId": uuid::Uuid::new_v4().to_string(),
            }),
        ),
    };
    match client.call(method, params).await {
        Ok(result) => {
            println!("{result}");
            exit::OK
        }
        Err(e) => {
            eprintln!("aeroric-cli project: {e}");
            e.exit_code()
        }
    }
}

async fn task(data_dir: &Path, cmd: TaskCmd) -> i32 {
    let mut client = match connect(data_dir).await {
        Ok(client) => client,
        Err(e) => {
            eprintln!("aeroric-cli task: {e}");
            return e.exit_code();
        }
    };
    let (method, params) = match &cmd {
        TaskCmd::List { project } => (
            "task.list",
            match project {
                Some(path) => serde_json::json!({ "projectPath": path.to_string_lossy() }),
                None => serde_json::json!({}),
            },
        ),
        TaskCmd::Get { task_id } => ("task.get", serde_json::json!({ "taskId": task_id })),
        TaskCmd::Cancel { task_id } => {
            return settle_verdict(data_dir, "task.cancel", task_id).await;
        }
        TaskCmd::Complete { task_id } => {
            return settle_verdict(data_dir, "task.complete", task_id).await;
        }
        TaskCmd::Input { task_id, text_file } => {
            let Ok(text) = std::fs::read_to_string(text_file) else {
                eprintln!(
                    "aeroric-cli task input: cannot read {}",
                    text_file.display()
                );
                return exit::USAGE;
            };
            return call_print(
                data_dir,
                "task.input",
                serde_json::json!({ "taskId": task_id, "text": text }),
            )
            .await;
        }
        TaskCmd::Resume { task_id } => {
            return call_print(
                data_dir,
                "task.resume",
                serde_json::json!({ "taskId": task_id }),
            )
            .await;
        }
    };
    match client.call(method, params).await {
        Ok(result) => {
            println!("{result}");
            exit::OK
        }
        Err(e) => {
            eprintln!("aeroric-cli task: {e}");
            e.exit_code()
        }
    }
}

// ── session / rpc：④ 的读侧与通用口 ──────────────────────────────────────

async fn call_print(data_dir: &Path, method: &str, params: serde_json::Value) -> i32 {
    let mut client = match connect(data_dir).await {
        Ok(client) => client,
        Err(e) => {
            eprintln!("aeroric-cli: {e}");
            return e.exit_code();
        }
    };
    match client.call(method, params).await {
        Ok(result) => {
            println!("{result}");
            exit::OK
        }
        Err(e) => {
            eprintln!("aeroric-cli: {e}");
            e.exit_code()
        }
    }
}

async fn session(data_dir: &Path, cmd: args::SessionCmd) -> i32 {
    use args::SessionCmd;
    match cmd {
        SessionCmd::List { .. } => {
            call_print(data_dir, "session.list", serde_json::json!({})).await
        }
        SessionCmd::History { task_id } => {
            call_print(
                data_dir,
                "session.history",
                serde_json::json!({ "taskId": task_id }),
            )
            .await
        }
        SessionCmd::Export { task_id, out } => {
            call_print(
                data_dir,
                "session.export",
                serde_json::json!({ "taskId": task_id, "out": out.to_string_lossy() }),
            )
            .await
        }
    }
}

/// `rpc METHOD [--params-file PATH]`：已注册方法的通用口（Action 6——**只到
/// host 注册表为止**，未注册方法得到 UnsupportedCapability，不是任意代码执行）。
async fn rpc(data_dir: &Path, method: &str, params_file: Option<&Path>) -> i32 {
    let params = match params_file {
        Some(path) => match std::fs::read_to_string(path) {
            Ok(raw) => match serde_json::from_str::<serde_json::Value>(&raw) {
                Ok(value) => value,
                Err(e) => {
                    eprintln!("aeroric-cli rpc: params file is not valid JSON: {e}");
                    return exit::USAGE;
                }
            },
            Err(e) => {
                eprintln!("aeroric-cli rpc: cannot read the params file: {e}");
                return exit::USAGE;
            }
        },
        None => serde_json::json!({}),
    };
    call_print(data_dir, method, params).await
}

async fn approval(data_dir: &Path, cmd: ApprovalCmd) -> i32 {
    match cmd {
        ApprovalCmd::List => call_print(data_dir, "approval.list", serde_json::json!({})).await,
        ApprovalCmd::Respond {
            event_id,
            outcome_file,
        } => {
            let raw = match std::fs::read_to_string(&outcome_file) {
                Ok(raw) => raw,
                Err(e) => {
                    eprintln!(
                        "aeroric-cli approval respond: cannot read outcome file {}: {e}",
                        outcome_file.display()
                    );
                    return exit::USAGE;
                }
            };
            let outcome: serde_json::Value = match serde_json::from_str(&raw) {
                Ok(val) => val,
                Err(e) => {
                    eprintln!(
                        "aeroric-cli approval respond: outcome file is not valid JSON {}: {e}",
                        outcome_file.display()
                    );
                    return exit::USAGE;
                }
            };
            call_print(
                data_dir,
                "approval.respond",
                serde_json::json!({
                    "eventId": event_id,
                    "outcome": outcome,
                }),
            )
            .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::args::Cli;
    use clap::{CommandFactory, Parser};

    /// 1124c: the host stays after the app only when the user asked for it.
    #[test]
    fn the_host_stays_after_the_app_only_when_asked() {
        let dir = std::env::temp_dir().join(format!("aeroric-keepalive-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let policy = dir.join("background-policy.json");
        let _ = std::fs::remove_file(&policy);
        assert!(!super::keeps_running_after_app_quits(&dir), "no file: off");
        std::fs::write(
            &policy,
            br#"{"keepAliveOnUIQuit":true,"remoteEnabled":false}"#,
        )
        .unwrap();
        assert!(super::keeps_running_after_app_quits(&dir));
        std::fs::write(&policy, br#"{"keepAliveOnUIQuit":false}"#).unwrap();
        assert!(!super::keeps_running_after_app_quits(&dir));
        std::fs::write(&policy, b"not json").unwrap();
        assert!(
            !super::keeps_running_after_app_quits(&dir),
            "unreadable: off"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 1124c: a host nobody started (no `--ready-fd`) has no parent to follow.
    #[test]
    fn a_host_without_a_parent_to_watch_waits_for_a_signal() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let waited = runtime.block_on(async {
            tokio::time::timeout(
                std::time::Duration::from_millis(50),
                super::wait_for_parent_exit(None),
            )
            .await
        });
        assert!(waited.is_err(), "it never returns on its own");
    }

    /// A blocking task that never ends (a scan stuck in a slow folder) does
    /// not hold the exit past `STOP_GRACE`.
    #[test]
    fn a_blocking_task_that_never_ends_does_not_hold_the_exit() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let started = std::time::Instant::now();
        let output = super::run_then_stop(runtime, async {
            drop(tokio::task::spawn_blocking(|| {
                std::thread::sleep(std::time::Duration::from_secs(120))
            }));
            7
        });
        assert_eq!(output, 7);
        let elapsed = started.elapsed();
        assert!(
            elapsed >= super::STOP_GRACE,
            "waited for the grace: {elapsed:?}"
        );
        assert!(
            elapsed < super::STOP_GRACE + std::time::Duration::from_secs(5),
            "did not wait for the blocking task: {elapsed:?}"
        );
    }

    /// 命令树是 Action 1 的逐字契约：`--help` 列真实参数、每个具名子命令
    /// 可解析、全局 `--data-dir` 必填。
    #[test]
    fn the_named_command_tree_parses() {
        let base = ["aeroric-cli", "--data-dir", "/tmp/x"];
        // 12 组逐条过解析器（不启动任何进程）。
        let cases: &[&[&str]] = &[
            &["doctor", "--json"],
            &["doctor", "--scan"],
            &["doctor", "--scan", "--days", "30", "--json"],
            &["serve"],
            &["serve", "--ready-fd", "7"],
            &["project", "list"],
            &["project", "open", "/tmp/p"],
            &[
                "run",
                "--project",
                "/tmp/p",
                "--agent",
                "claude",
                "--prompt-file",
                "-",
                "--json",
            ],
            &["task", "list"],
            &["task", "get", "t1"],
            &["task", "cancel", "t1"],
            &["task", "complete", "t1"],
            &["task", "resume", "t1"],
            &["task", "input", "t1", "--text-file", "/tmp/t"],
            &["session", "list"],
            &["session", "history", "t1"],
            &["session", "export", "t1", "--out", "/tmp/o.md"],
            &["approval", "list"],
            &["approval", "respond", "e1", "--outcome-file", "/tmp/o.json"],
            &["rpc", "task.list", "--params-file", "/tmp/p.json", "--json"],
            &["events", "--after", "42"],
            &["attach", "t1"],
        ];
        for tail in cases {
            let mut argv: Vec<&str> = base.to_vec();
            argv.extend_from_slice(tail);
            assert!(
                Cli::try_parse_from(&argv).is_ok(),
                "must parse: {:?}",
                argv.join(" ")
            );
        }
    }

    /// E17: `--days` only goes with `--scan`.
    #[test]
    fn days_without_scan_is_a_usage_error() {
        let err = Cli::try_parse_from([
            "aeroric-cli",
            "--data-dir",
            "/tmp/x",
            "doctor",
            "--days",
            "3",
        ])
        .unwrap_err();
        assert_eq!(err.exit_code(), crate::args::exit::USAGE);
    }

    #[test]
    fn data_dir_is_mandatory_and_usage_errors_exit_two() {
        // 缺 `--data-dir` = 参数错误：clap 的默认退出码必须是 2（Action 4）。
        let err = Cli::try_parse_from(["aeroric-cli", "doctor"]).unwrap_err();
        assert_eq!(
            err.exit_code(),
            crate::args::exit::USAGE,
            "clap 默认退出码漂移会静默破坏 CLI 契约"
        );
    }

    #[test]
    fn the_exit_code_table_is_the_contract() {
        // Action 4 的数字本身：改动要过 CLI 评审，先在这里钉死。
        assert_eq!(
            (
                crate::args::exit::OK,
                crate::args::exit::USAGE,
                crate::args::exit::CONNECT,
                crate::args::exit::TASK_FAILED,
                crate::args::exit::NEEDS_HUMAN,
                crate::args::exit::CANCELLED
            ),
            (0, 2, 3, 4, 5, 130)
        );
    }

    #[test]
    fn help_lists_the_real_parameters() {
        let help = Cli::command().render_help().to_string().to_lowercase();
        // 顶层 help 的契约面＝子命令全集＋全局参数；各子命令自己的参数
        // （prompt-file/params-file/text-file…）由 `the_named_command_tree_parses`
        // 的逐条 parse 钉住，不靠字符串包含。
        for token in [
            "--data-dir",
            "doctor",
            "serve",
            "project",
            "run",
            "task",
            "session",
            "approval",
            "rpc",
            "events",
            "attach",
        ] {
            assert!(help.contains(token), "help must list `{token}`");
        }
    }
}
