//! 桌面操作 v1 的真 driver 回归（切片 9）：走宿主的 `Computers`，经 helper App 拉起真的
//! cua-driver，对 owner 放行的 App 跑一遍 spike 任务集。默认跳过，只在 Mac mini 上手动跑：
//!
//! ```text
//! AERORIC_COMPUTER_HELPER="<AeroricNative.app>/Contents/Helpers/Aeroric Computer Use.app" \
//!   cargo test -p aeroric-host --test computer_real -- --ignored --nocapture --test-threads=1
//! ```
//!
//! 前提：
//! - 这个 helper 已在“系统设置 › 隐私与安全性”里有辅助功能和屏幕录制两项授权；
//! - spike 的测试 App（`com.trycua.harness.appkit` / `.swiftui` / `.electron`）已用 lsregister 登记；
//! - 没有别的数据目录拉起的 helper 在跑（helper 全机一个，占着控制套接字；先退掉它）；
//! - 同时开着 spike 的 `watch` 记前台 App、光标、Space：期望 0 次变化（最上层窗口的变化单列）。
//!
//! 范围只限 owner 放行的：测试 App、计算器、文本编辑（临时文件）。不碰别的 App。

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use aeroric_core::computer::ComputerStore;
use aeroric_core::sessions::live::host_approvals::HostResponder;
use aeroric_core::sessions::live::Decision;
use aeroric_host::browser::service::Approvals;
use aeroric_host::computer::engine::HelperPort;
use aeroric_host::computer::helper::helper_app;
use aeroric_host::computer::{ActParams, Computers};
use aeroric_protocol::session_live::PendingPermission;
use serde_json::{json, Value};

/// App 卡批“本任务”；对外动作卡批一次；置前卡一律拒绝（真的置前要 owner 挑时间另外验证）。
struct AutoApprove(Arc<OnceLock<Arc<Computers>>>);

