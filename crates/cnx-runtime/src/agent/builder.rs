use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

use crate::codex_config::CodexShellEnvPolicy;
use crate::dlp::DlpConfig;
use crate::hooks::HookConfig;
use crate::mcp::McpManager;
use crate::process_manager::ProcessManager;
use crate::provider::LlmClient;
use crate::runtime::{ApprovalRule, PolicyProfile};
use crate::sandbox::SandboxConfig;
use crate::skills::SkillRegistry;
use crate::tools::ask_user::UserQuestionRequest;
use crate::types::{AgentPersonality, ModelConfig};

use super::middleware::TurnMiddleware;
use super::{PiAgent, ToolApprovalRequest, ToolCheckpoint};

#[derive(Clone, Debug, Default)]
pub struct AgentPromptOptions {
    pub personality: AgentPersonality,
    pub custom_personality_note: Option<String>,
    pub local_memory_appendix: Option<String>,
    pub knowledge_appendix: Option<String>,
    pub include_skills_in_prompt: Option<bool>,
    pub disabled_skills: HashSet<String>,
    pub disabled_instruction_labels: HashSet<String>,
    pub additional_workspaces: Vec<PathBuf>,
    pub active_context_paths: Vec<PathBuf>,
    pub extra_agent_dirs: Vec<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct AgentPolicyOptions {
    pub profile: PolicyProfile,
    pub plan_mode: bool,
    pub desktop_control_enabled: bool,
    pub enforce_dangerous_command_guard: bool,
    pub workspace_trusted: bool,
    pub sandbox_config: SandboxConfig,
    pub dlp_config: DlpConfig,
    pub approval_rules: Vec<ApprovalRule>,
    pub preapproved_keys: HashSet<String>,
    pub auto_compact_threshold_pct: Option<u8>,
    pub session_budget_usd: Option<f64>,
    pub rollout_token_budget: Option<Arc<super::middleware::budget::RolloutTokenBudget>>,
    pub hook_policy: crate::hook_trust::HookExecutionPolicy,
    pub audit_log_path: Option<PathBuf>,
    pub audit_session_id: String,
}

impl Default for AgentPolicyOptions {
    fn default() -> Self {
        Self {
            profile: PolicyProfile::PiBalanced,
            plan_mode: false,
            desktop_control_enabled: true,
            enforce_dangerous_command_guard: true,
            workspace_trusted: true,
            sandbox_config: SandboxConfig::default(),
            dlp_config: DlpConfig::default(),
            approval_rules: Vec::new(),
            preapproved_keys: HashSet::new(),
            auto_compact_threshold_pct: Some(80),
            session_budget_usd: None,
            rollout_token_budget: None,
            hook_policy: crate::hook_trust::HookExecutionPolicy::default(),
            audit_log_path: None,
            audit_session_id: String::new(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct AgentModelTiers {
    pub summary: Option<ModelConfig>,
    pub fast: Option<ModelConfig>,
    pub strong: Option<ModelConfig>,
}

/// Declarative builder for `PiAgent`, separating prompt/policy/model/wiring concerns
/// from the runtime loop.
pub struct AgentBuilder {
    workspace_dir: PathBuf,
    model_config: ModelConfig,
    client: Option<LlmClient>,
    max_iterations: Option<usize>,
    delegation_timeout: Option<Duration>,
    prompt_options: AgentPromptOptions,
    policy_options: AgentPolicyOptions,
    model_tiers: AgentModelTiers,
    skills: Option<SkillRegistry>,
    process_manager: Option<Arc<ProcessManager>>,
    shell_env_policy: Option<CodexShellEnvPolicy>,
    mcp_manager: Option<Arc<McpManager>>,
    deferred_mcp_active_tools: Option<Arc<std::sync::Mutex<HashSet<String>>>>,
    hooks: Vec<HookConfig>,
    tool_checkpoints: Option<mpsc::Sender<ToolCheckpoint>>,
    tool_approvals: Option<mpsc::Sender<ToolApprovalRequest>>,
    question_handler: Option<mpsc::UnboundedSender<UserQuestionRequest>>,
    codex_memories: Option<(PathBuf, Option<String>)>,
    output_schema: Option<serde_json::Value>,
    extra_middlewares: Vec<Arc<dyn TurnMiddleware>>,
}

impl AgentBuilder {
    pub fn new(workspace_dir: impl Into<PathBuf>, model_config: ModelConfig) -> Self {
        Self {
            workspace_dir: workspace_dir.into(),
            model_config,
            client: None,
            max_iterations: None,
            delegation_timeout: None,
            prompt_options: AgentPromptOptions::default(),
            policy_options: AgentPolicyOptions::default(),
            model_tiers: AgentModelTiers::default(),
            skills: None,
            process_manager: None,
            shell_env_policy: None,
            mcp_manager: None,
            deferred_mcp_active_tools: None,
            hooks: Vec::new(),
            tool_checkpoints: None,
            tool_approvals: None,
            question_handler: None,
            codex_memories: None,
            output_schema: None,
            extra_middlewares: Vec::new(),
        }
    }

    pub fn with_client(mut self, client: LlmClient) -> Self {
        self.client = Some(client);
        self
    }

    pub fn with_max_iterations(mut self, max_iterations: usize) -> Self {
        self.max_iterations = Some(max_iterations);
        self
    }

    pub fn with_delegation_timeout(mut self, timeout: Duration) -> Self {
        self.delegation_timeout = Some(timeout);
        self
    }

    pub fn with_policy_profile(mut self, profile: PolicyProfile) -> Self {
        self.policy_options.profile = profile;
        self
    }

    pub fn with_plan_mode(mut self, plan_mode: bool) -> Self {
        self.policy_options.plan_mode = plan_mode;
        self
    }

    pub fn with_sandbox_config(mut self, sandbox: SandboxConfig) -> Self {
        self.policy_options.sandbox_config = sandbox;
        self
    }

    pub fn with_policy_options(mut self, opts: AgentPolicyOptions) -> Self {
        self.policy_options = opts;
        self
    }

    pub fn with_prompt_options(mut self, opts: AgentPromptOptions) -> Self {
        self.prompt_options = opts;
        self
    }

    pub fn with_model_tiers(mut self, tiers: AgentModelTiers) -> Self {
        self.model_tiers = tiers;
        self
    }

    pub fn with_skills(mut self, skills: SkillRegistry) -> Self {
        self.skills = Some(skills);
        self
    }

    pub fn with_process_manager(mut self, pm: Arc<ProcessManager>) -> Self {
        self.process_manager = Some(pm);
        self
    }

    pub fn with_shell_env(mut self, env: HashMap<String, String>) -> Self {
        self.shell_env_policy = Some(CodexShellEnvPolicy {
            set: env,
            ..Default::default()
        });
        self
    }

    pub fn with_shell_env_policy(mut self, policy: CodexShellEnvPolicy) -> Self {
        self.shell_env_policy = Some(policy);
        self
    }

    pub fn with_mcp_manager(mut self, manager: Arc<McpManager>) -> Self {
        self.mcp_manager = Some(manager);
        self
    }

    pub fn with_deferred_mcp_active_tools(
        mut self,
        active: Arc<std::sync::Mutex<HashSet<String>>>,
    ) -> Self {
        self.deferred_mcp_active_tools = Some(active);
        self
    }

    pub fn with_hooks(mut self, hooks: Vec<HookConfig>) -> Self {
        self.hooks = hooks;
        self
    }

    pub fn with_tool_checkpoints(mut self, tx: mpsc::Sender<ToolCheckpoint>) -> Self {
        self.tool_checkpoints = Some(tx);
        self
    }

    pub fn with_tool_approvals(mut self, tx: mpsc::Sender<ToolApprovalRequest>) -> Self {
        self.tool_approvals = Some(tx);
        self
    }

    pub fn with_question_handler(mut self, tx: mpsc::UnboundedSender<UserQuestionRequest>) -> Self {
        self.question_handler = Some(tx);
        self
    }

    pub fn with_codex_memories(
        mut self,
        codex_home: PathBuf,
        summary_excerpt: Option<String>,
    ) -> Self {
        self.codex_memories = Some((codex_home, summary_excerpt));
        self
    }

    pub fn with_output_schema(mut self, schema: Option<serde_json::Value>) -> Self {
        self.output_schema = schema;
        self
    }

    pub fn with_middleware(mut self, middleware: Arc<dyn TurnMiddleware>) -> Self {
        self.extra_middlewares.push(middleware);
        self
    }

    pub fn with_middlewares(
        mut self,
        middlewares: impl IntoIterator<Item = Arc<dyn TurnMiddleware>>,
    ) -> Self {
        self.extra_middlewares.extend(middlewares);
        self
    }

    pub fn build(self) -> PiAgent {
        let mut agent = PiAgent::with_preloaded(
            self.workspace_dir,
            self.model_config,
            self.policy_options.profile,
            self.skills,
        );
        if let Some(client) = self.client {
            agent.client = client;
        }
        if let Some(max_iter) = self.max_iterations {
            agent.max_iterations = max_iter;
        }
        if let Some(timeout) = self.delegation_timeout {
            agent.delegation_timeout = timeout;
        }
        if let Some(pm) = self.process_manager {
            agent.set_process_manager(pm);
        }
        agent.set_sandbox_config(self.policy_options.sandbox_config);
        if let Some(env_policy) = self.shell_env_policy {
            agent.set_shell_env_policy(env_policy);
        }
        agent.plan_mode = self.policy_options.plan_mode;
        agent.desktop_control_enabled = self.policy_options.desktop_control_enabled;
        agent.enforce_dangerous_command_guard = self.policy_options.enforce_dangerous_command_guard;
        agent.workspace_trusted = self.policy_options.workspace_trusted;
        agent.dlp_config = self.policy_options.dlp_config;
        agent.preapproved_keys = self.policy_options.preapproved_keys;
        agent.auto_compact_threshold_pct = self.policy_options.auto_compact_threshold_pct;
        agent.session_budget_usd = self.policy_options.session_budget_usd;
        agent.rollout_token_budget = self.policy_options.rollout_token_budget;
        agent.hook_policy = self.policy_options.hook_policy;
        agent.audit_log_path = self.policy_options.audit_log_path;
        if !self.policy_options.audit_session_id.trim().is_empty() {
            agent
                .tools
                .register(Arc::new(crate::tools::desktop::DesktopTool::for_session(
                    agent.workspace_dir.clone(),
                    self.policy_options.audit_session_id.clone(),
                )));
        }
        agent.audit_session_id = self.policy_options.audit_session_id;
        if !self.policy_options.approval_rules.is_empty() {
            agent.set_approval_rules(self.policy_options.approval_rules);
        }

        agent.personality = self.prompt_options.personality;
        agent.custom_personality_note = self.prompt_options.custom_personality_note;
        agent.local_memory_appendix = match (
            self.prompt_options
                .local_memory_appendix
                .filter(|s| !s.trim().is_empty()),
            self.prompt_options
                .knowledge_appendix
                .filter(|s| !s.trim().is_empty()),
        ) {
            (Some(mem), Some(kb)) => Some(format!("{mem}\n\n{kb}")),
            (Some(mem), None) => Some(mem),
            (None, Some(kb)) => Some(kb),
            (None, None) => None,
        };
        if let Some(include) = self.prompt_options.include_skills_in_prompt {
            agent.include_skills_in_prompt = include;
        }
        agent.disabled_skills = self.prompt_options.disabled_skills;
        agent.disabled_instruction_labels = self.prompt_options.disabled_instruction_labels;
        agent.additional_workspaces = self.prompt_options.additional_workspaces;
        agent.active_context_paths = self.prompt_options.active_context_paths;
        agent.extra_agent_dirs = self.prompt_options.extra_agent_dirs;

        agent.summary_model_config = self.model_tiers.summary;
        agent.fast_model_config = self.model_tiers.fast;
        agent.strong_model_config = self.model_tiers.strong;

        agent.mcp_manager = self.mcp_manager;
        agent.deferred_mcp_active_tools = self.deferred_mcp_active_tools;
        if !self.hooks.is_empty() {
            agent.set_hooks(self.hooks);
        }
        agent.tool_checkpoints = self.tool_checkpoints;
        agent.tool_approvals = self.tool_approvals;
        if let Some(qtx) = self.question_handler {
            agent.set_question_handler(qtx);
        }
        if let Some((codex_home, summary_excerpt)) = self.codex_memories {
            agent.set_codex_memories(codex_home, summary_excerpt);
        }
        agent.output_schema = self.output_schema;
        agent.extra_middlewares = self.extra_middlewares;
        agent
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;

    struct DummyMiddleware;

    #[async_trait]
    impl TurnMiddleware for DummyMiddleware {
        fn name(&self) -> &'static str {
            "dummy"
        }
    }

    #[test]
    fn builder_configures_agent_fields_and_extra_middleware() {
        let dir = tempfile::tempdir().expect("tempdir");
        let model = ModelConfig {
            model: "gpt-5.4".into(),
            ..Default::default()
        };
        let agent = AgentBuilder::new(dir.path(), model)
            .with_policy_profile(PolicyProfile::CodexStrict)
            .with_plan_mode(true)
            .with_max_iterations(22)
            .with_prompt_options(AgentPromptOptions {
                personality: AgentPersonality::Concise,
                custom_personality_note: Some("brief".into()),
                ..Default::default()
            })
            .with_middleware(Arc::new(DummyMiddleware))
            .build();

        assert_eq!(agent.policy_profile, PolicyProfile::CodexStrict);
        assert!(agent.plan_mode);
        assert_eq!(agent.max_iterations, 22);
        assert_eq!(agent.personality, AgentPersonality::Concise);
        assert_eq!(agent.custom_personality_note.as_deref(), Some("brief"));
        assert_eq!(agent.extra_middlewares.len(), 1);
    }

    #[test]
    fn builder_binds_desktop_tool_state_to_audit_session_id() {
        let dir = tempfile::tempdir().expect("tempdir");
        let opts = AgentPolicyOptions {
            audit_session_id: "sess-isolated-desktop-check".into(),
            ..Default::default()
        };
        let agent = AgentBuilder::new(dir.path(), ModelConfig::default())
            .with_policy_options(opts)
            .build();
        assert_eq!(agent.audit_session_id, "sess-isolated-desktop-check");
        assert!(agent.tools.get("desktop").is_some());
    }
}
