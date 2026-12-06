use anyhow::Result;
use async_trait::async_trait;

use crate::types::Message;

use super::{MiddlewareFlow, TurnContext, TurnMiddleware};

pub struct OutputSchemaMiddleware;

fn extract_json_candidate(content: &str) -> &str {
    let trimmed = content.trim();
    if let Some(fence_start) = trimmed.find("```") {
        let after_fence = &trimmed[fence_start + 3..];
        if let Some(nl) = after_fence.find('\n') {
            let body_start = &after_fence[nl + 1..];
            if let Some(fence_end) = body_start.find("```") {
                return body_start[..fence_end].trim();
            }
        }
    }
    trimmed
}

#[async_trait]
impl TurnMiddleware for OutputSchemaMiddleware {
    fn name(&self) -> &'static str {
        "output_schema"
    }

    async fn on_no_tool_calls(
        &self,
        ctx: &mut TurnContext<'_>,
        assistant_msg: &Message,
    ) -> Result<MiddlewareFlow> {
        let Some(schema) = ctx.config.output_schema else {
            return Ok(MiddlewareFlow::Continue);
        };
        let candidate_str = extract_json_candidate(&assistant_msg.content);
        let validation_err = match serde_json::from_str::<serde_json::Value>(candidate_str) {
            Ok(val) => cnx_protocol::util::validate_json_against_schema(&val, schema)
                .err()
                .map(|errs| errs.join("; ")),
            Err(err) => Some(format!("Response is not valid JSON: {err}")),
        };
        if let Some(reason) = validation_err {
            if ctx.state.schema_retries < 2 {
                ctx.state.schema_retries += 1;
                ctx.messages.push(Message::user(format!(
                    "[Output Schema Validation Failed — return ONLY valid JSON conforming strictly to the required schema. Error: {reason}]"
                )));
                return Ok(MiddlewareFlow::RetryIteration);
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
    use crate::runtime::{ApprovalRule, PolicyProfile};
    use crate::sandbox::SandboxConfig;
    use crate::types::ModelConfig;
    use std::collections::HashSet;
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn output_schema_retries_twice_then_continues() {
        let model = ModelConfig::default();
        let client = LlmClient::new();
        let sandbox = SandboxConfig::default();
        let rules = Arc::new(Mutex::new(Vec::<ApprovalRule>::new()));
        let dlp_cfg = DlpConfig::default();
        let schema = serde_json::json!({
            "type": "object",
            "required": ["ok"],
            "properties": { "ok": { "type": "boolean" } }
        });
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
            audit_session_id: "schema-test",
            session_budget_usd: None,
            output_schema: Some(&schema),
            allow_delegation: false,
        };
        let mut messages = Vec::new();
        let (tx, _rx) = mpsc::channel(4);
        let mut state = TurnState::new(HashSet::new());
        let mut ctx = TurnContext {
            config: &cfg,
            messages: &mut messages,
            event_tx: &tx,
            state: &mut state,
        };
        let bad = Message::assistant("not json");
        assert_eq!(
            OutputSchemaMiddleware
                .on_no_tool_calls(&mut ctx, &bad)
                .await
                .unwrap(),
            MiddlewareFlow::RetryIteration
        );
        assert_eq!(
            OutputSchemaMiddleware
                .on_no_tool_calls(&mut ctx, &bad)
                .await
                .unwrap(),
            MiddlewareFlow::RetryIteration
        );
        assert_eq!(
            OutputSchemaMiddleware
                .on_no_tool_calls(&mut ctx, &bad)
                .await
                .unwrap(),
            MiddlewareFlow::Continue
        );
        assert_eq!(
            extract_json_candidate("```JSON\n{\"ok\":true}\n```"),
            "{\"ok\":true}"
        );
        assert_eq!(
            extract_json_candidate("```\n{\"ok\":false}\n```"),
            "{\"ok\":false}"
        );
    }
}
