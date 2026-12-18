use anyhow::{bail, Context, Result};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE};
use serde_json::{json, Value};
use std::collections::HashMap;

use cnx_protocol::types::{
    AgentEvent, Message, ModelConfig, ProviderRateLimitInfo, ReasoningEffort, Role, ToolCall,
};

const MAX_EVENT_BYTES: usize = 4 * 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

pub(super) fn gemini_request_url(base: Option<&str>, model: &str) -> Result<reqwest::Url> {
    let model_clean = model.trim().trim_start_matches("models/");
    if model_clean.is_empty() || model_clean.contains(['/', '?', '#', ' ']) {
        bail!("Invalid Gemini model identifier '{model}'");
    }
    let mut url =
        reqwest::Url::parse(base.unwrap_or("https://generativelanguage.googleapis.com/v1beta"))
            .context("Invalid Gemini endpoint")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        bail!("Gemini endpoint must be an HTTP(S) URL without credentials or fragment");
    }
    let path = url.path().trim_end_matches('/').to_owned();
    if path.contains(":streamGenerateContent") {
        url.set_path(&path);
    } else if path.is_empty() {
        url.set_path(&format!(
            "/v1beta/models/{model_clean}:streamGenerateContent"
        ));
    } else {
        url.set_path(&format!(
            "{path}/models/{model_clean}:streamGenerateContent"
        ));
    }
    if url.query().is_none() {
        url.set_query(Some("alt=sse"));
    }
    Ok(url)
}

pub(super) fn gemini_headers(key: Option<&str>) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if let Some(key) = key {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            bail!("Gemini API key is empty");
        }
        let mut hdr = HeaderValue::from_str(trimmed).context("Invalid Gemini API key")?;
        hdr.set_sensitive(true);
        headers.insert(HeaderName::from_static("x-goog-api-key"), hdr);
    }
    Ok(headers)
}

fn push_gemini_content(out: &mut Vec<Value>, role: &str, mut parts: Vec<Value>) {
    if parts.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.get("role").and_then(Value::as_str) == Some(role) {
            if let Some(arr) = last.get_mut("parts").and_then(Value::as_array_mut) {
                arr.append(&mut parts);
                return;
            }
        }
    }
    out.push(json!({ "role": role, "parts": parts }));
}

pub(super) fn gemini_request_body(
    config: &ModelConfig,
    messages: &[Message],
    tools: Option<Value>,
    reasoning_effort: ReasoningEffort,
) -> Result<Value> {
    if config.model.trim().is_empty()
        || !config.temperature.is_finite()
        || config.max_tokens == Some(0)
    {
        bail!("Invalid model, temperature or token limit");
    }

    let mut system_parts: Vec<Value> = Vec::new();
    let mut contents: Vec<Value> = Vec::new();
    let mut call_names: HashMap<String, String> = HashMap::new();

    for msg in messages {
        match msg.role {
            Role::System => {
                if !msg.content.trim().is_empty() {
                    system_parts.push(json!({ "text": msg.content }));
                }
            }
            Role::User => {
                let mut parts = Vec::new();
                if !msg.content.is_empty() {
                    parts.push(json!({ "text": msg.content }));
                }
                if let Some(images) = &msg.images {
                    for img in images {
                        parts.push(json!({
                            "inlineData": {
                                "mimeType": img.mime_type,
                                "data": img.data_base64,
                            }
                        }));
                    }
                }
                if parts.is_empty() {
                    parts.push(json!({ "text": "" }));
                }
                push_gemini_content(&mut contents, "user", parts);
            }
            Role::Assistant => {
                let mut parts = Vec::new();
                if !msg.content.is_empty() {
                    parts.push(json!({ "text": msg.content }));
                }
                if let Some(calls) = &msg.tool_calls {
                    for call in calls {
                        call_names.insert(call.id.clone(), call.name.clone());
                        parts.push(json!({
                            "functionCall": {
                                "name": call.name,
                                "args": call.arguments,
                            }
                        }));
                    }
                }
                push_gemini_content(&mut contents, "model", parts);
            }
            Role::Tool => {
                if let Some(receipt) = &msg.tool_result {
                    let fn_name = if !receipt.name.trim().is_empty() {
                        receipt.name.clone()
                    } else {
                        call_names
                            .get(&receipt.tool_call_id)
                            .cloned()
                            .unwrap_or_else(|| "tool".into())
                    };
                    let mut parts = vec![json!({
                        "functionResponse": {
                            "name": fn_name,
                            "response": {
                                "output": msg.content,
                                "isError": receipt.is_error,
                            }
                        }
                    })];
                    for img in &receipt.images {
                        parts.push(json!({
                            "inlineData": {
                                "mimeType": img.mime_type,
                                "data": img.data_base64,
                            }
                        }));
                    }
                    push_gemini_content(&mut contents, "user", parts);
                }
            }
        }
    }

    let mut gen_cfg = json!({
        "temperature": config.temperature,
    });
    if let Some(max_tokens) = config.max_tokens {
        gen_cfg["maxOutputTokens"] = json!(max_tokens);
    }
    let thinking_budget = match reasoning_effort {
        ReasoningEffort::Default => None,
        ReasoningEffort::Low => Some(1024u32),
        ReasoningEffort::Medium => Some(4096u32),
        ReasoningEffort::High => Some(8192u32),
        ReasoningEffort::XHigh => Some(16384u32),
    };
    if let Some(budget) = thinking_budget {
        gen_cfg["thinkingConfig"] = json!({ "thinkingBudget": budget });
    }

    let mut body = json!({
        "contents": contents,
        "generationConfig": gen_cfg,
    });
    if !system_parts.is_empty() {
        body["systemInstruction"] = json!({ "parts": system_parts });
    }

    if let Some(tools_arr) = tools.and_then(|v| v.as_array().cloned()) {
        let decls: Vec<Value> = tools_arr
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
                    "parameters": params,
                }))
            })
            .collect();
        if !decls.is_empty() {
            body["tools"] = json!([{ "functionDeclarations": decls }]);
        }
    }

    Ok(body)
}

