use super::{RouterAgentPolicy, UpstreamTarget};
use serde_json::Value;

const ONE_M_CONTEXT_MARKER: &str = "[1m]";

#[derive(Clone, Debug)]
pub struct PreparedRequest {
    pub bytes: Vec<u8>,
    pub json: Option<Value>,
    pub request_model: String,
    pub outbound_model: String,
    pub one_m_context: bool,
}

pub fn prepare_request(
    body: &[u8],
    target: &UpstreamTarget,
    policy: &RouterAgentPolicy,
) -> PreparedRequest {
    let Ok(mut value) = serde_json::from_slice::<Value>(body) else {
        return PreparedRequest {
            bytes: body.to_vec(),
            json: None,
            request_model: String::new(),
            outbound_model: String::new(),
            one_m_context: false,
        };
    };

    let request_model = value
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let mut outbound_model = request_model.clone();
    let mut one_m_context = has_one_m_suffix(&request_model) || target.enable_1m_context();

    if !request_model.is_empty() {
        let request_without_marker = strip_one_m_suffix(&request_model);
        outbound_model = if policy.model_mapping_enabled {
            mapped_model(request_without_marker, target.models())
                .unwrap_or_else(|| request_without_marker.to_string())
        } else {
            request_without_marker.to_string()
        };
        one_m_context |= has_one_m_suffix(&outbound_model);
        outbound_model = strip_one_m_suffix(&outbound_model).to_string();
        value["model"] = Value::String(outbound_model.clone());
    }
    if let Some(fallback) = target.fallback() {
        rewrite_effort(&mut value, &fallback.effort);
    }
    drop_stale_tool_lists(&mut value);
    drop_stale_deferred_notes(&mut value);
    drop_superseded_instructions(&mut value);

    let bytes = serde_json::to_vec(&value).unwrap_or_else(|_| body.to_vec());
    PreparedRequest {
        bytes,
        json: Some(value),
        request_model,
        outbound_model,
        one_m_context,
    }
}

/// 1128a: a Codex request that lists its tools in `tools` declares them
/// all there. Codex sends `additional_tools` input items only to a model it
/// runs in Responses Lite, where they replace `tools`; one still in the
/// history is what an earlier model of the session was offered. A session
/// moved from such a model (code-mode `exec`, the MCP tools nested in it)
/// to deepseek kept that item: the Chat bridge offered `exec` beside the
/// real tools, the model called it, Codex answered "unsupported custom tool
/// call: exec", and the model said Aeroric's tools were gone. A Responses
/// upstream flattened both lists and refused the request ("Top-level
/// function names conflict with flattened namespace tools"). Returns
/// whether any was dropped.
pub fn drop_stale_tool_lists(body: &mut Value) -> bool {
    if !body.get("tools").is_some_and(Value::is_array) {
        return false;
    }
    let Some(input) = body.get_mut("input").and_then(Value::as_array_mut) else {
        return false;
    };
    let before = input.len();
    input.retain(|item| item.get("type").and_then(Value::as_str) != Some("additional_tools"));
    input.len() != before
}

/// 目检 1129a: Codex tells the model in a `<tools>` block which tool
/// namespaces are deferred (to be loaded through its tool search), and on a
/// later turn which of them are no longer ("Removed deferred tool
/// namespaces: - mcp__aeroric_context … No deferred tool namespaces
/// remain."). A session moved from GPT (Aeroric's tools deferred) to
/// deepseek (offered directly) got the second note on its first turn; the
/// model read "removed" as the tools being gone, looked for them with
/// `list_mcp_resources`, and answered "The Aeroric context tools are not
/// available in this session". A note whose namespaces this request offers
/// directly in `tools` says nothing true any more and is dropped, the
/// earlier "Deferred tool namespaces" one too. Returns whether any was.
pub fn drop_stale_deferred_notes(body: &mut Value) -> bool {
    let Some(tools) = body.get("tools").and_then(Value::as_array) else {
        return false;
    };
    let direct: std::collections::HashSet<String> = tools
        .iter()
        .filter(|tool| tool.get("type").and_then(Value::as_str) == Some("namespace"))
        .filter(|tool| {
            !tool
                .get("tools")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|inner| inner.get("defer_loading").and_then(Value::as_bool) == Some(true))
        })
        .filter_map(|tool| tool.get("name").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    if direct.is_empty() {
        return false;
    }
    let Some(input) = body.get_mut("input").and_then(Value::as_array_mut) else {
        return false;
    };
    let mut dropped = false;
    for item in input.iter_mut() {
        if !is_instruction_message(item) {
            continue;
        }
        let Some(content) = item.get_mut("content").and_then(Value::as_array_mut) else {
            continue;
        };
        let before = content.len();
        content.retain(|block| {
            !block
                .get("text")
                .and_then(Value::as_str)
                .is_some_and(|text| is_stale_deferred_note(text, &direct))
        });
        dropped |= content.len() != before;
    }
    drop_emptied_instructions(input);
    dropped
}

