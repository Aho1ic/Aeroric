//! 模型列表探测的网络部分。
//!
//! 从 `app_settings.rs` 整块搬出来,内容一行没改。构造探测用的 HTTP 客户端、
//! 按候选链逐个试、地址级故障转移都在这里。判定策略那个 enum
//! (`ModelDetectionPolicy`)在兄弟模块 `models.rs`,靠 `use super::*;` 取。
//!
//! 这里的代理处理有两条和别处不同的规则,原注释都在:只有 `LocalUser` 会套
//! 应用内代理(`PairedDevice` 必须直连,否则代理自己解析域名会绕开
//! `resolve_to_addrs` 钉死的「已过滤私网」地址,桌面端就成了探内网的跳板);
//! 以及 `no_proxy` 会额外追加 loopback 与私网网段。

use super::*;

/// 探测客户端最多尝试几个上游地址。
///
/// 每次尝试都要重跑整条候选链,而共享 deadline 是固定的;3 个足以跨过「几个地址里
/// 坏一个」的常见情形,再多只是把预算耗在同一个不可用的上游上。
pub(super) const MODEL_DETECT_MAX_ADDRESS_ATTEMPTS: usize = 3;

/// 探测客户端是否要套应用内代理。
///
/// 仅 [`ModelDetectionPolicy::LocalUser`] 走代理。`PairedDevice` 保持直连是刻意的:
/// 那条路径靠 `resolve_to_addrs` 把域名钉死在「已过滤掉私网」的地址上,以防配对手机
/// 拿桌面端当跳板探内网;而代理会自己解析域名,钉死随之失效,闸门就形同虚设。
///
/// 调用方还用它决定「是否做地址故障转移」:走代理时目标地址由代理决定,
/// 本机解析出的地址在那条路径上根本用不到(`resolve_to_addrs` 只影响直连)。
pub(super) fn detect_proxy_applies(settings: &ProxySettings, policy: ModelDetectionPolicy) -> bool {
    matches!(policy, ModelDetectionPolicy::LocalUser)
        && !normalize_proxy_url(&settings.url).is_empty()
}

/// 给探测客户端套上应用内代理设置。
///
/// 形状与 `agent_tools.rs::http_client()` 一致(`Proxy::all` + `basic_auth` + `NoProxy`),
/// 差别只在 `no_proxy` 会额外追加 loopback / 私网 —— 详见 [`detect_no_proxy_rules`]。
pub(super) fn apply_detect_proxy(
    builder: reqwest::ClientBuilder,
    settings: &ProxySettings,
    policy: ModelDetectionPolicy,
) -> Result<reqwest::ClientBuilder, String> {
    if !detect_proxy_applies(settings, policy) {
        return Ok(builder);
    }
    let mut proxy = reqwest::Proxy::all(normalize_proxy_url(&settings.url))
        .map_err(|error| format!("Invalid proxy configuration: {error}"))?;
    let username = settings.username.trim();
    if !username.is_empty() {
        proxy = proxy.basic_auth(username, settings.password.trim());
    }
    proxy = proxy.no_proxy(reqwest::NoProxy::from_string(&detect_no_proxy_rules(
        &settings.no_proxy,
    )));
    Ok(builder.proxy(proxy))
}

/// 在用户的 `no_proxy` 之外追加 loopback 与私网网段。
///
/// 本机 base URL(Ollama、应用自带的 local_router)被推去代理后会从「能用」变成
/// 「连不上」—— 代理通常不会把请求转回发起方的 loopback。用户没有理由为了让
/// 模型探测工作而手写这些例外,所以在这里兜住。
pub(crate) fn detect_no_proxy_rules(user_rules: &str) -> String {
    const LOCAL_RULES: &[&str] = &[
        "127.0.0.1",
        "::1",
        "localhost",
        "10.0.0.0/8",
        "172.16.0.0/12",
        "192.168.0.0/16",
    ];
    let mut rules: Vec<&str> = user_rules
        .split(',')
        .map(str::trim)
        .filter(|rule| !rule.is_empty())
        .collect();
    for rule in LOCAL_RULES {
        if !rules
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(rule))
        {
            rules.push(rule);
        }
    }
    rules.join(",")
}

