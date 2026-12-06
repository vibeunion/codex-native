use anyhow::Result;
use async_trait::async_trait;

use crate::types::{AgentEvent, Message};

use super::{TurnContext, TurnMiddleware};

pub struct DlpMiddleware;

#[async_trait]
impl TurnMiddleware for DlpMiddleware {
    fn name(&self) -> &'static str {
        "dlp"
    }

    async fn before_llm(
        &self,
        ctx: &mut TurnContext<'_>,
        llm_messages: &mut Vec<Message>,
    ) -> Result<()> {
        let dlp_report =
            crate::dlp::redact_messages_for_llm_in_place(llm_messages, ctx.config.dlp_config);
        if dlp_report.count > 0 {
            let _ = ctx.event_tx.try_send(AgentEvent::DlpRedacted {
                count: dlp_report.count,
                categories: dlp_report.categories,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::middleware::{TurnConfig, TurnState};
    use crate::dlp::DlpConfig;
    use crate::provider::LlmClient;
    use crate::runtime::PolicyProfile;
    use crate::sandbox::SandboxConfig;
    use crate::types::ModelConfig;
    use std::collections::HashSet;
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn dlp_middleware_redacts_secrets_and_emits_event() {
        let model = ModelConfig::default();
        let client = LlmClient::new();
        let sandbox = SandboxConfig::default();
        let rules = Arc::new(Mutex::new(Vec::new()));
        let dlp_cfg = DlpConfig::default();
        let cfg = TurnConfig {
            workspace_dir: Path::new("."),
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
            audit_log_path: None,
            audit_session_id: "s1",
            session_budget_usd: None,
            output_schema: None,
            allow_delegation: false,
        };
        let mut messages = vec![Message::user("key=sk-1234567890abcdef1234567890abcdef")];
        let mut llm_messages = messages.clone();
        let (tx, mut rx) = mpsc::channel(4);
        let mut state = TurnState::new(HashSet::new());
        let mut ctx = TurnContext {
            config: &cfg,
            messages: &mut messages,
            event_tx: &tx,
            state: &mut state,
        };

        DlpMiddleware
            .before_llm(&mut ctx, &mut llm_messages)
            .await
            .unwrap();
        assert!(!llm_messages[0].content.contains("sk-1234567890"));
        assert!(matches!(
            rx.try_recv(),
            Ok(AgentEvent::DlpRedacted { count, .. }) if count >= 1
        ));
    }
}
