pub mod audit;
pub mod budget;
pub mod compaction;
pub mod dlp;
pub mod doom_loop;
pub mod hooks;
pub mod policy;
pub mod schema_repair;

use anyhow::Result;
use async_trait::async_trait;
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

use crate::dlp::DlpConfig;
use crate::hooks::HookConfig;
use crate::mcp::McpManager;
use crate::provider::LlmClient;
use crate::runtime::{ApprovalRule, PolicyProfile};
use crate::sandbox::SandboxConfig;
use crate::types::{AgentEvent, Message, ModelConfig, ToolCall};

use super::ToolApprovalRequest;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MiddlewareFlow {
    Continue,
    RetryIteration,
    StopTurn,
}

#[derive(Debug)]
pub enum ToolGateVerdict {
    Proceed,
    RewriteArgs(serde_json::Value),
    Block(anyhow::Error),
}

pub struct TurnState {
    pub session_approved_keys: HashSet<String>,
    pub stop_hook_retries: usize,
    pub schema_retries: usize,
    pub length_continuations: usize,
    pub overflow_recovered: bool,
    pub doom_tracker: doom_loop::DoomLoopTracker,
    pub cumulative_spent_usd: f64,
    pub cached_tools_schema: Option<(u64, serde_json::Value)>,
    pub last_llm_input_tokens: usize,
    pub cached_history_tokens: Option<usize>,
    pub compaction_prepared_this_iter: bool,
    pub hook_policy: crate::hook_trust::HookExecutionPolicy,
    pub rollout_token_budget: Option<Arc<budget::RolloutTokenBudget>>,
}

impl TurnState {
    pub fn new(preapproved_keys: HashSet<String>) -> Self {
        Self {
            session_approved_keys: preapproved_keys,
            stop_hook_retries: 0,
            schema_retries: 0,
            length_continuations: 0,
            overflow_recovered: false,
            doom_tracker: doom_loop::DoomLoopTracker::default(),
            cumulative_spent_usd: 0.0,
            cached_tools_schema: None,
            last_llm_input_tokens: 0,
            cached_history_tokens: None,
            compaction_prepared_this_iter: false,
            hook_policy: crate::hook_trust::HookExecutionPolicy::default(),
            rollout_token_budget: None,
        }
    }
}

pub struct TurnConfig<'a> {
    pub workspace_dir: &'a Path,
    pub model_config: &'a ModelConfig,
    pub client: &'a LlmClient,
    pub policy_profile: PolicyProfile,
    pub plan_mode: bool,
    pub sandbox_config: &'a SandboxConfig,
    pub desktop_control_enabled: bool,
    pub enforce_dangerous_command_guard: bool,
    pub auto_compact_threshold_pct: Option<u8>,
    pub summary_model_config: Option<&'a ModelConfig>,
    pub approval_rules: &'a Arc<Mutex<Vec<ApprovalRule>>>,
    pub effective_hooks: Vec<HookConfig>,
    pub mcp_manager: Option<&'a Arc<McpManager>>,
    pub tool_approvals: Option<&'a mpsc::Sender<ToolApprovalRequest>>,
    pub dlp_config: &'a DlpConfig,
    pub audit_log_path: Option<&'a Path>,
    pub audit_session_id: &'a str,
    pub session_budget_usd: Option<f64>,
    pub output_schema: Option<&'a serde_json::Value>,
    pub allow_delegation: bool,
}

pub struct TurnContext<'a> {
    pub config: &'a TurnConfig<'a>,
    pub messages: &'a mut Vec<Message>,
    pub event_tx: &'a mpsc::Sender<AgentEvent>,
    pub state: &'a mut TurnState,
}

#[async_trait]
pub trait TurnMiddleware: Send + Sync {
    fn name(&self) -> &'static str;

    async fn before_turn(&self, _ctx: &mut TurnContext<'_>) -> Result<()> {
        Ok(())
    }

    async fn prepare_history(&self, _ctx: &mut TurnContext<'_>) -> Result<()> {
        Ok(())
    }

    async fn before_llm(
        &self,
        _ctx: &mut TurnContext<'_>,
        _llm_messages: &mut Vec<Message>,
    ) -> Result<()> {
        Ok(())
    }