/// C5 (2026-11-19): why nothing was sent for a connection that asks for the
/// global proxy when none is set.
pub const NO_GLOBAL_PROXY: &str = "Global proxy is not configured; no request was sent";

/// C5: the proxy a connection's requests take — the same answer for the
/// connection test, the model catalog, Aeroric's own calls and the gateway:
/// the global proxy only when the connection opts in. Opted in with none
/// set, nothing is sent; it is never quietly sent direct (Q139).
pub fn connection_proxy(
    use_global_proxy: bool,
    global: &ProxySettings,
) -> Result<ProxySettings, String> {
    if !use_global_proxy {
        return Ok(ProxySettings::default());
    }
    if normalize_proxy_url(&global.url).is_empty() {
        return Err(NO_GLOBAL_PROXY.to_string());
    }
    Ok(global.clone())
}

/// C5: the global proxy settings as saved (a blocking read).
pub fn global_proxy_settings() -> ProxySettings {
    load_settings_internal().proxy_settings
}

/// C5: the global proxy settings, read only when a connection opts in.
async fn global_proxy(wanted: bool) -> Result<ProxySettings, String> {
    if !wanted {
        return Ok(ProxySettings::default());
    }
    tokio::task::spawn_blocking(|| load_settings_internal().proxy_settings)
        .await
        .map_err(|error| error.to_string())
}

/// C5: the gateway's form of [`connection_proxy`]'s answer, built by the
/// same rules as [`apply_detect_proxy`]: the URL normalized, basic auth when
/// a user is set, and the user's `no_proxy` plus loopback and private ranges.
/// `None`: direct.
pub fn gateway_proxy(
    settings: &ProxySettings,
) -> Result<Option<crate::local_router::RouterOutboundProxy>, String> {
    let url = normalize_proxy_url(&settings.url);
    if url.is_empty() {
        return Ok(None);
    }
    let username = settings.username.trim();
    let password = if username.is_empty() {
        ""
    } else {
        settings.password.trim()
    };
    crate::local_router::RouterOutboundProxy::new(
        url,
        detect_no_proxy_rules(&settings.no_proxy),
        username,
        password,
    )
    .map(Some)
    .map_err(|error| format!("Invalid proxy configuration: {}", error.message))
}

/// 构造一个探测客户端。`pinned` 非空时把 host 钉在这些地址上(地址故障转移用)。
pub(super) fn build_detect_client(
    base_url: &url::Url,
    proxy_settings: &ProxySettings,
    policy: ModelDetectionPolicy,
    pinned: &[SocketAddr],
) -> Result<reqwest::Client, String> {
    let builder = reqwest::Client::builder()
        // 候选端点串行探测,总预算在 models.rs 内按 deadline 控制,
        // 这里不再设客户端级总超时,避免第一个慢候选耗尽后续机会。
        .redirect(reqwest::redirect::Policy::none())
        // 黑洞地址(TCP 通、TLS 不返回)要在这里被判死,而不是拖到请求超时。
        .connect_timeout(MODEL_DETECT_CONNECT_TIMEOUT);
    let mut builder = apply_detect_proxy(builder, proxy_settings, policy)?;
    if !pinned.is_empty() {
        let host = base_url
            .host_str()
            .ok_or_else(|| "Base URL must include a host".to_string())?;
        // 候选端点与 base URL 同源(仅替换 path),因此固定解析对全部候选生效。
        builder = builder.resolve_to_addrs(host, pinned);
    }
    builder.build().map_err(|error| error.to_string())
}

