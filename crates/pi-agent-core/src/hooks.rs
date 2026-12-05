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
}

impl HookEvent {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PreToolUse => "pre_tool_use",
            Self::PostToolUse => "post_tool_use",
            Self::Stop => "stop",
            Self::WorktreeCreate => "worktree_create",
        }
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::PreToolUse => "工具执行前 (PreToolUse)",
            Self::PostToolUse => "工具执行后 (PostToolUse)",
            Self::Stop => "回合结束验证 (Stop)",
            Self::WorktreeCreate => "创建 Worktree 后 (WorktreeCreate)",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::PreToolUse => "PreToolUse",
            Self::PostToolUse => "PostToolUse",
            Self::Stop => "Stop",
            Self::WorktreeCreate => "WorktreeCreate",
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
            "Stop" | "stop" | "Interrupt" | "SubagentStop" => Some(HookEvent::Stop),
            "WorktreeCreate" | "worktree_create" => Some(HookEvent::WorktreeCreate),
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

pub fn load_global_codex_hooks(user_home: Option<&Path>) -> Vec<HookConfig> {
    let Some(home) = user_home else {
        return Vec::new();
    };
    let path = home.join(".codex").join("hooks.json");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    parse_hooks_json(&raw, "codex-global-hook")
}

pub fn load_workspace_hooks(workspace: &Path) -> Vec<HookConfig> {
    for rel in [".codex/hooks.json", ".pi/hooks.json"] {
        let path = workspace.join(rel);
        let Ok(raw) = std::fs::read_to_string(&path) else {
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
    let dir = workspace.join(".codex");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("hooks.json");
    let wrapper = serde_json::json!({ "hooks": hooks });
    std::fs::write(&path, serde_json::to_string_pretty(&wrapper)?)?;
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
        };
    }

    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = Command::new("cmd");
        c.args(["/C", shell_cmd]);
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
            };
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload_json.as_bytes()).await;
        let _ = stdin.shutdown().await;
    }

    let timeout_secs = hook.timeout_secs.clamp(1, 300);
    match tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait_with_output()).await {
        Ok(Ok(out)) => {
            let code = out.status.code().unwrap_or(-1);
            let stdout = String::from_utf8_lossy(&out.stdout)
                .trim()
                .chars()
                .take(4096)
                .collect();
            let stderr = String::from_utf8_lossy(&out.stderr)
                .trim()
                .chars()
                .take(4096)
                .collect();
            let failed = !out.status.success();
            HookRunOutcome {
                hook_name: hook.name.clone(),
                exit_code: code,
                stdout,
                stderr,
                blocked: failed && hook.block_on_failure,
            }
        }
        Ok(Err(err)) => HookRunOutcome {
            hook_name: hook.name.clone(),
            exit_code: -1,
            stdout: String::new(),
            stderr: format!("Hook wait error: {err}"),
            blocked: hook.block_on_failure,
        },
        Err(_) => HookRunOutcome {
            hook_name: hook.name.clone(),
            exit_code: -1,
            stdout: String::new(),
            stderr: format!("Hook '{}' timed out after {timeout_secs}s", hook.name),
            blocked: hook.block_on_failure,
        },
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
    mcp_manager: Option<&crate::mcp::McpManager>,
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
                    hook.mcp_server.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                    hook.mcp_tool.as_deref().map(str::trim).filter(|s| !s.is_empty()),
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
                        match mgr.call_server_tool(server, tool, args).await {
                            Ok(out) => HookRunOutcome {
                                hook_name: hook.name.clone(),
                                exit_code: 0,
                                stdout: out.text,
                                stderr: String::new(),
                                blocked: false,
                            },
                            Err(err) => HookRunOutcome {
                                hook_name: hook.name.clone(),
                                exit_code: -1,
                                stdout: String::new(),
                                stderr: format!("{err:#}"),
                                blocked: hook.block_on_failure,
                            },
                        }
                    }
                    None => HookRunOutcome {
                        hook_name: hook.name.clone(),
                        exit_code: -1,
                        stdout: String::new(),
                        stderr: format!("MCP manager unavailable for hook tool {server}.{tool}"),
                        blocked: hook.block_on_failure,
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
                command: "echo blocked-by-hook >&2; exit 2".into(),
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

        let pre_bash = run_hooks(&hooks, HookEvent::PreToolUse, Some("bash"), "{}", dir.path()).await;
        assert!(pre_bash.is_empty());

        let pre_write = run_hooks(&hooks, HookEvent::PreToolUse, Some("write_file"), "{}", dir.path()).await;
        assert_eq!(pre_write.len(), 1);
        assert!(pre_write[0].blocked);
        assert!(pre_write[0].stderr.contains("blocked-by-hook"));

        let post_write = run_hooks(&hooks, HookEvent::PostToolUse, Some("write_file"), "{}", dir.path()).await;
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
        assert!(loaded.iter().any(|h| h.event == HookEvent::PreToolUse && h.command == "echo pre-check"));
        assert!(loaded.iter().any(|h| h.event == HookEvent::Stop && h.kind == HookKind::McpTool));
    }
}