/// 目检 1129b: on every model switch Codex writes the new model's whole
/// base instructions (`<model_switch>` or `<model_instructions>`, "the
/// following instructions replace the previous base instructions") and the
/// skills list (`<skills_instructions>`) into the history again, and they
/// stay there. A session switched GPT → deepseek → GPT → deepseek carried
/// three copies (about 100k characters); deepseek's input went from 34k to
/// 62k tokens. Only the latest copy of each still says anything, so the
/// earlier ones are dropped from developer and system messages. Returns
/// whether any was.
pub fn drop_superseded_instructions(body: &mut Value) -> bool {
    const GROUPS: [&[&str]; 2] = [
        &["model_switch", "model_instructions"],
        &["skills_instructions"],
    ];
    let Some(input) = body.get_mut("input").and_then(Value::as_array_mut) else {
        return false;
    };
    let group_of = |block: &Value| {
        let text = block.get("text").and_then(Value::as_str)?.trim();
        GROUPS.iter().position(|tags| {
            tags.iter().any(|tag| {
                text.starts_with(&format!("<{tag}>")) && text.ends_with(&format!("</{tag}>"))
            })
        })
    };
    let mut latest = [None; GROUPS.len()];
    for (at, item) in input.iter().enumerate() {
        if !is_instruction_message(item) {
            continue;
        }
        for (index, block) in item["content"].as_array().into_iter().flatten().enumerate() {
            if let Some(group) = group_of(block) {
                latest[group] = Some((at, index));
            }
        }
    }
    let mut dropped = false;
    for (at, item) in input.iter_mut().enumerate() {
        if !is_instruction_message(item) {
            continue;
        }
        let Some(content) = item.get_mut("content").and_then(Value::as_array_mut) else {
            continue;
        };
        let mut index = 0;
        content.retain(|block| {
            let keep = group_of(block).is_none_or(|group| latest[group] == Some((at, index)));
            index += 1;
            dropped |= !keep;
            keep
        });
    }
    drop_emptied_instructions(input);
    dropped
}

fn is_instruction_message(item: &Value) -> bool {
    matches!(
        item.get("role").and_then(Value::as_str),
        Some("developer" | "system")
    )
}

/// A developer or system message whose blocks were all dropped goes too.
/// Other items keep an empty `content` (a reasoning item may have one).
fn drop_emptied_instructions(input: &mut Vec<Value>) {
    input.retain(|item| {
        !is_instruction_message(item)
            || item
                .get("content")
                .and_then(Value::as_array)
                .is_none_or(|content| !content.is_empty())
    });
}

/// A `<tools>` block that lists deferred (or no longer deferred) namespaces,
/// each one offered directly by the request.
fn is_stale_deferred_note(text: &str, direct: &std::collections::HashSet<String>) -> bool {
    let text = text.trim();
    let Some(body) = text
        .strip_prefix("<tools>")
        .and_then(|rest| rest.strip_suffix("</tools>"))
    else {
        return false;
    };
    let mut lines = body.lines().map(str::trim).filter(|line| !line.is_empty());
    let Some(heading) = lines.next() else {
        return false;
    };
    if !matches!(
        heading,
        "Deferred tool namespaces:" | "Removed deferred tool namespaces:"
    ) {
        return false;
    }
    let mut listed = 0;
    for line in lines {
        if let Some(entry) = line.strip_prefix("- ") {
            let namespace = entry.split(':').next().unwrap_or_default().trim();
            if !direct.contains(namespace) {
                return false;
            }
            listed += 1;
        } else if line != "No deferred tool namespaces remain." {
            return false;
        }
    }
    listed > 0
}

