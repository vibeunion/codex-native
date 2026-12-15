pub mod builder;
pub mod delegation;
pub mod middleware;
mod prompt;
mod tool_exec;

pub use builder::{AgentBuilder, AgentModelTiers, AgentPolicyOptions, AgentPromptOptions};
pub use middleware::compaction::is_context_overflow_error;
pub use middleware::{
    MiddlewareFlow, MiddlewarePipeline, ToolGateVerdict, TurnConfig, TurnContext, TurnMiddleware,
    TurnState,
};

use anyhow::Result;
use prompt::AttachmentCacheKey;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tracing::info;

use crate::hooks::{load_global_codex_hooks, load_workspace_hooks, HookConfig};
use crate::provider::LlmClient;
use crate::runtime::{ApprovalRule, PolicyProfile, ToolApprovalDecision};
use crate::sandbox::SandboxConfig;
use crate::skills::SkillRegistry;
use crate::tools::ToolRegistry;
use crate::types::{AgentEvent, Message, ModelConfig, Role, ToolCall};

type EffectiveHooksCache = Arc<Mutex<Option<(std::time::Instant, bool, Vec<HookConfig>)>>>;

pub struct ToolCheckpoint {
    pub call: ToolCall,
    pub acknowledgement: oneshot::Sender<Result<()>>,
}

pub struct ToolApprovalRequest {
    pub call: ToolCall,
    pub reason: String,
    pub approval_key: String,
    pub decision: oneshot::Sender<ToolApprovalDecision>,
}

#[derive(Clone)]
pub struct PiAgent {
    pub workspace_dir: PathBuf,
    pub model_config: ModelConfig,
    pub tools: ToolRegistry,
    pub skills: SkillRegistry,
    pub client: LlmClient,
    /// Optional per-turn tool-loop cap (`0` = unlimited, matching Codex Desktop; `> 0` enforces an explicit step cap).
    pub max_iterations: usize,
    /// Upper bound for one delegated specialist, including provider and tools.
    pub delegation_timeout: Duration,
    pub workflow_controls: crate::workflow_control::WorkflowControls,
    /// Desktop hosts acknowledge durable history before a parent tool starts.
    pub tool_checkpoints: Option<mpsc::Sender<ToolCheckpoint>>,
    /// Desktop hosts can pause policy-gated tool calls for interactive user approval.
    pub tool_approvals: Option<mpsc::Sender<ToolApprovalRequest>>,
    /// Pre-approved keys granted for the lifetime of a host session.
    pub preapproved_keys: HashSet<String>,
    /// Master switch controlling whether desktop write actions (`click`, `type_text`, `hotkey`, `focus_app`, `launch_app`) are allowed.
    pub desktop_control_enabled: bool,
    pub policy_profile: PolicyProfile,
    /// When enabled, only read-only analysis tools are exposed and permitted; the agent outputs a structured plan instead of mutating files.
    pub plan_mode: bool,
    /// OS-level sandbox mode & network configuration enforced on `bash` and write tools.
    pub sandbox_config: SandboxConfig,
    /// Shared queue for live user steer instructions injected between iterations/tools.
    pub steer_queue: Arc<Mutex<VecDeque<String>>>,
    /// Optional context percentage threshold (e.g. 80) at which conversation history auto-compacts before the next model call.
    pub auto_compact_threshold_pct: Option<u8>,
    /// Persistent allowlist/denylist rules merged from global and project configuration.
    pub approval_rules: Arc<Mutex<Vec<ApprovalRule>>>,
    /// Lifecycle hooks merged from settings and `.codex/hooks.json`.
    pub hooks: Arc<Mutex<Vec<HookConfig>>>,
    /// Skill IDs explicitly disabled by user configuration.
    pub disabled_skills: HashSet<String>,
    /// Additional repository directories linked for multi-root context.
    pub additional_workspaces: Vec<PathBuf>,
    /// Optional MCP manager used by `mcp_tool` lifecycle hooks and tool-level approval policies.
    pub mcp_manager: Option<Arc<crate::mcp::McpManager>>,
    /// Shell environment policy applied to `bash` commands (e.g. from Codex `[shell_environment_policy]`).
    pub shell_env_policy: crate::codex_config::CodexShellEnvPolicy,
    /// Additional subagent profile directories (e.g. from enabled Codex plugins' `agents/`).
    pub extra_agent_dirs: Vec<PathBuf>,
    /// Optional Codex long-term memory summary excerpt injected into system prompt.
    pub codex_memory_summary: Option<String>,
    /// Optional local cross-session persistent memory appendix.
    pub local_memory_appendix: Option<String>,
    /// Agent response style / personality preset.
    pub personality: crate::types::AgentPersonality,
    /// Optional custom style instruction supplied by the user.
    pub custom_personality_note: Option<String>,
    /// Intercepts destructive shell commands (`rm -rf`, `git push --force`, etc.) for explicit confirmation.
    pub enforce_dangerous_command_guard: bool,
    /// Optional local JSONL path receiving append-only tool execution & policy decision entries.
    pub audit_log_path: Option<PathBuf>,
    /// Session identifier recorded alongside audit log entries.
    pub audit_session_id: String,
    /// Active workspace-relative/absolute file paths used for scoped `AGENTS.md` and `.mdc` globs.
    pub active_context_paths: Vec<PathBuf>,
    /// Instruction labels unchecked in the Composer Context X-Ray inspector.
    pub disabled_instruction_labels: HashSet<String>,
    /// Whether to inject the skills appendix into `default_system_prompt`.
    pub include_skills_in_prompt: bool,
    /// Shared persistent PTY & background process manager for `exec_command`/`write_stdin`/`stop_process`.
    pub process_manager: Arc<crate::process_manager::ProcessManager>,
    /// Outbound Secret & PII DLP filter applied right before LLM API transmission.
    pub dlp_config: crate::dlp::DlpConfig,
    /// When `Some`, only `mcp__*` tools present in this set are sent in LLM tool schemas
    /// until discovered and activated on demand via `mcp_search_tools`.
    pub deferred_mcp_active_tools: Option<Arc<Mutex<HashSet<String>>>>,
    /// Optional lightweight model configuration used for LLM semantic compaction.
    pub summary_model_config: Option<ModelConfig>,
    /// Optional hard USD spend limit for this session turn loop.
    pub session_budget_usd: Option<f64>,
    /// Optional fast-tier model for `delegate_agents` (`model_tier: "fast"`).
    pub fast_model_config: Option<ModelConfig>,
    /// Optional strong-tier model for `delegate_agents` (`model_tier: "strong"`).
    pub strong_model_config: Option<ModelConfig>,
    /// Optional JSON Schema enforced on the assistant's final response (up to 2 self-repair retries).
    pub output_schema: Option<serde_json::Value>,
    /// Whether workspace-local hooks/setup scripts are trusted for automatic execution.
    pub workspace_trusted: bool,
    /// Optional custom middlewares appended after `MiddlewarePipeline::standard`.
    pub extra_middlewares: Vec<Arc<dyn middleware::TurnMiddleware>>,
    effective_hooks_cache: EffectiveHooksCache,
}

