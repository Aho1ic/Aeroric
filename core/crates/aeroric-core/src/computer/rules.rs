//! 桌面的硬拒清单和 R1（路线 Q-N5f）：哪些 App 永远不能操作；哪些控件和按键要走 `commit`。
//! 只决定“能不能碰”和“要不要走 commit”，不决定用户批没批。

use aeroric_protocol::computer::CommitClass;

use crate::browser::rules::{classify, CommitHint};

/// 永远不操作的 App（精确匹配 bundle id）：终端类、钥匙串和密码管理器、系统设置、
/// 系统的安全和登录界面。能力清单里也不列，两层都拦。
const HARD_DENY: &[(&str, &str)] = &[
    ("com.apple.Terminal", "终端"),
    ("com.googlecode.iterm2", "终端"),
    ("dev.warp.Warp-Stable", "终端"),
    ("com.mitchellh.ghostty", "终端"),
    ("net.kovidgoyal.kitty", "终端"),
    ("org.alacritty", "终端"),
    ("com.github.wez.wezterm", "终端"),
    ("co.zeit.hyper", "终端"),
    ("com.apple.keychainaccess", "钥匙串"),
    ("com.apple.Passwords", "密码管理器"),
    ("com.1password.1password", "密码管理器"),
    ("com.agilebits.onepassword7", "密码管理器"),
    ("com.bitwarden.desktop", "密码管理器"),
    ("com.apple.systempreferences", "系统设置"),
    ("com.apple.SecurityAgent", "系统安全对话框"),
    ("com.apple.loginwindow", "登录界面"),
    ("com.apple.LocalAuthentication.UIAgent", "系统安全对话框"),
];

/// Aeroric 自己（主 App、helper、以后的伴随 App）一律不操作。
const DENY_PREFIX: &[(&str, &str)] = &[("com.aeroric.", "Aeroric 自己")];

/// 硬拒的话返回原因（“终端”“钥匙串”…），不出审批卡。
pub fn hard_denied(bundle_id: &str) -> Option<&'static str> {
    HARD_DENY
        .iter()
        .find(|(id, _)| id.eq_ignore_ascii_case(bundle_id))
        .map(|(_, why)| *why)
        .or_else(|| {
            DENY_PREFIX
                .iter()
                .find(|(prefix, _)| bundle_id.starts_with(prefix))
                .map(|(_, why)| *why)
        })
}

/// 辅助功能的角色名换成 R1 认的角色（`AXButton` → `button`）。
fn web_role(ax_role: &str) -> &'static str {
    match ax_role {
        "AXButton" | "AXPopUpButton" | "AXMenuButton" => "button",
        "AXLink" => "link",
        "AXMenuItem" | "AXMenuBarItem" => "menuitem",
        "AXCheckBox" => "checkbox",
        "AXRadioButton" => "radio",
        _ => "",
    }
}

/// 在桌面上只是写本地文件、不算对外动作的词：“保存”一个文档改的是本机文件，可以撤回。
const LOCAL_SAVE: &[&str] = &["保存", "存储", "存储…", "保存…", "save", "save…", "save..."];

/// 点这个元素要不要走 commit：`ax_role` 是 `AXButton` 这类，`title` 是按钮或菜单项的文字。
pub fn classify_element(ax_role: &str, title: &str) -> Option<CommitClass> {
    let role = web_role(ax_role);
    if role.is_empty() {
        return None;
    }
    let class = classify(&CommitHint {
        role,
        name: title,
        ..CommitHint::default()
    })?;
    let t = title.trim().to_lowercase();
    if class == CommitClass::Submit && LOCAL_SAVE.contains(&t.as_str()) {
        return None;
    }
    Some(class)
}

/// 菜单命令按最后一级的文字判断（“文件 > 删除”是删除，“文件 > 保存”不算）。
pub fn classify_menu(path: &[String]) -> Option<CommitClass> {
    path.last()
        .and_then(|last| classify_element("AXMenuItem", last))
}

