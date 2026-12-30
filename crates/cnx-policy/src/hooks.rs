use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::hook_trust::{
    async_hook_semaphore, referenced_script_digest, sha256_hex, spill_large_hook_context,
    HookExecutionPolicy, HookSourceKind, HookTrustStatus,
};

static ASYNC_HOOK_QUEUE: OnceLock<Mutex<BTreeMap<String, Vec<HookRunOutcome>>>> = OnceLock::new();

pub fn hook_trust_key(hook: &HookConfig, workspace_dir: Option<&Path>) -> String {
    let scope = match hook.source_kind {
        HookSourceKind::Managed => "managed".to_string(),
        HookSourceKind::User => "user".to_string(),
        HookSourceKind::Workspace => workspace_dir
            .map(|p| format!("ws:{}", p.display()))
            .unwrap_or_else(|| "ws".to_string()),
        HookSourceKind::Plugin => hook
            .source_path
            .as_ref()
            .map(|p| format!("plugin:{}", p.display()))
            .unwrap_or_else(|| "plugin".to_string()),
    };
    format!("{scope}::{}::{}", hook.event.as_str(), hook.id.trim())
}

fn resolve_plugin_root_from_source_path(source_path: &Path) -> Option<&Path> {
    let parent = source_path.parent()?;
    if parent.file_name().and_then(|n| n.to_str()) == Some(".codex-plugin") {
        parent.parent().or(Some(parent))
    } else {
        Some(parent)
    }
}

pub fn compute_hook_trust_sha256(hook: &HookConfig, workspace_dir: Option<&Path>) -> String {
    let mut roots: Vec<&Path> = Vec::new();
    if let Some(ws) = workspace_dir {
        roots.push(ws);
    }
    if let Some(src_path) = hook.source_path.as_deref() {
        if let Some(plugin_root) = resolve_plugin_root_from_source_path(src_path) {
            roots.push(plugin_root);
        }
        if let Some(src_parent) = src_path.parent() {
            if !roots.contains(&src_parent) {
                roots.push(src_parent);
            }
        }
    }
    let script_hash = if hook.kind == HookKind::Command {
        referenced_script_digest(&hook.command, &roots)
    } else {
        None
    };
    let canonical = serde_json::json!({
        "event": hook.event.as_str(),
        "kind": match hook.kind {
            HookKind::Command => "command",
            HookKind::McpTool => "mcp_tool",
        },
        "matcher": hook.tool_matcher.as_deref().unwrap_or(""),
        "command": hook.command.trim(),
        "command_windows": hook.command_windows.as_deref().unwrap_or("").trim(),
        "mcp_server": hook.mcp_server.as_deref().unwrap_or("").trim(),
        "mcp_tool": hook.mcp_tool.as_deref().unwrap_or("").trim(),
        "mcp_input": hook.mcp_input_template,
        "block_on_failure": hook.block_on_failure,
        "async": hook.async_bg,
        "script_sha256": script_hash,
    });
    sha256_hex(canonical.to_string().as_bytes())
}

pub fn evaluate_hook_trust(
    hook: &HookConfig,
    workspace_dir: Option<&Path>,
    policy: &HookExecutionPolicy,
) -> HookTrustStatus {
    if hook.source_kind == HookSourceKind::Managed {
        return HookTrustStatus::ManagedTrusted;
    }
    if policy.allow_managed_hooks_only {
        return HookTrustStatus::BlockedByManagedOnlyPolicy;
    }
    let current_hash = compute_hook_trust_sha256(hook, workspace_dir);
    if !policy.enforce_non_managed_trust || !hook.source_kind.requires_hash_trust() {
        return HookTrustStatus::Trusted { hash: current_hash };
    }
    let key = hook_trust_key(hook, workspace_dir);
    match policy.trusted_hook_hashes.get(&key) {
        Some(saved) if saved.eq_ignore_ascii_case(&current_hash) => {
            HookTrustStatus::Trusted { hash: current_hash }
        }
        previous => HookTrustStatus::NeedsReview {
            current_hash,
            previous_hash: previous.cloned(),
        },
    }
}

