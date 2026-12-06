//! Standard MCP (Model Context Protocol 2024-11-05) stdio JSON-RPC 2.0 server
//! exposing `codex` and `codex-reply` tools for external clients (Claude Code, Cursor, Windsurf).

use anyhow::Result;
use pi_agent_core::cli_handoff::{
    default_shared_sessions_dir, load_shared_session, save_shared_session,
};
use pi_agent_core::runtime::PolicyProfile;
use pi_agent_core::sandbox::{SandboxConfig, SandboxMode};
use pi_agent_core::session::Session;
use pi_agent_core::types::{AgentEvent, Message, ModelConfig, Role};
use pi_agent_core::PiAgent;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Mutex;

async fn run_git_output_bounded(
    workspace: &Path,
    args: &[&str],
    timeout: Duration,
) -> Option<String> {
    const MAX_MCP_GIT_BYTES: usize = 256 * 1024;
    let mut cmd = tokio::process::Command::new("git");
    cmd.args(args)
        .current_dir(workspace)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    tokio::time::timeout(timeout, async move {
        let mut out = Vec::with_capacity(8192);
        let mut buf = [0u8; 8192];
        let mut hit_cap = false;
        loop {
            let n = stdout.read(&mut buf).await.ok()?;
            if n == 0 {
                break;
            }
            let remaining = MAX_MCP_GIT_BYTES.saturating_sub(out.len());
            if remaining == 0 {
                hit_cap = true;
                break;
            }
            let take = n.min(remaining);
            out.extend_from_slice(&buf[..take]);
            if take < n {
                hit_cap = true;
                break;
            }
        }
        if hit_cap {
            return Some(String::from_utf8_lossy(&out).into_owned());
        }
        let status = child.wait().await.ok()?;
        if !status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&out).into_owned())
    })
    .await
    .ok()
    .flatten()
}

#[derive(Clone)]
pub struct McpServerState {
    pub default_workspace: PathBuf,
    pub default_model: ModelConfig,
    pub sandbox: SandboxConfig,
    pub policy: PolicyProfile,
    pub sessions_dir: PathBuf,
    run_lock: Arc<Mutex<()>>,
}

impl McpServerState {
    pub fn new(
        default_workspace: PathBuf,
        default_model: ModelConfig,
        sandbox: SandboxConfig,
        policy: PolicyProfile,
    ) -> Self {
        Self {
            default_workspace,
            default_model,
            sandbox,
            policy,
            sessions_dir: default_shared_sessions_dir(),
            run_lock: Arc::new(Mutex::new(())),
        }
    }
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn jsonrpc_err(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        },
    })
}

fn parse_sandbox_arg(raw: Option<&str>, fallback: SandboxConfig) -> SandboxConfig {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("read_only" | "readonly" | "read-only") => SandboxConfig {
            mode: SandboxMode::ReadOnly,
            allow_network: false,
            ..fallback
        },
        Some("danger_full_access" | "full_access" | "danger-full-access" | "full") => {
            SandboxConfig {
                mode: SandboxMode::FullAccess,
                allow_network: true,
                ..fallback
            }
        }
        Some("workspace_write" | "workspace-write") => SandboxConfig {
            mode: SandboxMode::WorkspaceWrite,
            ..fallback
        },
        _ => fallback,
    }
}

async fn execute_codex_turn(
    state: &McpServerState,
    mut session: Session,
    workspace: PathBuf,
    model_cfg: ModelConfig,
    sandbox: SandboxConfig,
    prompt: &str,
) -> Result<(String, String, String)> {
    let _guard = state.run_lock.lock().await;
    session.messages.push(Message::user(prompt));

    let mut agent = PiAgent::with_profile(&workspace, model_cfg, state.policy);
    agent.set_sandbox_config(sandbox);

    let (tx, mut rx) = tokio::sync::mpsc::channel::<AgentEvent>(128);
    let collector = tokio::spawn(async move {
        let mut assistant_text = String::new();
        while let Some(ev) = rx.recv().await {
            if let AgentEvent::TextDelta(chunk) = ev {
                assistant_text.push_str(&chunk);
            }
        }
        assistant_text
    });

    agent.run_turn(&mut session.messages, tx).await?;
    let streamed_text = collector.await.unwrap_or_default();
    let final_reply = session
        .messages
        .iter()
        .rev()
        .find(|m| m.role == Role::Assistant && !m.content.trim().is_empty())
        .map(|m| m.content.clone())
        .unwrap_or(streamed_text);

    let _ = save_shared_session(&state.sessions_dir, &session);

    let diff_summary =
        run_git_output_bounded(&workspace, &["status", "--short"], Duration::from_secs(10))
            .await
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

    Ok((session.id, final_reply, diff_summary))
}