    async fn on_llm_error(
        &self,
        _ctx: &mut TurnContext<'_>,
        _err: &anyhow::Error,
    ) -> Result<MiddlewareFlow> {
        Ok(MiddlewareFlow::Continue)
    }

    async fn after_llm(
        &self,
        _ctx: &mut TurnContext<'_>,
        _assistant_msg: &Message,
    ) -> Result<MiddlewareFlow> {
        Ok(MiddlewareFlow::Continue)
    }

    async fn before_tool(
        &self,
        _ctx: &mut TurnContext<'_>,
        _tc: &ToolCall,
    ) -> Result<ToolGateVerdict> {
        Ok(ToolGateVerdict::Proceed)
    }

    async fn on_tool_blocked(
        &self,
        _ctx: &mut TurnContext<'_>,
        _tc: &ToolCall,
        _reason: &str,
        _elapsed_ms: u64,
    ) -> Result<()> {
        Ok(())
    }

    async fn after_tool(
        &self,
        _ctx: &mut TurnContext<'_>,
        _tc: &ToolCall,
        _output: &mut String,
        _is_error: bool,
        _elapsed_ms: u64,
    ) -> Result<()> {
        Ok(())
    }

    async fn on_tool_recorded(
        &self,
        _ctx: &mut TurnContext<'_>,
        _tc: &ToolCall,
        _output: &str,
        _is_error: bool,
    ) -> Result<MiddlewareFlow> {
        Ok(MiddlewareFlow::Continue)
    }

    async fn on_no_tool_calls(
        &self,
        _ctx: &mut TurnContext<'_>,
        _assistant_msg: &Message,
    ) -> Result<MiddlewareFlow> {
        Ok(MiddlewareFlow::Continue)
    }
}

#[derive(Clone, Default)]
pub struct MiddlewarePipeline {
    middlewares: Vec<Arc<dyn TurnMiddleware>>,
}

impl MiddlewarePipeline {
    pub fn new(middlewares: Vec<Arc<dyn TurnMiddleware>>) -> Self {
        Self { middlewares }
    }

    pub fn standard(extra: &[Arc<dyn TurnMiddleware>]) -> Self {
        let mut middlewares: Vec<Arc<dyn TurnMiddleware>> = vec![
            Arc::new(hooks::HooksMiddleware),
            Arc::new(compaction::CompactionMiddleware),
            Arc::new(dlp::DlpMiddleware),
            Arc::new(policy::PolicyApprovalMiddleware),
            Arc::new(budget::BudgetMiddleware),
            Arc::new(audit::AuditAndSpoolMiddleware),
            Arc::new(doom_loop::DoomLoopMiddleware),
            Arc::new(schema_repair::OutputSchemaMiddleware),
        ];
        middlewares.extend(extra.iter().cloned());
        Self { middlewares }
    }

    pub fn len(&self) -> usize {
        self.middlewares.len()
    }

    pub fn is_empty(&self) -> bool {
        self.middlewares.is_empty()
    }

    pub async fn run_before_turn(&self, ctx: &mut TurnContext<'_>) -> Result<()> {
        for mw in &self.middlewares {
            mw.before_turn(ctx).await?;
        }
        Ok(())
    }

    pub async fn run_prepare_history(&self, ctx: &mut TurnContext<'_>) -> Result<()> {
        for mw in &self.middlewares {
            mw.prepare_history(ctx).await?;
        }
        Ok(())
    }

    pub async fn run_before_llm(
        &self,
        ctx: &mut TurnContext<'_>,
        llm_messages: &mut Vec<Message>,
    ) -> Result<()> {
        for mw in &self.middlewares {
            mw.before_llm(ctx, llm_messages).await?;
        }
        Ok(())
    }

    pub async fn run_on_llm_error(
        &self,
        ctx: &mut TurnContext<'_>,
        err: &anyhow::Error,
    ) -> Result<MiddlewareFlow> {
        for mw in &self.middlewares {
            let flow = mw.on_llm_error(ctx, err).await?;
            if flow != MiddlewareFlow::Continue {
                return Ok(flow);
            }
        }
        Ok(MiddlewareFlow::Continue)
    }

