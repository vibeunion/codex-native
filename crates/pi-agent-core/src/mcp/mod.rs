//! Pure-Rust Model Context Protocol (MCP) stdio & HTTP client and tool/resource/prompt proxy registry.

pub mod oauth;
pub use oauth::McpOAuthConfig;

use crate::tools::{Tool, ToolExecutionOutput, ToolRegistry};
use crate::types::ImageAttachment;
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use tokio::time::{timeout, Instant};

const MCP_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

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
}

impl McpServerConfig {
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
    Error(String),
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

struct TransportInner {
    reader: BufReader<Box<dyn AsyncRead + Unpin + Send>>,
    writer: Box<dyn AsyncWrite + Unpin + Send>,
    next_id: u64,
    _child: Option<Child>,
}

enum StdioRequestError {
    Transport(anyhow::Error),
    Protocol(anyhow::Error),
}

type SpawnedStdioTransport = (
    BufReader<Box<dyn AsyncRead + Unpin + Send>>,
    Box<dyn AsyncWrite + Unpin + Send>,
    Child,
);

fn spawn_stdio_process(
    config: &McpServerConfig,
    stderr_tail: Arc<std::sync::Mutex<String>>,
) -> Result<SpawnedStdioTransport> {
    if let Ok(mut guard) = stderr_tail.lock() {
        guard.clear();
    }
    let mut cmd = Command::new(&config.command);
    cmd.args(&config.args)
        .envs(&config.env)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(cwd) = config.cwd.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        cmd.current_dir(cwd);
    }
    for var in &config.env_vars {
        let key = var.trim();
        if !key.is_empty() && !config.env.contains_key(key) {
            if let Ok(val) = std::env::var(key) {
                cmd.env(key, val);
            }
        }
    }

    let mut child = cmd.spawn().with_context(|| {
        format!(
            "Failed to spawn MCP server '{}' ({} {})",
            config.name,
            config.command,
            config.args.join(" ")
        )
    })?;

    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow::anyhow!("MCP child stdin unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("MCP child stdout unavailable"))?;
    if let Some(mut stderr) = child.stderr.take() {
        tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            loop {
                match stderr.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let chunk = String::from_utf8_lossy(&buf[..n]);
                        if let Ok(mut guard) = stderr_tail.lock() {
                            guard.push_str(&chunk);
                            const MAX_TAIL: usize = 4096;
                            if guard.len() > MAX_TAIL {
                                let mut start = guard.len() - MAX_TAIL;
                                while start < guard.len() && !guard.is_char_boundary(start) {
                                    start += 1;
                                }
                                *guard = guard[start..].to_string();
                            }
                        }
                    }
                }
            }
        });
    }

    Ok((BufReader::new(Box::new(stdout)), Box::new(stdin), child))
}

fn format_stderr_tail(stderr_tail: &Arc<std::sync::Mutex<String>>) -> String {
    let tail = stderr_tail
        .lock()
        .map(|g| g.trim().to_string())
        .unwrap_or_default();
    if tail.is_empty() {
        String::new()
    } else {
        format!(" | stderr: {tail}")
    }
}

async fn dispatch_mcp_server_message(
    server_id: &str,
    msg: &Value,
    wait_budget: Duration,
    callbacks: &McpClientCallbacks,
) -> Option<Value> {
    let method = msg.get("method").and_then(Value::as_str)?;
    let req_id = msg.get("id").filter(|v| !v.is_null()).cloned();

    if req_id.is_none() {
        let kind = match method {
            "notifications/tools/list_changed" => Some(McpListChangedKind::Tools),
            "notifications/resources/list_changed" => Some(McpListChangedKind::Resources),
            "notifications/prompts/list_changed" => Some(McpListChangedKind::Prompts),
            _ => None,
        };
        if let (Some(kind), Some(tx)) = (kind, callbacks.change_tx.as_ref()) {
            let _ = tx
                .send(McpChangeNotification {
                    server_id: server_id.to_string(),
                    kind,
                })
                .await;
        }
        return None;
    }

    let req_id = req_id?;
    let req_params = msg.get("params").cloned().unwrap_or(Value::Null);
    match method {
        "elicitation/create" => {
            let message = req_params
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("MCP server requests input")
                .to_string();
            let requested_schema = req_params
                .get("requestedSchema")
                .cloned()
                .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
            let response = if let Some(tx) = callbacks.elicitation_tx.as_ref() {
                let (resp_tx, resp_rx) = tokio::sync::oneshot::channel();
                let req = McpElicitationRequest {
                    id: req_id.clone(),
                    server_id: server_id.to_string(),
                    message,
                    requested_schema,
                    responder: resp_tx,
                };
                if tx.send(req).await.is_ok() {
                    match timeout(wait_budget, resp_rx).await {
                        Ok(Ok(r)) => r,
                        _ => McpElicitationResponse::cancel(),
                    }
                } else {
                    McpElicitationResponse::decline()
                }
            } else {
                McpElicitationResponse::decline()
            };
            Some(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": response,
            }))
        }
        "sampling/createMessage" => {
            let parsed_msgs: Vec<McpSamplingMessage> = req_params
                .get("messages")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|m| {
                            let role = m.get("role").and_then(Value::as_str)?.to_string();
                            let content_val = m.get("content")?;
                            let text = content_val
                                .as_str()
                                .map(str::to_string)
                                .or_else(|| {
                                    content_val
                                        .get("text")
                                        .and_then(Value::as_str)
                                        .map(str::to_string)
                                })
                                .unwrap_or_else(|| content_val.to_string());
                            Some(McpSamplingMessage { role, content: text })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let system_prompt = req_params
                .get("systemPrompt")
                .and_then(Value::as_str)
                .map(str::to_string);
            let max_tokens = req_params
                .get("maxTokens")
                .and_then(Value::as_u64)
                .map(|v| v as u32);

            let reply = if let Some(tx) = callbacks.sampling_tx.as_ref() {
                let (resp_tx, resp_rx) = tokio::sync::oneshot::channel();
                let req = McpSamplingRequest {
                    id: req_id.clone(),
                    server_id: server_id.to_string(),
                    messages: parsed_msgs,
                    system_prompt,
                    max_tokens,
                    responder: resp_tx,
                };
                if tx.send(req).await.is_ok() {
                    match timeout(wait_budget, resp_rx).await {
                        Ok(Ok(r)) => r,
                        _ => McpSamplingResponse {
                            approved: false,
                            model: String::new(),
                            content: String::new(),
                            stop_reason: None,
                        },
                    }
                } else {
                    McpSamplingResponse {
                        approved: false,
                        model: String::new(),
                        content: String::new(),
                        stop_reason: None,
                    }
                }
            } else {
                McpSamplingResponse {
                    approved: false,
                    model: String::new(),
                    content: String::new(),
                    stop_reason: None,
                }
            };
            if reply.approved {
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": {
                        "role": "assistant",
                        "content": { "type": "text", "text": reply.content },
                        "model": reply.model,
                        "stopReason": reply.stop_reason.unwrap_or_else(|| "endTurn".into()),
                    }
                }))
            } else {
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": { "code": -32001, "message": "User declined MCP sampling/createMessage request" }
                }))
            }
        }
        other => Some(json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": { "code": -32601, "message": format!("Unsupported client method: {other}") },
        })),
    }
}

async fn send_stdio_request_locked(
    inner: &mut TransportInner,
    stderr_tail: &Arc<std::sync::Mutex<String>>,
    server_id: &str,
    callbacks: &McpClientCallbacks,
    method: &str,
    params: Value,
    req_timeout: Duration,
) -> std::result::Result<Value, StdioRequestError> {
    let id = inner.next_id;
    inner.next_id += 1;

    let payload = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    let line = format!("{payload}\n");
    if let Err(err) = inner.writer.write_all(line.as_bytes()).await {
        return Err(StdioRequestError::Transport(anyhow::anyhow!(
            "Failed to send MCP request '{method}': {err:#}{}",
            format_stderr_tail(stderr_tail)
        )));
    }
    if let Err(err) = inner.writer.flush().await {
        return Err(StdioRequestError::Transport(anyhow::anyhow!(
            "Failed to flush MCP request '{method}': {err:#}{}",
            format_stderr_tail(stderr_tail)
        )));
    }

    let deadline = Instant::now() + req_timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(StdioRequestError::Protocol(anyhow::anyhow!(
                "MCP request '{method}' timed out{}",
                format_stderr_tail(stderr_tail)
            )));
        }
        let mut raw = String::new();
        let read_res = match timeout(remaining, inner.reader.read_line(&mut raw)).await {
            Ok(res) => res,
            Err(_) => {
                return Err(StdioRequestError::Protocol(anyhow::anyhow!(
                    "MCP request '{method}' timed out{}",
                    format_stderr_tail(stderr_tail)
                )));
            }
        };
        let n = match read_res {
            Ok(n) => n,
            Err(err) => {
                return Err(StdioRequestError::Transport(anyhow::anyhow!(
                    "MCP server stdout read error during '{method}': {err:#}{}",
                    format_stderr_tail(stderr_tail)
                )));
            }
        };
        if n == 0 {
            return Err(StdioRequestError::Transport(anyhow::anyhow!(
                "MCP server closed stdout unexpectedly during '{method}'{}",
                format_stderr_tail(stderr_tail)
            )));
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        // Handle server-initiated MCP requests (`elicitation/create`, `sampling/createMessage`)
        // and server notifications (`notifications/*/list_changed`) arriving mid-call.
        if msg.get("method").is_some() {
            if let Some(reply_payload) =
                dispatch_mcp_server_message(server_id, &msg, remaining, callbacks).await
            {
                let reply_line = format!("{reply_payload}\n");
                let _ = inner.writer.write_all(reply_line.as_bytes()).await;
                let _ = inner.writer.flush().await;
            }
            continue;
        }
        if msg.get("id").and_then(Value::as_u64) == Some(id) {
            if let Some(error) = msg.get("error") {
                let text = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown MCP error");
                return Err(StdioRequestError::Protocol(anyhow::anyhow!(
                    "MCP '{method}' returned error: {text}"
                )));
            }
            return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

pub struct McpStdioClient {
    inner: Mutex<TransportInner>,
    startup_timeout: Duration,
    tool_timeout: Duration,
    stderr_tail: Arc<std::sync::Mutex<String>>,
    config: Option<McpServerConfig>,
    server_id: String,
    callbacks: McpClientCallbacks,
    exited: AtomicBool,
}

impl McpStdioClient {
    pub async fn spawn(config: &McpServerConfig) -> Result<Self> {
        Self::spawn_with_callbacks(config, McpClientCallbacks::default()).await
    }

    pub async fn spawn_with_elicitation(
        config: &McpServerConfig,
        elicitation_tx: Option<tokio::sync::mpsc::Sender<McpElicitationRequest>>,
    ) -> Result<Self> {
        Self::spawn_with_callbacks(
            config,
            McpClientCallbacks {
                elicitation_tx,
                ..Default::default()
            },
        )
        .await
    }

    pub async fn spawn_with_callbacks(
        config: &McpServerConfig,
        callbacks: McpClientCallbacks,
    ) -> Result<Self> {
        let stderr_tail = Arc::new(std::sync::Mutex::new(String::new()));
        let (reader, writer, child) = spawn_stdio_process(config, stderr_tail.clone())?;

        let startup_timeout = Duration::from_secs(
            config
                .startup_timeout_sec
                .unwrap_or(MCP_REQUEST_TIMEOUT.as_secs())
                .clamp(1, 300),
        );
        let tool_timeout = Duration::from_secs(
            config
                .tool_timeout_sec
                .unwrap_or(MCP_REQUEST_TIMEOUT.as_secs())
                .clamp(1, 3600),
        );

        let client = Self {
            inner: Mutex::new(TransportInner {
                reader,
                writer,
                next_id: 1,
                _child: Some(child),
            }),
            startup_timeout,
            tool_timeout,
            stderr_tail,
            config: Some(config.clone()),
            server_id: config.id.clone(),
            callbacks,
            exited: AtomicBool::new(false),
        };
        client.initialize().await?;
        Ok(client)
    }

    pub async fn from_streams_and_init(
        reader: Box<dyn AsyncRead + Unpin + Send>,
        writer: Box<dyn AsyncWrite + Unpin + Send>,
    ) -> Result<Self> {
        let client = Self {
            inner: Mutex::new(TransportInner {
                reader: BufReader::new(reader),
                writer,
                next_id: 1,
                _child: None,
            }),
            startup_timeout: MCP_REQUEST_TIMEOUT,
            tool_timeout: MCP_REQUEST_TIMEOUT,
            stderr_tail: Arc::new(std::sync::Mutex::new(String::new())),
            config: None,
            server_id: "stdio-test".into(),
            callbacks: McpClientCallbacks::default(),
            exited: AtomicBool::new(false),
        };
        client.initialize().await?;
        Ok(client)
    }

    fn format_stderr_suffix(&self) -> String {
        format_stderr_tail(&self.stderr_tail)
    }

    /// Non-blocking check returning true when the underlying stdio child process has exited.
    pub fn is_child_exited(&self) -> bool {
        if self.exited.load(Ordering::Relaxed) {
            return true;
        }
        if let Ok(mut inner) = self.inner.try_lock() {
            if let Some(child) = inner._child.as_mut() {
                if let Ok(Some(_)) = child.try_wait() {
                    self.exited.store(true, Ordering::Relaxed);
                    return true;
                }
            }
        }
        false
    }

    async fn reconnect_locked(&self, inner: &mut TransportInner) -> Result<()> {
        let Some(cfg) = &self.config else {
            bail!("MCP stdio client cannot reconnect without launch config");
        };
        let (reader, writer, child) = spawn_stdio_process(cfg, self.stderr_tail.clone())?;
        inner.reader = reader;
        inner.writer = writer;
        inner._child = Some(child);
        inner.next_id = 1;

        if let Err(err) = send_stdio_request_locked(
            inner,
            &self.stderr_tail,
            &self.server_id,
            &self.callbacks,
            "initialize",
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": { "elicitation": {}, "sampling": {} },
                "clientInfo": {
                    "name": "codex-native",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
            self.startup_timeout,
        )
        .await
        {
            let err = match err {
                StdioRequestError::Transport(e) | StdioRequestError::Protocol(e) => e,
            };
            tokio::time::sleep(Duration::from_millis(25)).await;
            self.exited.store(true, Ordering::Relaxed);
            bail!("MCP initialize handshake failed: {err:#}{}", self.format_stderr_suffix());
        }

        let notify_line = format!(
            "{}\n",
            json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized",
                "params": {},
            })
        );
        inner.writer.write_all(notify_line.as_bytes()).await?;
        inner.writer.flush().await?;
        self.exited.store(false, Ordering::Relaxed);
        Ok(())
    }

    async fn initialize(&self) -> Result<()> {
        if let Err(err) = self
            .request_with_timeout(
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "elicitation": {}, "sampling": {} },
                    "clientInfo": {
                        "name": "codex-native",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }),
                self.startup_timeout,
            )
            .await
        {
            // Give stderr reader a tiny slice to flush trailing lines on early crash.
            tokio::time::sleep(Duration::from_millis(25)).await;
            let suffix = self.format_stderr_suffix();
            bail!("MCP initialize handshake failed: {err:#}{suffix}");
        }

        self.notify("notifications/initialized", json!({})).await?;
        Ok(())
    }

    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        let mut inner = self.inner.lock().await;
        let payload = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let line = format!("{payload}\n");
        inner.writer.write_all(line.as_bytes()).await?;
        inner.writer.flush().await?;
        Ok(())
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        self.request_with_timeout(method, params, self.tool_timeout)
            .await
    }

    async fn request_with_timeout(
        &self,
        method: &str,
        params: Value,
        req_timeout: Duration,
    ) -> Result<Value> {
        let mut inner = self.inner.lock().await;
        let child_dead = self.exited.load(Ordering::Relaxed)
            || inner
                ._child
                .as_mut()
                .and_then(|c| c.try_wait().ok().flatten())
                .is_some();
        if child_dead {
            self.exited.store(true, Ordering::Relaxed);
            if method != "initialize" && self.config.is_some() {
                self.reconnect_locked(&mut inner).await?;
            }
        }

        match send_stdio_request_locked(
            &mut inner,
            &self.stderr_tail,
            &self.server_id,
            &self.callbacks,
            method,
            params.clone(),
            req_timeout,
        )
        .await
        {
            Ok(res) => Ok(res),
            Err(StdioRequestError::Protocol(err)) => Err(err),
            Err(StdioRequestError::Transport(first_err)) => {
                self.exited.store(true, Ordering::Relaxed);
                if method != "initialize" && self.config.is_some() {
                    if let Err(reconnect_err) = self.reconnect_locked(&mut inner).await {
                        bail!("{first_err:#} | reconnect failed: {reconnect_err:#}");
                    }
                    match send_stdio_request_locked(
                        &mut inner,
                        &self.stderr_tail,
                        &self.server_id,
                        &self.callbacks,
                        method,
                        params,
                        req_timeout,
                    )
                    .await
                    {
                        Ok(res) => return Ok(res),
                        Err(StdioRequestError::Transport(err)) => {
                            self.exited.store(true, Ordering::Relaxed);
                            return Err(err);
                        }
                        Err(StdioRequestError::Protocol(err)) => return Err(err),
                    }
                }
                Err(first_err)
            }
        }
    }

    pub async fn list_tools(&self) -> Result<Vec<McpToolDescriptor>> {
        let mut all_tools = Vec::new();
        let mut cursor: Option<String> = None;

        loop {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("tools/list", params).await?;
            let (mut page_tools, next_cursor) = parse_tools_list_page(&res)?;
            all_tools.append(&mut page_tools);
            cursor = next_cursor;
            if cursor.is_none() {
                break;
            }
        }

        Ok(all_tools)
    }

    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<ToolExecutionOutput> {
        let res = self
            .request(
                "tools/call",
                json!({
                    "name": name,
                    "arguments": if arguments.is_null() { json!({}) } else { arguments },
                }),
            )
            .await?;
        parse_tool_call_result(name, &res)
    }

    pub async fn list_resources(&self) -> Result<Vec<McpResourceDescriptor>> {
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("resources/list", params).await?;
            let (mut page, next_cursor) = parse_resources_list_page(&res)?;
            all.append(&mut page);
            cursor = next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        Ok(all)
    }

    pub async fn read_resource(&self, uri: &str) -> Result<Vec<McpResourceContent>> {
        let res = self
            .request("resources/read", json!({ "uri": uri }))
            .await?;
        parse_resource_read_result(&res)
    }

    pub async fn list_prompts(&self) -> Result<Vec<McpPromptDescriptor>> {
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("prompts/list", params).await?;
            let (mut page, next_cursor) = parse_prompts_list_page(&res)?;
            all.append(&mut page);
            cursor = next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        Ok(all)
    }

    pub async fn get_prompt(
        &self,
        name: &str,
        arguments: HashMap<String, String>,
    ) -> Result<(Option<String>, Vec<McpPromptMessage>)> {
        let res = self
            .request(
                "prompts/get",
                json!({
                    "name": name,
                    "arguments": arguments,
                }),
            )
            .await?;
        parse_prompt_get_result(&res)
    }
}

