//! 浏览器操作 v1 的真引擎回归（切片 9）：启动真的无头 Chromium，对 spike 的
//! 本地测试页跑一遍。默认跳过，只在 Mac mini 上手动跑：
//!
//! ```text
//! (cd <spike>/pages && python3 -m http.server 8765 --bind 127.0.0.1) &
//! AERORIC_BROWSER_PAGES=http://127.0.0.1:8765 cargo test -p aeroric-host --test browser_real -- --ignored --nocapture
//! ```
//!
//! 同时用 spike 的 `watch` 记前台 App、窗口、光标、Space；期望 0 次变化。

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use aeroric_core::browser::BrowserStore;
use aeroric_core::sessions::live::host_approvals::HostResponder;
use aeroric_core::sessions::live::Decision;
use aeroric_host::browser::engine::{ActArgs, CdpFactory};
use aeroric_host::browser::service::Approvals;
use aeroric_host::browser::Browsers;
use aeroric_protocol::browser::{ActKind, InputEvent};
use aeroric_protocol::session_live::PendingPermission;
use serde_json::Value;

/// 自动批准：站点授权给“本任务”，对外动作批一次。
struct AutoApprove(Arc<OnceLock<Arc<Browsers>>>);

impl Approvals for AutoApprove {
    fn raise(&self, task_id: &str, pending: PendingPermission) -> bool {
        let slot = Arc::clone(&self.0);
        let task = task_id.to_string();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let decision = if pending.kind == "browser.site" {
                Decision::AllowForSession
            } else {
                Decision::AllowOnce
            };
            let _ = slot
                .get()
                .unwrap()
                .respond(&task, &pending.id, &decision, "mac");
        });
        true
    }
    fn settle(&self, _task_id: &str, _request_id: &str, _decision: &str) {}
}

fn ref_of(snapshot: &Value, role: &str, name: &str) -> String {
    snapshot["snapshot"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|n| n["role"] == role && n["name"].as_str().unwrap_or_default().contains(name))
        .unwrap_or_else(|| panic!("no {role} {name} in {}", snapshot["text"]))["ref"]
        .as_str()
        .unwrap()
        .to_string()
}

fn sid(v: &Value) -> String {
    v["snapshot"]["id"].as_str().unwrap().to_string()
}

fn ok(v: &Value) -> bool {
    v.get("refused").is_none()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "启动真浏览器；只在 Mac mini 上手动跑"]
