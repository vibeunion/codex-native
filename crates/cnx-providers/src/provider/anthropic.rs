use anyhow::{bail, Context, Result};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

use cnx_protocol::types::{
    AgentEvent, Message, ModelConfig, ProviderRateLimitInfo, ReasoningEffort, Role, ToolCall,
};

const MAX_EVENT_BYTES: usize = 4 * 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const MAX_TOOL_CALLS: usize = 128;

pub(super) fn anthropic_request_url(base: Option<&str>) -> Result<reqwest::Url> {
    let mut url = reqwest::Url::parse(base.unwrap_or("https://api.anthropic.com/v1"))
        .context("Invalid Anthropic LLM endpoint")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        bail!("LLM endpoint must be an HTTP(S) URL without credentials, query or fragment");
    }
    let raw_path = url.path().trim_end_matches('/');
    let path = raw_path
        .strip_suffix("/chat/completions")
        .or_else(|| raw_path.strip_suffix("/responses"))
        .or_else(|| raw_path.strip_suffix("/models"))
        .unwrap_or(raw_path)
        .to_owned();
    if path.ends_with("/messages") {
        url.set_path(&path);
    } else if path.is_empty() {
        url.set_path("/v1/messages");
    } else {
        url.set_path(&format!("{path}/messages"));
    }
    Ok(url)
}

pub(super) fn anthropic_headers(key: Option<&str>, enable_cache: bool) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(
        HeaderName::from_static("anthropic-version"),
        HeaderValue::from_static("2023-06-01"),
    );
    if enable_cache {
        headers.insert(
            HeaderName::from_static("anthropic-beta"),
            HeaderValue::from_static("prompt-caching-2024-07-31"),
        );
    }
    if let Some(key) = key {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            bail!("Anthropic API key is empty");
        }
        let mut api_key_hdr =
            HeaderValue::from_str(trimmed).context("Invalid Anthropic API key")?;
        api_key_hdr.set_sensitive(true);
        headers.insert(HeaderName::from_static("x-api-key"), api_key_hdr);
    }
    Ok(headers)
}

fn push_anthropic_message(out: &mut Vec<Value>, role: &str, mut blocks: Vec<Value>) {
    if blocks.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.get("role").and_then(Value::as_str) == Some(role) {
            if let Some(arr) = last.get_mut("content").and_then(Value::as_array_mut) {
                arr.append(&mut blocks);
                return;
            }
        }
    }
    out.push(json!({ "role": role, "content": blocks }));
}

