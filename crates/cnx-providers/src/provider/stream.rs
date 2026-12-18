use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

use cnx_protocol::types::{AgentEvent, Message, ToolCall};

const MAX_EVENT_BYTES: usize = 4 * 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const MAX_TOOL_CALLS: usize = 128;
const MAX_TOOL_IDENTITY_BYTES: usize = 1024;
const MAX_TOOL_ARGUMENT_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug)]
enum ThinkTagState {
    DetectingStart(String),
    InsideThink(String),
    StripPostThinkNewlines,
    Passthrough,
}

impl Default for ThinkTagState {
    fn default() -> Self {
        Self::DetectingStart(String::new())
    }
}

#[derive(Default)]
pub(super) struct ResponseStream {
    line: Vec<u8>,
    data: String,
    skip_lf: bool,
    started: bool,
    received_bytes: usize,
    done: bool,
    received_choice: bool,
    terminal_reason: bool,
    text: String,
    reasoning: String,
    think_state: ThinkTagState,
    total_tokens: Option<u64>,
    tools: BTreeMap<usize, PendingToolCall>,
    events: Vec<AgentEvent>,
}

pub(super) fn clear_reusable_vec(buf: &mut Vec<u8>) {
    buf.clear();
    if buf.capacity() > 64 * 1024 {
        buf.shrink_to(4096);
    }
}

pub(super) fn clear_reusable_string(buf: &mut String) {
    buf.clear();
    if buf.capacity() > 64 * 1024 {
        buf.shrink_to(4096);
    }
}

pub(super) fn scan_sse_lines(
    line_buf: &mut Vec<u8>,
    skip_lf: &mut bool,
    bytes: &[u8],
    max_line_bytes: usize,
    line_limit_err: &'static str,
    mut on_line: impl FnMut(&[u8]) -> Result<bool>,
) -> Result<()> {
    let mut pos = 0usize;
    if *skip_lf {
        *skip_lf = false;
        if bytes.first() == Some(&b'\n') {
            pos = 1;
        }
    }
    while pos < bytes.len() {
        let rest = &bytes[pos..];
        if let Some(rel_end) = rest.iter().position(|&b| matches!(b, b'\r' | b'\n')) {
            let nl = pos + rel_end;
            let delim = bytes[nl];
            let seg = &bytes[pos..nl];
            let should_stop = if line_buf.is_empty() {
                if seg.len() > max_line_bytes {
                    bail!("{line_limit_err}");
                }
                on_line(seg)?
            } else {
                if line_buf.len().saturating_add(seg.len()) > max_line_bytes {
                    bail!("{line_limit_err}");
                }
                line_buf.extend_from_slice(seg);
                let mut local = std::mem::take(line_buf);
                let res = on_line(&local);
                clear_reusable_vec(&mut local);
                *line_buf = local;
                res?
            };
            pos = nl + 1;
            if delim == b'\r' {
                if pos < bytes.len() {
                    if bytes[pos] == b'\n' {
                        pos += 1;
                    }
                } else {
                    *skip_lf = true;
                }
            }
            if should_stop {
                break;
            }
        } else {
            let tail = &bytes[pos..];
            if line_buf.len().saturating_add(tail.len()) > max_line_bytes {
                bail!("{line_limit_err}");
            }
            line_buf.extend_from_slice(tail);
            break;
        }
    }
    Ok(())
}