impl PiAgent {
    pub fn builder(workspace_dir: impl Into<PathBuf>, model_config: ModelConfig) -> AgentBuilder {
        AgentBuilder::new(workspace_dir, model_config)
    }

    pub fn new(workspace_dir: impl Into<PathBuf>, model_config: ModelConfig) -> Self {
        Self::with_profile(workspace_dir, model_config, PolicyProfile::PiBalanced)
    }

    pub fn with_profile(
        workspace_dir: impl Into<PathBuf>,
        model_config: ModelConfig,
        policy_profile: PolicyProfile,
    ) -> Self {
        let ws = workspace_dir.into();
        let process_manager = Arc::new(crate::process_manager::ProcessManager::new());
        let mut tools = crate::tools::standard_tools_with_process_manager(
            ws.clone(),
            Arc::clone(&process_manager),
        );
        let skills = SkillRegistry::with_workspace_skills(&ws);
        tools.register(Arc::new(crate::tools::skill_read::ReadSkillTool::new(
            skills.all().to_vec(),
        )));
        Self {
            workspace_dir: ws,
            model_config,
            tools,
            skills,
            client: LlmClient::new(),
            max_iterations: 0,
            delegation_timeout: Duration::from_secs(90),
            workflow_controls: Default::default(),
            tool_checkpoints: None,
            tool_approvals: None,
            preapproved_keys: HashSet::new(),
            desktop_control_enabled: true,
            policy_profile,
            plan_mode: false,
            sandbox_config: SandboxConfig::default(),
            steer_queue: Arc::new(Mutex::new(VecDeque::new())),
            auto_compact_threshold_pct: Some(80),
            approval_rules: Arc::new(Mutex::new(Vec::new())),
            hooks: Arc::new(Mutex::new(Vec::new())),
            disabled_skills: HashSet::new(),
            additional_workspaces: Vec::new(),
            mcp_manager: None,
            shell_env_policy: crate::codex_config::CodexShellEnvPolicy::default(),
            extra_agent_dirs: Vec::new(),
            codex_memory_summary: None,
            local_memory_appendix: None,
            personality: crate::types::AgentPersonality::default(),
            custom_personality_note: None,
            enforce_dangerous_command_guard: true,
            audit_log_path: None,
            audit_session_id: String::new(),
            active_context_paths: Vec::new(),
            disabled_instruction_labels: HashSet::new(),
            include_skills_in_prompt: true,
            process_manager,
            dlp_config: crate::dlp::DlpConfig::default(),
            deferred_mcp_active_tools: None,
            summary_model_config: None,
            session_budget_usd: None,
            fast_model_config: None,
            strong_model_config: None,
            output_schema: None,
            workspace_trusted: true,
            extra_middlewares: Vec::new(),
            effective_hooks_cache: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set_question_handler(
        &mut self,
        tx: tokio::sync::mpsc::UnboundedSender<crate::tools::ask_user::UserQuestionRequest>,
    ) {
        self.tools.register(Arc::new(
            crate::tools::ask_user::AskUserQuestionTool::with_handler(tx),
        ));
    }

    pub fn set_skills(&mut self, skills: SkillRegistry) {
        self.tools
            .register(Arc::new(crate::tools::skill_read::ReadSkillTool::new(
                skills.all().to_vec(),
            )));
        self.skills = skills;
    }

    pub fn set_shell_env(&mut self, env: HashMap<String, String>) {
        self.set_shell_env_policy(crate::codex_config::CodexShellEnvPolicy {
            set: env,
            ..Default::default()
        });
    }

    pub fn set_process_manager(&mut self, pm: Arc<crate::process_manager::ProcessManager>) {
        self.process_manager = Arc::clone(&pm);
        self.tools.register(Arc::new(
            crate::tools::exec_session::ExecCommandTool::with_sandbox_and_policy(
                self.workspace_dir.clone(),
                Arc::clone(&pm),
                self.sandbox_config.clone(),
                self.shell_env_policy.clone(),
            ),
        ));
        self.tools
            .register(Arc::new(crate::tools::exec_session::WriteStdinTool::new(
                Arc::clone(&pm),
            )));
        self.tools
            .register(Arc::new(crate::tools::exec_session::StopProcessTool::new(
                pm,
            )));
    }

    pub fn set_shell_env_policy(&mut self, policy: crate::codex_config::CodexShellEnvPolicy) {
        self.shell_env_policy = policy;
        self.tools.register(Arc::new(
            crate::tools::bash::BashTool::with_sandbox_and_policy(
                self.workspace_dir.clone(),
                self.sandbox_config.clone(),
                self.shell_env_policy.clone(),
            ),
        ));
        self.tools.register(Arc::new(
            crate::tools::exec_session::ExecCommandTool::with_sandbox_and_policy(
                self.workspace_dir.clone(),
                Arc::clone(&self.process_manager),
                self.sandbox_config.clone(),
                self.shell_env_policy.clone(),
            ),
        ));
    }

    pub fn set_extra_agent_dirs(&mut self, dirs: Vec<PathBuf>) {
        self.extra_agent_dirs = dirs;
    }

    pub fn set_codex_memories(&mut self, codex_home: PathBuf, summary_excerpt: Option<String>) {
        self.tools.register(Arc::new(
            crate::tools::codex_memory::SearchCodexMemoryTool::new(codex_home),
        ));
        self.codex_memory_summary = summary_excerpt;
    }

    pub fn set_approval_rules(&self, rules: Vec<ApprovalRule>) {
        if let Ok(mut guard) = self.approval_rules.lock() {
            *guard = rules;
        }
    }

    pub fn add_approval_rule(&self, rule: ApprovalRule) {
        if let Ok(mut guard) = self.approval_rules.lock() {
            guard.push(rule);
        }
    }

    pub fn set_hooks(&self, hooks: Vec<HookConfig>) {
        if let Ok(mut guard) = self.hooks.lock() {
            *guard = hooks;
        }
        if let Ok(mut cache) = self.effective_hooks_cache.lock() {
            *cache = None;
        }
    }

    pub(crate) fn effective_hooks(&self) -> Vec<HookConfig> {
        let now = std::time::Instant::now();
        if let Ok(guard) = self.effective_hooks_cache.lock() {
            if let Some((fetched_at, trusted, cached)) = guard.as_ref() {
                if *trusted == self.workspace_trusted
                    && now.duration_since(*fetched_at) < Duration::from_secs(5)
                {
                    return cached.clone();
                }
            }
        }
        let mut combined = self.hooks.lock().map(|g| g.clone()).unwrap_or_default();
        let home = crate::workspace_context::user_home_dir();
        for global_hook in load_global_codex_hooks(home.as_deref()) {
            if !combined.iter().any(|h| h.id == global_hook.id) {
                combined.push(global_hook);
            }
        }
        if self.workspace_trusted {
            for ws_hook in load_workspace_hooks(&self.workspace_dir) {
                if !combined.iter().any(|h| h.id == ws_hook.id) {
                    combined.push(ws_hook);
                }
            }
        }
        if let Ok(mut guard) = self.effective_hooks_cache.lock() {
            *guard = Some((now, self.workspace_trusted, combined.clone()));
        }
        combined
    }

    pub fn set_sandbox_config(&mut self, config: SandboxConfig) {
        self.sandbox_config = config.clone();
        self.tools.register(Arc::new(
            crate::tools::bash::BashTool::with_sandbox_and_policy(
                self.workspace_dir.clone(),
                config.clone(),
                self.shell_env_policy.clone(),
            ),
        ));
        self.tools.register(Arc::new(
            crate::tools::exec_session::ExecCommandTool::with_sandbox_and_policy(
                self.workspace_dir.clone(),
                Arc::clone(&self.process_manager),
                config,
                self.shell_env_policy.clone(),
            ),
        ));
    }

    pub fn push_steer(&self, instruction: impl Into<String>) {
        let text = instruction.into();
        if !text.trim().is_empty() {
            if let Ok(mut queue) = self.steer_queue.lock() {
                queue.push_back(text);
            }
        }
    }

    pub(crate) fn drain_steers(
        &self,
        messages: &mut Vec<Message>,
        event_tx: &mpsc::Sender<AgentEvent>,
    ) {
        let drained: Vec<String> = match self.steer_queue.lock() {
            Ok(mut queue) => queue.drain(..).collect(),
            Err(_) => Vec::new(),
        };
        for text in drained {
            let trimmed = text.trim().to_string();
            if trimmed.is_empty() {
                continue;
            }
            messages.push(Message::user(format!("[Steer]: {trimmed}")));
            let _ = event_tx.try_send(AgentEvent::SteerInjected { content: trimmed });
        }
    }

    pub async fn run_turn(
        &self,
        messages: &mut Vec<Message>,
        event_tx: mpsc::Sender<AgentEvent>,
    ) -> Result<()> {
        self.run_turn_inner(messages, event_tx, true).await
    }

    fn build_turn_config(
        &self,
        effective_hooks: Vec<HookConfig>,
        allow_delegation: bool,
    ) -> TurnConfig<'_> {
        TurnConfig {
            workspace_dir: &self.workspace_dir,
            model_config: &self.model_config,
            client: &self.client,
            policy_profile: self.policy_profile,
            plan_mode: self.plan_mode,
            sandbox_config: &self.sandbox_config,
            desktop_control_enabled: self.desktop_control_enabled,
            enforce_dangerous_command_guard: self.enforce_dangerous_command_guard,
            auto_compact_threshold_pct: self.auto_compact_threshold_pct,
            summary_model_config: self.summary_model_config.as_ref(),
            approval_rules: &self.approval_rules,
            effective_hooks,
            mcp_manager: self.mcp_manager.as_ref(),
            tool_approvals: self.tool_approvals.as_ref(),
            dlp_config: &self.dlp_config,
            audit_log_path: self.audit_log_path.as_deref(),
            audit_session_id: &self.audit_session_id,
            session_budget_usd: self.session_budget_usd,
            output_schema: self.output_schema.as_ref(),
            allow_delegation,
        }
    }

    // Boxing gives the parent/child call graph a finite future type. Children
    // receive a restricted registry and cannot recursively delegate.
    pub(crate) fn run_turn_inner<'a>(
        &'a self,
        messages: &'a mut Vec<Message>,
        event_tx: mpsc::Sender<AgentEvent>,
        allow_delegation: bool,
    ) -> futures::future::BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            if messages.is_empty() || messages[0].role != Role::System {
                messages.insert(0, Message::system(self.default_system_prompt()));
            }
            let pipeline = MiddlewarePipeline::standard(&self.extra_middlewares);
            let mut state = TurnState::new(self.preapproved_keys.clone());
            let mut turn_cfg = self.build_turn_config(self.effective_hooks(), allow_delegation);
            {
                let mut ctx = TurnContext {
                    config: &turn_cfg,
                    messages,
                    event_tx: &event_tx,
                    state: &mut state,
                };
                pipeline.run_before_turn(&mut ctx).await?;
            }

