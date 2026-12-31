use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

use cnx_protocol::types::{
    AgentEvent, Message, ModelConfig, ReasoningEffort, ReasoningSummaryMode, Role, ToolCall,
};

const MAX_EVENT_BYTES: usize = 4 * 1024 * 1024;

/// Sanitizes a historical tool-call name for the Responses API, which only accepts
/// `[A-Za-z0-9_.-]`. Older sessions may contain names such as `cua_repl:js`; remapping
/// the `function_call` name keeps the transcript sendable (call pairing is by `call_id`).
fn sanitize_history_tool_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        out.push_str("tool");
    }
    out
}
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const MAX_TOOL_CALLS: usize = 128;

pub(super) fn responses_request_url(base: Option<&str>) -> Result<reqwest::Url> {
    let mut url = reqwest::Url::parse(base.unwrap_or("https://api.openai.com/v1"))
        .context("Invalid LLM endpoint")?;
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
        .or_else(|| raw_path.strip_suffix("/messages"))
        .or_else(|| raw_path.strip_suffix("/models"))
        .unwrap_or(raw_path)
        .to_owned();
    if !path.ends_with("/responses") {
        url.set_path(&format!("{path}/responses"));
    } else {
        url.set_path(&path);
    }
    Ok(url)
}

pub(super) fn responses_request_body(
    config: &ModelConfig,
    messages: &[Message],
    tools: Option<Value>,
    reasoning_effort: ReasoningEffort,
    reasoning_summary: ReasoningSummaryMode,
    web_search_enabled: bool,
) -> Result<Value> {
    if config.model.trim().is_empty()
        || !config.temperature.is_finite()
        || config.max_tokens == Some(0)
    {
        bail!("Invalid model, temperature or token limit");
    }

    let mut instructions_parts: Vec<String> = Vec::new();
    let mut input: Vec<Value> = Vec::new();

    for msg in messages {
        match msg.role {
            Role::System => {
                if !msg.content.trim().is_empty() {
                    instructions_parts.push(msg.content.clone());
                }
            }
            Role::User => {
                let mut content_parts = vec![json!({ "type": "input_text", "text": msg.content })];
                if let Some(images) = &msg.images {
                    for image in images {
                        content_parts.push(json!({
                            "type": "input_image",
                            "image_url": format!("data:{};base64,{}", image.mime_type, image.data_base64),
                        }));
                    }
                }
                input.push(json!({
                    "role": "user",
                    "content": content_parts,
                }));
            }
            Role::Assistant => {
                if let Some(reasoning_items) = &msg.encrypted_reasoning {
                    for item in reasoning_items {
                        input.push(item.clone());
                    }
                }
                if !msg.content.is_empty() {
                    input.push(json!({
                        "type": "message",
                        "role": "assistant",
                        "content": [{ "type": "output_text", "text": msg.content }],
                    }));
                }
                if let Some(calls) = &msg.tool_calls {
                    for call in calls {
                        input.push(json!({
                            "type": "function_call",
                            "call_id": call.id,
                            "name": sanitize_history_tool_name(&call.name),
                            "arguments": call.arguments.to_string(),
                        }));
                    }
                }
            }
            Role::Tool => {
                if let Some(receipt) = &msg.tool_result {
                    let output = if receipt.images.is_empty() {
                        json!(msg.content)
                    } else {
                        let mut parts = vec![json!({"type": "input_text", "text": msg.content})];
                        for image in &receipt.images {
                            parts.push(json!({
                                "type": "input_image",
                                "image_url": format!("data:{};base64,{}", image.mime_type, image.data_base64),
                            }));
                        }
                        Value::Array(parts)
                    };
                    input.push(json!({
                        "type": "function_call_output",
                        "call_id": receipt.tool_call_id,
                        "output": output,
                    }));
                }
            }
        }
    }

    let mut body = json!({
        "model": config.model,
        "input": input,
        "stream": true,
        "store": false,
    });
    if !instructions_parts.is_empty() {
        body["instructions"] = json!(instructions_parts.join("\n\n"));
    }
    if let Some(max_tokens) = config.max_tokens {
        body["max_output_tokens"] = json!(max_tokens);
    }
    let supports_summary = super::wire::endpoint_supports_persistent_prompt_cache(
        config.api_base.as_deref(),
        &config.model,
    );
    let summary_opt = reasoning_summary.as_api_str().filter(|_| supports_summary);
    if let Some(effort) = reasoning_effort.as_api_str() {
        body["reasoning"] = match summary_opt {
            Some(summary) => json!({ "effort": effort, "summary": summary }),
            None => json!({ "effort": effort }),
        };
        body["include"] = json!(["reasoning.encrypted_content"]);
    } else if crate::model_capabilities::builtin_model_capabilities(&config.model)
        .supports_reasoning()
    {
        if let Some(summary) = summary_opt {
            body["reasoning"] = json!({ "summary": summary });
            body["include"] = json!(["reasoning.encrypted_content"]);
        }
    }
    let mut mapped: Vec<Value> = if let Some(Value::Array(raw_tools)) = tools {
        raw_tools
            .into_iter()
            .filter_map(|t| {
                if let Some(func) = t.get("function") {
                    Some(json!({
                        "type": "function",
                        "name": func.get("name")?.clone(),
                        "description": func.get("description").cloned().unwrap_or_else(|| json!("")),
                        "parameters": func.get("parameters").cloned().unwrap_or_else(|| json!({"type":"object","properties":{}})),
                    }))
                } else if t.get("name").is_some() {
                    Some(t)
                } else {
                    None
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    if web_search_enabled {
        mapped.push(json!({ "type": "web_search_preview" }));
    }
    if !mapped.is_empty() {
        body["tools"] = Value::Array(mapped);
    }
    Ok(body)
}

#[derive(Default)]
struct PendingFunctionCall {
    call_id: String,
    name: String,
    arguments: String,
    ordinal: usize,
}

#[derive(Default)]
pub(super) struct ResponsesStream {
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
    total_tokens: Option<u64>,
    input_tokens: Option<u64>,
    cached_input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    calls_by_item_id: BTreeMap<String, PendingFunctionCall>,
    encrypted_reasoning: Vec<Value>,
    next_ordinal: usize,
    events: Vec<AgentEvent>,
}

impl ResponsesStream {
    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<()> {
        self.received_bytes = self.received_bytes.saturating_add(bytes.len());
        if self.received_bytes > MAX_RESPONSE_BYTES {
            bail!("Provider response exceeded 16 MiB");
        }
        let mut line_buf = std::mem::take(&mut self.line);
        let mut skip_lf = self.skip_lf;
        let res = super::stream::scan_sse_lines(
            &mut line_buf,
            &mut skip_lf,
            bytes,
            MAX_EVENT_BYTES,
            "Provider event exceeded 4 MiB",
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
        let line = std::str::from_utf8(bytes).context("Provider returned invalid UTF-8")?;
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
            "event" => {
                self.event_type = Some(value.to_string());
            }
            "data" => {
                if self.data.len().saturating_add(value.len() + 1) > MAX_EVENT_BYTES {
                    bail!("Provider event exceeded 4 MiB");
                }
                self.data.push_str(value);
                self.data.push('\n');
            }
            _ => {}
        }
        Ok(None)
    }

    fn accept_event(&mut self, sse_event: Option<&str>, data: &str) -> Result<()> {
        if data.trim() == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let val: Value = serde_json::from_str(data).context("Malformed Responses event")?;
        let kind = val
            .get("type")
            .and_then(Value::as_str)
            .or(sse_event)
            .unwrap_or_default();

        match kind {
            "error" => {
                let msg = val
                    .get("message")
                    .or_else(|| val.get("error").and_then(|e| e.get("message")))
                    .and_then(Value::as_str)
                    .unwrap_or("Responses stream error");
                bail!("{msg}");
            }
            "response.failed" => {
                let msg = val
                    .get("response")
                    .and_then(|r| r.get("error"))
                    .and_then(|e| e.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("Responses request failed");
                bail!("{msg}");
            }
            "response.output_text.delta" => {
                if let Some(delta) = val.get("delta").and_then(Value::as_str) {
                    if !delta.is_empty() {
                        self.received_output = true;
                        self.text.push_str(delta);
                        self.events.push(AgentEvent::TextDelta(delta.to_string()));
                    }
                }
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                if let Some(delta) = val.get("delta").and_then(Value::as_str) {
                    if !delta.is_empty() {
                        self.received_output = true;
                        self.reasoning.push_str(delta);
                        self.events.push(AgentEvent::Thought(delta.to_string()));
                    }
                }
            }
            "response.output_item.added" => {
                if let Some(item) = val.get("item") {
                    if item.get("type").and_then(Value::as_str) == Some("function_call") {
                        if self.calls_by_item_id.len() >= MAX_TOOL_CALLS {
                            bail!("Responses tool call count exceeded limit");
                        }
                        self.received_output = true;
                        let item_id = item
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let call_id = item
                            .get("call_id")
                            .and_then(Value::as_str)
                            .unwrap_or(&item_id)
                            .to_string();
                        let name = item
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let initial_args = item
                            .get("arguments")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let key = if item_id.is_empty() {
                            call_id.clone()
                        } else {
                            item_id
                        };
                        let ordinal = self.next_ordinal;
                        self.next_ordinal += 1;
                        self.calls_by_item_id.insert(
                            key,
                            PendingFunctionCall {
                                call_id,
                                name,
                                arguments: initial_args,
                                ordinal,
                            },
                        );
                    }
                }
            }
            "response.function_call_arguments.delta" => {
                if let (Some(item_id), Some(delta)) = (
                    val.get("item_id").and_then(Value::as_str),
                    val.get("delta").and_then(Value::as_str),
                ) {
                    if let Some(pending) = self.calls_by_item_id.get_mut(item_id) {
                        pending.arguments.push_str(delta);
                    }
                }
            }
            "response.function_call_arguments.done" => {
                if let (Some(item_id), Some(full_args)) = (
                    val.get("item_id").and_then(Value::as_str),
                    val.get("arguments").and_then(Value::as_str),
                ) {
                    if let Some(pending) = self.calls_by_item_id.get_mut(item_id) {
                        if !full_args.is_empty() {
                            pending.arguments = full_args.to_string();
                        }
                    }
                }
            }
            "response.output_item.done" => {
                if let Some(item) = val.get("item") {
                    let item_type = item.get("type").and_then(Value::as_str);
                    if item_type == Some("reasoning") {
                        self.received_output = true;
                        if item.get("encrypted_content").is_some() {
                            self.encrypted_reasoning.push(item.clone());
                        }
                        if self.reasoning.is_empty() {
                            let fallback_summary = extract_reasoning_item_summary(item);
                            if !fallback_summary.is_empty() {
                                self.reasoning.push_str(&fallback_summary);
                                self.events.push(AgentEvent::Thought(fallback_summary));
                            }
                        }
                    } else if item_type == Some("function_call") {
                        self.received_output = true;
                        let item_id = item.get("id").and_then(Value::as_str).unwrap_or_default();
                        let call_id = item
                            .get("call_id")
                            .and_then(Value::as_str)
                            .unwrap_or(item_id);
                        let key = if item_id.is_empty() { call_id } else { item_id };
                        if let Some(pending) = self.calls_by_item_id.get_mut(key) {
                            if let Some(args) = item.get("arguments").and_then(Value::as_str) {
                                if !args.is_empty() {
                                    pending.arguments = args.to_string();
                                }
                            }
                            if pending.name.is_empty() {
                                if let Some(name) = item.get("name").and_then(Value::as_str) {
                                    pending.name = name.to_string();
                                }
                            }
                        } else {
                            let name = item
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string();
                            let args = item
                                .get("arguments")
                                .and_then(Value::as_str)
                                .unwrap_or("{}")
                                .to_string();
                            let ordinal = self.next_ordinal;
                            self.next_ordinal += 1;
                            self.calls_by_item_id.insert(
                                key.to_string(),
                                PendingFunctionCall {
                                    call_id: call_id.to_string(),
                                    name,
                                    arguments: args,
                                    ordinal,
                                },
                            );
                        }
                    }
                }
            }
            "response.completed" | "response.done" => {
                self.received_output = true;
                self.done = true;
                if let Some(usage) = val.get("response").and_then(|r| r.get("usage")) {
                    self.total_tokens = usage
                        .get("total_tokens")
                        .and_then(Value::as_u64)
                        .or(self.total_tokens);
                    self.input_tokens = usage
                        .get("input_tokens")
                        .and_then(Value::as_u64)
                        .or(self.input_tokens);
                    self.output_tokens = usage
                        .get("output_tokens")
                        .and_then(Value::as_u64)
                        .or(self.output_tokens);
                    self.cached_input_tokens = usage
                        .pointer("/input_tokens_details/cached_tokens")
                        .and_then(Value::as_u64)
                        .or(self.cached_input_tokens);
                    if self.input_tokens.is_some() || self.cached_input_tokens.is_some() {
                        self.events.push(AgentEvent::provider_telemetry(
                            cnx_protocol::types::ProviderRateLimitInfo {
                                input_tokens: self.input_tokens,
                                cached_input_tokens: self.cached_input_tokens,
                                output_tokens: self.output_tokens,
                                ..Default::default()
                            },
                        ));
                    }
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
            bail!("Provider ended without an assistant response");
        }
        if !self.done && (!self.line.is_empty() || !self.data.is_empty()) {
            bail!("Provider disconnected before completion; partial output retained");
        }
        let mut pending: Vec<PendingFunctionCall> = self.calls_by_item_id.into_values().collect();
        pending.sort_by_key(|c| c.ordinal);
        let mut ids = HashSet::new();
        let mut calls = Vec::new();
        for item in pending {
            if item.call_id.trim().is_empty() || item.name.trim().is_empty() {
                bail!("Incomplete function call identity");
            }
            if !ids.insert(item.call_id.clone()) {
                bail!("Provider returned duplicate function call IDs");
            }
            let raw_args = if item.arguments.trim().is_empty() {
                "{}"
            } else {
                item.arguments.as_str()
            };
            let arguments: Value =
                serde_json::from_str(raw_args).context("Invalid tool arguments")?;
            if !arguments.is_object() {
                bail!("Tool arguments must be a JSON object");
            }
            calls.push(ToolCall {
                id: item.call_id,
                name: item.name,
                arguments,
            });
        }
        let mut message = Message::assistant(self.text);
        message.reasoning = (!self.reasoning.is_empty()).then_some(self.reasoning);
        message.encrypted_reasoning =
            (!self.encrypted_reasoning.is_empty()).then_some(self.encrypted_reasoning);
        message.tool_calls = (!calls.is_empty()).then_some(calls);
        Ok((message, self.total_tokens))
    }
}

fn extract_reasoning_item_summary(item: &Value) -> String {
    let mut parts = Vec::new();
    for field in ["summary", "content"] {
        if let Some(arr) = item.get(field).and_then(Value::as_array) {
            for entry in arr {
                if let Some(s) = entry
                    .as_str()
                    .or_else(|| entry.get("text").and_then(Value::as_str))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    parts.push(s.to_string());
                }
            }
        }
        if !parts.is_empty() {
            break;
        }
    }
    parts.join("\n")
}