pub async fn handle_mcp_jsonrpc_request(req: Value, state: &McpServerState) -> Option<Value> {
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let id = req.get("id").cloned();
    let params = req.get("params").cloned().unwrap_or(Value::Null);

    // Notifications without `id` do not produce JSON-RPC responses.
    let id = match (method, id) {
        ("notifications/initialized" | "notifications/cancelled", _) => return None,
        (_, None) | (_, Some(Value::Null)) => return None,
        (_, Some(req_id)) => req_id,
    };

    match method {
        "initialize" => Some(jsonrpc_ok(
            id,
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": {
                        "listChanged": false
                    },
                    "resources": {
                        "listChanged": false
                    },
                    "prompts": {
                        "listChanged": false
                    }
                },
                "serverInfo": {
                    "name": "codex-native",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
        )),
        "ping" => Some(jsonrpc_ok(id, json!({}))),
        "tools/list" => Some(jsonrpc_ok(
            id,
            json!({
                "tools": [
                    {
                        "name": "codex",
                        "description": "Run a local coding agent task with workspace file/shell/LSP tools and persist a resumable thread_id.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "prompt": { "type": "string", "description": "Task or question for the Codex agent." },
                                "cwd": { "type": "string", "description": "Optional workspace directory path." },
                                "model": { "type": "string", "description": "Optional model override." },
                                "sandbox": { "type": "string", "enum": ["read-only", "workspace-write", "danger-full-access"] }
                            },
                            "required": ["prompt"]
                        }
                    },
                    {
                        "name": "codex-reply",
                        "description": "Continue an existing Codex thread by thread_id with a follow-up prompt.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "thread_id": { "type": "string", "description": "Existing thread_id returned by codex." },
                                "prompt": { "type": "string", "description": "Follow-up prompt for the existing thread." }
                            },
                            "required": ["thread_id", "prompt"]
                        }
                    }
                ]
            }),
        )),
        "tools/call" => {
            let tool_name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match tool_name {
                "codex" => {
                    let Some(prompt) = args
                        .get("prompt")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    else {
                        return Some(jsonrpc_ok(
                            id,
                            json!({
                                "content": [{ "type": "text", "text": "Missing required argument: prompt" }],
                                "isError": true
                            }),
                        ));
                    };
                    let workspace = args
                        .get("cwd")
                        .and_then(Value::as_str)
                        .map(PathBuf::from)
                        .filter(|p| p.exists())
                        .unwrap_or_else(|| state.default_workspace.clone());
                    let mut model_cfg = state.default_model.clone();
                    if let Some(m) = args
                        .get("model")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                    {
                        model_cfg.model = m.trim().to_string();
                    }
                    let sandbox = parse_sandbox_arg(
                        args.get("sandbox").and_then(Value::as_str),
                        state.sandbox.clone(),
                    );
                    let sid = format!("mcp-{}", pi_agent_core::audit_log::now_unix_secs());
                    let mut session =
                        Session::new(sid, prompt.chars().take(48).collect::<String>());
                    session.cwd = Some(workspace.display().to_string());
                    session.model = Some(model_cfg.model.clone());

                    match execute_codex_turn(state, session, workspace, model_cfg, sandbox, prompt)
                        .await
                    {
                        Ok((thread_id, response, diff_summary)) => Some(jsonrpc_ok(
                            id,
                            json!({
                                "content": [{
                                    "type": "text",
                                    "text": format!("thread_id: {thread_id}\n\n{response}"),
                                }],
                                "structuredContent": {
                                    "thread_id": thread_id,
                                    "response": response,
                                    "diff_summary": diff_summary,
                                },
                                "isError": false
                            }),
                        )),
                        Err(err) => Some(jsonrpc_ok(
                            id,
                            json!({
                                "content": [{ "type": "text", "text": format!("Error: {err:#}") }],
                                "isError": true
                            }),
                        )),
                    }
                }
                "codex-reply" => {
                    let Some(thread_id) = args
                        .get("thread_id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    else {
                        return Some(jsonrpc_ok(
                            id,
                            json!({
                                "content": [{ "type": "text", "text": "Missing required argument: thread_id" }],
                                "isError": true
                            }),
                        ));
                    };
                    let Some(prompt) = args
                        .get("prompt")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    else {
                        return Some(jsonrpc_ok(
                            id,
                            json!({
                                "content": [{ "type": "text", "text": "Missing required argument: prompt" }],
                                "isError": true
                            }),
                        ));
                    };
                    match load_shared_session(&state.sessions_dir, thread_id) {
                        Ok(session) => {
                            let workspace = session.effective_workspace(&state.default_workspace);
                            match execute_codex_turn(
                                state,
                                session,
                                workspace,
                                state.default_model.clone(),
                                state.sandbox.clone(),
                                prompt,
                            )
                            .await
                            {
                                Ok((tid, response, diff_summary)) => Some(jsonrpc_ok(
                                    id,
                                    json!({
                                        "content": [{ "type": "text", "text": response }],
                                        "structuredContent": {
                                            "thread_id": tid,
                                            "response": response,
                                            "diff_summary": diff_summary,
                                        },
                                        "isError": false
                                    }),
                                )),
                                Err(err) => Some(jsonrpc_ok(
                                    id,
                                    json!({
                                        "content": [{ "type": "text", "text": format!("Error: {err:#}") }],
                                        "isError": true
                                    }),
                                )),
                            }
                        }
                        Err(err) => Some(jsonrpc_ok(
                            id,
                            json!({
                                "content": [{ "type": "text", "text": format!("Session not found: {err:#}") }],
                                "isError": true
                            }),
                        )),
                    }
                }
                other => Some(jsonrpc_err(id, -32602, format!("Unknown tool: {other}"))),
            }
        }
        "resources/list" => Some(jsonrpc_ok(
            id,
            json!({
                "resources": [
                    {
                        "uri": "codex://workspace/agents-md",
                        "name": "Workspace Instructions (AGENTS.md)",
                        "description": "Merged AGENTS.md / CLAUDE.md instructions active in the workspace.",
                        "mimeType": "text/markdown"
                    },
                    {
                        "uri": "codex://workspace/git-diff",
                        "name": "Workspace Git Diff",
                        "description": "Current working tree and staged git diff against HEAD.",
                        "mimeType": "text/x-diff"
                    },
                    {
                        "uri": "codex://sessions/recent",
                        "name": "Recent Shared Sessions",
                        "description": "Recent Codex sessions persisted in the shared session store.",
                        "mimeType": "application/json"
                    }
                ]
            }),
        )),
        "resources/read" => {
            let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
            match uri {
                "codex://workspace/agents-md" => {
                    let ins = pi_agent_core::workspace_context::discover_instructions(
                        &state.default_workspace,
                    );
                    let text = if ins.is_empty() {
                        "No AGENTS.md instructions found.".to_string()
                    } else {
                        pi_agent_core::workspace_context::format_instructions_appendix(&ins)
                    };
                    Some(jsonrpc_ok(
                        id,
                        json!({
                            "contents": [{
                                "uri": uri,
                                "mimeType": "text/markdown",
                                "text": text,
                            }]
                        }),
                    ))
                }
                "codex://workspace/git-diff" => {
                    let raw_diff = match run_git_output_bounded(
                        &state.default_workspace,
                        &["diff", "HEAD"],
                        Duration::from_secs(10),
                    )
                    .await
                    {
                        Some(out) => Some(out),
                        None => {
                            run_git_output_bounded(
                                &state.default_workspace,
                                &["diff"],
                                Duration::from_secs(10),
                            )
                            .await
                        }
                    };
                    let diff_text = raw_diff
                        .map(|o| o.chars().take(32_000).collect::<String>())
                        .unwrap_or_default();
                    Some(jsonrpc_ok(
                        id,
                        json!({
                            "contents": [{
                                "uri": uri,
                                "mimeType": "text/x-diff",
                                "text": diff_text,
                            }]
                        }),
                    ))
                }
                "codex://sessions/recent" => {
                    let recent: Vec<Value> =
                        pi_agent_core::cli_handoff::list_shared_sessions(&state.sessions_dir)
                            .into_iter()
                            .take(20)
                            .map(|s| {
                                json!({
                                    "id": s.id,
                                    "title": s.title,
                                    "updated_at": s.updated_at,
                                    "message_count": s.messages.len(),
                                })
                            })
                            .collect();
                    let json_text =
                        serde_json::to_string_pretty(&recent).unwrap_or_else(|_| "[]".into());
                    Some(jsonrpc_ok(
                        id,
                        json!({
                            "contents": [{
                                "uri": uri,
                                "mimeType": "application/json",
                                "text": json_text,
                            }]
                        }),
                    ))
                }
                _ => Some(jsonrpc_err(
                    id,
                    -32602,
                    format!("Unknown resource URI: {uri}"),
                )),
            }
        }
        "prompts/list" => {
            let prompts = pi_agent_core::custom_prompts::discover_custom_prompts(
                &state.default_workspace,
                pi_agent_core::workspace_context::user_home_dir().as_deref(),
            );
            let list: Vec<Value> = prompts
                .into_iter()
                .map(|p| {
                    let args: Vec<Value> =
                        pi_agent_core::custom_prompts::extract_template_variables(&p.body)
                            .into_iter()
                            .map(|var| json!({ "name": var, "required": false }))
                            .collect();
                    json!({
                        "name": p.name,
                        "description": p.description_en,
                        "arguments": args,
                    })
                })
                .collect();
            Some(jsonrpc_ok(id, json!({ "prompts": list })))
        }
        "prompts/get" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let prompts = pi_agent_core::custom_prompts::discover_custom_prompts(
                &state.default_workspace,
                pi_agent_core::workspace_context::user_home_dir().as_deref(),
            );
            let sanitized = pi_agent_core::custom_prompts::sanitize_prompt_name(name);
            if let Some(p) = prompts
                .into_iter()
                .find(|p| p.name == name || p.name == sanitized)
            {
                let mut vars = std::collections::HashMap::new();
                if let Some(obj) = params.get("arguments").and_then(Value::as_object) {
                    for (k, v) in obj {
                        if let Some(s) = v.as_str() {
                            vars.insert(k.clone(), s.to_string());
                        }
                    }
                }
                let rendered =
                    pi_agent_core::custom_prompts::render_prompt_template(&p.body, &vars);
                Some(jsonrpc_ok(
                    id,
                    json!({
                        "description": p.description_en,
                        "messages": [{
                            "role": "user",
                            "content": {
                                "type": "text",
                                "text": rendered,
                            }
                        }]
                    }),
                ))
            } else {
                Some(jsonrpc_err(id, -32602, format!("Unknown prompt: {name}")))
            }
        }
        other => Some(jsonrpc_err(
            id,
            -32601,
            format!("Method not found: {other}"),
        )),
    }
}

