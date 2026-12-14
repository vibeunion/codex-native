use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HookEvent {
    PreToolUse,
    #[default]
    PostToolUse,
    Stop,
    WorktreeCreate,
    SessionStart,
    UserPromptSubmit,
    PreCompact,
    SubagentStop,
    Notification,
}

impl HookEvent {
    pub const ALL: [Self; 9] = [
        Self::PreToolUse,
        Self::PostToolUse,
        Self::Stop,
        Self::WorktreeCreate,
        Self::SessionStart,
        Self::UserPromptSubmit,
        Self::PreCompact,
        Self::SubagentStop,
        Self::Notification,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PreToolUse => "pre_tool_use",
            Self::PostToolUse => "post_tool_use",
            Self::Stop => "stop",
            Self::WorktreeCreate => "worktree_create",
            Self::SessionStart => "session_start",
            Self::UserPromptSubmit => "user_prompt_submit",
            Self::PreCompact => "pre_compact",
            Self::SubagentStop => "subagent_stop",
            Self::Notification => "notification",
        }
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::PreToolUse => "工具执行前 (PreToolUse)",
            Self::PostToolUse => "工具执行后 (PostToolUse)",
            Self::Stop => "回合结束验证 (Stop)",
            Self::WorktreeCreate => "创建 Worktree 后 (WorktreeCreate)",
            Self::SessionStart => "会话开始 (SessionStart)",
            Self::UserPromptSubmit => "提交提示词前 (UserPromptSubmit)",
            Self::PreCompact => "上下文压缩前 (PreCompact)",
            Self::SubagentStop => "子智能体结束 (SubagentStop)",
            Self::Notification => "系统通知 (Notification)",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::PreToolUse => "PreToolUse",
            Self::PostToolUse => "PostToolUse",
            Self::Stop => "Stop",
            Self::WorktreeCreate => "WorktreeCreate",
            Self::SessionStart => "SessionStart",
            Self::UserPromptSubmit => "UserPromptSubmit",
            Self::PreCompact => "PreCompact",
            Self::SubagentStop => "SubagentStop",
            Self::Notification => "Notification",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HookKind {
    #[default]
    Command,
    McpTool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HookConfig {
    pub id: String,
    pub name: String,
    pub event: HookEvent,
    pub tool_matcher: Option<String>,
    pub command: String,
    pub timeout_secs: u64,
    pub block_on_failure: bool,
    pub enabled: bool,
    pub kind: HookKind,
    pub mcp_server: Option<String>,
    pub mcp_tool: Option<String>,
    pub mcp_input_template: Option<serde_json::Value>,
}

impl Default for HookConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            event: HookEvent::PostToolUse,
            tool_matcher: None,
            command: String::new(),
            timeout_secs: 30,
            block_on_failure: false,
            enabled: true,
            kind: HookKind::Command,
            mcp_server: None,
            mcp_tool: None,
            mcp_input_template: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookRunOutcome {
    pub hook_name: String,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub blocked: bool,
    #[serde(default)]
    pub decision_reason: Option<String>,
    #[serde(default)]
    pub additional_context: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HookJsonDecision {
    pub blocked: Option<bool>,
    pub reason: Option<String>,
    pub additional_context: Option<String>,
}

/// Parses Codex / Claude Code compatible JSON decision payloads from hook stdout.
pub fn parse_hook_json_decision(stdout: &str) -> Option<HookJsonDecision> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    let val = serde_json::from_str::<serde_json::Value>(trimmed)
        .ok()
        .or_else(|| {
            trimmed
                .lines()
                .rev()
                .find_map(|line| serde_json::from_str::<serde_json::Value>(line.trim()).ok())
        })?;
    let obj = val.as_object()?;
    let mut blocked = None;
    if let Some(dec) = obj.get("decision").and_then(|v| v.as_str()) {
        match dec.trim().to_ascii_lowercase().as_str() {
            "block" | "deny" | "reject" => blocked = Some(true),
            "allow" | "approve" => blocked = Some(false),
            _ => {}
        }
    }
    if obj.get("continue").and_then(|v| v.as_bool()) == Some(false) {
        blocked = Some(true);
    }
    let reason = obj
        .get("reason")
        .or_else(|| obj.get("stopReason"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let additional_context = obj
        .get("additionalContext")
        .or_else(|| obj.get("additional_context"))
        .or_else(|| {
            obj.get("hookSpecificOutput")
                .and_then(|h| h.get("additionalContext"))
        })
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if blocked.is_none() && reason.is_none() && additional_context.is_none() {
        return None;
    }
    Some(HookJsonDecision {
        blocked,
        reason,
        additional_context,
    })
}

#[derive(Deserialize)]
#[serde(untagged)]
enum HooksFileShape {
    List(Vec<HookConfig>),
    Wrapped { hooks: Vec<HookConfig> },
}

pub fn parse_hooks_json(raw: &str, id_prefix: &str) -> Vec<HookConfig> {
    if let Ok(parsed) = serde_json::from_str::<HooksFileShape>(raw) {
        let mut list = match parsed {
            HooksFileShape::List(v) | HooksFileShape::Wrapped { hooks: v } => v,
        };
        for (idx, item) in list.iter_mut().enumerate() {
            if item.id.trim().is_empty() {
                item.id = format!("{id_prefix}-{idx}");
            }
            if item.name.trim().is_empty() {
                item.name = format!("Hook {}", idx + 1);
            }
        }
        return list;
    }

    // Fallback: Codex nested event map format `{ "hooks": { "PreToolUse": [{ "matcher": "...", "hooks": [...] }] } }`
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let Some(events_obj) = val
        .get("hooks")
        .and_then(|h| h.as_object())
        .or_else(|| val.as_object())
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (event_name, groups_val) in events_obj {
        let Some(event) = (match event_name.as_str() {
            "PreToolUse" | "pre_tool_use" => Some(HookEvent::PreToolUse),
            "PostToolUse" | "post_tool_use" => Some(HookEvent::PostToolUse),
            "Stop" | "stop" | "Interrupt" => Some(HookEvent::Stop),
            "WorktreeCreate" | "worktree_create" => Some(HookEvent::WorktreeCreate),
            "SessionStart" | "session_start" => Some(HookEvent::SessionStart),
            "UserPromptSubmit" | "user_prompt_submit" => Some(HookEvent::UserPromptSubmit),
            "PreCompact" | "pre_compact" => Some(HookEvent::PreCompact),
            "SubagentStop" | "subagent_stop" => Some(HookEvent::SubagentStop),
            "Notification" | "notification" => Some(HookEvent::Notification),
            _ => None,
        }) else {
            continue;
        };
        let Some(groups) = groups_val.as_array() else {
            continue;
        };
        for (g_idx, group) in groups.iter().enumerate() {
            let matcher = group
                .get("matcher")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let Some(inner) = group.get("hooks").and_then(|v| v.as_array()) else {
                continue;
            };
            for (h_idx, item) in inner.iter().enumerate() {
                let kind_str = item
                    .get("type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("command");
                let id = format!("{id_prefix}-{event_name}-{g_idx}-{h_idx}");
                if kind_str == "mcp_tool" {
                    let server = item
                        .get("server")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let tool = item
                        .get("tool")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if !server.is_empty() && !tool.is_empty() {
                        out.push(HookConfig {
                            id,
                            name: format!("Global Hook ({event_name}: {server}.{tool})"),
                            event,
                            tool_matcher: matcher.clone(),
                            kind: HookKind::McpTool,
                            mcp_server: Some(server),
                            mcp_tool: Some(tool),
                            mcp_input_template: item.get("input").cloned(),
                            ..Default::default()
                        });
                    }
                } else if let Some(command) = item
                    .get("command")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    out.push(HookConfig {
                        id,
                        name: format!("Global Hook ({event_name})"),
                        event,
                        tool_matcher: matcher.clone(),
                        command: command.to_string(),
                        ..Default::default()
                    });
                }
            }
        }
    }
    out
}

fn read_hooks_file_bounded(path: &Path, max_bytes: u64) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() > max_bytes {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

pub fn load_global_codex_hooks(user_home: Option<&Path>) -> Vec<HookConfig> {
    let Some(home) = user_home else {
        return Vec::new();
    };
    let path = home.join(".codex").join("hooks.json");
    let Some(raw) = read_hooks_file_bounded(&path, 512 * 1024) else {
        return Vec::new();
    };
    parse_hooks_json(&raw, "codex-global-hook")
}

pub fn load_workspace_hooks(workspace: &Path) -> Vec<HookConfig> {
    for rel in [".codex/hooks.json", ".pi/hooks.json"] {
        let path = workspace.join(rel);
        let Some(raw) = read_hooks_file_bounded(&path, 512 * 1024) else {
            continue;
        };
        let list = parse_hooks_json(&raw, "ws-hook");
        if !list.is_empty() {
            return list;
        }
    }
    Vec::new()
}

pub fn save_workspace_hooks(workspace: &Path, hooks: &[HookConfig]) -> Result<PathBuf> {
    use std::io::Write as _;
    let dir = workspace.join(".codex");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("hooks.json");
    let wrapper = serde_json::json!({ "hooks": hooks });
    let encoded = serde_json::to_string_pretty(&wrapper)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    tmp.write_all(encoded.as_bytes())?;
    tmp.flush()?;
    tmp.persist(&path).map_err(|e| e.error)?;
    Ok(path)
}

fn matcher_matches(matcher: Option<&str>, tool_name: Option<&str>) -> bool {
    let Some(pat) = matcher.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    if pat == "*" {
        return true;
    }
    let Some(tool) = tool_name else {
        return false;
    };
    pat.split('|')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .any(|part| {
            if let Some(prefix) = part.strip_suffix('*') {
                tool.starts_with(prefix)
            } else {
                tool == part
            }
        })
}

/// Returns `true` if `hook` is an enabled `PreToolUse` or `PostToolUse` hook whose
/// `tool_matcher` applies to `tool_name`.
pub fn hook_matches_tool(hook: &HookConfig, tool_name: &str) -> bool {
    hook.enabled
        && matches!(hook.event, HookEvent::PreToolUse | HookEvent::PostToolUse)
        && matcher_matches(hook.tool_matcher.as_deref(), Some(tool_name))
}

/// Returns `true` if any enabled `PreToolUse` or `PostToolUse` hook in `hooks`
/// targets `tool_name`.
pub fn any_tool_hook_matches(hooks: &[HookConfig], tool_name: &str) -> bool {
    hooks.iter().any(|h| hook_matches_tool(h, tool_name))
}

async fn drain_async_pipe_bounded<R: tokio::io::AsyncRead + Unpin>(
    pipe_opt: Option<R>,
    max_bytes: usize,
) -> (Vec<u8>, bool) {
    use tokio::io::AsyncReadExt;
    let Some(mut pipe) = pipe_opt else {
        return (Vec::new(), false);
    };
    let mut out = Vec::new();
    let mut truncated = false;
    let mut buf = [0u8; 4096];
    loop {
        match pipe.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let remaining = max_bytes.saturating_sub(out.len());
                if remaining > 0 {
                    let take = n.min(remaining);
                    out.extend_from_slice(&buf[..take]);
                    if n > remaining {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
        }
    }
    (out, truncated)
}

async fn run_single_hook(
    hook: &HookConfig,
    event: HookEvent,
    tool_name: Option<&str>,
    payload_json: &str,
    cwd: &Path,
) -> HookRunOutcome {
    let shell_cmd = hook.command.trim();
    if shell_cmd.is_empty() {
        return HookRunOutcome {
            hook_name: hook.name.clone(),
            exit_code: 0,
            stdout: String::new(),
            stderr: String::new(),
            blocked: false,
            decision_reason: None,
            additional_context: None,
        };
    }

    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = Command::new("cmd.exe");
        cnx_sandbox::sandbox::apply_windows_cmd_invocation(c.as_std_mut(), shell_cmd);
        c
    };
    #[cfg(not(target_os = "windows"))]
    let mut cmd = {
        let mut c = Command::new("sh");
        c.args(["-c", shell_cmd]);
        c
    };

    cmd.current_dir(cwd)
        .env("CODEX_HOOK_EVENT", event.as_str())
        .env("CODEX_HOOK_CWD", cwd.display().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    if let Some(tool) = tool_name {
        cmd.env("CODEX_HOOK_TOOL", tool);
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            return HookRunOutcome {
                hook_name: hook.name.clone(),
                exit_code: -1,
                stdout: String::new(),
                stderr: format!("Failed to spawn hook '{}': {err}", hook.name),
                blocked: hook.block_on_failure,
                decision_reason: None,
                additional_context: None,
            };
        }
    };

    let child_pid = child.id();
    let stdin_pipe = child.stdin.take();
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let payload_bytes = payload_json.as_bytes().to_vec();

    let timeout_secs = hook.timeout_secs.clamp(1, 300);
    let io_and_wait = async {
        let write_fut = async {
            if let Some(mut stdin) = stdin_pipe {
                let _ = stdin.write_all(&payload_bytes).await;
                let _ = stdin.shutdown().await;
            }
        };
        let ((), (out_bytes, stdout_truncated), (err_bytes, _), wait_res) = tokio::join!(
            write_fut,
            drain_async_pipe_bounded(stdout_pipe, 64 * 1024),
            drain_async_pipe_bounded(stderr_pipe, 64 * 1024),
            child.wait()
        );
        (wait_res, out_bytes, stdout_truncated, err_bytes)
    };

    match tokio::time::timeout(Duration::from_secs(timeout_secs), io_and_wait).await {
        Ok((Ok(status), out_bytes, stdout_truncated, err_bytes)) => {
            let code = status.code().unwrap_or(-1);
            let stdout: String = cnx_sandbox::decode_process_output(&out_bytes)
                .trim()
                .chars()
                .take(4096)
                .collect();
            let stderr: String = cnx_sandbox::decode_process_output(&err_bytes)
                .trim()
                .chars()
                .take(4096)
                .collect();
            let failed = !status.success();
            let json_decision = parse_hook_json_decision(&stdout);
            let truncated_unparsed_json =
                stdout_truncated && stdout.trim_start().starts_with('{') && json_decision.is_none();
            let blocked = if truncated_unparsed_json {
                true
            } else {
                json_decision
                    .as_ref()
                    .and_then(|d| d.blocked)
                    .unwrap_or(failed && hook.block_on_failure)
            };
            let decision_reason = if truncated_unparsed_json {
                Some(
                    "Hook JSON output exceeded capture buffer and was truncated (fail-closed)"
                        .into(),
                )
            } else {
                json_decision.as_ref().and_then(|d| d.reason.clone())
            };
            HookRunOutcome {
                hook_name: hook.name.clone(),
                exit_code: code,
                stdout,
                stderr,
                blocked,
                decision_reason,
                additional_context: json_decision.and_then(|d| d.additional_context),
            }
        }
        Ok((Err(err), _, _, _)) => HookRunOutcome {
            hook_name: hook.name.clone(),
            exit_code: -1,
            stdout: String::new(),
            stderr: format!("Hook wait error: {err}"),
            blocked: hook.block_on_failure,
            decision_reason: None,
            additional_context: None,
        },
        Err(_) => {
            #[cfg(unix)]
            if let Some(pid) = child_pid {
                unsafe {
                    libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
                }
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
            HookRunOutcome {
                hook_name: hook.name.clone(),
                exit_code: -1,
                stdout: String::new(),
                stderr: format!("Hook '{}' timed out after {timeout_secs}s", hook.name),
                blocked: hook.block_on_failure,
                decision_reason: None,
                additional_context: None,
            }
        }
    }
}

fn interpolate_hook_value(
    val: &serde_json::Value,
    event: HookEvent,
    tool_name: Option<&str>,
    cwd: &Path,
) -> serde_json::Value {
    match val {
        serde_json::Value::String(s) => serde_json::Value::String(
            s.replace("${hook_event_name}", event.as_str())
                .replace("${tool_name}", tool_name.unwrap_or(""))
                .replace("${cwd}", &cwd.display().to_string())
                .replace("${session_id}", "")
                .replace("${turn_id}", "")
                .replace("${agent_id}", ""),
        ),
        serde_json::Value::Array(arr) => serde_json::Value::Array(
            arr.iter()
                .map(|v| interpolate_hook_value(v, event, tool_name, cwd))
                .collect(),
        ),
        serde_json::Value::Object(obj) => {
            let mut map = serde_json::Map::new();
            for (k, v) in obj {
                map.insert(k.clone(), interpolate_hook_value(v, event, tool_name, cwd));
            }
            serde_json::Value::Object(map)
        }
        other => other.clone(),
    }
}

pub async fn run_hooks(
    hooks: &[HookConfig],
    event: HookEvent,
    tool_name: Option<&str>,
    payload_json: &str,
    cwd: &Path,
) -> Vec<HookRunOutcome> {
    run_hooks_with_mcp(hooks, event, tool_name, payload_json, cwd, None).await
}

pub async fn run_hooks_with_mcp(
    hooks: &[HookConfig],
    event: HookEvent,
    tool_name: Option<&str>,
    payload_json: &str,
    cwd: &Path,
    mcp_manager: Option<&cnx_mcp::McpManager>,
) -> Vec<HookRunOutcome> {
    let mut outcomes = Vec::new();
    for hook in hooks {
        if !hook.enabled || hook.event != event {
            continue;
        }
        if !matcher_matches(hook.tool_matcher.as_deref(), tool_name) {
            continue;
        }
        let outcome = match hook.kind {
            HookKind::Command => {
                if hook.command.trim().is_empty() {
                    continue;
                }
                run_single_hook(hook, event, tool_name, payload_json, cwd).await
            }
            HookKind::McpTool => {
                let (Some(server), Some(tool)) = (
                    hook.mcp_server
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty()),
                    hook.mcp_tool
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty()),
                ) else {
                    continue;
                };
                match mcp_manager {
                    Some(mgr) => {
                        let args = hook
                            .mcp_input_template
                            .as_ref()
                            .map(|tpl| interpolate_hook_value(tpl, event, tool_name, cwd))
                            .unwrap_or_else(|| serde_json::json!({}));
                        let mcp_timeout = Duration::from_secs(hook.timeout_secs.clamp(1, 300));
                        match tokio::time::timeout(
                            mcp_timeout,
                            mgr.call_server_tool(server, tool, args),
                        )
                        .await
                        {
                            Ok(Ok(out)) => {
                                let json_decision = parse_hook_json_decision(&out.text);
                                HookRunOutcome {
                                    hook_name: hook.name.clone(),
                                    exit_code: 0,
                                    stdout: out.text,
                                    stderr: String::new(),
                                    blocked: json_decision
                                        .as_ref()
                                        .and_then(|d| d.blocked)
                                        .unwrap_or(false),
                                    decision_reason: json_decision
                                        .as_ref()
                                        .and_then(|d| d.reason.clone()),
                                    additional_context: json_decision
                                        .and_then(|d| d.additional_context),
                                }
                            }
                            Ok(Err(err)) => HookRunOutcome {
                                hook_name: hook.name.clone(),
                                exit_code: -1,
                                stdout: String::new(),
                                stderr: format!("{err:#}"),
                                blocked: hook.block_on_failure,
                                decision_reason: None,
                                additional_context: None,
                            },
                            Err(_) => HookRunOutcome {
                                hook_name: hook.name.clone(),
                                exit_code: -1,
                                stdout: String::new(),
                                stderr: format!(
                                    "MCP hook '{server}.{tool}' timed out after {}s",
                                    hook.timeout_secs.clamp(1, 300)
                                ),
                                blocked: hook.block_on_failure,
                                decision_reason: None,
                                additional_context: None,
                            },
                        }
                    }
                    None => HookRunOutcome {
                        hook_name: hook.name.clone(),
                        exit_code: -1,
                        stdout: String::new(),
                        stderr: format!("MCP manager unavailable for hook tool {server}.{tool}"),
                        blocked: hook.block_on_failure,
                        decision_reason: None,
                        additional_context: None,
                    },
                }
            }
        };
        let blocked = outcome.blocked;
        outcomes.push(outcome);
        if blocked {
            break;
        }
    }
    outcomes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_and_saves_workspace_codex_hooks_json() {
        let dir = tempfile::tempdir().unwrap();
        let hooks = vec![HookConfig {
            id: "h1".into(),
            name: "Cargo Check".into(),
            event: HookEvent::Stop,
            tool_matcher: None,
            command: "cargo check".into(),
            timeout_secs: 60,
            block_on_failure: true,
            enabled: true,
            ..Default::default()
        }];
        let saved_path = save_workspace_hooks(dir.path(), &hooks).unwrap();
        assert!(saved_path.ends_with(".codex/hooks.json"));
        let loaded = load_workspace_hooks(dir.path());
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "Cargo Check");
        assert_eq!(loaded[0].event, HookEvent::Stop);
        assert!(loaded[0].block_on_failure);
    }

    #[tokio::test]
    async fn run_hooks_executes_matching_hooks_and_respects_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let hooks = vec![
            HookConfig {
                id: "pre-block".into(),
                name: "Blocker".into(),
                event: HookEvent::PreToolUse,
                tool_matcher: Some("write_file|edit_file".into()),
                command: if cfg!(windows) {
                    "echo blocked-by-hook 1>&2 & exit /b 2".into()
                } else {
                    "echo blocked-by-hook >&2; exit 2".into()
                },
                timeout_secs: 10,
                block_on_failure: true,
                enabled: true,
                ..Default::default()
            },
            HookConfig {
                id: "post-echo".into(),
                name: "Echoer".into(),
                event: HookEvent::PostToolUse,
                tool_matcher: Some("write_*".into()),
                command: "echo post-ok".into(),
                timeout_secs: 10,
                block_on_failure: false,
                enabled: true,
                ..Default::default()
            },
        ];

        let pre_bash = run_hooks(
            &hooks,
            HookEvent::PreToolUse,
            Some("bash"),
            "{}",
            dir.path(),
        )
        .await;
        assert!(pre_bash.is_empty());

        let pre_write = run_hooks(
            &hooks,
            HookEvent::PreToolUse,
            Some("write_file"),
            "{}",
            dir.path(),
        )
        .await;
        assert_eq!(pre_write.len(), 1);
        assert!(pre_write[0].blocked);
        assert!(pre_write[0].stderr.contains("blocked-by-hook"));

        let post_write = run_hooks(
            &hooks,
            HookEvent::PostToolUse,
            Some("write_file"),
            "{}",
            dir.path(),
        )
        .await;
        assert_eq!(post_write.len(), 1);
        assert!(!post_write[0].blocked);
        assert_eq!(post_write[0].stdout, "post-ok");
    }

    #[test]
    fn loads_global_codex_hooks_nested_event_format() {
        let home = tempfile::tempdir().unwrap();
        let codex_dir = home.path().join(".codex");
        std::fs::create_dir_all(&codex_dir).unwrap();
        std::fs::write(
            codex_dir.join("hooks.json"),
            r#"{
                "hooks": {
                    "PreToolUse": [
                        {
                            "matcher": "bash",
                            "hooks": [
                                { "type": "command", "command": "echo pre-check" }
                            ]
                        }
                    ],
                    "Stop": [
                        {
                            "hooks": [
                                { "type": "mcp_tool", "server": "notify", "tool": "ping", "input": { "event": "${hook_event_name}" } }
                            ]
                        }
                    ]
                }
            }"#,
        )
        .unwrap();
        let loaded = load_global_codex_hooks(Some(home.path()));
        assert_eq!(loaded.len(), 2);
        assert!(loaded
            .iter()
            .any(|h| h.event == HookEvent::PreToolUse && h.command == "echo pre-check"));
        assert!(loaded
            .iter()
            .any(|h| h.event == HookEvent::Stop && h.kind == HookKind::McpTool));
    }

    #[test]
    fn parses_json_hook_decision_and_new_events() {
        let dec = parse_hook_json_decision(
            r#"{"decision":"block","reason":"policy deny","additionalContext":"use safe flag"}"#,
        )
        .unwrap();
        assert_eq!(dec.blocked, Some(true));
        assert_eq!(dec.reason.as_deref(), Some("policy deny"));
        assert_eq!(dec.additional_context.as_deref(), Some("use safe flag"));

        let parsed = parse_hooks_json(
            r#"{"hooks":{"UserPromptSubmit":[{"hooks":[{"type":"command","command":"echo hi"}]}],"SubagentStop":[{"hooks":[{"type":"command","command":"echo sub"}]}]}}"#,
            "t",
        );
        assert!(parsed
            .iter()
            .any(|h| h.event == HookEvent::UserPromptSubmit));
        assert!(parsed.iter().any(|h| h.event == HookEvent::SubagentStop));
    }
}