pub(super) async fn detect_agent_models_with_policy(
    kind: AgentSetupKind,
    base_url: String,
    api_key: String,
    policy: ModelDetectionPolicy,
) -> Result<AgentModels, String> {
    let api_key = api_key.trim().to_string();
    if api_key.is_empty() {
        return Err("API key is required".to_string());
    }
    let base_url = validate_model_base_url(&base_url, policy)?;

    let resolved_addresses = if matches!(policy, ModelDetectionPolicy::PairedDevice) {
        Some(resolve_remote_model_addresses(&base_url).await?)
    } else {
        None
    };
    // 有锁 + 文件 IO,不能在 async 里直接阻塞(与 `list_agent_models` 一致)。
    let proxy_settings = tokio::task::spawn_blocking(|| load_settings_internal().proxy_settings)
        .await
        .map_err(|error| error.to_string())?;

    let pinned = resolved_addresses.clone().unwrap_or_default();

    // 地址故障转移只在「直连 + 本机用户」时有意义:代理路径的目标地址由代理决定,
    // PairedDevice 路径已经把全部允许的地址一次性钉好了。
    let failover_addresses =
        if detect_proxy_applies(&proxy_settings, policy) || resolved_addresses.is_some() {
            Vec::new()
        } else {
            resolve_local_model_addresses(&base_url).await
        };

    detect_models_over_http(
        &kind,
        &base_url,
        &api_key,
        policy,
        &proxy_settings,
        &pinned,
        &failover_addresses,
    )
    .await
}

/// 模型探测的网络部分:客户端构造 + 候选探测 + 地址故障转移 + 公开目录兜底。
///
/// 与 [`detect_agent_models_with_policy`] 分开是为了让测试能注入 `proxy_settings` 与
/// 地址列表,而不必读写真实的 `~/.aeroric/settings.json`。
pub(super) async fn detect_models_over_http(
    kind: &AgentSetupKind,
    base_url: &url::Url,
    api_key: &str,
    policy: ModelDetectionPolicy,
    proxy_settings: &ProxySettings,
    pinned: &[SocketAddr],
    failover_addresses: &[SocketAddr],
) -> Result<AgentModels, String> {
    let (models, detect) = fetch_model_catalog_over_http(
        kind,
        base_url,
        api_key,
        policy,
        proxy_settings,
        pinned,
        failover_addresses,
    )
    .await?;
    // 复用最终成功的那个客户端:否则余额查询会重新解析域名,可能又踩到黑洞地址。
    let balance = fetch_agent_balance(&detect, base_url.as_str(), api_key).await;
    Ok(AgentModels {
        models,
        balance,
        reasoning_effort: None,
        reasoning_speed: None,
    })
}

