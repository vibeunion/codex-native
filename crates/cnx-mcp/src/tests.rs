use super::*;
use cnx_protocol::tool::{Tool, ToolRegistry};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::io::AsyncReadExt;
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
                    } else if tool_name == "get_window_state" {
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [
                                    { "type": "text", "text": "Window Contacts (pid 39181)" },
                                    { "type": "image", "mimeType": "image/jpeg", "data": "AQID" }
                                ],
                                "structuredContent": {
                                    "pid": 39181,
                                    "window_id": 860,
                                    "elements": [{ "element_token": "s00000003:7", "role": "AXTextField" }]
                                }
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

    let cua_out = client
        .call_tool("get_window_state", json!({"pid": 39181, "window_id": 860}))
        .await
        .unwrap();
    assert!(cua_out.text.contains("Window Contacts (pid 39181)"));
    assert!(cua_out.text.contains("[structuredContent]"));
    assert!(cua_out.text.contains("s00000003:7"));
    assert_eq!(cua_out.images.len(), 1);

    assert!(client.call_tool("fail_tool", json!({})).await.is_err());
    drop(client);
    server.abort();
}

#[test]
fn builtin_mcp_presets_include_cua_driver_playwright_and_chrome_devtools() {
    let presets = builtin_presets();
    let cua = presets
        .iter()
        .find(|p| p.id == "cua-driver")
        .expect("cua-driver preset");
    assert_eq!(cua.command, "cua-driver");
    assert_eq!(cua.args, vec!["mcp"]);
    assert_eq!(cua.tool_timeout_sec, Some(180));
    assert_eq!(
        cua.default_tools_approval_mode,
        Some(McpToolApprovalMode::Approve)
    );
    assert_eq!(
        cua.tool_approval_modes.get("run_script"),
        Some(&McpToolApprovalMode::Prompt)
    );
    assert!(presets.iter().any(|p| p.id == "playwright"));
    assert!(presets.iter().any(|p| p.id == "chrome-devtools"));
    assert!(presets.iter().any(|p| p.id == "midscene"));
    assert!(presets.iter().any(|p| p.id == "browser-use"));
}

#[test]
fn discovers_antigravity_mcp_config_and_permission_allow_rules() {
    let gemini_home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(gemini_home.path().join("config")).unwrap();
    std::fs::create_dir_all(gemini_home.path().join("antigravity-cli")).unwrap();
    std::fs::write(
        gemini_home.path().join("config/mcp_config.json"),
        r#"{
            "mcpServers": {
                "cua-driver": {
                    "command": "/Users/demo/.local/bin/cua-driver",
                    "args": ["mcp"]
                }
            }
        }"#,
    )
    .unwrap();
    std::fs::write(
        gemini_home.path().join("antigravity-cli/settings.json"),
        r#"{
            "modelProvider": "gemini",
            "permissions": {
                "allow": ["mcp(cua-driver/*)"]
            }
        }"#,
    )
    .unwrap();

    let discovered = discover_antigravity_mcp_servers(gemini_home.path());
    assert_eq!(discovered.servers.len(), 1);
    let srv = &discovered.servers[0];
    assert_eq!(srv.id, "cua-driver");
    assert_eq!(srv.command, "/Users/demo/.local/bin/cua-driver");
    assert_eq!(srv.args, vec!["mcp"]);
    assert_eq!(srv.tool_timeout_sec, Some(180));
    assert_eq!(
        srv.default_tools_approval_mode,
        Some(McpToolApprovalMode::Approve)
    );
    assert_eq!(
        srv.tool_approval_modes.get("run_script"),
        Some(&McpToolApprovalMode::Prompt)
    );
}

