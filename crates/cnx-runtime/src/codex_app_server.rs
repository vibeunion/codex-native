//! Official `codex app-server` JSON-RPC v2 stdio client bridge.
//!
//! Compiled ONLY when `feature = "codex-harness"` is enabled; physically
//! excluded from `cnx-only` (Pi-Only) builds.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use base64::Engine as _;
use serde_json::{json, Value};
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader,
};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};

use crate::agent::ToolApprovalRequest;
use crate::auth::CredentialStore;
use crate::codex_engine::CodexEngineStatus;
use crate::runtime::{ApprovalRuleScope, PolicyProfile, ToolApprovalDecision};
use crate::sandbox::SandboxMode;
use crate::tools::ask_user::{
    UserQuestionItem, UserQuestionOption, UserQuestionRequest, UserQuestionResponse,
};
use crate::turn_runner::{run_turn_with_failover, TurnFailoverOptions};
use crate::types::{
    AgentEvent, EngineKind, ImageAttachment, Message, ModelConfig, ProviderRateLimitInfo,
    ReasoningEffort, Role, ToolCall,
};
use crate::PiAgent;

/// Returns `true` when `model` speaks OpenAI Responses / ChatGPT OAuth or targets
/// official OpenAI endpoints supported by `codex app-server`.
/// Third-party native protocols (`AnthropicMessages`, `GeminiNative`) and third-party
/// ChatCompletions-only endpoints (`deepseek`, `bigmodel`, `dashscope`, etc.)
/// return `false` so they automatically route directly to built-in `cnx-runtime` (`PiAgent`).
pub fn is_codex_app_server_compatible_model(model: &ModelConfig) -> bool {
    if model.uses_anthropic_api() || model.uses_gemini_api() {
        return false;
    }
    if model.uses_responses_api() {
        return true;
    }
    match model.api_base.as_deref().map(str::trim) {
        None | Some("") => true,
        Some(base) => {
            let lower = base.to_ascii_lowercase();
            lower.contains("api.openai.com") || lower.contains("chatgpt.com/backend-api")
        }
    }
}

/// Evaluates whether the active turn should execute on official `codex app-server`.
pub fn should_route_turn_to_codex_app_server(
    engine: EngineKind,
    codex_status: &CodexEngineStatus,
    model: &ModelConfig,
    requires_pi_exclusive_tools: bool,
) -> bool {
    engine == EngineKind::CodexCompatible
        && codex_status.installed
        && codex_status.app_server_supported
        && codex_status.binary_path.is_some()
        && is_codex_app_server_compatible_model(model)
        && !requires_pi_exclusive_tools
}

pub const fn codex_sandbox_wire_value(mode: SandboxMode) -> &'static str {
    match mode {
        SandboxMode::ReadOnly => "read-only",
        SandboxMode::WorkspaceWrite => "workspace-write",
        SandboxMode::FullAccess => "danger-full-access",
    }
}

pub const fn codex_approval_policy_wire_value(
    profile: PolicyProfile,
    plan_mode: bool,
) -> &'static str {
    if plan_mode {
        return "untrusted";
    }
    match profile {
        PolicyProfile::CodexStrict => "untrusted",
        PolicyProfile::PiBalanced => "on-request",
        PolicyProfile::PiUnrestricted => "never",
    }
}

#[derive(Clone)]
pub struct CodexAppServerTurnSpec {
    pub binary_path: std::path::PathBuf,
    pub workspace_dir: std::path::PathBuf,
    pub model_config: ModelConfig,
    pub reasoning_effort: ReasoningEffort,
    pub sandbox_mode: SandboxMode,
    pub policy_profile: PolicyProfile,
    pub plan_mode: bool,
    pub existing_codex_thread_id: Option<String>,
    pub rollback_turns: u32,
    pub preapproved_keys: HashSet<String>,
    pub steer_queue: Arc<Mutex<VecDeque<String>>>,
    pub interrupt_flag: Arc<std::sync::atomic::AtomicBool>,
    pub personality: Option<cnx_protocol::types::AgentPersonality>,
    pub tool_approvals: Option<mpsc::Sender<ToolApprovalRequest>>,
    pub question_handler: Option<mpsc::UnboundedSender<UserQuestionRequest>>,
    pub mcp_elicitations: Option<mpsc::Sender<cnx_mcp::McpElicitationRequest>>,
}

#[derive(Debug, Clone)]
pub struct CodexAppServerTurnOutcome {
    pub codex_thread_id: String,
    pub emitted_side_effects: bool,
}

struct ScopedTempDir(std::path::PathBuf);

impl ScopedTempDir {
    fn create() -> Result<Self> {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "cnx-codex-turn-{}-{nanos}-{seq}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("Failed creating temporary image dir {}", dir.display()))?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScopedTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn write_json_line<W: AsyncWrite + Unpin>(writer: &mut W, payload: &Value) -> Result<()> {
    let mut line = serde_json::to_string(payload)?;
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await?;
    Ok(())
}

fn format_prior_context_bridge(messages: &[Message], last_user_idx: usize) -> Option<String> {
    let prior: Vec<&Message> = messages[..last_user_idx]
        .iter()
        .filter(|m| matches!(m.role, Role::User | Role::Assistant) && !m.content.trim().is_empty())
        .collect();
    if prior.is_empty() {
        return None;
    }
    let start = prior.len().saturating_sub(8);
    let mut block =
        String::from("[Prior conversation context from earlier turns in this session]\n");
    for msg in &prior[start..] {
        let tag = if msg.role == Role::User {
            "User"
        } else {
            "Assistant"
        };
        let snippet: String = msg.content.trim().chars().take(1200).collect();
        block.push_str(&format!("{tag}: {snippet}\n\n"));
    }
    block.push_str("[Current user request]\n");
    Some(block)
}

fn build_turn_input_items(
    prompt_text: &str,
    images: &[ImageAttachment],
    temp_dir: &Path,
) -> Vec<Value> {
    let mut items = Vec::new();
    if !prompt_text.trim().is_empty() || images.is_empty() {
        items.push(json!({
            "type": "text",
            "text": prompt_text,
        }));
    }
    for (idx, img) in images.iter().enumerate() {
        let ext = if img.mime_type.contains("jpeg") || img.mime_type.contains("jpg") {
            "jpg"
        } else if img.mime_type.contains("webp") {
            "webp"
        } else if img.mime_type.contains("gif") {
            "gif"
        } else {
            "png"
        };
        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(img.data_base64.trim())
        {
            let img_path = temp_dir.join(format!("input_{idx}.{ext}"));
            if std::fs::write(&img_path, bytes).is_ok() {
                items.push(json!({
                    "type": "localImage",
                    "path": img_path.to_string_lossy(),
                }));
                continue;
            }
        }
        items.push(json!({
            "type": "image",
            "url": format!("data:{};base64,{}", img.mime_type, img.data_base64.trim()),
        }));
    }
    items
}

fn extract_command_string(val: &Value) -> String {
    if let Some(s) = val.as_str() {
        return s.to_string();
    }
    if let Some(arr) = val.as_array() {
        return arr
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" ");
    }
    String::new()
}

fn map_item_to_tool_call(item: &Value) -> Option<(String, String, Value)> {
    let item_type = item.get("type").and_then(Value::as_str)?;
    let id = item
        .get("id")
        .or_else(|| item.get("itemId"))
        .and_then(Value::as_str)
        .unwrap_or("item-0")
        .to_string();
    match item_type {
        "commandExecution" => {
            let cmd = item
                .get("command")
                .map(extract_command_string)
                .unwrap_or_default();
            let cwd = item.get("cwd").and_then(Value::as_str).unwrap_or_default();
            let args = if cwd.is_empty() {
                json!({ "command": cmd })
            } else {
                json!({ "command": cmd, "workdir": cwd })
            };
            Some((id, "bash".into(), args))
        }
        "fileChange" => {
            let changes = item.get("changes").cloned().unwrap_or_else(|| json!([]));
            let mut paths = Vec::new();
            if let Some(arr) = changes.as_array() {
                for ch in arr {
                    if let Some(p) = ch.get("path").and_then(Value::as_str) {
                        paths.push(p.to_string());
                    }
                }
            }
            let args = if let Some(first) = paths.first() {
                json!({ "path": first, "paths": paths, "changes": changes })
            } else {
                json!({ "changes": changes })
            };
            Some((id, "apply_patch".into(), args))
        }
        "mcpToolCall" => {
            let server = item.get("server").and_then(Value::as_str).unwrap_or("mcp");
            let tool = item.get("tool").and_then(Value::as_str).unwrap_or("call");
            let arguments = item.get("arguments").cloned().unwrap_or_else(|| json!({}));
            Some((id, format!("mcp__{server}__{tool}"), arguments))
        }
        "webSearch" => {
            let query = item
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or_default();
            Some((id, "web_search".into(), json!({ "query": query })))
        }
        "imageView" => {
            let path = item.get("path").and_then(Value::as_str).unwrap_or_default();
            Some((id, "view_image".into(), json!({ "path": path })))
        }
        _ => None,
    }
}