/// 只读模型目录（Q134：获取模型不顺带推理或查余额）。返回模型 id 与最终成功的客户端，
/// 供需要余额的旧调用方复用。
pub(super) async fn fetch_model_catalog_over_http(
    kind: &AgentSetupKind,
    base_url: &url::Url,
    api_key: &str,
    policy: ModelDetectionPolicy,
    proxy_settings: &ProxySettings,
    pinned: &[SocketAddr],
    failover_addresses: &[SocketAddr],
) -> Result<(Vec<String>, reqwest::Client), String> {
    let candidates = model_endpoint_candidates(base_url);

    // 每次尝试钉住的地址。
    //
    // 有 `failover_addresses` 时**每一轮都钉一个具体地址**,而不是先来一轮不钉的:
    // 不钉的那轮由 hyper 自己挑地址,失败后我们无从得知它挑了谁,只能从头再试一遍
    // 同一批地址 —— 首地址正是黑洞时,那 4s 建连超时会白付两次。
    let attempts: Vec<&[SocketAddr]> = if failover_addresses.len() > 1 {
        failover_addresses
            .iter()
            .take(MODEL_DETECT_MAX_ADDRESS_ATTEMPTS)
            .map(std::slice::from_ref)
            .collect()
    } else {
        vec![pinned]
    };

    // 全部尝试共享同一个 deadline,总等待不随重试次数线性放大。
    let deadline = std::time::Instant::now() + MODEL_DETECT_TOTAL_BUDGET;
    let mut detect = build_detect_client(base_url, proxy_settings, policy, attempts[0])?;
    let mut failures = DetectionFailures::default();
    let mut detected = Err("Model detection failed: no endpoint candidates".to_string());

    for (index, addresses) in attempts.iter().enumerate() {
        if index > 0 {
            if std::time::Instant::now() >= deadline {
                break;
            }
            detect = build_detect_client(base_url, proxy_settings, policy, addresses)?;
        }
        let mut attempt_failures = DetectionFailures::default();
        detected = fetch_agent_model_json_from_candidates(
            &detect,
            &candidates,
            kind,
            api_key,
            &mut attempt_failures,
            deadline,
        )
        .await;
        // 这一轮的结论覆盖上一轮:它才是最终要报给用户的原因。
        failures = attempt_failures;
        // 拿到响应(成功或上游明确拒绝)就停 —— 换地址只对传输层失败有意义。
        // 某个 A 记录接受 TCP 却让 TLS 卡死时,hyper 不会自己换地址,只能由这里驱动。
        if detected.is_ok() || !failures.transport || failures.auth {
            break;
        }
    }

    let models = match detected {
        Ok((value, _endpoint)) => parse_model_ids(value),
        Err(error) => {
            // 只有在「所有候选都是端点不存在」时才退到公开目录:出现过上游拒绝就必须
            // 把错误报出去,否则会把 API Key 无效伪装成一份不可用的模型列表。
            // 传输层失败同理不该兜底 —— 网络都没通,公开目录也拿不到可信结果。
            if failures.auth || failures.transport {
                return Err(error);
            }
            let public = fetch_public_model_catalog(
                &detect,
                &public_model_catalog_candidates(base_url),
                kind,
            )
            .await;
            match public {
                Some(models) if !models.is_empty() => models,
                _ => return Err(error),
            }
        }
    };
    Ok((models, detect))
}

/// `agent_connections` 的目录获取入口：本机用户策略（SSRF 闸门、地址故障转移照旧），
/// 代理仅在连接勾选时套用（Q139：默认直连，代理失败不暗中改走直连）。
pub async fn fetch_connection_catalog(
    kind: AgentSetupKind,
    base_url: &str,
    api_key: &str,
    use_global_proxy: bool,
) -> Result<Vec<String>, String> {
    // C5: the same decision as the gateway's (`connection_proxy`).
    let proxy_settings =
        connection_proxy(use_global_proxy, &global_proxy(use_global_proxy).await?)?;
    fetch_connection_catalog_via(kind, base_url, api_key, &proxy_settings).await
}

/// C5: [`fetch_connection_catalog`] over an already decided proxy.
pub async fn fetch_connection_catalog_via(
    kind: AgentSetupKind,
    base_url: &str,
    api_key: &str,
    proxy_settings: &ProxySettings,
) -> Result<Vec<String>, String> {
    let api_key = api_key.trim();
    if api_key.is_empty() {
        return Err("API key is required".to_string());
    }
    let policy = ModelDetectionPolicy::LocalUser;
    let base_url = validate_model_base_url(base_url, policy)?;
    let proxy_settings = proxy_settings.clone();
    let failover_addresses = if detect_proxy_applies(&proxy_settings, policy) {
        Vec::new()
    } else {
        resolve_local_model_addresses(&base_url).await
    };
    let (models, _client) = fetch_model_catalog_over_http(
        &kind,
        &base_url,
        api_key,
        policy,
        &proxy_settings,
        &[],
        &failover_addresses,
    )
    .await?;
    Ok(models)
}

/// What a one-off test request to a connection returned.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionProbe {
    pub elapsed_ms: u64,
    pub status: u16,
    /// The start of the reply text, or of the error body.
    pub excerpt: String,
}

/// Send one minimal request (`ping`, a token or so of output) to a connection
/// over `protocol` (`responses` | `messages` | `chat_completions`). Costs a
/// tiny amount of quota; the UI says so before the user clicks (G2).
/// Output budget for a connection test: enough for a reasoning model to get
/// past its thinking and answer, still only a few tokens of credit.
pub const PROBE_MAX_TOKENS: u32 = 64;
const PROBE_PROMPT: &str = "Reply with the single word: pong";