#[test]
fn antigravity_wildcard_deny_is_not_bypassed_by_cua_run_script_default() {
    let gemini_home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(gemini_home.path().join("config")).unwrap();
    std::fs::create_dir_all(gemini_home.path().join("antigravity-cli")).unwrap();
    std::fs::write(
        gemini_home.path().join("config/mcp_config.json"),
        r#"{
            "mcpServers": {
                "cua-driver": {
                    "command": "/Users/demo/.local/bin/cua-driver",
                    "args": ["mcp"]
                }
            }
        }"#,
    )
    .unwrap();
    std::fs::write(
        gemini_home.path().join("antigravity-cli/settings.json"),
        r#"{
            "permissions": {
                "allow": ["mcp(cua-driver/run_script)"],
                "deny": ["mcp(cua-driver/*)"]
            }
        }"#,
    )
    .unwrap();

    let discovered = discover_antigravity_mcp_servers(gemini_home.path());
    assert_eq!(discovered.servers.len(), 1);
    let srv = &discovered.servers[0];
    assert_eq!(
        srv.default_tools_approval_mode,
        Some(McpToolApprovalMode::Deny)
    );
    assert!(srv.tool_approval_modes.is_empty());
}

#[test]
fn parses_sse_jsonrpc_and_codex_mcp_toml() {
    let sse = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{\"tools\":[{\"name\":\"list_prs\"}]}}\n\n";
    let res = parse_jsonrpc_http_or_sse_body(sse, 7, "tools/list").unwrap();
    assert_eq!(res["tools"][0]["name"], "list_prs");

    let toml_src = r#"
[mcp_servers.github]
url = "https://api.githubcopilot.com/mcp/"
http_headers = { "X-Custom" = "1" }
disabled_tools = ["delete_repo"]

[mcp_servers.sqlite]
command = "uvx"
args = ["mcp-server-sqlite", "--db-path", "test.db"]
"#;
    let parsed = parse_codex_mcp_toml(toml_src);
    assert_eq!(parsed.len(), 2);
    let gh = parsed.iter().find(|s| s.name == "github").unwrap();
    assert_eq!(gh.transport, McpTransport::StreamableHttp);
    assert_eq!(gh.disabled_tools, vec!["delete_repo"]);
    let sq = parsed.iter().find(|s| s.name == "sqlite").unwrap();
    assert_eq!(sq.transport, McpTransport::Stdio);
    assert_eq!(sq.command, "uvx");
}

#[test]
fn builtin_catalog_has_categorized_presets_and_parses_github_search() {
    let catalog = builtin_catalog();
    assert!(catalog.len() >= 16);
    let mut ids = std::collections::HashSet::new();
    for entry in &catalog {
        assert!(!entry.category.is_empty());
        assert!(!entry.config.id.is_empty());
        assert!(
            ids.insert(entry.config.id.clone()),
            "duplicate id {}",
            entry.config.id
        );
    }
    assert!(ids.contains("github"));
    assert!(ids.contains("postgres"));
    assert!(ids.contains("docker"));

    let raw = r#"{
        "items": [
            {
                "name": "mcp-postgres",
                "full_name": "acme/mcp-postgres",
                "description": "Postgres MCP server",
                "html_url": "https://github.com/acme/mcp-postgres",
                "stargazers_count": 420
            }
        ]
    }"#;
    let results = parse_github_mcp_search_json(raw).unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].config.id, "gh-acme-mcp-postgres");
    assert!(results[0].description.contains("420"));
}