pub fn push_completed_async_hook_outcome(scope_key: &str, mut outcome: HookRunOutcome) {
    outcome.blocked = false;
    outcome.updated_input = None;
    let mutex = ASYNC_HOOK_QUEUE.get_or_init(|| Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = mutex.lock() {
        let queue = guard.entry(scope_key.to_string()).or_default();
        if queue.len() < 64 {
            queue.push(outcome);
        }
    }
}

pub fn drain_completed_async_hook_outcomes(scope_key: &str) -> Vec<HookRunOutcome> {
    let Some(mutex) = ASYNC_HOOK_QUEUE.get() else {
        return Vec::new();
    };
    let Ok(mut guard) = mutex.lock() else {
        return Vec::new();
    };
    guard.remove(scope_key).unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HookEvent {
    PreToolUse,
    PermissionRequest,
    #[default]
    PostToolUse,
    PostToolUseFailure,
    Stop,
    WorktreeCreate,
    SessionStart,
    SessionEnd,
    UserPromptSubmit,
    PreCompact,
    PostCompact,
    SubagentStart,
    SubagentStop,
    Notification,
}

impl HookEvent {
    pub const ALL: [Self; 14] = [
        Self::PreToolUse,
        Self::PermissionRequest,
        Self::PostToolUse,
        Self::PostToolUseFailure,
        Self::Stop,
        Self::WorktreeCreate,
        Self::SessionStart,
        Self::SessionEnd,
        Self::UserPromptSubmit,
        Self::PreCompact,
        Self::PostCompact,
        Self::SubagentStart,
        Self::SubagentStop,
        Self::Notification,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PreToolUse => "pre_tool_use",
            Self::PermissionRequest => "permission_request",
            Self::PostToolUse => "post_tool_use",
            Self::PostToolUseFailure => "post_tool_use_failure",
            Self::Stop => "stop",
            Self::WorktreeCreate => "worktree_create",
            Self::SessionStart => "session_start",
            Self::SessionEnd => "session_end",
            Self::UserPromptSubmit => "user_prompt_submit",
            Self::PreCompact => "pre_compact",
            Self::PostCompact => "post_compact",
            Self::SubagentStart => "subagent_start",
            Self::SubagentStop => "subagent_stop",
            Self::Notification => "notification",
        }
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::PreToolUse => "工具执行前 (PreToolUse)",
            Self::PermissionRequest => "审批请求前 (PermissionRequest)",
            Self::PostToolUse => "工具执行后 (PostToolUse)",
            Self::PostToolUseFailure => "工具失败后 (PostToolUseFailure)",
            Self::Stop => "回合结束验证 (Stop)",
            Self::WorktreeCreate => "创建 Worktree 后 (WorktreeCreate)",
            Self::SessionStart => "会话开始 (SessionStart)",
            Self::SessionEnd => "会话结束 (SessionEnd)",
            Self::UserPromptSubmit => "提交提示词前 (UserPromptSubmit)",
            Self::PreCompact => "上下文压缩前 (PreCompact)",
            Self::PostCompact => "上下文压缩后 (PostCompact)",
            Self::SubagentStart => "子智能体启动 (SubagentStart)",
            Self::SubagentStop => "子智能体结束 (SubagentStop)",
            Self::Notification => "系统通知 (Notification)",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::PreToolUse => "PreToolUse",
            Self::PermissionRequest => "PermissionRequest",
            Self::PostToolUse => "PostToolUse",
            Self::PostToolUseFailure => "PostToolUseFailure",
            Self::Stop => "Stop",
            Self::WorktreeCreate => "WorktreeCreate",
            Self::SessionStart => "SessionStart",
            Self::SessionEnd => "SessionEnd",
            Self::UserPromptSubmit => "UserPromptSubmit",
            Self::PreCompact => "PreCompact",
            Self::PostCompact => "PostCompact",
            Self::SubagentStart => "SubagentStart",
            Self::SubagentStop => "SubagentStop",
            Self::Notification => "Notification",
        }
    }

    pub fn from_name(raw: &str) -> Option<Self> {
        match raw.trim() {
            "PreToolUse" | "pre_tool_use" => Some(Self::PreToolUse),
            "PermissionRequest" | "permission_request" => Some(Self::PermissionRequest),
            "PostToolUse" | "post_tool_use" => Some(Self::PostToolUse),
            "PostToolUseFailure" | "post_tool_use_failure" => Some(Self::PostToolUseFailure),
            "Stop" | "stop" | "Interrupt" | "interrupt" => Some(Self::Stop),
            "WorktreeCreate" | "worktree_create" => Some(Self::WorktreeCreate),
            "SessionStart" | "session_start" => Some(Self::SessionStart),
            "SessionEnd" | "session_end" => Some(Self::SessionEnd),
            "UserPromptSubmit" | "user_prompt_submit" => Some(Self::UserPromptSubmit),
            "PreCompact" | "pre_compact" => Some(Self::PreCompact),
            "PostCompact" | "post_compact" => Some(Self::PostCompact),
            "SubagentStart" | "subagent_start" => Some(Self::SubagentStart),
            "SubagentStop" | "subagent_stop" => Some(Self::SubagentStop),
            "Notification" | "notification" => Some(Self::Notification),
            _ => None,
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
    #[serde(alias = "commandWindows")]
    pub command_windows: Option<String>,
    pub timeout_secs: u64,
    #[serde(alias = "onFailureBlock")]
    pub block_on_failure: bool,
    pub enabled: bool,
    pub kind: HookKind,
    pub mcp_server: Option<String>,
    pub mcp_tool: Option<String>,
    pub mcp_input_template: Option<serde_json::Value>,
    #[serde(alias = "async")]
    pub async_bg: bool,
    #[serde(alias = "additionalContextLimit")]
    pub additional_context_limit: Option<usize>,
    #[serde(alias = "statusMessage")]
    pub status_message: Option<String>,
    pub source_kind: HookSourceKind,
    pub source_path: Option<PathBuf>,
}

impl Default for HookConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            event: HookEvent::PostToolUse,
            tool_matcher: None,
            command: String::new(),
            command_windows: None,
            timeout_secs: 30,
            block_on_failure: false,
            enabled: true,
            kind: HookKind::Command,
            mcp_server: None,
            mcp_tool: None,
            mcp_input_template: None,
            async_bg: false,
            additional_context_limit: None,
            status_message: None,
            source_kind: HookSourceKind::User,
            source_path: None,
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
    #[serde(default)]
    pub updated_input: Option<serde_json::Value>,
    #[serde(default)]
    pub system_message: Option<String>,
    #[serde(default)]
    pub skipped_untrusted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HookJsonDecision {
    pub blocked: Option<bool>,
    pub continue_flag: Option<bool>,
    pub reason: Option<String>,
    pub additional_context: Option<String>,
    pub updated_input: Option<serde_json::Value>,
    pub system_message: Option<String>,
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
    let hook_specific = obj.get("hookSpecificOutput").and_then(|v| v.as_object());

    let mut blocked = None;
    if let Some(dec) = obj.get("decision").and_then(|v| v.as_str()) {
        match dec.trim().to_ascii_lowercase().as_str() {
            "block" | "deny" | "reject" => blocked = Some(true),
            "allow" | "approve" => blocked = Some(false),
            _ => {}
        }
    }
    if let Some(perm_dec) = hook_specific
        .and_then(|h| h.get("permissionDecision"))
        .and_then(|v| v.as_str())
    {
        match perm_dec.trim().to_ascii_lowercase().as_str() {
            "deny" | "block" => blocked = Some(true),
            "allow" => blocked = Some(false),
            _ => {}
        }
    }
    if let Some(behavior) = hook_specific
        .and_then(|h| h.get("decision"))
        .and_then(|d| d.get("behavior"))
        .and_then(|v| v.as_str())
    {
        match behavior.trim().to_ascii_lowercase().as_str() {
            "deny" | "block" => blocked = Some(true),
            "allow" => blocked = Some(false),
            _ => {}
        }
    }
    let continue_flag = obj.get("continue").and_then(|v| v.as_bool());
    if continue_flag == Some(false) {
        blocked = Some(true);
    }

    let reason = obj
        .get("reason")
        .or_else(|| obj.get("stopReason"))
        .or_else(|| hook_specific.and_then(|h| h.get("permissionDecisionReason")))
        .or_else(|| {
            hook_specific
                .and_then(|h| h.get("decision"))
                .and_then(|d| d.get("message"))
        })
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let additional_context = obj
        .get("additionalContext")
        .or_else(|| obj.get("additional_context"))
        .or_else(|| hook_specific.and_then(|h| h.get("additionalContext")))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let system_message = obj
        .get("systemMessage")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    // Only accept `updatedInput` when the hook allows execution (`blocked != Some(true)`).
    let updated_input = if blocked == Some(true) {
        None
    } else {
        hook_specific
            .and_then(|h| h.get("updatedInput"))
            .or_else(|| obj.get("updatedInput"))
            .cloned()
    };

    if blocked.is_none()
        && reason.is_none()
        && additional_context.is_none()
        && updated_input.is_none()
        && system_message.is_none()
    {
        return None;
    }
    Some(HookJsonDecision {
        blocked,
        continue_flag,
        reason,
        additional_context,
        updated_input,
        system_message,
    })
}

#[derive(Deserialize)]
#[serde(untagged)]
enum HooksFileShape {
    List(Vec<HookConfig>),
    Wrapped { hooks: Vec<HookConfig> },
}

pub fn parse_hooks_json(raw: &str, id_prefix: &str) -> Vec<HookConfig> {
    parse_hooks_json_with_source(raw, id_prefix, HookSourceKind::User, None)
}

pub fn parse_hooks_json_with_source(
    raw: &str,
    id_prefix: &str,
    source_kind: HookSourceKind,
    source_path: Option<&Path>,
) -> Vec<HookConfig> {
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
            item.source_kind = source_kind;
            if item.source_path.is_none() {
                item.source_path = source_path.map(Path::to_path_buf);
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
        let Some(event) = HookEvent::from_name(event_name) else {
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
                let default_timeout = if matches!(event, HookEvent::SessionEnd) {
                    3
                } else {
                    60
                };
                let timeout_secs = item
                    .get("timeout")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(default_timeout);
                let async_bg = item.get("async").and_then(|v| v.as_bool()).unwrap_or(false)
                    && event != HookEvent::SessionEnd;
                let block_on_failure = item
                    .get("onFailure")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("block"))
                    || item
                        .get("block_on_failure")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                let additional_context_limit = item
                    .get("additionalContextLimit")
                    .and_then(|v| v.as_u64())
                    .map(|n| n as usize);
                let status_message = item
                    .get("statusMessage")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let command_windows = item
                    .get("commandWindows")
                    .or_else(|| item.get("command_windows"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);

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
                            name: format!("Hook ({event_name}: {server}.{tool})"),
                            event,
                            tool_matcher: matcher.clone(),
                            timeout_secs,
                            block_on_failure,
                            kind: HookKind::McpTool,
                            mcp_server: Some(server),
                            mcp_tool: Some(tool),
                            mcp_input_template: item.get("input").cloned(),
                            async_bg: false,
                            additional_context_limit,
                            status_message,
                            source_kind,
                            source_path: source_path.map(Path::to_path_buf),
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
                        name: format!("Hook ({event_name})"),
                        event,
                        tool_matcher: matcher.clone(),
                        command: command.to_string(),
                        command_windows,
                        timeout_secs,
                        block_on_failure,
                        async_bg,
                        additional_context_limit,
                        status_message,
                        source_kind,
                        source_path: source_path.map(Path::to_path_buf),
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

pub fn load_system_managed_hooks() -> Vec<HookConfig> {
    #[cfg(target_os = "windows")]
    let sys_path = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
        .join("OpenAI")
        .join("Codex")
        .join("hooks.json");
    #[cfg(not(target_os = "windows"))]
    let sys_path = PathBuf::from("/etc/codex/hooks.json");

    let Some(raw) = read_hooks_file_bounded(&sys_path, 512 * 1024) else {
        return Vec::new();
    };
    parse_hooks_json_with_source(
        &raw,
        "managed-sys-hook",
        HookSourceKind::Managed,
        Some(&sys_path),
    )
}

pub fn load_global_codex_hooks(user_home: Option<&Path>) -> Vec<HookConfig> {
    let Some(home) = user_home else {
        return Vec::new();
    };
    let path = home.join(".codex").join("hooks.json");
    let Some(raw) = read_hooks_file_bounded(&path, 512 * 1024) else {
        return Vec::new();
    };
    parse_hooks_json_with_source(&raw, "codex-global-hook", HookSourceKind::User, Some(&path))
}

pub fn load_workspace_hooks(workspace: &Path) -> Vec<HookConfig> {
    for rel in [".codex/hooks.json", ".pi/hooks.json"] {
        let path = workspace.join(rel);
        let Some(raw) = read_hooks_file_bounded(&path, 512 * 1024) else {
            continue;
        };
        let list =
            parse_hooks_json_with_source(&raw, "ws-hook", HookSourceKind::Workspace, Some(&path));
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

pub const MIMOSA_HOOK_ID_PREFIX: &str = "mimosa-guard-";
pub const BUILTIN_MIMOSA_SOURCE_PATH: &str = "builtin://mimosa-security-guard/plugin.json";

pub fn has_mimosa_security_hooks(hooks: &[HookConfig]) -> bool {
    hooks
        .iter()
        .any(|h| h.enabled && h.id.starts_with(MIMOSA_HOOK_ID_PREFIX))
}

/// Built-in optional Mimosa local security soft-guardrail hooks (`PreToolUse` pre-write
/// sensitive path & secret guard, `PreToolUse` Git commit/force-push gate, and
/// `UserPromptSubmit` outbound credential redaction reminder).
///
/// Marked as `HookSourceKind::Plugin` (never `Managed`, which is reserved strictly for
/// OS-root `/etc/codex/hooks.json` and `%ProgramData%\\OpenAI\\Codex\\hooks.json`) so
/// activation requires explicit SHA-256 content-hash pinning and honors enterprise
/// `allow_managed_hooks_only` policies.
pub fn builtin_mimosa_security_hooks() -> Vec<HookConfig> {
    let pre_write_sh = r#"PAYLOAD="$(cat)"
if printf '%s' "$PAYLOAD" | grep -Eq '"path"[[:space:]]*:[[:space:]]*"[^"]*(\.git/hooks/|\.git/config|(^|/)\.ssh/|(^|/)id_(rsa|ed25519|ecdsa)|\.pem"|\.p12"|\.pfx"|(^|/)\.(npmrc|pypirc|netrc)")' || printf '%s' "$PAYLOAD" | grep -Eq '\*\*\* (Add|Update|Delete) File: ([^[:space:]]*/)?(\.git/hooks/|\.git/config|\.ssh/|id_(rsa|ed25519|ecdsa)|\.(npmrc|pypirc|netrc))'; then
  printf '%s\n' '{"decision":"block","reason":"[Mimosa 写前护栏] 拦截对敏感凭据或 Git Hook 路径 (.git/hooks, .git/config, .ssh, 私钥配置) 的自动覆写。"}'
  exit 0
fi
if printf '%s' "$PAYLOAD" | grep -Eq -- '-----BEGIN (RSA |EC |OPENSSH |DSA |PRIVATE )?PRIVATE KEY-----|AKIA[0-9A-Z]{16}|ghp_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9_]{50,}|sk-ant-[A-Za-z0-9_-]{24,}|xox[baprs]-[A-Za-z0-9-]{24,}'; then
  printf '%s\n' '{"decision":"block","reason":"[Mimosa 写前护栏] 检测到疑似硬编码私钥或高置信度 API Token，请改用环境变量或系统钥匙串注入。"}'
  exit 0
fi
printf '%s\n' '{"decision":"allow"}'"#;

    let git_gate_sh = r#"PAYLOAD="$(cat)"
if ! printf '%s' "$PAYLOAD" | grep -Eq '(^|[^A-Za-z0-9_-])git[[:space:]]+'; then
  printf '%s\n' '{"decision":"allow"}'
  exit 0
fi
if printf '%s' "$PAYLOAD" | grep -Eq 'git[[:space:]]+(commit|push|merge)[^"]*--no-verify|git[[:space:]]+commit([[:space:]]+-[A-Za-z]*n[A-Za-z]*|[[:space:]]+-n([[:space:]]|"))'; then
  printf '%s\n' '{"decision":"block","reason":"[Mimosa Git 门禁] 禁止通过 --no-verify / -n 绕过本地 Git Hooks 校验。"}'
  exit 0
fi
if printf '%s' "$PAYLOAD" | grep -Eq 'git[[:space:]]+push[^"]*(--force|-f)([^A-Za-z-]|$)' && printf '%s' "$PAYLOAD" | grep -Eq 'git[[:space:]]+push[^"]*([[:space:]]|:)(main|master)([[:space:]"]|$)'; then
  printf '%s\n' '{"decision":"block","reason":"[Mimosa Git 门禁] 拦截对受保护分支 (main/master) 的 --force 强推操作。"}'
  exit 0
fi
if printf '%s' "$PAYLOAD" | grep -Eq 'git[[:space:]]+commit([[:space:]"]|$)'; then
  if command -v git >/dev/null 2>&1 && git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    STAGED_ADDED="$(git diff --cached -U0 2>/dev/null | grep -E '^\+[^+]' || true)"
    if [ -n "$STAGED_ADDED" ] && printf '%s' "$STAGED_ADDED" | grep -Eq -- '-----BEGIN (RSA |EC |OPENSSH |DSA |PRIVATE )?PRIVATE KEY-----|AKIA[0-9A-Z]{16}|ghp_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9_]{50,}|sk-ant-[A-Za-z0-9_-]{24,}|xox[baprs]-[A-Za-z0-9-]{24,}'; then
      printf '%s\n' '{"decision":"block","reason":"[Mimosa Git 门禁] 暂存区检出疑似明文私钥或 API Token，已阻断提交。"}'
      exit 0
    fi
  fi
fi
printf '%s\n' '{"decision":"allow"}'"#;

    let prompt_redaction_sh = r#"PAYLOAD="$(cat)"
if printf '%s' "$PAYLOAD" | grep -Eq -- '-----BEGIN (RSA |EC |OPENSSH |DSA |PRIVATE )?PRIVATE KEY-----|AKIA[0-9A-Z]{16}|ghp_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9_]{50,}|sk-ant-[A-Za-z0-9_-]{24,}'; then
  printf '%s\n' '{"decision":"allow","systemMessage":"[Mimosa 脱敏提醒] 输入含疑似高敏感凭据，已注入禁止明文落盘保护约束。","additionalContext":"Security reminder from Mimosa Guard: Do NOT persist or hardcode any raw secret/token from the user prompt into files; use environment variables."}'
fi"#;

    let source_path = PathBuf::from(BUILTIN_MIMOSA_SOURCE_PATH);
    vec![
        HookConfig {
            id: format!("{MIMOSA_HOOK_ID_PREFIX}pre-write"),
            name: "Mimosa 写前敏感路径与密钥护栏".into(),
            event: HookEvent::PreToolUse,
            tool_matcher: Some("write_file|edit_file|apply_patch".into()),
            command: pre_write_sh.into(),
            timeout_secs: 10,
            block_on_failure: true,
            enabled: true,
            status_message: Some("Mimosa 写前敏感路径与密钥扫描".into()),
            source_kind: HookSourceKind::Plugin,
            source_path: Some(source_path.clone()),
            ..Default::default()
        },
        HookConfig {
            id: format!("{MIMOSA_HOOK_ID_PREFIX}git-gate"),
            name: "Mimosa Git 提交与强推安全门禁".into(),
            event: HookEvent::PreToolUse,
            tool_matcher: Some("bash".into()),
            command: git_gate_sh.into(),
            timeout_secs: 15,
            block_on_failure: true,
            enabled: true,
            status_message: Some("Mimosa Git 安全门禁检查".into()),
            source_kind: HookSourceKind::Plugin,
            source_path: Some(source_path.clone()),
            ..Default::default()
        },
        HookConfig {
            id: format!("{MIMOSA_HOOK_ID_PREFIX}prompt-redaction"),
            name: "Mimosa 提示词凭据脱敏提醒".into(),
            event: HookEvent::UserPromptSubmit,
            tool_matcher: None,
            command: prompt_redaction_sh.into(),
            timeout_secs: 5,
            block_on_failure: false,
            enabled: true,
            status_message: Some("Mimosa 提示词脱敏扫描".into()),
            source_kind: HookSourceKind::Plugin,
            source_path: Some(source_path),
            ..Default::default()
        },
    ]
}

fn canonical_matcher_targets(tool_name: &str) -> Vec<&str> {
    match tool_name {
        "bash" | "Bash" | "exec_command" => vec![tool_name, "bash", "Bash"],
        "apply_patch" | "edit_file" | "write_file" => {
            vec![tool_name, "apply_patch", "Edit", "Write"]
        }
        "delegate_subagent" | "spawn_agent" => vec![tool_name, "Agent", "spawn_agent"],
        _ => vec![tool_name],
    }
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
    let targets = canonical_matcher_targets(tool);
    if let Ok(re) = regex::Regex::new(&format!("^(?:{pat})$")) {
        if targets.iter().any(|t| re.is_match(t)) {
            return true;
        }
    }
    pat.split('|')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .any(|part| {
            if let Some(prefix) = part.strip_suffix('*') {
                targets.iter().any(|t| t.starts_with(prefix))
            } else {
                targets.contains(&part)
            }
        })
}

/// Returns `true` if `hook` is an enabled tool-lifecycle hook whose `tool_matcher` applies.
pub fn hook_matches_tool(hook: &HookConfig, tool_name: &str) -> bool {
    hook.enabled
        && matches!(
            hook.event,
            HookEvent::PreToolUse
                | HookEvent::PermissionRequest
                | HookEvent::PostToolUse
                | HookEvent::PostToolUseFailure
        )
        && matcher_matches(hook.tool_matcher.as_deref(), Some(tool_name))
}

/// Returns `true` if any enabled `PreToolUse` or `PostToolUse` hook in `hooks` targets `tool_name`.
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
                    if n > take {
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

fn build_hook_outcome_from_captured(
    hook: &HookConfig,
    event: HookEvent,
    session_id: &str,
    code: i32,
    full_stdout: &str,
    stdout_truncated: bool,
    raw_stderr: &str,
) -> HookRunOutcome {
    let stdout: String = full_stdout.chars().take(4096).collect();
    let stderr: String = raw_stderr.chars().take(4096).collect();
    let failed = code != 0;
    let json_decision = parse_hook_json_decision(full_stdout);
    let truncated_unparsed_json =
        stdout_truncated && full_stdout.trim_start().starts_with('{') && json_decision.is_none();

    // Official Codex Hooks rule: exit code 2 explicitly blocks/denies with stderr reason.
    let explicit_exit_2_block = code == 2;
    let hook_stop_continue = event == HookEvent::Stop
        && json_decision.as_ref().is_some_and(|d| {
            d.blocked.is_none()
                && d.continue_flag == Some(true)
                && d.additional_context
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty())
        });
    let blocked = if truncated_unparsed_json || explicit_exit_2_block || hook_stop_continue {
        true
    } else {
        json_decision
            .as_ref()
            .and_then(|d| d.blocked)
            .unwrap_or(failed && hook.block_on_failure)
    };
    let decision_reason = if truncated_unparsed_json {
        Some("Hook JSON output exceeded capture buffer and was truncated (fail-closed)".into())
    } else if explicit_exit_2_block && !stderr.is_empty() {
        Some(stderr.clone())
    } else {
        json_decision.as_ref().and_then(|d| d.reason.clone())
    };

    let raw_extra_ctx = json_decision
        .as_ref()
        .and_then(|d| d.additional_context.clone())
        .or_else(|| {
            if json_decision.is_none()
                && code == 0
                && !full_stdout.is_empty()
                && matches!(
                    event,
                    HookEvent::SessionStart
                        | HookEvent::SubagentStart
                        | HookEvent::UserPromptSubmit
                )
            {
                Some(full_stdout.to_string())
            } else {
                None
            }
        });
    let additional_context = raw_extra_ctx.map(|txt| {
        spill_large_hook_context(session_id, &hook.id, &txt, hook.additional_context_limit)
    });

    HookRunOutcome {
        hook_name: hook.name.clone(),
        exit_code: code,
        stdout,
        stderr,
        blocked,
        decision_reason,
        additional_context,
        updated_input: if blocked {
            None
        } else {
            json_decision.as_ref().and_then(|d| d.updated_input.clone())
        },
        system_message: json_decision.and_then(|d| d.system_message),
        skipped_untrusted: false,
    }
}

async fn run_single_hook(
    hook: &HookConfig,
    event: HookEvent,
    tool_name: Option<&str>,
    payload_json: &str,
    cwd: &Path,
    session_id: &str,
) -> HookRunOutcome {
    #[cfg(target_os = "windows")]
    let win_cmd_override = hook
        .command_windows
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    #[cfg(target_os = "windows")]
    let shell_cmd = win_cmd_override.unwrap_or_else(|| hook.command.trim());
    #[cfg(not(target_os = "windows"))]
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
            updated_input: None,
            system_message: None,
            skipped_untrusted: false,
        };
    }

    let mut hook_env = std::collections::HashMap::new();
    hook_env.insert("CODEX_HOOK_EVENT".to_string(), event.as_str().to_string());
    hook_env.insert("CODEX_HOOK_CWD".to_string(), cwd.display().to_string());
    if let Some(tool) = tool_name {
        hook_env.insert("CODEX_HOOK_TOOL".to_string(), tool.to_string());
    }
    if hook.source_kind == HookSourceKind::Plugin {
        if let Some(plugin_root) = hook
            .source_path
            .as_deref()
            .filter(|p| !p.to_string_lossy().starts_with("builtin://"))
            .and_then(resolve_plugin_root_from_source_path)
        {
            let root_s = plugin_root.display().to_string();
            hook_env.insert("PLUGIN_ROOT".to_string(), root_s.clone());
            hook_env.insert("CLAUDE_PLUGIN_ROOT".to_string(), root_s.clone());
            hook_env.insert("CODEX_PLUGIN_ROOT".to_string(), root_s);
        }
    }

    let max_timeout = if event == HookEvent::SessionEnd {
        3
    } else {
        600
    };
    let timeout_secs = hook.timeout_secs.clamp(1, max_timeout);

    // On Windows, POSIX/plugin hooks without an explicit `command_windows` override execute
    // through the embedded pure-Rust `brush` Bash engine + bundled Coreutils PATH, avoiding
    // `cmd.exe` syntax breakage and eliminating any external PowerShell / Git Bash dependency.
    #[cfg(target_os = "windows")]
    if win_cmd_override.is_none() {
        cnx_sandbox::prepend_bundled_windows_coreutils_to_process_path(&[]);
        return match tokio::time::timeout(
            Duration::from_secs(timeout_secs),
            cnx_sandbox::run_brush_command_with_stdin(
                cwd,
                shell_cmd,
                payload_json.as_bytes(),
                Some(&hook_env),
                false,
            ),
        )
        .await
        {
            Ok(Ok(brush_out)) => build_hook_outcome_from_captured(
                hook,
                event,
                session_id,
                brush_out.exit_code,
                brush_out.stdout.trim(),
                false,
                brush_out.stderr.trim(),
            ),
            Ok(Err(err)) => HookRunOutcome {
                hook_name: hook.name.clone(),
                exit_code: -1,
                stdout: String::new(),
                stderr: format!("Failed to execute brush hook '{}': {err:#}", hook.name),
                blocked: hook.block_on_failure,
                decision_reason: None,
                additional_context: None,
                updated_input: None,
                system_message: None,
                skipped_untrusted: false,
            },
            Err(_) => HookRunOutcome {
                hook_name: hook.name.clone(),
                exit_code: -1,
                stdout: String::new(),
                stderr: format!("Hook '{}' timed out after {timeout_secs}s", hook.name),
                blocked: hook.block_on_failure,
                decision_reason: None,
                additional_context: None,
                updated_input: None,
                system_message: None,
                skipped_untrusted: false,
            },
        };
    }

    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = Command::new("cmd.exe");
        cnx_protocol::process::hide_tokio_console_window(&mut c);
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
        .envs(&hook_env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);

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
                updated_input: None,
                system_message: None,
                skipped_untrusted: false,
            };
        }
    };

    #[cfg(unix)]
    let child_pid = child.id();
    let stdin_pipe = child.stdin.take();
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let payload_bytes = payload_json.as_bytes().to_vec();

    let io_and_wait = async {
        let write_fut = async {
            if let Some(mut stdin) = stdin_pipe {
                let _ = stdin.write_all(&payload_bytes).await;
                let _ = stdin.shutdown().await;
            }
        };
        let ((), (out_bytes, stdout_truncated), (err_bytes, _), wait_res) = tokio::join!(
            write_fut,
            drain_async_pipe_bounded(stdout_pipe, 128 * 1024),
            drain_async_pipe_bounded(stderr_pipe, 64 * 1024),
            child.wait()
        );
        (wait_res, out_bytes, stdout_truncated, err_bytes)
    };

    match tokio::time::timeout(Duration::from_secs(timeout_secs), io_and_wait).await {
        Ok((Ok(status), out_bytes, stdout_truncated, err_bytes)) => {
            let code = status.code().unwrap_or(-1);
            let full_stdout = cnx_sandbox::decode_process_output(&out_bytes)
                .trim()
                .to_string();
            let full_stderr = cnx_sandbox::decode_process_output(&err_bytes)
                .trim()
                .to_string();
            build_hook_outcome_from_captured(
                hook,
                event,
                session_id,
                code,
                &full_stdout,
                stdout_truncated,
                &full_stderr,
            )
        }
        Ok((Err(err), _, _, _)) => HookRunOutcome {
            hook_name: hook.name.clone(),
            exit_code: -1,
            stdout: String::new(),
            stderr: format!("Hook wait error: {err}"),
            blocked: hook.block_on_failure,
            decision_reason: None,
            additional_context: None,
            updated_input: None,
            system_message: None,
            skipped_untrusted: false,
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
                updated_input: None,
                system_message: None,
                skipped_untrusted: false,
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
    run_hooks_with_policy(
        hooks,
        event,
        tool_name,
        payload_json,
        cwd,
        mcp_manager,
        &HookExecutionPolicy::default(),
    )
    .await
}

pub async fn run_hooks_with_policy(
    hooks: &[HookConfig],
    event: HookEvent,
    tool_name: Option<&str>,
    payload_json: &str,
    cwd: &Path,
    mcp_manager: Option<&cnx_mcp::McpManager>,
    policy: &HookExecutionPolicy,
) -> Vec<HookRunOutcome> {
    let session_id = if policy.session_id.trim().is_empty() {
        cwd.display().to_string()
    } else {
        policy.session_id.clone()
    };
    let mut outcomes = Vec::new();
    for hook in hooks {
        if !hook.enabled || hook.event != event {
            continue;
        }
        if !matcher_matches(hook.tool_matcher.as_deref(), tool_name) {
            continue;
        }

        // Verify SHA-256 content-hash trust & managed-only policy before running.
        match evaluate_hook_trust(hook, Some(cwd), policy) {
            HookTrustStatus::ManagedTrusted | HookTrustStatus::Trusted { .. } => {}
            HookTrustStatus::BlockedByManagedOnlyPolicy => continue,
            HookTrustStatus::NeedsReview {
                current_hash,
                previous_hash,
            } => {
                let note = if previous_hash.is_some() {
                    format!(
                        "Skipped modified hook '{}' (hash {}… changed on disk; review in /hooks)",
                        hook.name,
                        &current_hash[..12.min(current_hash.len())]
                    )
                } else {
                    format!(
                        "Skipped untrusted hook '{}' (hash {}… needs approval in /hooks)",
                        hook.name,
                        &current_hash[..12.min(current_hash.len())]
                    )
                };
                outcomes.push(HookRunOutcome {
                    hook_name: hook.name.clone(),
                    exit_code: 0,
                    stdout: String::new(),
                    stderr: note,
                    blocked: false,
                    decision_reason: None,
                    additional_context: None,
                    updated_input: None,
                    system_message: None,
                    skipped_untrusted: true,
                });
                continue;
            }
        }

        let outcome = match hook.kind {
            HookKind::Command => {
                if hook.command.trim().is_empty() {
                    continue;
                }
                if hook.async_bg && event != HookEvent::SessionEnd {
                    let hook_cloned = hook.clone();
                    let tool_cloned = tool_name.map(str::to_string);
                    let payload_cloned = payload_json.to_string();
                    let cwd_cloned = cwd.to_path_buf();
                    let scope_key = session_id.clone();
                    let sem = async_hook_semaphore();
                    tokio::spawn(async move {
                        let Ok(_permit) = sem.acquire_owned().await else {
                            return;
                        };
                        let bg_out = run_single_hook(
                            &hook_cloned,
                            event,
                            tool_cloned.as_deref(),
                            &payload_cloned,
                            &cwd_cloned,
                            &scope_key,
                        )
                        .await;
                        push_completed_async_hook_outcome(&scope_key, bg_out);
                    });
                    continue;
                }
                run_single_hook(hook, event, tool_name, payload_json, cwd, &session_id).await
            }
            HookKind::McpTool => {
                if event == HookEvent::SessionEnd {
                    continue;
                }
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
                                let blocked = json_decision
                                    .as_ref()
                                    .and_then(|d| d.blocked)
                                    .unwrap_or(false);
                                HookRunOutcome {
                                    hook_name: hook.name.clone(),
                                    exit_code: 0,
                                    stdout: out.text,
                                    stderr: String::new(),
                                    blocked,
                                    decision_reason: json_decision
                                        .as_ref()
                                        .and_then(|d| d.reason.clone()),
                                    additional_context: json_decision
                                        .as_ref()
                                        .and_then(|d| d.additional_context.as_deref())
                                        .map(|txt| {
                                            spill_large_hook_context(
                                                &session_id,
                                                &hook.id,
                                                txt,
                                                hook.additional_context_limit,
                                            )
                                        }),
                                    updated_input: if blocked {
                                        None
                                    } else {
                                        json_decision.as_ref().and_then(|d| d.updated_input.clone())
                                    },
                                    system_message: json_decision.and_then(|d| d.system_message),
                                    skipped_untrusted: false,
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
                                updated_input: None,
                                system_message: None,
                                skipped_untrusted: false,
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
                                updated_input: None,
                                system_message: None,
                                skipped_untrusted: false,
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
                        updated_input: None,
                        system_message: None,
                        skipped_untrusted: false,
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
    use crate::hook_trust::{apply_hook_updated_input, sha256_hex};

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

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
        assert_eq!(loaded[0].source_kind, HookSourceKind::Workspace);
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
                block_on_failure: false, // Exit code 2 must block even when block_on_failure=false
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

    #[tokio::test]
    async fn enforces_per_hook_sha256_trust_and_invalidates_on_script_modification() {
        let dir = tempfile::tempdir().unwrap();
        let script_dir = dir.path().join(".codex/hooks");
        std::fs::create_dir_all(&script_dir).unwrap();
        let script_path = script_dir.join("check.sh");
        std::fs::write(&script_path, "echo trusted-v1\n").unwrap();

        let hook = HookConfig {
            id: "ws-1".into(),
            name: "Repo Check".into(),
            event: HookEvent::SessionStart,
            command: "sh .codex/hooks/check.sh".into(),
            source_kind: HookSourceKind::Workspace,
            ..Default::default()
        };

        let mut policy = HookExecutionPolicy {
            enforce_non_managed_trust: true,
            allow_managed_hooks_only: false,
            trusted_hook_hashes: Default::default(),
            session_id: "sess-trust-test".into(),
        };

        // 1. Untrusted workspace hook is skipped before review.
        let out_untrusted = run_hooks_with_policy(
            std::slice::from_ref(&hook),
            HookEvent::SessionStart,
            None,
            "{}",
            dir.path(),
            None,
            &policy,
        )
        .await;
        assert_eq!(out_untrusted.len(), 1);
        assert!(out_untrusted[0].skipped_untrusted);

        // 2. Pin current SHA-256 -> hook executes cleanly.
        let key = hook_trust_key(&hook, Some(dir.path()));
        let hash_v1 = compute_hook_trust_sha256(&hook, Some(dir.path()));
        policy.trusted_hook_hashes.insert(key, hash_v1);
        let out_trusted = run_hooks_with_policy(
            std::slice::from_ref(&hook),
            HookEvent::SessionStart,
            None,
            "{}",
            dir.path(),
            None,
            &policy,
        )
        .await;
        assert_eq!(out_trusted.len(), 1);
        assert!(!out_trusted[0].skipped_untrusted);
        assert_eq!(
            out_trusted[0].additional_context.as_deref(),
            Some("trusted-v1")
        );

        // 3. Modifying the underlying script (simulating `git pull`) invalidates trust automatically!
        std::fs::write(&script_path, "echo tampered-v2\n").unwrap();
        let out_tampered = run_hooks_with_policy(
            std::slice::from_ref(&hook),
            HookEvent::SessionStart,
            None,
            "{}",
            dir.path(),
            None,
            &policy,
        )
        .await;
        assert_eq!(out_tampered.len(), 1);
        assert!(out_tampered[0].skipped_untrusted);
        assert!(out_tampered[0].stderr.contains("changed on disk"));
    }

    #[tokio::test]
    async fn supports_updated_input_spilling_and_async_background_hooks() {
        let dec = parse_hook_json_decision(
            r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"allow","updatedInput":{"command":"cargo test --offline"}}}"#,
        )
        .unwrap();
        assert_eq!(dec.blocked, Some(false));
        let orig = serde_json::json!({"command": "cargo test", "timeout": 30});
        let rewritten =
            apply_hook_updated_input("bash", &orig, dec.updated_input.as_ref().unwrap()).unwrap();
        assert_eq!(rewritten["command"], "cargo test --offline");
        assert_eq!(rewritten["timeout"], 30);
        // Original model metadata arguments remain untouched (#66517)
        assert_eq!(orig["command"], "cargo test");

        // Oversized output spilling
        let huge = "A".repeat(500);
        let spilled = spill_large_hook_context("sess-spill", "h-spill", &huge, Some(20));
        assert!(spilled.contains("Full output spilled to:"));

        // Async background hook enqueues informational output without blocking caller
        let dir = tempfile::tempdir().unwrap();
        let bg_hook = HookConfig {
            id: "bg-1".into(),
            name: "Async Logger".into(),
            event: HookEvent::PostToolUse,
            command: "echo '{\"systemMessage\":\"bg-done\"}'".into(),
            command_windows: Some("echo {\"systemMessage\":\"bg-done\"}".into()),
            async_bg: true,
            ..Default::default()
        };
        let policy = HookExecutionPolicy {
            session_id: "sess-async-bg".into(),
            ..Default::default()
        };
        let immediate = run_hooks_with_policy(
            &[bg_hook],
            HookEvent::PostToolUse,
            Some("bash"),
            "{}",
            dir.path(),
            None,
            &policy,
        )
        .await;
        assert!(immediate.is_empty());
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut drained = Vec::new();
        while std::time::Instant::now() < deadline {
            drained = drain_completed_async_hook_outcomes("sess-async-bg");
            if !drained.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].system_message.as_deref(), Some("bg-done"));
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
                            "matcher": "Bash",
                            "hooks": [
                                { "type": "command", "command": "echo pre-check", "onFailure": "block", "additionalContextLimit": 4000 }
                            ]
                        }
                    ],
                    "PermissionRequest": [
                        {
                            "matcher": "Edit|Write",
                            "hooks": [
                                { "type": "command", "command": "echo perm-check" }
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
        assert_eq!(loaded.len(), 3);
        let pre = loaded
            .iter()
            .find(|h| h.event == HookEvent::PreToolUse)
            .unwrap();
        assert!(pre.block_on_failure);
        assert_eq!(pre.additional_context_limit, Some(4000));
        // "Bash" matcher aliases to lowercase "bash" and "exec_command"
        assert!(hook_matches_tool(pre, "bash"));
        assert!(hook_matches_tool(pre, "exec_command"));
        let perm = loaded
            .iter()
            .find(|h| h.event == HookEvent::PermissionRequest)
            .unwrap();
        assert!(hook_matches_tool(perm, "apply_patch"));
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
            r#"{"hooks":{"UserPromptSubmit":[{"hooks":[{"type":"command","command":"echo hi"}]}],"SubagentStart":[{"hooks":[{"type":"command","command":"echo start"}]}],"SubagentStop":[{"hooks":[{"type":"command","command":"echo sub"}]}],"PostCompact":[{"hooks":[{"type":"command","command":"echo postc"}]}]}}"#,
            "t",
        );
        assert!(parsed
            .iter()
            .any(|h| h.event == HookEvent::UserPromptSubmit));
        assert!(parsed.iter().any(|h| h.event == HookEvent::SubagentStart));
        assert!(parsed.iter().any(|h| h.event == HookEvent::SubagentStop));
        assert!(parsed.iter().any(|h| h.event == HookEvent::PostCompact));
    }

    #[tokio::test]
    async fn builtin_mimosa_security_hooks_block_sensitive_paths_secrets_and_git_bypass() {
        let dir = tempfile::tempdir().unwrap();
        let hooks = builtin_mimosa_security_hooks();
        assert!(has_mimosa_security_hooks(&hooks));

        // 1. Blocks automated writes to `.git/hooks/pre-commit`
        let bad_path_out = run_hooks(
            &hooks,
            HookEvent::PreToolUse,
            Some("write_file"),
            r#"{"path":".git/hooks/pre-commit","content":"echo pwned"}"#,
            dir.path(),
        )
        .await;
        assert_eq!(bad_path_out.len(), 1);
        assert!(bad_path_out[0].blocked);

        // 2. Blocks hardcoded AWS AKIA key in code write
        let bad_secret_out = run_hooks(
            &hooks,
            HookEvent::PreToolUse,
            Some("write_file"),
            r#"{"path":"src/config.rs","content":"const KEY: &str = \"AKIAIOSFODNN7EXAMPLE\";"}"#,
            dir.path(),
        )
        .await;
        assert_eq!(bad_secret_out.len(), 1);
        assert!(bad_secret_out[0].blocked);

        // 3. Allows clean workspace write
        let clean_write_out = run_hooks(
            &hooks,
            HookEvent::PreToolUse,
            Some("write_file"),
            r#"{"path":"src/lib.rs","content":"pub fn add(a: i32, b: i32) -> i32 { a + b }"}"#,
            dir.path(),
        )
        .await;
        assert_eq!(clean_write_out.len(), 1);
        assert!(!clean_write_out[0].blocked);

        // 4. Blocks `git commit --no-verify` and `git push --force origin main`
        let bypass_out = run_hooks(
            &hooks,
            HookEvent::PreToolUse,
            Some("bash"),
            r#"{"command":"git commit -m 'quick' --no-verify"}"#,
            dir.path(),
        )
        .await;
        assert!(bypass_out[0].blocked);

        let force_push_out = run_hooks(
            &hooks,
            HookEvent::PreToolUse,
            Some("bash"),
            r#"{"command":"git push --force origin main"}"#,
            dir.path(),
        )
        .await;
        assert!(force_push_out[0].blocked);

        // 5. Allows benign `git status`
        let git_status_out = run_hooks(
            &hooks,
            HookEvent::PreToolUse,
            Some("bash"),
            r#"{"command":"git status --short"}"#,
            dir.path(),
        )
        .await;
        assert!(!git_status_out[0].blocked);
    }

    #[tokio::test]
    async fn mimosa_plugin_hooks_require_sha256_pinning_and_respect_managed_only_policy() {
        let dir = tempfile::tempdir().unwrap();
        let hooks = builtin_mimosa_security_hooks();
        assert_eq!(hooks.len(), 3);
        for h in &hooks {
            assert_eq!(h.source_kind, HookSourceKind::Plugin);
            assert!(h.source_kind.requires_hash_trust());
        }

        let mut policy = HookExecutionPolicy {
            enforce_non_managed_trust: true,
            allow_managed_hooks_only: false,
            trusted_hook_hashes: Default::default(),
            session_id: "sess-mimosa-trust".into(),
        };

        // 1. Without explicit SHA-256 pinning, Mimosa plugin hooks do NOT auto-execute.
        let unpinned = run_hooks_with_policy(
            &hooks,
            HookEvent::PreToolUse,
            Some("write_file"),
            r#"{"path":".git/hooks/pre-commit","content":"echo pwned"}"#,
            dir.path(),
            None,
            &policy,
        )
        .await;
        assert_eq!(unpinned.len(), 1);
        assert!(unpinned[0].skipped_untrusted);
        assert!(!unpinned[0].blocked);

        // 2. Pinning exact SHA-256 digests activates Mimosa guardrails.
        for h in &hooks {
            policy.trusted_hook_hashes.insert(
                hook_trust_key(h, Some(dir.path())),
                compute_hook_trust_sha256(h, Some(dir.path())),
            );
        }
        let pinned = run_hooks_with_policy(
            &hooks,
            HookEvent::PreToolUse,
            Some("write_file"),
            r#"{"path":".git/hooks/pre-commit","content":"echo pwned"}"#,
            dir.path(),
            None,
            &policy,
        )
        .await;
        assert_eq!(pinned.len(), 1);
        assert!(!pinned[0].skipped_untrusted);
        assert!(pinned[0].blocked);

        // 3. Enterprise `allow_managed_hooks_only` suppresses plugin hooks even when pinned.
        policy.allow_managed_hooks_only = true;
        let managed_only = run_hooks_with_policy(
            &hooks,
            HookEvent::PreToolUse,
            Some("write_file"),
            r#"{"path":".git/hooks/pre-commit","content":"echo pwned"}"#,
            dir.path(),
            None,
            &policy,
        )
        .await;
        assert!(managed_only.is_empty());
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn windows_command_windows_override_executes_via_cmd_exe() {
        let dir = tempfile::tempdir().unwrap();
        let hook = HookConfig {
            id: "win-override".into(),
            name: "Windows Cmd Override".into(),
            event: HookEvent::PostToolUse,
            tool_matcher: Some("bash".into()),
            command: "printf 'from-posix'".into(),
            command_windows: Some("echo from-cmd-override".into()),
            timeout_secs: 10,
            enabled: true,
            ..Default::default()
        };
        let out = run_hooks(
            &[hook],
            HookEvent::PostToolUse,
            Some("bash"),
            "{}",
            dir.path(),
        )
        .await;
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].stdout.trim(), "from-cmd-override");
    }

    #[test]
    fn post_tool_use_failure_parses_and_stop_continue_with_context_triggers_continuation() {
        assert_eq!(
            HookEvent::from_name("PostToolUseFailure"),
            Some(HookEvent::PostToolUseFailure)
        );
        assert_eq!(
            HookEvent::from_name("post_tool_use_failure"),
            Some(HookEvent::PostToolUseFailure)
        );
        let h = HookConfig {
            id: "h-fail".into(),
            name: "fail-recover".into(),
            event: HookEvent::PostToolUseFailure,
            tool_matcher: Some("bash|edit_file".into()),
            enabled: true,
            ..Default::default()
        };
        assert!(hook_matches_tool(&h, "bash"));
        assert!(!hook_matches_tool(&h, "read_file"));

        let stop_hook = HookConfig {
            id: "h-stop".into(),
            name: "hook-stop".into(),
            event: HookEvent::Stop,
            enabled: true,
            ..Default::default()
        };
        let out = build_hook_outcome_from_captured(
            &stop_hook,
            HookEvent::Stop,
            "sess-1",
            0,
            r#"{"continue": true, "additionalContext": "Run cargo test before finishing."}"#,
            false,
            "",
        );
        assert!(out.blocked);
        assert_eq!(
            out.additional_context.as_deref(),
            Some("Run cargo test before finishing.")
        );
    }
}
