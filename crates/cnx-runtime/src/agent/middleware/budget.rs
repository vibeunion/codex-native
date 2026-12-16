use anyhow::Result;
use async_trait::async_trait;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::types::{AgentEvent, Message, Role};

use super::{MiddlewareFlow, TurnContext, TurnMiddleware};

/// Shared atomic rollout token budget tracking token consumption across parent
/// and spawned subagent threads, emitting an 80% remaining-budget reminder once
/// and aborting the turn cleanly when exhausted.
#[derive(Debug)]
pub struct RolloutTokenBudget {
    limit_tokens: usize,
    consumed_tokens: AtomicUsize,
    warned_80_pct: AtomicBool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RolloutBudgetVerdict {
    WithinBudget,
    WarningReminder {
        used: usize,
        remaining: usize,
        limit: usize,
    },
    Exhausted {
        used: usize,
        limit: usize,
    },
}

impl RolloutTokenBudget {
    pub fn new(limit_tokens: usize) -> Self {
        Self {
            limit_tokens,
            consumed_tokens: AtomicUsize::new(0),
            warned_80_pct: AtomicBool::new(false),
        }
    }

    pub fn limit_tokens(&self) -> usize {
        self.limit_tokens
    }

    pub fn consumed_tokens(&self) -> usize {
        self.consumed_tokens.load(Ordering::Relaxed)
    }

    pub fn remaining_tokens(&self) -> usize {
        self.limit_tokens.saturating_sub(self.consumed_tokens())
    }

    pub fn record_and_check(&self, delta_tokens: usize) -> RolloutBudgetVerdict {
        if self.limit_tokens == 0 {
            return RolloutBudgetVerdict::WithinBudget;
        }
        let used = self
            .consumed_tokens
            .fetch_add(delta_tokens, Ordering::SeqCst)
            .saturating_add(delta_tokens);
        if used >= self.limit_tokens {
            return RolloutBudgetVerdict::Exhausted {
                used,
                limit: self.limit_tokens,
            };
        }
        let warn_threshold = (self.limit_tokens.saturating_mul(4)) / 5;
        if used >= warn_threshold
            && !self
                .warned_80_pct
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::Relaxed)
                .unwrap_or(true)
        {
            return RolloutBudgetVerdict::WarningReminder {
                used,
                remaining: self.limit_tokens.saturating_sub(used),
                limit: self.limit_tokens,
            };
        }
        RolloutBudgetVerdict::WithinBudget
    }
}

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
        if let Some(rollout) = ctx.state.rollout_token_budget.as_ref() {
            if rollout.limit_tokens() > 0 && rollout.consumed_tokens() >= rollout.limit_tokens() {
                anyhow::bail!(
                    "Rollout token budget exhausted ({}/{} tokens across agent threads).",
                    rollout.consumed_tokens(),
                    rollout.limit_tokens()
                );
            }
        }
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

        if let Some(rollout) = ctx.state.rollout_token_budget.clone() {
            match rollout.record_and_check(in_tokens.saturating_add(out_tokens)) {
                RolloutBudgetVerdict::WithinBudget => {}
                RolloutBudgetVerdict::WarningReminder {
                    used,
                    remaining,
                    limit,
                } => {
                    let note = format!(
                        "[Rollout Token Budget Reminder: {used}/{limit} tokens consumed across threads ({remaining} tokens remaining). Prioritize completing the task concisely.]"
                    );
                    if let Some(sys) = ctx.messages.iter_mut().find(|m| m.role == Role::System) {
                        if !sys.content.contains("Rollout Token Budget Reminder:") {
                            sys.content.push_str("\n\n");
                            sys.content.push_str(&note);
                        }
                    }
                    let _ = ctx.event_tx.try_send(AgentEvent::HookExecuted {
                        event: "rollout_budget_warning".into(),
                        name: "Rollout Token Budget".into(),
                        ok: true,
                        output: note,
                    });
                }
                RolloutBudgetVerdict::Exhausted { used, limit } => {
                    let _ = ctx
                        .event_tx
                        .send(AgentEvent::HookExecuted {
                            event: "rollout_budget_exhausted".into(),
                            name: "Rollout Token Budget".into(),
                            ok: false,
                            output: format!(
                                "Rollout token budget exhausted ({used}/{limit} tokens)."
                            ),
                        })
                        .await;
                    let _ = ctx
                        .event_tx
                        .send(AgentEvent::BudgetLimitReached {
                            spent_usd: ctx.state.cumulative_spent_usd,
                            limit_usd: ctx.config.session_budget_usd.unwrap_or(0.0),
                        })
                        .await;
                    return Ok(MiddlewareFlow::StopTurn);
                }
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

    #[test]
    fn rollout_token_budget_warns_at_80_pct_once_and_exhausts_at_100_pct() {
        let budget = Arc::new(RolloutTokenBudget::new(1000));
        assert_eq!(
            budget.record_and_check(500),
            RolloutBudgetVerdict::WithinBudget
        );
        assert_eq!(
            budget.record_and_check(320),
            RolloutBudgetVerdict::WarningReminder {
                used: 820,
                remaining: 180,
                limit: 1000,
            }
        );
        // Second call above 80% but below 100% must NOT spam duplicate warnings.
        assert_eq!(
            budget.record_and_check(100),
            RolloutBudgetVerdict::WithinBudget
        );
        assert_eq!(
            budget.record_and_check(120),
            RolloutBudgetVerdict::Exhausted {
                used: 1040,
                limit: 1000,
            }
        );
    }
}
