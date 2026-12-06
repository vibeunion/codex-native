use anyhow::Result;
use async_trait::async_trait;

use crate::types::{AgentEvent, Message};

use super::{MiddlewareFlow, TurnContext, TurnMiddleware};

pub struct BudgetMiddleware;

#[async_trait]
impl TurnMiddleware for BudgetMiddleware {
    fn name(&self) -> &'static str {
        "budget"
    }

    async fn before_llm(
        &self,
        ctx: &mut TurnContext<'_>,
        llm_messages: &mut Vec<Message>,
    ) -> Result<()> {
        ctx.state.last_llm_input_tokens = crate::compact::estimate_message_tokens(llm_messages);
        Ok(())
    }

    async fn after_llm(
        &self,
        ctx: &mut TurnContext<'_>,
        assistant_msg: &Message,
    ) -> Result<MiddlewareFlow> {
        let pricing = crate::compact::model_pricing(&ctx.config.model_config.model);
        let in_tokens = ctx.state.last_llm_input_tokens;
        let out_tokens = crate::workspace_context::estimate_tokens(&assistant_msg.content)
            + assistant_msg
                .reasoning
                .as_deref()
                .map(crate::workspace_context::estimate_tokens)
                .unwrap_or(0);
        ctx.state.cumulative_spent_usd += (in_tokens as f64 / 1_000_000.0) * pricing.input_per_1m
            + (out_tokens as f64 / 1_000_000.0) * pricing.output_per_1m;

        if let Some(limit) = ctx.config.session_budget_usd.filter(|v| *v > 0.0) {
            if ctx.state.cumulative_spent_usd >= limit {
                let _ = ctx
                    .event_tx
                    .send(AgentEvent::BudgetLimitReached {
                        spent_usd: ctx.state.cumulative_spent_usd,
                        limit_usd: limit,
                    })
                    .await;
                return Ok(MiddlewareFlow::StopTurn);
            }
        }
        Ok(MiddlewareFlow::Continue)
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
    async fn budget_middleware_stops_turn_when_spend_exceeds_limit() {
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
            session_budget_usd: Some(0.000001),
            output_schema: None,
            allow_delegation: false,
        };
        let mut messages = vec![Message::user("hi")];
        let mut llm_messages = vec![Message::user("x".repeat(4000))];
        let (tx, mut rx) = mpsc::channel(4);
        let mut state = TurnState::new(HashSet::new());
        let mut ctx = TurnContext {
            config: &cfg,
            messages: &mut messages,
            event_tx: &tx,
            state: &mut state,
        };

        BudgetMiddleware
            .before_llm(&mut ctx, &mut llm_messages)
            .await
            .unwrap();
        let flow = BudgetMiddleware
            .after_llm(&mut ctx, &Message::assistant("ok ".repeat(500)))
            .await
            .unwrap();
        assert_eq!(flow, MiddlewareFlow::StopTurn);
        assert!(matches!(
            rx.try_recv(),
            Ok(AgentEvent::BudgetLimitReached { .. })
        ));
    }
}
