//! R1（路线 Q-N5f）：认出对外动作控件；以及 URL 的站点归属和内置阻止规则。
//! 只决定“要不要走 commit”，不决定能不能做。

use aeroric_protocol::browser::CommitClass;

/// 目标元素的线索，来自快照。
#[derive(Clone, Debug, Default)]
pub struct CommitHint<'a> {
    pub role: &'a str,
    pub name: &'a str,
    /// 元素在 `<form>` 里，且是提交按钮（`type=submit` 或没写 type 的 button）。
    pub form_submit: bool,
    /// 同一个表单里有 `type=password` 的输入框。
    pub form_has_password: bool,
    /// 当前页面的 host。
    pub host: &'a str,
}

/// 关键词按类别排；先匹配到的类别生效。中英文都收，比较时不分大小写。
const WORDS: &[(CommitClass, &[&str])] = &[
    (
        CommitClass::Pay,
        &[
            "支付",
            "付款",
            "购买",
            "下单",
            "结算",
            "pay",
            "buy",
            "checkout",
            "purchase",
            "place order",
        ],
    ),
    (
        CommitClass::Delete,
        &[
            "删除", "移除", "清空", "注销", "delete", "remove", "erase", "destroy",
        ],
    ),
    (
        CommitClass::Login,
        &["登录", "登入", "sign in", "log in", "login", "signin"],
    ),
    (
        CommitClass::Send,
        &[
            "发送", "发布", "回复", "评论", "send", "post", "publish", "reply", "comment", "tweet",
        ],
    ),
    (
        CommitClass::Settings,
        &[
            "保存设置",
            "更改密码",
            "修改密码",
            "授权",
            "save settings",
            "change password",
            "authorize",
            "grant access",
        ],
    ),
    (
        CommitClass::Submit,
        &[
            "提交", "确认", "确定", "保存", "申请", "注册", "submit", "confirm", "save", "apply",
            "register", "sign up",
        ],
    ),
];

/// 支付页面的 host 后缀：在这些站点上的任何按钮点击都按付款处理。
const PAY_HOSTS: &[&str] = &[
    "checkout.stripe.com",
    "paypal.com",
    "alipay.com",
    "pay.weixin.qq.com",
    "checkout.shopify.com",
];

const CLICKABLE: &[&str] = &[
    "button", "link", "menuitem", "checkbox", "radio", "switch", "tab", "option",
];

pub fn classify(hint: &CommitHint<'_>) -> Option<CommitClass> {
    let role = hint.role.to_ascii_lowercase();
    if !CLICKABLE.contains(&role.as_str()) {
        return None;
    }
    let host = hint.host.to_ascii_lowercase();
    if PAY_HOSTS
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")))
        && matches!(role.as_str(), "button" | "link")
    {
        return Some(CommitClass::Pay);
    }
    let name = hint.name.trim().to_lowercase();
    let by_name = (!name.is_empty() && matches!(role.as_str(), "button" | "link" | "menuitem"))
        .then(|| {
            WORDS
                .iter()
                .find(|(_, words)| words.iter().any(|w| matches_word(&name, w)))
                .map(|(class, _)| *class)
        })
        .flatten();
    match (by_name, hint.form_submit) {
        (Some(class), _) => Some(class),
        (None, true) if hint.form_has_password => Some(CommitClass::Login),
        (None, true) => Some(CommitClass::Submit),
        (None, false) => None,
    }
}

/// 英文词要整词匹配（“reply” 不该命中 “replying to …” 之外的东西，“post” 不该命中 “postal”）；
/// 中文按子串。按钮名太长（像一整段说明）不算。
fn matches_word(name: &str, word: &str) -> bool {
    if name.chars().count() > 40 {
        return false;
    }
    if word.is_ascii() {
        name.split(|c: char| !c.is_ascii_alphanumeric() && c != ' ')
            .any(|part| {
                let part = part.trim();
                part == word
                    || part.starts_with(&format!("{word} "))
                    || part.ends_with(&format!(" {word}"))
                    || part.contains(&format!(" {word} "))
            })
    } else {
        name.contains(word)
    }
}

/// 站点检查的结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SiteCheck {
    /// 可以走授权流程；带归一化后的 host。
    Host(String),
    /// 内置阻止或者 URL 不对，带原因。
    Blocked(String),
}