pub(super) fn anthropic_request_body(
    config: &ModelConfig,
    messages: &[Message],
    tools: Option<Value>,
    reasoning_effort: ReasoningEffort,
    enable_cache: bool,
) -> Result<Value> {
    if config.model.trim().is_empty()
        || !config.temperature.is_finite()
        || config.max_tokens == Some(0)
    {
        bail!("Invalid model, temperature or token limit");
    }

    let mut system_blocks: Vec<Value> = Vec::new();
    let mut api_messages: Vec<Value> = Vec::new();

    for msg in messages {
        match msg.role {
            Role::System => {
                if !msg.content.trim().is_empty() {
                    system_blocks.push(json!({
                        "type": "text",
                        "text": msg.content,
                    }));
                }
            }
            Role::User => {
                let mut blocks = Vec::new();
                if !msg.content.is_empty() {
                    blocks.push(json!({ "type": "text", "text": msg.content }));
                }
                if let Some(images) = &msg.images {
                    for img in images {
                        blocks.push(json!({
                            "type": "image",
                            "source": {
                                "type": "base64",
                                "media_type": img.mime_type,
                                "data": img.data_base64,
                            }
                        }));
                    }
                }
                if blocks.is_empty() {
                    blocks.push(json!({ "type": "text", "text": "" }));
                }
                push_anthropic_message(&mut api_messages, "user", blocks);
            }
            Role::Assistant => {
                let mut blocks = Vec::new();
                if let (Some(thinking), Some(sig)) = (&msg.reasoning, &msg.reasoning_signature) {
                    if !thinking.is_empty() && !sig.is_empty() {
                        blocks.push(json!({
                            "type": "thinking",
                            "thinking": thinking,
                            "signature": sig,
                        }));
                    }
                }
                if !msg.content.is_empty() {
                    blocks.push(json!({ "type": "text", "text": msg.content }));
                }
                if let Some(calls) = &msg.tool_calls {
                    for call in calls {
                        blocks.push(json!({
                            "type": "tool_use",
                            "id": call.id,
                            "name": call.name,
                            "input": call.arguments,
                        }));
                    }
                }
                push_anthropic_message(&mut api_messages, "assistant", blocks);
            }
            Role::Tool => {
                if let Some(receipt) = &msg.tool_result {
                    let content_val = if receipt.images.is_empty() {
                        json!(msg.content)
                    } else {
                        let mut inner = vec![json!({ "type": "text", "text": msg.content })];
                        for img in &receipt.images {
                            inner.push(json!({
                                "type": "image",
                                "source": {
                                    "type": "base64",
                                    "media_type": img.mime_type,
                                    "data": img.data_base64,
                                }
                            }));
                        }
                        Value::Array(inner)
                    };
                    push_anthropic_message(
                        &mut api_messages,
                        "user",
                        vec![json!({
                            "type": "tool_result",
                            "tool_use_id": receipt.tool_call_id,
                            "content": content_val,
                            "is_error": receipt.is_error,
                        })],
                    );
                }
            }
        }
    }

    if enable_cache {
        if let Some(last_sys) = system_blocks.last_mut() {
            last_sys["cache_control"] = json!({ "type": "ephemeral" });
        }
    }

    let max_tokens = config.max_tokens.unwrap_or(8192);
    let thinking_budget = match reasoning_effort {
        ReasoningEffort::Default => None,
        ReasoningEffort::Low => Some(1024u32),
        ReasoningEffort::Medium => Some(4096u32),
        ReasoningEffort::High => Some(8192u32),
        ReasoningEffort::XHigh => Some(16384u32),
    };

    if enable_cache {
        let user_indices: Vec<usize> = api_messages
            .iter()
            .enumerate()
            .filter_map(|(i, m)| {
                (m.get("role").and_then(Value::as_str) == Some("user")).then_some(i)
            })
            .collect();
        if user_indices.len() >= 2 {
            let bp_idx = user_indices[user_indices.len() - 2];
            if let Some(last_blk) = api_messages[bp_idx]
                .get_mut("content")
                .and_then(Value::as_array_mut)
                .and_then(|arr| arr.last_mut())
            {
                last_blk["cache_control"] = json!({ "type": "ephemeral" });
            }
        }
    }

    let mut body = json!({
        "model": config.model,
        "max_tokens": max_tokens,
        "stream": true,
        "messages": api_messages,
    });
    if !system_blocks.is_empty() {
        body["system"] = Value::Array(system_blocks);
    }
    if let Some(budget) = thinking_budget {
        let clamped = budget.min(max_tokens.saturating_sub(256).max(1024));
        if max_tokens > clamped {
            body["thinking"] = json!({
                "type": "enabled",
                "budget_tokens": clamped,
            });
        } else {
            body["temperature"] = json!(config.temperature);
        }
    } else {
        body["temperature"] = json!(config.temperature);
    }

    if let Some(tools_arr) = tools.and_then(|v| v.as_array().cloned()) {
        let mut converted: Vec<Value> = tools_arr
            .into_iter()
            .filter_map(|t| {
                let func = t.get("function")?;
                let name = func.get("name")?.as_str()?;
                let desc = func
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let params = func
                    .get("parameters")
                    .cloned()
                    .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
                Some(json!({
                    "name": name,
                    "description": desc,
                    "input_schema": params,
                }))
            })
            .collect();
        if !converted.is_empty() {
            if enable_cache {
                if let Some(last_tool) = converted.last_mut() {
                    last_tool["cache_control"] = json!({ "type": "ephemeral" });
                }
            }
            body["tools"] = Value::Array(converted);
        }
    }

    Ok(body)
}