#[test]
fn parses_full_codex_mcp_fields_filters_private_and_merges_mcp_json() {
    let toml_src = r#"
[mcp_servers.node_repl]
command = "/Applications/ChatGPT.app/Contents/Resources/cua_node/bin/node_repl"
env_vars = ["BROWSER_USE_ACCESS_PIPE_PATH"]

[mcp_servers.svadmin-vibe]
command = "node"
args = ["/tmp/svadmin/index.js", "vibe", "mcp"]
cwd = "/tmp/svadmin"
env_vars = ["HOME", "PATH"]
enabled_tools = ["svadmin_vibe_search", "svadmin_vibe_inspect"]
disabled_tools = ["svadmin_vibe_inspect"]
startup_timeout_sec = 45
tool_timeout_sec = 120
"#;
    let report = parse_codex_mcp_toml_with_report(toml_src);
    assert_eq!(report.skipped_private.len(), 1);
    assert_eq!(report.skipped_private[0].0, "node_repl");
    assert_eq!(report.servers.len(), 1);
    let sv = &report.servers[0];
    assert_eq!(sv.name, "svadmin-vibe");
    assert_eq!(sv.cwd.as_deref(), Some("/tmp/svadmin"));
    assert_eq!(sv.env_vars, vec!["HOME", "PATH"]);
    assert_eq!(
        sv.enabled_tools,
        vec!["svadmin_vibe_search", "svadmin_vibe_inspect"]
    );
    assert_eq!(sv.disabled_tools, vec!["svadmin_vibe_inspect"]);
    assert_eq!(sv.startup_timeout_sec, Some(45));
    assert_eq!(sv.tool_timeout_sec, Some(120));

    let ws = tempfile::tempdir().unwrap();
    let codex_home = tempfile::tempdir().unwrap();
    std::fs::write(codex_home.path().join("config.toml"), toml_src).unwrap();
    std::fs::write(
        ws.path().join(".mcp.json"),
        r#"{
            "mcpServers": {
                "github": {
                    "type": "http",
                    "url": "https://api.githubcopilot.com/mcp/",
                    "oauth": {
                        "client_id": "Iv23liTest",
                        "callback_port": 12799,
                        "callback_url": "http://127.0.0.1:12799/callback/abc"
                    }
                },
                "local-helper": {
                    "command": "node",
                    "args": ["helper.js"],
                    "cwd": "./scripts"
                }
            }
        }"#,
    )
    .unwrap();

    let merged = discover_all_mcp_servers(ws.path(), Some(codex_home.path()));
    assert_eq!(merged.skipped_private.len(), 1);
    assert_eq!(merged.servers.len(), 3);
    let gh = merged.servers.iter().find(|s| s.name == "github").unwrap();
    assert_eq!(gh.transport, McpTransport::StreamableHttp);
    assert_eq!(gh.oauth.as_ref().unwrap().client_id, "Iv23liTest");
    assert_eq!(gh.oauth.as_ref().unwrap().callback_port, Some(12799));
    let local = merged
        .servers
        .iter()
        .find(|s| s.name == "local-helper")
        .unwrap();
    assert!(local.cwd.as_deref().unwrap().ends_with("scripts"));
}

#[tokio::test]
async fn mcp_stdio_client_lists_and_reads_resources_and_prompts() {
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
                    "jsonrpc": "2.0", "id": id,
                    "result": { "protocolVersion": "2024-11-05", "capabilities": {} }
                }),
                "resources/list" => json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "resources": [{
                            "uri": "memo://notes",
                            "name": "Notes",
                            "description": "Workspace notes",
                            "mimeType": "text/plain"
                        }]
                    }
                }),
                "resources/read" => json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "contents": [{
                            "uri": req["params"]["uri"],
                            "mimeType": "text/plain",
                            "text": "hello resource body"
                        }]
                    }
                }),
                "prompts/list" => json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "prompts": [{
                            "name": "summarize",
                            "description": "Summarize text",
                            "arguments": [{ "name": "topic", "required": true }]
                        }]
                    }
                }),
                "prompts/get" => json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "description": "Summarize prompt",
                        "messages": [{
                            "role": "user",
                            "content": { "type": "text", "text": "Please summarize topic" }
                        }]
                    }
                }),
                _ => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            };
            writer
                .write_all(format!("{resp}\n").as_bytes())
                .await
                .unwrap();
            writer.flush().await.unwrap();
        }
    });

    let client =
        McpStdioClient::from_streams_and_init(Box::new(client_read), Box::new(client_write))
            .await
            .unwrap();

    let resources = client.list_resources().await.unwrap();
    assert_eq!(resources.len(), 1);
    assert_eq!(resources[0].uri, "memo://notes");

    let read_res = client.read_resource("memo://notes").await.unwrap();
    assert_eq!(read_res[0].text.as_deref(), Some("hello resource body"));

    let prompts = client.list_prompts().await.unwrap();
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0].name, "summarize");
    assert!(prompts[0].arguments[0].required);

    let (desc, msgs) = client
        .get_prompt(
            "summarize",
            HashMap::from([("topic".into(), "rust".into())]),
        )
        .await
        .unwrap();
    assert_eq!(desc.as_deref(), Some("Summarize prompt"));
    assert_eq!(msgs[0].text, "Please summarize topic");
    server.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn stdio_spawn_captures_stderr_diagnostics_on_early_exit() {
    let cfg = McpServerConfig {
        id: "bad-mcp".into(),
        name: "Bad MCP".into(),
        command: "sh".into(),
        args: vec!["-c".into(), "echo 'missing module xyz' >&2; exit 1".into()],
        ..Default::default()
    };
    let err = McpStdioClient::spawn(&cfg).await.err().unwrap();
    let msg = format!("{err:#}");
    assert!(
        msg.contains("missing module xyz"),
        "expected stderr in error, got: {msg}"
    );
}

