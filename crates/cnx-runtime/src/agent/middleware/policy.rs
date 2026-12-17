use anyhow::Result;
use async_trait::async_trait;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot};

use crate::agent::ToolApprovalRequest;
use crate::mcp::{McpManager, McpToolApprovalMode};
use crate::runtime::{
    evaluate_tool_policy_with_rules, ApprovalRule, ApprovalRuleAction, ApprovalRuleSource,
    PolicyProfile, ToolApprovalDecision, ToolPolicyVerdict,
};
use crate::sandbox::SandboxMode;
use crate::types::ToolCall;

use super::{ToolGateVerdict, TurnContext, TurnMiddleware};

pub struct PolicyApprovalMiddleware;

pub fn is_plan_mode_readonly_tool(name: &str) -> bool {
    matches!(
        name,
        "read_file"
            | "read_skill"
            | "mcp_read_resource"
            | "mcp_get_prompt"
            | "search_codex_memory"
            | "grep"
            | "find"
            | "find_files"
            | "semantic_search"
            | "kb_list_sources"
            | "kb_search"
            | "kb_read_section"
            | "doc_inspect_pages"
            | "lsp_definition"
            | "lsp_references"
            | "lsp_hover"
            | "lsp_diagnostics"
            | "calc"
            | "todo"
            | "web_search"
            | "fetch_url"
            | "ask_user_question"
            | "mcp_search_tools"
            | "render_nsh_ui"
            | "delegate"
            | "delegate_subagent"
            | "delegate_agents"
    )
}