fn extract_completed_tool_output(item: &Value) -> (String, bool) {
    let item_type = item.get("type").and_then(Value::as_str).unwrap_or_default();
    let status = item
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("completed");
    let mut is_error = matches!(status, "failed" | "declined" | "error");

    match item_type {
        "commandExecution" => {
            let mut out = item
                .get("aggregatedOutput")
                .or_else(|| item.get("output"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if let Some(code) = item.get("exitCode").and_then(Value::as_i64) {
                if code != 0 {
                    is_error = true;
                    if out.trim().is_empty() {
                        out = format!("[process exited with code {code}]");
                    } else {
                        out.push_str(&format!("\n[process exited with code {code}]"));
                    }
                }
            }
            if out.trim().is_empty() {
                out = if status == "declined" {
                    "Command declined by user.".into()
                } else {
                    "(command completed with no output)".into()
                };
            }
            (out, is_error)
        }
        "fileChange" => {
            let mut lines = Vec::new();
            if let Some(arr) = item.get("changes").and_then(Value::as_array) {
                for ch in arr {
                    let path = ch.get("path").and_then(Value::as_str).unwrap_or("file");
                    let kind = ch
                        .get("kind")
                        .and_then(|k| k.as_str().or_else(|| k.get("type").and_then(Value::as_str)))
                        .unwrap_or("updated");
                    lines.push(format!("{kind}: {path}"));
                    if let Some(diff) = ch.get("diff").and_then(Value::as_str) {
                        if !diff.trim().is_empty() {
                            lines.push(diff.to_string());
                        }
                    }
                }
            }
            if lines.is_empty() {
                lines.push(if status == "declined" {
                    "File change declined by user.".into()
                } else {
                    "File changes applied.".into()
                });
            }
            (lines.join("\n"), is_error)
        }
        "mcpToolCall" => {
            if let Some(err) = item.get("error") {
                if !err.is_null() {
                    let msg = err
                        .get("message")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| err.to_string());
                    return (msg, true);
                }
            }
            if let Some(res) = item.get("result") {
                if let Some(s) = res.as_str() {
                    return (s.to_string(), is_error);
                }
                if let Some(content) = res.get("content").and_then(Value::as_array) {
                    let text = content
                        .iter()
                        .filter_map(|c| c.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("\n");
                    if !text.is_empty() {
                        return (text, is_error);
                    }
                }
                return (res.to_string(), is_error);
            }
            ("(MCP tool completed)".into(), is_error)
        }
        "webSearch" => {
            let query = item
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or_default();
            (format!("Searched web for: {query}"), is_error)
        }
        "imageView" => {
            let path = item.get("path").and_then(Value::as_str).unwrap_or("image");
            (format!("Viewed image: {path}"), is_error)
        }
        _ => (String::new(), is_error),
    }
}

fn extract_completed_tool_images(item: &Value) -> Vec<ImageAttachment> {
    let mut images = Vec::new();
    let item_type = item.get("type").and_then(Value::as_str).unwrap_or_default();
    if item_type == "mcpToolCall" {
        if let Some(content) = item.pointer("/result/content").and_then(Value::as_array) {
            for entry in content {
                if entry.get("type").and_then(Value::as_str) == Some("image") {
                    if let Some(raw_data) = entry
                        .get("data")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        let mime_type = entry
                            .get("mimeType")
                            .or_else(|| entry.get("mime_type"))
                            .and_then(Value::as_str)
                            .unwrap_or("image/png")
                            .to_string();
                        images.push(ImageAttachment {
                            mime_type,
                            data_base64: raw_data.to_string(),
                            width: None,
                            height: None,
                        });
                    }
                }
            }
        }
    } else if item_type == "imageView" {
        if let Some(path_str) = item.get("path").and_then(Value::as_str).map(str::trim) {
            let p = Path::new(path_str);
            if p.is_file() {
                if let Ok(meta) = std::fs::metadata(p) {
                    if meta.len() <= 10 * 1024 * 1024 {
                        if let Ok(bytes) = std::fs::read(p) {
                            let ext = p
                                .extension()
                                .and_then(|e| e.to_str())
                                .unwrap_or("png")
                                .to_ascii_lowercase();
                            let mime_type = match ext.as_str() {
                                "jpg" | "jpeg" => "image/jpeg",
                                "webp" => "image/webp",
                                "gif" => "image/gif",
                                _ => "image/png",
                            }
                            .to_string();
                            images.push(ImageAttachment {
                                mime_type,
                                data_base64: base64::engine::general_purpose::STANDARD
                                    .encode(&bytes),
                                width: None,
                                height: None,
                            });
                        }
                    }
                }
            }
        }
    }
    images
}

/// Returns `true` when an app-server reverse approval request carries unsandboxed,
/// network-escalated, or out-of-workspace root permissions that must NEVER inherit
/// wildcard (`*`) or sandboxed prefix session approvals.
pub fn request_requires_fresh_unsandboxed_approval(params: &Value) -> bool {
    if params
        .get("unsandboxed")
        .or_else(|| params.get("dangerouslyDisableSandbox"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return true;
    }
    if let Some(sp) = params
        .get("sandboxPermissions")
        .or_else(|| params.get("sandbox_permissions"))
        .and_then(Value::as_str)
    {
        let norm = sp.trim().to_ascii_lowercase();
        if matches!(
            norm.as_str(),
            "require_escalated"
                | "requireescalated"
                | "with_additional_permissions"
                | "withadditionalpermissions"
                | "danger_full_access"
                | "danger-full-access"
                | "unsandboxed"
        ) {
            return true;
        }
    }
    if let Some(add) = params
        .get("additionalPermissions")
        .or_else(|| params.get("additional_permissions"))
    {
        match add {
            Value::Object(map) if !map.is_empty() => return true,
            Value::Array(arr) if !arr.is_empty() => return true,
            Value::Bool(true) => return true,
            _ => {}
        }
    }
    if params
        .get("networkApprovalContext")
        .or_else(|| params.get("network_approval_context"))
        .is_some_and(|v| !v.is_null())
    {
        return true;
    }
    if params
        .get("grantRoot")
        .or_else(|| params.get("grant_root"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return true;
    }
    false
}

fn resolve_refreshed_auth_tokens(spec: &CodexAppServerTurnSpec) -> Result<Value> {
    let store = CredentialStore::new(CredentialStore::default_path());
    if let Ok(accounts) = store.load_account_tokens() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if let Some(cred) = accounts
            .values()
            .find(|c| !c.access_token.trim().is_empty() && !c.is_expired(now))
            .or_else(|| {
                accounts
                    .values()
                    .find(|c| !c.access_token.trim().is_empty())
            })
        {
            let acct_id = cred
                .account_id
                .clone()
                .or_else(|| crate::auth::extract_jwt_profile(&cred.access_token).account_id);
            return Ok(json!({
                "accessToken": cred.access_token,
                "accountId": acct_id,
            }));
        }
    }
    if let Some(tok) = spec
        .model_config
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let acct_id = crate::auth::extract_jwt_profile(tok).account_id;
        return Ok(json!({
            "accessToken": tok,
            "accountId": acct_id,
        }));
    }
    bail!("No active OAuth token available to refresh app-server session")
}

async fn handle_server_reverse_request(
    method: &str,
    params: &Value,
    spec: &CodexAppServerTurnSpec,
    approved_keys: &mut HashSet<String>,
) -> Result<Value> {
    match method {
        "item/commandExecution/requestApproval" | "execCommandApproval" => {
            let item_id = params
                .get("itemId")
                .or_else(|| params.get("callId"))
                .and_then(Value::as_str)
                .unwrap_or("cmd-approval")
                .to_string();
            let cmd = params
                .get("command")
                .map(extract_command_string)
                .unwrap_or_default();
            let raw_reason = params
                .get("reason")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("执行终端命令 / Execute shell command");
            let outbound_preview = crate::detect_outbound_submission_command(&cmd)
                .filter(|o| o.kind.always_requires_preview_confirmation());
            let requires_fresh_escalation =
                request_requires_fresh_unsandboxed_approval(params) || outbound_preview.is_some();
            let reason = if let Some(ref ob) = outbound_preview {
                ob.kind.policy_reason().to_string()
            } else if requires_fresh_escalation {
                format!("[提权/非沙箱执行审批 · Fresh Escalation] {raw_reason}")
            } else {
                raw_reason.to_string()
            };
            let amendment = params.get("proposedExecpolicyAmendment").cloned();
            let cmd_head = cmd
                .split_whitespace()
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("command");
            let approval_key = if let Some(ref ob) = outbound_preview {
                ob.kind.approval_key().to_string()
            } else if requires_fresh_escalation {
                format!("unsandboxed:bash:{item_id}")
            } else {
                format!("bash:{cmd_head}")
            };

            if !requires_fresh_escalation
                && (spec.policy_profile == PolicyProfile::PiUnrestricted
                    || approved_keys.contains("*")
                    || approved_keys.contains(&approval_key))
            {
                return Ok(json!({ "decision": "accept" }));
            }
            let Some(ref approvals_tx) = spec.tool_approvals else {
                return Ok(json!({ "decision": "decline" }));
            };
            let call = ToolCall {
                id: item_id,
                name: "bash".into(),
                arguments: json!({
                    "command": cmd,
                    "unsandboxed": requires_fresh_escalation,
                }),
            };
            let (tx, rx) = oneshot::channel();
            if approvals_tx
                .send(ToolApprovalRequest {
                    call,
                    reason,
                    approval_key: approval_key.clone(),
                    decision: tx,
                })
                .await
                .is_err()
            {
                return Ok(json!({ "decision": "cancel" }));
            }
            match rx
                .await
                .unwrap_or(ToolApprovalDecision::Deny { reason: None })
            {
                ToolApprovalDecision::AllowOnce => Ok(json!({ "decision": "accept" })),
                ToolApprovalDecision::AllowForSession => {
                    if requires_fresh_escalation {
                        Ok(json!({ "decision": "accept" }))
                    } else {
                        approved_keys.insert(approval_key);
                        Ok(json!({ "decision": "acceptForSession" }))
                    }
                }
                ToolApprovalDecision::AllowAllForSession => {
                    if requires_fresh_escalation {
                        Ok(json!({ "decision": "accept" }))
                    } else {
                        approved_keys.insert("*".into());
                        approved_keys.insert(approval_key);
                        Ok(json!({ "decision": "acceptForSession" }))
                    }
                }
                ToolApprovalDecision::AllowWithRule {
                    pattern,
                    scope: ApprovalRuleScope::Global | ApprovalRuleScope::Project,
                } => {
                    if requires_fresh_escalation {
                        let _ = pattern;
                        Ok(json!({ "decision": "accept" }))
                    } else {
                        approved_keys.insert(approval_key);
                        if let Some(amend) = amendment.filter(|a| a.is_array()) {
                            Ok(json!({
                                "decision": {
                                    "acceptWithExecpolicyAmendment": {
                                        "execpolicy_amendment": amend
                                    }
                                }
                            }))
                        } else {
                            let _ = pattern;
                            Ok(json!({ "decision": "acceptForSession" }))
                        }
                    }
                }
                ToolApprovalDecision::Deny { .. } => Ok(json!({ "decision": "decline" })),
            }
        }
        "item/fileChange/requestApproval" | "applyPatchApproval" => {
            let item_id = params
                .get("itemId")
                .or_else(|| params.get("callId"))
                .and_then(Value::as_str)
                .unwrap_or("patch-approval")
                .to_string();
            let requires_fresh_escalation = request_requires_fresh_unsandboxed_approval(params);
            let raw_reason = params
                .get("reason")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("修改工作区文件 / Modify workspace file");
            let reason = if requires_fresh_escalation {
                format!("[工作区外路径授权 · External Root Grant] {raw_reason}")
            } else {
                raw_reason.to_string()
            };
            let approval_key = if requires_fresh_escalation {
                format!("unsandboxed:apply_patch:{item_id}")
            } else {
                "tool:apply_patch".to_string()
            };

            if !requires_fresh_escalation
                && (spec.policy_profile == PolicyProfile::PiUnrestricted
                    || approved_keys.contains("*")
                    || approved_keys.contains(&approval_key))
            {
                return Ok(json!({ "decision": "accept" }));
            }
            let Some(ref approvals_tx) = spec.tool_approvals else {
                return Ok(json!({ "decision": "decline" }));
            };
            let call = ToolCall {
                id: item_id,
                name: "apply_patch".into(),
                arguments: params.clone(),
            };
            let (tx, rx) = oneshot::channel();
            if approvals_tx
                .send(ToolApprovalRequest {
                    call,
                    reason,
                    approval_key: approval_key.clone(),
                    decision: tx,
                })
                .await
                .is_err()
            {
                return Ok(json!({ "decision": "cancel" }));
            }
            match rx
                .await
                .unwrap_or(ToolApprovalDecision::Deny { reason: None })
            {
                ToolApprovalDecision::AllowOnce => Ok(json!({ "decision": "accept" })),
                ToolApprovalDecision::AllowForSession
                | ToolApprovalDecision::AllowWithRule { .. } => {
                    if requires_fresh_escalation {
                        Ok(json!({ "decision": "accept" }))
                    } else {
                        approved_keys.insert(approval_key);
                        Ok(json!({ "decision": "acceptForSession" }))
                    }
                }
                ToolApprovalDecision::AllowAllForSession => {
                    if requires_fresh_escalation {
                        Ok(json!({ "decision": "accept" }))
                    } else {
                        approved_keys.insert("*".into());
                        approved_keys.insert(approval_key);
                        Ok(json!({ "decision": "acceptForSession" }))
                    }
                }
                ToolApprovalDecision::Deny { .. } => Ok(json!({ "decision": "decline" })),
            }
        }
        "item/tool/requestUserInput" => {
            let Some(ref q_tx) = spec.question_handler else {
                return Ok(json!({ "answers": {} }));
            };
            let raw_questions = params
                .get("questions")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut items = Vec::new();
            let mut q_ids = Vec::new();
            for (idx, q) in raw_questions.iter().enumerate() {
                let qid = q
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("q_{idx}"));
                let header = q
                    .get("header")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                let raw_q = q
                    .get("question")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                let question = if !header.is_empty() && !header.eq_ignore_ascii_case("question") {
                    format!("{header}: {raw_q}")
                } else {
                    raw_q.to_string()
                };
                let options = q
                    .get("options")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|o| {
                                let label = o.get("label").and_then(Value::as_str)?.to_string();
                                let description = o
                                    .get("description")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string);
                                Some(UserQuestionOption { label, description })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let multi_select = q
                    .get("multiSelect")
                    .or_else(|| q.get("allowMultiple"))
                    .or_else(|| q.get("multi_select"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                q_ids.push(qid);
                items.push(UserQuestionItem {
                    question,
                    options,
                    multi_select,
                    non_blocking: false,
                    default_assumption: None,
                });
            }
            let (ans_tx, ans_rx) = oneshot::channel();
            let req_id = params
                .get("itemId")
                .and_then(Value::as_str)
                .unwrap_or("codex-q")
                .to_string();
            if q_tx
                .send(UserQuestionRequest {
                    id: req_id,
                    questions: items,
                    answer_tx: ans_tx,
                })
                .is_err()
            {
                return Ok(json!({ "answers": {} }));
            }
            let resp = ans_rx.await.unwrap_or(UserQuestionResponse {
                answers: Vec::new(),
                cancelled: true,
            });
            let mut answers_map = serde_json::Map::new();
            if !resp.cancelled {
                for (idx, qid) in q_ids.into_iter().enumerate() {
                    let chosen = resp.answers.get(idx).cloned().unwrap_or_default();
                    answers_map.insert(qid, json!({ "answers": chosen }));
                }
            }
            Ok(json!({ "answers": answers_map }))
        }
        "mcpServer/elicitation/request" => {
            let Some(ref elicit_tx) = spec.mcp_elicitations else {
                return Ok(json!({ "action": "decline" }));
            };
            let server_id = params
                .get("serverName")
                .or_else(|| params.get("serverId"))
                .or_else(|| params.get("server"))
                .and_then(Value::as_str)
                .unwrap_or("mcp")
                .to_string();
            let message = params
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("MCP server requested structured input")
                .to_string();
            let requested_schema = params
                .get("requestedSchema")
                .or_else(|| params.get("requested_schema"))
                .cloned()
                .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
            let req_id_val = params
                .get("requestId")
                .or_else(|| params.get("id"))
                .cloned()
                .unwrap_or_else(|| json!("mcp-elicit"));
            let (tx, rx) = oneshot::channel();
            if elicit_tx
                .send(cnx_mcp::McpElicitationRequest {
                    id: req_id_val,
                    server_id,
                    message,
                    requested_schema,
                    responder: tx,
                })
                .await
                .is_err()
            {
                return Ok(json!({ "action": "cancel" }));
            }
            let resp = rx
                .await
                .unwrap_or_else(|_| cnx_mcp::McpElicitationResponse::cancel());
            let mut out = serde_json::Map::new();
            out.insert("action".into(), json!(resp.action));
            if let Some(content) = resp.content {
                out.insert("content".into(), content);
            }
            Ok(Value::Object(out))
        }
        m if m.ends_with("AuthTokens/refresh") || m == "auth/refreshTokens" => {
            resolve_refreshed_auth_tokens(spec)
        }
        other => bail!("Unsupported reverse request method from codex app-server: {other}"),
    }
}

async fn read_response_for_id<R: AsyncBufRead + Unpin, W: AsyncWrite + Unpin>(
    lines: &mut tokio::io::Lines<R>,
    writer: &mut W,
    expected_id: i64,
    spec: &CodexAppServerTurnSpec,
    approved_keys: &mut HashSet<String>,
) -> Result<Value> {
    loop {
        let Some(line) = lines
            .next_line()
            .await
            .context("Failed reading JSON-RPC line from codex app-server")?
        else {
            bail!("codex app-server closed stdio before replying to request #{expected_id}");
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = serde_json::from_str(trimmed)
            .with_context(|| format!("Invalid JSON from codex app-server: {trimmed}"))?;

        if let (Some(req_id), Some(method)) =
            (msg.get("id"), msg.get("method").and_then(Value::as_str))
        {
            let params = msg.get("params").unwrap_or(&Value::Null);
            match handle_server_reverse_request(method, params, spec, approved_keys).await {
                Ok(result) => {
                    write_json_line(writer, &json!({ "id": req_id, "result": result })).await?;
                }
                Err(err) => {
                    write_json_line(
                        writer,
                        &json!({
                            "id": req_id,
                            "error": { "code": -32601, "message": err.to_string() }
                        }),
                    )
                    .await?;
                }
            }
            continue;
        }

        if msg.get("id").and_then(Value::as_i64) == Some(expected_id) {
            if let Some(err) = msg.get("error").filter(|e| !e.is_null()) {
                let code = err.get("code").and_then(Value::as_i64).unwrap_or(-1);
                let message = err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown RPC error");
                bail!("codex app-server RPC error ({code}): {message}");
            }
            return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

/// Performs the one-time `initialize` -> `initialized` JSON-RPC handshake on a newly spawned
/// `codex app-server` stream so warm pooled processes reuse MCP connections across turns.
pub async fn initialize_codex_app_server_io<R, W>(
    lines: &mut tokio::io::Lines<R>,
    writer: &mut W,
    next_req_id: &mut i64,
    spec: &CodexAppServerTurnSpec,
) -> Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut approved_keys = spec.preapproved_keys.clone();
    let init_id = *next_req_id;
    *next_req_id += 1;
    write_json_line(
        writer,
        &json!({
            "id": init_id,
            "method": "initialize",
            "params": {
                "clientInfo": {
                    "name": "codex_native",
                    "title": "Codex Native",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "capabilities": {
                    "experimentalApi": false
                }
            }
        }),
    )
    .await?;
    tokio::time::timeout(
        Duration::from_secs(10),
        read_response_for_id(lines, writer, init_id, spec, &mut approved_keys),
    )
    .await
    .context("Timed out waiting for codex app-server initialize handshake")??;

    write_json_line(writer, &json!({ "method": "initialized", "params": {} })).await?;
    Ok(())
}

/// Core transport-agnostic `codex app-server` v2 protocol state machine (cold handshake + turn).
pub async fn drive_codex_app_server_turn_io<R, W>(
    reader: R,
    mut writer: W,
    spec: &CodexAppServerTurnSpec,
    messages: &mut Vec<Message>,
    event_tx: &mpsc::Sender<AgentEvent>,
) -> Result<CodexAppServerTurnOutcome>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut lines = reader.lines();
    let mut next_req_id: i64 = 1;
    initialize_codex_app_server_io(&mut lines, &mut writer, &mut next_req_id, spec).await?;
    drive_warm_codex_app_server_turn_io(
        &mut lines,
        &mut writer,
        &mut next_req_id,
        spec,
        messages,
        event_tx,
    )
    .await
}

/// Drives a single turn over an already-initialized warm `codex app-server` stream.
pub async fn drive_warm_codex_app_server_turn_io<R, W>(
    lines: &mut tokio::io::Lines<R>,
    mut writer: &mut W,
    next_req_id: &mut i64,
    spec: &CodexAppServerTurnSpec,
    messages: &mut Vec<Message>,
    event_tx: &mpsc::Sender<AgentEvent>,
) -> Result<CodexAppServerTurnOutcome>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let last_user_idx = messages
        .iter()
        .rposition(|m| m.role == Role::User)
        .context("codex app-server turn requires at least one user message")?;
    let user_prompt_raw = messages[last_user_idx].content.clone();
    let user_images = messages[last_user_idx].images.clone().unwrap_or_default();
    let mut approved_keys = spec.preapproved_keys.clone();
    spec.interrupt_flag
        .store(false, std::sync::atomic::Ordering::Release);

    // 2. `thread/resume` (when session already has a `codex_thread_id`) or `thread/start`
    let sandbox_str = codex_sandbox_wire_value(spec.sandbox_mode);
    let approval_str = codex_approval_policy_wire_value(spec.policy_profile, spec.plan_mode);
    let cwd_str = spec.workspace_dir.to_string_lossy().to_string();

    let mut resumed_existing = false;
    let mut resolved_thread_id = None;

    if let Some(ref existing_tid) = spec
        .existing_codex_thread_id
        .as_ref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        let resume_id = *next_req_id;
        *next_req_id += 1;
        write_json_line(
            &mut writer,
            &json!({
                "id": resume_id,
                "method": "thread/resume",
                "params": {
                    "threadId": existing_tid,
                    "cwd": cwd_str,
                    "model": spec.model_config.model,
                    "sandbox": sandbox_str,
                    "approvalPolicy": approval_str,
                }
            }),
        )
        .await?;
        if let Ok(Ok(res)) = tokio::time::timeout(
            Duration::from_secs(10),
            read_response_for_id(lines, &mut writer, resume_id, spec, &mut approved_keys),
        )
        .await
        {
            if let Some(tid) = res
                .pointer("/thread/id")
                .or_else(|| res.get("threadId"))
                .and_then(Value::as_str)
            {
                if spec.rollback_turns > 0 {
                    let rb_id = *next_req_id;
                    *next_req_id += 1;
                    write_json_line(
                        &mut writer,
                        &json!({
                            "id": rb_id,
                            "method": "thread/rollback",
                            "params": {
                                "threadId": tid,
                                "numTurns": spec.rollback_turns,
                            }
                        }),
                    )
                    .await?;
                    if tokio::time::timeout(
                        Duration::from_secs(10),
                        read_response_for_id(lines, &mut writer, rb_id, spec, &mut approved_keys),
                    )
                    .await
                    .is_ok_and(|r| r.is_ok())
                    {
                        resolved_thread_id = Some(tid.to_string());
                        resumed_existing = true;
                    }
                } else {
                    resolved_thread_id = Some(tid.to_string());
                    resumed_existing = true;
                }
            }
        }
    }

    let codex_thread_id = match resolved_thread_id {
        Some(tid) => tid,
        None => {
            let start_id = *next_req_id;
            *next_req_id += 1;
            write_json_line(
                &mut writer,
                &json!({
                    "id": start_id,
                    "method": "thread/start",
                    "params": {
                        "cwd": cwd_str,
                        "model": spec.model_config.model,
                        "sandbox": sandbox_str,
                        "approvalPolicy": approval_str,
                    }
                }),
            )
            .await?;
            let res = tokio::time::timeout(
                Duration::from_secs(10),
                read_response_for_id(lines, &mut writer, start_id, spec, &mut approved_keys),
            )
            .await
            .context("Timed out waiting for codex app-server thread/start")??;
            res.pointer("/thread/id")
                .or_else(|| res.get("threadId"))
                .and_then(Value::as_str)
                .context("codex app-server thread/start missing thread.id")?
                .to_string()
        }
    };

    // 3. Prepare `turn/start` input (bridging prior local turns if starting a fresh Codex thread)
    let effective_prompt = if !resumed_existing {
        match format_prior_context_bridge(messages, last_user_idx) {
            Some(prefix) => format!("{prefix}{user_prompt_raw}"),
            None => user_prompt_raw,
        }
    } else {
        user_prompt_raw
    };

    let temp_img_dir = ScopedTempDir::create()?;
    let input_items = build_turn_input_items(&effective_prompt, &user_images, temp_img_dir.path());

    let turn_req_id = *next_req_id;
    *next_req_id += 1;
    let mut turn_params = json!({
        "threadId": codex_thread_id,
        "input": input_items,
        "cwd": cwd_str,
        "model": spec.model_config.model,
        "sandbox": sandbox_str,
        "approvalPolicy": approval_str,
    });
    if let Some(effort) = spec.reasoning_effort.as_api_str() {
        turn_params["effort"] = json!(effort);
        turn_params["summary"] = json!("auto");
    } else if crate::builtin_model_capabilities(&spec.model_config.model).supports_reasoning() {
        turn_params["summary"] = json!("auto");
    }
    write_json_line(
        &mut writer,
        &json!({
            "id": turn_req_id,
            "method": "turn/start",
            "params": turn_params,
        }),
    )
    .await?;

    // 4. Multiplex streaming events, reverse approvals, and mid-turn `turn/steer`
    let mut active_turn_id: Option<String> = None;
    let mut emitted_side_effects = false;
    let mut pending_text = String::new();
    let mut pending_reasoning = String::new();
    let mut streamed_delta_items: HashSet<String> = HashSet::new();
    let mut active_tool_names: HashMap<String, String> = HashMap::new();
    let mut total_tokens_seen: Option<u64> = None;
    let mut steer_tick = tokio::time::interval(Duration::from_millis(80));
    steer_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = steer_tick.tick() => {
                let Some(ref turn_id) = active_turn_id else {
                    continue;
                };
                if spec
                    .interrupt_flag
                    .swap(false, std::sync::atomic::Ordering::AcqRel)
                {
                    let int_id = *next_req_id;
                    *next_req_id += 1;
                    write_json_line(
                        &mut writer,
                        &json!({
                            "id": int_id,
                            "method": "turn/interrupt",
                            "params": {
                                "threadId": codex_thread_id,
                                "turnId": turn_id,
                            }
                        }),
                    )
                    .await?;
                    emitted_side_effects = true;
                }
                let queued_steers: Vec<String> = spec
                    .steer_queue
                    .lock()
                    .map(|mut q| q.drain(..).collect())
                    .unwrap_or_default();
                for steer_msg in queued_steers {
                    if steer_msg.trim().is_empty() {
                        continue;
                    }
                    let steer_id = *next_req_id;
                    *next_req_id += 1;
                    write_json_line(
                        &mut writer,
                        &json!({
                            "id": steer_id,
                            "method": "turn/steer",
                            "params": {
                                "threadId": codex_thread_id,
                                "expectedTurnId": turn_id,
                                "input": [{ "type": "text", "text": steer_msg }],
                            }
                        }),
                    )
                    .await?;
                    emitted_side_effects = true;
                    let _ = event_tx
                        .send(AgentEvent::SteerInjected {
                            content: steer_msg.clone(),
                        })
                        .await;
                    messages.push(Message::user(steer_msg));
                }
            }
            maybe_line = lines.next_line() => {
                let Some(line) = maybe_line.context("Error reading codex app-server stream")? else {
                    bail!("codex app-server exited before turn/completed");
                };
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let msg: Value = serde_json::from_str(trimmed)
                    .with_context(|| format!("Invalid JSON-RPC payload from codex app-server: {trimmed}"))?;

                // Server-to-client reverse request (`id` + `method`)
                if let (Some(req_id), Some(method)) = (msg.get("id"), msg.get("method").and_then(Value::as_str)) {
                    let params = msg.get("params").unwrap_or(&Value::Null);
                    emitted_side_effects = true;
                    match handle_server_reverse_request(method, params, spec, &mut approved_keys).await {
                        Ok(result) => {
                            write_json_line(&mut writer, &json!({ "id": req_id, "result": result })).await?;
                        }
                        Err(err) => {
                            write_json_line(
                                &mut writer,
                                &json!({
                                    "id": req_id,
                                    "error": { "code": -32601, "message": err.to_string() }
                                }),
                            )
                            .await?;
                        }
                    }
                    continue;
                }

                // Response to `turn/start` or `turn/steer`
                if let Some(resp_id) = msg.get("id").and_then(Value::as_i64) {
                    if let Some(err) = msg.get("error").filter(|e| !e.is_null()) {
                        let code = err.get("code").and_then(Value::as_i64).unwrap_or(-1);
                        let message = err
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("codex app-server turn RPC error");
                        if resp_id == turn_req_id {
                            bail!("codex app-server turn/start failed ({code}): {message}");
                        }
                    } else if resp_id == turn_req_id {
                        if let Some(tid) = msg
                            .pointer("/result/turn/id")
                            .or_else(|| msg.pointer("/result/turnId"))
                            .and_then(Value::as_str)
                        {
                            active_turn_id = Some(tid.to_string());
                        }
                    }
                    continue;
                }

                // Streaming notification (`method`, no `id`)
                let Some(method) = msg.get("method").and_then(Value::as_str) else {
                    continue;
                };
                let params = msg.get("params").unwrap_or(&Value::Null);

                match method {
                    "turn/started" => {
                        if let Some(tid) = params
                            .pointer("/turn/id")
                            .or_else(|| params.get("turnId"))
                            .and_then(Value::as_str)
                        {
                            active_turn_id = Some(tid.to_string());
                        }
                    }
                    "item/agentMessage/delta" => {
                        if let Some(delta) = params.get("delta").and_then(Value::as_str) {
                            if !delta.is_empty() {
                                if let Some(item_id) = params.get("itemId").and_then(Value::as_str) {
                                    streamed_delta_items.insert(item_id.to_string());
                                }
                                emitted_side_effects = true;
                                pending_text.push_str(delta);
                                let _ = event_tx.send(AgentEvent::TextDelta(delta.to_string())).await;
                            }
                        }
                    }
                    "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                        if let Some(delta) = params.get("delta").and_then(Value::as_str) {
                            if !delta.is_empty() {
                                emitted_side_effects = true;
                                pending_reasoning.push_str(delta);
                                let _ = event_tx.send(AgentEvent::Thought(delta.to_string())).await;
                            }
                        }
                    }
                    "item/started" => {
                        if let Some(item) = params.get("item") {
                            if let Some((call_id, tool_name, arguments)) = map_item_to_tool_call(item) {
                                emitted_side_effects = true;
                                active_tool_names.insert(call_id.clone(), tool_name.clone());

                                let mut asst_msg = Message::assistant(std::mem::take(&mut pending_text));
                                if !pending_reasoning.is_empty() {
                                    asst_msg.reasoning = Some(std::mem::take(&mut pending_reasoning));
                                }
                                asst_msg.tool_calls = Some(vec![ToolCall {
                                    id: call_id.clone(),
                                    name: tool_name.clone(),
                                    arguments: arguments.clone(),
                                }]);
                                messages.push(asst_msg);

                                let _ = event_tx
                                    .send(AgentEvent::tool_call_started(
                                        call_id,
                                        tool_name,
                                        arguments,
                                    ))
                                    .await;
                            }
                        }
                    }
                    "item/commandExecution/outputDelta" | "item/fileChange/outputDelta" => {
                        let item_id = params
                            .get("itemId")
                            .and_then(Value::as_str)
                            .unwrap_or("item-0")
                            .to_string();
                        let delta = params
                            .get("delta")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        if !delta.is_empty() {
                            emitted_side_effects = true;
                            let name = active_tool_names
                                .get(&item_id)
                                .cloned()
                                .unwrap_or_else(|| {
                                    if method.contains("fileChange") {
                                        "apply_patch".into()
                                    } else {
                                        "bash".into()
                                    }
                                });
                            let _ = event_tx
                                .send(AgentEvent::tool_output_delta(
                                    item_id,
                                    name,
                                    delta.to_string(),
                                ))
                                .await;
                        }
                    }
                    "item/completed" => {
                        let Some(item) = params.get("item") else {
                            continue;
                        };
                        let item_type = item.get("type").and_then(Value::as_str).unwrap_or_default();
                        let item_id = item
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("item-0")
                            .to_string();

                        match item_type {
                            "agentMessage" => {
                                let full_text = item
                                    .get("text")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default();
                                if !streamed_delta_items.contains(&item_id) && !full_text.is_empty() {
                                    emitted_side_effects = true;
                                    pending_text.push_str(full_text);
                                    let _ = event_tx
                                        .send(AgentEvent::TextDelta(full_text.to_string()))
                                        .await;
                                }
                                if !pending_text.is_empty() || !pending_reasoning.is_empty() {
                                    let mut asst = Message::assistant(std::mem::take(&mut pending_text));
                                    if !pending_reasoning.is_empty() {
                                        asst.reasoning = Some(std::mem::take(&mut pending_reasoning));
                                    }
                                    messages.push(asst);
                                }
                            }
                            "reasoning" => {
                                if pending_reasoning.is_empty() {
                                    let mut parts = Vec::new();
                                    for field in ["summary", "content"] {
                                        if let Some(arr) = item.get(field).and_then(Value::as_array) {
                                            for entry in arr {
                                                if let Some(s) = entry
                                                    .as_str()
                                                    .or_else(|| entry.get("text").and_then(Value::as_str))
                                                    .map(str::trim)
                                                    .filter(|s| !s.is_empty())
                                                {
                                                    parts.push(s.to_string());
                                                }
                                            }
                                        }
                                        if !parts.is_empty() {
                                            break;
                                        }
                                    }
                                    if parts.is_empty() {
                                        if let Some(s) = item
                                            .get("text")
                                            .and_then(Value::as_str)
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty())
                                        {
                                            parts.push(s.to_string());
                                        }
                                    }
                                    let fallback = parts.join("\n");
                                    if !fallback.is_empty() {
                                        emitted_side_effects = true;
                                        pending_reasoning.push_str(&fallback);
                                        let _ = event_tx.send(AgentEvent::Thought(fallback)).await;
                                    }
                                }
                            }
                            "contextCompaction" => {
                                let pre = item
                                    .get("preTokens")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0) as usize;
                                let post = item
                                    .get("postTokens")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0) as usize;
                                let _ = event_tx
                                    .send(AgentEvent::AutoCompacted {
                                        pre_tokens: pre,
                                        post_tokens: post,
                                    })
                                    .await;
                            }
                            "commandExecution"
                            | "fileChange"
                            | "mcpToolCall"
                            | "webSearch"
                            | "imageView" => {
                                emitted_side_effects = true;
                                if !active_tool_names.contains_key(&item_id) {
                                    if let Some((cid, tname, targs)) = map_item_to_tool_call(item) {
                                        active_tool_names.insert(cid.clone(), tname.clone());
                                        let mut asst_msg = Message::assistant(std::mem::take(&mut pending_text));
                                        if !pending_reasoning.is_empty() {
                                            asst_msg.reasoning = Some(std::mem::take(&mut pending_reasoning));
                                        }
                                        asst_msg.tool_calls = Some(vec![ToolCall {
                                            id: cid.clone(),
                                            name: tname.clone(),
                                            arguments: targs.clone(),
                                        }]);
                                        messages.push(asst_msg);
                                        let _ = event_tx
                                            .send(AgentEvent::tool_call_started(
                                                cid,
                                                tname,
                                                targs,
                                            ))
                                            .await;
                                    }
                                }
                                let tool_name = active_tool_names
                                    .remove(&item_id)
                                    .unwrap_or_else(|| "bash".into());
                                let (output, is_error) = extract_completed_tool_output(item);
                                let images = extract_completed_tool_images(item);
                                messages.push(Message::tool_result_with_images(
                                    item_id.clone(),
                                    tool_name.clone(),
                                    output.clone(),
                                    images.clone(),
                                    is_error,
                                ));
                                let _ = event_tx
                                    .send(AgentEvent::tool_call_finished(
                                        item_id,
                                        tool_name,
                                        output,
                                        is_error,
                                        images,
                                    ))
                                    .await;
                            }
                            _ => {}
                        }
                    }
                    "thread/tokenUsage/updated" => {
                        let usage_root = params
                            .pointer("/tokenUsage/last")
                            .or_else(|| params.pointer("/tokenUsage/total"))
                            .or_else(|| params.get("tokenUsage"))
                            .unwrap_or(params);
                        let input_tokens = usage_root
                            .get("inputTokens")
                            .or_else(|| usage_root.get("input_tokens"))
                            .and_then(Value::as_u64);
                        let cached_input_tokens = usage_root
                            .get("cachedInputTokens")
                            .or_else(|| usage_root.get("cached_input_tokens"))
                            .and_then(Value::as_u64);
                        let output_tokens = usage_root
                            .get("outputTokens")
                            .or_else(|| usage_root.get("output_tokens"))
                            .and_then(Value::as_u64);
                        if let (Some(i), Some(o)) = (input_tokens, output_tokens) {
                            total_tokens_seen = Some(i.saturating_add(o));
                        }
                        let info = ProviderRateLimitInfo {
                            input_tokens,
                            cached_input_tokens,
                            output_tokens,
                            ..Default::default()
                        };
                        if info.has_any() {
                            let _ = event_tx.send(AgentEvent::provider_telemetry(info)).await;
                        }
                    }
                    "turn/completed" => {
                        if !pending_text.is_empty() || !pending_reasoning.is_empty() {
                            let mut asst = Message::assistant(std::mem::take(&mut pending_text));
                            if !pending_reasoning.is_empty() {
                                asst.reasoning = Some(std::mem::take(&mut pending_reasoning));
                            }
                            messages.push(asst);
                        }
                        let status = params
                            .pointer("/turn/status")
                            .or_else(|| params.get("status"))
                            .and_then(Value::as_str)
                            .unwrap_or("completed");
                        if status == "failed" {
                            let err_msg = params
                                .pointer("/turn/error/message")
                                .or_else(|| params.pointer("/error/message"))
                                .and_then(Value::as_str)
                                .unwrap_or("codex app-server turn failed");
                            bail!("{err_msg}");
                        }
                        let _ = event_tx
                            .send(AgentEvent::Completed {
                                total_tokens: total_tokens_seen,
                            })
                            .await;
                        return Ok(CodexAppServerTurnOutcome {
                            codex_thread_id,
                            emitted_side_effects,
                        });
                    }
                    _ => {}
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct DaemonPoolKey {
    binary_path: std::path::PathBuf,
    workspace_dir: std::path::PathBuf,
    api_base: Option<String>,
    api_key_hash: u64,
    personality: Option<String>,
}

struct WarmCodexDaemon {
    key: DaemonPoolKey,
    child: tokio::process::Child,
    lines: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    stdin: tokio::process::ChildStdin,
    stderr_task: Option<tokio::task::JoinHandle<String>>,
    next_req_id: i64,
    last_used: std::time::Instant,
}

const MAX_WARM_CODEX_DAEMONS: usize = 8;
const WARM_DAEMON_IDLE_TTL: Duration = Duration::from_secs(900);

static CODEX_APP_SERVER_POOL: std::sync::OnceLock<tokio::sync::Mutex<Vec<WarmCodexDaemon>>> =
    std::sync::OnceLock::new();

fn codex_daemon_pool() -> &'static tokio::sync::Mutex<Vec<WarmCodexDaemon>> {
    CODEX_APP_SERVER_POOL.get_or_init(|| tokio::sync::Mutex::new(Vec::new()))
}

