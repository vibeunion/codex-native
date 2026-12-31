use anyhow::Result;
use async_trait::async_trait;

use crate::hooks::HookEvent;
use crate::types::{AgentEvent, Message};

use super::hooks::run_compact_lifecycle_hooks;
use super::{MiddlewareFlow, TurnContext, TurnMiddleware};

pub struct CompactionMiddleware;

pub fn is_output_length_limit_error(err: &anyhow::Error) -> bool {
    let lower = format!("{err:#}").to_ascii_lowercase();
    [
        "provider did not complete the response: length",
        "finish_reason: length",
        "finish_reason=\"length\"",
        "max_output_tokens",
        "output token limit",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

pub fn is_context_overflow_error(err: &anyhow::Error) -> bool {
    let lower = format!("{err:#}").to_ascii_lowercase();
    [
        "context_length_exceeded",
        "maximum context length",
        "prompt is too long",
        "input is too long",
        "exceeds the maximum number of tokens",
        "too many tokens",
        "token limit",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

async fn run_history_compaction(ctx: &mut TurnContext<'_>) -> bool {
    let mc_report = crate::compact::microcompact_messages(
        ctx.messages,
        &crate::compact::MicrocompactConfig::default(),
    );
    ctx.state.cached_history_tokens = Some(mc_report.post_tokens);
    if let Some(threshold_pct) = ctx.config.auto_compact_threshold_pct {
        if crate::compact::should_auto_compact_with_tokens(
            ctx.messages.len(),
            mc_report.post_tokens,
            &ctx.config.model_config.model,
            threshold_pct,
        ) {
            run_compact_lifecycle_hooks(
                &ctx.config.effective_hooks,
                HookEvent::PreCompact,
                "auto",
                ctx.config.workspace_dir,
                ctx.config.mcp_manager.map(|m| m.as_ref()),
                &ctx.state.hook_policy,
                ctx.event_tx,
            )
            .await;
            let summary_model = ctx
                .config
                .summary_model_config
                .unwrap_or(ctx.config.model_config);
            let report = crate::compact::compact_conversation_with_llm(
                ctx.config.client,
                summary_model,
                ctx.messages,
                &crate::compact::ManualCompactOptions::default(),
            )
            .await;
            ctx.state.cached_history_tokens = Some(report.post_tokens);
            if report.post_tokens < report.pre_tokens {
                run_compact_lifecycle_hooks(
                    &ctx.config.effective_hooks,
                    HookEvent::PostCompact,
                    "auto",
                    ctx.config.workspace_dir,
                    ctx.config.mcp_manager.map(|m| m.as_ref()),
                    &ctx.state.hook_policy,
                    ctx.event_tx,
                )
                .await;
                let _ = ctx.event_tx.try_send(AgentEvent::AutoCompacted {
                    pre_tokens: report.pre_tokens,
                    post_tokens: report.post_tokens,
                });
                return true;
            }
        }
    }
    false
}

#[async_trait]
impl TurnMiddleware for CompactionMiddleware {
    fn name(&self) -> &'static str {
        "compaction"
    }

    async fn prepare_history(&self, ctx: &mut TurnContext<'_>) -> Result<()> {
        run_history_compaction(ctx).await;
        ctx.state.compaction_prepared_this_iter = true;
        Ok(())
    }

    async fn before_llm(
        &self,
        ctx: &mut TurnContext<'_>,
        llm_messages: &mut Vec<Message>,
    ) -> Result<()> {
        if !ctx.state.compaction_prepared_this_iter {
            let compacted = run_history_compaction(ctx).await;
            if compacted {
                *llm_messages = ctx.messages.clone();
            } else {
                crate::compact::microcompact_messages(
                    llm_messages,
                    &crate::compact::MicrocompactConfig::default(),
                );
            }
        }
        crate::compact::prune_historical_tool_images_in_place(
            llm_messages,
            crate::compact::DEFAULT_KEEP_RECENT_IMAGE_MESSAGES,
        );
        Ok(())
    }

    async fn on_llm_error(
        &self,
        ctx: &mut TurnContext<'_>,
        err: &anyhow::Error,
    ) -> Result<MiddlewareFlow> {
        if ctx.state.length_continuations < 3 && is_output_length_limit_error(err) {
            ctx.state.length_continuations += 1;
            ctx.messages.push(Message::user(
                "[System: Your previous response hit the model single-turn output token limit (`length`). Continue directly from where you stopped and break large outputs or file edits into smaller incremental steps without repeating prior work.]",
            ));
            return Ok(MiddlewareFlow::RetryIteration);
        }
        if !ctx.state.overflow_recovered && is_context_overflow_error(err) {
            ctx.state.overflow_recovered = true;
            run_compact_lifecycle_hooks(
                &ctx.config.effective_hooks,
                HookEvent::PreCompact,
                "auto",
                ctx.config.workspace_dir,
                ctx.config.mcp_manager.map(|m| m.as_ref()),
                &ctx.state.hook_policy,
                ctx.event_tx,
            )
            .await;
            let summary_model = ctx
                .config
                .summary_model_config
                .unwrap_or(ctx.config.model_config);
            let report = crate::compact::compact_conversation_with_llm(
                ctx.config.client,
                summary_model,
                ctx.messages,
                &crate::compact::ManualCompactOptions::default(),
            )
            .await;
            if report.post_tokens < report.pre_tokens {
                run_compact_lifecycle_hooks(
                    &ctx.config.effective_hooks,
                    HookEvent::PostCompact,
                    "auto",
                    ctx.config.workspace_dir,
                    ctx.config.mcp_manager.map(|m| m.as_ref()),
                    &ctx.state.hook_policy,
                    ctx.event_tx,
                )
                .await;
                let _ = ctx.event_tx.try_send(AgentEvent::AutoCompacted {
                    pre_tokens: report.pre_tokens,
                    post_tokens: report.post_tokens,
                });
                return Ok(MiddlewareFlow::RetryIteration);
            }
        }
        Ok(MiddlewareFlow::Continue)
    }
}

#[cfg(test)]
mod tests {
    use super::is_context_overflow_error;

    #[test]
    fn context_overflow_detector_recognizes_provider_errors() {
        assert!(is_context_overflow_error(&anyhow::anyhow!(
            "HTTP 400: context_length_exceeded: This model's maximum context length is 128000 tokens"
        )));
        assert!(is_context_overflow_error(&anyhow::anyhow!(
            "invalid_request_error: prompt is too long: 210000 tokens > 200000 maximum"
        )));
        assert!(is_context_overflow_error(&anyhow::anyhow!(
            "Input token limit exceeded"
        )));
        assert!(!is_context_overflow_error(&anyhow::anyhow!(
            "HTTP 429: rate limit exceeded"
        )));
    }

    #[tokio::test]
    async fn prepare_history_runs_before_attachment_expansion_and_before_llm_keeps_attachments() {
        use super::{CompactionMiddleware, TurnMiddleware};
        use crate::agent::middleware::{TurnConfig, TurnState};
        use crate::dlp::DlpConfig;
        use crate::provider::LlmClient;
        use crate::runtime::{ApprovalRule, PolicyProfile};
        use crate::sandbox::SandboxConfig;
        use crate::types::{Message, ModelConfig};
        use std::collections::HashSet;
        use std::sync::{Arc, Mutex};
        use tokio::sync::mpsc;

        let dir = tempfile::tempdir().unwrap();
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
            audit_log_path: None,
            audit_session_id: "compact-order",
            session_budget_usd: None,
            output_schema: None,
            allow_delegation: false,
        };
        let mut messages = vec![Message::system("sys"), Message::user("hi")];
        let (tx, _rx) = mpsc::channel(4);
        let mut state = TurnState::new(HashSet::new());
        {
            let mut ctx = super::TurnContext {
                config: &cfg,
                messages: &mut messages,
                event_tx: &tx,
                state: &mut state,
            };
            CompactionMiddleware
                .prepare_history(&mut ctx)
                .await
                .unwrap();
        }
        assert!(state.compaction_prepared_this_iter);

        // Simulated attachment expansion after `prepare_history`:
        let mut llm_messages = vec![
            Message::system("sys"),
            Message::user("hi\n<attached_file path=\"a.rs\">fn main() {}</attached_file>"),
        ];
        {
            let mut ctx = super::TurnContext {
                config: &cfg,
                messages: &mut messages,
                event_tx: &tx,
                state: &mut state,
            };
            CompactionMiddleware
                .before_llm(&mut ctx, &mut llm_messages)
                .await
                .unwrap();
        }
        assert!(llm_messages[1].content.contains("<attached_file"));
    }
}