fn parse_tools_list_page(res: &Value) -> Result<(Vec<McpToolDescriptor>, Option<String>)> {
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

fn parse_tool_call_result(name: &str, res: &Value) -> Result<ToolExecutionOutput> {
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

pub fn parse_jsonrpc_http_or_sse_body(raw_body: &str, expected_id: u64, method: &str) -> Result<Value> {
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

async fn build_http_auth_headers(config: &McpServerConfig, url: &str) -> HashMap<String, String> {
    let mut headers = config.headers.clone();
    let has_auth = headers
        .keys()
        .any(|k| k.eq_ignore_ascii_case("authorization"));
    if !has_auth {
        if let Some(oauth_cfg) = &config.oauth {
            if let Ok(Some(tok)) =
                oauth::refresh_mcp_oauth_token_if_needed(&config.id, url, oauth_cfg).await
            {
                headers.insert(
                    "Authorization".to_string(),
                    format!("{} {}", tok.token_type, tok.access_token),
                );
            }
        }
    }
    headers
}

pub struct McpHttpClient {
    http: reqwest::Client,
    url: String,
    server_id: String,
    headers: HashMap<String, String>,
    startup_timeout: Duration,
    tool_timeout: Duration,
    session_id: Mutex<Option<String>>,
    next_id: Mutex<u64>,
    callbacks: McpClientCallbacks,
}

impl McpHttpClient {
    pub async fn connect(config: &McpServerConfig) -> Result<Self> {
        Self::connect_with_callbacks(config, McpClientCallbacks::default()).await
    }

    pub async fn connect_with_callbacks(
        config: &McpServerConfig,
        callbacks: McpClientCallbacks,
    ) -> Result<Self> {
        let url = config.url.trim().to_string();
        anyhow::ensure!(!url.is_empty(), "MCP HTTP URL must not be empty");
        let startup_timeout = Duration::from_secs(
            config
                .startup_timeout_sec
                .unwrap_or(MCP_REQUEST_TIMEOUT.as_secs())
                .clamp(1, 300),
        );
        let tool_timeout = Duration::from_secs(
            config
                .tool_timeout_sec
                .unwrap_or(MCP_REQUEST_TIMEOUT.as_secs())
                .clamp(1, 3600),
        );
        let http = reqwest::Client::builder().timeout(tool_timeout).build()?;
        let headers = build_http_auth_headers(config, &url).await;

        let client = Self {
            http,
            url,
            server_id: config.id.clone(),
            headers,
            startup_timeout,
            tool_timeout,
            session_id: Mutex::new(None),
            next_id: Mutex::new(1),
            callbacks,
        };
        client.initialize().await?;
        Ok(client)
    }

    async fn initialize(&self) -> Result<()> {
        let _ = self
            .request_with_timeout(
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "elicitation": {}, "sampling": {} },
                    "clientInfo": {
                        "name": "codex-native",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }),
                Some(self.startup_timeout),
            )
            .await
            .context("MCP HTTP initialize handshake failed")?;
        let _ = self.notify("notifications/initialized", json!({})).await;
        Ok(())
    }

    async fn post_jsonrpc_value(&self, payload: &Value) {
        let mut req = self
            .http
            .post(&self.url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");
        for (k, v) in &self.headers {
            req = req.header(k.as_str(), v.as_str());
        }
        if let Some(sid) = self.session_id.lock().await.as_ref() {
            req = req.header("Mcp-Session-Id", sid.as_str());
        }
        let _ = req.json(payload).send().await;
    }

    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        let payload = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let mut req = self
            .http
            .post(&self.url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");
        for (k, v) in &self.headers {
            req = req.header(k.as_str(), v.as_str());
        }
        if let Some(sid) = self.session_id.lock().await.as_ref() {
            req = req.header("Mcp-Session-Id", sid.as_str());
        }
        let _ = req.json(&payload).send().await;
        Ok(())
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        self.request_with_timeout(method, params, None).await
    }

    async fn request_with_timeout(
        &self,
        method: &str,
        params: Value,
        override_timeout: Option<Duration>,
    ) -> Result<Value> {
        let id = {
            let mut guard = self.next_id.lock().await;
            let cur = *guard;
            *guard += 1;
            cur
        };
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let mut req = self
            .http
            .post(&self.url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");
        if let Some(t) = override_timeout {
            req = req.timeout(t);
        }
        for (k, v) in &self.headers {
            req = req.header(k.as_str(), v.as_str());
        }
        if let Some(sid) = self.session_id.lock().await.as_ref() {
            req = req.header("Mcp-Session-Id", sid.as_str());
        }
        let resp = req
            .json(&payload)
            .send()
            .await
            .with_context(|| format!("MCP HTTP request '{method}' failed"))?;
        if let Some(sid) = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            *self.session_id.lock().await = Some(sid.to_string());
        }
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            bail!(
                "MCP HTTP '{method}' returned 401 Unauthorized: OAuth authentication required ({})",
                body.chars().take(160).collect::<String>()
            );
        }
        if !status.is_success() {
            bail!(
                "MCP HTTP '{method}' returned {status}: {}",
                body.chars().take(240).collect::<String>()
            );
        }
        if !body.trim_start().starts_with('{') && body.contains("data:") {
            for line in body.lines() {
                if let Some(data) = line.trim().strip_prefix("data:") {
                    let data = data.trim();
                    if data.is_empty() || data == "[DONE]" {
                        continue;
                    }
                    if let Ok(msg) = serde_json::from_str::<Value>(data) {
                        if msg.get("method").is_some() {
                            if let Some(reply) = dispatch_mcp_server_message(
                                &self.server_id,
                                &msg,
                                self.tool_timeout,
                                &self.callbacks,
                            )
                            .await
                            {
                                self.post_jsonrpc_value(&reply).await;
                            }
                        }
                    }
                }
            }
        }
        parse_jsonrpc_http_or_sse_body(&body, id, method)
    }

    pub async fn list_tools(&self) -> Result<Vec<McpToolDescriptor>> {
        let mut all_tools = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("tools/list", params).await?;
            let (mut page_tools, next_cursor) = parse_tools_list_page(&res)?;
            all_tools.append(&mut page_tools);
            cursor = next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        Ok(all_tools)
    }

    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<ToolExecutionOutput> {
        let res = self
            .request(
                "tools/call",
                json!({
                    "name": name,
                    "arguments": if arguments.is_null() { json!({}) } else { arguments },
                }),
            )
            .await?;
        parse_tool_call_result(name, &res)
    }

    pub async fn list_resources(&self) -> Result<Vec<McpResourceDescriptor>> {
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("resources/list", params).await?;
            let (mut page, next_cursor) = parse_resources_list_page(&res)?;
            all.append(&mut page);
            cursor = next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        Ok(all)
    }

    pub async fn read_resource(&self, uri: &str) -> Result<Vec<McpResourceContent>> {
        let res = self
            .request("resources/read", json!({ "uri": uri }))
            .await?;
        parse_resource_read_result(&res)
    }

    pub async fn list_prompts(&self) -> Result<Vec<McpPromptDescriptor>> {
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("prompts/list", params).await?;
            let (mut page, next_cursor) = parse_prompts_list_page(&res)?;
            all.append(&mut page);
            cursor = next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        Ok(all)
    }

    pub async fn get_prompt(
        &self,
        name: &str,
        arguments: HashMap<String, String>,
    ) -> Result<(Option<String>, Vec<McpPromptMessage>)> {
        let res = self
            .request(
                "prompts/get",
                json!({
                    "name": name,
                    "arguments": arguments,
                }),
            )
            .await?;
        parse_prompt_get_result(&res)
    }
}

type SsePendingMap = Arc<Mutex<HashMap<u64, tokio::sync::oneshot::Sender<Result<Value>>>>>;

pub struct McpSseClient {
    http_post: reqwest::Client,
    post_url: String,
    headers: HashMap<String, String>,
    startup_timeout: Duration,
    tool_timeout: Duration,
    next_id: Mutex<u64>,
    pending: SsePendingMap,
    stream_alive: Arc<AtomicBool>,
    reader_task: tokio::task::JoinHandle<()>,
}

impl Drop for McpSseClient {
    fn drop(&mut self) {
        self.reader_task.abort();
    }
}

impl McpSseClient {
    pub async fn connect(config: &McpServerConfig) -> Result<Self> {
        Self::connect_with_callbacks(config, McpClientCallbacks::default()).await
    }

    pub async fn connect_with_callbacks(
        config: &McpServerConfig,
        callbacks: McpClientCallbacks,
    ) -> Result<Self> {
        let sse_url = config.url.trim().to_string();
        anyhow::ensure!(!sse_url.is_empty(), "MCP SSE URL must not be empty");
        let startup_timeout = Duration::from_secs(
            config
                .startup_timeout_sec
                .unwrap_or(MCP_REQUEST_TIMEOUT.as_secs())
                .clamp(1, 300),
        );
        let tool_timeout = Duration::from_secs(
            config
                .tool_timeout_sec
                .unwrap_or(MCP_REQUEST_TIMEOUT.as_secs())
                .clamp(1, 3600),
        );
        // Never set an overall request timeout on the long-lived SSE stream client.
        let sse_http = reqwest::Client::builder()
            .connect_timeout(startup_timeout)
            .build()?;
        let http_post = reqwest::Client::builder().timeout(tool_timeout).build()?;
        let headers = build_http_auth_headers(config, &sse_url).await;

        let mut req = sse_http
            .get(&sse_url)
            .header("Accept", "text/event-stream")
            .header("Cache-Control", "no-cache");
        for (k, v) in &headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let resp = timeout(startup_timeout, req.send())
            .await
            .context("MCP SSE connection timed out")?
            .with_context(|| format!("Failed to open MCP SSE stream at '{sse_url}'"))?;
        let status = resp.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            let body = resp.text().await.unwrap_or_default();
            bail!(
                "MCP SSE returned 401 Unauthorized: OAuth authentication required ({})",
                body.chars().take(160).collect::<String>()
            );
        }
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            bail!(
                "MCP SSE returned HTTP {status}: {}",
                body.chars().take(240).collect::<String>()
            );
        }

        let pending: SsePendingMap = Arc::new(Mutex::new(HashMap::new()));
        let stream_alive = Arc::new(AtomicBool::new(true));
        let (endpoint_tx, endpoint_rx) = tokio::sync::oneshot::channel::<Result<String>>();
        let post_url_shared: Arc<tokio::sync::RwLock<Option<String>>> =
            Arc::new(tokio::sync::RwLock::new(None));

        let base_url = url::Url::parse(&sse_url)
            .with_context(|| format!("Invalid MCP SSE URL '{sse_url}'"))?;
        let pending_bg = pending.clone();
        let alive_bg = stream_alive.clone();
        let post_url_bg = post_url_shared.clone();
        let http_post_bg = http_post.clone();
        let headers_bg = headers.clone();
        let server_id_bg = config.id.clone();
        let callbacks_bg = callbacks;
        let mut byte_stream = resp.bytes_stream();

        let reader_task = tokio::spawn(async move {
            let mut endpoint_tx = Some(endpoint_tx);
            let mut raw_bytes: Vec<u8> = Vec::new();
            let mut text_buf = String::new();

            enum FrameAction {
                Response(u64, Result<Value>),
                ServerMsg(Value),
            }

            let dispatch_frame = |frame: &str,
                                  base_url: &url::Url,
                                  endpoint_tx: &mut Option<tokio::sync::oneshot::Sender<Result<String>>>| {
                let mut event_name = String::new();
                let mut data_lines = Vec::new();
                for line in frame.lines() {
                    if line.starts_with(':') || line.trim().is_empty() {
                        continue;
                    }
                    if let Some(ev) = line.strip_prefix("event:") {
                        event_name = ev.trim().to_string();
                    } else if let Some(d) = line.strip_prefix("data:") {
                        data_lines.push(d.strip_prefix(' ').unwrap_or(d).to_string());
                    }
                }
                let data = data_lines.join("\n").trim().to_string();
                if data.is_empty() || data == "[DONE]" {
                    return None::<FrameAction>;
                }
                let is_endpoint_event = event_name.eq_ignore_ascii_case("endpoint")
                    || (endpoint_tx.is_some() && !data.starts_with('{'));
                if is_endpoint_event {
                    if let Some(tx) = endpoint_tx.take() {
                        let resolved = base_url
                            .join(&data)
                            .map(|u| u.to_string())
                            .with_context(|| format!("Invalid SSE endpoint '{data}'"));
                        let _ = tx.send(resolved);
                    }
                    return None;
                }
                if let Ok(msg) = serde_json::from_str::<Value>(&data) {
                    if msg.get("method").is_some() {
                        return Some(FrameAction::ServerMsg(msg));
                    }
                    if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                        let res = if let Some(err) = msg.get("error") {
                            let text = err
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("unknown MCP error");
                            Err(anyhow::anyhow!("MCP SSE returned error: {text}"))
                        } else {
                            Ok(msg.get("result").cloned().unwrap_or(Value::Null))
                        };
                        return Some(FrameAction::Response(id, res));
                    }
                }
                None
            };

            while let Some(chunk_res) = byte_stream.next().await {
                match chunk_res {
                    Ok(chunk) => {
                        raw_bytes.extend_from_slice(&chunk);
                        if let Ok(valid) = std::str::from_utf8(&raw_bytes) {
                            text_buf.push_str(&valid.replace("\r\n", "\n").replace('\r', "\n"));
                            raw_bytes.clear();
                        } else {
                            // Flush valid prefix, keep trailing partial UTF-8 bytes
                            let valid_up_to = match std::str::from_utf8(&raw_bytes) {
                                Ok(_) => raw_bytes.len(),
                                Err(e) => e.valid_up_to(),
                            };
                            if valid_up_to > 0 {
                                let valid = String::from_utf8_lossy(&raw_bytes[..valid_up_to]);
                                text_buf.push_str(&valid.replace("\r\n", "\n").replace('\r', "\n"));
                                raw_bytes.drain(..valid_up_to);
                            }
                        }

                        while let Some(pos) = text_buf.find("\n\n") {
                            let frame = text_buf[..pos].to_string();
                            text_buf.drain(..pos + 2);
                            match dispatch_frame(&frame, &base_url, &mut endpoint_tx) {
                                Some(FrameAction::Response(id, res)) => {
                                    if let Some(tx) = pending_bg.lock().await.remove(&id) {
                                        let _ = tx.send(res);
                                    }
                                }
                                Some(FrameAction::ServerMsg(msg)) => {
                                    let srv_id = server_id_bg.clone();
                                    let cb = callbacks_bg.clone();
                                    let post_url_lock = post_url_bg.clone();
                                    let http_p = http_post_bg.clone();
                                    let hdrs = headers_bg.clone();
                                    tokio::spawn(async move {
                                        if let Some(reply) = dispatch_mcp_server_message(
                                            &srv_id,
                                            &msg,
                                            tool_timeout,
                                            &cb,
                                        )
                                        .await
                                        {
                                            if let Some(url_str) =
                                                post_url_lock.read().await.as_deref()
                                            {
                                                let mut req = http_p
                                                    .post(url_str)
                                                    .header("Content-Type", "application/json")
                                                    .header("Accept", "application/json, text/event-stream");
                                                for (k, v) in &hdrs {
                                                    req = req.header(k.as_str(), v.as_str());
                                                }
                                                let _ = req.json(&reply).send().await;
                                            }
                                        }
                                    });
                                }
                                None => {}
                            }
                        }
                    }
                    Err(err) => {
                        if let Some(tx) = endpoint_tx.take() {
                            let _ = tx.send(Err(anyhow::anyhow!("MCP SSE stream error: {err:#}")));
                        }
                        break;
                    }
                }
            }

            alive_bg.store(false, Ordering::Relaxed);
            if let Some(tx) = endpoint_tx.take() {
                let _ = tx.send(Err(anyhow::anyhow!(
                    "MCP SSE stream closed before sending endpoint event"
                )));
            }
            let mut guard = pending_bg.lock().await;
            for (_, tx) in guard.drain() {
                let _ = tx.send(Err(anyhow::anyhow!("MCP SSE stream closed unexpectedly")));
            }
        });

        let post_url = match timeout(startup_timeout, endpoint_rx).await {
            Ok(Ok(Ok(u))) => u,
            Ok(Ok(Err(e))) => {
                reader_task.abort();
                return Err(e);
            }
            Ok(Err(_)) => {
                reader_task.abort();
                bail!("MCP SSE endpoint channel closed unexpectedly");
            }
            Err(_) => {
                reader_task.abort();
                bail!("Timed out waiting for MCP SSE 'endpoint' event");
            }
        };
        *post_url_shared.write().await = Some(post_url.clone());

        let client = Self {
            http_post,
            post_url,
            headers,
            startup_timeout,
            tool_timeout,
            next_id: Mutex::new(1),
            pending,
            stream_alive,
            reader_task,
        };
        client.initialize().await?;
        Ok(client)
    }

    async fn initialize(&self) -> Result<()> {
        let _ = self
            .request_with_timeout(
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "elicitation": {}, "sampling": {} },
                    "clientInfo": {
                        "name": "codex-native",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }),
                self.startup_timeout,
            )
            .await
            .context("MCP SSE initialize handshake failed")?;
        let _ = self.notify("notifications/initialized", json!({})).await;
        Ok(())
    }

    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        let payload = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let mut req = self
            .http_post
            .post(&self.post_url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");
        for (k, v) in &self.headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let _ = req.json(&payload).send().await;
        Ok(())
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        self.request_with_timeout(method, params, self.tool_timeout)
            .await
    }

    async fn request_with_timeout(
        &self,
        method: &str,
        params: Value,
        req_timeout: Duration,
    ) -> Result<Value> {
        if !self.stream_alive.load(Ordering::Relaxed) {
            bail!("MCP SSE stream is closed");
        }
        let id = {
            let mut guard = self.next_id.lock().await;
            let cur = *guard;
            *guard += 1;
            cur
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.pending.lock().await.insert(id, tx);

        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let mut req = self
            .http_post
            .post(&self.post_url)
            .timeout(req_timeout)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");
        for (k, v) in &self.headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let resp = match req.json(&payload).send().await {
            Ok(resp) => resp,
            Err(err) => {
                self.pending.lock().await.remove(&id);
                return Err(err).with_context(|| format!("MCP SSE POST '{method}' failed"));
            }
        };
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            self.pending.lock().await.remove(&id);
            bail!(
                "MCP SSE '{method}' returned 401 Unauthorized: OAuth authentication required ({})",
                body.chars().take(160).collect::<String>()
            );
        }
        if !status.is_success() {
            self.pending.lock().await.remove(&id);
            bail!(
                "MCP SSE '{method}' returned {status}: {}",
                body.chars().take(240).collect::<String>()
            );
        }
        if !body.trim().is_empty() && (body.trim_start().starts_with('{') || body.contains("data:"))
        {
            self.pending.lock().await.remove(&id);
            return parse_jsonrpc_http_or_sse_body(&body, id, method);
        }

        match timeout(req_timeout, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => {
                self.pending.lock().await.remove(&id);
                bail!("MCP SSE response channel closed for '{method}'")
            }
            Err(_) => {
                self.pending.lock().await.remove(&id);
                bail!("MCP SSE request '{method}' timed out")
            }
        }
    }

    pub async fn list_tools(&self) -> Result<Vec<McpToolDescriptor>> {
        let mut all_tools = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("tools/list", params).await?;
            let (mut page_tools, next_cursor) = parse_tools_list_page(&res)?;
            all_tools.append(&mut page_tools);
            cursor = next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        Ok(all_tools)
    }

    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<ToolExecutionOutput> {
        let res = self
            .request(
                "tools/call",
                json!({
                    "name": name,
                    "arguments": if arguments.is_null() { json!({}) } else { arguments },
                }),
            )
            .await?;
        parse_tool_call_result(name, &res)
    }

    pub async fn list_resources(&self) -> Result<Vec<McpResourceDescriptor>> {
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("resources/list", params).await?;
            let (mut page, next_cursor) = parse_resources_list_page(&res)?;
            all.append(&mut page);
            cursor = next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        Ok(all)
    }

    pub async fn read_resource(&self, uri: &str) -> Result<Vec<McpResourceContent>> {
        let res = self
            .request("resources/read", json!({ "uri": uri }))
            .await?;
        parse_resource_read_result(&res)
    }

    pub async fn list_prompts(&self) -> Result<Vec<McpPromptDescriptor>> {
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("prompts/list", params).await?;
            let (mut page, next_cursor) = parse_prompts_list_page(&res)?;
            all.append(&mut page);
            cursor = next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        Ok(all)
    }

    pub async fn get_prompt(
        &self,
        name: &str,
        arguments: HashMap<String, String>,
    ) -> Result<(Option<String>, Vec<McpPromptMessage>)> {
        let res = self
            .request(
                "prompts/get",
                json!({
                    "name": name,
                    "arguments": arguments,
                }),
            )
            .await?;
        parse_prompt_get_result(&res)
    }
}