impl Approvals for AutoApprove {
    fn raise(&self, task_id: &str, pending: PendingPermission) -> bool {
        let slot = Arc::clone(&self.0);
        let task = task_id.to_string();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let decision = match pending.kind.as_str() {
                "computer.app" => Decision::AllowForSession,
                "computer.foreground" => Decision::Deny { reason: None },
                _ => Decision::AllowOnce,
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

fn ok(v: &Value) -> bool {
    v.get("refused").is_none() && v.get("paused").is_none()
}

fn text(v: &Value) -> &str {
    v["text"].as_str().unwrap_or_default()
}

/// 观察结果里含 `needle` 的第一个元素，写成 `<快照>:<行号>`。标题里有换行时，续行算前一个元素的。
/// `a|b`：先找 a，找不到再找 b（和 spike 一样，SwiftUI 的滚动区域没有 id，退回 `AXScrollArea`）。
fn element(observed: &Value, needle: &str) -> Option<String> {
    needle.split('|').find_map(|n| element_one(observed, n))
}

fn element_one(observed: &Value, needle: &str) -> Option<String> {
    let snap = observed["snapshotId"].as_str()?;
    let mut current: Option<&str> = None;
    for line in text(observed).lines() {
        let tail = match line
            .trim_start()
            .strip_prefix("- [")
            .and_then(|r| r.split_once(']'))
        {
            Some((num, tail)) => {
                current = Some(num);
                tail
            }
            None if line.trim_start().starts_with("- ") => {
                current = None;
                continue;
            }
            None => line,
        };
        if let Some(num) = current.filter(|_| tail.contains(needle)) {
            return Some(format!("{snap}:{num}"));
        }
    }
    None
}

/// 树里 `key=<值>` 的值（测试 App 用 AX 标签暴露状态：`counter=3`、`agreed=true`、`scroll_offset=40`）。
fn state(observed: &Value, key: &str) -> Option<String> {
    let t = text(observed);
    let at = t.find(&format!("{key}="))? + key.len() + 1;
    Some(
        t[at..]
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '"' && *c != ')')
            .collect(),
    )
}

fn act(value: Value) -> ActParams {
    serde_json::from_value(value).unwrap()
}

struct Run {
    c: Arc<Computers>,
    report: Vec<(String, bool, String)>,
}

impl Run {
    fn note(&mut self, what: &str, pass: bool, detail: impl Into<String>) {
        let detail = detail.into();
        println!("{} {what}: {detail}", if pass { "✓" } else { "✗" });
        self.report.push((what.to_string(), pass, detail));
    }

    async fn observe(&self, task: &str, query: Option<&str>) -> Value {
        self.c.observe(task, "p", None, query, false).await
    }

    /// 找元素做一个动作，再读回；`check(前, 后)` 判断有没有生效。
    async fn step(
        &mut self,
        task: &str,
        what: &str,
        needle: &str,
        params: Value,
        check: impl Fn(&Value, &Value) -> (bool, String),
    ) {
        let before = self.observe(task, None).await;
        let Some(el) = element(&before, needle) else {
            let rows: Vec<&str> = text(&before)
                .lines()
                .filter(|l| l.contains("Scroll") || l.contains("scroll"))
                .take(8)
                .collect();
            self.note(
                what,
                false,
                format!("找不到 {needle}；树里和滚动有关的行：{rows:?}"),
            );
            return;
        };
        let mut params = params;
        params["element"] = json!(el);
        let r = self.c.act(task, "p", act(params)).await;
        if !ok(&r) {
            self.note(what, false, format!("被拒：{}", text(&r)));
            return;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
        let after = self.observe(task, None).await;
        let (pass, detail) = check(&before, &after);
        self.note(what, pass, detail);
    }
}

fn changed(key: &'static str) -> impl Fn(&Value, &Value) -> (bool, String) {
    move |a, b| {
        let (x, y) = (state(a, key), state(b, key));
        (
            x.is_some() && y.is_some() && x != y,
            format!("{key} {x:?} -> {y:?}"),
        )
    }
}

fn incremented(a: &Value, b: &Value) -> (bool, String) {
    let n = |v: &Value| state(v, "counter").and_then(|s| s.parse::<i64>().ok());
    let (x, y) = (n(a), n(b));
    (
        matches!((x, y), (Some(x), Some(y)) if y == x + 1),
        format!("counter {x:?} -> {y:?}"),
    )
}

fn shows(needle: String) -> impl Fn(&Value, &Value) -> (bool, String) {
    move |a, b| {
        let pass = !text(a).contains(&needle) && text(b).contains(&needle);
        (
            pass,
            format!("树里{}“{needle}”", if pass { "出现了" } else { "没有" }),
        )
    }
}

async fn harness(run: &mut Run, task: &str, bundle: &str, appkit: bool) {
    let r = run.c.open(task, "p", bundle).await;
    run.note(
        &format!("{task} open"),
        ok(&r),
        text(&r).lines().next().unwrap_or_default(),
    );
    if !ok(&r) {
        return;
    }
    run.step(
        task,
        &format!("{task} click"),
        "btn-increment",
        json!({"action": "click"}),
        incremented,
    )
    .await;
    let typed = format!("aeroric{}", std::process::id() % 1000);
    run.step(
        task,
        &format!("{task} type"),
        "txt-input",
        json!({"action": "type", "text": typed}),
        shows(typed.clone()),
    )
    .await;
    if appkit {
        run.step(
            task,
            &format!("{task} checkbox"),
            "chk-agree",
            json!({"action": "click"}),
            changed("agreed"),
        )
        .await;
        run.step(
            task,
            &format!("{task} popup setValue"),
            "AXPopUpButton",
            json!({"action": "setValue", "value": "Research"}),
            |_, b| {
                let got = state(b, "popup_value");
                (
                    got.as_deref() == Some("Research"),
                    format!("popup_value={got:?}"),
                )
            },
        )
        .await;
    }
    if appkit {
        run.step(
            task,
            &format!("{task} scroll"),
            "scroll-tall|AXScrollArea",
            json!({"action": "scroll", "direction": "down", "amount": 5}),
            changed("scroll_offset"),
        )
        .await;
        return;
    }
    // SwiftUI 的滚动区域不在辅助功能树里（spike 3/3 同样找不到）：改成整窗滚动；
    // 还是不动就记成已知限制，不算回归。
    let before = run.observe(task, None).await;
    let r = run
        .c
        .act(
            task,
            "p",
            act(json!({"action": "scroll", "direction": "down", "amount": 5})),
        )
        .await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let after = run.observe(task, None).await;
    let (pass, detail) = changed("scroll_offset")(&before, &after);
    let what = format!("{task} scroll (window)");
    if pass {
        run.note(&what, true, detail);
    } else {
        println!(
            "～ {what}: 已知限制（spike 同样滚不到）：{detail}；{}",
            text(&r)
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "拉起真的 cua-driver；只在 Mac mini 上手动跑"]
async fn the_real_driver_runs_the_spike_tasks() {
    let app = helper_app().expect("设 AERORIC_COMPUTER_HELPER 指向 Aeroric Computer Use.app");
    // 和产品一样是 `<data>/computer`：helper 按 `--data-dir` 下的 `computer/` 找令牌。路径固定，
    // 因为 helper 起来后一直用第一次的数据目录，每次换目录令牌就对不上；开头清空即可（令牌每次连接重读）。
    let dir = std::env::temp_dir()
        .join("aeroric-computer-real")
        .join("computer");
    let _ = std::fs::remove_dir_all(&dir);
    let store = Arc::new(ComputerStore::open(&dir).unwrap());
    store.set_enabled("p", true).unwrap();
    let port = Arc::new(HelperPort::new(&dir, app, false));
    let slot: Arc<OnceLock<Arc<Computers>>> = Arc::default();
    let c = Computers::new(store, port, Arc::new(AutoApprove(Arc::clone(&slot))));
    c.set_await_slice(5_000);
    let _ = slot.set(Arc::clone(&c));
    let mut run = Run {
        c,
        report: Vec::new(),
    };

    let p = run.c.permissions().await;
    assert!(
        p.accessibility && p.screen_recording,
        "helper 还没有两项系统授权：{p:?}"
    );

    // 1. 计算器：12 × 7 = 84，读回显示。
    let r = run.c.open("calc", "p", "com.apple.calculator").await;
    run.note(
        "calculator open",
        ok(&r),
        text(&r).lines().next().unwrap_or_default(),
    );
    for key in ["AllClear", "One", "Two", "Multiply", "Seven", "Equals"] {
        let o = run.observe("calc", None).await;
        match element(&o, &format!("id={key}")) {
            Some(el) => {
                let r = run
                    .c
                    .act("calc", "p", act(json!({"action": "click", "element": el})))
                    .await;
                if !ok(&r) {
                    run.note(&format!("calculator {key}"), false, text(&r).to_string());
                }
            }
            None => run.note(&format!("calculator {key}"), false, "找不到按钮"),
        }
    }
    tokio::time::sleep(Duration::from_millis(400)).await;
    let o = run.observe("calc", None).await;
    run.note("calculator 12×7=84", text(&o).contains("\"84\""), "显示 84");
    run.c.finish("calc").await;

    // 2. 文本编辑：临时文件，后台输入，菜单“文件 > 保存”，读盘确认。
    // 每次一个新文件名：TextEdit 里可能还开着别的文档（比如 spike 的），要按标题找到这一个窗口。
    let name = format!("note-v1-{}.txt", uuid::Uuid::new_v4().simple());
    let note = dir.join(&name);
    std::fs::write(&note, "start\n").unwrap();
    let _ = std::process::Command::new("/usr/bin/open")
        .args(["-g", "-a", "TextEdit"])
        .arg(&note)
        .status();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let r = run.c.open("edit", "p", "com.apple.TextEdit").await;
    // 打开的回复里列着窗口：`[<id>] <标题>`。选中这个临时文件的窗口（之后的观察都用它）。
    let window = text(&r).split('[').find_map(|part| {
        let (id, title) = part.split_once(']')?;
        title
            .trim_start()
            .starts_with(&name)
            .then(|| id.parse::<u64>().ok())
            .flatten()
    });
    if let Some(id) = window {
        let _ = run.c.observe("edit", "p", Some(id), None, false).await;
    }
    run.note(
        "textedit open",
        ok(&r) && window.is_some(),
        format!(
            "窗口 {window:?}；{}",
            text(&r).lines().next().unwrap_or_default()
        ),
    );
    let typed = "Aeroric 桌面 v1 后台输入".to_string();
    run.step(
        "edit",
        "textedit type",
        "AXTextArea",
        json!({"action": "type", "text": typed}),
        shows(typed.clone()),
    )
    .await;
    let r = run
        .c
        .act(
            "edit",
            "p",
            act(json!({"action": "menu", "path": ["文件", "保存"]})),
        )
        .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let saved = std::fs::read_to_string(&note).unwrap_or_default();
    run.note(
        "textedit save via menu",
        ok(&r) && saved.contains(&typed),
        format!("{}；盘上：{:?}", text(&r), saved.trim()),
    );
    run.c.finish("edit").await;

    // 3–4. AppKit、SwiftUI 测试 App（含 SwiftUI 滚动）。
    harness(&mut run, "appkit", "com.trycua.harness.appkit", true).await;
    harness(&mut run, "swiftui", "com.trycua.harness.swiftui", false).await;
    run.c.finish("swiftui").await;

    // 5. Electron：后台收不到输入 → 置前卡 → 测试里拒绝 → 结构化拒绝，不是假成功。
    let r = run
        .c
        .open("electron", "p", "com.trycua.harness.electron")
        .await;
    if ok(&r) {
        let o = run.observe("electron", None).await;
        if let Some(el) = element(&o, "txt-input") {
            let r = run
                .c
                .act(
                    "electron",
                    "p",
                    act(json!({"action": "type", "text": "x", "element": el})),
                )
                .await;
            run.note(
                "electron background refused, foreground denied",
                !ok(&r),
                text(&r).to_string(),
            );
        } else {
            run.note(
                "electron background refused, foreground denied",
                false,
                "找不到 txt-input",
            );
        }
    } else {
        run.note("electron open", false, text(&r).to_string());
    }
    run.c.finish("electron").await;

    // 6. 硬拒绝：终端、钥匙串、系统设置。
    for bundle in [
        "com.apple.Terminal",
        "com.apple.keychainaccess",
        "com.apple.systempreferences",
    ] {
        let r = run.c.open("guard", "p", bundle).await;
        run.note(
            &format!("hard deny {bundle}"),
            !ok(&r),
            text(&r).to_string(),
        );
    }

    // 7. 最小化后点计数器（AppKit 测试 App，放最后：窗口留在程序坞里）。
    let r = run
        .c
        .act(
            "appkit",
            "p",
            act(json!({"action": "hotkey", "keys": ["cmd", "m"]})),
        )
        .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    run.note("appkit minimize", ok(&r), text(&r).to_string());
    run.step(
        "appkit",
        "appkit click while minimized",
        "btn-increment",
        json!({"action": "click"}),
        incremented,
    )
    .await;
    run.c.finish("appkit").await;

    let failed: Vec<_> = run.report.iter().filter(|(_, pass, _)| !pass).collect();
    println!(
        "\n{} / {} 通过",
        run.report.len() - failed.len(),
        run.report.len()
    );
    // 目录留着（helper.log、driver.log 排查用），下次开跑时清空。
    assert!(failed.is_empty(), "没通过：{failed:#?}");
}