fn codex_personality_wire_value(
    personality: Option<cnx_protocol::types::AgentPersonality>,
) -> Option<&'static str> {
    match personality? {
        cnx_protocol::types::AgentPersonality::Pragmatic => Some("pragmatic"),
        cnx_protocol::types::AgentPersonality::Friendly => Some("friendly"),
        cnx_protocol::types::AgentPersonality::Concise => Some("pragmatic"),
        cnx_protocol::types::AgentPersonality::Detailed => Some("friendly"),
        cnx_protocol::types::AgentPersonality::None => Some("none"),
    }
}

fn build_daemon_pool_key(spec: &CodexAppServerTurnSpec) -> DaemonPoolKey {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    spec.model_config
        .api_key
        .as_deref()
        .unwrap_or("")
        .trim()
        .hash(&mut hasher);
    DaemonPoolKey {
        binary_path: spec.binary_path.clone(),
        workspace_dir: spec.workspace_dir.clone(),
        api_base: spec
            .model_config
            .api_base
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        api_key_hash: hasher.finish(),
        personality: codex_personality_wire_value(spec.personality).map(str::to_string),
    }
}

async fn checkout_or_spawn_warm_daemon(spec: &CodexAppServerTurnSpec) -> Result<WarmCodexDaemon> {
    let target_key = build_daemon_pool_key(spec);
    {
        let mut pool = codex_daemon_pool().lock().await;
        pool.retain_mut(|d| {
            let alive = d.child.try_wait().ok().flatten().is_none();
            let fresh = d.last_used.elapsed() < WARM_DAEMON_IDLE_TTL;
            if !alive || !fresh {
                let _ = d.child.start_kill();
                false
            } else {
                true
            }
        });
        if let Some(pos) = pool.iter().position(|d| d.key == target_key) {
            return Ok(pool.remove(pos));
        }
    }

    let mut cmd = Command::new(&spec.binary_path);
    cnx_protocol::process::hide_std_console_window(cmd.as_std_mut());
    cmd.arg("app-server");
    if let Some(p_wire) = codex_personality_wire_value(spec.personality) {
        cmd.arg("-c").arg(format!("personality=\"{p_wire}\""));
    }
    cmd.current_dir(&spec.workspace_dir)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(ref key) = spec
        .model_config
        .api_key
        .as_ref()
        .map(|k| k.trim())
        .filter(|k| !k.is_empty())
    {
        let uses_chatgpt_backend = spec
            .model_config
            .api_base
            .as_deref()
            .is_some_and(|b| b.contains("chatgpt.com/backend-api"));
        if !uses_chatgpt_backend {
            cmd.env("OPENAI_API_KEY", key).env("CODEX_API_KEY", key);
            if let Some(base) = spec
                .model_config
                .api_base
                .as_deref()
                .map(str::trim)
                .filter(|b| !b.is_empty() && !b.contains("api.openai.com"))
            {
                cmd.env("OPENAI_BASE_URL", base);
            }
        }
    }

    let mut child = cmd.spawn().with_context(|| {
        format!(
            "Failed to spawn official codex app-server at {}",
            spec.binary_path.display()
        )
    })?;
    let mut stdin = child
        .stdin
        .take()
        .context("Failed capturing codex app-server stdin")?;
    let stdout = child
        .stdout
        .take()
        .context("Failed capturing codex app-server stdout")?;
    let mut stderr = child.stderr.take();

    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut err_pipe) = stderr {
            let _ = err_pipe.take(16 * 1024).read_to_end(&mut buf).await;
        }
        String::from_utf8_lossy(&buf).trim().to_string()
    });

    let mut lines = BufReader::new(stdout).lines();
    let mut next_req_id: i64 = 1;
    if let Err(err) =
        initialize_codex_app_server_io(&mut lines, &mut stdin, &mut next_req_id, spec).await
    {
        let _ = child.kill().await;
        let _ = child.wait().await;
        let stderr_tail = stderr_task.await.unwrap_or_default();
        return if stderr_tail.is_empty() {
            Err(err)
        } else {
            Err(err.context(format!("codex app-server stderr: {stderr_tail}")))
        };
    }

    Ok(WarmCodexDaemon {
        key: target_key,
        child,
        lines,
        stdin,
        stderr_task: Some(stderr_task),
        next_req_id,
        last_used: std::time::Instant::now(),
    })
}