#[derive(Default)]
struct PendingToolUse {
    id: String,
    name: String,
    arguments: String,
}

#[derive(Default)]
pub(super) struct AnthropicStream {
    line: Vec<u8>,
    event_type: Option<String>,
    data: String,
    skip_lf: bool,
    started: bool,
    received_bytes: usize,
    done: bool,
    received_output: bool,
    text: String,
    reasoning: String,
    reasoning_signature: String,
    input_tokens: Option<u64>,
    cached_input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    tool_blocks: BTreeMap<usize, PendingToolUse>,
    events: Vec<AgentEvent>,
}

impl AnthropicStream {
    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<()> {
        self.received_bytes = self.received_bytes.saturating_add(bytes.len());
        if self.received_bytes > MAX_RESPONSE_BYTES {
            bail!("Anthropic response exceeded 16 MiB");
        }
        let mut line_buf = std::mem::take(&mut self.line);
        let mut skip_lf = self.skip_lf;
        let res = super::stream::scan_sse_lines(
            &mut line_buf,
            &mut skip_lf,
            bytes,
            MAX_EVENT_BYTES,
            "Anthropic SSE line exceeded 4 MiB",
            |raw_line| {
                if let Some(evt) = self.accept_line(raw_line)? {
                    let mut data = std::mem::take(&mut self.data);
                    let ev_res = self.accept_event(evt.as_deref(), &data);
                    super::stream::clear_reusable_string(&mut data);
                    self.data = data;
                    ev_res?;
                    return Ok(self.done);
                }
                Ok(false)
            },
        );
        self.line = line_buf;
        self.skip_lf = skip_lf;
        res
    }

    fn accept_line(&mut self, bytes: &[u8]) -> Result<Option<Option<String>>> {
        let line = std::str::from_utf8(bytes).context("Anthropic returned invalid UTF-8")?;
        let line = if std::mem::replace(&mut self.started, true) {
            line
        } else {
            line.strip_prefix('\u{feff}').unwrap_or(line)
        };
        if line.is_empty() && !self.data.is_empty() {
            self.data.pop();
            return Ok(Some(self.event_type.take()));
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => self.event_type = Some(value.to_string()),
            "data" => {
                if self.data.len().saturating_add(value.len() + 1) > MAX_EVENT_BYTES {
                    bail!("Anthropic SSE event exceeded 4 MiB");
                }
                self.data.push_str(value);
                self.data.push('\n');
            }
            _ => {}
        }
        Ok(None)
    }

