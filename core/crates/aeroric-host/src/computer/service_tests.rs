//! 桌面操作服务的场景（prd“验收”列）：假端口、假引擎、假审批卡，不启动 helper 和 cua-driver。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use aeroric_protocol::computer::{ReceiptLayer, KIND_APP, KIND_COMMIT, KIND_FOREGROUND};
use futures_util::future::BoxFuture;

use super::super::engine::{Observed, OpenedApp, WindowInfo};
use super::super::helper::Env;
use super::*;

#[derive(Default)]
struct FakeApprovals {
    raised: Mutex<Vec<(String, PendingPermission)>>,
}

impl Approvals for FakeApprovals {
    fn raise(&self, task_id: &str, pending: PendingPermission) -> bool {
        self.raised.lock().push((task_id.into(), pending));
        true
    }
    fn settle(&self, _task_id: &str, _request_id: &str, _decision: &str) {}
}

impl FakeApprovals {
    fn last(&self) -> PendingPermission {
        self.raised
            .lock()
            .last()
            .cloned()
            .expect("a card was raised")
            .1
    }
    fn count(&self) -> usize {
        self.raised.lock().len()
    }
}

const TREE: &str = "- [0] AXWindow \"未命名\" [actions=[raise]]\n  - [3] AXTextArea = \"\" [id=body]\n  - [5] AXButton \"发送\" [actions=[press]]\n  - [6] AXButton \"格式\" [actions=[press]]\n  - [7] AXSecureTextField (密码) [id=pw]";

struct FakeEngine {
    foreground: bool,
    tree: Mutex<String>,
    snap: AtomicU64,
    calls: Mutex<Vec<(String, Value)>>,
    /// 后台做不到的工具（模拟 Electron 的输入）。
    unavailable: Mutex<HashSet<&'static str>>,
}

impl FakeEngine {
    fn new(foreground: bool) -> Arc<Self> {
        Arc::new(Self {
            foreground,
            tree: Mutex::new(TREE.into()),
            snap: AtomicU64::new(0),
            calls: Mutex::default(),
            unavailable: Mutex::default(),
        })
    }
}

impl DesktopEngine for FakeEngine {
    fn open<'a>(&'a self, _bundle_id: &'a str) -> BoxFuture<'a, Result<OpenedApp, String>> {
        Box::pin(async {
            Ok(OpenedApp {
                pid: 42,
                name: "文本编辑".into(),
                windows: vec![WindowInfo {
                    window_id: 1,
                    title: "未命名".into(),
                    on_screen: true,
                }],
            })
        })
    }
    fn windows(&self, _pid: i64) -> BoxFuture<'_, Result<Vec<WindowInfo>, String>> {
        Box::pin(async {
            Ok(vec![WindowInfo {
                window_id: 1,
                title: "未命名".into(),
                on_screen: true,
            }])
        })
    }
    fn observe<'a>(
        &'a self,
        _pid: i64,
        _w: u64,
        _q: Option<&'a str>,
        _s: bool,
    ) -> BoxFuture<'a, Result<Observed, String>> {
        Box::pin(async move {
            let n = self.snap.fetch_add(1, Ordering::SeqCst) + 1;
            Ok(Observed {
                snapshot_id: format!("s{n}"),
                revision: Some(n),
                tree: self.tree.lock().clone(),
                window_title: "未命名".into(),
                jpeg_base64: None,
            })
        })
    }
    fn act<'a>(&'a self, call: &'a Call) -> BoxFuture<'a, Outcome> {
        Box::pin(async move {
            self.calls
                .lock()
                .push((call.tool.to_string(), call.args.clone()));
            // 和真 driver 一样：每次读树都换新快照，旧快照的元素引用作废。
            if let Some(token) = call.args.get("element_token").and_then(Value::as_str) {
                let latest = format!("s{}", self.snap.load(Ordering::SeqCst));
                if token.split(':').next() != Some(latest.as_str()) {
                    return Outcome::Refused(format!("element_token is stale; latest {latest}"));
                }
            }
            if !self.foreground && self.unavailable.lock().contains(call.tool) {
                return Outcome::BackgroundUnavailable("background_unavailable: Electron".into());
            }
            self.tree
                .lock()
                .push_str("\n  - AXStaticText = \"changed\"");
            Outcome::Done("ok".into())
        })
    }
    fn frame(&self, _pid: i64, _w: u64) -> BoxFuture<'_, Result<Option<String>, String>> {
        Box::pin(async { Ok(Some("AA==".into())) })
    }
}