            let mut expanded_attachment_cache: HashMap<AttachmentCacheKey, String> = HashMap::new();
            let mut iter = 0usize;
            loop {
                if self.max_iterations > 0 && iter >= self.max_iterations {
                    anyhow::bail!("Reached maximum iteration limit of {}", self.max_iterations);
                }
                if self.max_iterations > 0 {
                    info!("Agent iteration {}/{}", iter + 1, self.max_iterations);
                } else {
                    info!("Agent iteration {} (unlimited)", iter + 1);
                }
                if iter > 0 {
                    self.drain_steers(messages, &event_tx);
                }
                iter += 1;
                turn_cfg.effective_hooks = self.effective_hooks();
                let tools_schema =
                    self.resolve_tools_schema(allow_delegation, &mut state.cached_tools_schema);
                state.compaction_prepared_this_iter = false;
                {
                    let mut ctx = TurnContext {
                        config: &turn_cfg,
                        messages,
                        event_tx: &event_tx,
                        state: &mut state,
                    };
                    pipeline.run_prepare_history(&mut ctx).await?;
                }
                // Drain any steers submitted right before or during async auto-compaction so they
                // reach the very next model request verbatim (Codex 0.177.0 #66531).
                self.drain_steers(messages, &event_tx);
                let call_client = if let Some(schema) = &self.output_schema {
                    self.client.clone().with_output_schema(Some(schema.clone()))
                } else {
                    self.client.clone()
                };
                let can_borrow_zero_copy = self.extra_middlewares.is_empty()
                    && !self.plan_mode
                    && !Self::has_expandable_attachments(messages)
                    && !crate::compact::needs_historical_image_pruning(
                        messages,
                        crate::compact::DEFAULT_KEEP_RECENT_IMAGE_MESSAGES,
                    )
                    && !crate::dlp::messages_need_redaction(messages, &self.dlp_config);
                let chat_result = if can_borrow_zero_copy {
                    state.last_llm_input_tokens = state
                        .cached_history_tokens
                        .unwrap_or_else(|| crate::compact::estimate_message_tokens(messages));
                    call_client
                        .stream_chat(
                            &self.model_config,
                            messages,
                            Some(tools_schema),
                            event_tx.clone(),
                        )
                        .await
                } else {
                    let mut llm_messages = self
                        .expand_attachments(messages, &mut expanded_attachment_cache)
                        .await;
                    {
                        let mut ctx = TurnContext {
                            config: &turn_cfg,
                            messages,
                            event_tx: &event_tx,
                            state: &mut state,
                        };
                        pipeline.run_before_llm(&mut ctx, &mut llm_messages).await?;
                    }
                    call_client
                        .stream_chat(
                            &self.model_config,
                            &llm_messages,
                            Some(tools_schema),
                            event_tx.clone(),
                        )
                        .await
                };
                let assistant_msg = match chat_result {
                    Ok(msg) => msg,
                    Err(err) => {
                        let mut ctx = TurnContext {
                            config: &turn_cfg,
                            messages,
                            event_tx: &event_tx,
                            state: &mut state,
                        };
                        if pipeline.run_on_llm_error(&mut ctx, &err).await?
                            == MiddlewareFlow::RetryIteration
                        {
                            continue;
                        }
                        return Err(err);
                    }
                };
                messages.push(assistant_msg.clone());
                {
                    let mut ctx = TurnContext {
                        config: &turn_cfg,
                        messages,
                        event_tx: &event_tx,
                        state: &mut state,
                    };
                    if pipeline.run_after_llm(&mut ctx, &assistant_msg).await?
                        == MiddlewareFlow::StopTurn
                    {
                        return Ok(());
                    }
                }

                let Some(tool_calls) = assistant_msg.tool_calls.clone().filter(|c| !c.is_empty())
                else {
                    let mut ctx = TurnContext {
                        config: &turn_cfg,
                        messages,
                        event_tx: &event_tx,
                        state: &mut state,
                    };
                    if pipeline
                        .run_on_no_tool_calls(&mut ctx, &assistant_msg)
                        .await?
                        == MiddlewareFlow::RetryIteration
                    {
                        continue;
                    }
                    if self.steer_queue.lock().is_ok_and(|q| !q.is_empty()) {
                        continue;
                    }
                    info!("Agent completed turn without pending tool calls");
                    return Ok(());
                };
                if tool_calls
                    .iter()
                    .any(|tc| !Self::is_plan_mode_readonly_tool(&tc.name))
                {
                    expanded_attachment_cache.clear();
                }

                if self
                    .execute_tool_calls(
                        &pipeline,
                        &turn_cfg,
                        &mut state,
                        messages,
                        &event_tx,
                        &tool_calls,
                        allow_delegation,
                    )
                    .await?
                    == MiddlewareFlow::StopTurn
                {
                    return Ok(());
                }
                self.drain_steers(messages, &event_tx);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::prompt::read_workspace_file_snippet;
    use super::*;
    use crate::hooks::HookEvent;
    use crate::sandbox::SandboxMode;

    #[test]
    fn message_skills_serde_is_backward_compatible() {
        let legacy_json = r#"{"id":"m1","role":"user","content":"hello","timestamp":123}"#;
        let legacy: Message = serde_json::from_str(legacy_json).expect("deserialize legacy");
        assert_eq!(legacy.skills, None);

        let serialized_plain = serde_json::to_string(&Message::user("hi")).expect("serialize");
        assert!(!serialized_plain.contains("\"skills\""));

        let with_skills = Message::user_with_skills(
            "analyze csv",
            vec![
                "office-table-analytics".into(),
                "".into(),
                "office-table-analytics".into(),
                "scientific-stats".into(),
            ],
        );
        assert_eq!(
            with_skills.skills.as_deref(),
            Some(
                &[
                    "office-table-analytics".to_string(),
                    "scientific-stats".to_string()
                ][..]
            )
        );
        let round_trip_json = serde_json::to_string(&with_skills).expect("serialize with skills");
        let restored: Message =
            serde_json::from_str(&round_trip_json).expect("deserialize with skills");
        assert_eq!(restored.skills, with_skills.skills);
        assert_eq!(restored.content, "analyze csv");
    }

    #[test]
    fn expand_messages_with_skills_injects_snippets_only_on_cloned_request() {
        let agent = PiAgent::new(".", ModelConfig::default());
        let plain = Message::user("plain question");
        let skilled = Message::user_with_skills(
            "summarize sales.csv",
            vec!["office-table-analytics".into(), "unknown-skill".into()],
        );
        let history = vec![plain, skilled];

        let expanded = agent.expand_messages_with_skills(&history);

        assert_eq!(history[0].content, "plain question");
        assert_eq!(history[1].content, "summarize sales.csv");
        assert_eq!(expanded[0].content, "plain question");

        let expected_snippet = &agent
            .skills
            .get("office-table-analytics")
            .expect("builtin skill")
            .system_prompt_snippet;
        assert!(expanded[1].content.contains(expected_snippet));
        assert!(expanded[1].content.contains("- Skill: unknown-skill"));
        assert!(expanded[1]
            .content
            .ends_with("User Request:\nsummarize sales.csv"));
    }

    #[test]
    fn expand_messages_with_files_injects_safe_contents_and_rejects_escapes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let outside_dir = tempfile::tempdir().expect("outside tempdir");
        let outside_file = outside_dir.path().join("secret.txt");
        std::fs::write(&outside_file, "TOP_SECRET").expect("write outside");

        let inside_file = dir.path().join("notes.txt");
        std::fs::write(&inside_file, "hello workspace").expect("write inside");

        let large_file = dir.path().join("large.txt");
        std::fs::write(&large_file, "a".repeat(30 * 1024)).expect("write large");

        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside_file, dir.path().join("escape.txt"))
            .expect("create symlink");

