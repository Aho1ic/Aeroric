use super::*;
use serde_json::json;

fn message(update: Option<SessionUpdateKind>) -> (String, String) {
    match update {
        Some(SessionUpdateKind::Notice { level, message }) => (level, message),
        other => panic!("not a notice: {other:?}"),
    }
}

/// A failed start names the server, how long it took and Codex's reason;
/// our own server also says which tools the turn goes without.
#[test]
fn a_failed_codex_start_names_the_server_the_time_and_the_reason() {
    let mut startups = CodexStartups::default();
    let at = Instant::now();
    let start = |name: &str| json!({"name": name, "status": "starting"});
    assert!(startups.observe(&start(SERVER_NAME), at).is_none());
    let (level, text) = message(startups.observe(
        &json!({"name": SERVER_NAME, "status": "failed",
            "error": "handshake timed out after 10s"}),
        at + Duration::from_millis(10_400),
    ));
    assert_eq!(level, "error");
    assert!(
        text.contains("Aeroric Context 工具（aeroric_context）"),
        "{text}"
    );
    assert!(text.contains("启动 10.4 秒后"), "{text}");
    assert!(text.contains("handshake timed out after 10s"), "{text}");
    assert!(text.contains("用不了记忆"), "{text}");

    startups.observe(&start("github"), at);
    let (_, text) = message(startups.observe(
        &json!({"name": "github", "status": "failed",
            "failureReason": "reauthenticationRequired"}),
        at + Duration::from_secs(2),
    ));
    assert!(
        text.starts_with("MCP 服务 github 没起来（启动 2 秒后）"),
        "{text}"
    );
    assert!(
        text.contains("需要重新登录") && !text.contains("Aeroric 工具"),
        "{text}"
    );
}

/// A quick start is not said; a slow one is, and a cancel is a warning.
#[test]
fn a_slow_start_and_a_cancel_are_said_a_quick_one_is_not() {
    let mut startups = CodexStartups::default();
    let at = Instant::now();
    let start = json!({"name": "linear", "status": "starting"});
    startups.observe(&start, at);
    assert!(startups
        .observe(
            &json!({"name": "linear", "status": "ready"}),
            at + Duration::from_secs(1)
        )
        .is_none());
    startups.observe(&start, at);
    let (level, text) = message(startups.observe(
        &json!({"name": "linear", "status": "ready"}),
        at + Duration::from_secs(7),
    ));
    assert_eq!(
        (level.as_str(), text.as_str()),
        ("info", "MCP 服务 linear 用了 7 秒才准备好")
    );
    let (level, text) =
        message(startups.observe(&json!({"name": "linear", "status": "cancelled"}), at));
    assert_eq!(level, "warning");
    assert_eq!(text, "MCP 服务 linear 的启动被取消了");
    assert!(startups.observe(&json!({"status": "failed"}), at).is_none());
}

/// Claude repeats `mcp_servers` on every turn: a failure is said once,
/// and again only after the server connected in between.
#[test]
fn a_claude_server_that_failed_is_said_once_until_it_connects() {
    let mut startups = ClaudeStartups::default();
    let init = |status: &str| {
        json!({"type": "system", "subtype": "init", "mcp_servers": [
            {"name": SERVER_NAME, "status": status},
            {"name": "github", "status": "connected"}]})
    };
    let first = startups.observe(&init("failed"));
    assert_eq!(first.len(), 1);
    let (level, text) = message(first.into_iter().next());
    assert_eq!(level, "error");
    assert!(
        text.contains("aeroric_context") && text.contains("failed"),
        "{text}"
    );
    assert!(startups.observe(&init("failed")).is_empty());
    assert!(startups.observe(&init("connected")).is_empty());
    assert_eq!(startups.observe(&init("failed")).len(), 1);
    let (level, _) = message(startups.observe(&init("needs-auth")).into_iter().next());
    assert_eq!(level, "warning");
    assert!(startups.observe(&init("pending")).is_empty());
    assert!(startups.observe(&json!({"subtype": "init"})).is_empty());
}

/// `web` was given a key, `open` was not.
fn given() -> GivenUrls {
    let server = |name: &str, headers: &[(&str, &str)]| PackServer {
        name: name.into(),
        url: Some("https://mcp.example.com/mcp".into()),
        headers: headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
        ..PackServer::default()
    };
    GivenUrls::of(&[
        server("web", &[("Authorization", "Bearer h-secret")]),
        server("open", &[]),
        PackServer {
            name: "local".into(),
            command: "x".into(),
            ..PackServer::default()
        },
    ])
}

