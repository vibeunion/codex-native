pub mod http;
pub mod sse;
pub mod stdio;

pub use http::McpHttpClient;
pub use sse::McpSseClient;
pub use stdio::McpStdioClient;

use super::oauth;
pub(crate) use super::oauth::read_bounded_http_text;
use super::protocol::*;
use anyhow::Result;
use cnx_protocol::tool::ToolExecutionOutput;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;

pub(super) async fn dispatch_mcp_server_message(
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
                            Some(McpSamplingMessage {
                                role,
                                content: text,
                            })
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

pub(crate) fn interpolate_mcp_env(raw: &str, env_map: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find('}') {
            let var_expr = &after[..end];
            let (var_name, default_val) = var_expr
                .split_once(":-")
                .map_or((var_expr.trim(), ""), |(k, d)| (k.trim(), d));
            let resolved = env_map
                .get(var_name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .or_else(|| {
                    std::env::var(var_name)
                        .ok()
                        .map(|v| v.trim().to_string())
                        .filter(|v| !v.is_empty())
                })
                .unwrap_or_else(|| default_val.to_string());
            out.push_str(&resolved);
            rest = &after[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

pub(super) async fn build_http_auth_headers(
    config: &McpServerConfig,
    url: &str,
) -> HashMap<String, String> {
    let mut headers = HashMap::with_capacity(config.headers.len() + 1);
    for (k, v) in &config.headers {
        let expanded = interpolate_mcp_env(v, &config.env);
        let trimmed = expanded.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("bearer")
            || trimmed.eq_ignore_ascii_case("token")
        {
            continue;
        }
        headers.insert(k.clone(), trimmed.to_string());
    }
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