fn parse_resources_list_page(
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

fn parse_resource_read_result(res: &Value) -> Result<Vec<McpResourceContent>> {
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

fn parse_prompts_list_page(res: &Value) -> Result<(Vec<McpPromptDescriptor>, Option<String>)> {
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

fn parse_prompt_get_result(res: &Value) -> Result<(Option<String>, Vec<McpPromptMessage>)> {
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

#[derive(Clone)]
pub enum McpClientHandle {
    Stdio(Arc<McpStdioClient>),
    Http(Arc<McpHttpClient>),
    Sse(Arc<McpSseClient>),
}

impl McpClientHandle {
    pub async fn list_tools(&self) -> Result<Vec<McpToolDescriptor>> {
        match self {
            Self::Stdio(c) => c.list_tools().await,
            Self::Http(c) => c.list_tools().await,
            Self::Sse(c) => c.list_tools().await,
        }
    }

    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<ToolExecutionOutput> {
        match self {
            Self::Stdio(c) => c.call_tool(name, arguments).await,
            Self::Http(c) => c.call_tool(name, arguments).await,
            Self::Sse(c) => c.call_tool(name, arguments).await,
        }
    }

    pub async fn list_resources(&self) -> Result<Vec<McpResourceDescriptor>> {
        match self {
            Self::Stdio(c) => c.list_resources().await,
            Self::Http(c) => c.list_resources().await,
            Self::Sse(c) => c.list_resources().await,
        }
    }

    pub async fn read_resource(&self, uri: &str) -> Result<Vec<McpResourceContent>> {
        match self {
            Self::Stdio(c) => c.read_resource(uri).await,
            Self::Http(c) => c.read_resource(uri).await,
            Self::Sse(c) => c.read_resource(uri).await,
        }
    }

    pub async fn list_prompts(&self) -> Result<Vec<McpPromptDescriptor>> {
        match self {
            Self::Stdio(c) => c.list_prompts().await,
            Self::Http(c) => c.list_prompts().await,
            Self::Sse(c) => c.list_prompts().await,
        }
    }

    pub async fn get_prompt(
        &self,
        name: &str,
        arguments: HashMap<String, String>,
    ) -> Result<(Option<String>, Vec<McpPromptMessage>)> {
        match self {
            Self::Stdio(c) => c.get_prompt(name, arguments).await,
            Self::Http(c) => c.get_prompt(name, arguments).await,
            Self::Sse(c) => c.get_prompt(name, arguments).await,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpDiscoveryResult {
    pub servers: Vec<McpServerConfig>,
    pub skipped_private: Vec<(String, String)>,
}

pub fn is_private_codex_host_mcp(name: &str, cfg: &McpServerConfig) -> bool {
    let lower_name = name.trim().to_ascii_lowercase();
    if matches!(lower_name.as_str(), "node_repl" | "codex_app") {
        return true;
    }
    let cmd = cfg.command.to_ascii_lowercase();
    if cmd.contains("/applications/chatgpt.app")
        || cmd.contains("cua_node/bin/node_repl")
        || cmd.contains("launch_codex_app_tools_mcp")
    {
        return true;
    }
    cfg.env_vars.iter().any(|v| {
        matches!(
            v.trim(),
            "BROWSER_USE_ACCESS_PIPE_PATH"
                | "CODEX_APP_TOOLS_PIPE_PATH"
                | "CODEX_ELECTRON_RESOURCES_PATH"
        )
    })
}

pub fn discover_codex_mcp_servers(codex_home: &std::path::Path) -> Vec<McpServerConfig> {
    let config_path = codex_home.join("config.toml");
    let Ok(raw) = std::fs::read_to_string(&config_path) else {
        return Vec::new();
    };
    parse_codex_mcp_toml(&raw)
}

pub fn parse_codex_mcp_toml(raw_toml: &str) -> Vec<McpServerConfig> {
    parse_codex_mcp_toml_with_report(raw_toml).servers
}

pub fn parse_codex_mcp_toml_with_report(raw_toml: &str) -> McpDiscoveryResult {
    let Ok(doc) = toml::from_str::<toml::Value>(raw_toml) else {
        return McpDiscoveryResult::default();
    };
    let Some(table) = doc.get("mcp_servers").and_then(|v| v.as_table()) else {
        return McpDiscoveryResult::default();
    };

    let string_array = |cfg: &toml::map::Map<String, toml::Value>, key: &str| -> Vec<String> {
        cfg.get(key)
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };

    let mut result = McpDiscoveryResult::default();
    for (name, val) in table {
        let Some(cfg) = val.as_table() else {
            continue;
        };
        let enabled = cfg.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
        let url = cfg
            .get("url")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let command = cfg
            .get("command")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        if url.is_empty() && command.is_empty() {
            continue;
        }
        let declared_transport = cfg
            .get("transport")
            .or_else(|| cfg.get("type"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let transport = if matches!(declared_transport.as_str(), "sse" | "legacy_sse") {
            McpTransport::Sse
        } else if !url.is_empty() {
            McpTransport::StreamableHttp
        } else {
            McpTransport::Stdio
        };
        let args = string_array(cfg, "args");
        let mut env = HashMap::new();
        if let Some(env_tbl) = cfg.get("env").and_then(|v| v.as_table()) {
            for (k, v) in env_tbl {
                if let Some(s) = v.as_str() {
                    env.insert(k.clone(), s.to_string());
                }
            }
        }
        let mut headers = HashMap::new();
        for header_key in ["http_headers", "headers"] {
            if let Some(hdr_tbl) = cfg.get(header_key).and_then(|v| v.as_table()) {
                for (k, v) in hdr_tbl {
                    if let Some(s) = v.as_str() {
                        headers.insert(k.clone(), s.to_string());
                    }
                }
            }
        }
        if let Some(env_var) = cfg.get("bearer_token_env_var").and_then(|v| v.as_str()) {
            if let Ok(token) = std::env::var(env_var.trim()) {
                if !token.trim().is_empty() {
                    headers.insert("Authorization".into(), format!("Bearer {}", token.trim()));
                }
            }
        }
        let disabled_tools = string_array(cfg, "disabled_tools");
        let enabled_tools = string_array(cfg, "enabled_tools");
        let env_vars = string_array(cfg, "env_vars");
        let cwd = cfg
            .get("cwd")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let startup_timeout_sec = cfg
            .get("startup_timeout_sec")
            .and_then(|v| v.as_integer())
            .and_then(|n| u64::try_from(n).ok());
        let tool_timeout_sec = cfg
            .get("tool_timeout_sec")
            .and_then(|v| v.as_integer())
            .and_then(|n| u64::try_from(n).ok());
        let default_tools_approval_mode = cfg
            .get("default_tools_approval_mode")
            .and_then(|v| v.as_str())
            .and_then(McpToolApprovalMode::parse);
        let mut tool_approval_modes = HashMap::new();
        if let Some(tools_tbl) = cfg.get("tools").and_then(|v| v.as_table()) {
            for (tname, tval) in tools_tbl {
                if let Some(mode) = tval
                    .get("approval_mode")
                    .and_then(|v| v.as_str())
                    .and_then(McpToolApprovalMode::parse)
                {
                    tool_approval_modes.insert(tname.clone(), mode);
                }
            }
        }

        let server = McpServerConfig {
            id: format!("codex-{name}"),
            name: name.clone(),
            command,
            args,
            env,
            enabled,
            transport,
            url,
            headers,
            disabled_tools,
            enabled_tools,
            cwd,
            env_vars,
            startup_timeout_sec,
            tool_timeout_sec,
            oauth: None,
            source: Some("codex_config".into()),
            default_tools_approval_mode,
            tool_approval_modes,
            secret_env_bindings: HashMap::new(),
        };

        if is_private_codex_host_mcp(name, &server) {
            result.skipped_private.push((
                name.clone(),
                "Requires private ChatGPT.app host runtime".into(),
            ));
            continue;
        }
        result.servers.push(server);
    }
    result.servers.sort_by(|a, b| a.name.cmp(&b.name));
    result
}

pub fn parse_mcp_json(
    raw_json: &str,
    base_dir: Option<&Path>,
    source_tag: &str,
) -> McpDiscoveryResult {
    let Ok(doc) = serde_json::from_str::<Value>(raw_json) else {
        return McpDiscoveryResult::default();
    };
    let Some(servers_obj) = doc.get("mcpServers").and_then(Value::as_object) else {
        return McpDiscoveryResult::default();
    };

    let expand_plugin_root = |raw: &str| -> String {
        let Some(base) = base_dir else {
            return raw.to_string();
        };
        let root_str = base.to_string_lossy();
        raw.replace("${CLAUDE_PLUGIN_ROOT}", root_str.as_ref())
            .replace("${CODEX_PLUGIN_ROOT}", root_str.as_ref())
    };
    let resolve_plugin_path = |raw: &str| -> String {
        let expanded = expand_plugin_root(raw);
        let Some(base) = base_dir else {
            return expanded;
        };
        let trimmed = expanded.trim();
        let is_explicit_rel = trimmed.starts_with("./")
            || trimmed.starts_with("../")
            || trimmed.starts_with(".\\")
            || trimmed.starts_with("..\\");
        if is_explicit_rel {
            return base.join(trimmed).display().to_string();
        }
        let p = Path::new(trimmed);
        if p.is_relative()
            && !trimmed.is_empty()
            && !trimmed.contains("://")
            && base.join(p).exists()
        {
            return base.join(p).display().to_string();
        }
        expanded
    };

    let json_string_array = |obj: &serde_json::Map<String, Value>, key: &str| -> Vec<String> {
        obj.get(key)
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };

    let mut result = McpDiscoveryResult::default();
    for (name, val) in servers_obj {
        let Some(cfg) = val.as_object() else {
            continue;
        };
        let enabled = cfg.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let url = cfg
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let raw_command = cfg
            .get("command")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let command = resolve_plugin_path(raw_command);
        if url.is_empty() && command.is_empty() {
            continue;
        }
        let declared_type = cfg
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let transport = if matches!(declared_type.as_str(), "sse" | "legacy_sse") {
            McpTransport::Sse
        } else if !url.is_empty() || matches!(declared_type.as_str(), "http" | "streamable_http") {
            McpTransport::StreamableHttp
        } else {
            McpTransport::Stdio
        };
        let args: Vec<String> = json_string_array(cfg, "args")
            .into_iter()
            .map(|arg| resolve_plugin_path(&arg))
            .collect();
        let mut env = HashMap::new();
        if let Some(env_tbl) = cfg.get("env").and_then(Value::as_object) {
            for (k, v) in env_tbl {
                if let Some(s) = v.as_str() {
                    env.insert(k.clone(), expand_plugin_root(s));
                }
            }
        }
        let mut headers = HashMap::new();
        for header_key in ["http_headers", "headers"] {
            if let Some(hdr_tbl) = cfg.get(header_key).and_then(Value::as_object) {
                for (k, v) in hdr_tbl {
                    if let Some(s) = v.as_str() {
                        headers.insert(k.clone(), s.to_string());
                    }
                }
            }
        }
        let cwd = cfg
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw_cwd| {
                let expanded = expand_plugin_root(raw_cwd);
                let p = PathBuf::from(&expanded);
                if p.is_relative() {
                    if let Some(base) = base_dir {
                        return base.join(p).display().to_string();
                    }
                }
                expanded
            });

        let oauth = cfg
            .get("oauth")
            .and_then(Value::as_object)
            .and_then(|o| {
                let client_id = o
                    .get("client_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())?
                    .to_string();
                let scopes = o
                    .get("scopes")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                Some(McpOAuthConfig {
                    client_id,
                    client_secret: o
                        .get("client_secret")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    callback_port: o
                        .get("callback_port")
                        .and_then(Value::as_u64)
                        .and_then(|p| u16::try_from(p).ok()),
                    callback_url: o
                        .get("callback_url")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    authorization_url: o
                        .get("authorization_url")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    token_url: o
                        .get("token_url")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    scopes,
                })
            });

        let id_prefix = if source_tag.starts_with("codex_plugin:") {
            source_tag.replace(':', "-")
        } else if source_tag == "workspace_mcp_json" {
            "ws".to_string()
        } else {
            "codex".to_string()
        };

        let default_tools_approval_mode = cfg
            .get("default_tools_approval_mode")
            .and_then(Value::as_str)
            .and_then(McpToolApprovalMode::parse);
        let mut tool_approval_modes = HashMap::new();
        if let Some(tools_obj) = cfg.get("tools").and_then(Value::as_object) {
            for (tname, tval) in tools_obj {
                if let Some(mode) = tval
                    .get("approval_mode")
                    .and_then(Value::as_str)
                    .and_then(McpToolApprovalMode::parse)
                {
                    tool_approval_modes.insert(tname.clone(), mode);
                }
            }
        }

        let server = McpServerConfig {
            id: format!("{id_prefix}-{name}"),
            name: name.clone(),
            command,
            args,
            env,
            enabled,
            transport,
            url,
            headers,
            disabled_tools: json_string_array(cfg, "disabled_tools"),
            enabled_tools: json_string_array(cfg, "enabled_tools"),
            cwd,
            env_vars: json_string_array(cfg, "env_vars"),
            startup_timeout_sec: cfg.get("startup_timeout_sec").and_then(Value::as_u64),
            tool_timeout_sec: cfg.get("tool_timeout_sec").and_then(Value::as_u64),
            oauth,
            source: Some(source_tag.to_string()),
            default_tools_approval_mode,
            tool_approval_modes,
            secret_env_bindings: HashMap::new(),
        };

        if is_private_codex_host_mcp(name, &server) {
            result.skipped_private.push((
                name.clone(),
                "Requires private ChatGPT.app host runtime".into(),
            ));
            continue;
        }
        result.servers.push(server);
    }
    result.servers.sort_by(|a, b| a.name.cmp(&b.name));
    result
}

pub fn discover_all_mcp_servers(
    workspace_dir: &Path,
    codex_home: Option<&Path>,
) -> McpDiscoveryResult {
    let mut by_name: HashMap<String, McpServerConfig> = HashMap::new();
    let mut skipped_private: Vec<(String, String)> = Vec::new();
    let mut seen_skipped: HashSet<String> = HashSet::new();

    let mut merge_report = |report: McpDiscoveryResult| {
        for (name, reason) in report.skipped_private {
            if seen_skipped.insert(name.clone()) {
                skipped_private.push((name, reason));
            }
        }
        for srv in report.servers {
            by_name.insert(srv.name.clone(), srv);
        }
    };

    if let Some(home) = codex_home {
        if let Ok(raw) = std::fs::read_to_string(home.join("config.toml")) {
            merge_report(parse_codex_mcp_toml_with_report(&raw));
        }
    }
    if let Ok(raw) = std::fs::read_to_string(workspace_dir.join(".codex").join("config.toml")) {
        let mut rep = parse_codex_mcp_toml_with_report(&raw);
        for srv in &mut rep.servers {
            srv.source = Some("workspace_codex_config".into());
        }
        merge_report(rep);
    }
    if let Ok(raw) = std::fs::read_to_string(workspace_dir.join(".mcp.json")) {
        merge_report(parse_mcp_json(&raw, Some(workspace_dir), "workspace_mcp_json"));
    }

    let mut servers: Vec<McpServerConfig> = by_name.into_values().collect();
    servers.sort_by(|a, b| a.name.cmp(&b.name));
    McpDiscoveryResult {
        servers,
        skipped_private,
    }
}

pub fn sanitize_mcp_tool_name(server_id: &str, tool_name: &str) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                    ch
                } else {
                    '_'
                }
            })
            .collect()
    };
    format!("mcp__{}__{}", clean(server_id), clean(tool_name))
}

pub struct McpToolProxy {
    exposed_name: String,
    remote_name: String,
    description: String,
    input_schema: Value,
    client: McpClientHandle,
}

impl McpToolProxy {
    pub fn new(
        server_id: &str,
        server_name: &str,
        descriptor: McpToolDescriptor,
        client: Arc<McpStdioClient>,
    ) -> Self {
        Self::with_handle(
            server_id,
            server_name,
            descriptor,
            McpClientHandle::Stdio(client),
        )
    }

    pub fn with_handle(
        server_id: &str,
        server_name: &str,
        descriptor: McpToolDescriptor,
        client: McpClientHandle,
    ) -> Self {
        let exposed_name = sanitize_mcp_tool_name(server_id, &descriptor.name);
        let desc = if descriptor.description.trim().is_empty() {
            format!("[MCP: {server_name}] {}", descriptor.name)
        } else {
            format!("[MCP: {server_name}] {}", descriptor.description)
        };
        Self {
            exposed_name,
            remote_name: descriptor.name,
            description: desc,
            input_schema: descriptor.input_schema,
            client,
        }
    }
}

#[async_trait]
impl Tool for McpToolProxy {
    fn name(&self) -> &str {
        &self.exposed_name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters_schema(&self) -> Value {
        self.input_schema.clone()
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        Ok(self.execute_rich(arguments).await?.text)
    }

    async fn execute_rich(&self, arguments: Value) -> Result<ToolExecutionOutput> {
        self.client.call_tool(&self.remote_name, arguments).await
    }
}

#[derive(Default)]
struct McpServerEntry {
    server_name: String,
    status: McpServerStatus,
    client: Option<McpClientHandle>,
    proxies: Vec<Arc<dyn Tool>>,
    default_approval: Option<McpToolApprovalMode>,
    tool_approvals: HashMap<String, McpToolApprovalMode>,
    enabled_tools: Vec<String>,
    disabled_tools: Vec<String>,
}

#[derive(Default)]
pub struct McpManager {
    servers: RwLock<HashMap<String, McpServerEntry>>,
    elicitation_tx: std::sync::Mutex<Option<tokio::sync::mpsc::Sender<McpElicitationRequest>>>,
    sampling_tx: std::sync::Mutex<Option<tokio::sync::mpsc::Sender<McpSamplingRequest>>>,
    change_tx: std::sync::Mutex<Option<tokio::sync::mpsc::Sender<McpChangeNotification>>>,
}

impl McpManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_elicitation_sender(&self, tx: tokio::sync::mpsc::Sender<McpElicitationRequest>) {
        *self.elicitation_tx.lock().unwrap() = Some(tx);
    }

    pub fn set_sampling_sender(&self, tx: tokio::sync::mpsc::Sender<McpSamplingRequest>) {
        *self.sampling_tx.lock().unwrap() = Some(tx);
    }

    pub fn set_change_sender(&self, tx: tokio::sync::mpsc::Sender<McpChangeNotification>) {
        *self.change_tx.lock().unwrap() = Some(tx);
    }

    fn current_callbacks(&self) -> McpClientCallbacks {
        McpClientCallbacks {
            elicitation_tx: self.elicitation_tx.lock().unwrap().clone(),
            sampling_tx: self.sampling_tx.lock().unwrap().clone(),
            change_tx: self.change_tx.lock().unwrap().clone(),
        }
    }

    pub fn status(&self, server_id: &str) -> McpServerStatus {
        let guard = self.servers.read().unwrap();
        let Some(entry) = guard.get(server_id) else {
            return McpServerStatus::Disconnected;
        };
        if matches!(entry.status, McpServerStatus::Connected { .. }) {
            if let Some(McpClientHandle::Stdio(ref client)) = entry.client {
                if client.is_child_exited() {
                    return McpServerStatus::Error(
                        "MCP child process exited (will auto-reconnect on next call)".into(),
                    );
                }
            }
        }
        entry.status.clone()
    }

    pub fn tool_approval_mode(&self, exposed_tool_name: &str) -> Option<McpToolApprovalMode> {
        let guard = self.servers.read().unwrap();
        for (server_id, entry) in guard.iter() {
            if let Some(&mode) = entry.tool_approvals.get(exposed_tool_name) {
                return Some(mode);
            }
            let prefix = format!(
                "mcp__{}__",
                server_id
                    .chars()
                    .map(|ch| if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' { ch } else { '_' })
                    .collect::<String>()
            );
            if exposed_tool_name.starts_with(&prefix) {
                if let Some(default_mode) = entry.default_approval {
                    return Some(default_mode);
                }
            }
        }
        None
    }

    pub async fn connect_server(&self, config: McpServerConfig) -> Result<Vec<McpToolDescriptor>> {
        {
            let mut guard = self.servers.write().unwrap();
            guard.insert(
                config.id.clone(),
                McpServerEntry {
                    server_name: config.name.clone(),
                    status: McpServerStatus::Connecting,
                    client: None,
                    proxies: Vec::new(),
                    default_approval: config.default_tools_approval_mode,
                    tool_approvals: HashMap::new(),
                    enabled_tools: config.enabled_tools.clone(),
                    disabled_tools: config.disabled_tools.clone(),
                },
            );
        }

        let callbacks = self.current_callbacks();
        let client_res = match config.transport {
            McpTransport::Stdio => McpStdioClient::spawn_with_callbacks(&config, callbacks.clone())
                .await
                .map(|c| McpClientHandle::Stdio(Arc::new(c))),
            McpTransport::Sse => McpSseClient::connect_with_callbacks(&config, callbacks.clone())
                .await
                .map(|c| McpClientHandle::Sse(Arc::new(c))),
            McpTransport::StreamableHttp => match McpHttpClient::connect_with_callbacks(&config, callbacks.clone()).await {
                Ok(c) => Ok(McpClientHandle::Http(Arc::new(c))),
                Err(http_err) => {
                    let msg = format!("{http_err:#}");
                    let should_fallback_sse = !msg.contains("401")
                        && (msg.contains("404")
                            || msg.contains("405")
                            || msg.contains("406")
                            || msg.contains("501"));
                    if should_fallback_sse {
                        match McpSseClient::connect_with_callbacks(&config, callbacks).await {
                            Ok(sse_client) => Ok(McpClientHandle::Sse(Arc::new(sse_client))),
                            Err(sse_err) => Err(anyhow::anyhow!(
                                "{http_err:#} | legacy SSE fallback failed: {sse_err:#}"
                            )),
                        }
                    } else {
                        Err(http_err)
                    }
                }
            },
        };

        let client = match client_res {
            Ok(client) => client,
            Err(err) => {
                let msg = format!("{err:#}");
                self.servers.write().unwrap().insert(
                    config.id.clone(),
                    McpServerEntry {
                        server_name: config.name.clone(),
                        status: McpServerStatus::Error(msg),
                        client: None,
                        proxies: Vec::new(),
                        default_approval: config.default_tools_approval_mode,
                        tool_approvals: HashMap::new(),
                        enabled_tools: config.enabled_tools.clone(),
                        disabled_tools: config.disabled_tools.clone(),
                    },
                );
                return Err(err);
            }
        };

        let tools = match client.list_tools().await {
            Ok(tools) => tools,
            Err(err) => {
                let msg = format!("{err:#}");
                self.servers.write().unwrap().insert(
                    config.id.clone(),
                    McpServerEntry {
                        server_name: config.name.clone(),
                        status: McpServerStatus::Error(msg),
                        client: None,
                        proxies: Vec::new(),
                        default_approval: config.default_tools_approval_mode,
                        tool_approvals: HashMap::new(),
                        enabled_tools: config.enabled_tools.clone(),
                        disabled_tools: config.disabled_tools.clone(),
                    },
                );
                return Err(err);
            }
        };

        let resources = client.list_resources().await.unwrap_or_default();
        let prompts = client.list_prompts().await.unwrap_or_default();

        let proxies: Vec<Arc<dyn Tool>> = tools
            .iter()
            .filter(|desc| {
                let allowed_by_whitelist = config.enabled_tools.is_empty()
                    || config.enabled_tools.iter().any(|e| e == &desc.name);
                let blocked = config.disabled_tools.iter().any(|d| d == &desc.name);
                allowed_by_whitelist && !blocked
            })
            .cloned()
            .map(|desc| {
                Arc::new(McpToolProxy::with_handle(
                    &config.id,
                    &config.name,
                    desc,
                    client.clone(),
                )) as Arc<dyn Tool>
            })
            .collect();

        let mut tool_approvals = HashMap::new();
        for (raw_tool, mode) in &config.tool_approval_modes {
            let exposed = sanitize_mcp_tool_name(&config.id, raw_tool);
            tool_approvals.insert(exposed, *mode);
        }

        self.servers.write().unwrap().insert(
            config.id,
            McpServerEntry {
                server_name: config.name,
                status: McpServerStatus::Connected {
                    tool_count: tools.len(),
                    tools: tools.clone(),
                    resources,
                    prompts,
                },
                client: Some(client),
                proxies,
                default_approval: config.default_tools_approval_mode,
                tool_approvals,
                enabled_tools: config.enabled_tools,
                disabled_tools: config.disabled_tools,
            },
        );

        Ok(tools)
    }

    pub async fn refresh_server_catalog(&self, server_id: &str) -> Result<usize> {
        let (client, server_name, enabled_tools, disabled_tools) = {
            let guard = self.servers.read().unwrap();
            let entry = guard
                .get(server_id)
                .with_context(|| format!("MCP server '{server_id}' not registered"))?;
            let client = entry
                .client
                .clone()
                .with_context(|| format!("MCP server '{server_id}' has no active client"))?;
            (
                client,
                entry.server_name.clone(),
                entry.enabled_tools.clone(),
                entry.disabled_tools.clone(),
            )
        };
        let tools = client.list_tools().await?;
        let resources = client.list_resources().await.unwrap_or_default();
        let prompts = client.list_prompts().await.unwrap_or_default();
        let proxies: Vec<Arc<dyn Tool>> = tools
            .iter()
            .filter(|desc| {
                let allowed_by_whitelist =
                    enabled_tools.is_empty() || enabled_tools.iter().any(|e| e == &desc.name);
                let blocked = disabled_tools.iter().any(|d| d == &desc.name);
                allowed_by_whitelist && !blocked
            })
            .cloned()
            .map(|desc| {
                Arc::new(McpToolProxy::with_handle(
                    server_id,
                    &server_name,
                    desc,
                    client.clone(),
                )) as Arc<dyn Tool>
            })
            .collect();
        let count = tools.len();
        if let Some(entry) = self.servers.write().unwrap().get_mut(server_id) {
            entry.proxies = proxies;
            entry.status = McpServerStatus::Connected {
                tool_count: count,
                tools,
                resources,
                prompts,
            };
        }
        Ok(count)
    }

    pub fn disconnect_server(&self, server_id: &str) {
        self.servers.write().unwrap().remove(server_id);
    }

    fn find_client(&self, server_name_or_id: &str) -> Option<McpClientHandle> {
        let guard = self.servers.read().unwrap();
        if let Some(entry) = guard.get(server_name_or_id) {
            return entry.client.clone();
        }
        guard
            .values()
            .find(|e| e.server_name == server_name_or_id)
            .and_then(|e| e.client.clone())
    }

    pub async fn call_server_tool(
        &self,
        server_name_or_id: &str,
        tool_name: &str,
        arguments: Value,
    ) -> Result<ToolExecutionOutput> {
        let client = self.find_client(server_name_or_id).ok_or_else(|| {
            anyhow::anyhow!("MCP server '{server_name_or_id}' is not connected")
        })?;
        client.call_tool(tool_name, arguments).await
    }

    pub fn stderr_logs(&self, server_id: &str) -> String {
        let guard = self.servers.read().unwrap();
        let Some(entry) = guard.get(server_id) else {
            return String::new();
        };
        match &entry.client {
            Some(McpClientHandle::Stdio(client)) => client.format_stderr_suffix(),
            _ => String::new(),
        }
    }

    pub fn all_resources(&self) -> Vec<(String, String, McpResourceDescriptor)> {
        let guard = self.servers.read().unwrap();
        let mut out = Vec::new();
        for (id, entry) in guard.iter() {
            if let McpServerStatus::Connected { resources, .. } = &entry.status {
                for r in resources {
                    out.push((id.clone(), entry.server_name.clone(), r.clone()));
                }
            }
        }
        out
    }

    pub fn all_prompts(&self) -> Vec<(String, String, McpPromptDescriptor)> {
        let guard = self.servers.read().unwrap();
        let mut out = Vec::new();
        for (id, entry) in guard.iter() {
            if let McpServerStatus::Connected { prompts, .. } = &entry.status {
                for p in prompts {
                    out.push((id.clone(), entry.server_name.clone(), p.clone()));
                }
            }
        }
        out
    }

    pub async fn read_resource(
        &self,
        server_name_or_id: &str,
        uri: &str,
    ) -> Result<Vec<McpResourceContent>> {
        let client = self.find_client(server_name_or_id).ok_or_else(|| {
            anyhow::anyhow!("MCP server '{server_name_or_id}' is not connected")
        })?;
        client.read_resource(uri).await
    }

    pub async fn get_prompt(
        &self,
        server_name_or_id: &str,
        name: &str,
        arguments: HashMap<String, String>,
    ) -> Result<(Option<String>, Vec<McpPromptMessage>)> {
        let client = self.find_client(server_name_or_id).ok_or_else(|| {
            anyhow::anyhow!("MCP server '{server_name_or_id}' is not connected")
        })?;
        client.get_prompt(name, arguments).await
    }

    pub fn register_tools_into(&self, registry: &mut ToolRegistry) {
        let _ = self.register_tools_into_with_deferred(registry, None);
    }

    pub fn server_summaries(&self) -> Vec<(String, String, usize, bool)> {
        let guard = self.servers.read().unwrap();
        let mut out: Vec<(String, String, usize, bool)> = guard
            .iter()
            .map(|(id, entry)| {
                let connected = matches!(entry.status, McpServerStatus::Connected { .. });
                (
                    id.clone(),
                    entry.server_name.clone(),
                    entry.proxies.len(),
                    connected,
                )
            })
            .collect();
        out.sort_by(|a, b| a.1.cmp(&b.1));
        out
    }

    pub fn deferred_stats_preview(&self, deferred_threshold: Option<usize>) -> McpDeferredStats {
        let guard = self.servers.read().unwrap();
        let mut total_mcp_tools = 0usize;
        let mut estimated_tokens_saved = 0usize;
        for entry in guard.values() {
            for tool in &entry.proxies {
                total_mcp_tools += 1;
                let schema_len = serde_json::to_string(&tool.parameters_schema())
                    .map(|s| s.len())
                    .unwrap_or(0);
                estimated_tokens_saved +=
                    (schema_len + tool.description().len() + tool.name().len() + 40) / 4;
            }
        }
        let deferred = deferred_threshold
            .is_some_and(|threshold| total_mcp_tools > threshold);
        if deferred {
            McpDeferredStats {
                total_mcp_tools,
                deferred_tools: total_mcp_tools,
                deferred_active_set: None,
                estimated_tokens_saved,
            }
        } else {
            McpDeferredStats {
                total_mcp_tools,
                deferred_tools: 0,
                deferred_active_set: None,
                estimated_tokens_saved: 0,
            }
        }
    }

    pub fn register_tools_into_with_deferred(
        &self,
        registry: &mut ToolRegistry,
        deferred_threshold: Option<usize>,
    ) -> McpDeferredStats {
        let guard = self.servers.read().unwrap();
        let mut clients_by_id: HashMap<String, McpClientHandle> = HashMap::new();
        let mut resource_hints = Vec::new();
        let mut prompt_hints = Vec::new();
        let mut catalog: Vec<DeferredMcpToolEntry> = Vec::new();
        let mut estimated_tokens_saved = 0usize;

        for (id, entry) in guard.iter() {
            for tool in &entry.proxies {
                registry.register(tool.clone());
                let schema_json = tool.parameters_schema();
                let schema_len = serde_json::to_string(&schema_json)
                    .map(|s| s.len())
                    .unwrap_or(0);
                estimated_tokens_saved +=
                    (schema_len + tool.description().len() + tool.name().len() + 40) / 4;
                catalog.push(DeferredMcpToolEntry {
                    name: tool.name().to_string(),
                    server_name: entry.server_name.clone(),
                    description: tool.description().to_string(),
                    schema_json,
                });
            }
            if let Some(client) = &entry.client {
                clients_by_id.insert(id.clone(), client.clone());
                clients_by_id.insert(entry.server_name.clone(), client.clone());
            }
            if let McpServerStatus::Connected {
                resources, prompts, ..
            } = &entry.status
            {
                for r in resources.iter().take(12) {
                    resource_hints.push(format!("- {id}: {} ({})", r.uri, r.name));
                }
                for p in prompts.iter().take(12) {
                    prompt_hints.push(format!("- {id}: {} ({})", p.name, p.description));
                }
            }
        }

        if !resource_hints.is_empty() {
            registry.register(Arc::new(McpReadResourceTool {
                clients: clients_by_id.clone(),
                description: format!(
                    "Read a resource exposed by a connected MCP server. Available resources:\n{}",
                    resource_hints.join("\n")
                ),
            }));
        }
        if !prompt_hints.is_empty() {
            registry.register(Arc::new(McpGetPromptTool {
                clients: clients_by_id,
                description: format!(
                    "Retrieve a prompt template exposed by a connected MCP server. Available prompts:\n{}",
                    prompt_hints.join("\n")
                ),
            }));
        }

        let total_mcp_tools = catalog.len();
        let enable_deferred =
            deferred_threshold.is_some_and(|threshold| total_mcp_tools > threshold);
        if enable_deferred {
            let active_set: Arc<std::sync::Mutex<HashSet<String>>> =
                Arc::new(std::sync::Mutex::new(HashSet::new()));
            let mut server_names: Vec<String> = catalog
                .iter()
                .map(|c| c.server_name.clone())
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            server_names.sort();
            registry.register(Arc::new(McpSearchToolsTool {
                catalog,
                active_set: Arc::clone(&active_set),
                server_summary: server_names.join(", "),
            }));
            McpDeferredStats {
                total_mcp_tools,
                deferred_tools: total_mcp_tools,
                deferred_active_set: Some(active_set),
                estimated_tokens_saved,
            }
        } else {
            McpDeferredStats {
                total_mcp_tools,
                deferred_tools: 0,
                deferred_active_set: None,
                estimated_tokens_saved: 0,
            }
        }
    }
}

pub const DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD: usize = 16;

#[derive(Debug, Clone, Default)]
pub struct McpDeferredStats {
    pub total_mcp_tools: usize,
    pub deferred_tools: usize,
    pub deferred_active_set: Option<Arc<std::sync::Mutex<HashSet<String>>>>,
    pub estimated_tokens_saved: usize,
}

#[derive(Debug, Clone)]
struct DeferredMcpToolEntry {
    name: String,
    server_name: String,
    description: String,
    schema_json: Value,
}

struct McpSearchToolsTool {
    catalog: Vec<DeferredMcpToolEntry>,
    active_set: Arc<std::sync::Mutex<HashSet<String>>>,
    server_summary: String,
}

#[async_trait]
impl Tool for McpSearchToolsTool {
    fn name(&self) -> &str {
        "mcp_search_tools"
    }

    fn description(&self) -> &str {
        "Search and activate deferred MCP tools (`mcp__*`) on demand. Call this first when you need external MCP capabilities before invoking them."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": format!(
                        "Search keywords (e.g. 'github issue', 'postgres query') or '*' to browse available MCP tools across connected servers: [{}]",
                        self.server_summary
                    )
                },
                "activate": {
                    "type": "boolean",
                    "description": "When true (default), activates matched tools so their full JSON schemas are available on the next iteration."
                },
                "limit": {
                    "type": "integer",
                    "description": "Maximum number of matched tools to return/activate (default 12, max 30)."
                }
            },
            "required": ["query"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let raw_query = arguments
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("*")
            .trim();
        let activate = arguments
            .get("activate")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let limit = arguments
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(12)
            .clamp(1, 30) as usize;

        let terms: Vec<String> = if raw_query == "*" || raw_query.is_empty() {
            Vec::new()
        } else {
            raw_query
                .split_whitespace()
                .map(|t| t.to_ascii_lowercase())
                .filter(|t| !t.is_empty())
                .collect()
        };

        let mut scored: Vec<(usize, &DeferredMcpToolEntry)> = self
            .catalog
            .iter()
            .filter_map(|entry| {
                if terms.is_empty() {
                    return Some((1, entry));
                }
                let name_l = entry.name.to_ascii_lowercase();
                let srv_l = entry.server_name.to_ascii_lowercase();
                let desc_l = entry.description.to_ascii_lowercase();
                let mut score = 0usize;
                for term in &terms {
                    if name_l.contains(term) {
                        score += 4;
                    }
                    if srv_l.contains(term) {
                        score += 3;
                    }
                    if desc_l.contains(term) {
                        score += 1;
                    }
                }
                (score > 0).then_some((score, entry))
            })
            .collect();

        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
        scored.truncate(limit);

        if scored.is_empty() {
            return Ok(format!(
                "No deferred MCP tools matched '{raw_query}'. Connected servers: [{}]. Try query='*' to inspect available tools.",
                self.server_summary
            ));
        }

        let mut activated_names = Vec::new();
        if activate {
            let mut active = self.active_set.lock().unwrap();
            for (_, entry) in &scored {
                active.insert(entry.name.clone());
                activated_names.push(entry.name.clone());
            }
        }

        let matches_json: Vec<Value> = scored
            .iter()
            .map(|(_, entry)| {
                let required = entry
                    .schema_json
                    .get("required")
                    .cloned()
                    .unwrap_or_else(|| json!([]));
                let props = entry
                    .schema_json
                    .get("properties")
                    .and_then(Value::as_object)
                    .map(|m| m.keys().cloned().collect::<Vec<_>>())
                    .unwrap_or_default();
                json!({
                    "name": entry.name,
                    "server": entry.server_name,
                    "description": entry.description,
                    "properties": props,
                    "required": required,
                })
            })
            .collect();

        let status = if activate {
            format!(
                "Activated {} MCP tool(s) ({}) for your next turn. You can call them directly now.",
                activated_names.len(),
                activated_names.join(", ")
            )
        } else {
            format!("Found {} matching MCP tool(s) (preview only, not activated).", scored.len())
        };

        Ok(format!(
            "{status}\n\n{}",
            serde_json::to_string_pretty(&matches_json)?
        ))
    }
}

struct McpReadResourceTool {
    clients: HashMap<String, McpClientHandle>,
    description: String,
}

#[async_trait]
impl Tool for McpReadResourceTool {
    fn name(&self) -> &str {
        "mcp_read_resource"
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "server_id": { "type": "string", "description": "Connected MCP server id or name" },
                "uri": { "type": "string", "description": "Resource URI to read" }
            },
            "required": ["server_id", "uri"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let server_id = arguments
            .get("server_id")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("Missing required 'server_id'"))?;
        let uri = arguments
            .get("uri")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("Missing required 'uri'"))?;
        let client = self
            .clients
            .get(server_id)
            .ok_or_else(|| anyhow::anyhow!("MCP server '{server_id}' is not connected"))?;
        let contents = client.read_resource(uri).await?;
        let mut parts = Vec::new();
        for c in contents {
            if let Some(text) = c.text {
                parts.push(text);
            } else if let Some(blob) = c.blob_base64 {
                parts.push(format!(
                    "[Binary resource {} ({}, {} bytes base64)]",
                    c.uri,
                    c.mime_type.as_deref().unwrap_or("application/octet-stream"),
                    blob.len()
                ));
            }
        }
        Ok(parts.join("\n\n"))
    }
}

struct McpGetPromptTool {
    clients: HashMap<String, McpClientHandle>,
    description: String,
}

#[async_trait]
impl Tool for McpGetPromptTool {
    fn name(&self) -> &str {
        "mcp_get_prompt"
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "server_id": { "type": "string", "description": "Connected MCP server id or name" },
                "name": { "type": "string", "description": "Prompt template name" },
                "arguments": {
                    "type": "object",
                    "description": "Optional string key-value arguments for the prompt",
                    "additionalProperties": { "type": "string" }
                }
            },
            "required": ["server_id", "name"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let server_id = arguments
            .get("server_id")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("Missing required 'server_id'"))?;
        let name = arguments
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("Missing required 'name'"))?;
        let mut prompt_args = HashMap::new();
        if let Some(obj) = arguments.get("arguments").and_then(Value::as_object) {
            for (k, v) in obj {
                if let Some(s) = v.as_str() {
                    prompt_args.insert(k.clone(), s.to_string());
                } else {
                    prompt_args.insert(k.clone(), v.to_string());
                }
            }
        }
        let client = self
            .clients
            .get(server_id)
            .ok_or_else(|| anyhow::anyhow!("MCP server '{server_id}' is not connected"))?;
        let (desc, msgs) = client.get_prompt(name, prompt_args).await?;
        let mut out = String::new();
        if let Some(d) = desc {
            out.push_str(&format!("# {name}\n{d}\n\n"));
        }
        for m in msgs {
            out.push_str(&format!("[{}]\n{}\n\n", m.role, m.text));
        }
        Ok(out.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    #[tokio::test]
    async fn mcp_stdio_client_initializes_lists_and_calls_multimodal_tools() {
        let (client_read, server_write) = tokio::io::duplex(16 * 1024);
        let (server_read, client_write) = tokio::io::duplex(16 * 1024);

        let server = tokio::spawn(async move {
            let mut reader = BufReader::new(server_read);
            let mut writer = server_write;
            let mut line = String::new();
            while reader.read_line(&mut line).await.unwrap() > 0 {
                let req: Value = serde_json::from_str(line.trim()).unwrap();
                line.clear();
                let Some(id) = req.get("id").and_then(Value::as_u64) else {
                    continue;
                };
                let method = req["method"].as_str().unwrap();
                let resp = match method {
                    "initialize" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": "2024-11-05",
                            "capabilities": { "tools": {} },
                            "serverInfo": { "name": "mock-mcp", "version": "1.0" }
                        }
                    }),
                    "tools/list" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "tools": [{
                                "name": "browser_snapshot",
                                "description": "Capture accessibility snapshot",
                                "inputSchema": {
                                    "type": "object",
                                    "properties": { "url": { "type": "string" } }
                                }
                            }]
                        }
                    }),
                    "tools/call" => {
                        let tool_name = req["params"]["name"].as_str().unwrap();
                        if tool_name == "fail_tool" {
                            json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "isError": true,
                                    "content": [{ "type": "text", "text": "boom" }]
                                }
                            })
                        } else {
                            json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "content": [
                                        { "type": "text", "text": "snapshot ok" },
                                        { "type": "image", "mimeType": "image/png", "data": "AQID" }
                                    ]
                                }
                            })
                        }
                    }
                    _ => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                };
                writer
                    .write_all(format!("{resp}\n").as_bytes())
                    .await
                    .unwrap();
                writer.flush().await.unwrap();
            }
        });

        let client = Arc::new(
            McpStdioClient::from_streams_and_init(Box::new(client_read), Box::new(client_write))
                .await
                .unwrap(),
        );

        let tools = client.list_tools().await.unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "browser_snapshot");

        let proxy = McpToolProxy::new(
            "playwright",
            "Playwright MCP",
            tools[0].clone(),
            client.clone(),
        );
        assert_eq!(proxy.name(), "mcp__playwright__browser_snapshot");

        let mut registry = ToolRegistry::new();
        registry.register(Arc::new(proxy));
        let registered = registry.get("mcp__playwright__browser_snapshot").unwrap();
        let out = registered
            .execute_rich(json!({"url": "https://example.com"}))
            .await
            .unwrap();
        assert_eq!(out.text, "snapshot ok");
        assert_eq!(out.images.len(), 1);
        assert_eq!(out.images[0].data_base64, "AQID");

        assert!(client.call_tool("fail_tool", json!({})).await.is_err());
        drop(client);
        server.abort();
    }

    #[test]
    fn builtin_mcp_presets_include_playwright_and_chrome_devtools() {
        let presets = builtin_presets();
        assert!(presets.iter().any(|p| p.id == "playwright"));
        assert!(presets.iter().any(|p| p.id == "chrome-devtools"));
        assert!(presets.iter().any(|p| p.id == "midscene"));
        assert!(presets.iter().any(|p| p.id == "browser-use"));
    }

    #[test]
    fn parses_sse_jsonrpc_and_codex_mcp_toml() {
        let sse = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{\"tools\":[{\"name\":\"list_prs\"}]}}\n\n";
        let res = parse_jsonrpc_http_or_sse_body(sse, 7, "tools/list").unwrap();
        assert_eq!(res["tools"][0]["name"], "list_prs");

        let toml_src = r#"
[mcp_servers.github]
url = "https://api.githubcopilot.com/mcp/"
http_headers = { "X-Custom" = "1" }
disabled_tools = ["delete_repo"]

[mcp_servers.sqlite]
command = "uvx"
args = ["mcp-server-sqlite", "--db-path", "test.db"]
"#;
        let parsed = parse_codex_mcp_toml(toml_src);
        assert_eq!(parsed.len(), 2);
        let gh = parsed.iter().find(|s| s.name == "github").unwrap();
        assert_eq!(gh.transport, McpTransport::StreamableHttp);
        assert_eq!(gh.disabled_tools, vec!["delete_repo"]);
        let sq = parsed.iter().find(|s| s.name == "sqlite").unwrap();
        assert_eq!(sq.transport, McpTransport::Stdio);
        assert_eq!(sq.command, "uvx");
    }

    #[test]
    fn builtin_catalog_has_categorized_presets_and_parses_github_search() {
        let catalog = builtin_catalog();
        assert!(catalog.len() >= 16);
        let mut ids = std::collections::HashSet::new();
        for entry in &catalog {
            assert!(!entry.category.is_empty());
            assert!(!entry.config.id.is_empty());
            assert!(ids.insert(entry.config.id.clone()), "duplicate id {}", entry.config.id);
        }
        assert!(ids.contains("github"));
        assert!(ids.contains("postgres"));
        assert!(ids.contains("docker"));

        let raw = r#"{
            "items": [
                {
                    "name": "mcp-postgres",
                    "full_name": "acme/mcp-postgres",
                    "description": "Postgres MCP server",
                    "html_url": "https://github.com/acme/mcp-postgres",
                    "stargazers_count": 420
                }
            ]
        }"#;
        let results = parse_github_mcp_search_json(raw).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].config.id, "gh-acme-mcp-postgres");
        assert!(results[0].description.contains("420"));
    }

    #[test]
    fn parses_full_codex_mcp_fields_filters_private_and_merges_mcp_json() {
        let toml_src = r#"
[mcp_servers.node_repl]
command = "/Applications/ChatGPT.app/Contents/Resources/cua_node/bin/node_repl"
env_vars = ["BROWSER_USE_ACCESS_PIPE_PATH"]

[mcp_servers.svadmin-vibe]
command = "node"
args = ["/tmp/svadmin/index.js", "vibe", "mcp"]
cwd = "/tmp/svadmin"
env_vars = ["HOME", "PATH"]
enabled_tools = ["svadmin_vibe_search", "svadmin_vibe_inspect"]
disabled_tools = ["svadmin_vibe_inspect"]
startup_timeout_sec = 45
tool_timeout_sec = 120
"#;
        let report = parse_codex_mcp_toml_with_report(toml_src);
        assert_eq!(report.skipped_private.len(), 1);
        assert_eq!(report.skipped_private[0].0, "node_repl");
        assert_eq!(report.servers.len(), 1);
        let sv = &report.servers[0];
        assert_eq!(sv.name, "svadmin-vibe");
        assert_eq!(sv.cwd.as_deref(), Some("/tmp/svadmin"));
        assert_eq!(sv.env_vars, vec!["HOME", "PATH"]);
        assert_eq!(
            sv.enabled_tools,
            vec!["svadmin_vibe_search", "svadmin_vibe_inspect"]
        );
        assert_eq!(sv.disabled_tools, vec!["svadmin_vibe_inspect"]);
        assert_eq!(sv.startup_timeout_sec, Some(45));
        assert_eq!(sv.tool_timeout_sec, Some(120));

        let ws = tempfile::tempdir().unwrap();
        let codex_home = tempfile::tempdir().unwrap();
        std::fs::write(codex_home.path().join("config.toml"), toml_src).unwrap();
        std::fs::write(
            ws.path().join(".mcp.json"),
            r#"{
                "mcpServers": {
                    "github": {
                        "type": "http",
                        "url": "https://api.githubcopilot.com/mcp/",
                        "oauth": {
                            "client_id": "Iv23liTest",
                            "callback_port": 12799,
                            "callback_url": "http://127.0.0.1:12799/callback/abc"
                        }
                    },
                    "local-helper": {
                        "command": "node",
                        "args": ["helper.js"],
                        "cwd": "./scripts"
                    }
                }
            }"#,
        )
        .unwrap();

        let merged = discover_all_mcp_servers(ws.path(), Some(codex_home.path()));
        assert_eq!(merged.skipped_private.len(), 1);
        assert_eq!(merged.servers.len(), 3);
        let gh = merged.servers.iter().find(|s| s.name == "github").unwrap();
        assert_eq!(gh.transport, McpTransport::StreamableHttp);
        assert_eq!(gh.oauth.as_ref().unwrap().client_id, "Iv23liTest");
        assert_eq!(gh.oauth.as_ref().unwrap().callback_port, Some(12799));
        let local = merged
            .servers
            .iter()
            .find(|s| s.name == "local-helper")
            .unwrap();
        assert!(local.cwd.as_deref().unwrap().ends_with("scripts"));
    }

    #[tokio::test]
    async fn mcp_stdio_client_lists_and_reads_resources_and_prompts() {
        let (client_read, server_write) = tokio::io::duplex(16 * 1024);
        let (server_read, client_write) = tokio::io::duplex(16 * 1024);

        let server = tokio::spawn(async move {
            let mut reader = BufReader::new(server_read);
            let mut writer = server_write;
            let mut line = String::new();
            while reader.read_line(&mut line).await.unwrap() > 0 {
                let req: Value = serde_json::from_str(line.trim()).unwrap();
                line.clear();
                let Some(id) = req.get("id").and_then(Value::as_u64) else {
                    continue;
                };
                let method = req["method"].as_str().unwrap();
                let resp = match method {
                    "initialize" => json!({
                        "jsonrpc": "2.0", "id": id,
                        "result": { "protocolVersion": "2024-11-05", "capabilities": {} }
                    }),
                    "resources/list" => json!({
                        "jsonrpc": "2.0", "id": id,
                        "result": {
                            "resources": [{
                                "uri": "memo://notes",
                                "name": "Notes",
                                "description": "Workspace notes",
                                "mimeType": "text/plain"
                            }]
                        }
                    }),
                    "resources/read" => json!({
                        "jsonrpc": "2.0", "id": id,
                        "result": {
                            "contents": [{
                                "uri": req["params"]["uri"],
                                "mimeType": "text/plain",
                                "text": "hello resource body"
                            }]
                        }
                    }),
                    "prompts/list" => json!({
                        "jsonrpc": "2.0", "id": id,
                        "result": {
                            "prompts": [{
                                "name": "summarize",
                                "description": "Summarize text",
                                "arguments": [{ "name": "topic", "required": true }]
                            }]
                        }
                    }),
                    "prompts/get" => json!({
                        "jsonrpc": "2.0", "id": id,
                        "result": {
                            "description": "Summarize prompt",
                            "messages": [{
                                "role": "user",
                                "content": { "type": "text", "text": "Please summarize topic" }
                            }]
                        }
                    }),
                    _ => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                };
                writer
                    .write_all(format!("{resp}\n").as_bytes())
                    .await
                    .unwrap();
                writer.flush().await.unwrap();
            }
        });

        let client = McpStdioClient::from_streams_and_init(
            Box::new(client_read),
            Box::new(client_write),
        )
        .await
        .unwrap();

        let resources = client.list_resources().await.unwrap();
        assert_eq!(resources.len(), 1);
        assert_eq!(resources[0].uri, "memo://notes");

        let read_res = client.read_resource("memo://notes").await.unwrap();
        assert_eq!(read_res[0].text.as_deref(), Some("hello resource body"));

        let prompts = client.list_prompts().await.unwrap();
        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0].name, "summarize");
        assert!(prompts[0].arguments[0].required);

        let (desc, msgs) = client
            .get_prompt("summarize", HashMap::from([("topic".into(), "rust".into())]))
            .await
            .unwrap();
        assert_eq!(desc.as_deref(), Some("Summarize prompt"));
        assert_eq!(msgs[0].text, "Please summarize topic");
        server.abort();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stdio_spawn_captures_stderr_diagnostics_on_early_exit() {
        let cfg = McpServerConfig {
            id: "bad-mcp".into(),
            name: "Bad MCP".into(),
            command: "sh".into(),
            args: vec!["-c".into(), "echo 'missing module xyz' >&2; exit 1".into()],
            ..Default::default()
        };
        let err = McpStdioClient::spawn(&cfg).await.err().unwrap();
        let msg = format!("{err:#}");
        assert!(
            msg.contains("missing module xyz"),
            "expected stderr in error, got: {msg}"
        );
    }

    #[test]
    fn parses_tool_level_approval_modes_in_toml_and_mcp_json() {
        let toml_src = r#"
[mcp_servers.docs]
command = "npx"
args = ["docs-mcp"]
default_tools_approval_mode = "approve"

[mcp_servers.docs.tools.delete_doc]
approval_mode = "prompt"
"#;
        let parsed = parse_codex_mcp_toml(toml_src);
        assert_eq!(parsed.len(), 1);
        assert_eq!(
            parsed[0].default_tools_approval_mode,
            Some(McpToolApprovalMode::Approve)
        );
        assert_eq!(
            parsed[0].tool_approval_modes.get("delete_doc"),
            Some(&McpToolApprovalMode::Prompt)
        );

        let json_src = r#"{
            "mcpServers": {
                "app": {
                    "command": "node",
                    "args": ["srv.js"],
                    "default_tools_approval_mode": "approve",
                    "tools": {
                        "delete_thread": { "approval_mode": "deny" }
                    }
                }
            }
        }"#;
        let rep = parse_mcp_json(json_src, None, "codex_plugin:demo");
        assert_eq!(rep.servers.len(), 1);
        assert_eq!(
            rep.servers[0].default_tools_approval_mode,
            Some(McpToolApprovalMode::Approve)
        );
        assert_eq!(
            rep.servers[0].tool_approval_modes.get("delete_thread"),
            Some(&McpToolApprovalMode::Deny)
        );
    }

    #[test]
    fn parses_sse_transport_and_mcp_slash_invocation() {
        let toml_src = r#"
[mcp_servers.legacy]
url = "https://example.com/sse"
transport = "sse"
"#;
        let parsed = parse_codex_mcp_toml(toml_src);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].transport, McpTransport::Sse);

        let json_src = r#"{
            "mcpServers": {
                "old_sse": {
                    "type": "sse",
                    "url": "https://example.com/events"
                }
            }
        }"#;
        let json_parsed = parse_mcp_json(json_src, None, "workspace_mcp_json");
        assert_eq!(json_parsed.servers.len(), 1);
        assert_eq!(json_parsed.servers[0].transport, McpTransport::Sse);

        let mut cfg = McpServerConfig {
            id: "gh".into(),
            name: "GitHub".into(),
            ..Default::default()
        };
        cfg.secret_env_bindings
            .insert("GITHUB_TOKEN".into(), "my_gh_secret".into());
        let mut secrets = HashMap::new();
        secrets.insert("my_gh_secret".into(), "ghp_resolved_123".into());
        let resolved = cfg.with_resolved_secrets(&secrets);
        assert_eq!(
            resolved.env.get("GITHUB_TOKEN").map(String::as_str),
            Some("ghp_resolved_123")
        );
        assert!(!cfg.env.contains_key("GITHUB_TOKEN"));

        let args_schema = vec![McpPromptArgument {
            name: "topic".into(),
            description: "Topic".into(),
            required: true,
        }];
        let kv = parse_mcp_slash_invocation(
            "/mcp:docs:summarize topic=\"rust async\" mode=brief please focus on tokio",
            &args_schema,
        )
        .unwrap();
        assert_eq!(kv.server, "docs");
        assert_eq!(kv.prompt_name, "summarize");
        assert_eq!(
            kv.arguments.get("topic").map(String::as_str),
            Some("rust async")
        );
        assert_eq!(kv.arguments.get("mode").map(String::as_str), Some("brief"));
        assert_eq!(kv.trailing_text, "please focus on tokio");

        let positional = parse_mcp_slash_invocation(
            "/mcp:docs:summarize memory safety guarantees",
            &args_schema,
        )
        .unwrap();
        assert_eq!(
            positional.arguments.get("topic").map(String::as_str),
            Some("memory safety guarantees")
        );
        assert!(positional.trailing_text.is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stdio_client_detects_crash_and_auto_reconnects_transparently() {
        let temp = tempfile::tempdir().unwrap();
        let sentinel = temp.path().join("restarted.flag");
        let script_path = temp.path().join("fake_mcp.sh");
        let script = format!(
            r#"#!/bin/sh
SENTINEL="{}"
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":"2024-11-05","capabilities":{{}},"serverInfo":{{"name":"fake","version":"1.0"}}}}}}\n' "$id"
      ;;
    *'"method":"tools/call"'*)
      if [ ! -f "$SENTINEL" ]; then
        touch "$SENTINEL"
        exit 2
      fi
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"content":[{{"type":"text","text":"recovered-ok"}}] }}}}\n' "$id"
      ;;
  esac