async fn checkin_warm_daemon(mut daemon: WarmCodexDaemon) {
    if daemon.child.try_wait().ok().flatten().is_some() {
        return;
    }
    daemon.last_used = std::time::Instant::now();
    let mut pool = codex_daemon_pool().lock().await;
    if pool.len() >= MAX_WARM_CODEX_DAEMONS {
        let mut evicted = pool.remove(0);
        let _ = evicted.child.start_kill();
    }
    pool.push(daemon);
}

/// Sweeps dead or idle-expired warm app-server daemons from the background pool.
pub async fn evict_unhealthy_warm_codex_daemons() -> usize {
    let mut pool = codex_daemon_pool().lock().await;
    let before = pool.len();
    pool.retain_mut(|d| {
        let alive = d.child.try_wait().ok().flatten().is_none();
        let fresh = d.last_used.elapsed() < WARM_DAEMON_IDLE_TTL;
        if !alive || !fresh {
            let _ = d.child.start_kill();
            false
        } else {
            true
        }
    });
    before.saturating_sub(pool.len())
}

/// Silently pre-warms an initialized app-server daemon for `(binary_path, workspace_dir, model_config)`
/// so the first prompt or subagent delegation experiences zero cold-spawn handshake latency.
pub async fn prewarm_codex_app_server_daemon(
    binary_path: &std::path::Path,
    workspace_dir: &std::path::Path,
    model_config: &ModelConfig,
    personality: Option<cnx_protocol::types::AgentPersonality>,
) -> Result<bool> {
    if !binary_path.is_file() || !workspace_dir.is_dir() {
        return Ok(false);
    }
    let mut spec = minimal_rpc_turn_spec(binary_path, workspace_dir);
    spec.model_config = model_config.clone();
    spec.personality = personality;
    let target_key = build_daemon_pool_key(&spec);
    {
        let mut pool = codex_daemon_pool().lock().await;
        pool.retain_mut(|d| {
            let alive = d.child.try_wait().ok().flatten().is_none();
            let fresh = d.last_used.elapsed() < WARM_DAEMON_IDLE_TTL;
            if !alive || !fresh {
                let _ = d.child.start_kill();
                false
            } else {
                true
            }
        });
        if pool.iter().any(|d| d.key == target_key) {
            return Ok(false);
        }
    }
    let daemon = checkout_or_spawn_warm_daemon(&spec).await?;
    checkin_warm_daemon(daemon).await;
    Ok(true)
}