/// R8-Q2: carry the reasoning tier over to a fallback model by label, or drop
/// it. Covers the three spellings the harnesses send: Responses
/// `reasoning.effort`, Chat `reasoning_effort`, Messages `output_config.effort`.
fn rewrite_effort(value: &mut Value, effort: &super::config_routes::EffortMap) {
    for (parent, field) in [
        (Some("reasoning"), "effort"),
        (None, "reasoning_effort"),
        (Some("output_config"), "effort"),
    ] {
        let object = match parent {
            Some(key) => value.get_mut(key).and_then(Value::as_object_mut),
            None => value.as_object_mut(),
        };
        let Some(object) = object else { continue };
        let Some(current) = object
            .get(field)
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            continue;
        };
        match effort.rewrite(&current) {
            Some(next) => {
                object.insert(field.to_string(), Value::String(next));
            }
            None => {
                object.remove(field);
            }
        }
    }
}

fn mapped_model(requested: &str, models: &[String]) -> Option<String> {
    let normalized_requested = strip_one_m_suffix(requested);
    if let Some(exact) = models
        .iter()
        .find(|model| strip_one_m_suffix(model).eq_ignore_ascii_case(normalized_requested))
    {
        return Some(exact.clone());
    }

    let requested_lower = normalized_requested.to_ascii_lowercase();
    for family in ["fable", "haiku", "opus", "sonnet"] {
        if requested_lower.contains(family) {
            if let Some(model) = models
                .iter()
                .find(|model| model.to_ascii_lowercase().contains(family))
            {
                return Some(model.clone());
            }
            if family == "fable" {
                if let Some(model) = models
                    .iter()
                    .find(|model| model.to_ascii_lowercase().contains("opus"))
                {
                    return Some(model.clone());
                }
            }
        }
    }

    models.first().cloned()
}

pub fn strip_one_m_suffix(model: &str) -> &str {
    let trimmed = model.trim_end();
    let marker = ONE_M_CONTEXT_MARKER.as_bytes();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= marker.len()
        && bytes[bytes.len() - marker.len()..].eq_ignore_ascii_case(marker)
    {
        return trimmed[..trimmed.len() - marker.len()].trim_end();
    }
    model
}

fn has_one_m_suffix(model: &str) -> bool {
    strip_one_m_suffix(model) != model
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RectifierKind {
    ThinkingSignature,
    ThinkingBudget,
}

pub fn rectify_request_for_error(
    body: &Value,
    error_message: &str,
) -> Option<(Value, RectifierKind)> {
    if should_rectify_thinking_signature(error_message) {
        let mut rectified = body.clone();
        if rectify_thinking_signature(&mut rectified) {
            return Some((rectified, RectifierKind::ThinkingSignature));
        }
    }

    if should_rectify_thinking_budget(error_message) {
        let mut rectified = body.clone();
        if rectify_thinking_budget(&mut rectified) {
            return Some((rectified, RectifierKind::ThinkingBudget));
        }
    }

    None
}

fn should_rectify_thinking_signature(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    (lower.contains("invalid")
        && lower.contains("signature")
        && lower.contains("thinking")
        && lower.contains("block"))
        || (lower.contains("thought signature")
            && (lower.contains("not valid") || lower.contains("invalid")))
        || lower.contains("must start with a thinking block")
        || (lower.contains("expected")
            && (lower.contains("thinking") || lower.contains("redacted_thinking"))
            && lower.contains("found")
            && lower.contains("tool_use"))
        || (lower.contains("signature") && lower.contains("field required"))
        || (lower.contains("signature") && lower.contains("extra inputs are not permitted"))
        || ((lower.contains("thinking") || lower.contains("redacted_thinking"))
            && lower.contains("cannot be modified"))
        || lower.contains("非法请求")
        || lower.contains("illegal request")
        || lower.contains("invalid request")
}

fn rectify_thinking_signature(body: &mut Value) -> bool {
    let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) else {
        return false;
    };

    let mut changed = false;
    for message in messages.iter_mut() {
        let Some(content) = message.get_mut("content").and_then(Value::as_array_mut) else {
            continue;
        };
        let mut next = Vec::with_capacity(content.len());
        for block in content.iter() {
            if let Some("thinking" | "redacted_thinking") =
                block.get("type").and_then(Value::as_str)
            {
                changed = true;
                continue;
            }

            if block.get("signature").is_some() {
                let mut block = block.clone();
                if let Some(object) = block.as_object_mut() {
                    object.remove("signature");
                    changed = true;
                }
                next.push(block);
            } else {
                next.push(block.clone());
            }
        }
        if next.len() != content.len() || next != *content {
            *content = next;
        }
    }

    let remove_top_level = body
        .get("thinking")
        .and_then(|thinking| thinking.get("type"))
        .and_then(Value::as_str)
        == Some("enabled")
        && body
            .get("messages")
            .and_then(Value::as_array)
            .and_then(|messages| {
                messages.iter().rev().find(|message| {
                    message.get("role").and_then(Value::as_str) == Some("assistant")
                })
            })
            .and_then(|message| message.get("content"))
            .and_then(Value::as_array)
            .is_some_and(|content| {
                let first_type = content
                    .first()
                    .and_then(|block| block.get("type"))
                    .and_then(Value::as_str);
                !matches!(first_type, Some("thinking" | "redacted_thinking"))
                    && content
                        .iter()
                        .any(|block| block.get("type").and_then(Value::as_str) == Some("tool_use"))
            });
    if remove_top_level {
        if let Some(object) = body.as_object_mut() {
            changed |= object.remove("thinking").is_some();
        }
    }

    changed
}