pub async fn probe_connection(
    base_url: &str,
    api_key: &str,
    use_global_proxy: bool,
    protocol: &str,
    model: &str,
) -> Result<ConnectionProbe, String> {
    // C5: the same decision as the gateway's (`connection_proxy`).
    let proxy_settings =
        connection_proxy(use_global_proxy, &global_proxy(use_global_proxy).await?)?;
    probe_connection_via(base_url, api_key, &proxy_settings, protocol, model).await
}

/// C5: [`probe_connection`] over an already decided proxy.
pub async fn probe_connection_via(
    base_url: &str,
    api_key: &str,
    proxy_settings: &ProxySettings,
    protocol: &str,
    model: &str,
) -> Result<ConnectionProbe, String> {
    let policy = ModelDetectionPolicy::LocalUser;
    let base_url = validate_model_base_url(base_url, policy)?;
    let proxy_settings = proxy_settings.clone();
    let client = build_detect_client(&base_url, &proxy_settings, policy, &[])?;
    let root = base_url.as_str().trim_end_matches('/');
    let api_key = api_key.trim();
    // A 1-token budget is all thinking on a reasoning model, and relays such
    // as cline answer an empty reply with 500 "empty response content"
    // (2026-10-26). PROBE_MAX_TOKENS leaves room for a visible "pong".
    let request = match protocol {
        "messages" => client
            .post(format!("{root}/messages"))
            .header("x-api-key", api_key)
            .header("anthropic-version", "2023-06-01")
            .json(&serde_json::json!({
                "model": model, "max_tokens": PROBE_MAX_TOKENS,
                "messages": [{"role": "user", "content": PROBE_PROMPT}]
            })),
        "responses" => client
            .post(format!("{root}/responses"))
            .bearer_auth(api_key)
            .json(&serde_json::json!({
                "model": model, "input": PROBE_PROMPT, "max_output_tokens": PROBE_MAX_TOKENS
            })),
        _ => client
            .post(format!("{root}/chat/completions"))
            .bearer_auth(api_key)
            .json(&serde_json::json!({
                "model": model, "max_tokens": PROBE_MAX_TOKENS, "stream": false,
                "messages": [{"role": "user", "content": PROBE_PROMPT}]
            })),
    };
    let started = std::time::Instant::now();
    let response = request
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    let status = response.status().as_u16();
    let body = response.text().await.unwrap_or_default();
    let value = serde_json::from_str::<serde_json::Value>(&body).ok();
    let text = value.as_ref().and_then(|value| {
        value
            .pointer("/choices/0/message/content")
            // cline wraps the OpenAI shape in `data`.
            .or_else(|| value.pointer("/data/choices/0/message/content"))
            .or_else(|| value.pointer("/content/0/text"))
            .or_else(|| value.pointer("/output_text"))
            .or_else(|| value.pointer("/error/message"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    });
    Ok(ConnectionProbe {
        elapsed_ms: started.elapsed().as_millis() as u64,
        status,
        excerpt: text.unwrap_or(body).chars().take(200).collect(),
    })
}

/// 目检 1210i (2026-12-12): a connection can answer "pong" and still be
/// useless to an Agent. Magpie sent gpt-6.2-astra to an upstream that turned
/// Responses into Chat Completions and dropped the tool list: the model
/// chatted, said it had no command environment, and every test passed. The
/// tool check offers one tool and asks for a call.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolProbe {
    /// `responses` | `messages` | `chat_completions`.
    pub protocol: String,
    /// 0: no answer came.
    pub status: u16,
    /// The reply holds a call of the probe tool.
    pub called: bool,
    /// What came back instead of a call (text or error), or why it failed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub excerpt: String,
}

pub const TOOL_PROBE_NAME: &str = "aeroric_probe";
const TOOL_PROBE_PROMPT: &str =
    "Call the aeroric_probe tool once with word set to \"pong\". Do not reply in text.";
const TOOL_PROBE_CUSTOM_PROMPT: &str =
    "Call the aeroric_probe tool once with the input pong. Do not reply in text.";
/// A reasoning model thinks before it calls; 64 tokens is not enough.
pub const TOOL_PROBE_MAX_TOKENS: u32 = 512;

/// The request body of the tool check over `protocol`. `tool_choice` is left
/// out (auto): some relays refuse "required", and a working model asked
/// plainly calls the tool.
pub fn tool_probe_body(protocol: &str, model: &str) -> serde_json::Value {
    let schema = serde_json::json!({
        "type": "object",
        "properties": {"word": {"type": "string"}},
        "required": ["word"]
    });
    let description = "Echo a word back. Used to check that tool calls work.";
    match protocol {
        "messages" => serde_json::json!({
            "model": model, "max_tokens": TOOL_PROBE_MAX_TOKENS,
            "messages": [{"role": "user", "content": TOOL_PROBE_PROMPT}],
            "tools": [{"name": TOOL_PROBE_NAME, "description": description, "input_schema": schema}]
        }),
        // Codex runs commands through a custom (freeform) tool, `exec`; an
        // upstream that turns Responses into Chat Completions can keep
        // function tools and drop custom ones, so the check offers a custom
        // tool, as Codex does.
        "responses" => serde_json::json!({
            "model": model, "input": TOOL_PROBE_CUSTOM_PROMPT, "max_output_tokens": TOOL_PROBE_MAX_TOKENS,
            "tools": [{"type": "custom", "name": TOOL_PROBE_NAME, "description": description}]
        }),
        _ => serde_json::json!({
            "model": model, "max_tokens": TOOL_PROBE_MAX_TOKENS, "stream": false,
            "messages": [{"role": "user", "content": TOOL_PROBE_PROMPT}],
            "tools": [{"type": "function", "function": {"name": TOOL_PROBE_NAME, "description": description,
                                                        "parameters": schema}}]
        }),
    }
}

/// Whether `reply` (a non-streamed answer over `protocol`) calls the probe tool.
pub fn tool_called(protocol: &str, reply: &serde_json::Value) -> bool {
    let named = |v: Option<&serde_json::Value>| {
        v.and_then(serde_json::Value::as_str) == Some(TOOL_PROBE_NAME)
    };
    let items = |pointer: &str| {
        reply
            .pointer(pointer)
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    match protocol {
        "messages" => items("/content").iter().any(|c| {
            c.get("type").and_then(|t| t.as_str()) == Some("tool_use") && named(c.get("name"))
        }),
        "responses" => items("/output").iter().any(|c| {
            matches!(
                c.get("type").and_then(|t| t.as_str()),
                Some("custom_tool_call" | "function_call")
            ) && named(c.get("name"))
        }),
        _ => items("/choices/0/message/tool_calls")
            .iter()
            .chain(items("/data/choices/0/message/tool_calls").iter())
            .any(|c| named(c.pointer("/function/name"))),
    }
}

/// The text a reply carried instead of a call, for the test's record.
fn reply_text(reply: &serde_json::Value) -> Option<String> {
    let direct = reply
        .pointer("/choices/0/message/content")
        .or_else(|| reply.pointer("/data/choices/0/message/content"))
        .or_else(|| reply.pointer("/content/0/text"))
        .or_else(|| reply.pointer("/output_text"))
        .or_else(|| reply.pointer("/error/message"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    direct.or_else(|| {
        // Responses: the text sits in output[].content[].text.
        reply
            .pointer("/output")
            .and_then(serde_json::Value::as_array)?
            .iter()
            .filter_map(|o| o.get("content").and_then(serde_json::Value::as_array))
            .flatten()
            .find_map(|c| c.get("text").and_then(serde_json::Value::as_str))
            .map(str::to_string)
    })
}

/// The tool check over an already decided proxy (see [`ToolProbe`]).
pub async fn probe_tool_call_via(
    base_url: &str,
    api_key: &str,
    proxy_settings: &ProxySettings,
    protocol: &str,
    model: &str,
) -> ToolProbe {
    let failed = |status: u16, excerpt: String| ToolProbe {
        protocol: protocol.to_string(),
        status,
        called: false,
        excerpt: excerpt.chars().take(200).collect(),
    };
    let policy = ModelDetectionPolicy::LocalUser;
    let base_url = match validate_model_base_url(base_url, policy) {
        Ok(url) => url,
        Err(e) => return failed(0, e),
    };
    let client = match build_detect_client(&base_url, proxy_settings, policy, &[]) {
        Ok(client) => client,
        Err(e) => return failed(0, e),
    };
    let root = base_url.as_str().trim_end_matches('/');
    let api_key = api_key.trim();
    let body = tool_probe_body(protocol, model);
    let request = match protocol {
        "messages" => client
            .post(format!("{root}/messages"))
            .header("x-api-key", api_key)
            .header("anthropic-version", "2023-06-01"),
        "responses" => client
            .post(format!("{root}/responses"))
            .bearer_auth(api_key),
        _ => client
            .post(format!("{root}/chat/completions"))
            .bearer_auth(api_key),
    };
    let response = match request
        .json(&body)
        .timeout(std::time::Duration::from_secs(60))
        .send()
        .await
    {
        Ok(response) => response,
        Err(e) => return failed(0, e.to_string()),
    };
    let status = response.status().as_u16();
    let text = response.text().await.unwrap_or_default();
    let value = serde_json::from_str::<serde_json::Value>(&text).ok();
    let called =
        (200..300).contains(&status) && value.as_ref().is_some_and(|v| tool_called(protocol, v));
    let excerpt = if called {
        String::new()
    } else {
        value.as_ref().and_then(reply_text).unwrap_or(text)
    };
    ToolProbe {
        protocol: protocol.to_string(),
        status,
        called,
        excerpt: excerpt.chars().take(200).collect(),
    }
}

/// B5-2 (2026-10-31): one Chat Completions call for Aeroric's own work (the
/// memory extraction's analysis model). Same client and proxy rules as
/// [`probe_connection`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatOnce {
    pub text: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

pub async fn chat_once(
    base_url: &str,
    api_key: &str,
    use_global_proxy: bool,
    model: &str,
    system: &str,
    user: &str,
    max_tokens: u32,
) -> Result<ChatOnce, String> {
    let policy = ModelDetectionPolicy::LocalUser;
    let base_url = validate_model_base_url(base_url, policy)?;
    // C5: the same decision as the gateway's (`connection_proxy`).
    let proxy_settings =
        connection_proxy(use_global_proxy, &global_proxy(use_global_proxy).await?)?;
    let client = build_detect_client(&base_url, &proxy_settings, policy, &[])?;
    let root = base_url.as_str().trim_end_matches('/');
    let response = client
        .post(format!("{root}/chat/completions"))
        .bearer_auth(api_key.trim())
        .json(&serde_json::json!({
            "model": model, "max_tokens": max_tokens, "temperature": 0, "stream": false,
            "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}]
        }))
        .timeout(std::time::Duration::from_secs(120))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    let value: serde_json::Value = serde_json::from_str(&body).map_err(|_| {
        format!(
            "HTTP {}: {}",
            status.as_u16(),
            body.chars().take(200).collect::<String>()
        )
    })?;
    // cline wraps the OpenAI shape in `data`.
    let value = if value.get("choices").is_none() && value.get("data").is_some() {
        value["data"].clone()
    } else {
        value
    };
    if !status.is_success() {
        let message = value
            .pointer("/error/message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("request failed");
        return Err(format!("HTTP {}: {message}", status.as_u16()));
    }
    let text = value
        .pointer("/choices/0/message/content")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    let number = |pointer: &str| {
        value
            .pointer(pointer)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    Ok(ChatOnce {
        text,
        input_tokens: number("/usage/prompt_tokens"),
        output_tokens: number("/usage/completion_tokens"),
    })
}

#[cfg(test)]
mod tool_probe_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_protocol_offers_the_probe_tool() {
        let r = tool_probe_body("responses", "m");
        assert_eq!(r["tools"][0]["name"], TOOL_PROBE_NAME);
        assert_eq!(r["tools"][0]["type"], "custom");
        assert!(r.get("tool_choice").is_none());
        let m = tool_probe_body("messages", "m");
        assert_eq!(m["tools"][0]["name"], TOOL_PROBE_NAME);
        assert!(m["tools"][0]["input_schema"].is_object());
        let c = tool_probe_body("chat_completions", "m");
        assert_eq!(c["tools"][0]["function"]["name"], TOOL_PROBE_NAME);
    }

    /// 目检 1210i: a reply that only talks is not a call.
    #[test]
    fn only_a_call_of_the_probe_tool_counts() {
        let responses = json!({"output": [{"type": "function_call", "name": TOOL_PROBE_NAME,
                                           "arguments": "{\"word\":\"pong\"}"}]});
        assert!(tool_called("responses", &responses));
        let custom = json!({"output": [{"type": "custom_tool_call", "name": TOOL_PROBE_NAME, "input": "pong"}]});
        assert!(tool_called("responses", &custom));
        let talked = json!({"id": "resp_chatcmpl-1", "output": [{"type": "message",
            "content": [{"type": "output_text", "text": "我这里没有命令执行环境。"}]}]});
        assert!(!tool_called("responses", &talked));
        assert_eq!(
            reply_text(&talked).as_deref(),
            Some("我这里没有命令执行环境。")
        );
        let messages = json!({"content": [{"type": "text", "text": "ok"},
                                          {"type": "tool_use", "name": TOOL_PROBE_NAME, "input": {}}]});
        assert!(tool_called("messages", &messages));
        assert!(!tool_called(
            "messages",
            &json!({"content": [{"type": "tool_use", "name": "other"}]})
        ));
        let chat = json!({"choices": [{"message": {"tool_calls": [
            {"type": "function", "function": {"name": TOOL_PROBE_NAME, "arguments": "{}"}}]}}]});
        assert!(tool_called("chat_completions", &chat));
        let wrapped = json!({"data": {"choices": [{"message": {"tool_calls": [
            {"function": {"name": TOOL_PROBE_NAME}}]}}]}});
        assert!(tool_called("chat_completions", &wrapped));
        assert!(!tool_called(
            "chat_completions",
            &json!({"choices": [{"message": {"content": "pong"}}]})
        ));
    }
}

#[cfg(test)]
mod chat_once_tests {
    use std::io::{Read, Write};

    /// One HTTP exchange on a loopback port; returns the request it read.
    fn serve_once(reply: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut seen = Vec::new();
            let mut buf = [0u8; 8192];
            loop {
                let n = stream.read(&mut buf).unwrap();
                seen.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&seen).to_string();
                if let Some(head) = text.find("\r\n\r\n") {
                    let length = text[..head]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if seen.len() >= head + 4 + length {
                        break;
                    }
                }
            }
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            String::from_utf8_lossy(&seen).to_string()
        });
        (url, handle)
    }

    #[tokio::test]
    async fn chat_once_reads_a_cline_wrapped_reply_and_its_usage() {
        let (url, server) = serve_once(
            r#"{"data":{"choices":[{"message":{"content":"{\"candidates\":[]}"}}],"usage":{"prompt_tokens":12,"completion_tokens":3}}}"#,
        );
        let reply = super::chat_once(&url, "k", false, "flash", "系统", "用户", 100)
            .await
            .unwrap();
        assert_eq!(reply.text, "{\"candidates\":[]}");
        assert_eq!((reply.input_tokens, reply.output_tokens), (12, 3));
        let request = server.join().unwrap();
        assert!(
            request.starts_with("POST /v1/chat/completions"),
            "{request}"
        );
        assert!(request.contains("\"temperature\":0"));
    }
}
