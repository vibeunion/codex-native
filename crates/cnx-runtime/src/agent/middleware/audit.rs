use anyhow::Result;
use async_trait::async_trait;

use crate::audit_log::{append_audit_entry, now_unix_secs, summarize_tool_args, AuditLogEntry};
use crate::output_spool::spool_large_tool_output;
use crate::types::ToolCall;

use super::{TurnContext, TurnMiddleware};

pub struct AuditAndSpoolMiddleware;

#[async_trait]
impl TurnMiddleware for AuditAndSpoolMiddleware {
    fn name(&self) -> &'static str {
        "audit_and_spool"
    }

    async fn on_tool_blocked(
        &self,
        ctx: &mut TurnContext<'_>,
        tc: &ToolCall,
        reason: &str,
        elapsed_ms: u64,
    ) -> Result<()> {
        if let Some(audit_path) = ctx.config.audit_log_path {
            let path = audit_path.to_path_buf();
            let entry = AuditLogEntry {
                timestamp: now_unix_secs(),
                session_id: ctx.config.audit_session_id.to_string(),
                workspace: ctx.config.workspace_dir.display().to_string(),
                model: ctx.config.model_config.model.clone(),
                sandbox_mode: ctx.config.sandbox_config.mode.as_str().to_string(),
                tool_name: tc.name.clone(),
                args_summary: summarize_tool_args(&tc.arguments),
                decision: format!("blocked: {reason}"),
                is_error: true,
                duration_ms: elapsed_ms,
            };
            let _ = tokio::task::spawn_blocking(move || {
                let _ = append_audit_entry(&path, &entry);
            })
            .await;
        }
        Ok(())
    }

    async fn after_tool(
        &self,
        ctx: &mut TurnContext<'_>,
        tc: &ToolCall,
        output: &mut String,
        is_error: bool,
        elapsed_ms: u64,
    ) -> Result<()> {
        let decision = if is_error { "error" } else { "executed" };
        let audit_job = ctx.config.audit_log_path.map(|audit_path| {
            (
                audit_path.to_path_buf(),
                AuditLogEntry {
                    timestamp: now_unix_secs(),
                    session_id: ctx.config.audit_session_id.to_string(),
                    workspace: ctx.config.workspace_dir.display().to_string(),
                    model: ctx.config.model_config.model.clone(),
                    sandbox_mode: ctx.config.sandbox_config.mode.as_str().to_string(),
                    tool_name: tc.name.clone(),
                    args_summary: summarize_tool_args(&tc.arguments),
                    decision: decision.to_string(),
                    is_error,
                    duration_ms: elapsed_ms,
                },
            )
        });
        let session_id = ctx.config.audit_session_id.to_string();
        let tc_id = tc.id.clone();
        let tc_name = tc.name.clone();
        let raw_output = std::mem::take(output);
        if let Ok(spooled) = tokio::task::spawn_blocking(move || {
            if let Some((path, entry)) = audit_job {
                let _ = append_audit_entry(&path, &entry);
            }
            spool_large_tool_output(&session_id, &tc_id, &tc_name, &raw_output).text
        })
        .await
        {
            *output = spooled;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::middleware::{TurnMiddleware, TurnState};
    use crate::agent::TurnConfig;
    use crate::dlp::DlpConfig;
    use crate::provider::LlmClient;
    use crate::runtime::{ApprovalRule, PolicyProfile};
    use crate::sandbox::SandboxConfig;
    use crate::types::{Message, ModelConfig};
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn audit_middleware_records_jsonl_and_spools_large_output() {
        let dir = tempfile::tempdir().expect("tempdir");
        let audit_path = dir.path().join("audit.jsonl");
        let model = ModelConfig::default();
        let client = LlmClient::new();
        let sandbox = SandboxConfig::default();
        let rules = Arc::new(Mutex::new(Vec::<ApprovalRule>::new()));
        let dlp_cfg = DlpConfig::default();
        let cfg = TurnConfig {
            workspace_dir: dir.path(),
            model_config: &model,
            client: &client,
            policy_profile: PolicyProfile::PiBalanced,
            plan_mode: false,
            sandbox_config: &sandbox,
            desktop_control_enabled: true,
            enforce_dangerous_command_guard: true,
            auto_compact_threshold_pct: None,
            summary_model_config: None,
            approval_rules: &rules,
            effective_hooks: Vec::new(),
            mcp_manager: None,
            tool_approvals: None,
            dlp_config: &dlp_cfg,
            audit_log_path: Some(&audit_path),
            audit_session_id: "audit-mw-test",
            session_budget_usd: None,
            output_schema: None,
            allow_delegation: false,
        };
        let mut messages = vec![Message::user("hi")];
        let (tx, _rx) = mpsc::channel(4);
        let mut state = TurnState::new(HashSet::new());
        let mut ctx = TurnContext {
            config: &cfg,
            messages: &mut messages,
            event_tx: &tx,
            state: &mut state,
        };
        let tc = ToolCall {
            id: "call_1".into(),
            name: "read_file".into(),
            arguments: serde_json::json!({"path": "foo.txt"}),
        };
        let mut out = "ok".to_string();
        AuditAndSpoolMiddleware
            .after_tool(&mut ctx, &tc, &mut out, false, 12)
            .await
            .unwrap();
        AuditAndSpoolMiddleware
            .on_tool_blocked(&mut ctx, &tc, "denied", 1)
            .await
            .unwrap();

        let contents = std::fs::read_to_string(&audit_path).unwrap();
        let lines: Vec<&str> = contents.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("\"executed\""));
        assert!(lines[1].contains("\"blocked: denied\""));
    }
}