pub(crate) fn record_approval_receipt(tc: &ToolCall, decision: &str) {
    let store = crate::deployment::global_deployment_store();
    if !store.is_managed() {
        return;
    }
    let draft = crate::receipts::ApprovalReceiptDraft {
        session_id: String::new(),
        tool_name: tc.name.clone(),
        args_summary: serde_json::to_string(&tc.arguments).unwrap_or_default(),
        tool_schema_digest: None,
        decision: decision.to_string(),
        approved_by: "user".into(),
    };
    let signer = crate::deployment::AuditSigner::from_env();
    let _ =
        store.issue_approval_receipt(draft, signer.as_ref(), crate::deployment::policy_now_ms());
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn authorize_tool_call_with(
    tc: &ToolCall,
    session_approved_keys: &mut HashSet<String>,
    plan_mode: bool,
    sandbox_mode: SandboxMode,
    policy_profile: PolicyProfile,
    desktop_control_enabled: bool,
    enforce_dangerous_command_guard: bool,
    approval_rules: &Arc<Mutex<Vec<ApprovalRule>>>,
    mcp_manager: Option<&Arc<McpManager>>,
    tool_approvals: Option<&mpsc::Sender<ToolApprovalRequest>>,
) -> Result<()> {
    if plan_mode && !is_plan_mode_readonly_tool(&tc.name) {
        return Err(anyhow::anyhow!(
            "Plan Mode 仅允许只读分析工具，已阻止 '{}'。 / Plan Mode (read-only) blocked mutating tool '{}'.",
            tc.name,
            tc.name
        ));
    }

    if sandbox_mode == SandboxMode::ReadOnly {
        let blocked_mutating = matches!(
            tc.name.as_str(),
            "write_file" | "edit_file" | "apply_patch" | "lsp_rename" | "generate_image"
        ) || (tc.name == "desktop"
            && crate::runtime::is_desktop_write_action(&tc.arguments))
            || (tc.name == "kb_flywheel"
                && !matches!(
                    tc.arguments.get("action").and_then(|v| v.as_str()),
                    Some("lookup" | "list")
                ))
            || (tc.name == "browser"
                && !matches!(
                    tc.arguments.get("action").and_then(|v| v.as_str()),
                    Some("snapshot" | "screenshot")
                ));
        if blocked_mutating {
            return Err(anyhow::anyhow!(
                "只读沙箱模式禁止 '{}'。 / Read-only sandbox forbids mutating tool '{}'.",
                tc.name,
                tc.name
            ));
        }
    }

    let rules_snapshot = approval_rules.lock().map(|g| g.clone()).unwrap_or_default();

    let mut verdict = evaluate_tool_policy_with_rules(
        policy_profile,
        &tc.name,
        &tc.arguments,
        desktop_control_enabled,
        sandbox_mode,
        &rules_snapshot,
    );

    if tc.name.starts_with("mcp__") && !matches!(verdict, ToolPolicyVerdict::Deny { .. }) {
        if let Some(mcp_mode) = mcp_manager.and_then(|mgr| mgr.tool_approval_mode(&tc.name)) {
            let explicit_user_allow =
                crate::runtime::match_approval_rule(&rules_snapshot, &tc.name, &tc.arguments)
                    .is_some_and(|r| r.action == ApprovalRuleAction::Allow);
            match mcp_mode {
                McpToolApprovalMode::Deny => {
                    verdict = ToolPolicyVerdict::Deny {
                        reason: format!(
                            "MCP tool '{}' blocked by server approval_mode=deny",
                            tc.name
                        ),
                    };
                }
                McpToolApprovalMode::Approve
                    if matches!(verdict, ToolPolicyVerdict::RequireApproval { .. }) =>
                {
                    verdict = ToolPolicyVerdict::Allow;
                }
                McpToolApprovalMode::Prompt
                    if !explicit_user_allow
                        && policy_profile != PolicyProfile::PiUnrestricted
                        && matches!(verdict, ToolPolicyVerdict::Allow) =>
                {
                    verdict = ToolPolicyVerdict::RequireApproval {
                        reason: format!(
                            "执行需要审批的 MCP 工具 `{}` / Execute approval-gated MCP tool `{}`",
                            tc.name, tc.name
                        ),
                        approval_key: format!("tool:{}", tc.name),
                    };
                }
                _ => {}
            }
        }
    }

    let mut dangerous_finding = false;
    if matches!(
        tc.name.as_str(),
        "bash" | "exec_command" | "execute" | "shell"
    ) && enforce_dangerous_command_guard
        && !matches!(verdict, ToolPolicyVerdict::Deny { .. })
    {
        if let Some(cmd) = crate::extract_command_display_string(&tc.arguments) {
            if let Some(finding) = crate::command_guard::analyze_command_safety(&cmd) {
                if matches!(
                    finding.level,
                    crate::command_guard::CommandRiskLevel::High
                        | crate::command_guard::CommandRiskLevel::Critical
                ) {
                    dangerous_finding = true;
                    verdict = ToolPolicyVerdict::RequireApproval {
                        reason: format!(
                            "[{} 安全拦截 / Guardrail] {} (`{}`)",
                            finding.level.label(),
                            finding.reason,
                            finding.rule_id
                        ),
                        approval_key: format!("danger:{}:{}", finding.rule_id, tc.id),
                    };
                }
            }
        }
    }

    let Some(approvals_tx) = tool_approvals else {
        if let ToolPolicyVerdict::Deny { reason } = verdict {
            return Err(anyhow::anyhow!(reason));
        }
        if let ToolPolicyVerdict::RequireApproval {
            ref reason,
            ref approval_key,
        } = verdict
        {
            let preapproved = session_approved_keys.contains(approval_key)
                || (!dangerous_finding && session_approved_keys.contains("*"));
            if !preapproved {
                if dangerous_finding {
                    return Err(anyhow::anyhow!(reason.clone()));
                }
                if policy_profile == PolicyProfile::CodexStrict {
                    return Err(anyhow::anyhow!(
                        "Blocked by CodexStrict policy (no interactive approval channel): {reason} (`{approval_key}`)"
                    ));
                }
            }
        }
        return crate::runtime::check_tool_policy(policy_profile, &tc.name, &tc.arguments)
            .map_err(|policy_error| anyhow::anyhow!(policy_error));
    };

    match verdict {
        ToolPolicyVerdict::Allow => Ok(()),
        ToolPolicyVerdict::Deny { reason } => Err(anyhow::anyhow!(reason)),
        ToolPolicyVerdict::RequireApproval {
            reason,
            approval_key,
        } => {
            if session_approved_keys.contains(&approval_key)
                || (!dangerous_finding && session_approved_keys.contains("*"))
            {
                return Ok(());
            }
            let (decision_tx, decision_rx) = oneshot::channel();
            approvals_tx
                .send(ToolApprovalRequest {
                    call: tc.clone(),
                    reason,
                    approval_key: approval_key.clone(),
                    decision: decision_tx,
                })
                .await
                .map_err(|_| anyhow::anyhow!("Tool approval channel closed"))?;
            match decision_rx.await {
                Ok(ToolApprovalDecision::AllowOnce) => {
                    record_approval_receipt(tc, "allow_once");
                    Ok(())
                }
                Ok(ToolApprovalDecision::AllowForSession) => {
                    record_approval_receipt(tc, "allow_for_session");
                    session_approved_keys.insert(approval_key);
                    Ok(())
                }
                Ok(ToolApprovalDecision::AllowAllForSession) => {
                    record_approval_receipt(tc, "allow_all_for_session");
                    session_approved_keys.insert("*".to_string());
                    session_approved_keys.insert(approval_key);
                    Ok(())
                }
                Ok(ToolApprovalDecision::AllowWithRule { pattern, scope }) => {
                    let new_rule = ApprovalRule {
                        id: format!(
                            "rule-{:x}",
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_nanos()
                        ),
                        tool: tc.name.clone(),
                        pattern,
                        action: ApprovalRuleAction::Allow,
                        scope,
                        enabled: true,
                        source: ApprovalRuleSource::Local,
                    };
                    if let Ok(mut guard) = approval_rules.lock() {
                        guard.push(new_rule);
                    }
                    record_approval_receipt(tc, "allow_with_rule");
                    session_approved_keys.insert(approval_key);
                    Ok(())
                }
                Ok(ToolApprovalDecision::Deny { reason }) => {
                    let suffix = reason
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|r| format!(": {r}"))
                        .unwrap_or_default();
                    Err(anyhow::anyhow!("Tool execution denied by user{suffix}"))
                }
                Err(_) => Err(anyhow::anyhow!("Tool approval cancelled")),
            }
        }
    }
}

