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
            | "tool_search"
            | "render_nsh_ui"
            | "delegate"
            | "delegate_subagent"
            | "delegate_agents"
    ) || cnx_protocol::cua_env::extract_cua_driver_remote_tool(name).is_some_and(|remote| {
        cnx_protocol::cua_env::is_cua_driver_read_only_remote_tool(remote, &serde_json::Value::Null)
    })
}

pub(crate) fn record_approval_receipt(tc: &ToolCall, decision: &str) {
    record_approval_receipt_with_actor(tc, decision, "user");
}

pub(crate) fn record_approval_receipt_with_actor(tc: &ToolCall, decision: &str, approved_by: &str) {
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
        approved_by: approved_by.to_string(),
    };
    let signer = crate::deployment::AuditSigner::from_env();
    let _ =
        store.issue_approval_receipt(draft, signer.as_ref(), crate::deployment::policy_now_ms());
}

/// Wraps an interactive approval channel with the opt-in low-risk `ApprovalsReviewerMode::AutoReview` filter.
/// High-risk, unsandboxed, protected-path, or external operations always escalate to `parent_tx`.
pub fn wrap_tool_approvals_with_auto_reviewer(
    parent_tx: Option<mpsc::Sender<ToolApprovalRequest>>,
    mode: cnx_policy::ApprovalsReviewerMode,
    workspace_dir: std::path::PathBuf,
    protected_paths: Vec<String>,
    task_objective: Option<String>,
) -> Option<mpsc::Sender<ToolApprovalRequest>> {
    if mode == cnx_policy::ApprovalsReviewerMode::User {
        return parent_tx;
    }
    let target_tx = parent_tx?;
    let (tx, mut rx) = mpsc::channel::<ToolApprovalRequest>(32);
    tokio::spawn(async move {
        while let Some(mut req) = rx.recv().await {
            let force_human = req.approval_key.starts_with("unsandboxed:")
                || req.approval_key.starts_with("danger:")
                || req.approval_key.starts_with("outbound:");
            if !force_human {
                match cnx_policy::evaluate_auto_approval_review(
                    &req.call.name,
                    &req.call.arguments,
                    &workspace_dir,
                    &protected_paths,
                    task_objective.as_deref(),
                ) {
                    cnx_policy::AutoReviewVerdict::AutoApproveLowRisk {
                        rationale,
                        receipt_badge,
                    } => {
                        record_approval_receipt_with_actor(
                            &req.call,
                            &format!("{receipt_badge} {rationale}"),
                            "auto_reviewer",
                        );
                        let _ = req.decision.send(ToolApprovalDecision::AllowOnce);
                        continue;
                    }
                    cnx_policy::AutoReviewVerdict::EscalateToUser { reason } => {
                        req.reason = format!("[Auto-Review Escalated: {reason}] {}", req.reason);
                    }
                }
            }
            if target_tx.send(req).await.is_err() {
                break;
            }
        }
    });
    Some(tx)
}