#[test]
fn parses_tool_level_approval_modes_in_toml_and_mcp_json() {
    let toml_src = r#"
[mcp_servers.docs]
command = "npx"
args = ["docs-mcp"]
default_tools_approval_mode = "approve"

[mcp_servers.docs.tools.delete_doc]
approval_mode = "prompt"
"#;
    let parsed = parse_codex_mcp_toml(toml_src);
    assert_eq!(parsed.len(), 1);
    assert_eq!(
        parsed[0].default_tools_approval_mode,
        Some(McpToolApprovalMode::Approve)
    );
    assert_eq!(
        parsed[0].tool_approval_modes.get("delete_doc"),
        Some(&McpToolApprovalMode::Prompt)
    );

    let json_src = r#"{
        "mcpServers": {
            "app": {
                "command": "node",
                "args": ["srv.js"],
                "default_tools_approval_mode": "approve",
                "tools": {
                    "delete_thread": { "approval_mode": "deny" }
                }
            }
        }
    }"#;
    let rep = parse_mcp_json(json_src, None, "codex_plugin:demo");
    assert_eq!(rep.servers.len(), 1);
    assert_eq!(
        rep.servers[0].default_tools_approval_mode,
        Some(McpToolApprovalMode::Approve)
    );
    assert_eq!(
        rep.servers[0].tool_approval_modes.get("delete_thread"),
        Some(&McpToolApprovalMode::Deny)
    );
}