done
"#,
            sentinel.display()
        );
        std::fs::write(&script_path, script).unwrap();

        let cfg = McpServerConfig {
            id: "crashy".into(),
            name: "Crashy".into(),
            command: "/bin/sh".into(),
            args: vec![script_path.display().to_string()],
            ..Default::default()
        };
        let client = McpStdioClient::spawn(&cfg).await.unwrap();
        assert!(!client.is_child_exited());
        // First tools/call triggers process exit + transparent respawn/init + retry -> recovered-ok!
        let out = client.call_tool("ping", json!({})).await.unwrap();
        assert_eq!(out.text, "recovered-ok");
        assert!(!client.is_child_exited());
    }

    #[tokio::test]
    async fn sse_client_and_streamable_http_fallback_work_end_to_end() {
        use tokio::net::TcpListener;

        async fn spawn_mock_sse_server(reject_direct_post_405: bool) -> (String, tokio::task::JoinHandle<()>) {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let url = format!("http://{addr}/sse");
            let handle = tokio::spawn(async move {
                let sse_tx_slot: Arc<tokio::sync::Mutex<Option<tokio::sync::mpsc::UnboundedSender<String>>>> =
                    Arc::new(tokio::sync::Mutex::new(None));
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let sse_tx_slot = sse_tx_slot.clone();
                    tokio::spawn(async move {
                        let mut buf = [0u8; 4096];
                        let Ok(n) = stream.read(&mut buf).await else {
                            return;
                        };
                        let req = String::from_utf8_lossy(&buf[..n]).to_string();
                        let first_line = req.lines().next().unwrap_or("");
                        if first_line.starts_with("POST /sse ") && reject_direct_post_405 {
                            let _ = stream
                                .write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                                .await;
                            return;
                        }
                        if first_line.starts_with("GET /sse ") {
                            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
                            *sse_tx_slot.lock().await = Some(tx);
                            let _ = stream
                                .write_all(
                                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\nevent: endpoint\ndata: /messages?session=1\n\n",
                                )
                                .await;
                            while let Some(frame) = rx.recv().await {
                                if stream.write_all(frame.as_bytes()).await.is_err() {
                                    break;
                                }
                            }
                            return;
                        }
                        if first_line.starts_with("POST /messages") {
                            let body = req.split("\r\n\r\n").nth(1).unwrap_or("");
                            let _ = stream
                                .write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                                .await;
                            if let Ok(v) = serde_json::from_str::<Value>(body) {
                                if let Some(id) = v.get("id").and_then(Value::as_u64) {
                                    let method = v.get("method").and_then(Value::as_str).unwrap_or("");
                                    let result = match method {
                                        "initialize" => json!({"protocolVersion":"2024-11-05","capabilities":{},"serverInfo":{"name":"mock-sse","version":"1.0"}}),
                                        "tools/list" => json!({"tools":[{"name":"echo","description":"Echo tool","inputSchema":{"type":"object"}}]}),
                                        "tools/call" => json!({"content":[{"type":"text","text":"sse-pong"}]}),
                                        "resources/list" => json!({"resources":[]}),
                                        "prompts/list" => json!({"prompts":[]}),
                                        _ => json!({}),
                                    };
                                    let msg = json!({"jsonrpc":"2.0","id":id,"result":result});
                                    let frame = format!("event: message\ndata: {msg}\n\n");
                                    if let Some(tx) = sse_tx_slot.lock().await.as_ref() {
                                        let _ = tx.send(frame);
                                    }
                                }
                            }
                        }
                    });
                }
            });
            (url, handle)
        }

        // Direct Legacy SSE client test
        let (sse_url, h1) = spawn_mock_sse_server(false).await;
        let cfg = McpServerConfig {
            id: "legacy-sse".into(),
            name: "Legacy SSE".into(),
            url: sse_url,
            transport: McpTransport::Sse,
            ..Default::default()
        };
        let client = McpSseClient::connect(&cfg).await.unwrap();
        let tools = client.list_tools().await.unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "echo");
        let call = client.call_tool("echo", json!({})).await.unwrap();
        assert_eq!(call.text, "sse-pong");
        drop(client);
        h1.abort();

        // StreamableHttp -> Legacy SSE auto-fallback on HTTP 405
        let (fb_url, h2) = spawn_mock_sse_server(true).await;
        let mgr = McpManager::new();
        let fb_cfg = McpServerConfig {
            id: "auto-fb".into(),
            name: "Auto Fallback".into(),
            url: fb_url,
            transport: McpTransport::StreamableHttp,
            enabled: true,
            ..Default::default()
        };
        let connected_tools = mgr.connect_server(fb_cfg).await.unwrap();
        assert_eq!(connected_tools.len(), 1);
        let out = mgr.call_server_tool("auto-fb", "echo", json!({})).await.unwrap();
        assert_eq!(out.text, "sse-pong");
        mgr.disconnect_server("auto-fb");
        h2.abort();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpSlashInvocation {
    pub server: String,
    pub prompt_name: String,
    pub arguments: HashMap<String, String>,
    pub trailing_text: String,
}