fn should_rectify_thinking_budget(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    let references_budget = lower.contains("budget_tokens") || lower.contains("budget tokens");
    let references_thinking = lower.contains("thinking");
    let references_1024 = lower.contains("greater than or equal to 1024")
        || lower.contains(">= 1024")
        || (lower.contains("1024") && lower.contains("input should be"));
    references_budget && references_thinking && references_1024
}

fn rectify_thinking_budget(body: &mut Value) -> bool {
    if body
        .get("thinking")
        .and_then(|thinking| thinking.get("type"))
        .and_then(Value::as_str)
        == Some("adaptive")
    {
        return false;
    }

    let before = body.clone();
    if !body.get("thinking").is_some_and(Value::is_object) {
        body["thinking"] = Value::Object(serde_json::Map::new());
    }
    let Some(thinking) = body.get_mut("thinking").and_then(Value::as_object_mut) else {
        return false;
    };
    thinking.insert("type".to_string(), Value::String("enabled".to_string()));
    thinking.insert(
        "budget_tokens".to_string(),
        Value::Number(serde_json::Number::from(32_000)),
    );
    if body.get("max_tokens").and_then(Value::as_u64).unwrap_or(0) < 32_001 {
        body["max_tokens"] = Value::Number(serde_json::Number::from(64_000));
    }
    *body != before
}

/// Whether a Responses upstream is OpenAI's own API or ChatGPT's backend.
pub fn is_openai_host(base_url: &reqwest::Url) -> bool {
    base_url.host_str().is_some_and(|host| {
        let host = host.to_ascii_lowercase();
        host == "openai.com"
            || host.ends_with(".openai.com")
            || host == "chatgpt.com"
            || host.ends_with(".chatgpt.com")
    })
}

/// Shape a Codex Responses body for the upstream it is sent to unchanged
/// (2026-10-26 recheck). Returns the new bytes only when something changed.
/// - Not OpenAI: drop top-level `access_programs` (some relays answer 503).
/// - OpenAI / ChatGPT: reasoning items may not carry `content`, and items
///   without OpenAI's `encrypted_content` came from another vendor through
///   the gateway; either makes the whole request 400, which never fails over
///   (R7), so the session would be stuck.
pub fn shape_responses_for_upstream(json: Option<&Value>, openai: bool) -> Option<Vec<u8>> {
    let mut body = json?.clone();
    let object = body.as_object_mut()?;
    let mut changed = false;
    if !openai {
        changed |= object.remove("access_programs").is_some();
    } else if let Some(input) = object.get_mut("input").and_then(Value::as_array_mut) {
        let before = input.len();
        input.retain(|item| {
            item.get("type").and_then(Value::as_str) != Some("reasoning")
                || item.get("encrypted_content").is_some_and(|v| !v.is_null())
        });
        changed |= input.len() != before;
        for item in input.iter_mut() {
            if item.get("type").and_then(Value::as_str) == Some("reasoning") {
                if let Some(item) = item.as_object_mut() {
                    changed |= item.remove("content").is_some();
                }
            }
        }
    }
    changed.then(|| serde_json::to_vec(&body).ok()).flatten()
}