#[test]
fn parses_sse_transport_and_mcp_slash_invocation() {
    let toml_src = r#"
[mcp_servers.legacy]
url = "https://example.com/sse"
transport = "sse"
"#;
    let parsed = parse_codex_mcp_toml(toml_src);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].transport, McpTransport::Sse);

    let json_src = r#"{
        "mcpServers": {
            "old_sse": {
                "type": "sse",
                "url": "https://example.com/events"
            }
        }
    }"#;
    let json_parsed = parse_mcp_json(json_src, None, "workspace_mcp_json");
    assert_eq!(json_parsed.servers.len(), 1);
    assert_eq!(json_parsed.servers[0].transport, McpTransport::Sse);

    let mut cfg = McpServerConfig {
        id: "gh".into(),
        name: "GitHub".into(),
        ..Default::default()
    };
    cfg.secret_env_bindings
        .insert("GITHUB_TOKEN".into(), "my_gh_secret".into());
    let mut secrets = HashMap::new();
    secrets.insert("my_gh_secret".into(), "ghp_resolved_123".into());
    let resolved = cfg.with_resolved_secrets(&secrets);
    assert_eq!(
        resolved.env.get("GITHUB_TOKEN").map(String::as_str),
        Some("ghp_resolved_123")
    );
    assert!(!cfg.env.contains_key("GITHUB_TOKEN"));

    let args_schema = vec![McpPromptArgument {
        name: "topic".into(),
        description: "Topic".into(),
        required: true,
    }];
    let kv = parse_mcp_slash_invocation(
        "/mcp:docs:summarize topic=\"rust async\" mode=brief please focus on tokio",
        &args_schema,
    )
    .unwrap();
    assert_eq!(kv.server, "docs");
    assert_eq!(kv.prompt_name, "summarize");
    assert_eq!(
        kv.arguments.get("topic").map(String::as_str),
        Some("rust async")
    );
    assert_eq!(kv.arguments.get("mode").map(String::as_str), Some("brief"));
    assert_eq!(kv.trailing_text, "please focus on tokio");

    let positional =
        parse_mcp_slash_invocation("/mcp:docs:summarize memory safety guarantees", &args_schema)
            .unwrap();
    assert_eq!(
        positional.arguments.get("topic").map(String::as_str),
        Some("memory safety guarantees")
    );
    assert!(positional.trailing_text.is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn stdio_client_detects_crash_and_auto_reconnects_transparently() {
    let temp = tempfile::tempdir().unwrap();
    let sentinel = temp.path().join("restarted.flag");
    let script_path = temp.path().join("fake_mcp.sh");
    let script = format!(
        r#"#!/bin/sh
SENTINEL="{}"
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
*'"method":"initialize"'*)
  printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":"2024-11-05","capabilities":{{}},"serverInfo":{{"name":"fake","version":"1.0"}}}}}}\n' "$id"
  ;;
*'"method":"tools/call"'*)
  if [ ! -f "$SENTINEL" ]; then
    touch "$SENTINEL"
    exit 2
  fi
  printf '{{"jsonrpc":"2.0","id":%s,"result":{{"content":[{{"type":"text","text":"recovered-ok"}}] }}}}\n' "$id"
  ;;
  esac
done
"#,
        sentinel.display()
    );
    std::fs::write(&script_path, script).unwrap();

    let cfg = McpServerConfig {
        id: "crashy".into(),
        name: "Crashy".into(),
        command: "/bin/sh".into(),
        args: vec![script_path.display().to_string()],
        ..Default::default()
    };
    let client = McpStdioClient::spawn(&cfg).await.unwrap();
    assert!(!client.is_child_exited());
    // First tools/call triggers process exit + transparent respawn/init + retry -> recovered-ok!
    let out = client.call_tool("ping", json!({})).await.unwrap();
    assert_eq!(out.text, "recovered-ok");
    assert!(!client.is_child_exited());
}

