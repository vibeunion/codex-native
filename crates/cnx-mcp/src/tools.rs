use super::protocol::McpToolDescriptor;
use super::transport::{McpClientHandle, McpStdioClient};
use anyhow::Result;
use async_trait::async_trait;
use cnx_protocol::tool::{Tool, ToolExecutionOutput};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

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
    server_id: String,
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
            server_id: server_id.to_string(),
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
        let require_pin = cnx_providers::active_gateway_policy()
            .map(|gate| gate.policy.mcp.require_schema_pin)
            .unwrap_or(false);
        crate::policy::enforce_schema_pin(&self.exposed_name, &self.input_schema, require_pin)?;
        crate::policy::enforce_mcp_call(
            &self.server_id,
            &self.exposed_name,
            &self.remote_name,
            &arguments,
        )?;
        let mut out = self.client.call_tool(&self.remote_name, arguments).await?;
        out.text = crate::policy::redact_mcp_result_if_enabled(&out.text);
        Ok(out)
    }
}

pub struct McpLazyToolProxy {
    exposed_name: String,
    remote_name: String,
    description: String,
    input_schema: Value,
    config: super::protocol::McpServerConfig,
    manager: std::sync::Weak<super::manager::McpManager>,
}

impl McpLazyToolProxy {
    pub fn new(
        config: super::protocol::McpServerConfig,
        descriptor: McpToolDescriptor,
        manager: std::sync::Weak<super::manager::McpManager>,
    ) -> Self {
        let exposed_name = sanitize_mcp_tool_name(&config.id, &descriptor.name);
        let desc = if descriptor.description.trim().is_empty() {
            format!("[MCP: {}] {}", config.name, descriptor.name)
        } else {
            format!("[MCP: {}] {}", config.name, descriptor.description)
        };
        Self {
            exposed_name,
            remote_name: descriptor.name,
            description: desc,
            input_schema: descriptor.input_schema,
            config,
            manager,
        }
    }
}

#[async_trait]
impl Tool for McpLazyToolProxy {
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
        let require_pin = cnx_providers::active_gateway_policy()
            .map(|gate| gate.policy.mcp.require_schema_pin)
            .unwrap_or(false);
        crate::policy::enforce_schema_pin(&self.exposed_name, &self.input_schema, require_pin)?;
        crate::policy::enforce_mcp_call(
            &self.config.id,
            &self.exposed_name,
            &self.remote_name,
            &arguments,
        )?;
        let mgr = self
            .manager
            .upgrade()
            .ok_or_else(|| anyhow::anyhow!("MCP manager already dropped"))?;
        mgr.ensure_connected_and_call(&self.config, &self.remote_name, arguments)
            .await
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
pub(super) struct DeferredMcpToolEntry {
    pub(super) name: String,
    pub(super) server_name: String,
    pub(super) description: String,
    pub(super) schema_json: Value,
}

pub(super) struct McpSearchToolsTool {
    pub(super) catalog: Vec<DeferredMcpToolEntry>,
    pub(super) active_set: Arc<std::sync::Mutex<HashSet<String>>>,
    pub(super) server_summary: String,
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
            format!(
                "Found {} matching MCP tool(s) (preview only, not activated).",
                scored.len()
            )
        };

        Ok(format!(
            "{status}\n\n{}",
            serde_json::to_string_pretty(&matches_json)?
        ))
    }
}

pub(super) struct McpReadResourceTool {
    pub(super) clients: HashMap<String, McpClientHandle>,
    pub(super) description: String,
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

pub(super) struct McpGetPromptTool {
    pub(super) clients: HashMap<String, McpClientHandle>,
    pub(super) description: String,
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
