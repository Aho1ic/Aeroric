//! cua-driver 的能力清单（capability manifest v3）。driver 一律 bounded 模式，清单由这里按
//! “本任务已授权的 App”生成；清单之外的 App、资源和工具，driver 自己就拒（桌面 spike 实测）。
//!
//! - 常规清单：不开 `desktop.display`（开了全屏截图也一起放开），列窗口要带 pid；
//! - 置前清单：只在用户批准置前卡片之后，给一个临时 driver 用一次。前台投递在 Cua 里属于
//!   “整个桌面的输入”，只认 `desktop.display: true`，按窗口放行做不到（切片 0 验证）；
//!   所以这份清单只列目标 App、只列动作工具，不列全屏截图和列窗口。

use super::rules::hard_denied;

/// 常规 driver 能用的工具。不列：`bring_to_front`、`get_desktop_state`、`clipboard_*`、
/// `browser_*`、`agent_display`、`run_script`、`run_steps`、`kill_app`、录制类。
pub const TOOLS: &[&str] = &[
    "check_permissions",
    "launch_app",
    "list_windows",
    "get_window_state",
    "verify_state",
    "click",
    "type_text",
    "press_key",
    "hotkey",
    "scroll",
    "set_value",
    "invoke_menu",
];

/// 置前那个临时 driver 能用的工具：重新读一次目标窗口，再执行那一个动作。
pub const FOREGROUND_TOOLS: &[&str] = &[
    "get_window_state",
    "click",
    "type_text",
    "press_key",
    "hotkey",
    "scroll",
    "set_value",
    "invoke_menu",
];

/// 永远不能出现在任何清单里的工具（测试钉住）。
pub const NEVER: &[&str] = &[
    "bring_to_front",
    "get_desktop_state",
    "clipboard_read",
    "clipboard_write",
    "agent_display",
    "run_script",
    "run_steps",
    "kill_app",
    "browser_prepare",
    "browser_navigate",
    "browser_click",
    "browser_type",
];

fn yaml_str(s: &str) -> String {
    // bundle id 只含字母数字、点、横线；保险起见一律加引号并转义。
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// 常规清单。`apps` 是本任务已授权的 bundle id；硬拒的 App 即使混进来也不写进去。
pub fn regular(apps: &[String]) -> String {
    render(apps, TOOLS, false)
}

/// 置前清单：只有目标 App。目标被硬拒时返回 `None`。
pub fn foreground(bundle_id: &str) -> Option<String> {
    if hard_denied(bundle_id).is_some() {
        return None;
    }
    Some(render(&[bundle_id.to_string()], FOREGROUND_TOOLS, true))
}

fn render(apps: &[String], tools: &[&str], display: bool) -> String {
    let mut out = String::from(
        "# Aeroric 生成（桌面操作 v1），每次启动 driver 前重写；不要手改。\nversion: 3\nexpires_after: 12h\nidle_timeout: 2h\nresources:\n",
    );
    if display {
        out.push_str("  desktop:\n    display: true\n");
    }
    let mut seen = std::collections::BTreeSet::new();
    let apps: Vec<&String> = apps
        .iter()
        .filter(|a| hard_denied(a).is_none() && !a.trim().is_empty() && seen.insert(a.as_str()))
        .collect();
    if apps.is_empty() {
        out.push_str("  apps: []\n");
    } else {
        out.push_str("  apps:\n");
        for app in apps {
            out.push_str(&format!(
                "    - bundle_id: {}\n      launch: true\n",
                yaml_str(app)
            ));
        }
    }
    out.push_str("allow:\n  tools:\n");
    for tool in tools {
        out.push_str(&format!("    - {tool}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regular_manifest_lists_only_granted_apps_and_safe_tools() {
        let m = regular(&[
            "com.apple.TextEdit".into(),
            "com.apple.Terminal".into(),
            "com.aeroric.native.dev".into(),
            "com.apple.TextEdit".into(),
        ]);
        assert!(m.contains("bundle_id: \"com.apple.TextEdit\""));
        assert_eq!(m.matches("com.apple.TextEdit").count(), 1);
        assert!(!m.contains("Terminal") && !m.contains("com.aeroric"));
        assert!(!m.contains("display"));
        for never in NEVER {
            assert!(!m.contains(never), "{never} must not be allowed");
        }
        assert!(m.contains("version: 3") && m.contains("idle_timeout"));
    }

    #[test]
    fn foreground_manifest_opens_display_for_one_app_without_full_screen_tools() {
        let m = foreground("com.trycua.harness.electron").unwrap();
        assert!(m.contains("display: true"));
        assert!(m.contains("com.trycua.harness.electron"));
        assert!(!m.contains("list_windows") && !m.contains("launch_app"));
        for never in NEVER {
            assert!(!m.contains(never), "{never} must not be allowed");
        }
        assert!(foreground("com.apple.keychainaccess").is_none());
    }

    #[test]
    fn an_empty_grant_set_still_parses_as_a_manifest_with_no_apps() {
        let m = regular(&[]);
        assert!(m.contains("apps: []"));
    }
}
