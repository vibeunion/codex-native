use super::{build_http_auth_headers, dispatch_mcp_server_message};
use crate::protocol::*;
use anyhow::{bail, Context, Result};
use cnx_protocol::tool::ToolExecutionOutput;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::Mutex;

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
        let url = super::interpolate_mcp_env(config.url.trim(), &config.env);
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
        let body = super::read_bounded_http_text(resp, 16 * 1024 * 1024)
            .await
            .with_context(|| format!("Failed to read MCP HTTP '{method}' response body"))?;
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
        const MAX_MCP_PAGES: usize = 64;
        let mut all_tools = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen = std::collections::HashSet::new();
        for _ in 0..MAX_MCP_PAGES {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("tools/list", params).await?;
            let (mut page_tools, next_cursor) = parse_tools_list_page(&res)?;
            all_tools.append(&mut page_tools);
            match next_cursor {
                Some(c) if seen.insert(c.clone()) => cursor = Some(c),
                _ => break,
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
        const MAX_MCP_PAGES: usize = 64;
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen = std::collections::HashSet::new();
        for _ in 0..MAX_MCP_PAGES {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("resources/list", params).await?;
            let (mut page, next_cursor) = parse_resources_list_page(&res)?;
            all.append(&mut page);
            match next_cursor {
                Some(c) if seen.insert(c.clone()) => cursor = Some(c),
                _ => break,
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
        const MAX_MCP_PAGES: usize = 64;
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen = std::collections::HashSet::new();
        for _ in 0..MAX_MCP_PAGES {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("prompts/list", params).await?;
            let (mut page, next_cursor) = parse_prompts_list_page(&res)?;
            all.append(&mut page);
            match next_cursor {
                Some(c) if seen.insert(c.clone()) => cursor = Some(c),
                _ => break,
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