/// 2026-12-23: Codex says the same of a refused key and of a server that wants
/// a login, and names a command that helps with neither. Of the packs' servers
/// the session says which it is; another server's text stays as it was.
#[test]
fn codex_says_why_a_packs_url_server_was_not_let_in() {
    let mut startups = CodexStartups {
        given: given(),
        ..Default::default()
    };
    let mut said = |name: &str, error: &str, reason: Option<&str>| {
        let failed = json!({"name": name, "status": "failed", "error": error,
            "failureReason": reason});
        message(startups.observe(&failed, Instant::now())).1
    };
    let login = |name: &str| {
        format!("The {name} MCP server is not logged in. Run `codex mcp login {name}`.")
    };
    let refused = "MCP 服务 web 没起来：没有接受填的请求头";
    assert_eq!(said("web", &login("web"), None), refused);
    assert_eq!(
        said(
            "web",
            "The web MCP server requires OAuth reauthentication. Run `codex mcp login web`.",
            Some("reauthenticationRequired")
        ),
        refused
    );
    assert_eq!(
        said(
            "web",
            "unexpected server response: HTTP 401: h-secret",
            None
        ),
        refused
    );
    assert_eq!(
        said("open", &login("open"), None),
        "MCP 服务 open 没起来：要网页登录，暂不支持；有密钥就填到它的请求头里"
    );
    // Anything else is quoted, without the key a server repeated.
    assert_eq!(
        said(
            "web",
            "unexpected server response: HTTP 500: bad token h-secret",
            None
        ),
        "MCP 服务 web 没起来：unexpected server response: HTTP 500: bad token ••••••••"
    );
    for other in ["local", "linear"] {
        assert!(said(other, &login(other), None).contains("Run `codex mcp login"));
    }
    assert_eq!(
        said(
            "linear",
            "error sending request for url (https://x.dev/mcp?api_key=k1)",
            None
        ),
        "MCP 服务 linear 没起来：error sending request for url (https://x.dev/mcp?api_key=••••••••)"
    );
}

/// The same for Claude, which gives a state and no reason.
#[test]
fn claude_says_why_a_packs_url_server_was_not_let_in() {
    let mut startups = ClaudeStartups {
        given: given(),
        ..Default::default()
    };
    let mut said = |name: &str, status: &str| {
        let init = json!({"mcp_servers": [{"name": name, "status": status}]});
        message(startups.observe(&init).into_iter().next()).1
    };
    assert_eq!(
        said("web", "needs-auth"),
        "MCP 服务 web 没连上：没有接受填的请求头（Claude 报告 needs-auth）"
    );
    assert_eq!(
        said("web", "failed"),
        "MCP 服务 web 没连上，可能是没有接受填的请求头（Claude 只报告 failed）"
    );
    assert_eq!(
        said("open", "needs-auth"),
        "MCP 服务 open 没连上：要网页登录，暂不支持；有密钥就填到它的请求头里（Claude 报告 needs-auth）"
    );
    assert_eq!(
        said("open", "failed"),
        "MCP 服务 open 没连上（Claude 报告 failed）"
    );
    assert_eq!(
        said("linear", "needs-auth"),
        "MCP 服务 linear 需要先登录（Claude 报告 needs-auth）"
    );
}

/// An entry Claude leaves out is in no list of servers: only
/// `mcp_server_errors` has it, on every turn. It is said once.
#[test]
fn a_server_claude_leaves_out_is_said_once() {
    let mut startups = ClaudeStartups {
        given: given(),
        ..Default::default()
    };
    let init = json!({"mcp_servers": [], "mcp_server_errors": [
        {"name": "web", "type": "invalid_config", "message": "bad header h-secret"},
        {"name": "workspace", "type": "reserved_name"},
        {"type": "unknown"}]});
    let said: Vec<_> = startups
        .observe(&init)
        .into_iter()
        .map(|update| message(Some(update)))
        .collect();
    assert_eq!(
        said,
        [
            (
                "error".to_string(),
                "MCP 服务 web 被 Claude 跳过了：bad header ••••••••".to_string()
            ),
            (
                "error".to_string(),
                "MCP 服务 workspace 被 Claude 跳过了：reserved_name".to_string()
            ),
        ]
    );
    assert!(startups.observe(&init).is_empty());
}
