//! Pure-Rust Model Context Protocol (MCP) stdio client and tool proxy registry.

use crate::tools::{Tool, ToolExecutionOutput, ToolRegistry};
use crate::types::ImageAttachment;
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use tokio::time::{timeout, Instant};

const MCP_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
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
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct McpToolDescriptor {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_input_schema")]
    pub input_schema: Value,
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
        },
        McpServerConfig {
            id: "chrome-devtools".into(),
            name: "Chrome DevTools MCP".into(),
            command: npx.into(),
            args: vec!["-y".into(), "chrome-devtools-mcp@latest".into()],
            env: HashMap::new(),
            enabled: false,
        },
        McpServerConfig {
            id: "midscene".into(),
            name: "Midscene MCP".into(),
            command: npx.into(),
            args: vec!["-y".into(), "@midscene/mcp".into()],
            env: HashMap::new(),
            enabled: false,
        },
        McpServerConfig {
            id: "browser-use".into(),
            name: "browser-use MCP".into(),
            command: uvx.into(),
            args: vec!["browser-use".into(), "--mcp".into()],
            env: HashMap::new(),
            enabled: false,
        },
    ]
}

struct TransportInner {
    reader: BufReader<Box<dyn AsyncRead + Unpin + Send>>,
    writer: Box<dyn AsyncWrite + Unpin + Send>,
    next_id: u64,
    _child: Option<Child>,
}

pub struct McpStdioClient {
    inner: Mutex<TransportInner>,
}

impl McpStdioClient {
    pub async fn spawn(config: &McpServerConfig) -> Result<Self> {
        let mut cmd = Command::new(&config.command);
        cmd.args(&config.args)
            .envs(&config.env)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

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

        let client = Self::from_streams(Box::new(stdout), Box::new(stdin), Some(child));
        client.initialize().await?;
        Ok(client)
    }

    pub async fn from_streams_and_init(
        reader: Box<dyn AsyncRead + Unpin + Send>,
        writer: Box<dyn AsyncWrite + Unpin + Send>,
    ) -> Result<Self> {
        let client = Self::from_streams(reader, writer, None);
        client.initialize().await?;
        Ok(client)
    }

    fn from_streams(
        reader: Box<dyn AsyncRead + Unpin + Send>,
        writer: Box<dyn AsyncWrite + Unpin + Send>,
        child: Option<Child>,
    ) -> Self {
        Self {
            inner: Mutex::new(TransportInner {
                reader: BufReader::new(reader),
                writer,
                next_id: 1,
                _child: child,
            }),
        }
    }

    async fn initialize(&self) -> Result<()> {
        let _ = self
            .request(
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": {
                        "name": "codex-native",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }),
            )
            .await
            .context("MCP initialize handshake failed")?;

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
        let mut inner = self.inner.lock().await;
        let id = inner.next_id;
        inner.next_id += 1;

        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let line = format!("{payload}\n");
        inner
            .writer
            .write_all(line.as_bytes())
            .await
            .with_context(|| format!("Failed to send MCP request '{method}'"))?;
        inner.writer.flush().await?;

        let deadline = Instant::now() + MCP_REQUEST_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                bail!("MCP request '{method}' timed out");
            }
            let mut raw = String::new();
            let n = timeout(remaining, inner.reader.read_line(&mut raw))
                .await
                .with_context(|| format!("MCP request '{method}' timed out"))??;
            if n == 0 {
                bail!("MCP server closed stdout unexpectedly during '{method}'");
            }
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            if msg.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(error) = msg.get("error") {
                    let text = error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown MCP error");
                    bail!("MCP '{method}' returned error: {text}");
                }
                return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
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
            let page = res
                .get("tools")
                .and_then(Value::as_array)
                .ok_or_else(|| anyhow::anyhow!("MCP tools/list missing 'tools' array"))?;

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
                all_tools.push(McpToolDescriptor {
                    name,
                    description,
                    input_schema,
                });
            }

            cursor = res
                .get("nextCursor")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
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
    client: Arc<McpStdioClient>,
}

impl McpToolProxy {
    pub fn new(
        server_id: &str,
        server_name: &str,
        descriptor: McpToolDescriptor,
        client: Arc<McpStdioClient>,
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
    status: McpServerStatus,
    _client: Option<Arc<McpStdioClient>>,
    proxies: Vec<Arc<dyn Tool>>,
}

#[derive(Default)]
pub struct McpManager {
    servers: RwLock<HashMap<String, McpServerEntry>>,
}

impl McpManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn status(&self, server_id: &str) -> McpServerStatus {
        self.servers
            .read()
            .unwrap()
            .get(server_id)
            .map(|entry| entry.status.clone())
            .unwrap_or(McpServerStatus::Disconnected)
    }

    pub async fn connect_server(&self, config: McpServerConfig) -> Result<Vec<McpToolDescriptor>> {
        {
            let mut guard = self.servers.write().unwrap();
            guard.insert(
                config.id.clone(),
                McpServerEntry {
                    status: McpServerStatus::Connecting,
                    _client: None,
                    proxies: Vec::new(),
                },
            );
        }

        let client = match McpStdioClient::spawn(&config).await {
            Ok(client) => Arc::new(client),
            Err(err) => {
                let msg = format!("{err:#}");
                self.servers.write().unwrap().insert(
                    config.id.clone(),
                    McpServerEntry {
                        status: McpServerStatus::Error(msg),
                        _client: None,
                        proxies: Vec::new(),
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
                        status: McpServerStatus::Error(msg),
                        _client: None,
                        proxies: Vec::new(),
                    },
                );
                return Err(err);
            }
        };

        let proxies: Vec<Arc<dyn Tool>> = tools
            .iter()
            .cloned()
            .map(|desc| {
                Arc::new(McpToolProxy::new(
                    &config.id,
                    &config.name,
                    desc,
                    client.clone(),
                )) as Arc<dyn Tool>
            })
            .collect();

        self.servers.write().unwrap().insert(
            config.id,
            McpServerEntry {
                status: McpServerStatus::Connected {
                    tool_count: tools.len(),
                    tools: tools.clone(),
                },
                _client: Some(client),
                proxies,
            },
        );

        Ok(tools)
    }

    pub fn disconnect_server(&self, server_id: &str) {
        self.servers.write().unwrap().remove(server_id);
    }

    pub fn register_tools_into(&self, registry: &mut ToolRegistry) {
        let guard = self.servers.read().unwrap();
        for entry in guard.values() {
            for tool in &entry.proxies {
                registry.register(tool.clone());
            }
        }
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
}