    pub async fn run_after_llm(
        &self,
        ctx: &mut TurnContext<'_>,
        assistant_msg: &Message,
    ) -> Result<MiddlewareFlow> {
        for mw in &self.middlewares {
            let flow = mw.after_llm(ctx, assistant_msg).await?;
            if flow != MiddlewareFlow::Continue {
                return Ok(flow);
            }
        }
        Ok(MiddlewareFlow::Continue)
    }

    pub async fn run_before_tool(
        &self,
        ctx: &mut TurnContext<'_>,
        tc: &ToolCall,
    ) -> Result<ToolGateVerdict> {
        let mut effective_tc = tc.clone();
        let mut rewritten = false;
        for mw in &self.middlewares {
            match mw.before_tool(ctx, &effective_tc).await? {
                ToolGateVerdict::Proceed => {}
                ToolGateVerdict::RewriteArgs(new_args) => {
                    effective_tc.arguments = new_args;
                    rewritten = true;
                }
                block @ ToolGateVerdict::Block(_) => return Ok(block),
            }
        }
        if rewritten {
            Ok(ToolGateVerdict::RewriteArgs(effective_tc.arguments))
        } else {
            Ok(ToolGateVerdict::Proceed)
        }
    }

    pub async fn run_on_tool_blocked(
        &self,
        ctx: &mut TurnContext<'_>,
        tc: &ToolCall,
        reason: &str,
        elapsed_ms: u64,
    ) -> Result<()> {
        for mw in &self.middlewares {
            mw.on_tool_blocked(ctx, tc, reason, elapsed_ms).await?;
        }
        Ok(())
    }

    pub async fn run_after_tool(
        &self,
        ctx: &mut TurnContext<'_>,
        tc: &ToolCall,
        output: &mut String,
        is_error: bool,
        elapsed_ms: u64,
    ) -> Result<()> {
        for mw in &self.middlewares {
            mw.after_tool(ctx, tc, output, is_error, elapsed_ms).await?;
        }
        Ok(())
    }

    pub async fn run_on_tool_recorded(
        &self,
        ctx: &mut TurnContext<'_>,
        tc: &ToolCall,
        output: &str,
        is_error: bool,
    ) -> Result<MiddlewareFlow> {
        for mw in &self.middlewares {
            let flow = mw.on_tool_recorded(ctx, tc, output, is_error).await?;
            if flow != MiddlewareFlow::Continue {
                return Ok(flow);
            }
        }
        Ok(MiddlewareFlow::Continue)
    }

    pub async fn run_on_no_tool_calls(
        &self,
        ctx: &mut TurnContext<'_>,
        assistant_msg: &Message,
    ) -> Result<MiddlewareFlow> {
        for mw in &self.middlewares {
            let flow = mw.on_no_tool_calls(ctx, assistant_msg).await?;
            if flow != MiddlewareFlow::Continue {
                return Ok(flow);
            }
        }
        Ok(MiddlewareFlow::Continue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ModelConfig;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingMiddleware(Arc<AtomicUsize>);

    #[async_trait]
    impl TurnMiddleware for CountingMiddleware {
        fn name(&self) -> &'static str {
            "counting"
        }

        async fn before_turn(&self, _ctx: &mut TurnContext<'_>) -> Result<()> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    #[tokio::test]
    async fn standard_pipeline_runs_custom_extra_middleware() {
        let hits = Arc::new(AtomicUsize::new(0));
        let pipeline = MiddlewarePipeline::standard(&[Arc::new(CountingMiddleware(hits.clone()))]);
        assert_eq!(pipeline.len(), 9);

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
            audit_session_id: "sess-1",
            session_budget_usd: None,
            output_schema: None,
            allow_delegation: false,
        };
        let mut messages = vec![Message::user("hello")];
        let (tx, _rx) = mpsc::channel(4);
        let mut state = TurnState::new(HashSet::new());
        let mut ctx = TurnContext {
            config: &cfg,
            messages: &mut messages,
            event_tx: &tx,
            state: &mut state,
        };

        pipeline.run_before_turn(&mut ctx).await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }
}