/// URL → host。只允许 http / https；`file:`、`chrome:`、`javascript:`、`data:` 等一律阻止。
/// `reserved_ports` 是宿主自己监听的本机端口，指向它们的也阻止。
pub fn host_of(url: &str, reserved_ports: &[u16]) -> SiteCheck {
    let Ok(parsed) = url::Url::parse(url) else {
        return SiteCheck::Blocked(format!("不是有效的网址：{url}"));
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return SiteCheck::Blocked(format!("不支持 {}: 网址", parsed.scheme()));
    }
    let Some(host) = parsed
        .host_str()
        .map(|h| h.trim_end_matches('.').to_ascii_lowercase())
    else {
        return SiteCheck::Blocked("网址里没有站点".into());
    };
    let local = matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]" | "::1");
    if local {
        if let Some(port) = parsed.port_or_known_default() {
            if reserved_ports.contains(&port) {
                return SiteCheck::Blocked("这是 Aeroric 自己的本机端口".into());
            }
        }
    }
    SiteCheck::Host(host)
}

/// 用户在项目设置里加的阻止清单：`example.com` 同时阻止它的子域名。
pub fn user_blocked(host: &str, blocked: &[String]) -> bool {
    blocked.iter().any(|b| {
        let b = b.trim().trim_start_matches("*.").to_ascii_lowercase();
        !b.is_empty() && (host == b || host.ends_with(&format!(".{b}")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(role: &str, name: &str) -> Option<CommitClass> {
        classify(&CommitHint {
            role,
            name,
            host: "example.com",
            ..Default::default()
        })
    }

    #[test]
    fn names_map_to_classes() {
        assert_eq!(class("button", "提交"), Some(CommitClass::Submit));
        assert_eq!(class("button", "Submit order"), Some(CommitClass::Submit));
        assert_eq!(class("button", "立即支付"), Some(CommitClass::Pay));
        assert_eq!(class("button", "Place order"), Some(CommitClass::Pay));
        assert_eq!(class("button", "删除仓库"), Some(CommitClass::Delete));
        assert_eq!(class("button", "Sign in"), Some(CommitClass::Login));
        assert_eq!(class("button", "登录"), Some(CommitClass::Login));
        assert_eq!(class("button", "发送"), Some(CommitClass::Send));
        assert_eq!(class("button", "Reply"), Some(CommitClass::Send));
        assert_eq!(
            class("button", "Change password"),
            Some(CommitClass::Settings)
        );
        assert_eq!(class("link", "Delete"), Some(CommitClass::Delete));
    }

    #[test]
    fn ordinary_controls_pass() {
        assert_eq!(class("button", "加载更多"), None);
        assert_eq!(class("button", "继续"), None);
        assert_eq!(class("link", "Postal codes"), None);
        assert_eq!(class("textbox", "提交说明"), None);
        assert_eq!(
            class(
                "button",
                "Reply-all settings guide for newcomers to the mailing list"
            ),
            None
        );
    }

    #[test]
    fn form_submit_without_words_still_counts() {
        let hint = CommitHint {
            role: "button",
            name: "Go",
            form_submit: true,
            host: "a.com",
            ..Default::default()
        };
        assert_eq!(classify(&hint), Some(CommitClass::Submit));
        let hint = CommitHint {
            form_has_password: true,
            ..hint
        };
        assert_eq!(classify(&hint), Some(CommitClass::Login));
    }

    #[test]
    fn pay_hosts_make_every_button_pay() {
        let hint = CommitHint {
            role: "button",
            name: "Continue",
            host: "checkout.stripe.com",
            ..Default::default()
        };
        assert_eq!(classify(&hint), Some(CommitClass::Pay));
        let hint = CommitHint {
            host: "www.paypal.com",
            ..hint
        };
        assert_eq!(classify(&hint), Some(CommitClass::Pay));
    }

    #[test]
    fn hosts_and_blocks() {
        assert_eq!(
            host_of("https://Example.COM/a", &[]),
            SiteCheck::Host("example.com".into())
        );
        assert!(matches!(
            host_of("file:///etc/passwd", &[]),
            SiteCheck::Blocked(_)
        ));
        assert!(matches!(
            host_of("javascript:alert(1)", &[]),
            SiteCheck::Blocked(_)
        ));
        assert!(matches!(
            host_of("chrome://settings", &[]),
            SiteCheck::Blocked(_)
        ));
        assert_eq!(
            host_of("http://127.0.0.1:8765/x", &[4000]),
            SiteCheck::Host("127.0.0.1".into())
        );
        assert!(matches!(
            host_of("http://127.0.0.1:4000/x", &[4000]),
            SiteCheck::Blocked(_)
        ));
        assert!(user_blocked("mail.google.com", &["google.com".into()]));
        assert!(!user_blocked("notgoogle.com", &["google.com".into()]));
    }
}