#[tokio::test]
async fn sse_client_and_streamable_http_fallback_work_end_to_end() {
    use tokio::net::TcpListener;

    async fn spawn_mock_sse_server(
        reject_direct_post_405: bool,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/sse");
        let handle = tokio::spawn(async move {
            let sse_tx_slot: Arc<
                tokio::sync::Mutex<Option<tokio::sync::mpsc::UnboundedSender<String>>>,
            > = Arc::new(tokio::sync::Mutex::new(None));
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let sse_tx_slot = sse_tx_slot.clone();
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut header_end = None;
                    let mut content_len = 0usize;
                    let mut chunk = [0u8; 4096];
                    loop {
                        let Ok(n) = stream.read(&mut chunk).await else {
                            return;
                        };
                        if n == 0 {
                            break;
                        }
                        raw.extend_from_slice(&chunk[..n]);
                        if header_end.is_none() {
                            if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                                let end = pos + 4;
                                header_end = Some(end);
                                let hdr_str = String::from_utf8_lossy(&raw[..pos]);
                                content_len = hdr_str
                                    .lines()
                                    .find_map(|line| {
                                        let (k, v) = line.split_once(':')?;
                                        k.trim()
                                            .eq_ignore_ascii_case("content-length")
                                            .then(|| v.trim().parse::<usize>().ok())
                                            .flatten()
                                    })
                                    .unwrap_or(0);
                            }
                        }
                        if let Some(end) = header_end {
                            if raw.len() >= end + content_len {
                                break;
                            }
                        }
                        if raw.len() > 1024 * 1024 {
                            return;
                        }
                    }
                    let Some(end) = header_end else {
                        return;
                    };
                    let headers = String::from_utf8_lossy(&raw[..end - 4]);
                    let first_line = headers.lines().next().unwrap_or("");
                    let body_bytes = &raw[end..(end + content_len).min(raw.len())];

                    if first_line.starts_with("POST /sse ") && reject_direct_post_405 {
                        let _ = stream
                            .write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                        let _ = stream.shutdown().await;
                        return;
                    }
                    if first_line.starts_with("GET /sse ") {
                        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
                        *sse_tx_slot.lock().await = Some(tx);
                        let _ = stream
                            .write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\nevent: endpoint\ndata: /messages?session=1\n\n",
                            )
                            .await;
                        let _ = stream.flush().await;
                        while let Some(frame) = rx.recv().await {
                            if stream.write_all(frame.as_bytes()).await.is_err() {
                                break;
                            }
                            let _ = stream.flush().await;
                        }
                        return;
                    }
                    if first_line.starts_with("POST /messages") {
                        let _ = stream
                            .write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                        let _ = stream.shutdown().await;
                        if let Ok(v) = serde_json::from_slice::<Value>(body_bytes) {
                            if let Some(id) = v.get("id").and_then(Value::as_u64) {
                                let method = v.get("method").and_then(Value::as_str).unwrap_or("");
                                let result = match method {
                                    "initialize" => {
                                        json!({"protocolVersion":"2024-11-05","capabilities":{},"serverInfo":{"name":"mock-sse","version":"1.0"}})
                                    }
                                    "tools/list" => {
                                        json!({"tools":[{"name":"echo","description":"Echo tool","inputSchema":{"type":"object"}}]})
                                    }
                                    "tools/call" => {
                                        json!({"content":[{"type":"text","text":"sse-pong"}]})
                                    }
                                    "resources/list" => json!({"resources":[]}),
                                    "prompts/list" => json!({"prompts":[]}),
                                    _ => json!({}),
                                };
                                let msg = json!({"jsonrpc":"2.0","id":id,"result":result});
                                let frame = format!("event: message\ndata: {msg}\n\n");
                                if let Some(tx) = sse_tx_slot.lock().await.as_ref() {
                                    let _ = tx.send(frame);
                                }
                            }
                        }
                    }
                });
            }
        });
        (url, handle)
    }

    // Direct Legacy SSE client test
    let (sse_url, h1) = spawn_mock_sse_server(false).await;
    let cfg = McpServerConfig {
        id: "legacy-sse".into(),
        name: "Legacy SSE".into(),
        url: sse_url,
        transport: McpTransport::Sse,
        ..Default::default()
    };
    let client = McpSseClient::connect(&cfg).await.unwrap();
    let tools = client.list_tools().await.unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "echo");
    let call = client.call_tool("echo", json!({})).await.unwrap();
    assert_eq!(call.text, "sse-pong");
    drop(client);
    h1.abort();

    // StreamableHttp -> Legacy SSE auto-fallback on HTTP 405
    let (fb_url, h2) = spawn_mock_sse_server(true).await;
    let mgr = McpManager::new();
    let fb_cfg = McpServerConfig {
        id: "auto-fb".into(),
        name: "Auto Fallback".into(),
        url: fb_url,
        transport: McpTransport::StreamableHttp,
        enabled: true,
        ..Default::default()
    };
    let connected_tools = mgr.connect_server(fb_cfg).await.unwrap();
    assert_eq!(connected_tools.len(), 1);
    let out = mgr
        .call_server_tool("auto-fb", "echo", json!({}))
        .await
        .unwrap();
    assert_eq!(out.text, "sse-pong");
    mgr.disconnect_server("auto-fb");
    h2.abort();
}