    fn accept_event(&mut self, sse_event: Option<&str>, data: &str) -> Result<()> {
        if data.trim().is_empty() {
            return Ok(());
        }
        let val: Value = serde_json::from_str(data).context("Malformed Anthropic SSE event")?;
        let kind = val
            .get("type")
            .and_then(Value::as_str)
            .or(sse_event)
            .unwrap_or_default();

        match kind {
            "error" => {
                let msg = val
                    .pointer("/error/message")
                    .or_else(|| val.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("Anthropic stream error");
                bail!("{msg}");
            }
            "message_start" => {
                self.received_output = true;
                if let Some(usage) = val.pointer("/message/usage") {
                    self.input_tokens = usage.get("input_tokens").and_then(Value::as_u64);
                    self.cached_input_tokens =
                        usage.get("cache_read_input_tokens").and_then(Value::as_u64);
                }
            }
            "content_block_start" => {
                self.received_output = true;
                let idx = val.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                if let Some(block) = val.get("content_block") {
                    if block.get("type").and_then(Value::as_str) == Some("tool_use") {
                        if self.tool_blocks.len() >= MAX_TOOL_CALLS {
                            bail!("Anthropic tool_use block count exceeded limit");
                        }
                        let id = block
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let name = block
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let initial_args = block
                            .get("input")
                            .filter(|v| v.as_object().is_some_and(|o| !o.is_empty()))
                            .map(|v| v.to_string())
                            .unwrap_or_default();
                        self.tool_blocks.insert(
                            idx,
                            PendingToolUse {
                                id,
                                name,
                                arguments: initial_args,
                            },
                        );
                    }
                }
            }
            "content_block_delta" => {
                let idx = val.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                if let Some(delta) = val.get("delta") {
                    match delta
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                    {
                        "text_delta" => {
                            if let Some(t) = delta.get("text").and_then(Value::as_str) {
                                if !t.is_empty() {
                                    self.received_output = true;
                                    self.text.push_str(t);
                                    self.events.push(AgentEvent::TextDelta(t.to_string()));
                                }
                            }
                        }
                        "thinking_delta" => {
                            if let Some(t) = delta.get("thinking").and_then(Value::as_str) {
                                if !t.is_empty() {
                                    self.received_output = true;
                                    self.reasoning.push_str(t);
                                    self.events.push(AgentEvent::Thought(t.to_string()));
                                }
                            }
                        }
                        "signature_delta" => {
                            if let Some(sig) = delta.get("signature").and_then(Value::as_str) {
                                self.reasoning_signature.push_str(sig);
                            }
                        }
                        "input_json_delta" => {
                            if let Some(part) = delta.get("partial_json").and_then(Value::as_str) {
                                if let Some(pending) = self.tool_blocks.get_mut(&idx) {
                                    pending.arguments.push_str(part);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            "message_delta" => {
                if let Some(usage) = val.get("usage") {
                    self.output_tokens = usage
                        .get("output_tokens")
                        .and_then(Value::as_u64)
                        .or(self.output_tokens);
                }
            }
            "message_stop" => {
                self.received_output = true;
                self.done = true;
                if self.input_tokens.is_some()
                    || self.output_tokens.is_some()
                    || self.cached_input_tokens.is_some()
                {
                    self.events
                        .push(AgentEvent::provider_telemetry(ProviderRateLimitInfo {
                            input_tokens: self.input_tokens,
                            cached_input_tokens: self.cached_input_tokens,
                            output_tokens: self.output_tokens,
                            ..Default::default()
                        }));
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn is_done(&self) -> bool {
        self.done
    }

    pub(super) fn take_events(&mut self) -> Vec<AgentEvent> {
        std::mem::take(&mut self.events)
    }

    pub(super) fn finish(self) -> Result<(Message, Option<u64>)> {
        if !self.received_output && !self.done {
            bail!("Anthropic stream ended without assistant output");
        }
        if !self.done && (!self.line.is_empty() || !self.data.is_empty()) {
            bail!("Anthropic disconnected before message_stop; partial output retained");
        }
        let mut ids = HashSet::new();
        let mut calls = Vec::new();
        for (_, item) in self.tool_blocks {
            if item.id.trim().is_empty() || item.name.trim().is_empty() {
                bail!("Incomplete Anthropic tool_use block");
            }
            if !ids.insert(item.id.clone()) {
                bail!("Duplicate Anthropic tool_use id");
            }
            let raw = if item.arguments.trim().is_empty() {
                "{}"
            } else {
                item.arguments.as_str()
            };
            let arguments: Value =
                serde_json::from_str(raw).context("Invalid Anthropic tool input JSON")?;
            calls.push(ToolCall {
                id: item.id,
                name: item.name,
                arguments,
            });
        }
        let total = match (self.input_tokens, self.output_tokens) {
            (Some(i), Some(o)) => Some(i.saturating_add(o)),
            (Some(i), None) => Some(i),
            (None, Some(o)) => Some(o),
            (None, None) => None,
        };
        let mut message = Message::assistant(self.text);
        message.reasoning = (!self.reasoning.is_empty()).then_some(self.reasoning);
        message.reasoning_signature =
            (!self.reasoning_signature.is_empty()).then_some(self.reasoning_signature);
        message.tool_calls = (!calls.is_empty()).then_some(calls);
        Ok((message, total))
    }
}
