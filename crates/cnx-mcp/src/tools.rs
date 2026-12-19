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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedToolCatalogEntry {
    pub name: String,
    pub source_group: String,
    pub category: String,
    pub description: String,
    pub schema_json: Value,
}

fn tokenize_search_text(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for ch in raw.chars() {
        if !ch.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                out.push(cur.to_ascii_lowercase());
                cur.clear();
            }
            prev_lower = false;
            continue;
        }
        if ch.is_ascii_uppercase() && prev_lower && !cur.is_empty() {
            out.push(cur.to_ascii_lowercase());
            cur.clear();
        }
        cur.push(ch);
        prev_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
    }
    if !cur.is_empty() {
        out.push(cur.to_ascii_lowercase());
    }
    out
}

type ToolCatalogDocTokens = (Vec<String>, Vec<String>, Vec<String>, Vec<String>);

/// Ranks deferred MCP, plugin, and domain tools using BM25 (`k1=1.2, b=0.75`) combined
/// with structural field weights (`name` 4.0x, `source_group` 3.0x, `params` 2.5x, `description` 1.0x).
pub fn rank_tool_catalog_bm25<'a>(
    catalog: &'a [UnifiedToolCatalogEntry],
    raw_query: &str,
    limit: usize,
) -> Vec<(f64, &'a UnifiedToolCatalogEntry)> {
    let cap = limit.clamp(1, 50);
    let q_trimmed = raw_query.trim();
    if q_trimmed.is_empty() || q_trimmed == "*" {
        return catalog.iter().take(cap).map(|e| (1.0, e)).collect();
    }
    let q_terms = tokenize_search_text(q_trimmed);
    if q_terms.is_empty() {
        return Vec::new();
    }
    let n_docs = catalog.len().max(1) as f64;
    let docs_tokens: Vec<ToolCatalogDocTokens> = catalog
        .iter()
        .map(|entry| {
            let name_t = tokenize_search_text(&entry.name);
            let grp_t = tokenize_search_text(&format!("{} {}", entry.source_group, entry.category));
            let param_keys: String = entry
                .schema_json
                .get("properties")
                .and_then(Value::as_object)
                .map(|m| m.keys().cloned().collect::<Vec<_>>().join(" "))
                .unwrap_or_default();
            let param_t = tokenize_search_text(&param_keys);
            let desc_t = tokenize_search_text(&entry.description);
            (name_t, grp_t, param_t, desc_t)
        })
        .collect();

    let avg_dl = (docs_tokens
        .iter()
        .map(|(a, b, c, d)| (a.len() + b.len() + c.len() + d.len()).max(1))
        .sum::<usize>() as f64)
        / n_docs;

    let mut df_map: HashMap<&str, usize> = HashMap::new();
    for term in &q_terms {
        let df = docs_tokens
            .iter()
            .filter(|(a, b, c, d)| {
                a.iter()
                    .chain(b.iter())
                    .chain(c.iter())
                    .chain(d.iter())
                    .any(|tok| tok.contains(term.as_str()))
            })
            .count();
        df_map.insert(term.as_str(), df);
    }

    let k1 = 1.2_f64;
    let b_param = 0.75_f64;
    let mut scored: Vec<(f64, &'a UnifiedToolCatalogEntry)> = catalog
        .iter()
        .enumerate()
        .filter_map(|(idx, entry)| {
            let (name_t, grp_t, param_t, desc_t) = &docs_tokens[idx];
            let dl = (name_t.len() + grp_t.len() + param_t.len() + desc_t.len()).max(1) as f64;
            let mut score = 0.0_f64;
            for term in &q_terms {
                let df = *df_map.get(term.as_str()).unwrap_or(&0) as f64;
                if df == 0.0 {
                    continue;
                }
                let idf = ((n_docs - df + 0.5) / (df + 0.5) + 1.0).ln().max(0.15);
                let count_field = |tokens: &[String], weight: f64| -> f64 {
                    let mut hits = 0.0;
                    for tok in tokens {
                        if tok == term {
                            hits += 1.0 * weight;
                        } else if tok.contains(term.as_str()) {
                            hits += 0.65 * weight;
                        }
                    }
                    hits
                };
                let weighted_tf = count_field(name_t, 4.0)
                    + count_field(grp_t, 3.0)
                    + count_field(param_t, 2.5)
                    + count_field(desc_t, 1.0);
                if weighted_tf > 0.0 {
                    let norm = weighted_tf * (k1 + 1.0)
                        / (weighted_tf + k1 * (1.0 - b_param + b_param * (dl / avg_dl.max(1.0))));
                    score += idf * norm;
                }
            }
            (score > 0.0).then_some((score, entry))
        })
        .collect();

    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.name.cmp(&b.1.name))
    });
    scored.truncate(cap);
    scored
}

pub struct UnifiedToolSearchTool {
    pub catalog: Vec<UnifiedToolCatalogEntry>,
    pub active_set: Arc<std::sync::Mutex<HashSet<String>>>,
    pub source_summary: String,
    pub exposed_tool_name: &'static str,
}

