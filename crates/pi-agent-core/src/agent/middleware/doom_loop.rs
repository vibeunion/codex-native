use anyhow::Result;
use async_trait::async_trait;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use crate::types::{AgentEvent, Message, ToolCall};

use super::{MiddlewareFlow, TurnContext, TurnMiddleware};

#[derive(Default)]
pub struct DoomLoopTracker {
    last_sig: Option<(String, u64, u64)>,
    consecutive_count: usize,
}

impl DoomLoopTracker {
    fn hash_str(s: &str) -> u64 {
        let mut h = DefaultHasher::new();
        s.hash(&mut h);
        h.finish()
    }

    pub fn record(
        &mut self,
        tool_name: &str,
        arguments: &serde_json::Value,
        is_error: bool,
        output: &str,
    ) -> usize {
        if !is_error {
            self.last_sig = None;
            self.consecutive_count = 0;
            return 0;
        }
        let args_hash = Self::hash_str(&arguments.to_string());
        let prefix: String = output.trim().chars().take(160).collect();
        let err_hash = Self::hash_str(&prefix);
        let sig = (tool_name.to_string(), args_hash, err_hash);
        if self.last_sig.as_ref() == Some(&sig) {
            self.consecutive_count += 1;
        } else {
            self.last_sig = Some(sig);
            self.consecutive_count = 1;
        }
        self.consecutive_count
    }
}

pub struct DoomLoopMiddleware;

#[async_trait]
impl TurnMiddleware for DoomLoopMiddleware {
    fn name(&self) -> &'static str {
        "doom_loop"
    }

    async fn on_tool_recorded(
        &self,
        ctx: &mut TurnContext<'_>,
        tc: &ToolCall,
        output: &str,
        is_error: bool,
    ) -> Result<MiddlewareFlow> {
        let streak = ctx
            .state
            .doom_tracker
            .record(&tc.name, &tc.arguments, is_error, output);
        if streak == 3 {
            ctx.messages.push(Message::user(format!(
                "[Doom-Loop Guard] Tool `{}` failed 3 consecutive times with identical arguments and error. Try a different approach or explain the blocker instead of repeating it.",
                tc.name
            )));
        } else if streak >= 4 {
            let _ = ctx
                .event_tx
                .send(AgentEvent::LoopGuardTriggered {
                    tool_name: tc.name.clone(),
                    repeat_count: streak,
                    summary: output.chars().take(200).collect(),
                })
                .await;
            return Ok(MiddlewareFlow::StopTurn);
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
    use crate::runtime::{ApprovalRule, PolicyProfile};
    use crate::sandbox::SandboxConfig;
    use crate::types::ModelConfig;
    use std::collections::HashSet;
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn doom_loop_injects_hint_at_three_and_stops_at_four() {
        let model = ModelConfig::default();
        let client = LlmClient::new();
        let sandbox = SandboxConfig::default();
        let rules = Arc::new(Mutex::new(Vec::<ApprovalRule>::new()));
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
            audit_session_id: "doom-test",
            session_budget_usd: None,
            output_schema: None,
            allow_delegation: false,
        };
        let mut messages = Vec::new();
        let (tx, mut rx) = mpsc::channel(8);
        let mut state = TurnState::new(HashSet::new());
        let mut ctx = TurnContext {
            config: &cfg,
            messages: &mut messages,
            event_tx: &tx,
            state: &mut state,
        };
        let tc = ToolCall {
            id: "c1".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "false"}),
        };

        assert_eq!(
            DoomLoopMiddleware
                .on_tool_recorded(&mut ctx, &tc, "boom", true)
                .await
                .unwrap(),
            MiddlewareFlow::Continue
        );
        assert_eq!(
            DoomLoopMiddleware
                .on_tool_recorded(&mut ctx, &tc, "boom", true)
                .await
                .unwrap(),
            MiddlewareFlow::Continue
        );
        assert_eq!(
            DoomLoopMiddleware
                .on_tool_recorded(&mut ctx, &tc, "boom", true)
                .await
                .unwrap(),
            MiddlewareFlow::Continue
        );
        assert_eq!(ctx.messages.len(), 1);
        assert!(ctx.messages[0].content.contains("[Doom-Loop Guard]"));

        assert_eq!(
            DoomLoopMiddleware
                .on_tool_recorded(&mut ctx, &tc, "boom", true)
                .await
                .unwrap(),
            MiddlewareFlow::StopTurn
        );
        let ev = rx.recv().await.unwrap();
        assert!(matches!(
            ev,
            AgentEvent::LoopGuardTriggered {
                repeat_count: 4,
                ..
            }
        ));
    }
}