#[derive(Default)]
pub(super) struct GeminiStream {
    line: Vec<u8>,
    data: String,
    skip_lf: bool,
    started: bool,
    received_bytes: usize,
    done: bool,
    received_output: bool,
    text: String,
    reasoning: String,
    calls: Vec<ToolCall>,
    next_call_seq: usize,
    total_tokens: Option<u64>,
    input_tokens: Option<u64>,
    cached_input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    events: Vec<AgentEvent>,
}

impl GeminiStream {
    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<()> {
        self.received_bytes = self.received_bytes.saturating_add(bytes.len());
        if self.received_bytes > MAX_RESPONSE_BYTES {
            bail!("Gemini response exceeded 16 MiB");
        }
        let mut line_buf = std::mem::take(&mut self.line);
        let mut skip_lf = self.skip_lf;
        let res = super::stream::scan_sse_lines(
            &mut line_buf,
            &mut skip_lf,
            bytes,
            MAX_EVENT_BYTES,
            "Gemini SSE line exceeded 4 MiB",
            |raw_line| {
                if self.accept_line(raw_line)? {
                    let mut data = std::mem::take(&mut self.data);
                    let ev_res = self.accept_event(&data);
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

    fn accept_line(&mut self, bytes: &[u8]) -> Result<bool> {
        let line = std::str::from_utf8(bytes).context("Gemini returned invalid UTF-8")?;
        let line = if std::mem::replace(&mut self.started, true) {
            line
        } else {
            line.strip_prefix('\u{feff}').unwrap_or(line)
        };
        if line.is_empty() && !self.data.is_empty() {
            self.data.pop();
            return Ok(true);
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        if field == "data" {
            if self.data.len().saturating_add(value.len() + 1) > MAX_EVENT_BYTES {
                bail!("Gemini SSE event exceeded 4 MiB");
            }
            self.data.push_str(value);
            self.data.push('\n');
        }
        Ok(false)
    }

    fn accept_event(&mut self, data: &str) -> Result<()> {
        let trimmed = data.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        if trimmed == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let val: Value = serde_json::from_str(trimmed).context("Malformed Gemini SSE event")?;
        if let Some(err) = val.get("error") {
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Gemini stream error");
            bail!("{msg}");
        }

        if let Some(parts) = val
            .pointer("/candidates/0/content/parts")
            .and_then(Value::as_array)
        {
            for part in parts {
                let is_thought = part
                    .get("thought")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if let Some(t) = part.get("text").and_then(Value::as_str) {
                    if !t.is_empty() {
                        self.received_output = true;
                        if is_thought {
                            self.reasoning.push_str(t);
                            self.events.push(AgentEvent::Thought(t.to_string()));
                        } else {
                            self.text.push_str(t);
                            self.events.push(AgentEvent::TextDelta(t.to_string()));
                        }
                    }
                }
                if let Some(fc) = part.get("functionCall") {
                    if let Some(name) = fc.get("name").and_then(Value::as_str) {
                        self.received_output = true;
                        self.next_call_seq += 1;
                        let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                        self.calls.push(ToolCall {
                            id: format!("gemini_call_{}", self.next_call_seq),
                            name: name.to_string(),
                            arguments: args,
                        });
                    }
                }
            }
        }

        if let Some(usage) = val.get("usageMetadata") {
            self.input_tokens = usage
                .get("promptTokenCount")
                .and_then(Value::as_u64)
                .or(self.input_tokens);
            self.output_tokens = usage
                .get("candidatesTokenCount")
                .and_then(Value::as_u64)
                .or(self.output_tokens);
            self.cached_input_tokens = usage
                .get("cachedContentTokenCount")
                .and_then(Value::as_u64)
                .or(self.cached_input_tokens);
            self.total_tokens = usage
                .get("totalTokenCount")
                .and_then(Value::as_u64)
                .or(self.total_tokens);
        }

        if val
            .pointer("/candidates/0/finishReason")
            .and_then(Value::as_str)
            .is_some()
        {
            self.received_output = true;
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

        Ok(())
    }

    pub(super) fn is_done(&self) -> bool {
        self.done
    }

    pub(super) fn take_events(&mut self) -> Vec<AgentEvent> {
        std::mem::take(&mut self.events)
    }

    pub(super) fn finish(mut self) -> Result<(Message, Option<u64>)> {
        if !self.data.trim().is_empty() {
            let leftover = std::mem::take(&mut self.data);
            let _ = self.accept_event(&leftover);
        }
        if !self.received_output && !self.done {
            bail!("Gemini stream ended without assistant output");
        }
        let mut message = Message::assistant(self.text);
        message.reasoning = (!self.reasoning.is_empty()).then_some(self.reasoning);
        message.tool_calls = (!self.calls.is_empty()).then_some(self.calls);
        Ok((message, self.total_tokens))
    }
}