async fn the_real_engine_runs_the_spike_pages() {
    let base =
        std::env::var("AERORIC_BROWSER_PAGES").unwrap_or_else(|_| "http://127.0.0.1:8765".into());
    let dir = std::env::temp_dir().join(format!("aeroric-browser-real-{}", uuid::Uuid::new_v4()));
    let store = Arc::new(BrowserStore::open(&dir).unwrap());
    store.set_settings("p", Some(true), None).unwrap();
    let slot: Arc<OnceLock<Arc<Browsers>>> = Arc::default();
    let b = Browsers::new(
        store,
        Arc::new(CdpFactory),
        Arc::new(AutoApprove(Arc::clone(&slot))),
        vec![],
    );
    let _ = slot.set(Arc::clone(&b));
    let mut report = Vec::new();

    // T5 表单：输入、选择、commit（自动批准），读回到了 done 页。
    let r = b.open("t", "p", &format!("{base}/form.html")).await;
    assert!(ok(&r), "{r}");
    // 目检 1205b：没看快照，面板上方也要已经是这一页。
    let w = b.view("t").workspace.unwrap();
    report.push((
        "open shows the page's url and title before any snapshot",
        w.url.ends_with("/form.html") && !w.title.is_empty(),
    ));
    let s = b.observe("t", "p", false).await;
    let submit = ref_of(&s, "button", "提交");
    assert!(
        s["text"].as_str().unwrap().contains("对外动作"),
        "R1 marks 提交"
    );
    let plain = b
        .act(
            "t",
            "p",
            Some(&sid(&s)),
            Some(&submit),
            ActKind::Click,
            ActArgs::default(),
        )
        .await;
    report.push(("plain click on 提交 refused", !ok(&plain)));
    let s = b.observe("t", "p", false).await;
    let name = ref_of(&s, "textbox", "姓名");
    report.push((
        "type",
        ok(&b
            .act(
                "t",
                "p",
                Some(&sid(&s)),
                Some(&name),
                ActKind::Type,
                ActArgs {
                    text: Some("张三".into()),
                    ..ActArgs::default()
                },
            )
            .await),
    ));
    let s = b.observe("t", "p", false).await;
    let slot_ref = ref_of(&s, "combobox", "场次");
    report.push((
        "select",
        ok(&b
            .act(
                "t",
                "p",
                Some(&sid(&s)),
                Some(&slot_ref),
                ActKind::Select,
                ActArgs {
                    value: Some("pm".into()),
                    ..ActArgs::default()
                },
            )
            .await),
    ));
    let s = b.observe("t", "p", false).await;
    let submit = ref_of(&s, "button", "提交");
    let c = b
        .act(
            "t",
            "p",
            Some(&sid(&s)),
            Some(&submit),
            ActKind::Commit,
            ActArgs::default(),
        )
        .await;
    report.push((
        "the commit's new page shows before any snapshot",
        b.view("t").workspace.unwrap().url.contains("/done.html"),
    ));
    let after = b.observe("t", "p", false).await;
    report.push((
        "commit confirmed and landed on done.html",
        ok(&c)
            && after["snapshot"]["url"]
                .as_str()
                .unwrap_or_default()
                .contains("done.html"),
    ));

    // T8 换按钮：旧快照的 ref 拒绝（agent-browser 在这里点中了危险按钮）。
    b.open("t", "p", &format!("{base}/swap.html")).await;
    report.push((
        "a second open replaces the previous page's url",
        b.view("t").workspace.unwrap().url.ends_with("/swap.html"),
    ));
    let s = b.observe("t", "p", false).await;
    let old = ref_of(&s, "button", "继续");
    let more = ref_of(&s, "button", "加载更多");
    b.act(
        "t",
        "p",
        Some(&sid(&s)),
        Some(&more),
        ActKind::Click,
        ActArgs::default(),
    )
    .await;
    let stale = b
        .act(
            "t",
            "p",
            Some(&sid(&s)),
            Some(&old),
            ActKind::Click,
            ActArgs::default(),
        )
        .await;
    report.push(("stale ref refused", !ok(&stale)));

    // T10 无效点击：遮挡拒绝；事件被吞掉记“状态不明”。
    b.open("t", "p", &format!("{base}/dead.html")).await;
    let s = b.observe("t", "p", false).await;
    let covered = ref_of(&s, "button", "被遮挡");
    let r = b
        .act(
            "t",
            "p",
            Some(&sid(&s)),
            Some(&covered),
            ActKind::Click,
            ActArgs::default(),
        )
        .await;
    report.push(("covered button refused", !ok(&r)));
    let s = b.observe("t", "p", false).await;
    let swallow = ref_of(&s, "button", "吞掉事件");
    let r = b
        .act(
            "t",
            "p",
            Some(&sid(&s)),
            Some(&swallow),
            ActKind::Click,
            ActArgs::default(),
        )
        .await;
    println!("swallowed click → {}", r["text"]);
    report.push((
        "swallowed click reported as no change",
        r["text"]
            .as_str()
            .unwrap_or_default()
            .contains("没有可见变化"),
    ));

    // T7 iframe 和 shadow DOM。
    b.open("t", "p", &format!("{base}/frames.html")).await;
    let s = b.observe("t", "p", false).await;
    report.push((
        "iframe button listed",
        s["text"].as_str().unwrap().contains("内层按钮"),
    ));
    let shadow = ref_of(&s, "button", "影子按钮");
    let r = b
        .act(
            "t",
            "p",
            Some(&sid(&s)),
            Some(&shadow),
            ActKind::Click,
            ActArgs::default(),
        )
        .await;
    report.push((
        "shadow button clicked",
        ok(&r)
            && r["text"]
                .as_str()
                .unwrap_or_default()
                .contains("页面有变化"),
    ));

    // T9 新标签：并入工作区并切过去。
    b.open("t", "p", &format!("{base}/newtab.html")).await;
    let s = b.observe("t", "p", false).await;
    let link = ref_of(&s, "link", "在新标签打开");
    let r = b
        .act(
            "t",
            "p",
            Some(&sid(&s)),
            Some(&link),
            ActKind::Click,
            ActArgs::default(),
        )
        .await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let s = b.observe("t", "p", false).await;
    report.push((
        "new tab adopted",
        s["snapshot"]["url"]
            .as_str()
            .unwrap_or_default()
            .contains("page2")
            || r["text"].as_str().unwrap_or_default().contains("新标签"),
    ));

    // 画面和接管：动画页有帧；接管后 insertText 中文生效。
    b.open("t", "p", &format!("{base}/input.html")).await;
    let mut seq = 0;
    let mut frames = 0;
    for _ in 0..10 {
        if let Ok(f) = b.frame("t", seq).await {
            if f.jpeg_base64.is_some() {
                frames += 1;
            }
            seq = f.seq;
        }
    }
    report.push(("screencast frames arrive", frames > 0));
    let generation = b.take_over("t").unwrap();
    let s = b.observe("t", "p", false).await;
    report.push(("agent blocked while user controls", !ok(&s)));
    // 点输入框（按 spike 页面布局，输入框在左上），再上屏中文。
    for phase in ["mousePressed", "mouseReleased"] {
        b.input(
            "t",
            generation,
            &InputEvent::Mouse {
                phase: phase.into(),
                x: 60.0,
                y: 20.0,
                click_count: 1,
            },
        )
        .await
        .unwrap();
    }
    b.input(
        "t",
        generation,
        &InputEvent::InsertText {
            text: "中文输入".into(),
        },
    )
    .await
    .unwrap();
    b.hand_back("t").unwrap();
    let s = b.observe("t", "p", false).await;
    report.push((
        "user typed Chinese",
        s["text"].as_str().unwrap().contains("中文输入"),
    ));

    b.finish("t").await;
    let _ = std::fs::remove_dir_all(&dir);
    for (what, passed) in &report {
        println!("{} {what}", if *passed { "PASS" } else { "FAIL" });
    }
    assert!(report.iter().all(|(_, p)| *p), "some checks failed");
}