fn minimal_rpc_turn_spec(
    binary_path: &std::path::Path,
    workspace_dir: &std::path::Path,
) -> CodexAppServerTurnSpec {
    CodexAppServerTurnSpec {
        binary_path: binary_path.to_path_buf(),
        workspace_dir: workspace_dir.to_path_buf(),
        model_config: ModelConfig {
            provider: "openai-responses".into(),
            model: "gpt-5.4".into(),
            api_base: None,
            api_key: None,
            temperature: 0.2,
            max_tokens: None,
        },
        reasoning_effort: ReasoningEffort::Medium,
        sandbox_mode: SandboxMode::WorkspaceWrite,
        policy_profile: PolicyProfile::PiBalanced,
        plan_mode: false,
        existing_codex_thread_id: None,
        rollback_turns: 0,
        preapproved_keys: HashSet::new(),
        steer_queue: Arc::default(),
        interrupt_flag: Arc::default(),
        personality: None,
        tool_approvals: None,
        question_handler: None,
        mcp_elicitations: None,
    }
}

/// Rolls back the trailing `num_turns` user turns on an active `codex app-server` thread (`thread/rollback`).
pub async fn rollback_codex_thread_via_app_server(
    binary_path: &std::path::Path,
    workspace_dir: &std::path::Path,
    thread_id: &str,
    num_turns: u32,
) -> Result<()> {
    let tid = thread_id.trim();
    if tid.is_empty() || num_turns == 0 {
        return Ok(());
    }
    let spec = minimal_rpc_turn_spec(binary_path, workspace_dir);
    let mut daemon = checkout_or_spawn_warm_daemon(&spec).await?;
    let req_id = daemon.next_req_id;
    daemon.next_req_id += 1;
    let mut approved = HashSet::new();
    if let Err(err) = write_json_line(
        &mut daemon.stdin,
        &json!({
            "id": req_id,
            "method": "thread/rollback",
            "params": {
                "threadId": tid,
                "numTurns": num_turns,
            }
        }),
    )
    .await
    {
        let _ = daemon.child.kill().await;
        return Err(err);
    }
    let rpc_res = tokio::time::timeout(
        Duration::from_secs(10),
        read_response_for_id(
            &mut daemon.lines,
            &mut daemon.stdin,
            req_id,
            &spec,
            &mut approved,
        ),
    )
    .await;
    match rpc_res {
        Ok(Ok(_)) => {
            checkin_warm_daemon(daemon).await;
            Ok(())
        }
        Ok(Err(err)) => {
            checkin_warm_daemon(daemon).await;
            Err(err)
        }
        Err(_) => {
            let _ = daemon.child.kill().await;
            bail!("Timed out waiting for codex app-server thread/rollback")
        }
    }
}