#[async_trait]
impl TurnMiddleware for PolicyApprovalMiddleware {
    fn name(&self) -> &'static str {
        "policy_approval"
    }

    async fn before_tool(
        &self,
        ctx: &mut TurnContext<'_>,
        tc: &ToolCall,
    ) -> Result<ToolGateVerdict> {
        match authorize_tool_call_with(
            tc,
            &mut ctx.state.session_approved_keys,
            ctx.config.plan_mode,
            ctx.config.sandbox_config.mode,
            ctx.config.policy_profile,
            ctx.config.desktop_control_enabled,
            ctx.config.enforce_dangerous_command_guard,
            ctx.config.approval_rules,
            ctx.config.mcp_manager,
            ctx.config.tool_approvals,
        )
        .await
        {
            Ok(()) => Ok(ToolGateVerdict::Proceed),
            Err(err) => Ok(ToolGateVerdict::Block(err)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn codex_strict_without_approval_channel_fails_closed_on_require_approval() {
        let mut approved = HashSet::new();
        let rules = Arc::new(Mutex::new(Vec::new()));

        // Safe read-only tools and whitelisted read-only bash still succeed without an approval channel.
        let read_tc = ToolCall {
            id: "tc-ro".into(),
            name: "read_file".into(),
            arguments: json!({"path": "Cargo.toml"}),
        };
        authorize_tool_call_with(
            &read_tc,
            &mut approved,
            false,
            SandboxMode::WorkspaceWrite,
            PolicyProfile::CodexStrict,
            true,
            true,
            &rules,
            None,
            None,
        )
        .await
        .expect("read_file should be allowed in CodexStrict without approval channel");

        // Mutating file writes and non-whitelisted shell commands must fail closed when interactive_approvals=false.
        let write_tc = ToolCall {
            id: "tc-write".into(),
            name: "write_file".into(),
            arguments: json!({"path": "out.txt", "content": "hi"}),
        };
        let err = authorize_tool_call_with(
            &write_tc,
            &mut approved,
            false,
            SandboxMode::WorkspaceWrite,
            PolicyProfile::CodexStrict,
            true,
            true,
            &rules,
            None,
            None,
        )
        .await
        .expect_err("write_file must fail closed under CodexStrict without approval channel");
        assert!(err.to_string().contains("CodexStrict"));

        // Pre-approved session keys continue to pass even without an interactive channel.
        approved.insert("tool:write_file".into());
        authorize_tool_call_with(
            &write_tc,
            &mut approved,
            false,
            SandboxMode::WorkspaceWrite,
            PolicyProfile::CodexStrict,
            true,
            true,
            &rules,
            None,
            None,
        )
        .await
        .expect("preapproved key should allow write_file");
    }
}