/// 按键：回车可能发出消息或提交表单，一律走 commit（发送）；⌘↩ 同理。
pub fn key_needs_commit(key: &str) -> Option<CommitClass> {
    let k = key.trim().to_ascii_lowercase();
    matches!(k.as_str(), "return" | "enter" | "kp_enter" | "numpad_enter")
        .then_some(CommitClass::Send)
}

/// 快捷键：带回车的组合同上；⌘⌫（删除）按删除。
pub fn hotkey_needs_commit(keys: &[String]) -> Option<CommitClass> {
    let lower: Vec<String> = keys.iter().map(|k| k.trim().to_ascii_lowercase()).collect();
    if lower.iter().any(|k| key_needs_commit(k).is_some()) {
        return Some(CommitClass::Send);
    }
    let cmd = lower
        .iter()
        .any(|k| matches!(k.as_str(), "cmd" | "command" | "meta"));
    let delete = lower
        .iter()
        .any(|k| matches!(k.as_str(), "delete" | "backspace" | "forward_delete"));
    (cmd && delete).then_some(CommitClass::Delete)
}

/// 安全文本框（密码）：输入的内容不记，只记长度。
pub fn is_secure_field(ax_role: &str) -> bool {
    ax_role == "AXSecureTextField"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_keychains_settings_and_aeroric_are_hard_denied() {
        assert_eq!(hard_denied("com.apple.Terminal"), Some("终端"));
        assert_eq!(hard_denied("com.mitchellh.ghostty"), Some("终端"));
        assert_eq!(hard_denied("com.apple.keychainaccess"), Some("钥匙串"));
        assert_eq!(hard_denied("com.apple.systempreferences"), Some("系统设置"));
        assert_eq!(hard_denied("com.aeroric.native.dev"), Some("Aeroric 自己"));
        assert_eq!(hard_denied("com.aeroric.computeruse"), Some("Aeroric 自己"));
        assert_eq!(hard_denied("com.apple.TextEdit"), None);
        assert_eq!(hard_denied("com.apple.calculator"), None);
    }

    #[test]
    fn send_pay_delete_login_buttons_need_commit_in_both_languages() {
        assert_eq!(
            classify_element("AXButton", "发送"),
            Some(CommitClass::Send)
        );
        assert_eq!(
            classify_element("AXButton", "Send"),
            Some(CommitClass::Send)
        );
        assert_eq!(
            classify_element("AXButton", "立即支付"),
            Some(CommitClass::Pay)
        );
        assert_eq!(
            classify_element("AXMenuItem", "删除"),
            Some(CommitClass::Delete)
        );
        assert_eq!(
            classify_element("AXButton", "Sign in"),
            Some(CommitClass::Login)
        );
        assert_eq!(
            classify_element("AXButton", "提交"),
            Some(CommitClass::Submit)
        );
        // 普通按钮、文本框不算。
        assert_eq!(classify_element("AXButton", "Increment"), None);
        assert_eq!(classify_element("AXTextField", "发送"), None);
    }

    #[test]
    fn saving_a_local_document_is_not_an_outward_action() {
        assert_eq!(classify_element("AXMenuItem", "保存"), None);
        assert_eq!(classify_element("AXButton", "Save"), None);
        assert_eq!(classify_menu(&["文件".into(), "保存".into()]), None);
        assert_eq!(
            classify_menu(&["编辑".into(), "删除".into()]),
            Some(CommitClass::Delete)
        );
        // “保存设置”仍按改设置算。
        assert_eq!(
            classify_element("AXButton", "保存设置"),
            Some(CommitClass::Settings)
        );
    }

    #[test]
    fn return_and_cmd_delete_need_commit() {
        assert_eq!(key_needs_commit("Return"), Some(CommitClass::Send));
        assert_eq!(key_needs_commit("tab"), None);
        assert_eq!(
            hotkey_needs_commit(&["cmd".into(), "return".into()]),
            Some(CommitClass::Send)
        );
        assert_eq!(
            hotkey_needs_commit(&["cmd".into(), "delete".into()]),
            Some(CommitClass::Delete)
        );
        assert_eq!(hotkey_needs_commit(&["cmd".into(), "s".into()]), None);
    }
}
