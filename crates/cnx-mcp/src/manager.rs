use super::protocol::*;
use super::tools::{
    sanitize_mcp_tool_name, DeferredMcpToolEntry, McpDeferredStats, McpGetPromptTool,
    McpLazyToolProxy, McpReadResourceTool, McpSearchToolsTool, McpToolProxy,
};
use super::transport::{McpClientHandle, McpHttpClient, McpSseClient, McpStdioClient};
use anyhow::{Context, Result};
use cnx_protocol::tool::{Tool, ToolExecutionOutput, ToolRegistry};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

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
    generation: u64,
}

#[derive(Default)]
pub struct McpManager {
    servers: RwLock<HashMap<String, McpServerEntry>>,
    lazy_locks: std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    next_generation: std::sync::atomic::AtomicU64,
    elicitation_tx: std::sync::Mutex<Option<tokio::sync::mpsc::Sender<McpElicitationRequest>>>,
    sampling_tx: std::sync::Mutex<Option<tokio::sync::mpsc::Sender<McpSamplingRequest>>>,
    change_tx: std::sync::Mutex<Option<tokio::sync::mpsc::Sender<McpChangeNotification>>>,
}

impl McpManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_elicitation_sender(&self, tx: tokio::sync::mpsc::Sender<McpElicitationRequest>) {
        *self
            .elicitation_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(tx);
    }

    pub fn elicitation_sender(&self) -> Option<tokio::sync::mpsc::Sender<McpElicitationRequest>> {
        self.elicitation_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_sampling_sender(&self, tx: tokio::sync::mpsc::Sender<McpSamplingRequest>) {
        *self.sampling_tx.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    }

    pub fn set_change_sender(&self, tx: tokio::sync::mpsc::Sender<McpChangeNotification>) {
        *self.change_tx.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    }

    fn current_callbacks(&self) -> McpClientCallbacks {
        McpClientCallbacks {
            elicitation_tx: self
                .elicitation_tx
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            sampling_tx: self
                .sampling_tx
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            change_tx: self
                .change_tx
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        }
    }

    pub fn status(&self, server_id: &str) -> McpServerStatus {
        let guard = self.servers.read().unwrap_or_else(|e| e.into_inner());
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

    pub fn server_stderr_tail(&self, server_id: &str) -> Option<String> {
        let guard = self.servers.read().ok()?;
        let entry = guard.get(server_id)?;
        match entry.client.as_ref()? {
            McpClientHandle::Stdio(client) => Some(client.stderr_tail()),
            _ => Some(String::new()),
        }
    }

    pub fn all_server_stderr_tails(&self) -> HashMap<String, String> {
        let Ok(guard) = self.servers.read() else {
            return HashMap::new();
        };
        guard
            .iter()
            .map(|(id, entry)| {
                let text = match entry.client.as_ref() {
                    Some(McpClientHandle::Stdio(client)) => client.stderr_tail(),
                    _ => String::new(),
                };
                (id.clone(), text)
            })
            .collect()
    }

    pub fn tool_approval_mode(&self, exposed_tool_name: &str) -> Option<McpToolApprovalMode> {
        let guard = self.servers.read().unwrap_or_else(|e| e.into_inner());
        for (server_id, entry) in guard.iter() {
            if let Some(&mode) = entry.tool_approvals.get(exposed_tool_name) {
                return Some(mode);
            }
            let prefix = format!(
                "mcp__{}__",
                server_id
                    .chars()
                    .map(
                        |ch| if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                            ch
                        } else {
                            '_'
                        }
                    )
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

    pub fn register_invalid_server(
        &self,
        config: &McpServerConfig,
        issues: Vec<McpConfigDiagnostic>,
    ) {
        let my_gen = self
            .next_generation
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        let mut guard = self.servers.write().unwrap_or_else(|e| e.into_inner());
        guard.insert(
            config.id.clone(),
            McpServerEntry {
                server_name: config.name.clone(),
                status: McpServerStatus::InvalidConfig(issues),
                client: None,
                proxies: Vec::new(),
                default_approval: config.default_tools_approval_mode,
                tool_approvals: HashMap::new(),
                enabled_tools: config.enabled_tools.clone(),
                disabled_tools: config.disabled_tools.clone(),
                generation: my_gen,
            },
        );
    }

    pub async fn connect_server(&self, config: McpServerConfig) -> Result<Vec<McpToolDescriptor>> {
        let config = crate::policy::prepare_mcp_config(config)?;
        let strict_issues = config.validate_runtime_config();
        if !strict_issues.is_empty() {
            let summary = strict_issues
                .iter()
                .map(|i| format!("{}: {}", i.field, i.message))
                .collect::<Vec<_>>()
                .join("; ");
            self.register_invalid_server(&config, strict_issues);
            anyhow::bail!("config_mcp_server_invalid (`{}`): {summary}", config.name);
        }
        let my_gen = self
            .next_generation
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        {
            let mut guard = self.servers.write().unwrap_or_else(|e| e.into_inner());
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
                    generation: my_gen,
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
            McpTransport::StreamableHttp => {
                match McpHttpClient::connect_with_callbacks(&config, callbacks.clone()).await {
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
                }
            }
        };

        let client = match client_res {
            Ok(client) => client,
            Err(err) => {
                let msg = format!("{err:#}");
                let mut guard = self.servers.write().unwrap_or_else(|e| e.into_inner());
                if guard
                    .get(&config.id)
                    .is_some_and(|e| e.generation == my_gen)
                {
                    guard.insert(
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
                            generation: my_gen,
                        },
                    );
                }
                return Err(err);
            }
        };

        let tools = match client.list_tools().await {
            Ok(tools) => tools,
            Err(err) => {
                let msg = format!("{err:#}");
                let mut guard = self.servers.write().unwrap_or_else(|e| e.into_inner());
                if guard
                    .get(&config.id)
                    .is_some_and(|e| e.generation == my_gen)
                {
                    guard.insert(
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
                            generation: my_gen,
                        },
                    );
                }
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

        {
            let mut guard = self.servers.write().unwrap_or_else(|e| e.into_inner());
            if !guard
                .get(&config.id)
                .is_some_and(|e| e.generation == my_gen)
            {
                anyhow::bail!(
                    "MCP server '{}' was disconnected or replaced while connecting",
                    config.id
                );
            }
            guard.insert(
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
                    generation: my_gen,
                },
            );
        }

        Ok(tools)
    }

    /// Registers cached tool schemas immediately with zero child process startup.
    /// On the first tool invocation, `McpLazyToolProxy` automatically connects the underlying server.
    pub fn register_lazy_cached_server(
        self: &Arc<Self>,
        config: McpServerConfig,
        cached_tools: Vec<McpToolDescriptor>,
    ) {
        let my_gen = self
            .next_generation
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        let weak_mgr = Arc::downgrade(self);
        let proxies: Vec<Arc<dyn Tool>> = cached_tools
            .iter()
            .filter(|desc| {
                let allowed_by_whitelist = config.enabled_tools.is_empty()
                    || config.enabled_tools.iter().any(|e| e == &desc.name);
                let blocked = config.disabled_tools.iter().any(|d| d == &desc.name);
                allowed_by_whitelist && !blocked
            })
            .cloned()
            .map(|desc| {
                Arc::new(McpLazyToolProxy::new(
                    config.clone(),
                    desc,
                    weak_mgr.clone(),
                )) as Arc<dyn Tool>
            })
            .collect();
        let mut tool_approvals = HashMap::new();
        for (raw_tool, mode) in &config.tool_approval_modes {
            let exposed = sanitize_mcp_tool_name(&config.id, raw_tool);
            tool_approvals.insert(exposed, *mode);
        }
        let count = cached_tools.len();
        let mut guard = self.servers.write().unwrap_or_else(|e| e.into_inner());
        guard.insert(
            config.id,
            McpServerEntry {
                server_name: config.name,
                status: McpServerStatus::Connected {
                    tool_count: count,
                    tools: cached_tools,
                    resources: Vec::new(),
                    prompts: Vec::new(),
                },
                client: None,
                proxies,
                default_approval: config.default_tools_approval_mode,
                tool_approvals,
                enabled_tools: config.enabled_tools,
                disabled_tools: config.disabled_tools,
                generation: my_gen,
            },
        );
    }

    /// Smart startup helper: uses zero-process lazy registration for Stdio servers with cached schemas,
    /// or connects eagerly and returns freshly discovered tool descriptors to persist in cache.
    pub async fn boot_server_smart(
        self: &Arc<Self>,
        config: McpServerConfig,
        cached: Option<Vec<McpToolDescriptor>>,
    ) -> Result<Option<Vec<McpToolDescriptor>>> {
        let strict_issues = config.validate_runtime_config();
        if !strict_issues.is_empty() {
            let summary = strict_issues
                .iter()
                .map(|i| format!("{}: {}", i.field, i.message))
                .collect::<Vec<_>>()
                .join("; ");
            self.register_invalid_server(&config, strict_issues);
            anyhow::bail!("config_mcp_server_invalid (`{}`): {summary}", config.name);
        }
        if matches!(config.transport, McpTransport::Stdio) {
            if let Some(tools) = cached.filter(|t| !t.is_empty()) {
                self.register_lazy_cached_server(config, tools);
                return Ok(None);
            }
        }
        let fresh = self.connect_server(config).await?;
        Ok(Some(fresh))
    }

    pub async fn ensure_connected_and_call(
        &self,
        config: &McpServerConfig,
        remote_tool_name: &str,
        arguments: Value,
    ) -> Result<ToolExecutionOutput> {
        let existing_live = {
            let guard = self.servers.read().unwrap_or_else(|e| e.into_inner());
            guard.get(&config.id).and_then(|entry| match &entry.client {
                Some(McpClientHandle::Stdio(c)) if c.is_child_exited() => None,
                Some(handle) => Some(handle.clone()),
                None => None,
            })
        };
        crate::policy::enforce_mcp_call(
            &config.id,
            &sanitize_mcp_tool_name(&config.id, remote_tool_name),
            remote_tool_name,
            &arguments,
        )?;
        if let Some(client) = existing_live {
            let mut out = client.call_tool(remote_tool_name, arguments).await?;
            out.text = crate::policy::redact_mcp_result_if_enabled(&out.text);
            return Ok(out);
        }
        let lock = {
            let mut map = self.lazy_locks.lock().unwrap_or_else(|e| e.into_inner());
            map.entry(config.id.clone())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        let _guard = lock.lock().await;
        let recheck = {
            let guard = self.servers.read().unwrap_or_else(|e| e.into_inner());
            guard.get(&config.id).and_then(|entry| match &entry.client {
                Some(McpClientHandle::Stdio(c)) if c.is_child_exited() => None,
                Some(handle) => Some(handle.clone()),
                None => None,
            })
        };
        let client = if let Some(c) = recheck {
            c
        } else {
            let _ = self.connect_server(config.clone()).await?;
            self.find_client(&config.id).ok_or_else(|| {
                anyhow::anyhow!(
                    "MCP server '{}' failed to materialize live handle",
                    config.id
                )
            })?
        };
        let mut out = client.call_tool(remote_tool_name, arguments).await?;
        out.text = crate::policy::redact_mcp_result_if_enabled(&out.text);
        Ok(out)
    }

    pub async fn refresh_server_catalog(&self, server_id: &str) -> Result<usize> {
        let (client, server_name, enabled_tools, disabled_tools) = {
            let guard = self.servers.read().unwrap_or_else(|e| e.into_inner());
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
        if let Some(entry) = self
            .servers
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(server_id)
        {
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
        self.servers
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(server_id);
    }

    fn find_client(&self, server_name_or_id: &str) -> Option<McpClientHandle> {
        let guard = self.servers.read().unwrap_or_else(|e| e.into_inner());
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
        crate::policy::enforce_mcp_call(
            server_name_or_id,
            &sanitize_mcp_tool_name(server_name_or_id, tool_name),
            tool_name,
            &arguments,
        )?;
        let client = self
            .find_client(server_name_or_id)
            .ok_or_else(|| anyhow::anyhow!("MCP server '{server_name_or_id}' is not connected"))?;
        let mut out = client.call_tool(tool_name, arguments).await?;
        out.text = crate::policy::redact_mcp_result_if_enabled(&out.text);
        Ok(out)
    }

    pub fn stderr_logs(&self, server_id: &str) -> String {
        let guard = self.servers.read().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = guard.get(server_id) else {
            return String::new();
        };
        match &entry.client {
            Some(McpClientHandle::Stdio(client)) => client.format_stderr_suffix(),
            _ => String::new(),
        }
    }

    pub fn all_resources(&self) -> Vec<(String, String, McpResourceDescriptor)> {
        let guard = self.servers.read().unwrap_or_else(|e| e.into_inner());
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
        let guard = self.servers.read().unwrap_or_else(|e| e.into_inner());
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
        let client = self
            .find_client(server_name_or_id)
            .ok_or_else(|| anyhow::anyhow!("MCP server '{server_name_or_id}' is not connected"))?;
        client.read_resource(uri).await
    }

    pub async fn get_prompt(
        &self,
        server_name_or_id: &str,
        name: &str,
        arguments: HashMap<String, String>,
    ) -> Result<(Option<String>, Vec<McpPromptMessage>)> {
        let client = self
            .find_client(server_name_or_id)
            .ok_or_else(|| anyhow::anyhow!("MCP server '{server_name_or_id}' is not connected"))?;
        client.get_prompt(name, arguments).await
    }

    pub fn register_tools_into(&self, registry: &mut ToolRegistry) {
        let _ = self.register_tools_into_with_deferred(registry, None);
    }

    pub fn server_summaries(&self) -> Vec<(String, String, usize, bool)> {
        let guard = self.servers.read().unwrap_or_else(|e| e.into_inner());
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

    pub fn connected_tool_catalogs(&self) -> HashMap<String, Vec<McpToolDescriptor>> {
        let guard = self.servers.read().unwrap_or_else(|e| e.into_inner());
        let mut out = HashMap::new();
        for (id, entry) in guard.iter() {
            if let McpServerStatus::Connected { tools, .. } = &entry.status {
                if !tools.is_empty() {
                    out.insert(id.clone(), tools.clone());
                }
            }
        }
        out
    }

    pub fn deferred_stats_preview(&self, deferred_threshold: Option<usize>) -> McpDeferredStats {
        let guard = self.servers.read().unwrap_or_else(|e| e.into_inner());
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
        let deferred = deferred_threshold.is_some_and(|threshold| total_mcp_tools > threshold);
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
        let guard = self.servers.read().unwrap_or_else(|e| e.into_inner());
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
            let unified_catalog: Vec<super::tools::UnifiedToolCatalogEntry> = catalog
                .iter()
                .map(|c| super::tools::UnifiedToolCatalogEntry {
                    name: c.name.clone(),
                    source_group: c.server_name.clone(),
                    category: if c.server_name.to_ascii_lowercase().contains("plugin") {
                        "plugin".into()
                    } else {
                        "mcp".into()
                    },
                    description: c.description.clone(),
                    schema_json: c.schema_json.clone(),
                })
                .collect();
            let summary_joined = server_names.join(", ");
            registry.register(Arc::new(super::tools::UnifiedToolSearchTool::new(
                unified_catalog,
                Arc::clone(&active_set),
                summary_joined.clone(),
            )));
            registry.register(Arc::new(McpSearchToolsTool {
                catalog,
                active_set: Arc::clone(&active_set),
                server_summary: summary_joined,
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

#[cfg(test)]
mod lazy_startup_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn register_lazy_cached_server_exposes_tool_schemas_without_spawning_process() {
        let mgr = Arc::new(McpManager::new());
        let cfg = McpServerConfig {
            id: "github".into(),
            name: "GitHub MCP".into(),
            enabled: true,
            transport: McpTransport::Stdio,
            command: "/nonexistent/mcp-binary-never-spawned".into(),
            disabled_tools: vec!["blocked_tool".into()],
            ..Default::default()
        };
        let cached = vec![
            McpToolDescriptor {
                name: "list_prs".into(),
                description: "List pull requests".into(),
                input_schema: json!({"type": "object", "properties": {"repo": {"type": "string"}}}),
            },
            McpToolDescriptor {
                name: "blocked_tool".into(),
                description: "Should be filtered out".into(),
                input_schema: json!({"type": "object"}),
            },
        ];
        mgr.register_lazy_cached_server(cfg, cached);
        let mut reg = ToolRegistry::new();
        mgr.register_tools_into(&mut reg);
        let exposed = reg
            .get("mcp__github__list_prs")
            .expect("lazy proxy registered");
        assert!(exposed.description().contains("GitHub MCP"));
        assert!(reg.get("mcp__github__blocked_tool").is_none());
        let summaries = mgr.server_summaries();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].2, 1);
    }
}
