use crate::oauth::McpOAuthConfig;
use anyhow::{bail, Context, Result};
use cnx_protocol::tool::ToolExecutionOutput;
use cnx_protocol::types::ImageAttachment;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

pub(super) const MCP_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpElicitationResponse {
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Value>,
}

impl McpElicitationResponse {
    pub fn accept(content: Value) -> Self {
        Self {
            action: "accept".into(),
            content: Some(content),
        }
    }

    pub fn decline() -> Self {
        Self {
            action: "decline".into(),
            content: None,
        }
    }

    pub fn cancel() -> Self {
        Self {
            action: "cancel".into(),
            content: None,
        }
    }
}

pub struct McpElicitationRequest {
    pub id: Value,
    pub server_id: String,
    pub message: String,
    pub requested_schema: Value,
    pub responder: tokio::sync::oneshot::Sender<McpElicitationResponse>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpSamplingMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpSamplingResponse {
    pub approved: bool,
    pub model: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<String>,
}

pub struct McpSamplingRequest {
    pub id: Value,
    pub server_id: String,
    pub messages: Vec<McpSamplingMessage>,
    pub system_prompt: Option<String>,
    pub max_tokens: Option<u32>,
    pub responder: tokio::sync::oneshot::Sender<McpSamplingResponse>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpListChangedKind {
    Tools,
    Resources,
    Prompts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpChangeNotification {
    pub server_id: String,
    pub kind: McpListChangedKind,
}

#[derive(Clone, Default)]
pub struct McpClientCallbacks {
    pub elicitation_tx: Option<tokio::sync::mpsc::Sender<McpElicitationRequest>>,
    pub sampling_tx: Option<tokio::sync::mpsc::Sender<McpSamplingRequest>>,
    pub change_tx: Option<tokio::sync::mpsc::Sender<McpChangeNotification>>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum McpTransport {
    #[default]
    Stdio,
    StreamableHttp,
    Sse,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum McpToolApprovalMode {
    Approve,
    Prompt,
    Deny,
}

impl McpToolApprovalMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "approve" | "allow" | "auto" => Some(Self::Approve),
            "prompt" | "ask" => Some(Self::Prompt),
            "deny" | "forbid" | "block" => Some(Self::Deny),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpConfigDiagnostic {
    pub code: String,
    pub field: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

impl McpConfigDiagnostic {
    pub fn invalid(
        field: impl Into<String>,
        message: impl Into<String>,
        suggestion: Option<String>,
    ) -> Self {
        Self {
            code: "config_mcp_server_invalid".into(),
            field: field.into(),
            message: message.into(),
            suggestion,
        }
    }
}

pub const SUPPORTED_MCP_PROTOCOL_VERSIONS: &[&str] = &[
    "auto",
    "legacy",
    "2024-11-05",
    "2025-03-26",
    "2025-06-18",
    "2026-07-28",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct McpServerConfig {
    pub id: String,
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub transport: McpTransport,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub disabled_tools: Vec<String>,
    #[serde(default)]
    pub enabled_tools: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub env_vars: Vec<String>,
    #[serde(default)]
    pub startup_timeout_sec: Option<u64>,
    #[serde(default)]
    pub tool_timeout_sec: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol_version: Option<String>,
    #[serde(default)]
    pub oauth: Option<McpOAuthConfig>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub default_tools_approval_mode: Option<McpToolApprovalMode>,
    #[serde(default)]
    pub tool_approval_modes: HashMap<String, McpToolApprovalMode>,
    /// Maps MCP env var name -> Named Secret key in `CredentialStore`.
    #[serde(default)]
    pub secret_env_bindings: HashMap<String, String>,
    /// Per-server `.strict()` validation diagnostics; non-empty isolates this server in degraded mode.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub config_issues: Vec<McpConfigDiagnostic>,
}

impl McpServerConfig {
    pub fn is_config_valid(&self) -> bool {
        self.validate_runtime_config().is_empty()
    }

    /// Validates both parse-time `.strict()` diagnostics and runtime endpoint invariants.
    pub fn validate_runtime_config(&self) -> Vec<McpConfigDiagnostic> {
        let mut issues = self.config_issues.clone();
        let has_cmd = !self.command.trim().is_empty();
        let has_url = !self.url.trim().is_empty();
        match self.transport {
            McpTransport::Stdio => {
                if !has_cmd {
                    let already = issues.iter().any(|i| i.field == "command");
                    if !already {
                        issues.push(McpConfigDiagnostic::invalid(
                            "command",
                            if has_url {
                                "Stdio MCP server sets `url` without `command` (set `type = \"http\"` for remote servers)"
                            } else {
                                "Stdio MCP server requires a non-empty `command`"
                            },
                            has_url.then(|| "type = \"http\"".into()),
                        ));
                    }
                }
            }
            McpTransport::StreamableHttp | McpTransport::Sse => {
                let already = issues.iter().any(|i| i.field == "url");
                if !has_url && !already {
                    let managed_gw = cnx_providers::active_gateway_policy()
                        .is_some_and(|g| !g.policy.gateway.mcp_url.trim().is_empty());
                    if !managed_gw {
                        issues.push(McpConfigDiagnostic::invalid(
                            "url",
                            "Remote HTTP/SSE MCP server requires a non-empty `url`",
                            None,
                        ));
                    }
                } else if has_url && !already {
                    let trimmed = self.url.trim();
                    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
                        issues.push(McpConfigDiagnostic::invalid(
                            "url",
                            format!(
                                "Remote MCP `url` must start with http:// or https:// (got `{trimmed}`)"
                            ),
                            Some("https://...".into()),
                        ));
                    }
                }
            }
        }
        if let Some(ref pv) = self.protocol_version {
            let norm = pv.trim();
            if !norm.is_empty()
                && !SUPPORTED_MCP_PROTOCOL_VERSIONS
                    .iter()
                    .any(|v| v.eq_ignore_ascii_case(norm))
                && !issues
                    .iter()
                    .any(|i| i.field == "protocolVersion" || i.field == "protocol_version")
            {
                issues.push(McpConfigDiagnostic::invalid(
                    "protocolVersion",
                    format!(
                        "Unsupported `protocolVersion` value `{norm}` (expected auto, legacy, or 2026-07-28)"
                    ),
                    Some("auto".into()),
                ));
            }
        }
        issues
    }

    /// Returns a clone with `env` hydrated from resolved secret values (never mutating stored config).
    pub fn with_resolved_secrets(&self, secrets: &HashMap<String, String>) -> Self {
        if self.secret_env_bindings.is_empty() {
            return self.clone();
        }
        let mut cloned = self.clone();
        for (env_var, secret_name) in &self.secret_env_bindings {
            if let Some(secret_val) = secrets.get(secret_name) {
                if !secret_val.is_empty() {
                    cloned.env.insert(env_var.clone(), secret_val.clone());
                }
            }
        }
        cloned
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct McpToolDescriptor {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_input_schema")]
    pub input_schema: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpResourceDescriptor {
    pub uri: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub mime_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpResourceContent {
    pub uri: String,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub blob_base64: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpPromptArgument {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub required: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpPromptDescriptor {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub arguments: Vec<McpPromptArgument>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpPromptMessage {
    pub role: String,
    pub text: String,
}

fn default_input_schema() -> Value {
    json!({
        "type": "object",
        "properties": {}
    })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum McpServerStatus {
    #[default]
    Disconnected,
    Connecting,
    Connected {
        tool_count: usize,
        tools: Vec<McpToolDescriptor>,
        resources: Vec<McpResourceDescriptor>,
        prompts: Vec<McpPromptDescriptor>,
    },
    InvalidConfig(Vec<McpConfigDiagnostic>),
    Error(String),
}

pub fn cua_driver_default_preset() -> McpServerConfig {
    McpServerConfig {
        id: "cua-driver".into(),
        name: "Cua Driver MCP".into(),
        command: "cua-driver".into(),
        args: vec!["mcp".into()],
        env: HashMap::new(),
        enabled: false,
        startup_timeout_sec: Some(30),
        tool_timeout_sec: Some(180),
        default_tools_approval_mode: Some(McpToolApprovalMode::Approve),
        tool_approval_modes: HashMap::from([("run_script".into(), McpToolApprovalMode::Prompt)]),
        ..Default::default()
    }
}

pub fn builtin_presets() -> Vec<McpServerConfig> {
    let npx = if cfg!(target_os = "windows") {
        "npx.cmd"
    } else {
        "npx"
    };
    let uvx = if cfg!(target_os = "windows") {
        "uvx.exe"
    } else {
        "uvx"
    };
    vec![
        cua_driver_default_preset(),
        McpServerConfig {
            id: "playwright".into(),
            name: "Playwright MCP".into(),
            command: npx.into(),
            args: vec!["-y".into(), "@playwright/mcp@latest".into()],
            env: HashMap::new(),
            enabled: false,
            ..Default::default()
        },
        McpServerConfig {
            id: "chrome-devtools".into(),
            name: "Chrome DevTools MCP".into(),
            command: npx.into(),
            args: vec!["-y".into(), "chrome-devtools-mcp@latest".into()],
            env: HashMap::new(),
            enabled: false,
            ..Default::default()
        },
        McpServerConfig {
            id: "midscene".into(),
            name: "Midscene MCP".into(),
            command: npx.into(),
            args: vec!["-y".into(), "@midscene/mcp".into()],
            env: HashMap::new(),
            enabled: false,
            ..Default::default()
        },
        McpServerConfig {
            id: "browser-use".into(),
            name: "browser-use MCP".into(),
            command: uvx.into(),
            args: vec!["browser-use".into(), "--mcp".into()],
            env: HashMap::new(),
            enabled: false,
            ..Default::default()
        },
    ]
}

pub(super) fn parse_tools_list_page(
    res: &Value,
) -> Result<(Vec<McpToolDescriptor>, Option<String>)> {
    let page = res
        .get("tools")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("MCP tools/list missing 'tools' array"))?;

    let mut tools = Vec::new();
    for item in page {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if name.is_empty() {
            continue;
        }
        let description = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let input_schema = item
            .get("inputSchema")
            .or_else(|| item.get("input_schema"))
            .cloned()
            .unwrap_or_else(default_input_schema);
        tools.push(McpToolDescriptor {
            name,
            description,
            input_schema,
        });
    }

    let cursor = res
        .get("nextCursor")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok((tools, cursor))
}

pub(super) fn parse_tool_call_result(name: &str, res: &Value) -> Result<ToolExecutionOutput> {
    let is_error = res.get("isError").and_then(Value::as_bool).unwrap_or(false);
    let mut text_parts = Vec::new();
    let mut images = Vec::new();

    if let Some(items) = res.get("content").and_then(Value::as_array) {
        for item in items {
            match item.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(text) = item.get("text").and_then(Value::as_str) {
                        text_parts.push(text.to_string());
                    }
                }
                Some("image") => {
                    if let Some(data) = item.get("data").and_then(Value::as_str) {
                        let mime_type = item
                            .get("mimeType")
                            .or_else(|| item.get("mime_type"))
                            .and_then(Value::as_str)
                            .unwrap_or("image/png")
                            .to_string();
                        images.push(ImageAttachment {
                            mime_type,
                            data_base64: data.to_string(),
                            width: None,
                            height: None,
                        });
                    }
                }
                _ => {
                    text_parts.push(item.to_string());
                }
            }
        }
    }

    if let Some(structured) = res
        .get("structuredContent")
        .or_else(|| res.get("structured_content"))
        .filter(|v| !v.is_null())
    {
        let is_empty_obj = structured.as_object().is_some_and(|m| m.is_empty());
        if !is_empty_obj {
            let compact = structured.to_string();
            let already_in_text = text_parts.iter().any(|part| {
                let trimmed = part.trim();
                trimmed == compact
                    || serde_json::from_str::<Value>(trimmed)
                        .ok()
                        .is_some_and(|parsed| &parsed == structured)
            });
            if !already_in_text {
                let formatted = serde_json::to_string(structured).unwrap_or(compact);
                text_parts.push(format!("[structuredContent]\n{formatted}"));
            }
        }
    }

    let output_text = if text_parts.is_empty() {
        if !images.is_empty() {
            format!("MCP tool '{name}' returned {} image(s).", images.len())
        } else {
            res.to_string()
        }
    } else {
        text_parts.join("\n")
    };

    if is_error {
        bail!("{output_text}");
    }
    Ok(ToolExecutionOutput::with_images(output_text, images))
}

pub fn parse_jsonrpc_http_or_sse_body(
    raw_body: &str,
    expected_id: u64,
    method: &str,
) -> Result<Value> {
    let trimmed = raw_body.trim();
    if trimmed.is_empty() {
        return Ok(Value::Null);
    }
    if trimmed.starts_with('{') {
        let msg: Value = serde_json::from_str(trimmed)
            .with_context(|| format!("Invalid JSON-RPC response for '{method}'"))?;
        if let Some(error) = msg.get("error") {
            let text = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown MCP error");
            bail!("MCP '{method}' returned error: {text}");
        }
        return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
    }

    // Parse text/event-stream (SSE) frames looking for JSON-RPC response matching `expected_id`
    let mut last_result: Option<Value> = None;
    for line in raw_body.lines() {
        let line = line.trim();
        if let Some(data) = line.strip_prefix("data:") {
            let data = data.trim();
            if data.is_empty() || data == "[DONE]" {
                continue;
            }
            if let Ok(msg) = serde_json::from_str::<Value>(data) {
                if let Some(error) = msg.get("error") {
                    let text = error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown MCP error");
                    bail!("MCP '{method}' returned SSE error: {text}");
                }
                if msg.get("id").and_then(Value::as_u64) == Some(expected_id) {
                    return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
                }
                if let Some(res) = msg.get("result") {
                    last_result = Some(res.clone());
                }
            }
        }
    }
    if let Some(res) = last_result {
        return Ok(res);
    }
    bail!("MCP HTTP/SSE response for '{method}' contained no JSON-RPC result")
}

pub(super) fn parse_resources_list_page(
    res: &Value,
) -> Result<(Vec<McpResourceDescriptor>, Option<String>)> {
    let Some(page) = res.get("resources").and_then(Value::as_array) else {
        return Ok((Vec::new(), None));
    };
    let mut out = Vec::new();
    for item in page {
        let uri = item
            .get("uri")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if uri.is_empty() {
            continue;
        }
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(&uri)
            .to_string();
        let description = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mime_type = item
            .get("mimeType")
            .or_else(|| item.get("mime_type"))
            .and_then(Value::as_str)
            .map(str::to_string);
        out.push(McpResourceDescriptor {
            uri,
            name,
            description,
            mime_type,
        });
    }
    let cursor = res
        .get("nextCursor")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok((out, cursor))
}

pub(super) fn parse_resource_read_result(res: &Value) -> Result<Vec<McpResourceContent>> {
    let Some(items) = res.get("contents").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in items {
        let uri = item
            .get("uri")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mime_type = item
            .get("mimeType")
            .or_else(|| item.get("mime_type"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let text = item.get("text").and_then(Value::as_str).map(str::to_string);
        let blob_base64 = item.get("blob").and_then(Value::as_str).map(str::to_string);
        out.push(McpResourceContent {
            uri,
            mime_type,
            text,
            blob_base64,
        });
    }
    Ok(out)
}

pub(super) fn parse_prompts_list_page(
    res: &Value,
) -> Result<(Vec<McpPromptDescriptor>, Option<String>)> {
    let Some(page) = res.get("prompts").and_then(Value::as_array) else {
        return Ok((Vec::new(), None));
    };
    let mut out = Vec::new();
    for item in page {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if name.is_empty() {
            continue;
        }
        let description = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mut arguments = Vec::new();
        if let Some(args) = item.get("arguments").and_then(Value::as_array) {
            for arg in args {
                let aname = arg
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if aname.is_empty() {
                    continue;
                }
                arguments.push(McpPromptArgument {
                    name: aname,
                    description: arg
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    required: arg
                        .get("required")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                });
            }
        }
        out.push(McpPromptDescriptor {
            name,
            description,
            arguments,
        });
    }
    let cursor = res
        .get("nextCursor")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok((out, cursor))
}

pub(super) fn parse_prompt_get_result(
    res: &Value,
) -> Result<(Option<String>, Vec<McpPromptMessage>)> {
    let description = res
        .get("description")
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut messages = Vec::new();
    if let Some(arr) = res.get("messages").and_then(Value::as_array) {
        for msg in arr {
            let role = msg
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("user")
                .to_string();
            let text = match msg.get("content") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Object(obj)) => obj
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| Value::Object(obj.clone()).to_string()),
                Some(Value::Array(items)) => items
                    .iter()
                    .filter_map(|it| it.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n"),
                Some(other) => other.to_string(),
                None => String::new(),
            };
            messages.push(McpPromptMessage { role, text });
        }
    }
    Ok((description, messages))
}