pub fn tool_requests_unsandboxed_bypass(name: &str, args: &serde_json::Value) -> bool {
    if !matches!(name, "bash" | "exec_command" | "execute" | "shell") {
        return false;
    }
    args.get("sandbox").and_then(|v| v.as_bool()) == Some(false)
        || args.get("bypass_sandbox").and_then(|v| v.as_bool()) == Some(true)
        || args
            .get("dangerously_disable_sandbox")
            .and_then(|v| v.as_bool())
            == Some(true)
        || args
            .get("sandbox_permissions")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("require_escalated"))
        || args
            .get("with_additional_permissions")
            .is_some_and(|v| !v.is_null() && v.as_object().is_none_or(|m| !m.is_empty()))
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
            || crate::runtime::is_cua_driver_write_call(&tc.name, &tc.arguments)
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
    let mut unsandboxed_bypass = false;
    if sandbox_mode != SandboxMode::FullAccess
        && tool_requests_unsandboxed_bypass(&tc.name, &tc.arguments)
        && !matches!(verdict, ToolPolicyVerdict::Deny { .. })
    {
        unsandboxed_bypass = true;
        let preview =
            crate::extract_command_display_string(&tc.arguments).unwrap_or_else(|| tc.name.clone());
        verdict = ToolPolicyVerdict::RequireApproval {
            reason: format!(
                "[非沙箱执行 / Unsandboxed] 命令请求脱离沙箱边界运行，需单独重新审批：`{preview}` / Command requested unsandboxed execution and requires separate fresh approval: `{preview}`"
            ),
            approval_key: format!("unsandboxed:{}:{}", tc.name, tc.id),
        };
    }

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

    let mandatory_outbound_preview = matches!(
        &verdict,
        ToolPolicyVerdict::RequireApproval { approval_key, .. }
            if matches!(
                approval_key.as_str(),
                "outbound:issue_submit" | "outbound:comment_submit" | "outbound:pr_submit"
            )
    );
    let requires_fresh_explicit_approval =
        dangerous_finding || unsandboxed_bypass || mandatory_outbound_preview;

    let Some(approvals_tx) = tool_approvals else {
        if let ToolPolicyVerdict::Deny { reason } = verdict {
            return Err(anyhow::anyhow!(reason));
        }
        if let ToolPolicyVerdict::RequireApproval {
            ref reason,
            ref approval_key,
        } = verdict
        {
            let preapproved = !unsandboxed_bypass
                && !mandatory_outbound_preview
                && (session_approved_keys.contains(approval_key)
                    || (!requires_fresh_explicit_approval && session_approved_keys.contains("*")));
            if !preapproved {
                if requires_fresh_explicit_approval {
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
            if !unsandboxed_bypass
                && !mandatory_outbound_preview
                && (session_approved_keys.contains(&approval_key)
                    || (!requires_fresh_explicit_approval && session_approved_keys.contains("*")))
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
                    if !unsandboxed_bypass && !mandatory_outbound_preview {
                        session_approved_keys.insert(approval_key);
                    }
                    Ok(())
                }
                Ok(ToolApprovalDecision::AllowAllForSession) => {
                    record_approval_receipt(tc, "allow_all_for_session");
                    if !unsandboxed_bypass && !mandatory_outbound_preview {
                        session_approved_keys.insert("*".to_string());
                        session_approved_keys.insert(approval_key);
                    }
                    Ok(())
                }
                Ok(ToolApprovalDecision::AllowWithRule { pattern, scope }) => {
                    if !unsandboxed_bypass && !mandatory_outbound_preview {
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
                        session_approved_keys.insert(approval_key);
                    }
                    record_approval_receipt(tc, "allow_with_rule");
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

    #[tokio::test]
    async fn unsandboxed_bypass_requires_fresh_approval_despite_prior_session_wildcard_or_rules() {
        let mut approved = HashSet::from(["*".to_string(), "tool:bash".to_string()]);
        let rules = Arc::new(Mutex::new(vec![ApprovalRule {
            id: "r-allow-cargo".into(),
            tool: "bash".into(),
            pattern: "cargo*".into(),
            action: ApprovalRuleAction::Allow,
            scope: crate::runtime::ApprovalRuleScope::Global,
            enabled: true,
            source: ApprovalRuleSource::Local,
        }]));

        let (tx, mut rx) = mpsc::channel::<crate::agent::ToolApprovalRequest>(4);
        let responder = tokio::spawn(async move {
            let first = rx.recv().await.expect("first unsandboxed approval request");
            assert!(first.reason.contains("Unsandboxed"));
            assert!(first.approval_key.starts_with("unsandboxed:bash:tc-u1"));
            let _ = first
                .decision
                .send(ToolApprovalDecision::AllowAllForSession);

            let second = rx
                .recv()
                .await
                .expect("second unsandboxed call must still prompt");
            assert!(second.approval_key.starts_with("unsandboxed:bash:tc-u2"));
            let _ = second.decision.send(ToolApprovalDecision::Deny {
                reason: Some("keep inside sandbox".into()),
            });
        });

        let tc1 = ToolCall {
            id: "tc-u1".into(),
            name: "bash".into(),
            arguments: json!({"command": "cargo test", "sandbox": false}),
        };
        authorize_tool_call_with(
            &tc1,
            &mut approved,
            false,
            SandboxMode::WorkspaceWrite,
            PolicyProfile::PiUnrestricted,
            true,
            true,
            &rules,
            None,
            Some(&tx),
        )
        .await
        .expect("first unsandboxed call approved explicitly");

        let tc2 = ToolCall {
            id: "tc-u2".into(),
            name: "bash".into(),
            arguments: json!({"command": "cargo test", "bypass_sandbox": true}),
        };
        let err = authorize_tool_call_with(
            &tc2,
            &mut approved,
            false,
            SandboxMode::WorkspaceWrite,
            PolicyProfile::PiUnrestricted,
            true,
            true,
            &rules,
            None,
            Some(&tx),
        )
        .await
        .expect_err("second unsandboxed call must ask afresh and respect denial");
        assert!(err.to_string().contains("keep inside sandbox"));
        responder.await.unwrap();
    }
}