/// R7: drop thinking another model produced that the agent replays as
/// history — Responses `reasoning` input items, and Chat assistant
/// `reasoning_content` / `reasoning`. Only for an upstream that refused them
/// once: some (DeepSeek thinking mode with tools) require them back. Returns
/// the new body only when something was removed.
pub fn strip_replayed_reasoning(body: &[u8]) -> Option<Vec<u8>> {
    let mut value: Value = serde_json::from_slice(body).ok()?;
    let object = value.as_object_mut()?;
    let mut changed = false;
    if let Some(input) = object.get_mut("input").and_then(Value::as_array_mut) {
        let before = input.len();
        input.retain(|item| item.get("type").and_then(Value::as_str) != Some("reasoning"));
        changed |= input.len() != before;
    }
    if let Some(messages) = object.get_mut("messages").and_then(Value::as_array_mut) {
        for message in messages.iter_mut() {
            if message.get("role").and_then(Value::as_str) != Some("assistant") {
                continue;
            }
            if let Some(message) = message.as_object_mut() {
                for key in ["reasoning_content", "reasoning"] {
                    changed |= message.remove(key).is_some();
                }
            }
        }
    }
    changed.then(|| serde_json::to_vec(&value).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replayed_reasoning_is_stripped_in_both_shapes() {
        let responses = json!({
            "input": [
                {"type": "message", "role": "user", "content": "hi"},
                {"type": "reasoning", "summary": [], "content": [{"type": "reasoning_text", "text": "t"}]},
            ]
        });
        let out: Value = serde_json::from_slice(
            &strip_replayed_reasoning(&serde_json::to_vec(&responses).unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(out["input"].as_array().unwrap().len(), 1);

        let chat = json!({
            "messages": [
                {"role": "user", "content": "hi", "reasoning": "keep: not replayed by an assistant"},
                {"role": "assistant", "content": "ok", "reasoning_content": "plan"},
            ]
        });
        let out: Value = serde_json::from_slice(
            &strip_replayed_reasoning(&serde_json::to_vec(&chat).unwrap()).unwrap(),
        )
        .unwrap();
        assert!(out["messages"][1].get("reasoning_content").is_none());
        assert_eq!(out["messages"][1]["content"], "ok");
        assert!(out["messages"][0].get("reasoning").is_some());

        let plain = json!({"messages": [{"role": "assistant", "content": "ok"}]});
        assert!(strip_replayed_reasoning(&serde_json::to_vec(&plain).unwrap()).is_none());
        assert!(strip_replayed_reasoning(b"not json").is_none());
    }

    /// 1128a: the tool list an earlier model was offered, left in the
    /// history, goes once the request lists its own tools; a Responses Lite
    /// request, whose tools are those items, keeps them.
    #[test]
    fn a_tool_list_left_in_the_history_goes_once_the_request_lists_its_own() {
        let old = json!({"type": "additional_tools", "role": "developer",
            "tools": [{"type": "namespace", "name": "functions", "tools": [{"type": "custom", "name": "exec"}]}]});
        let user = json!({"type": "message", "role": "user", "content": "hi"});
        let mut body = json!({"model": "m", "tools": [{"type": "function", "name": "f"}],
            "input": [old.clone(), user.clone()]});
        assert!(drop_stale_tool_lists(&mut body));
        assert_eq!(body["input"], json!([user.clone()]));
        assert!(!drop_stale_tool_lists(&mut body));

        let mut lite = json!({"model": "m", "input": [old.clone(), user.clone()]});
        assert!(!drop_stale_tool_lists(&mut lite));
        assert_eq!(lite["input"].as_array().unwrap().len(), 2);

        let prepared = prepare_request(
            &serde_json::to_vec(&json!({"model": "m", "tools": [], "input": [old, user]})).unwrap(),
            &UpstreamTarget::with_details(
                "t",
                "T",
                "https://example.com/v1",
                "",
                Vec::new(),
                false,
                false,
            )
            .unwrap(),
            &RouterAgentPolicy::default(),
        );
        assert_eq!(prepared.json.unwrap()["input"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_deferred_note_goes_once_its_namespace_is_offered_directly() {
        let deferred = "<tools>\nDeferred tool namespaces:\n- mcp__aeroric_context: Aeroric 上下文工具：检索、交接。\n</tools>";
        let removed = "<tools>\nRemoved deferred tool namespaces:\n- mcp__aeroric_context: Aeroric 上下文工具：检索、交接。\nNo deferred tool namespaces remain.\n</tools>";
        let other = "<tools>\nDeferred tool namespaces:\n- mcp__other: x\n</tools>";
        let skills =
            json!({"type": "input_text", "text": "<skills_instructions>s</skills_instructions>"});
        let input = json!([
            {"type": "message", "role": "developer", "content": [
                {"type": "input_text", "text": "<collaboration_mode>c</collaboration_mode>"},
                {"type": "input_text", "text": deferred}]},
            {"type": "message", "role": "developer", "content": [skills.clone(), {"type": "input_text", "text": removed}]},
            {"type": "message", "role": "developer", "content": [{"type": "input_text", "text": other}]},
            {"type": "message", "role": "user", "content": [{"type": "input_text", "text": removed}]},
        ]);
        let aeroric = json!({"type": "namespace", "name": "mcp__aeroric_context",
            "tools": [{"type": "function", "name": "list_roles"}]});
        let mut body = json!({"model": "m", "tools": [aeroric.clone()], "input": input.clone()});
        assert!(drop_stale_deferred_notes(&mut body));
        let kept = body["input"].as_array().unwrap();
        assert_eq!(kept.len(), 4);
        assert_eq!(kept[0]["content"].as_array().unwrap().len(), 1);
        assert_eq!(kept[1]["content"], json!([skills]));
        // A namespace not offered directly stays deferred; a user's words are never touched.
        assert_eq!(kept[2]["content"][0]["text"], other);
        assert_eq!(kept[3]["content"][0]["text"], removed);
        assert!(!drop_stale_deferred_notes(&mut body));

        // Still deferred (tool search), or no `tools` at all (Lite): kept.
        let mut deferred_still = aeroric.clone();
        deferred_still["tools"][0]["defer_loading"] = json!(true);
        for mut body in [
            json!({"model": "m", "tools": [deferred_still], "input": input.clone()}),
            json!({"model": "m", "input": input.clone()}),
        ] {
            assert!(!drop_stale_deferred_notes(&mut body));
            assert_eq!(body["input"], input);
        }

        // A message left with nothing goes.
        let mut body = json!({"model": "m", "tools": [aeroric], "input": [
            {"type": "message", "role": "developer", "content": [{"type": "input_text", "text": deferred}]}]});
        assert!(drop_stale_deferred_notes(&mut body));
        assert_eq!(body["input"], json!([]));
    }

    #[test]
    fn only_the_latest_base_instructions_and_skills_list_go_upstream() {
        let text = |text: &str| json!({"type": "input_text", "text": text});
        let developer =
            |blocks: Vec<Value>| json!({"type": "message", "role": "developer", "content": blocks});
        let user = json!({"type": "message", "role": "user", "content": [text("<skills_instructions>mine</skills_instructions>")]});
        let reasoning = json!({"type": "reasoning", "summary": [], "content": []});
        let mut body = json!({"model": "m", "input": [
            developer(vec![text("<skills_instructions>a</skills_instructions>"), text("<collaboration_mode>c</collaboration_mode>")]),
            user.clone(),
            reasoning.clone(),
            developer(vec![text("<model_instructions>\ngpt\n</model_instructions>")]),
            developer(vec![text("<skills_instructions>b</skills_instructions>")]),
            developer(vec![text("<model_switch>\ndeepseek\n</model_switch>")]),
            developer(vec![text("<skills_instructions>c</skills_instructions>"), text("<model_switch>unclosed")]),
        ]});
        assert!(drop_superseded_instructions(&mut body));
        assert_eq!(
            body["input"],
            json!([
                developer(vec![text("<collaboration_mode>c</collaboration_mode>")]),
                user,
                reasoning,
                developer(vec![text("<model_switch>\ndeepseek\n</model_switch>")]),
                developer(vec![
                    text("<skills_instructions>c</skills_instructions>"),
                    text("<model_switch>unclosed")
                ]),
            ])
        );
        assert!(!drop_superseded_instructions(&mut body));

        // One copy of each (a session that never switched): untouched.
        let input = json!([
            developer(vec![text("<skills_instructions>a</skills_instructions>")]),
            developer(vec![text("<model_switch>x</model_switch>")])
        ]);
        let mut body = json!({"model": "m", "input": input.clone()});
        assert!(!drop_superseded_instructions(&mut body));
        assert_eq!(body["input"], input);
    }

    #[test]
    fn responses_bodies_are_shaped_per_upstream() {
        let body = json!({
            "model": "gpt-x",
            "access_programs": ["a"],
            "input": [
                {"type": "message", "role": "user", "content": "hi"},
                {"type": "reasoning", "summary": [], "content": [{"type": "reasoning_text", "text": "foreign"}]},
                {"type": "reasoning", "summary": [], "encrypted_content": "gAAA", "content": [{"type": "reasoning_text", "text": "t"}]},
            ]
        });
        let relay: Value =
            serde_json::from_slice(&shape_responses_for_upstream(Some(&body), false).unwrap())
                .unwrap();
        assert!(relay.get("access_programs").is_none());
        assert_eq!(relay["input"].as_array().unwrap().len(), 3);
        let openai: Value =
            serde_json::from_slice(&shape_responses_for_upstream(Some(&body), true).unwrap())
                .unwrap();
        assert_eq!(openai["access_programs"], json!(["a"]));
        let input = openai["input"].as_array().unwrap();
        assert_eq!(input.len(), 2, "the foreign reasoning item is dropped");
        assert!(input[1].get("content").is_none());
        assert_eq!(input[1]["encrypted_content"], "gAAA");
        assert!(shape_responses_for_upstream(Some(&json!({"input": []})), true).is_none());
        assert!(is_openai_host(
            &reqwest::Url::parse("https://chatgpt.com/backend-api/codex").unwrap()
        ));
        assert!(!is_openai_host(
            &reqwest::Url::parse("https://api.deepseek.com/v1").unwrap()
        ));
    }
    use crate::local_router::UpstreamTarget;
    use serde_json::json;

    #[test]
    fn maps_model_family_and_removes_one_m_marker() {
        let target = UpstreamTarget::with_details(
            "custom",
            "Custom",
            "https://example.com/v1",
            "",
            vec!["mapped-sonnet[1m]".to_string()],
            false,
            false,
        )
        .unwrap();
        let prepared = prepare_request(
            br#"{"model":"claude-sonnet-4-6[1M]","messages":[]}"#,
            &target,
            &RouterAgentPolicy::default(),
        );
        assert_eq!(
            prepared.json.unwrap()["model"],
            Value::String("mapped-sonnet".to_string())
        );
        assert!(prepared.one_m_context);
    }

    #[test]
    fn rectifies_invalid_thinking_signature() {
        let body = json!({
            "thinking": {"type": "enabled"},
            "messages": [{
                "role": "assistant",
                "content": [
                    {"type": "thinking", "thinking": "secret", "signature": "bad"},
                    {"type": "tool_use", "id": "tool_1", "name": "read"}
                ]
            }]
        });
        let (rectified, kind) =
            rectify_request_for_error(&body, "Invalid signature in thinking block").unwrap();
        assert_eq!(kind, RectifierKind::ThinkingSignature);
        assert!(rectified.get("thinking").is_none());
        assert_eq!(
            rectified["messages"][0]["content"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn rectifies_invalid_thinking_budget() {
        let body = json!({"model":"claude","thinking":{"type":"enabled","budget_tokens":1}});
        let (rectified, kind) = rectify_request_for_error(
            &body,
            "thinking.budget_tokens: Input should be greater than or equal to 1024",
        )
        .unwrap();
        assert_eq!(kind, RectifierKind::ThinkingBudget);
        assert_eq!(rectified["thinking"]["budget_tokens"], 32_000);
        assert_eq!(rectified["max_tokens"], 64_000);
    }
}