pub async fn run_mcp_stdio_server(
    default_workspace: PathBuf,
    default_model: ModelConfig,
    sandbox: SandboxConfig,
    policy: PolicyProfile,
) -> Result<()> {
    let state = McpServerState::new(default_workspace, default_model, sandbox, policy);
    let stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let mut lines = BufReader::new(stdin).lines();

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let err_resp = jsonrpc_err(Value::Null, -32700, format!("Parse error: {err}"));
                let mut payload = serde_json::to_string(&err_resp)?;
                payload.push('\n');
                stdout.write_all(payload.as_bytes()).await?;
                stdout.flush().await?;
                continue;
            }
        };
        if let Some(resp) = handle_mcp_jsonrpc_request(req, &state).await {
            let mut payload = serde_json::to_string(&resp)?;
            payload.push('\n');
            stdout.write_all(payload.as_bytes()).await?;
            stdout.flush().await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state() -> McpServerState {
        McpServerState::new(
            std::env::temp_dir(),
            ModelConfig::default(),
            SandboxConfig::default(),
            PolicyProfile::PiBalanced,
        )
    }

    #[tokio::test]
    async fn initialize_and_tools_list_return_codex_tools() {
        let state = test_state();
        let init = handle_mcp_jsonrpc_request(
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
            &state,
        )
        .await
        .unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(init["result"]["serverInfo"]["name"], "codex-native");

        let list = handle_mcp_jsonrpc_request(
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
            &state,
        )
        .await
        .unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0]["name"], "codex");
        assert_eq!(tools[1]["name"], "codex-reply");
    }

    #[tokio::test]
    async fn unknown_method_returns_jsonrpc_method_not_found() {
        let state = test_state();
        let err = handle_mcp_jsonrpc_request(
            json!({"jsonrpc":"2.0","id":9,"method":"unknown/foo"}),
            &state,
        )
        .await
        .unwrap();
        assert_eq!(err["error"]["code"], -32601);
    }

    #[tokio::test]
    async fn exposes_mcp_resources_and_prompts() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("AGENTS.md"),
            "# Project Rules\nUse safe Rust.\n",
        )
        .unwrap();
        let prompts_dir = dir.path().join(".codex").join("prompts");
        std::fs::create_dir_all(&prompts_dir).unwrap();
        std::fs::write(
            prompts_dir.join("review_module.md"),
            "---\ndescription: Review module\n---\nReview {{module}} carefully.\n",
        )
        .unwrap();

        let mut state = McpServerState::new(
            dir.path().to_path_buf(),
            ModelConfig::default(),
            SandboxConfig::default(),
            PolicyProfile::PiBalanced,
        );
        state.sessions_dir = dir.path().join("sessions");

        let res_list = handle_mcp_jsonrpc_request(
            json!({"jsonrpc":"2.0","id":10,"method":"resources/list","params":{}}),
            &state,
        )
        .await
        .unwrap();
        let resources = res_list["result"]["resources"].as_array().unwrap();
        assert_eq!(resources.len(), 3);

        let read_agents = handle_mcp_jsonrpc_request(
            json!({"jsonrpc":"2.0","id":11,"method":"resources/read","params":{"uri":"codex://workspace/agents-md"}}),
            &state,
        )
        .await
        .unwrap();
        assert!(read_agents["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Use safe Rust."));

        let p_list = handle_mcp_jsonrpc_request(
            json!({"jsonrpc":"2.0","id":12,"method":"prompts/list","params":{}}),
            &state,
        )
        .await
        .unwrap();
        let plist = p_list["result"]["prompts"].as_array().unwrap();
        assert!(plist.iter().any(|p| p["name"] == "review-module"));

        let p_get = handle_mcp_jsonrpc_request(
            json!({"jsonrpc":"2.0","id":13,"method":"prompts/get","params":{"name":"review_module","arguments":{"module":"mcp_server"}}}),
            &state,
        )
        .await
        .unwrap();
        assert!(p_get["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap()
            .contains("Review mcp_server carefully."));

        let p_get_sanitized = handle_mcp_jsonrpc_request(
            json!({"jsonrpc":"2.0","id":14,"method":"prompts/get","params":{"name":"review-module","arguments":{"module":"mcp_server"}}}),
            &state,
        )
        .await
        .unwrap();
        assert!(p_get_sanitized["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap()
            .contains("Review mcp_server carefully."));
    }
}
