//! Pure-Rust Model Context Protocol (MCP) stdio, HTTP & SSE client and tool/resource/prompt proxy registry.

#[cfg(not(any(feature = "codex-harness", feature = "cnx-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or cnx-native");

pub mod catalog;
pub mod discovery;
pub mod manager;
pub mod oauth;
pub mod policy;
pub mod protocol;
pub mod slash;
pub mod tools;
pub mod transport;

#[cfg(test)]
mod tests;

pub use catalog::{
    builtin_catalog, fetch_github_mcp_registry, localized_mcp_category_label,
    parse_github_mcp_search_json, McpCatalogEntry,
};
pub use discovery::{
    apply_antigravity_settings_permissions, discover_all_mcp_servers,
    discover_antigravity_mcp_servers, discover_codex_mcp_servers, is_private_codex_host_mcp,
    parse_antigravity_mcp_permission_token, parse_codex_mcp_toml, parse_codex_mcp_toml_with_report,
    parse_mcp_json, suggest_known_mcp_field, McpDiscoveryResult, KNOWN_MCP_SERVER_FIELDS,
};
pub use manager::McpManager;
pub use oauth::McpOAuthConfig;
pub use policy::{
    canonical_json_digest, enforce_mcp_call, enforce_schema_pin, prepare_mcp_config,
    redact_mcp_result_if_enabled, reset_schema_pins_for_tests,
};
pub use protocol::{
    builtin_presets, cua_driver_default_preset, parse_jsonrpc_http_or_sse_body,
    McpChangeNotification, McpClientCallbacks, McpConfigDiagnostic, McpElicitationRequest,
    McpElicitationResponse, McpListChangedKind, McpPromptArgument, McpPromptDescriptor,
    McpPromptMessage, McpResourceContent, McpResourceDescriptor, McpSamplingMessage,
    McpSamplingRequest, McpSamplingResponse, McpServerConfig, McpServerStatus, McpToolApprovalMode,
    McpToolDescriptor, McpTransport, SUPPORTED_MCP_PROTOCOL_VERSIONS,
};
pub use slash::{parse_mcp_slash_invocation, McpSlashInvocation};
pub use tools::{
    rank_tool_catalog_bm25, sanitize_mcp_tool_name, McpDeferredStats, McpToolProxy,
    UnifiedToolCatalogEntry, UnifiedToolSearchTool, DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD,
};
pub use transport::{McpClientHandle, McpHttpClient, McpSseClient, McpStdioClient};