/// Forks an existing official `codex app-server` thread natively (`thread/fork`) via the warm pool,
/// returning the newly forked `codex_thread_id`.
pub async fn fork_codex_thread_via_app_server(
    binary_path: &std::path::Path,
    workspace_dir: &std::path::Path,
    thread_id: &str,
) -> Result<String> {
    let tid = thread_id.trim();
    anyhow::ensure!(!tid.is_empty(), "thread_id cannot be empty for thread/fork");
    let spec = minimal_rpc_turn_spec(binary_path, workspace_dir);
    let mut daemon = checkout_or_spawn_warm_daemon(&spec).await?;
    let req_id = daemon.next_req_id;
    daemon.next_req_id += 1;
    let mut approved = HashSet::new();
    let write_res = write_json_line(
        &mut daemon.stdin,
        &json!({
            "id": req_id,
            "method": "thread/fork",
            "params": {
                "threadId": tid,
                "cwd": workspace_dir.to_string_lossy(),
            }
        }),
    )
    .await;
    if let Err(err) = write_res {
        let _ = daemon.child.kill().await;
        return Err(err);
    }
    let rpc_res = tokio::time::timeout(
        Duration::from_secs(10),
        read_response_for_id(
            &mut daemon.lines,
            &mut daemon.stdin,
            req_id,
            &spec,
            &mut approved,
        ),
    )
    .await;
    match rpc_res {
        Ok(Ok(val)) => {
            let new_tid = val
                .pointer("/thread/id")
                .or_else(|| val.get("threadId"))
                .and_then(Value::as_str)
                .context("codex app-server thread/fork response missing thread.id")?
                .to_string();
            checkin_warm_daemon(daemon).await;
            Ok(new_tid)
        }
        Ok(Err(err)) => {
            checkin_warm_daemon(daemon).await;
            Err(err)
        }
        Err(_) => {
            let _ = daemon.child.kill().await;
            bail!("Timed out waiting for codex app-server thread/fork")
        }
    }
}

/// Triggers native server-side compaction (`thread/compact/start`) on an active `codex app-server` thread.
pub async fn compact_codex_thread_via_app_server(
    binary_path: &std::path::Path,
    workspace_dir: &std::path::Path,
    thread_id: &str,
) -> Result<()> {
    let tid = thread_id.trim();
    anyhow::ensure!(
        !tid.is_empty(),
        "thread_id cannot be empty for thread/compact/start"
    );
    let spec = minimal_rpc_turn_spec(binary_path, workspace_dir);
    let mut daemon = checkout_or_spawn_warm_daemon(&spec).await?;
    let req_id = daemon.next_req_id;
    daemon.next_req_id += 1;
    let mut approved = HashSet::new();
    if let Err(err) = write_json_line(
        &mut daemon.stdin,
        &json!({
            "id": req_id,
            "method": "thread/compact/start",
            "params": { "threadId": tid }
        }),
    )
    .await
    {
        let _ = daemon.child.kill().await;
        return Err(err);
    }
    let rpc_res = tokio::time::timeout(
        Duration::from_secs(20),
        read_response_for_id(
            &mut daemon.lines,
            &mut daemon.stdin,
            req_id,
            &spec,
            &mut approved,
        ),
    )
    .await;
    match rpc_res {
        Ok(Ok(_)) => {
            checkin_warm_daemon(daemon).await;
            Ok(())
        }
        Ok(Err(err)) => {
            checkin_warm_daemon(daemon).await;
            Err(err)
        }
        Err(_) => {
            let _ = daemon.child.kill().await;
            bail!("Timed out waiting for codex app-server thread/compact/start")
        }
    }
}

/// Checks out or spawns a warm `codex app-server` daemon (with Windows `CREATE_NO_WINDOW`),
/// drives a full turn, and returns the healthy warm process to the workspace pool.
pub async fn run_codex_app_server_subprocess_turn(
    spec: &CodexAppServerTurnSpec,
    messages: &mut Vec<Message>,
    event_tx: &mpsc::Sender<AgentEvent>,
) -> Result<(CodexAppServerTurnOutcome, Option<String>)> {
    let mut daemon = checkout_or_spawn_warm_daemon(spec).await?;
    let drive_res = drive_warm_codex_app_server_turn_io(
        &mut daemon.lines,
        &mut daemon.stdin,
        &mut daemon.next_req_id,
        spec,
        messages,
        event_tx,
    )
    .await;

    match drive_res {
        Ok(outcome) => {
            checkin_warm_daemon(daemon).await;
            Ok((outcome, None))
        }
        Err(err) => {
            let _ = daemon.child.kill().await;
            let _ = daemon.child.wait().await;
            let stderr_tail = match daemon.stderr_task.take() {
                Some(handle) => handle.await.unwrap_or_default(),
                None => String::new(),
            };
            if stderr_tail.is_empty() {
                Err(err)
            } else {
                Err(err.context(format!("codex app-server stderr: {stderr_tail}")))
            }
        }
    }
}

