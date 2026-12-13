use super::oauth::McpOAuthConfig;
use super::protocol::{McpServerConfig, McpToolApprovalMode, McpTransport};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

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

fn read_mcp_config_bounded(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() > 1024 * 1024 {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

pub fn discover_codex_mcp_servers(codex_home: &std::path::Path) -> Vec<McpServerConfig> {
    let config_path = codex_home.join("config.toml");
    let Some(raw) = read_mcp_config_bounded(&config_path) else {
        return Vec::new();
    };
    parse_codex_mcp_toml(&raw)
}

pub fn parse_codex_mcp_toml(raw_toml: &str) -> Vec<McpServerConfig> {
    parse_codex_mcp_toml_with_report(raw_toml).servers
}

pub fn parse_codex_mcp_toml_with_report(raw_toml: &str) -> McpDiscoveryResult {
    parse_codex_mcp_toml_with_trust(raw_toml, true)
}

pub fn parse_codex_mcp_toml_with_trust(raw_toml: &str, trusted: bool) -> McpDiscoveryResult {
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
        if trusted {
            if let Some(env_var) = cfg.get("bearer_token_env_var").and_then(|v| v.as_str()) {
                if let Ok(token) = std::env::var(env_var.trim()) {
                    if !token.trim().is_empty() {
                        headers.insert("Authorization".into(), format!("Bearer {}", token.trim()));
                    }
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
    parse_mcp_json_for_os(raw_json, base_dir, source_tag, std::env::consts::OS)
}

pub fn parse_mcp_json_for_os(
    raw_json: &str,
    base_dir: Option<&Path>,
    source_tag: &str,
    target_os: &str,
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

    let os_override_key = match target_os {
        "windows" => Some("windows"),
        "macos" => Some("macos"),
        "linux" => Some("linux"),
        _ => None,
    };

    let mut result = McpDiscoveryResult::default();
    for (name, val) in servers_obj {
        let Some(cfg) = val.as_object() else {
            continue;
        };
        let os_cfg = os_override_key
            .and_then(|k| cfg.get(k))
            .and_then(Value::as_object);
        let enabled = cfg.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let url = cfg
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let raw_command = os_cfg
            .and_then(|o| o.get("command").and_then(Value::as_str))
            .or_else(|| cfg.get("command").and_then(Value::as_str))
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
        let raw_args = os_cfg
            .filter(|o| o.contains_key("args"))
            .map(|o| json_string_array(o, "args"))
            .unwrap_or_else(|| json_string_array(cfg, "args"));
        let args: Vec<String> = raw_args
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

        let oauth = cfg.get("oauth").and_then(Value::as_object).and_then(|o| {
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
    discover_all_mcp_servers_with_trust(workspace_dir, codex_home, false)
}

pub fn discover_all_mcp_servers_with_trust(
    workspace_dir: &Path,
    codex_home: Option<&Path>,
    workspace_trusted: bool,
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
        if let Some(raw) = read_mcp_config_bounded(&home.join("config.toml")) {
            merge_report(parse_codex_mcp_toml_with_trust(&raw, true));
        }
    }
    if let Some(raw) = read_mcp_config_bounded(&workspace_dir.join(".codex").join("config.toml")) {
        let mut rep = parse_codex_mcp_toml_with_trust(&raw, workspace_trusted);
        for srv in &mut rep.servers {
            srv.source = Some("workspace_codex_config".into());
        }
        merge_report(rep);
    }
    if let Some(raw) = read_mcp_config_bounded(&workspace_dir.join(".mcp.json")) {
        merge_report(parse_mcp_json(
            &raw,
            Some(workspace_dir),
            "workspace_mcp_json",
        ));
    }

    let mut servers: Vec<McpServerConfig> = by_name.into_values().collect();
    servers.sort_by(|a, b| a.name.cmp(&b.name));
    McpDiscoveryResult {
        servers,
        skipped_private,
    }
}
