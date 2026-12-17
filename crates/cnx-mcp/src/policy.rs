//! MCP call-time governance: allowlist, blocked argument patterns, schema
//! pinning, remote gateway routing, and result redaction hooks.

use super::protocol::*;
use anyhow::{bail, Result};
use cnx_protocol::DeploymentMode;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

static SCHEMA_PINS: OnceLock<RwLock<HashMap<String, String>>> = OnceLock::new();

fn schema_pins() -> &'static RwLock<HashMap<String, String>> {
    SCHEMA_PINS.get_or_init(|| RwLock::new(HashMap::new()))
}

pub fn canonical_json_digest(value: &Value) -> String {
    let canonical = canonicalize_json(value);
    let bytes = serde_json::to_vec(&canonical).unwrap_or_default();
    let digest = Sha256::digest(&bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn canonicalize_json(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for key in keys {
                if let Some(v) = map.get(key) {
                    out.insert(key.clone(), canonicalize_json(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonicalize_json).collect()),
        other => other.clone(),
    }
}

pub fn enforce_schema_pin(
    exposed_tool_name: &str,
    input_schema: &Value,
    require_pin: bool,
) -> Result<String> {
    let digest = canonical_json_digest(input_schema);
    let mut guard = schema_pins().write().unwrap_or_else(|e| e.into_inner());
    match guard.get(exposed_tool_name) {
        Some(existing) if existing != &digest && require_pin => {
            bail!(
                "MCP tool '{exposed_tool_name}' schema changed (pinned {}, received {}); refusing to run changed tool under deployment policy",
                &existing[..existing.len().min(12)],
                &digest[..digest.len().min(12)]
            );
        }
        Some(_) => {}
        None => {
            guard.insert(exposed_tool_name.to_string(), digest.clone());
        }
    }
    Ok(digest)
}

pub fn reset_schema_pins_for_tests() {
    schema_pins()
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

/// Applies managed policy to a newly connecting server: transport split,
/// allowlist, gateway URL override for remote servers, and gateway auth header.
pub fn prepare_mcp_config(mut config: McpServerConfig) -> Result<McpServerConfig> {
    let Some(gate) = cnx_providers::active_gateway_policy() else {
        return Ok(config);
    };
    if gate.locked {
        bail!(
            "managed deployment policy is locked ({})",
            gate.locked_reason
                .map(|kind| format!("{kind:?}"))
                .unwrap_or_else(|| "unknown".into())
        );
    }
    if gate.offline_grace && !gate.policy.lifecycle.allow_high_risk_offline {
        bail!("managed deployment policy is in offline grace; MCP access is denied");
    }
    let policy = &gate.policy.mcp;
    let is_remote = !matches!(config.transport, McpTransport::Stdio);
    if is_remote && !policy.allow_remote_mcp {
        bail!("remote MCP servers are disabled by deployment policy");
    }
    if !is_remote && !policy.allow_local_mcp {
        bail!("local MCP servers are disabled by deployment policy");
    }
    if !policy.allowlist.is_empty() {
        let host = url::Url::parse(&config.url)
            .ok()
            .and_then(|url| url.host_str().map(|h| h.to_string()));
        let id_match = policy.allowlist.iter().any(|rule| {
            rule.eq_ignore_ascii_case(&config.id) || rule.eq_ignore_ascii_case(&config.name)
        });
        let host_match = host
            .as_deref()
            .is_some_and(|host| cnx_protocol::host_matches_any(host, &policy.allowlist));
        if !id_match && !host_match {
            bail!(
                "MCP server '{}' is not in the deployment policy allowlist",
                config.id
            );
        }
    }
    if is_remote
        && gate.policy.mode == DeploymentMode::ManagedGateway
        && !gate.policy.gateway.mcp_url.trim().is_empty()
    {
        if config.url.trim().is_empty() {
            config.url = gate.policy.gateway.mcp_url.clone();
        }
        let has_auth = config
            .headers
            .keys()
            .any(|key| key.eq_ignore_ascii_case("authorization"));
        if !has_auth {
            if let Some(token) = gate
                .gateway_token
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                config
                    .headers
                    .insert("Authorization".into(), format!("Bearer {token}"));
            }
        }
        config.headers.insert(
            "x-cnx-policy-version".into(),
            gate.policy.policy_version.clone(),
        );
    }
    Ok(config)
}

/// Call-time enforcement for a specific MCP tool invocation.
pub fn enforce_mcp_call(
    server_id: &str,
    exposed_tool_name: &str,
    remote_tool_name: &str,
    arguments: &Value,
) -> Result<()> {
    let Some(gate) = cnx_providers::active_gateway_policy() else {
        return Ok(());
    };
    if gate.locked {
        bail!(
            "managed deployment policy is locked ({})",
            gate.locked_reason
                .map(|kind| format!("{kind:?}"))
                .unwrap_or_else(|| "unknown".into())
        );
    }
    if gate.offline_grace && !gate.policy.lifecycle.allow_high_risk_offline {
        bail!("managed deployment policy is in offline grace; MCP tool calls are denied");
    }
    let policy = &gate.policy.mcp;
    if !policy.tool_allowlist.is_empty() {
        let allowed = policy.tool_allowlist.iter().any(|rule| {
            rule == "*"
                || rule.eq_ignore_ascii_case(exposed_tool_name)
                || rule.eq_ignore_ascii_case(remote_tool_name)
                || rule.eq_ignore_ascii_case(&format!("{server_id}::{remote_tool_name}"))
                || rule.eq_ignore_ascii_case(&format!("{server_id}/{remote_tool_name}"))
        });
        if !allowed {
            bail!(
                "MCP tool '{}' ({}) is not in the deployment policy tool_allowlist",
                remote_tool_name,
                server_id
            );
        }
    }
    if !policy.denied_argument_substrings.is_empty() {
        let args_text = serde_json::to_string(arguments)
            .unwrap_or_default()
            .to_ascii_lowercase();
        for pattern in &policy.denied_argument_substrings {
            let needle = pattern.trim().to_ascii_lowercase();
            if !needle.is_empty() && args_text.contains(&needle) {
                bail!(
                    "MCP tool '{}' arguments blocked by deployment policy pattern '{}'",
                    remote_tool_name,
                    pattern
                );
            }
        }
    }
    Ok(())
}

/// Minimal result DLP hook for managed MCP results. Full DLP also runs in the
/// runtime middleware; this blocks obvious credential exfiltration from MCP.
pub fn redact_mcp_result_if_enabled(text: &str) -> String {
    let Some(gate) = cnx_providers::active_gateway_policy() else {
        return text.to_string();
    };
    if !gate.policy.managed || !gate.policy.mcp.result_dlp {
        return text.to_string();
    }
    let mut out = text.to_string();
    for marker in [
        "-----BEGIN PRIVATE KEY-----",
        "ghp_",
        "github_pat_",
        "sk-ant-",
        "AKIA",
    ] {
        if out.contains(marker) {
            out = out.replace(marker, "<REDACTED_SECRET_PREFIX>");
        }
    }
    out
}