        let agent = PiAgent::new(dir.path(), ModelConfig::default());
        let msg = Message::user_with_context(
            "inspect files",
            vec!["office-table-analytics".into()],
            vec![
                "notes.txt".into(),
                "large.txt".into(),
                "../secret.txt".into(),
                "escape.txt".into(),
                "missing.txt".into(),
            ],
        );
        let history = vec![msg];
        let expanded = agent.expand_messages_with_skills(&history);

        assert_eq!(history[0].content, "inspect files");
        let body = &expanded[0].content;
        assert!(body.contains("[Active Skills"));
        assert!(body.contains("[Referenced Workspace Files:]"));
        assert!(body.contains("### File: notes.txt\n```\nhello workspace\n```"));
        assert!(body.contains("truncated to 24 KiB"));
        assert!(
            body.contains("### File: ../secret.txt\n```\n[path outside workspace rejected]\n```")
        );
        #[cfg(unix)]
        assert!(body.contains("### File: escape.txt\n```\n[path outside workspace rejected]\n```"));
        assert!(body.contains("### File: missing.txt"));
        assert!(!body.contains("TOP_SECRET"));
        assert!(body.ends_with("User Request:\ninspect files"));

        let huge_path = dir.path().join("huge.txt");
        let canonical_dir = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::write(&huge_path, "Z".repeat(200 * 1024)).unwrap();
        let snippet =
            read_workspace_file_snippet(Some(&canonical_dir), dir.path(), "huge.txt", 24 * 1024);
        assert!(snippet.contains("truncated to 24 KiB"));
        assert!(snippet.len() < 25 * 1024);
    }

    #[tokio::test]
    async fn authorize_tool_call_handles_allow_once_session_and_deny() {
        let (tx, mut rx) = mpsc::channel(4);
        let mut agent = PiAgent::new(".", ModelConfig::default());
        agent.policy_profile = PolicyProfile::CodexStrict;
        agent.tool_approvals = Some(tx);
        let mut session_approved = HashSet::new();

        let write_call = ToolCall {
            id: "1".into(),
            name: "write_file".into(),
            arguments: serde_json::json!({"path": "a.txt", "content": "hi"}),
        };
        let bash_call = ToolCall {
            id: "2".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "touch a.txt"}),
        };

        let responder = tokio::spawn(async move {
            let req1 = rx.recv().await.expect("req1");
            assert_eq!(req1.approval_key, "tool:write_file");
            let _ = req1.decision.send(ToolApprovalDecision::AllowOnce);

            let req2 = rx.recv().await.expect("req2");
            assert_eq!(req2.approval_key, "tool:write_file");
            let _ = req2.decision.send(ToolApprovalDecision::AllowForSession);

            let req3 = rx.recv().await.expect("req3");
            assert_eq!(req3.approval_key, "bash:touch");
            let _ = req3.decision.send(ToolApprovalDecision::Deny {
                reason: Some("not needed".into()),
            });
        });

        assert!(agent
            .authorize_tool_call(&write_call, &mut session_approved)
            .await
            .is_ok());
        assert!(agent
            .authorize_tool_call(&write_call, &mut session_approved)
            .await
            .is_ok());
        assert!(agent
            .authorize_tool_call(&write_call, &mut session_approved)
            .await
            .is_ok());
        let err = agent
            .authorize_tool_call(&bash_call, &mut session_approved)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not needed"));
        responder.await.unwrap();
    }

    #[tokio::test]
    async fn plan_mode_blocks_mutating_tools_and_allows_readonly_tools() {
        let mut agent = PiAgent::new(".", ModelConfig::default());
        agent.plan_mode = true;
        let mut session_approved = HashSet::new();

        let read_call = ToolCall {
            id: "r1".into(),
            name: "read_file".into(),
            arguments: serde_json::json!({"path": "Cargo.toml"}),
        };
        assert!(agent
            .authorize_tool_call(&read_call, &mut session_approved)
            .await
            .is_ok());

        for blocked_name in ["write_file", "edit_file", "bash", "desktop"] {
            let blocked = ToolCall {
                id: "b1".into(),
                name: blocked_name.into(),
                arguments: serde_json::json!({}),
            };
            let err = agent
                .authorize_tool_call(&blocked, &mut session_approved)
                .await
                .unwrap_err();
            assert!(
                err.to_string().contains("Plan Mode"),
                "expected Plan Mode block for {blocked_name}, got: {err}"
            );
        }

        assert!(PiAgent::is_plan_mode_readonly_tool("grep"));
        assert!(PiAgent::is_plan_mode_readonly_tool("find"));
        assert!(PiAgent::is_plan_mode_readonly_tool("web_search"));
        assert!(PiAgent::is_plan_mode_readonly_tool("fetch_url"));
        assert!(PiAgent::is_plan_mode_readonly_tool("ask_user_question"));
        assert!(!PiAgent::is_plan_mode_readonly_tool("bash"));
        assert!(!PiAgent::is_plan_mode_readonly_tool("edit_file"));
    }

    #[tokio::test]
    async fn steer_queue_drains_into_messages_and_readonly_sandbox_blocks_writes() {
        let mut agent = PiAgent::new(".", ModelConfig::default());
        agent.set_sandbox_config(SandboxConfig {
            mode: SandboxMode::ReadOnly,
            allow_network: false,
            ..Default::default()
        });
        let mut session_approved = HashSet::new();
        let write_call = ToolCall {
            id: "w1".into(),
            name: "write_file".into(),
            arguments: serde_json::json!({"path": "x.txt", "content": "hi"}),
        };
        let err = agent
            .authorize_tool_call(&write_call, &mut session_approved)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Read-only sandbox"));

        let lsp_rename_call = ToolCall {
            id: "w2".into(),
            name: "lsp_rename".into(),
            arguments: serde_json::json!({"file_path": "x.rs", "line": 1, "character": 1, "new_name": "y"}),
        };
        assert!(agent
            .authorize_tool_call(&lsp_rename_call, &mut session_approved)
            .await
            .is_err());

        // Even without interactive tool_approvals, Deny rules & command_guard on exec_command must block.
        let headless =
            PiAgent::with_profile(".", ModelConfig::default(), PolicyProfile::PiBalanced);
        if let Ok(mut rules) = headless.approval_rules.lock() {
            rules.push(crate::runtime::ApprovalRule {
                id: "deny-curl".into(),
                tool: "bash".into(),
                pattern: "curl *".into(),
                action: crate::runtime::ApprovalRuleAction::Deny,
                scope: crate::runtime::ApprovalRuleScope::Project,
                enabled: true,
                source: crate::runtime::ApprovalRuleSource::Local,
            });
        }
        let mut h_approved = HashSet::new();
        assert!(headless
            .authorize_tool_call(
                &ToolCall {
                    id: "d1".into(),
                    name: "bash".into(),
                    arguments: serde_json::json!({"command": "curl https://example.com"}),
                },
                &mut h_approved
            )
            .await
            .is_err());
        assert!(headless
            .authorize_tool_call(
                &ToolCall {
                    id: "d2".into(),
                    name: "exec_command".into(),
                    arguments: serde_json::json!({"command": "rm -rf ~"}),
                },
                &mut h_approved
            )
            .await
            .is_err());

        let (tx, mut rx) = mpsc::channel(8);
        let mut msgs = vec![Message::user("initial")];
        agent.push_steer("use pytest instead");
        agent.drain_steers(&mut msgs, &tx);
        assert_eq!(msgs.len(), 2);
        assert!(msgs[1].content.contains("use pytest instead"));
        assert!(matches!(
            rx.recv().await,
            Some(AgentEvent::SteerInjected { content }) if content == "use pytest instead"
        ));
    }

    #[tokio::test]
    async fn allow_with_rule_persists_prefix_for_subsequent_calls() {
        let mut agent =
            PiAgent::with_profile(".", ModelConfig::default(), PolicyProfile::CodexStrict);
        let (tx, mut rx) = mpsc::channel(4);
        agent.tool_approvals = Some(tx);

        let responder = tokio::spawn(async move {
            let req = rx.recv().await.expect("approval request");
            let _ = req.decision.send(ToolApprovalDecision::AllowWithRule {
                pattern: "cargo test *".into(),
                scope: crate::runtime::ApprovalRuleScope::Project,
            });
        });

        let mut session_approved = HashSet::new();
        let first = ToolCall {
            id: "b1".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "cargo test --lib foo"}),
        };
        agent
            .authorize_tool_call(&first, &mut session_approved)
            .await
            .unwrap();
        responder.await.unwrap();

        let second = ToolCall {
            id: "b2".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "cargo test --all"}),
        };
        agent
            .authorize_tool_call(&second, &mut session_approved)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn dangerous_command_guard_requires_explicit_approval_even_unrestricted() {
        let mut agent =
            PiAgent::with_profile(".", ModelConfig::default(), PolicyProfile::PiUnrestricted);
        let (tx, mut rx) = mpsc::channel(4);
        agent.tool_approvals = Some(tx);

        let responder = tokio::spawn(async move {
            let req = rx.recv().await.expect("guardrail approval");
            assert!(req.approval_key.starts_with("danger:git_force_push:"));
            let _ = req.decision.send(ToolApprovalDecision::Deny {
                reason: Some("blocked force push".into()),
            });
        });

        let mut approved = HashSet::new();
        let tc = ToolCall {
            id: "call-danger-1".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "git push origin main --force"}),
        };
        let err = agent
            .authorize_tool_call(&tc, &mut approved)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("blocked force push"));
        responder.await.unwrap();
    }

    #[tokio::test]
    async fn allow_all_for_session_skips_normal_prompts_but_keeps_danger_guard() {
        let mut agent =
            PiAgent::with_profile(".", ModelConfig::default(), PolicyProfile::CodexStrict);
        let (tx, mut rx) = mpsc::channel(4);
        agent.tool_approvals = Some(tx);

        let responder = tokio::spawn(async move {
            let req1 = rx.recv().await.expect("first approval");
            assert_eq!(req1.approval_key, "tool:write_file");
            let _ = req1.decision.send(ToolApprovalDecision::AllowAllForSession);

            let req2 = rx.recv().await.expect("danger approval");
            assert!(req2.approval_key.starts_with("danger:git_force_push:"));
            let _ = req2.decision.send(ToolApprovalDecision::Deny {
                reason: Some("still guarded".into()),
            });
        });

        let mut approved = HashSet::new();
        let write_call = ToolCall {
            id: "w1".into(),
            name: "write_file".into(),
            arguments: serde_json::json!({"path": "a.txt", "content": "hi"}),
        };
        let bash_call = ToolCall {
            id: "b1".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "touch b.txt"}),
        };
        let danger_call = ToolCall {
            id: "d1".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "git push origin main --force"}),
        };

        agent
            .authorize_tool_call(&write_call, &mut approved)
            .await
            .unwrap();
        // Should succeed without a second approval request!
        agent
            .authorize_tool_call(&bash_call, &mut approved)
            .await
            .unwrap();
        let err = agent
            .authorize_tool_call(&danger_call, &mut approved)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("still guarded"));
        responder.await.unwrap();
    }

    #[test]
    fn effective_hooks_caches_within_ttl_and_invalidates_on_set_or_trust_flip() {
        let dir = tempfile::tempdir().expect("tempdir");
        crate::hooks::save_workspace_hooks(
            dir.path(),
            &[HookConfig {
                id: "ws-h1".into(),
                name: "Hook 1".into(),
                event: HookEvent::PreToolUse,
                command: "echo 1".into(),
                enabled: true,
                ..Default::default()
            }],
        )
        .expect("write hooks v1");

        let mut agent = PiAgent::new(dir.path(), ModelConfig::default());
        let first = agent.effective_hooks();
        assert!(first.iter().any(|h| h.id == "ws-h1"));

        crate::hooks::save_workspace_hooks(
            dir.path(),
            &[HookConfig {
                id: "ws-h2".into(),
                name: "Hook 2".into(),
                event: HookEvent::PreToolUse,
                command: "echo 2".into(),
                enabled: true,
                ..Default::default()
            }],
        )
        .expect("write hooks v2");
        let cached = agent.effective_hooks();
        assert!(cached.iter().any(|h| h.id == "ws-h1"));
        assert!(!cached.iter().any(|h| h.id == "ws-h2"));

        agent.set_hooks(Vec::new());
        let refreshed = agent.effective_hooks();
        assert!(refreshed.iter().any(|h| h.id == "ws-h2"));

        agent.workspace_trusted = false;
        let untrusted = agent.effective_hooks();
        assert!(!untrusted.iter().any(|h| h.id == "ws-h2"));
    }
}