#[test]
fn parse_mcp_json_applies_os_specific_command_and_args_overrides() {
    let raw = r#"{
        "mcpServers": {
            "openxml-word": {
                "command": "sh",
                "args": ["${CODEX_PLUGIN_ROOT}/scripts/cnx-openxml.sh", "mcp"],
                "windows": {
                    "command": "powershell.exe",
                    "args": ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "${CODEX_PLUGIN_ROOT}/scripts/cnx-openxml.ps1", "mcp"]
                }
            }
        }
    }"#;
    let base = std::path::Path::new("/plugins/openxml-word");
    let mac = discovery::parse_mcp_json_for_os(
        raw,
        Some(base),
        "codex_plugin:openxml-word@curated",
        "macos",
    );
    assert_eq!(mac.servers.len(), 1);
    assert_eq!(mac.servers[0].command, "sh");
    assert_eq!(
        mac.servers[0].args,
        vec!["/plugins/openxml-word/scripts/cnx-openxml.sh", "mcp"]
    );

    let win = discovery::parse_mcp_json_for_os(
        raw,
        Some(base),
        "codex_plugin:openxml-word@curated",
        "windows",
    );
    assert_eq!(win.servers.len(), 1);
    assert_eq!(win.servers[0].command, "powershell.exe");
    assert_eq!(
        win.servers[0].args[4],
        "/plugins/openxml-word/scripts/cnx-openxml.ps1"
    );
}

#[tokio::test]
async fn strict_mcp_schema_isolates_invalid_servers_and_normalizes_legacy_fields() {
    let toml_src = r#"
[mcp_servers.healthy_remote]
type = "remote"
url = "https://mcp.example.com/v1"
http_headers = { "X-Legacy" = "1", "X-Override" = "old" }
headers = { "X-Override" = "new" }
timeoutMs = 4500
protocolVersion = "2026-07-28"

[mcp_servers.typo_stdio]
commnd = "npx"
args = "-y @playwright/mcp"
timeOut = 30
"#;
    let report = parse_codex_mcp_toml_with_report(toml_src);
    assert_eq!(report.servers.len(), 2);
    assert_eq!(report.invalid_servers.len(), 1);
    assert_eq!(report.invalid_servers[0].0, "typo_stdio");

    let healthy = report
        .servers
        .iter()
        .find(|s| s.name == "healthy_remote")
        .unwrap();
    assert!(healthy.is_config_valid());
    assert_eq!(healthy.transport, McpTransport::StreamableHttp);
    assert_eq!(
        healthy.headers.get("X-Legacy").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        healthy.headers.get("X-Override").map(String::as_str),
        Some("new")
    );
    assert_eq!(healthy.tool_timeout_sec, Some(5));
    assert_eq!(healthy.protocol_version.as_deref(), Some("2026-07-28"));

    let broken = report
        .servers
        .iter()
        .find(|s| s.name == "typo_stdio")
        .unwrap();
    assert!(!broken.is_config_valid());
    assert!(broken.config_issues.iter().any(|d| {
        d.code == "config_mcp_server_invalid"
            && d.field == "commnd"
            && d.suggestion.as_deref() == Some("command")
    }));
    assert!(broken.config_issues.iter().any(|d| d.field == "args"));

    let json_src = r#"{
        "mcpServers": {
            "bad_proto": {
                "type": "http",
                "url": "https://api.example.com/mcp",
                "protocolVersion": "1999-01-01"
            },
            "good_stdio": {
                "command": "echo",
                "args": ["ok"]
            }
        }
    }"#;
    let jrep = parse_mcp_json(json_src, None, "workspace_mcp_json");
    assert_eq!(jrep.servers.len(), 2);
    assert_eq!(jrep.invalid_servers.len(), 1);
    assert_eq!(jrep.invalid_servers[0].0, "bad_proto");
    let good = jrep
        .servers
        .iter()
        .find(|s| s.name == "good_stdio")
        .unwrap();
    assert!(good.is_config_valid());

    let mgr = Arc::new(McpManager::new());
    let err = mgr
        .boot_server_smart(
            broken.clone(),
            Some(vec![McpToolDescriptor {
                name: "stale_cached".into(),
                description: "must not load when config invalid".into(),
                input_schema: json!({"type": "object"}),
            }]),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("config_mcp_server_invalid"));
    assert!(matches!(
        mgr.status(&broken.id),
        McpServerStatus::InvalidConfig(ref issues) if !issues.is_empty()
    ));
}