impl ResponseStream {
    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<()> {
        self.received_bytes = self.received_bytes.saturating_add(bytes.len());
        if self.received_bytes > MAX_RESPONSE_BYTES {
            bail!("Provider response exceeded 16 MiB");
        }
        let mut line_buf = std::mem::take(&mut self.line);
        let mut skip_lf = self.skip_lf;
        let res = scan_sse_lines(
            &mut line_buf,
            &mut skip_lf,
            bytes,
            MAX_EVENT_BYTES,
            "Provider event exceeded 4 MiB",
            |raw_line| {
                if self.accept_line(raw_line)? {
                    let mut data = std::mem::take(&mut self.data);
                    let ev_res = self.accept_event(&data);
                    clear_reusable_string(&mut data);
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
        let line = std::str::from_utf8(bytes).context("Provider returned invalid UTF-8")?;
        let line = if std::mem::replace(&mut self.started, true) {
            line
        } else {
            line.strip_prefix('\u{feff}').unwrap_or(line)
        };
        if line.is_empty() && !self.data.is_empty() {
            self.data.pop();
            return Ok(true);
        }
        let (field, data) = line.split_once(':').unwrap_or((line, ""));
        if field == "data" {
            let data = data.strip_prefix(' ').unwrap_or(data);
            if self.data.len().saturating_add(data.len() + 1) > MAX_EVENT_BYTES {
                bail!("Provider event exceeded 4 MiB");
            }
            self.data.push_str(data);
            self.data.push('\n');
        }
        Ok(false)
    }

    fn accept_event(&mut self, data: &str) -> Result<()> {
        if data.trim() == "[DONE]" {
            self.flush_pending_think_buffer();
            self.done = true;
            return Ok(());
        }
        let event: ProviderEvent =
            serde_json::from_str(data).context("Malformed provider event")?;
        if event.error.is_some() {
            bail!("Provider reported a streaming error");
        }
        if event.choices.is_none() && event.usage.is_none() {
            bail!("Provider event is missing choices and usage");
        }
        if let Some(usage) = event.usage {
            self.total_tokens = usage.total_tokens.or(self.total_tokens);
            let input_tokens = usage.prompt_tokens;
            let cached_input_tokens = usage
                .prompt_tokens_details
                .as_ref()
                .and_then(|d| d.cached_tokens);
            let output_tokens = usage.completion_tokens;
            if input_tokens.is_some() || cached_input_tokens.is_some() || output_tokens.is_some() {
                self.events.push(AgentEvent::provider_telemetry(
                    cnx_protocol::types::ProviderRateLimitInfo {
                        input_tokens,
                        cached_input_tokens,
                        output_tokens,
                        ..Default::default()
                    },
                ));
            }
        }
        let mut choices = event.choices.unwrap_or_default().into_iter();
        let Some(first) = choices.next() else {
            return Ok(());
        };
        self.received_choice = true;
        for choice in choices {
            choice.validate_shape()?;
            validate_finish_reason(choice.finish_reason.as_deref())?;
        }
        first.validate_shape()?;
        if self.terminal_reason && first.delta.as_ref().is_some_and(ProviderDelta::has_output) {
            bail!("Provider emitted output after its finish reason");
        }
        if let Some(delta) = first.delta {
            self.accept_delta(delta)?;
        }
        validate_finish_reason(first.finish_reason.as_deref())?;
        if first.finish_reason.is_some() {
            self.flush_pending_think_buffer();
            self.terminal_reason = true;
        }
        Ok(())
    }

    fn accept_delta(&mut self, delta: ProviderDelta) -> Result<()> {
        if let Some(thought) = delta.reasoning_content.or(delta.reasoning) {
            if !thought.is_empty() {
                if matches!(&self.think_state, ThinkTagState::DetectingStart(b) if b.is_empty()) {
                    self.think_state = ThinkTagState::Passthrough;
                }
                self.reasoning.push_str(&thought);
                self.events.push(AgentEvent::Thought(thought));
            }
        }
        if let Some(text) = delta.content {
            if !text.is_empty() {
                self.push_content_chunk(&text);
            }
        }
        for call in delta.tool_calls.unwrap_or_default() {
            if call.index >= MAX_TOOL_CALLS {
                bail!("Provider tool index exceeds the 128 call limit");
            }
            self.tools.entry(call.index).or_default().append(call)?;
        }
        Ok(())
    }

    fn push_content_chunk(&mut self, chunk: &str) {
        if chunk.is_empty() {
            return;
        }
        match &mut self.think_state {
            ThinkTagState::Passthrough => {
                self.text.push_str(chunk);
                self.events.push(AgentEvent::TextDelta(chunk.to_string()));
            }
            ThinkTagState::StripPostThinkNewlines => {
                let trimmed = chunk.trim_start_matches(['\r', '\n']);
                if !trimmed.is_empty() {
                    self.think_state = ThinkTagState::Passthrough;
                    self.text.push_str(trimmed);
                    self.events.push(AgentEvent::TextDelta(trimmed.to_string()));
                }
            }
            ThinkTagState::DetectingStart(buf) => {
                buf.push_str(chunk);
                let trimmed_start = buf.trim_start_matches([' ', '\t', '\r', '\n']);
                if trimmed_start.is_empty() {
                    if buf.len() > 16 {
                        let flushed = std::mem::take(buf);
                        self.think_state = ThinkTagState::Passthrough;
                        self.text.push_str(&flushed);
                        self.events.push(AgentEvent::TextDelta(flushed));
                    }
                } else if let Some(after_open) = trimmed_start.strip_prefix("<think>") {
                    let rest = after_open
                        .strip_prefix("\r\n")
                        .or_else(|| after_open.strip_prefix('\n'))
                        .unwrap_or(after_open)
                        .to_string();
                    self.think_state = ThinkTagState::InsideThink(String::new());
                    if !rest.is_empty() {
                        self.push_inside_think(&rest);
                    }
                } else if !"<think>".starts_with(trimmed_start) {
                    let flushed = std::mem::take(buf);
                    self.think_state = ThinkTagState::Passthrough;
                    self.text.push_str(&flushed);
                    self.events.push(AgentEvent::TextDelta(flushed));
                }
            }
            ThinkTagState::InsideThink(_) => {
                self.push_inside_think(chunk);
            }
        }
    }

    fn push_inside_think(&mut self, incoming: &str) {
        let ThinkTagState::InsideThink(tail) = &mut self.think_state else {
            return;
        };
        tail.push_str(incoming);
        if let Some(close_idx) = tail.find("</think>") {
            let thought_part = tail[..close_idx].to_string();
            let after_close = tail[close_idx + "</think>".len()..].to_string();
            if !thought_part.is_empty() {
                self.reasoning.push_str(&thought_part);
                self.events.push(AgentEvent::Thought(thought_part));
            }
            self.think_state = ThinkTagState::StripPostThinkNewlines;
            if !after_close.is_empty() {
                self.push_content_chunk(&after_close);
            }
            return;
        }
        let max_keep = "</think>".len().min(tail.len());
        let mut keep = 0usize;
        for k in (1..=max_keep).rev() {
            let idx = tail.len() - k;
            if tail.is_char_boundary(idx) && "</think>".starts_with(&tail[idx..]) {
                keep = k;
                break;
            }
        }
        let emit_end = tail.len() - keep;
        if emit_end > 0 {
            let thought_chunk = tail[..emit_end].to_string();
            tail.drain(..emit_end);
            self.reasoning.push_str(&thought_chunk);
            self.events.push(AgentEvent::Thought(thought_chunk));
        }
    }

    fn flush_pending_think_buffer(&mut self) {
        match std::mem::replace(&mut self.think_state, ThinkTagState::Passthrough) {
            ThinkTagState::DetectingStart(buf) if !buf.is_empty() => {
                self.text.push_str(&buf);
                self.events.push(AgentEvent::TextDelta(buf));
            }
            ThinkTagState::InsideThink(tail) if !tail.is_empty() => {
                self.reasoning.push_str(&tail);
                self.events.push(AgentEvent::Thought(tail));
            }
            _ => {}
        }
    }

    pub(super) fn is_done(&self) -> bool {
        self.done
    }

    pub(super) fn take_events(&mut self) -> Vec<AgentEvent> {
        std::mem::take(&mut self.events)
    }

    pub(super) fn finish(mut self) -> Result<(Message, Option<u64>)> {
        self.flush_pending_think_buffer();
        if !self.received_choice {
            bail!("Provider ended without an assistant choice");
        }
        if !self.done && (!self.terminal_reason || !self.line.is_empty() || !self.data.is_empty()) {
            bail!("Provider disconnected before completion; partial output retained");
        }
        let mut ids = HashSet::new();
        let mut calls = Vec::new();
        for pending in self.tools.into_values() {
            let call = pending.finish()?;
            if !ids.insert(call.id.clone()) {
                bail!("Provider returned duplicate tool call IDs");
            }
            calls.push(call);
        }
        let mut message = Message::assistant(self.text);
        message.reasoning = (!self.reasoning.is_empty()).then_some(self.reasoning);
        message.tool_calls = (!calls.is_empty()).then_some(calls);
        Ok((message, self.total_tokens))
    }
}

#[derive(Deserialize)]
struct ProviderEvent {
    choices: Option<Vec<ProviderChoice>>,
    usage: Option<ProviderUsage>,
    error: Option<Value>,
}

#[derive(Deserialize)]
struct ProviderPromptTokensDetails {
    cached_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct ProviderUsage {
    total_tokens: Option<u64>,
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
    prompt_tokens_details: Option<ProviderPromptTokensDetails>,
}

#[derive(Deserialize)]
struct ProviderChoice {
    delta: Option<ProviderDelta>,
    finish_reason: Option<String>,
}

impl ProviderChoice {
    fn validate_shape(&self) -> Result<()> {
        if self.delta.is_none() && self.finish_reason.is_none() {
            bail!("Choice is missing delta and finish_reason");
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct ProviderDelta {
    content: Option<String>,
    reasoning_content: Option<String>,
    reasoning: Option<String>,
    tool_calls: Option<Vec<ProviderToolCall>>,
}

impl ProviderDelta {
    fn has_output(&self) -> bool {
        self.content.as_ref().is_some_and(|text| !text.is_empty())
            || self
                .reasoning_content
                .as_ref()
                .is_some_and(|text| !text.is_empty())
            || self.reasoning.as_ref().is_some_and(|text| !text.is_empty())
            || self
                .tool_calls
                .as_ref()
                .is_some_and(|calls| !calls.is_empty())
    }
}

fn validate_finish_reason(reason: Option<&str>) -> Result<()> {
    if let Some(reason) = reason {
        if !matches!(reason, "stop" | "tool_calls") {
            bail!("Provider did not complete the response: {reason}");
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct ProviderToolCall {
    index: usize,
    id: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    function: Option<ProviderFunction>,
}

#[derive(Deserialize)]
struct ProviderFunction {
    name: Option<String>,
    arguments: Option<String>,
}

#[derive(Default)]
struct PendingToolCall {
    id: String,
    name: String,
    arguments: String,
}

impl PendingToolCall {
    fn append(&mut self, chunk: ProviderToolCall) -> Result<()> {
        if chunk.kind.is_some_and(|kind| kind != "function") {
            bail!("Provider returned an unsupported tool call type");
        }
        append_bounded(&mut self.id, chunk.id, MAX_TOOL_IDENTITY_BYTES)?;
        if let Some(function) = chunk.function {
            append_bounded(&mut self.name, function.name, MAX_TOOL_IDENTITY_BYTES)?;
            append_bounded(
                &mut self.arguments,
                function.arguments,
                MAX_TOOL_ARGUMENT_BYTES,
            )?;
        }
        Ok(())
    }

    fn finish(self) -> Result<ToolCall> {
        if self.id.trim().is_empty() || self.name.trim().is_empty() {
            bail!("Incomplete tool call identity");
        }
        let arguments: Value =
            serde_json::from_str(&self.arguments).context("Invalid tool arguments")?;
        if !arguments.is_object() {
            bail!("Tool arguments must be a JSON object");
        }
        Ok(ToolCall {
            id: self.id,
            name: self.name,
            arguments,
        })
    }
}

fn append_bounded(target: &mut String, fragment: Option<String>, limit: usize) -> Result<()> {
    if let Some(fragment) = fragment {
        if target.len().saturating_add(fragment.len()) > limit {
            bail!("Provider tool call field exceeded its size limit");
        }
        target.push_str(&fragment);
    }
    Ok(())
}