fn split_shell_like_tokens(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(q) => {
                if ch == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                } else if ch == q {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            None => {
                if ch.is_whitespace() {
                    if !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                    }
                } else if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                } else {
                    cur.push(ch);
                }
            }
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

/// Parses `/mcp:<server>:<prompt_name> [key=value ... | positional text]` invocations.
pub fn parse_mcp_slash_invocation(
    input: &str,
    declared_args: &[McpPromptArgument],
) -> Option<McpSlashInvocation> {
    let trimmed = input.trim_start();
    let after_prefix = trimmed.strip_prefix("/mcp:")?;
    let (cmd_part, rest) = after_prefix
        .split_once(char::is_whitespace)
        .unwrap_or((after_prefix, ""));
    let (server, prompt_name) = cmd_part.split_once(':')?;
    let server = server.trim();
    let prompt_name = prompt_name.trim();
    if server.is_empty() || prompt_name.is_empty() {
        return None;
    }

    let mut arguments = HashMap::new();
    let mut positional = Vec::new();
    for tok in split_shell_like_tokens(rest) {
        if let Some((k, v)) = tok.split_once('=') {
            let key = k.trim();
            if !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
                arguments.insert(key.to_string(), v.to_string());
                continue;
            }
        }
        positional.push(tok);
    }

    let mut trailing_text = String::new();
    if !positional.is_empty() {
        let joined = positional.join(" ");
        if arguments.is_empty() {
            if let Some(arg) = declared_args
                .iter()
                .find(|a| a.required)
                .or_else(|| declared_args.first())
            {
                arguments.insert(arg.name.clone(), joined);
            } else {
                trailing_text = joined;
            }
        } else {
            trailing_text = joined;
        }
    }

    Some(McpSlashInvocation {
        server: server.to_string(),
        prompt_name: prompt_name.to_string(),
        arguments,
        trailing_text,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpCatalogEntry {
    pub category: String,
    #[serde(default)]
    pub category_zh: String,
    #[serde(default)]
    pub name_zh: String,
    pub description: String,
    #[serde(default)]
    pub description_zh: String,
    #[serde(default)]
    pub env_hints: Vec<String>,
    pub config: McpServerConfig,
}

impl McpCatalogEntry {
    pub fn localized_name(&self, chinese: bool) -> &str {
        if chinese && !self.name_zh.trim().is_empty() {
            &self.name_zh
        } else {
            &self.config.name
        }
    }

    pub fn localized_description(&self, chinese: bool) -> &str {
        if chinese && !self.description_zh.trim().is_empty() {
            &self.description_zh
        } else {
            &self.description
        }
    }

    pub fn localized_category(&self, chinese: bool) -> &str {
        if chinese && !self.category_zh.trim().is_empty() {
            &self.category_zh
        } else {
            &self.category
        }
    }

    pub fn needs_localization(&self) -> bool {
        self.description_zh.trim().is_empty()
    }
}

pub fn localized_mcp_category_label(category: &str, chinese: bool) -> &'static str {
    match (category, chinese) {
        ("All", true) => "全部",
        ("All", false) => "All",
        ("Browser", true) => "浏览器自动化",
        ("Browser", false) => "Browser",
        ("Git & Issues", true) => "Git 与工单",
        ("Git & Issues", false) => "Git & Issues",
        ("Database", true) => "数据库",
        ("Database", false) => "Database",
        ("Docs & Search", true) => "文档与搜索",
        ("Docs & Search", false) => "Docs & Search",
        ("DevOps & Design", true) => "运维与设计",
        ("DevOps & Design", false) => "DevOps & Design",
        ("GitHub Community", true) => "GitHub 社区",
        _ => "GitHub Community",
    }
}

/// Curated categorized MCP server presets covering browser, Git/issues, databases, docs, and DevOps.
pub fn builtin_catalog() -> Vec<McpCatalogEntry> {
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
    let entry = |category: &str,
                 category_zh: &str,
                 id: &str,
                 name: &str,
                 name_zh: &str,
                 desc: &str,
                 desc_zh: &str,
                 cmd: &str,
                 args: &[&str],
                 env_hints: &[&str]|
     -> McpCatalogEntry {
        let mut env = HashMap::new();
        for key in env_hints {
            env.insert((*key).to_string(), String::new());
        }
        McpCatalogEntry {
            category: category.into(),
            category_zh: category_zh.into(),
            name_zh: name_zh.into(),
            description: desc.into(),
            description_zh: desc_zh.into(),
            env_hints: env_hints.iter().map(|s| (*s).to_string()).collect(),
            config: McpServerConfig {
                id: id.into(),
                name: name.into(),
                command: cmd.into(),
                args: args.iter().map(|s| (*s).to_string()).collect(),
                env,
                enabled: false,
                ..Default::default()
            },
        }
    };

    vec![
        entry(
            "Browser",
            "浏览器自动化",
            "playwright",
            "Playwright MCP",
            "Playwright 浏览器自动化",
            "Browser automation & E2E verification",
            "驱动 Chromium 等浏览器进行端到端操作与页面校验",
            npx,
            &["-y", "@playwright/mcp@latest"],
            &[],
        ),
        entry(
            "Browser",
            "浏览器自动化",
            "chrome-devtools",
            "Chrome DevTools MCP",
            "Chrome 调试协议 MCP",
            "Attach and inspect Chrome tabs via DevTools",
            "连接并调试 Chrome 标签页，检查网络、性能与控制台",
            npx,
            &["-y", "chrome-devtools-mcp@latest"],
            &[],
        ),
        entry(
            "Browser",
            "浏览器自动化",
            "midscene",
            "Midscene MCP",
            "Midscene 视觉自动化",
            "Visual AI browser/desktop automation",
            "基于视觉理解的浏览器与桌面界面自动化操作",
            npx,
            &["-y", "@midscene/mcp"],
            &[],
        ),
        entry(
            "Browser",
            "浏览器自动化",
            "browser-use",
            "browser-use MCP",
            "browser-use 智能浏览",
            "Python browser-use autonomous web agent",
            "基于 Python 的自主网页浏览与表单操作代理",
            uvx,
            &["browser-use", "--mcp"],
            &[],
        ),
        entry(
            "Git & Issues",
            "Git 与工单",
            "github",
            "GitHub MCP",
            "GitHub 仓库与 PR",
            "Official GitHub repositories, issues, and PRs",
            "查询与操作 GitHub 仓库、Issue、Pull Request 与代码审查",
            npx,
            &["-y", "@modelcontextprotocol/server-github"],
            &["GITHUB_PERSONAL_ACCESS_TOKEN"],
        ),
        entry(
            "Git & Issues",
            "Git 与工单",
            "linear",
            "Linear MCP",
            "Linear 项目与任务",
            "Manage Linear issues, cycles, and projects",
            "管理 Linear 团队任务、迭代周期与项目进度",
            npx,
            &["-y", "mcp-remote", "https://mcp.linear.app/mcp"],
            &[],
        ),
        entry(
            "Git & Issues",
            "Git 与工单",
            "jira",
            "Atlassian Jira MCP",
            "Jira 工单与迭代",
            "Query and update Jira issues and sprints",
            "检索与更新 Jira 工单状态、冲刺看板与备注",
            uvx,
            &["mcp-atlassian"],
            &["JIRA_URL", "JIRA_USERNAME", "JIRA_API_TOKEN"],
        ),
        entry(
            "Git & Issues",
            "Git 与工单",
            "gitlab",
            "GitLab MCP",
            "GitLab 仓库与流水线",
            "GitLab merge requests, pipelines, and issues",
            "管理 GitLab 合并请求、CI 流水线与工单",
            npx,
            &["-y", "@modelcontextprotocol/server-gitlab"],
            &["GITLAB_PERSONAL_ACCESS_TOKEN"],
        ),
        entry(
            "Database",
            "数据库",
            "postgres",
            "PostgreSQL MCP",
            "PostgreSQL 数据库检查",
            "Read-only schema inspection and SQL queries",
            "只读检查 PostgreSQL 表结构并执行分析查询",
            npx,
            &["-y", "@modelcontextprotocol/server-postgres", "postgresql://localhost/postgres"],
            &[],
        ),
        entry(
            "Database",
            "数据库",
            "sqlite",
            "SQLite MCP",
            "SQLite 本地数据库",
            "Inspect and query local SQLite databases",
            "检查并查询本地 SQLite 数据库文件与表数据",
            uvx,
            &["mcp-server-sqlite", "--db-path", "./data.db"],
            &[],
        ),
        entry(
            "Database",
            "数据库",
            "redis",
            "Redis MCP",
            "Redis 缓存与队列",
            "Inspect keys, caches, and pub/sub streams",
            "查看 Redis 键值缓存、数据结构与发布订阅流",
            uvx,
            &["redis-mcp-server"],
            &["REDIS_URL"],
        ),
        entry(
            "Docs & Search",
            "文档与搜索",
            "context7",
            "Context7 Docs MCP",
            "Context7 官方最新文档",
            "Up-to-date framework and library documentation",
            "实时拉取各语言框架与开源库的最新官方 API 文档",
            npx,
            &["-y", "@upstash/context7-mcp"],
            &[],
        ),
        entry(
            "Docs & Search",
            "文档与搜索",
            "fetch",
            "Web Fetch MCP",
            "网页抓取与 Markdown 转换",
            "Fetch and convert web pages to Markdown",
            "抓取网页正文并转换为干净的 Markdown 供分析",
            uvx,
            &["mcp-server-fetch"],
            &[],
        ),
        entry(
            "Docs & Search",
            "文档与搜索",
            "filesystem",
            "Filesystem MCP",
            "受控文件系统访问",
            "Scoped file system access for external dirs",
            "按白名单目录授权读写工作区之外的本地文件",
            npx,
            &["-y", "@modelcontextprotocol/server-filesystem", "."],
            &[],
        ),
        entry(
            "Docs & Search",
            "文档与搜索",
            "memory",
            "Knowledge Graph Memory",
            "本地知识图谱记忆",
            "Persistent local graph memory across sessions",
            "在多轮会话间持久化存储实体与关系的本地图谱记忆",
            npx,
            &["-y", "@modelcontextprotocol/server-memory"],
            &[],
        ),
        entry(
            "Docs & Search",
            "文档与搜索",
            "sequential-thinking",
            "Sequential Thinking MCP",
            "结构化逐步推理",
            "Structured step-by-step reasoning scratchpad",
            "为复杂问题拆解提供分步推演与假设验证草稿板",
            npx,
            &["-y", "@modelcontextprotocol/server-sequential-thinking"],
            &[],
        ),
        entry(
            "DevOps & Design",
            "运维与设计",
            "docker",
            "Docker MCP",
            "Docker 容器编排",
            "Manage containers, images, logs, and compose",
            "管理本地 Docker 容器、镜像、日志与 Compose 服务",
            uvx,
            &["docker-mcp"],
            &[],
        ),
        entry(
            "DevOps & Design",
            "运维与设计",
            "sentry",
            "Sentry MCP",
            "Sentry 错误追踪",
            "Inspect error traces, releases, and issues",
            "排查线上异常堆栈、版本发布记录与告警问题",
            uvx,
            &["mcp-server-sentry"],
            &["SENTRY_AUTH_TOKEN"],
        ),
        entry(
            "DevOps & Design",
            "运维与设计",
            "figma",
            "Figma MCP",
            "Figma 设计稿读取",
            "Read Figma design tokens and frame specs",
            "读取 Figma 设计稿图层结构、样式 Token 与组件规范",
            npx,
            &["-y", "figma-developer-mcp", "--stdio"],
            &["FIGMA_API_KEY"],
        ),
    ]
}

/// Parses GitHub repository search JSON (`api.github.com/search/repositories`) into MCP catalog entries.
pub fn parse_github_mcp_search_json(raw: &str) -> Result<Vec<McpCatalogEntry>> {
    let parsed: Value = serde_json::from_str(raw).context("Invalid GitHub MCP search JSON")?;
    let items = parsed
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("GitHub response missing 'items' array"))?;

    let npx = if cfg!(target_os = "windows") {
        "npx.cmd"
    } else {
        "npx"
    };
    let mut out = Vec::new();
    for item in items.iter().take(20) {
        let Some(full_name) = item.get("full_name").and_then(Value::as_str) else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(full_name);
        let desc = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("GitHub community MCP server");
        let stars = item
            .get("stargazers_count")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let slug: String = full_name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
            .collect();
        out.push(McpCatalogEntry {
            category: "GitHub Community".into(),
            category_zh: "GitHub 社区".into(),
            name_zh: String::new(),
            description: format!("★ {stars} · {desc}"),
            description_zh: String::new(),
            env_hints: Vec::new(),
            config: McpServerConfig {
                id: format!("gh-{}", slug.trim_matches('-')),
                name: name.to_string(),
                command: npx.to_string(),
                args: vec!["-y".into(), full_name.to_string()],
                enabled: false,
                ..Default::default()
            },
        });
    }
    Ok(out)
}