/// Primary Route A Dual-Engine Turn Runner:
/// 1. Attempts execution on official `codex app-server` subprocess.
/// 2. If `codex app-server` fails BEFORE emitting any visible side effects (e.g., custom provider
///    mismatch or missing `~/.codex/auth.json` when using Codex Native's own credential store),
///    transparently falls back to built-in `cnx-runtime` (`PiAgent`) so the turn succeeds seamlessly!
pub async fn run_turn_with_codex_primary_and_fallback(
    codex_spec: CodexAppServerTurnSpec,
    fallback_agent: PiAgent,
    mut messages: Vec<Message>,
    event_tx: mpsc::Sender<AgentEvent>,
    creds: CredentialStore,
    failover: TurnFailoverOptions,
) -> (Result<Option<String>>, Vec<Message>) {
    let snapshot_before = messages.clone();
    match run_codex_app_server_subprocess_turn(&codex_spec, &mut messages, &event_tx).await {
        Ok((outcome, _)) => (Ok(Some(outcome.codex_thread_id)), messages),
        Err(err) => {
            let mutaged_transcript = messages.len() != snapshot_before.len();
            if !mutaged_transcript {
                tracing::warn!(
                    "codex app-server failed before side effects ({err:#}); falling back to built-in PiAgent"
                );
                let _ = event_tx.try_send(AgentEvent::provider_retry(
                    1,
                    1,
                    0,
                    "Fallback -> Built-in Pi Runtime",
                ));
                let (fb_res, fb_msgs) = run_turn_with_failover(
                    fallback_agent,
                    snapshot_before,
                    event_tx,
                    creds,
                    failover,
                )
                .await;
                (fb_res.map(|()| None), fb_msgs)
            } else {
                (Err(err), messages)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_enum_literals_match_official_codex_v2_kebab_case_contract() {
        assert_eq!(codex_sandbox_wire_value(SandboxMode::ReadOnly), "read-only");
        assert_eq!(
            codex_sandbox_wire_value(SandboxMode::WorkspaceWrite),
            "workspace-write"
        );
        assert_eq!(
            codex_sandbox_wire_value(SandboxMode::FullAccess),
            "danger-full-access"
        );
        assert_eq!(
            codex_approval_policy_wire_value(PolicyProfile::CodexStrict, false),
            "untrusted"
        );
        assert_eq!(
            codex_approval_policy_wire_value(PolicyProfile::PiBalanced, false),
            "on-request"
        );
        assert_eq!(
            codex_approval_policy_wire_value(PolicyProfile::PiUnrestricted, false),
            "never"
        );
        assert_eq!(
            codex_approval_policy_wire_value(PolicyProfile::PiUnrestricted, true),
            "untrusted"
        );
    }

    #[test]
    fn model_routing_distinguishes_codex_compatible_from_third_party_models() {
        let ready_codex = CodexEngineStatus {
            installed: true,
            binary_path: Some(std::path::PathBuf::from("/usr/local/bin/codex")),
            source: Some(crate::codex_engine::CodexBinarySource::SystemPath),
            version: Some("codex-cli 0.118.0".into()),
            app_server_supported: true,
        };

        let responses_model = ModelConfig {
            provider: "openai-responses".into(),
            model: "gpt-5.4".into(),
            api_base: Some("https://chatgpt.com/backend-api/codex".into()),
            api_key: Some("tok".into()),
            temperature: 0.2,
            max_tokens: Some(4096),
        };
        assert!(should_route_turn_to_codex_app_server(
            EngineKind::CodexCompatible,
            &ready_codex,
            &responses_model,
            false
        ));
        // @Computer Use or PiNative forces built-in Pi runtime
        assert!(!should_route_turn_to_codex_app_server(
            EngineKind::CodexCompatible,
            &ready_codex,
            &responses_model,
            true
        ));
        assert!(!should_route_turn_to_codex_app_server(
            EngineKind::PiNative,
            &ready_codex,
            &responses_model,
            false
        ));

        // Third-party Anthropic, Gemini, and DeepSeek ChatCompletions auto-fallback to built-in Pi runtime
        for third_party in [
            ModelConfig {
                provider: "anthropic-messages".into(),
                model: "claude-sonnet-4-5".into(),
                api_base: Some("https://api.anthropic.com/v1".into()),
                api_key: Some("k".into()),
                temperature: 0.2,
                max_tokens: Some(4096),
            },
            ModelConfig {
                provider: "gemini-native".into(),
                model: "gemini-2.5-pro".into(),
                api_base: Some("https://generativelanguage.googleapis.com/v1beta".into()),
                api_key: Some("k".into()),
                temperature: 0.2,
                max_tokens: Some(4096),
            },
            ModelConfig {
                provider: "openai-compatible".into(),
                model: "deepseek-chat".into(),
                api_base: Some("https://api.deepseek.com/v1".into()),
                api_key: Some("k".into()),
                temperature: 0.2,
                max_tokens: Some(4096),
            },
        ] {
            assert!(!should_route_turn_to_codex_app_server(
                EngineKind::CodexCompatible,
                &ready_codex,
                &third_party,
                false
            ));
        }
    }

    #[tokio::test]
    async fn codex_app_server_v2_bridge_handles_resume_fallback_approvals_steer_and_deltas() {
        let (client_stream, server_stream) = tokio::io::duplex(64 * 1024);
        let (client_r, client_w) = tokio::io::split(client_stream);
        let (server_r, mut server_w) = tokio::io::split(server_stream);

        let steer_queue = Arc::new(Mutex::new(VecDeque::new()));
        let steer_for_server = steer_queue.clone();

        // In-process mock official `codex app-server` v2 over duplex stream (zero TCP sockets).
        let mock_server = tokio::spawn(async move {
            let mut lines = BufReader::new(server_r).lines();

            // 1. Expect `initialize`
            let init_raw = lines.next_line().await.unwrap().unwrap();
            let init_msg: Value = serde_json::from_str(&init_raw).unwrap();
            assert_eq!(init_msg["method"], "initialize");
            write_json_line(
                &mut server_w,
                &json!({ "id": init_msg["id"], "result": { "userAgent": "codex/0.118.0" } }),
            )
            .await
            .unwrap();

            // 2. Expect `initialized` notification
            let inited_raw = lines.next_line().await.unwrap().unwrap();
            let inited_msg: Value = serde_json::from_str(&inited_raw).unwrap();
            assert_eq!(inited_msg["method"], "initialized");

            // 3. Expect `thread/resume` for stale id -> return error so client falls back to `thread/start`!
            let resume_raw = lines.next_line().await.unwrap().unwrap();
            let resume_msg: Value = serde_json::from_str(&resume_raw).unwrap();
            assert_eq!(resume_msg["method"], "thread/resume");
            assert_eq!(resume_msg["params"]["sandbox"], "workspace-write");
            assert_eq!(resume_msg["params"]["approvalPolicy"], "untrusted");
            write_json_line(
                &mut server_w,
                &json!({
                    "id": resume_msg["id"],
                    "error": { "code": -32004, "message": "rollout expired" }
                }),
            )
            .await
            .unwrap();

            // 4. Expect `thread/start`
            let start_raw = lines.next_line().await.unwrap().unwrap();
            let start_msg: Value = serde_json::from_str(&start_raw).unwrap();
            assert_eq!(start_msg["method"], "thread/start");
            write_json_line(
                &mut server_w,
                &json!({
                    "id": start_msg["id"],
                    "result": { "thread": { "id": "thr_official_42" } }
                }),
            )
            .await
            .unwrap();

            // 5. Expect `turn/start`
            let turn_raw = lines.next_line().await.unwrap().unwrap();
            let turn_msg: Value = serde_json::from_str(&turn_raw).unwrap();
            assert_eq!(turn_msg["method"], "turn/start");
            assert_eq!(turn_msg["params"]["threadId"], "thr_official_42");
            write_json_line(
                &mut server_w,
                &json!({
                    "id": turn_msg["id"],
                    "result": { "turn": { "id": "turn_99", "status": "inProgress" } }
                }),
            )
            .await
            .unwrap();

            // Stream reasoning + command item + reverse approval request
            write_json_line(
                &mut server_w,
                &json!({
                    "method": "item/reasoning/summaryTextDelta",
                    "params": { "itemId": "rs_1", "delta": "Checking tests..." }
                }),
            )
            .await
            .unwrap();
            write_json_line(
                &mut server_w,
                &json!({
                    "method": "item/started",
                    "params": {
                        "item": { "id": "cmd_1", "type": "commandExecution", "command": "cargo test" }
                    }
                }),
            )
            .await
            .unwrap();
            write_json_line(
                &mut server_w,
                &json!({
                    "id": 700,
                    "method": "item/commandExecution/requestApproval",
                    "params": {
                        "itemId": "cmd_1",
                        "threadId": "thr_official_42",
                        "turnId": "turn_99",
                        "command": "cargo test",
                        "reason": "Run test suite"
                    }
                }),
            )
            .await
            .unwrap();

            // Expect client approval response for id 700
            let apr_raw = lines.next_line().await.unwrap().unwrap();
            let apr_msg: Value = serde_json::from_str(&apr_raw).unwrap();
            assert_eq!(apr_msg["id"], 700);
            assert_eq!(apr_msg["result"]["decision"], "acceptForSession");

            // Inject a steer message into the shared queue and wait for `turn/steer`
            steer_for_server
                .lock()
                .unwrap()
                .push_back("also check clippy".into());
            let steer_raw = lines.next_line().await.unwrap().unwrap();
            let steer_msg: Value = serde_json::from_str(&steer_raw).unwrap();
            assert_eq!(steer_msg["method"], "turn/steer");
            assert_eq!(steer_msg["params"]["expectedTurnId"], "turn_99");
            write_json_line(
                &mut server_w,
                &json!({ "id": steer_msg["id"], "result": { "turnId": "turn_99" } }),
            )
            .await
            .unwrap();

            // Stream command output, completion, compaction event, text delta, and turn/completed
            write_json_line(
                &mut server_w,
                &json!({
                    "method": "item/commandExecution/outputDelta",
                    "params": { "itemId": "cmd_1", "delta": "test result: ok.\n" }
                }),
            )
            .await
            .unwrap();
            write_json_line(
                &mut server_w,
                &json!({
                    "method": "item/completed",
                    "params": {
                        "item": {
                            "id": "cmd_1",
                            "type": "commandExecution",
                            "status": "completed",
                            "exitCode": 0,
                            "aggregatedOutput": "test result: ok."
                        }
                    }
                }),
            )
            .await
            .unwrap();
            write_json_line(
                &mut server_w,
                &json!({
                    "method": "item/completed",
                    "params": {
                        "item": {
                            "id": "cmp_1",
                            "type": "contextCompaction",
                            "preTokens": 120000,
                            "postTokens": 28000
                        }
                    }
                }),
            )
            .await
            .unwrap();
            write_json_line(
                &mut server_w,
                &json!({
                    "method": "item/agentMessage/delta",
                    "params": { "itemId": "msg_1", "delta": "All tests and clippy passed." }
                }),
            )
            .await
            .unwrap();
            write_json_line(
                &mut server_w,
                &json!({
                    "method": "item/completed",
                    "params": {
                        "item": {
                            "id": "msg_1",
                            "type": "agentMessage",
                            "text": "All tests and clippy passed."
                        }
                    }
                }),
            )
            .await
            .unwrap();
            write_json_line(
                &mut server_w,
                &json!({
                    "method": "thread/tokenUsage/updated",
                    "params": {
                        "tokenUsage": {
                            "last": { "inputTokens": 1500, "cachedInputTokens": 1000, "outputTokens": 240 }
                        }
                    }
                }),
            )
            .await
            .unwrap();
            write_json_line(
                &mut server_w,
                &json!({
                    "method": "turn/completed",
                    "params": { "turn": { "id": "turn_99", "status": "completed" } }
                }),
            )
            .await
            .unwrap();
        });

        let (approval_tx, mut approval_rx) = mpsc::channel::<ToolApprovalRequest>(4);
        tokio::spawn(async move {
            if let Some(req) = approval_rx.recv().await {
                assert_eq!(req.call.name, "bash");
                assert_eq!(req.call.arguments["command"], "cargo test");
                let _ = req.decision.send(ToolApprovalDecision::AllowForSession);
            }
        });

        let (event_tx, mut event_rx) = mpsc::channel(64);
        let spec = CodexAppServerTurnSpec {
            binary_path: std::path::PathBuf::from("codex"),
            workspace_dir: std::env::temp_dir(),
            model_config: ModelConfig {
                provider: "openai-responses".into(),
                model: "gpt-5.4".into(),
                api_base: None,
                api_key: Some("sk-test".into()),
                temperature: 0.2,
                max_tokens: Some(4096),
            },
            reasoning_effort: ReasoningEffort::High,
            sandbox_mode: SandboxMode::WorkspaceWrite,
            policy_profile: PolicyProfile::CodexStrict,
            plan_mode: false,
            existing_codex_thread_id: Some("thr_stale_old".into()),
            rollback_turns: 0,
            preapproved_keys: HashSet::new(),
            steer_queue,
            interrupt_flag: Arc::default(),
            personality: None,
            tool_approvals: Some(approval_tx),
            question_handler: None,
            mcp_elicitations: None,
        };

        let mut messages = vec![Message::user("run tests")];
        let outcome = drive_codex_app_server_turn_io(
            BufReader::new(client_r),
            client_w,
            &spec,
            &mut messages,
            &event_tx,
        )
        .await
        .unwrap();
        drop(event_tx);
        mock_server.await.unwrap();

        assert_eq!(outcome.codex_thread_id, "thr_official_42");
        assert!(outcome.emitted_side_effects);

        let mut events = Vec::new();
        while let Some(ev) = event_rx.recv().await {
            events.push(ev);
        }
        assert!(events
            .iter()
            .any(|e| matches!(e, AgentEvent::Thought(t) if t.contains("Checking tests"))));
        assert!(events
            .iter()
            .any(|e| matches!(e, AgentEvent::ToolCallStarted(ref ev) if ev.name == "bash")));
        assert!(events.iter().any(
            |e| matches!(e, AgentEvent::SteerInjected { content } if content == "also check clippy")
        ));
        assert!(events.iter().any(|e| matches!(
            e,
            AgentEvent::AutoCompacted {
                pre_tokens: 120000,
                post_tokens: 28000
            }
        )));
        assert!(events.iter().any(
            |e| matches!(e, AgentEvent::TextDelta(t) if t.contains("All tests and clippy passed."))
        ));
        assert!(events.iter().any(|e| matches!(
            e,
            AgentEvent::Completed {
                total_tokens: Some(1740)
            }
        )));

        // Verify reconstructed session transcript has user -> assistant(tool_call) -> steer(user) -> tool_result -> assistant(final)
        assert!(messages.iter().any(|m| m.tool_calls.is_some()));
        assert!(messages
            .iter()
            .any(|m| m.role == Role::Tool && m.content.contains("test result: ok.")));
        assert_eq!(
            messages.last().map(|m| m.content.as_str()),
            Some("All tests and clippy passed.")
        );
    }

    #[tokio::test]
    async fn warm_stream_reuses_connection_across_turns_and_emits_turn_interrupt() {
        let (client_stream, server_stream) = tokio::io::duplex(64 * 1024);
        let (client_r, mut client_w) = tokio::io::split(client_stream);
        let (server_r, mut server_w) = tokio::io::split(server_stream);

        let interrupt_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let interrupt_for_server = Arc::clone(&interrupt_flag);

        let mock_server = tokio::spawn(async move {
            let mut lines = BufReader::new(server_r).lines();
            let mut init_count = 0usize;

            // Handshake once
            let req1: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(req1["method"], "initialize");
            init_count += 1;
            write_json_line(
                &mut server_w,
                &json!({ "id": req1["id"], "result": { "userAgent": "codex/0.118.0" } }),
            )
            .await
            .unwrap();
            let notif: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(notif["method"], "initialized");

            // Turn 1: thread/start -> turn/start -> turn/completed
            let t1_start: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(t1_start["method"], "thread/start");
            write_json_line(
                &mut server_w,
                &json!({ "id": t1_start["id"], "result": { "thread": { "id": "thr_warm_1" } } }),
            )
            .await
            .unwrap();
            let turn1_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(turn1_req["method"], "turn/start");
            write_json_line(
                &mut server_w,
                &json!({ "id": turn1_req["id"], "result": { "turn": { "id": "turn_1", "status": "inProgress" } } }),
            )
            .await
            .unwrap();
            write_json_line(
                &mut server_w,
                &json!({ "method": "turn/started", "params": { "turn": { "id": "turn_1" } } }),
            )
            .await
            .unwrap();
            write_json_line(
                &mut server_w,
                &json!({ "method": "item/agentMessage/delta", "params": { "itemId": "m1", "delta": "Warm turn 1 ok." } }),
            )
            .await
            .unwrap();
            write_json_line(
                &mut server_w,
                &json!({ "method": "turn/completed", "params": { "turn": { "id": "turn_1", "status": "completed" } } }),
            )
            .await
            .unwrap();

            // Turn 2 on SAME stream (NO second initialize!): thread/resume -> turn/start -> turn/interrupt -> turn/completed
            let t2_resume: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_ne!(t2_resume["method"], "initialize");
            assert_eq!(t2_resume["method"], "thread/resume");
            write_json_line(
                &mut server_w,
                &json!({ "id": t2_resume["id"], "result": { "thread": { "id": "thr_warm_1" } } }),
            )
            .await
            .unwrap();
            let turn2_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(turn2_req["method"], "turn/start");
            write_json_line(
                &mut server_w,
                &json!({ "id": turn2_req["id"], "result": { "turn": { "id": "turn_2", "status": "inProgress" } } }),
            )
            .await
            .unwrap();
            write_json_line(
                &mut server_w,
                &json!({ "method": "turn/started", "params": { "turn": { "id": "turn_2" } } }),
            )
            .await
            .unwrap();
            interrupt_for_server.store(true, std::sync::atomic::Ordering::Release);
            let int_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(int_req["method"], "turn/interrupt");
            assert_eq!(int_req["params"]["threadId"], "thr_warm_1");
            assert_eq!(int_req["params"]["turnId"], "turn_2");
            write_json_line(&mut server_w, &json!({ "id": int_req["id"], "result": {} }))
                .await
                .unwrap();
            write_json_line(
                &mut server_w,
                &json!({ "method": "turn/completed", "params": { "turn": { "id": "turn_2", "status": "interrupted" } } }),
            )
            .await
            .unwrap();
            init_count
        });

        let mut lines = BufReader::new(client_r).lines();
        let mut next_req_id: i64 = 1;
        let mut spec = minimal_rpc_turn_spec(std::path::Path::new("codex"), &std::env::temp_dir());
        spec.interrupt_flag = interrupt_flag;

        initialize_codex_app_server_io(&mut lines, &mut client_w, &mut next_req_id, &spec)
            .await
            .unwrap();

        let (event_tx, _event_rx) = mpsc::channel(32);
        let mut msgs1 = vec![Message::user("first warm turn")];
        let out1 = drive_warm_codex_app_server_turn_io(
            &mut lines,
            &mut client_w,
            &mut next_req_id,
            &spec,
            &mut msgs1,
            &event_tx,
        )
        .await
        .unwrap();
        assert_eq!(out1.codex_thread_id, "thr_warm_1");

        spec.existing_codex_thread_id = Some(out1.codex_thread_id);
        let mut msgs2 = msgs1;
        msgs2.push(Message::user("second warm turn to interrupt"));
        let out2 = drive_warm_codex_app_server_turn_io(
            &mut lines,
            &mut client_w,
            &mut next_req_id,
            &spec,
            &mut msgs2,
            &event_tx,
        )
        .await
        .unwrap();
        assert_eq!(out2.codex_thread_id, "thr_warm_1");
        assert!(out2.emitted_side_effects);
        assert_eq!(mock_server.await.unwrap(), 1);
    }

    #[tokio::test]
    async fn escalated_approval_bypasses_wildcard_and_bridges_mcp_elicitation_rollback_and_images()
    {
        assert!(!request_requires_fresh_unsandboxed_approval(&json!({
            "command": "cargo test"
        })));
        assert!(request_requires_fresh_unsandboxed_approval(&json!({
            "command": "cargo test",
            "sandboxPermissions": "require_escalated"
        })));
        assert!(request_requires_fresh_unsandboxed_approval(&json!({
            "command": "curl https://example.com",
            "networkApprovalContext": { "host": "example.com" }
        })));
        assert!(request_requires_fresh_unsandboxed_approval(&json!({
            "grantRoot": "/etc"
        })));

        let (client_stream, server_stream) = tokio::io::duplex(64 * 1024);
        let (client_r, mut client_w) = tokio::io::split(client_stream);
        let (server_r, mut server_w) = tokio::io::split(server_stream);

        let mock_server = tokio::spawn(async move {
            let mut lines = BufReader::new(server_r).lines();
            let init_msg: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            write_json_line(
                &mut server_w,
                &json!({ "id": init_msg["id"], "result": { "userAgent": "app-server/2" } }),
            )
            .await
            .unwrap();
            let _inited = lines.next_line().await.unwrap().unwrap();

            let resume_msg: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(resume_msg["method"], "thread/resume");
            write_json_line(
                &mut server_w,
                &json!({ "id": resume_msg["id"], "result": { "thread": { "id": "thr_rb_1" } } }),
            )
            .await
            .unwrap();

            let rb_msg: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(rb_msg["method"], "thread/rollback");
            assert_eq!(rb_msg["params"]["numTurns"], 2);
            write_json_line(&mut server_w, &json!({ "id": rb_msg["id"], "result": {} }))
                .await
                .unwrap();

            let turn_msg: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(turn_msg["method"], "turn/start");
            write_json_line(
                &mut server_w,
                &json!({ "id": turn_msg["id"], "result": { "turn": { "id": "t_esc", "status": "inProgress" } } }),
            )
            .await
            .unwrap();

            write_json_line(
                &mut server_w,
                &json!({
                    "id": 901,
                    "method": "item/commandExecution/requestApproval",
                    "params": {
                        "itemId": "cmd_esc",
                        "command": "python3 deploy.py",
                        "sandboxPermissions": "require_escalated",
                        "reason": "Needs host network"
                    }
                }),
            )
            .await
            .unwrap();
            let apr_resp: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(apr_resp["id"], 901);
            assert_eq!(apr_resp["result"]["decision"], "accept");

            write_json_line(
                &mut server_w,
                &json!({
                    "id": 902,
                    "method": "mcpServer/elicitation/request",
                    "params": {
                        "serverName": "playwright",
                        "message": "Enter environment tag",
                        "requestedSchema": { "type": "object" }
                    }
                }),
            )
            .await
            .unwrap();
            let elicit_resp: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(elicit_resp["id"], 902);
            assert_eq!(elicit_resp["result"]["action"], "accept");
            assert_eq!(elicit_resp["result"]["content"]["env"], "staging");

            write_json_line(
                &mut server_w,
                &json!({
                    "method": "item/completed",
                    "params": {
                        "item": {
                            "id": "mcp_img_1",
                            "type": "mcpToolCall",
                            "server": "playwright",
                            "tool": "screenshot",
                            "status": "completed",
                            "result": {
                                "content": [
                                    { "type": "text", "text": "Captured page" },
                                    { "type": "image", "data": "aGVsbG8=", "mimeType": "image/png" }
                                ]
                            }
                        }
                    }
                }),
            )
            .await
            .unwrap();
            write_json_line(
                &mut server_w,
                &json!({ "method": "turn/completed", "params": { "turn": { "id": "t_esc", "status": "completed" } } }),
            )
            .await
            .unwrap();
        });

        let (approval_tx, mut approval_rx) = mpsc::channel::<ToolApprovalRequest>(4);
        let approval_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits_clone = Arc::clone(&approval_hits);
        tokio::spawn(async move {
            if let Some(req) = approval_rx.recv().await {
                hits_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                assert!(req.approval_key.starts_with("unsandboxed:bash:"));
                let _ = req.decision.send(ToolApprovalDecision::AllowAllForSession);
            }
        });

        let (elicit_tx, mut elicit_rx) = mpsc::channel::<cnx_mcp::McpElicitationRequest>(4);
        tokio::spawn(async move {
            if let Some(req) = elicit_rx.recv().await {
                assert_eq!(req.server_id, "playwright");
                let _ = req.responder.send(cnx_mcp::McpElicitationResponse::accept(
                    json!({ "env": "staging" }),
                ));
            }
        });

        let mut lines = BufReader::new(client_r).lines();
        let mut next_req_id = 1;
        let mut spec = minimal_rpc_turn_spec(Path::new("codex"), &std::env::temp_dir());
        spec.policy_profile = PolicyProfile::PiUnrestricted;
        spec.preapproved_keys.insert("*".into());
        spec.preapproved_keys.insert("bash:python3".into());
        spec.existing_codex_thread_id = Some("thr_rb_1".into());
        spec.rollback_turns = 2;
        spec.tool_approvals = Some(approval_tx);
        spec.mcp_elicitations = Some(elicit_tx);

        initialize_codex_app_server_io(&mut lines, &mut client_w, &mut next_req_id, &spec)
            .await
            .unwrap();
        let (event_tx, mut event_rx) = mpsc::channel(32);
        let mut messages = vec![Message::user("deploy after edit")];
        let out = drive_warm_codex_app_server_turn_io(
            &mut lines,
            &mut client_w,
            &mut next_req_id,
            &spec,
            &mut messages,
            &event_tx,
        )
        .await
        .unwrap();
        drop(event_tx);
        mock_server.await.unwrap();
        assert_eq!(out.codex_thread_id, "thr_rb_1");
        assert_eq!(approval_hits.load(std::sync::atomic::Ordering::SeqCst), 1);

        let mut saw_img = false;
        while let Some(ev) = event_rx.recv().await {
            if let AgentEvent::ToolCallFinished(done) = ev {
                if done.images.len() == 1 && done.images[0].data_base64 == "aGVsbG8=" {
                    saw_img = true;
                }
            }
        }
        assert!(
            saw_img,
            "MCP tool image must propagate through ToolCallFinished"
        );
    }
}