struct FakePort {
    env: Mutex<Env>,
    engine: Arc<FakeEngine>,
    fg: Arc<FakeEngine>,
    starts: Mutex<Vec<(String, bool, String)>>,
    stops: Mutex<Vec<(String, bool)>>,
}

impl DesktopPort for FakePort {
    fn installed(&self) -> bool {
        true
    }
    fn env(&self) -> BoxFuture<'_, Result<Env, String>> {
        Box::pin(async { Ok(self.env.lock().clone()) })
    }
    fn start<'a>(
        &'a self,
        task: &'a str,
        manifest: &'a Path,
        foreground: bool,
    ) -> BoxFuture<'a, Result<Arc<dyn DesktopEngine>, String>> {
        Box::pin(async move {
            let text = std::fs::read_to_string(manifest).unwrap_or_default();
            self.starts.lock().push((task.into(), foreground, text));
            let e = if foreground {
                Arc::clone(&self.fg)
            } else {
                Arc::clone(&self.engine)
            };
            Ok(e as Arc<dyn DesktopEngine>)
        })
    }
    fn stop<'a>(&'a self, task: &'a str, foreground: bool) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.stops.lock().push((task.into(), foreground)) })
    }
    fn status<'a>(&'a self, _label: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

struct Fixture {
    dir: PathBuf,
    c: Arc<Computers>,
    approvals: Arc<FakeApprovals>,
    port: Arc<FakePort>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fixture() -> Fixture {
    let dir = std::env::temp_dir().join(format!("aeroric-computer-svc-{}", uuid::Uuid::new_v4()));
    let store = Arc::new(ComputerStore::open(&dir).unwrap());
    store.set_enabled("p", true).unwrap();
    let approvals = Arc::new(FakeApprovals::default());
    let port = Arc::new(FakePort {
        env: Mutex::new(Env {
            front: Some("com.google.Chrome".into()),
            locked: false,
            accessibility: true,
            screen_recording: true,
            stable_signature: true,
            driver_present: true,
        }),
        engine: FakeEngine::new(false),
        fg: FakeEngine::new(true),
        starts: Mutex::default(),
        stops: Mutex::default(),
    });
    let c = Computers::new(
        store,
        Arc::clone(&port) as Arc<dyn DesktopPort>,
        Arc::clone(&approvals) as Arc<dyn Approvals>,
    );
    c.set_await_slice(2_000);
    Fixture {
        dir,
        c,
        approvals,
        port,
    }
}

async fn wait_for_card(f: &Fixture, n: usize) {
    for _ in 0..200 {
        if f.approvals.count() >= n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("no card raised");
}

/// 打开文本编辑（本任务允许），读一次，返回快照 id。
async fn opened(f: &Fixture) -> String {
    let c = Arc::clone(&f.c);
    let open = tokio::spawn(async move { c.open("t", "p", "com.apple.TextEdit").await });
    wait_for_card(f, 1).await;
    let card = f.approvals.last();
    assert_eq!(card.kind, KIND_APP);
    f.c.respond("t", &card.id, &Decision::AllowForSession, "mac")
        .unwrap();
    let r = open.await.unwrap();
    assert!(r["text"].as_str().unwrap().contains("已在后台打开"), "{r}");
    let o = f.c.observe("t", "p", None, None, false).await;
    o["snapshotId"].as_str().unwrap().to_string()
}

fn receipts(f: &Fixture) -> Vec<Receipt> {
    f.c.store().receipts("t", 100).unwrap()
}

#[tokio::test]
async fn a_disabled_project_offers_nothing() {
    let f = fixture();
    f.c.store().set_enabled("p", false).unwrap();
    let r = f.c.open("t", "p", "com.apple.TextEdit").await;
    assert_eq!(r["refused"], true);
    assert_eq!(f.approvals.count(), 0);
}

#[tokio::test]
async fn hard_denied_apps_never_ask() {
    let f = fixture();
    for bundle in [
        "com.apple.Terminal",
        "com.apple.keychainaccess",
        "com.aeroric.native.dev",
    ] {
        let r = f.c.open("t", "p", bundle).await;
        assert_eq!(r["refused"], true, "{bundle}");
    }
    assert_eq!(f.approvals.count(), 0);
    assert!(f.port.starts.lock().is_empty());
}

#[tokio::test]
async fn app_grants_follow_the_four_answers() {
    let f = fixture();
    // 拒绝
    let c = Arc::clone(&f.c);
    let h = tokio::spawn(async move { c.open("t", "p", "com.apple.Notes").await });
    wait_for_card(&f, 1).await;
    f.c.respond(
        "t",
        &f.approvals.last().id,
        &Decision::Deny { reason: None },
        "mac",
    )
    .unwrap();
    assert_eq!(h.await.unwrap()["refused"], true);
    // 总是允许：存进项目，下次不问；清单里有它。
    let c = Arc::clone(&f.c);
    let h = tokio::spawn(async move { c.open("t2", "p", "com.apple.TextEdit").await });
    wait_for_card(&f, 2).await;
    let id = f.approvals.last().id;
    assert!(f.c.mark_always(&id));
    f.c.respond("t2", &id, &Decision::AllowForSession, "mac")
        .unwrap();
    assert!(h.await.unwrap()["text"]
        .as_str()
        .unwrap()
        .contains("已在后台打开"));
    assert_eq!(
        f.c.store().saved_grant("p", "com.apple.TextEdit").unwrap(),
        Some(GrantScope::Always)
    );
    let r = f.c.open("t3", "p", "com.apple.TextEdit").await;
    assert!(r["text"].as_str().unwrap().contains("已在后台打开"));
    assert_eq!(f.approvals.count(), 2);
    let (_, fg, manifest) = f.port.starts.lock().last().cloned().unwrap();
    assert!(!fg && manifest.contains("com.apple.TextEdit") && !manifest.contains("display"));
}

#[tokio::test]
async fn missing_system_permissions_stop_before_any_card() {
    let f = fixture();
    f.port.env.lock().screen_recording = false;
    let r = f.c.open("t", "p", "com.apple.TextEdit").await;
    assert_eq!(r["refused"], true);
    assert!(r["text"].as_str().unwrap().contains("屏幕录制"));
    assert_eq!(f.approvals.count(), 0);
}

#[tokio::test]
async fn a_plain_click_on_send_is_refused_and_commit_waits_then_is_confirmed() {
    let f = fixture();
    let snap = opened(&f).await;
    let r =
        f.c.act(
            "t",
            "p",
            ActParams {
                action: Some(ComputerActKind::Click),
                element: Some(format!("{snap}:5")),
                ..ActParams::default()
            },
        )
        .await;
    assert_eq!(r["refused"], true);
    assert!(r["text"].as_str().unwrap().contains("commit"));
    assert!(f.port.engine.calls.lock().is_empty());

    let snap = f.c.observe("t", "p", None, None, false).await["snapshotId"]
        .as_str()
        .unwrap()
        .to_string();
    let c = Arc::clone(&f.c);
    let h = tokio::spawn(async move {
        c.act(
            "t",
            "p",
            ActParams {
                action: Some(ComputerActKind::Commit),
                element: Some(format!("{snap}:5")),
                ..ActParams::default()
            },
        )
        .await
    });
    wait_for_card(&f, 2).await;
    let card = f.approvals.last();
    assert_eq!(card.kind, KIND_COMMIT);
    assert!(card.summary.contains("发送"));
    assert!(
        f.port.engine.calls.lock().is_empty(),
        "nothing is sent before approval"
    );
    f.c.respond("t", &card.id, &Decision::AllowOnce, "phone")
        .unwrap();
    let r = h.await.unwrap();
    assert!(r["text"].as_str().unwrap().contains("读回确认"), "{r}");
    let calls = f.port.engine.calls.lock().clone();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "click");
    // 不带 pid / window_id 的元素动作会被 driver 当成整个桌面的输入拒掉。
    assert_eq!(calls[0].1["pid"], json!(42), "{}", calls[0].1);
    assert_eq!(calls[0].1["window_id"], json!(1), "{}", calls[0].1);
    assert!(calls[0].1.get("element_token").is_some());
    let commit = receipts(&f)
        .into_iter()
        .find(|r| r.action == "commit")
        .unwrap();
    assert_eq!(commit.layer, ReceiptLayer::Confirmed);
    assert_eq!(commit.commit_class, Some(CommitClass::Send));
    assert!(commit.frame_before && commit.frame_after);
    assert_eq!(commit.approval.unwrap().decided_by, "phone");
}

#[tokio::test]
async fn a_denied_commit_does_nothing() {
    let f = fixture();
    let snap = opened(&f).await;
    let c = Arc::clone(&f.c);
    let h = tokio::spawn(async move {
        c.act(
            "t",
            "p",
            ActParams {
                action: Some(ComputerActKind::Commit),
                element: Some(format!("{snap}:5")),
                ..ActParams::default()
            },
        )
        .await
    });
    wait_for_card(&f, 2).await;
    f.c.respond(
        "t",
        &f.approvals.last().id,
        &Decision::Deny { reason: None },
        "mac",
    )
    .unwrap();
    assert_eq!(h.await.unwrap()["refused"], true);
    assert!(f.port.engine.calls.lock().is_empty());
    let commit = receipts(&f)
        .into_iter()
        .find(|r| r.action == "commit")
        .unwrap();
    assert_eq!(commit.layer, ReceiptLayer::Refused);
}

#[tokio::test]
async fn refs_die_after_any_action() {
    let f = fixture();
    let snap = opened(&f).await;
    let typed =
        f.c.act(
            "t",
            "p",
            ActParams {
                action: Some(ComputerActKind::Type),
                element: Some(format!("{snap}:3")),
                text: Some("你好".into()),
                ..ActParams::default()
            },
        )
        .await;
    assert!(
        typed["text"].as_str().unwrap().contains("读回确认"),
        "{typed}"
    );
    let again =
        f.c.act(
            "t",
            "p",
            ActParams {
                action: Some(ComputerActKind::Click),
                element: Some(format!("{snap}:6")),
                ..ActParams::default()
            },
        )
        .await;
    assert_eq!(again["refused"], true);
    assert!(again["text"].as_str().unwrap().contains("computer_observe"));
    let r = receipts(&f)
        .into_iter()
        .find(|r| r.action == "type")
        .unwrap();
    assert_eq!(r.params.text_len, Some(2));
}

/// 2026-12-11: the read-back after an action is the next observation; its
/// refs work at once, so a run of steps needs no computer_observe between.
#[tokio::test]
async fn the_read_back_hands_over_fresh_refs() {
    let f = fixture();
    let snap = opened(&f).await;
    let typed =
        f.c.act(
            "t",
            "p",
            ActParams {
                action: Some(ComputerActKind::Type),
                element: Some(format!("{snap}:3")),
                text: Some("你好".into()),
                ..ActParams::default()
            },
        )
        .await;
    let text = typed["text"].as_str().unwrap();
    assert!(text.contains("下面是动作后的窗口"), "{typed}");
    let fresh = text
        .split("快照：")
        .nth(1)
        .and_then(|rest| rest.split('（').next())
        .unwrap()
        .to_string();
    assert_ne!(fresh, snap);
    assert!(text.contains("AXButton \"格式\""), "{typed}");
    let again =
        f.c.act(
            "t",
            "p",
            ActParams {
                action: Some(ComputerActKind::Click),
                element: Some(format!("{fresh}:6")),
                ..ActParams::default()
            },
        )
        .await;
    assert_ne!(again["refused"], true, "{again}");
}

#[tokio::test]
async fn typing_into_a_password_field_is_recorded_without_content() {
    let f = fixture();
    let snap = opened(&f).await;
    f.c.act(
        "t",
        "p",
        ActParams {
            action: Some(ComputerActKind::Type),
            element: Some(format!("{snap}:7")),
            text: Some("hunter2".into()),
            ..ActParams::default()
        },
    )
    .await;
    let r = receipts(&f)
        .into_iter()
        .find(|r| r.action == "type")
        .unwrap();
    assert!(r.params.redacted);
    let body = serde_json::to_string(&r).unwrap();
    assert!(!body.contains("hunter2"));
}

#[tokio::test]
async fn the_agent_waits_while_the_user_is_using_the_target_app() {
    let f = fixture();
    let snap = opened(&f).await;
    f.port.env.lock().front = Some("com.apple.TextEdit".into());
    let r =
        f.c.act(
            "t",
            "p",
            ActParams {
                action: Some(ComputerActKind::Click),
                element: Some(format!("{snap}:6")),
                ..ActParams::default()
            },
        )
        .await;
    assert_eq!(r["paused"], true);
    assert!(f.port.engine.calls.lock().is_empty());
    assert_eq!(
        f.c.view("t").workspace.unwrap().paused,
        Some(PauseReason::UserUsingTarget)
    );
    f.port.env.lock().locked = true;
    f.port.env.lock().front = None;
    let r =
        f.c.act(
            "t",
            "p",
            ActParams {
                action: Some(ComputerActKind::Click),
                element: Some(format!("{snap}:6")),
                ..ActParams::default()
            },
        )
        .await;
    assert_eq!(r["paused"], true);
    assert_eq!(
        f.c.view("t").workspace.unwrap().paused,
        Some(PauseReason::ScreenLocked)
    );
}

#[tokio::test]
async fn background_unavailable_asks_to_bring_the_app_forward_on_the_mac_only_and_runs_once() {
    let f = fixture();
    f.port.engine.unavailable.lock().insert("type_text");
    let snap = opened(&f).await;
    let c = Arc::clone(&f.c);
    let h = tokio::spawn(async move {
        c.act(
            "t",
            "p",
            ActParams {
                action: Some(ComputerActKind::Type),
                element: Some(format!("{snap}:3")),
                text: Some("hi".into()),
                ..ActParams::default()
            },
        )
        .await
    });
    wait_for_card(&f, 2).await;
    let card = f.approvals.last();
    assert_eq!(card.kind, KIND_FOREGROUND);
    assert!(card.options.iter().any(|o| o == "macOnly"));
    assert!(
        f.c.respond("t", &card.id, &Decision::AllowOnce, "phone")
            .is_err(),
        "foreground needs the Mac"
    );
    f.c.respond("t", &card.id, &Decision::AllowOnce, "mac")
        .unwrap();
    let r = h.await.unwrap();
    assert!(r["text"].as_str().unwrap().contains("前台执行"), "{r}");
    // 临时 driver：用置前清单起一次、执行一次、马上停掉。
    let starts = f.port.starts.lock().clone();
    let fg: Vec<_> = starts.iter().filter(|(_, fg, _)| *fg).collect();
    assert_eq!(fg.len(), 1);
    assert!(fg[0].2.contains("display: true") && !fg[0].2.contains("list_windows"));
    assert_eq!(
        f.port
            .fg
            .calls
            .lock()
            .iter()
            .filter(|(t, _)| t == "type_text")
            .count(),
        1
    );
    assert!(f.port.stops.lock().contains(&("t".into(), true)));
    // 代次加一：旧引用作废。
    assert!(f.c.view("t").workspace.unwrap().generation >= 2);
}

#[tokio::test]
async fn stop_cancels_waiting_cards_and_stops_the_driver() {
    let f = fixture();
    let snap = opened(&f).await;
    let c = Arc::clone(&f.c);
    let h = tokio::spawn(async move {
        c.act(
            "t",
            "p",
            ActParams {
                action: Some(ComputerActKind::Commit),
                element: Some(format!("{snap}:5")),
                ..ActParams::default()
            },
        )
        .await
    });
    wait_for_card(&f, 2).await;
    f.c.stop("t").await.unwrap();
    assert_eq!(h.await.unwrap()["refused"], true);
    assert!(f.port.engine.calls.lock().is_empty());
    assert!(f.port.stops.lock().contains(&("t".into(), false)));
    assert!(!f.c.view("t").workspace.unwrap().running);
}

/// 守卫：`open` 只在 helper.rs；前台只有 engine.rs 的一个入口；宿主代码里不出现 bring_to_front。
#[test]
fn source_scan_keeps_the_foreground_and_launch_paths_narrow() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/computer");
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if name.ends_with("_tests.rs") {
            continue;
        }
        let src = std::fs::read_to_string(&path).unwrap();
        // 只看产品代码：文件内的测试模块里会出现被拒工具的原文。
        let src = src.split("#[cfg(test)]").next().unwrap_or_default();
        let code: String = src
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !code.contains("bring_to_front"),
            "{name} mentions bring_to_front"
        );
        assert!(!code.contains("NSWorkspace"), "{name} mentions NSWorkspace");
        let opens = code.matches("\"/usr/bin/open\"").count()
            + code.matches("Command::new(\"open\")").count();
        if name == "helper.rs" {
            assert_eq!(opens, 1, "helper.rs launches the helper exactly once");
        } else {
            assert_eq!(opens, 0, "{name} must not call open");
        }
        // 投递方式只在 engine.rs 里设；前台只有一个入口。
        let delivery = code.matches("delivery_mode").count();
        if name == "engine.rs" {
            assert!(delivery >= 1);
            assert_eq!(
                code.matches("\"foreground\"").count(),
                1,
                "engine.rs has one foreground delivery path"
            );
        } else {
            assert_eq!(delivery, 0, "{name} must not set delivery_mode");
        }
    }
}