impl UnifiedToolSearchTool {
    pub fn new(
        catalog: Vec<UnifiedToolCatalogEntry>,
        active_set: Arc<std::sync::Mutex<HashSet<String>>>,
        source_summary: String,
    ) -> Self {
        Self {
            catalog,
            active_set,
            source_summary,
            exposed_tool_name: "tool_search",
        }
    }
}

#[async_trait]
impl Tool for UnifiedToolSearchTool {
    fn name(&self) -> &str {
        self.exposed_tool_name
    }

    fn description(&self) -> &str {
        "Unified BM25-ranked on-demand tool discovery across deferred MCP servers, plugin packs, and specialized domain tools. Call this to search and wake tool schemas into active context."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": format!(
                        "Natural-language or keyword query (e.g. 'github pull request', 'spreadsheet pivot', 'postgres schema') or '*' across sources: [{}]",
                        self.source_summary
                    )
                },
                "category": {
                    "type": "string",
                    "description": "Optional source filter ('all', 'mcp', 'plugin', 'builtin')"
                },
                "activate": {
                    "type": "boolean",
                    "description": "When true (default), wakes matched deferred tools so their full JSON schemas are active on the next step."
                },
                "limit": {
                    "type": "integer",
                    "description": "Maximum ranked tools to return/activate (default 10, max 30)."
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
        let cat_filter = arguments
            .get("category")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty() && s != "all");
        let activate = arguments
            .get("activate")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let limit = arguments
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(10)
            .clamp(1, 30) as usize;

        let filtered_catalog: Vec<UnifiedToolCatalogEntry> = match cat_filter.as_deref() {
            Some(cat) => self
                .catalog
                .iter()
                .filter(|e| {
                    e.category.eq_ignore_ascii_case(cat)
                        || e.source_group.to_ascii_lowercase().contains(cat)
                })
                .cloned()
                .collect(),
            None => self.catalog.clone(),
        };

        let scored = rank_tool_catalog_bm25(&filtered_catalog, raw_query, limit);
        if scored.is_empty() {
            return Ok(format!(
                "No tools matched '{raw_query}'. Available sources: [{}]. Try query='*' to browse.",
                self.source_summary
            ));
        }

        let mut activated_names = Vec::new();
        if activate {
            let mut guard = self.active_set.lock().unwrap_or_else(|e| e.into_inner());
            for (_, entry) in &scored {
                guard.insert(entry.name.clone());
                activated_names.push(entry.name.clone());
            }
        }

        let matches_json: Vec<Value> = scored
            .iter()
            .map(|(score, entry)| {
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
                    "source": entry.source_group,
                    "category": entry.category,
                    "score": (*score * 100.0).round() / 100.0,
                    "description": entry.description,
                    "properties": props,
                    "required": required,
                })
            })
            .collect();

        let status = if activate {
            format!(
                "Activated {} ranked tool(s) ({}) for your next step.",
                activated_names.len(),
                activated_names.join(", ")
            )
        } else {
            format!("Found {} ranked tool(s) (preview only).", scored.len())
        };

        Ok(format!(
            "{status}

{}",
            serde_json::to_string_pretty(&matches_json)?
        ))
    }
}

#[cfg(test)]
mod unified_search_tests {
    use super::*;

    #[tokio::test]
    async fn unified_tool_search_ranks_exact_name_and_parameter_hits_and_wakes_schemas() {
        let catalog = vec![
            UnifiedToolCatalogEntry {
                name: "mcp__github__create_pull_request".into(),
                source_group: "GitHub MCP".into(),
                category: "mcp".into(),
                description: "Create a pull request on a repository".into(),
                schema_json: json!({"type": "object", "properties": {"head_branch": {"type": "string"}, "base_branch": {"type": "string"}}}),
            },
            UnifiedToolCatalogEntry {
                name: "mcp__postgres__query_table".into(),
                source_group: "Postgres MCP".into(),
                category: "mcp".into(),
                description: "Run read-only SQL query against database".into(),
                schema_json: json!({"type": "object", "properties": {"sql": {"type": "string"}}}),
            },
            UnifiedToolCatalogEntry {
                name: "office".into(),
                source_group: "Builtin Domain Pack".into(),
                category: "builtin".into(),
                description: "Analyze spreadsheets, pivot tables, CSV, and DOCX reports".into(),
                schema_json: json!({"type": "object", "properties": {"sheet_path": {"type": "string"}}}),
            },
        ];
        let active = Arc::new(std::sync::Mutex::new(HashSet::new()));
        let tool = UnifiedToolSearchTool::new(
            catalog,
            Arc::clone(&active),
            "GitHub MCP, Postgres MCP, Builtin Domain Pack".into(),
        );
        let out = tool
            .execute(json!({"query": "pull request head_branch", "limit": 2}))
            .await
            .unwrap();
        assert!(out.contains("mcp__github__create_pull_request"));
        assert!(active
            .lock()
            .unwrap()
            .contains("mcp__github__create_pull_request"));
    }
}
