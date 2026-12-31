use super::oauth::McpOAuthConfig;
use super::protocol::{
    McpConfigDiagnostic, McpServerConfig, McpToolApprovalMode, McpTransport,
    SUPPORTED_MCP_PROTOCOL_VERSIONS,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const KNOWN_MCP_SERVER_FIELDS: &[&str] = &[
    "enabled",
    "type",
    "transport",
    "command",
    "args",
    "env",
    "env_vars",
    "url",
    "headers",
    "http_headers",
    "bearer_token_env_var",
    "cwd",
    "startup_timeout_sec",
    "tool_timeout_sec",
    "timeoutMs",
    "timeout_ms",
    "protocolVersion",
    "protocol_version",
    "oauth",
    "disabled_tools",
    "enabled_tools",
    "default_tools_approval_mode",
    "tools",
    "windows",
    "macos",
    "linux",
    "description",
];

const KNOWN_MCP_OAUTH_FIELDS: &[&str] = &[
    "client_id",
    "client_secret",
    "callback_port",
    "callback_url",
    "authorization_url",
    "token_url",
    "scopes",
];

const KNOWN_MCP_OS_OVERRIDE_FIELDS: &[&str] = &["command", "args", "env", "cwd"];
const KNOWN_MCP_TOOL_RULE_FIELDS: &[&str] = &["approval_mode", "enabled"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpDiscoveryResult {
    pub servers: Vec<McpServerConfig>,
    pub skipped_private: Vec<(String, String)>,
    pub invalid_servers: Vec<(String, Vec<McpConfigDiagnostic>)>,
}

fn edit_distance_ascii(a: &str, b: &str) -> usize {
    let a_lc = a.to_ascii_lowercase();
    let b_lc = b.to_ascii_lowercase();
    let a_bytes = a_lc.as_bytes();
    let b_bytes = b_lc.as_bytes();
    let mut prev: Vec<usize> = (0..=b_bytes.len()).collect();
    let mut curr = vec![0usize; b_bytes.len() + 1];
    for (i, &ca) in a_bytes.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b_bytes.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b_bytes.len()]
}

pub fn suggest_known_mcp_field(unknown: &str, candidates: &[&str]) -> Option<String> {
    let trimmed = unknown.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut best: Option<(&str, usize)> = None;
    for &cand in candidates {
        let dist = edit_distance_ascii(trimmed, cand);
        let threshold = (cand.len() / 3).clamp(1, 3);
        if dist <= threshold && best.is_none_or(|(_, best_d)| dist < best_d) {
            best = Some((cand, dist));
        }
    }
    best.map(|(c, _)| c.to_string())
}

fn parse_declared_transport_strict(
    declared: &str,
    field_name: &str,
    has_url: bool,
    issues: &mut Vec<McpConfigDiagnostic>,
) -> McpTransport {
    let norm = declared.trim().to_ascii_lowercase();
    match norm.as_str() {
        "" => {
            if has_url {
                McpTransport::StreamableHttp
            } else {
                McpTransport::Stdio
            }
        }
        "stdio" | "local" => McpTransport::Stdio,
        "http" | "streamable_http" | "streamable-http" | "remote" => McpTransport::StreamableHttp,
        "sse" | "legacy_sse" | "legacy-sse" => McpTransport::Sse,
        other => {
            issues.push(McpConfigDiagnostic::invalid(
                field_name,
                format!("Unsupported MCP transport `{other}` (expected `stdio`, `http`, or `sse`)"),
                suggest_known_mcp_field(other, &["stdio", "http", "sse", "remote"]),
            ));
            if has_url {
                McpTransport::StreamableHttp
            } else {
                McpTransport::Stdio
            }
        }
    }
}

fn validate_protocol_version_strict(
    raw: &str,
    field_name: &str,
    issues: &mut Vec<McpConfigDiagnostic>,
) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !SUPPORTED_MCP_PROTOCOL_VERSIONS
        .iter()
        .any(|v| v.eq_ignore_ascii_case(trimmed))
    {
        issues.push(McpConfigDiagnostic::invalid(
            field_name,
            format!(
                "Unsupported `{field_name}` `{trimmed}` (expected `auto`, `legacy`, or `2026-07-28`)"
            ),
            Some("auto".into()),
        ));
    }
    Some(trimmed.to_string())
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

    let mut result = McpDiscoveryResult::default();
    for (name, val) in table {
        let mut issues = Vec::new();
        let Some(cfg) = val.as_table() else {
            let diag = McpConfigDiagnostic::invalid(
                name.as_str(),
                "MCP server entry must be a TOML table/object",
                None,
            );
            result
                .invalid_servers
                .push((name.clone(), vec![diag.clone()]));
            result.servers.push(McpServerConfig {
                id: format!("codex-{name}"),
                name: name.clone(),
                enabled: false,
                source: Some("codex_config".into()),
                config_issues: vec![diag],
                ..Default::default()
            });
            continue;
        };

        // 1. Strict top-level key validation (.strict())
        for key in cfg.keys() {
            if !KNOWN_MCP_SERVER_FIELDS.contains(&key.as_str()) {
                let suggestion = suggest_known_mcp_field(key, KNOWN_MCP_SERVER_FIELDS);
                let hint = suggestion
                    .as_deref()
                    .map(|s| format!(" (did you mean `{s}`?)"))
                    .unwrap_or_default();
                issues.push(McpConfigDiagnostic::invalid(
                    key.clone(),
                    format!("Unknown MCP config field `{key}`{hint}"),
                    suggestion,
                ));
            }
        }

        let enabled = match cfg.get("enabled") {
            None => true,
            Some(v) => match v.as_bool() {
                Some(b) => b,
                None => {
                    issues.push(McpConfigDiagnostic::invalid(
                        "enabled",
                        "`enabled` must be a boolean (`true` or `false`)",
                        None,
                    ));
                    false
                }
            },
        };

        let read_str_strict = |key: &str, issues: &mut Vec<McpConfigDiagnostic>| -> String {
            match cfg.get(key) {
                None => String::new(),
                Some(v) => match v.as_str() {
                    Some(s) => s.trim().to_string(),
                    None => {
                        issues.push(McpConfigDiagnostic::invalid(
                            key,
                            format!("`{key}` must be a string"),
                            None,
                        ));
                        String::new()
                    }
                },
            }
        };

        let string_array_strict =
            |key: &str, issues: &mut Vec<McpConfigDiagnostic>| -> Vec<String> {
                let Some(raw) = cfg.get(key) else {
                    return Vec::new();
                };
                let Some(arr) = raw.as_array() else {
                    issues.push(McpConfigDiagnostic::invalid(
                        key,
                        format!("`{key}` must be an array of strings"),
                        None,
                    ));
                    return Vec::new();
                };
                let mut out = Vec::with_capacity(arr.len());
                for (idx, item) in arr.iter().enumerate() {
                    if let Some(s) = item.as_str() {
                        out.push(s.to_string());
                    } else {
                        issues.push(McpConfigDiagnostic::invalid(
                            format!("{key}[{idx}]"),
                            format!("`{key}[{idx}]` must be a string"),
                            None,
                        ));
                    }
                }
                out
            };

        let url = read_str_strict("url", &mut issues);
        let command = read_str_strict("command", &mut issues);

        let (declared_transport, transport_field) = if cfg.contains_key("transport") {
            (read_str_strict("transport", &mut issues), "transport")
        } else {
            (read_str_strict("type", &mut issues), "type")
        };
        let transport = parse_declared_transport_strict(
            &declared_transport,
            transport_field,
            !url.is_empty(),
            &mut issues,
        );

        let args = string_array_strict("args", &mut issues);
        let mut env = HashMap::new();
        if let Some(env_val) = cfg.get("env") {
            if let Some(env_tbl) = env_val.as_table() {
                for (k, v) in env_tbl {
                    if let Some(s) = v.as_str() {
                        env.insert(k.clone(), s.to_string());
                    } else {
                        issues.push(McpConfigDiagnostic::invalid(
                            format!("env.{k}"),
                            format!("`env.{k}` must be a string"),
                            None,
                        ));
                    }
                }
            } else {
                issues.push(McpConfigDiagnostic::invalid(
                    "env",
                    "`env` must be a key-value table of strings",
                    None,
                ));
            }
        }

        // Legacy `http_headers` normalized into `headers` (`headers` overrides on collision)
        let mut headers = HashMap::new();
        for header_key in ["http_headers", "headers"] {
            if let Some(hdr_val) = cfg.get(header_key) {
                if let Some(hdr_tbl) = hdr_val.as_table() {
                    for (k, v) in hdr_tbl {
                        if let Some(s) = v.as_str() {
                            headers.insert(k.clone(), s.to_string());
                        } else {
                            issues.push(McpConfigDiagnostic::invalid(
                                format!("{header_key}.{k}"),
                                format!("`{header_key}.{k}` must be a string"),
                                None,
                            ));
                        }
                    }
                } else {
                    issues.push(McpConfigDiagnostic::invalid(
                        header_key,
                        format!("`{header_key}` must be a key-value table of strings"),
                        None,
                    ));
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

        let disabled_tools = string_array_strict("disabled_tools", &mut issues);
        let enabled_tools = string_array_strict("enabled_tools", &mut issues);
        let env_vars = string_array_strict("env_vars", &mut issues);
        let cwd_raw = read_str_strict("cwd", &mut issues);
        let cwd = (!cwd_raw.is_empty()).then_some(cwd_raw);

        let read_u64_strict = |key: &str, issues: &mut Vec<McpConfigDiagnostic>| -> Option<u64> {
            let v = cfg.get(key)?;
            match v.as_integer().and_then(|n| u64::try_from(n).ok()) {
                Some(n) if n > 0 => Some(n),
                _ => {
                    issues.push(McpConfigDiagnostic::invalid(
                        key,
                        format!("`{key}` must be a positive integer"),
                        None,
                    ));
                    None
                }
            }
        };

        let startup_timeout_sec = read_u64_strict("startup_timeout_sec", &mut issues);
        let timeout_ms = read_u64_strict("timeoutMs", &mut issues)
            .or_else(|| read_u64_strict("timeout_ms", &mut issues));
        let tool_timeout_sec = read_u64_strict("tool_timeout_sec", &mut issues)
            .or_else(|| timeout_ms.map(|ms| ms.saturating_add(999) / 1000));

        let protocol_version = if cfg.contains_key("protocolVersion") {
            let raw = read_str_strict("protocolVersion", &mut issues);
            validate_protocol_version_strict(&raw, "protocolVersion", &mut issues)
        } else if cfg.contains_key("protocol_version") {
            let raw = read_str_strict("protocol_version", &mut issues);
            validate_protocol_version_strict(&raw, "protocol_version", &mut issues)
        } else {
            None
        };

        let default_tools_approval_mode = match cfg.get("default_tools_approval_mode") {
            None => None,
            Some(v) => match v.as_str().and_then(McpToolApprovalMode::parse) {
                Some(mode) => Some(mode),
                None => {
                    issues.push(McpConfigDiagnostic::invalid(
                        "default_tools_approval_mode",
                        "`default_tools_approval_mode` must be `approve`, `prompt`, or `deny`",
                        None,
                    ));
                    None
                }
            },
        };

        let mut tool_approval_modes = HashMap::new();
        if let Some(tools_val) = cfg.get("tools") {
            if let Some(tools_tbl) = tools_val.as_table() {
                for (tname, tval) in tools_tbl {
                    if let Some(tobj) = tval.as_table() {
                        for tk in tobj.keys() {
                            if !KNOWN_MCP_TOOL_RULE_FIELDS.contains(&tk.as_str()) {
                                let sug = suggest_known_mcp_field(tk, KNOWN_MCP_TOOL_RULE_FIELDS);
                                issues.push(McpConfigDiagnostic::invalid(
                                    format!("tools.{tname}.{tk}"),
                                    format!("Unknown tool rule field `{tk}`"),
                                    sug,
                                ));
                            }
                        }
                        if let Some(ap_val) = tobj.get("approval_mode") {
                            if let Some(mode) = ap_val.as_str().and_then(McpToolApprovalMode::parse)
                            {
                                tool_approval_modes.insert(tname.clone(), mode);
                            } else {
                                issues.push(McpConfigDiagnostic::invalid(
                                    format!("tools.{tname}.approval_mode"),
                                    "Tool `approval_mode` must be `approve`, `prompt`, or `deny`",
                                    None,
                                ));
                            }
                        }
                    } else {
                        issues.push(McpConfigDiagnostic::invalid(
                            format!("tools.{tname}"),
                            format!("`tools.{tname}` must be a table"),
                            None,
                        ));
                    }
                }
            } else {
                issues.push(McpConfigDiagnostic::invalid(
                    "tools",
                    "`tools` must be a table mapping tool names to rule objects",
                    None,
                ));
            }
        }

        let oauth = if let Some(oauth_val) = cfg.get("oauth") {
            if let Some(o) = oauth_val.as_table() {
                for ok in o.keys() {
                    if !KNOWN_MCP_OAUTH_FIELDS.contains(&ok.as_str()) {
                        let sug = suggest_known_mcp_field(ok, KNOWN_MCP_OAUTH_FIELDS);
                        issues.push(McpConfigDiagnostic::invalid(
                            format!("oauth.{ok}"),
                            format!("Unknown OAuth field `{ok}`"),
                            sug,
                        ));
                    }
                }
                match o
                    .get("client_id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(cid) => Some(McpOAuthConfig {
                        client_id: cid.to_string(),
                        client_secret: o
                            .get("client_secret")
                            .and_then(|v| v.as_str())
                            .map(str::to_string),
                        callback_port: o
                            .get("callback_port")
                            .and_then(|v| v.as_integer())
                            .and_then(|p| u16::try_from(p).ok()),
                        callback_url: o
                            .get("callback_url")
                            .and_then(|v| v.as_str())
                            .map(str::to_string),
                        authorization_url: o
                            .get("authorization_url")
                            .and_then(|v| v.as_str())
                            .map(str::to_string),
                        token_url: o
                            .get("token_url")
                            .and_then(|v| v.as_str())
                            .map(str::to_string),
                        scopes: o
                            .get("scopes")
                            .and_then(|v| v.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default(),
                    }),
                    None => {
                        issues.push(McpConfigDiagnostic::invalid(
                            "oauth.client_id",
                            "`oauth.client_id` is required when `oauth` is configured",
                            None,
                        ));
                        None
                    }
                }
            } else {
                issues.push(McpConfigDiagnostic::invalid(
                    "oauth",
                    "`oauth` must be a table/object",
                    None,
                ));
                None
            }
        } else {
            None
        };

        if url.is_empty() && command.is_empty() && issues.is_empty() {
            issues.push(McpConfigDiagnostic::invalid(
                "command",
                "MCP server must specify either `command` (stdio) or `url` (http/sse)",
                None,
            ));
        }

        let mut server = McpServerConfig {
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
            protocol_version,
            oauth,
            source: Some("codex_config".into()),
            default_tools_approval_mode,
            tool_approval_modes,
            secret_env_bindings: HashMap::new(),
            config_issues: issues,
        };

        if is_private_codex_host_mcp(name, &server) {
            result.skipped_private.push((
                name.clone(),
                "Requires private ChatGPT.app host runtime".into(),
            ));
            continue;
        }

        let full_issues = server.validate_runtime_config();
        server.config_issues = full_issues;
        if !server.config_issues.is_empty() {
            result
                .invalid_servers
                .push((name.clone(), server.config_issues.clone()));
        }
        result.servers.push(server);
    }
    result.servers.sort_by(|a, b| a.name.cmp(&b.name));
    result.invalid_servers.sort_by(|a, b| a.0.cmp(&b.0));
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
    let Some(servers_obj) = doc
        .get("mcpServers")
        .or_else(|| doc.get("mcp_servers"))
        .and_then(Value::as_object)
    else {
        return McpDiscoveryResult::default();
    };

    let expand_plugin_root = |raw: &str| -> String {
        let Some(base) = base_dir else {
            return raw.to_string();
        };
        let root_str = base.to_string_lossy();
        raw.replace("${CLAUDE_PLUGIN_ROOT}", root_str.as_ref())
            .replace("${CODEX_PLUGIN_ROOT}", root_str.as_ref())
            .replace("${CNX_PLUGIN_ROOT}", root_str.as_ref())
            .replace("${PLUGIN_ROOT}", root_str.as_ref())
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

    let os_override_key = match target_os {
        "windows" => Some("windows"),
        "macos" => Some("macos"),
        "linux" => Some("linux"),
        _ => None,
    };

    let id_prefix = if source_tag.starts_with("codex_plugin:") {
        source_tag.replace(':', "-")
    } else if source_tag == "workspace_mcp_json" {
        "ws".to_string()
    } else if source_tag == "antigravity_mcp_json" {
        "antigravity".to_string()
    } else {
        "codex".to_string()
    };
    let resolve_server_id = |name: &str| -> String {
        if source_tag == "antigravity_mcp_json" && name.eq_ignore_ascii_case("cua-driver") {
            "cua-driver".to_string()
        } else {
            format!("{id_prefix}-{name}")
        }
    };

    let mut result = McpDiscoveryResult::default();
    for (name, val) in servers_obj {
        let mut issues = Vec::new();
        let Some(cfg) = val.as_object() else {
            let diag = McpConfigDiagnostic::invalid(
                name.as_str(),
                "MCP server entry must be a JSON object",
                None,
            );
            result
                .invalid_servers
                .push((name.clone(), vec![diag.clone()]));
            result.servers.push(McpServerConfig {
                id: resolve_server_id(name),
                name: name.clone(),
                enabled: false,
                source: Some(source_tag.to_string()),
                config_issues: vec![diag],
                ..Default::default()
            });
            continue;
        };

        // 1. Strict top-level key validation (.strict())
        for key in cfg.keys() {
            if !KNOWN_MCP_SERVER_FIELDS.contains(&key.as_str()) {
                let suggestion = suggest_known_mcp_field(key, KNOWN_MCP_SERVER_FIELDS);
                let hint = suggestion
                    .as_deref()
                    .map(|s| format!(" (did you mean `{s}`?)"))
                    .unwrap_or_default();
                issues.push(McpConfigDiagnostic::invalid(
                    key.clone(),
                    format!("Unknown MCP config field `{key}`{hint}"),
                    suggestion,
                ));
            }
        }

        // Validate OS override blocks if present
        for os_key in ["windows", "macos", "linux"] {
            if let Some(os_val) = cfg.get(os_key) {
                if let Some(os_obj) = os_val.as_object() {
                    for ok in os_obj.keys() {
                        if !KNOWN_MCP_OS_OVERRIDE_FIELDS.contains(&ok.as_str()) {
                            let sug = suggest_known_mcp_field(ok, KNOWN_MCP_OS_OVERRIDE_FIELDS);
                            issues.push(McpConfigDiagnostic::invalid(
                                format!("{os_key}.{ok}"),
                                format!("Unknown OS override field `{ok}` in `{os_key}`"),
                                sug,
                            ));
                        }
                    }
                } else {
                    issues.push(McpConfigDiagnostic::invalid(
                        os_key,
                        format!("`{os_key}` override must be a JSON object"),
                        None,
                    ));
                }
            }
        }

        let os_cfg = os_override_key
            .and_then(|k| cfg.get(k))
            .and_then(Value::as_object);

        let enabled = match cfg.get("enabled") {
            None => true,
            Some(v) => match v.as_bool() {
                Some(b) => b,
                None => {
                    issues.push(McpConfigDiagnostic::invalid(
                        "enabled",
                        "`enabled` must be a boolean (`true` or `false`)",
                        None,
                    ));
                    false
                }
            },
        };

        let read_json_str_strict = |obj: &serde_json::Map<String, Value>,
                                    key: &str,
                                    issues: &mut Vec<McpConfigDiagnostic>|
         -> String {
            match obj.get(key) {
                None => String::new(),
                Some(v) => match v.as_str() {
                    Some(s) => s.trim().to_string(),
                    None => {
                        issues.push(McpConfigDiagnostic::invalid(
                            key,
                            format!("`{key}` must be a string"),
                            None,
                        ));
                        String::new()
                    }
                },
            }
        };

        let json_string_array_strict = |obj: &serde_json::Map<String, Value>,
                                        key: &str,
                                        issues: &mut Vec<McpConfigDiagnostic>|
         -> Vec<String> {
            let Some(raw) = obj.get(key) else {
                return Vec::new();
            };
            let Some(arr) = raw.as_array() else {
                issues.push(McpConfigDiagnostic::invalid(
                    key,
                    format!("`{key}` must be an array of strings"),
                    None,
                ));
                return Vec::new();
            };
            let mut out = Vec::with_capacity(arr.len());
            for (idx, item) in arr.iter().enumerate() {
                if let Some(s) = item.as_str() {
                    out.push(s.to_string());
                } else {
                    issues.push(McpConfigDiagnostic::invalid(
                        format!("{key}[{idx}]"),
                        format!("`{key}[{idx}]` must be a string"),
                        None,
                    ));
                }
            }
            out
        };

        let url = read_json_str_strict(cfg, "url", &mut issues);
        let base_command = read_json_str_strict(cfg, "command", &mut issues);
        let raw_command = if let Some(os_map) = os_cfg.filter(|o| o.contains_key("command")) {
            read_json_str_strict(os_map, "command", &mut issues)
        } else {
            base_command
        };
        let command = resolve_plugin_path(&raw_command);

        let (declared_type, transport_field) = if cfg.contains_key("transport") {
            (
                read_json_str_strict(cfg, "transport", &mut issues),
                "transport",
            )
        } else {
            (read_json_str_strict(cfg, "type", &mut issues), "type")
        };
        let transport = parse_declared_transport_strict(
            &declared_type,
            transport_field,
            !url.is_empty(),
            &mut issues,
        );

        let raw_args = if let Some(os_map) = os_cfg.filter(|o| o.contains_key("args")) {
            json_string_array_strict(os_map, "args", &mut issues)
        } else {
            json_string_array_strict(cfg, "args", &mut issues)
        };
        let args: Vec<String> = raw_args
            .into_iter()
            .map(|arg| resolve_plugin_path(&arg))
            .collect();

        let mut env = HashMap::new();
        if let Some(env_val) = cfg.get("env") {
            if let Some(env_tbl) = env_val.as_object() {
                for (k, v) in env_tbl {
                    if let Some(s) = v.as_str() {
                        env.insert(k.clone(), expand_plugin_root(s));
                    } else {
                        issues.push(McpConfigDiagnostic::invalid(
                            format!("env.{k}"),
                            format!("`env.{k}` must be a string"),
                            None,
                        ));
                    }
                }
            } else {
                issues.push(McpConfigDiagnostic::invalid(
                    "env",
                    "`env` must be an object of string key-value pairs",
                    None,
                ));
            }
        }

        let mut headers = HashMap::new();
        for header_key in ["http_headers", "headers"] {
            if let Some(hdr_val) = cfg.get(header_key) {
                if let Some(hdr_tbl) = hdr_val.as_object() {
                    for (k, v) in hdr_tbl {
                        if let Some(s) = v.as_str() {
                            headers.insert(k.clone(), s.to_string());
                        } else {
                            issues.push(McpConfigDiagnostic::invalid(
                                format!("{header_key}.{k}"),
                                format!("`{header_key}.{k}` must be a string"),
                                None,
                            ));
                        }
                    }
                } else {
                    issues.push(McpConfigDiagnostic::invalid(
                        header_key,
                        format!("`{header_key}` must be an object of string headers"),
                        None,
                    ));
                }
            }
        }

        let raw_cwd = read_json_str_strict(cfg, "cwd", &mut issues);
        let cwd = (!raw_cwd.is_empty()).then(|| {
            let expanded = expand_plugin_root(&raw_cwd);
            let p = PathBuf::from(&expanded);
            if p.is_relative() {
                if let Some(base) = base_dir {
                    return base.join(p).display().to_string();
                }
            }
            expanded
        });

        let read_json_u64_strict =
            |key: &str, issues: &mut Vec<McpConfigDiagnostic>| -> Option<u64> {
                let v = cfg.get(key)?;
                match v.as_u64() {
                    Some(n) if n > 0 => Some(n),
                    _ => {
                        issues.push(McpConfigDiagnostic::invalid(
                            key,
                            format!("`{key}` must be a positive integer"),
                            None,
                        ));
                        None
                    }
                }
            };

        let startup_timeout_sec = read_json_u64_strict("startup_timeout_sec", &mut issues);
        let timeout_ms = read_json_u64_strict("timeoutMs", &mut issues)
            .or_else(|| read_json_u64_strict("timeout_ms", &mut issues));
        let tool_timeout_sec = read_json_u64_strict("tool_timeout_sec", &mut issues)
            .or_else(|| timeout_ms.map(|ms| ms.saturating_add(999) / 1000));

        let protocol_version = if cfg.contains_key("protocolVersion") {
            let raw = read_json_str_strict(cfg, "protocolVersion", &mut issues);
            validate_protocol_version_strict(&raw, "protocolVersion", &mut issues)
        } else if cfg.contains_key("protocol_version") {
            let raw = read_json_str_strict(cfg, "protocol_version", &mut issues);
            validate_protocol_version_strict(&raw, "protocol_version", &mut issues)
        } else {
            None
        };

        let oauth = if let Some(oauth_val) = cfg.get("oauth") {
            if let Some(o) = oauth_val.as_object() {
                for ok in o.keys() {
                    if !KNOWN_MCP_OAUTH_FIELDS.contains(&ok.as_str()) {
                        let sug = suggest_known_mcp_field(ok, KNOWN_MCP_OAUTH_FIELDS);
                        issues.push(McpConfigDiagnostic::invalid(
                            format!("oauth.{ok}"),
                            format!("Unknown OAuth field `{ok}`"),
                            sug,
                        ));
                    }
                }
                match o
                    .get("client_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(client_id) => {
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
                            client_id: client_id.to_string(),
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
                    }
                    None => {
                        issues.push(McpConfigDiagnostic::invalid(
                            "oauth.client_id",
                            "`oauth.client_id` is required when `oauth` is configured",
                            None,
                        ));
                        None
                    }
                }
            } else {
                issues.push(McpConfigDiagnostic::invalid(
                    "oauth",
                    "`oauth` must be a JSON object",
                    None,
                ));
                None
            }
        } else {
            None
        };

        let default_tools_approval_mode = match cfg.get("default_tools_approval_mode") {
            None => None,
            Some(v) => match v.as_str().and_then(McpToolApprovalMode::parse) {
                Some(mode) => Some(mode),
                None => {
                    issues.push(McpConfigDiagnostic::invalid(
                        "default_tools_approval_mode",
                        "`default_tools_approval_mode` must be `approve`, `prompt`, or `deny`",
                        None,
                    ));
                    None
                }
            },
        };

        let mut tool_approval_modes = HashMap::new();
        if let Some(tools_val) = cfg.get("tools") {
            if let Some(tools_obj) = tools_val.as_object() {
                for (tname, tval) in tools_obj {
                    if let Some(tobj) = tval.as_object() {
                        for tk in tobj.keys() {
                            if !KNOWN_MCP_TOOL_RULE_FIELDS.contains(&tk.as_str()) {
                                let sug = suggest_known_mcp_field(tk, KNOWN_MCP_TOOL_RULE_FIELDS);
                                issues.push(McpConfigDiagnostic::invalid(
                                    format!("tools.{tname}.{tk}"),
                                    format!("Unknown tool rule field `{tk}`"),
                                    sug,
                                ));
                            }
                        }
                        if let Some(ap_val) = tobj.get("approval_mode") {
                            if let Some(mode) = ap_val.as_str().and_then(McpToolApprovalMode::parse)
                            {
                                tool_approval_modes.insert(tname.clone(), mode);
                            } else {
                                issues.push(McpConfigDiagnostic::invalid(
                                    format!("tools.{tname}.approval_mode"),
                                    "Tool `approval_mode` must be `approve`, `prompt`, or `deny`",
                                    None,
                                ));
                            }
                        }
                    } else {
                        issues.push(McpConfigDiagnostic::invalid(
                            format!("tools.{tname}"),
                            format!("`tools.{tname}` must be a JSON object"),
                            None,
                        ));
                    }
                }
            } else {
                issues.push(McpConfigDiagnostic::invalid(
                    "tools",
                    "`tools` must be a JSON object",
                    None,
                ));
            }
        }

        if url.is_empty() && command.is_empty() && issues.is_empty() {
            issues.push(McpConfigDiagnostic::invalid(
                "command",
                "MCP server must specify either `command` (stdio) or `url` (http/sse)",
                None,
            ));
        }

        let disabled_tools = json_string_array_strict(cfg, "disabled_tools", &mut issues);
        let enabled_tools = json_string_array_strict(cfg, "enabled_tools", &mut issues);
        let env_vars = json_string_array_strict(cfg, "env_vars", &mut issues);

        let mut server = McpServerConfig {
            id: resolve_server_id(name),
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
            protocol_version,
            oauth,
            source: Some(source_tag.to_string()),
            default_tools_approval_mode,
            tool_approval_modes,
            secret_env_bindings: HashMap::new(),
            config_issues: issues,
        };

        if is_private_codex_host_mcp(name, &server) {
            result.skipped_private.push((
                name.clone(),
                "Requires private ChatGPT.app host runtime".into(),
            ));
            continue;
        }

        let full_issues = server.validate_runtime_config();
        server.config_issues = full_issues;
        if !server.config_issues.is_empty() {
            result
                .invalid_servers
                .push((name.clone(), server.config_issues.clone()));
        }
        result.servers.push(server);
    }
    result.servers.sort_by(|a, b| a.name.cmp(&b.name));
    result.invalid_servers.sort_by(|a, b| a.0.cmp(&b.0));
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
    let invalid_servers = servers
        .iter()
        .filter(|s| !s.config_issues.is_empty())
        .map(|s| (s.name.clone(), s.config_issues.clone()))
        .collect();
    McpDiscoveryResult {
        servers,
        skipped_private,
        invalid_servers,
    }
}

pub fn parse_antigravity_mcp_permission_token(raw: &str) -> Option<(&str, &str)> {
    let inner = raw.trim().strip_prefix("mcp(")?.strip_suffix(')')?.trim();
    let (srv, tool) = inner.split_once('/')?;
    let srv = srv.trim();
    let tool = tool.trim();
    (!srv.is_empty() && !tool.is_empty()).then_some((srv, tool))
}

pub fn apply_antigravity_settings_permissions(
    servers: &mut [McpServerConfig],
    raw_settings_json: &str,
) {
    let Ok(doc) = serde_json::from_str::<Value>(raw_settings_json) else {
        return;
    };
    let Some(perms) = doc.get("permissions").and_then(Value::as_object) else {
        return;
    };
    let apply_list = |servers: &mut [McpServerConfig], key: &str, mode: McpToolApprovalMode| {
        let Some(arr) = perms.get(key).and_then(Value::as_array) else {
            return;
        };
        for item in arr.iter().filter_map(Value::as_str) {
            let Some((srv_pat, tool_pat)) = parse_antigravity_mcp_permission_token(item) else {
                continue;
            };
            for srv in servers.iter_mut() {
                if srv_pat != "*"
                    && !srv.name.eq_ignore_ascii_case(srv_pat)
                    && !srv.id.eq_ignore_ascii_case(srv_pat)
                {
                    continue;
                }
                if tool_pat == "*" {
                    srv.default_tools_approval_mode = Some(mode);
                    if mode == McpToolApprovalMode::Deny {
                        srv.tool_approval_modes.clear();
                    }
                } else {
                    srv.tool_approval_modes.insert(tool_pat.to_string(), mode);
                }
            }
        }
    };
    apply_list(servers, "allow", McpToolApprovalMode::Approve);
    apply_list(servers, "deny", McpToolApprovalMode::Deny);
}

pub fn discover_antigravity_mcp_servers(gemini_home: &Path) -> McpDiscoveryResult {
    let cfg_path = gemini_home.join("config").join("mcp_config.json");
    let Some(raw) = read_mcp_config_bounded(&cfg_path) else {
        return McpDiscoveryResult::default();
    };
    let mut report = parse_mcp_json(&raw, Some(gemini_home), "antigravity_mcp_json");
    let settings_path = gemini_home.join("antigravity-cli").join("settings.json");
    if let Some(settings_raw) = read_mcp_config_bounded(&settings_path) {
        apply_antigravity_settings_permissions(&mut report.servers, &settings_raw);
    }
    for srv in &mut report.servers {
        if srv.id == "cua-driver" || srv.name.eq_ignore_ascii_case("cua-driver") {
            srv.tool_timeout_sec.get_or_insert(180);
            if srv.default_tools_approval_mode != Some(McpToolApprovalMode::Deny) {
                srv.tool_approval_modes
                    .entry("run_script".into())
                    .or_insert(McpToolApprovalMode::Prompt);
            }
        }
    }
    report
}