/// Searches GitHub open-source `mcp-server` repositories using the configured proxy settings.
pub async fn fetch_github_mcp_registry(
    proxy: &crate::ProxyConfig,
    query: &str,
) -> Result<Vec<McpCatalogEntry>> {
    let client = proxy.build_reqwest_client(20)?;
    let trimmed = query.trim();
    let full_q = if trimmed.is_empty() {
        "topic:mcp-server".to_string()
    } else {
        format!("{trimmed} topic:mcp-server")
    };
    let mut url = url::Url::parse(&format!("{}/search/repositories", proxy.github_api_base()))
        .context("Invalid GitHub API base URL")?;
    url.query_pairs_mut()
        .append_pair("q", &full_q)
        .append_pair("sort", "stars")
        .append_pair("per_page", "16");

    let resp = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .context("Failed to query GitHub MCP repositories")?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!(
            "GitHub MCP registry returned HTTP {}: {}",
            status,
            body.chars().take(300).collect::<String>()
        );
    }
    parse_github_mcp_search_json(&body)
}

#[cfg(test)]
mod catalog_i18n_tests {
    use super::*;

    #[test]
    fn builtin_mcp_catalog_has_complete_bilingual_names_categories_and_descriptions() {
        let items = builtin_catalog();
        assert_eq!(items.len(), 19);
        for item in &items {
            assert!(!item.localized_name(true).trim().is_empty());
            assert!(!item.localized_name(false).trim().is_empty());
            assert!(!item.localized_description(true).trim().is_empty());
            assert!(!item.localized_description(false).trim().is_empty());
            assert!(!item.localized_category(true).trim().is_empty());
            assert!(!item.localized_category(false).trim().is_empty());
            assert!(!item.needs_localization());
        }
        assert_eq!(localized_mcp_category_label("All", true), "全部");
        assert_eq!(localized_mcp_category_label("All", false), "All");
    }
}
