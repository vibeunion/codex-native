use anyhow::{Context as _, Result};
use futures::StreamExt;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tracing::{error, info};

use crate::hooks::{load_global_codex_hooks, load_workspace_hooks, run_hooks_with_mcp, HookConfig, HookEvent};
use crate::provider::LlmClient;
use crate::runtime::{
    evaluate_tool_policy_with_rules, ApprovalRule, ApprovalRuleAction, PolicyProfile,
    ToolApprovalDecision, ToolPolicyVerdict,
};
use crate::sandbox::{SandboxConfig, SandboxMode};
use crate::skills::SkillRegistry;
use crate::tools::ToolRegistry;
use crate::types::{AgentEvent, Message, ModelConfig, ToolCall};
use crate::AppIdentity;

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
}

impl PiAgent {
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
        let mut tools = ToolRegistry::with_standard_tools_with_process_manager(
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
            max_iterations: 15,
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
        self.tools
            .register(Arc::new(crate::tools::bash::BashTool::with_sandbox_and_policy(
                self.workspace_dir.clone(),
                self.sandbox_config.clone(),
                self.shell_env_policy.clone(),
            )));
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
    }

    fn effective_hooks(&self) -> Vec<HookConfig> {
        let mut combined = self.hooks.lock().map(|g| g.clone()).unwrap_or_default();
        let home = crate::workspace_context::user_home_dir();
        for global_hook in load_global_codex_hooks(home.as_deref()) {
            if !combined.iter().any(|h| h.id == global_hook.id) {
                combined.push(global_hook);
            }
        }
        for ws_hook in load_workspace_hooks(&self.workspace_dir) {
            if !combined.iter().any(|h| h.id == ws_hook.id) {
                combined.push(ws_hook);
            }
        }
        combined
    }

    pub fn set_sandbox_config(&mut self, config: SandboxConfig) {
        self.sandbox_config = config.clone();
        self.tools
            .register(Arc::new(crate::tools::bash::BashTool::with_sandbox_and_policy(
                self.workspace_dir.clone(),
                config.clone(),
                self.shell_env_policy.clone(),
            )));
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

    fn drain_steers(&self, messages: &mut Vec<Message>, event_tx: &mpsc::Sender<AgentEvent>) {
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

    pub fn is_plan_mode_readonly_tool(name: &str) -> bool {
        matches!(
            name,
            "read_file"
                | "read_skill"
                | "mcp_read_resource"
                | "mcp_get_prompt"
                | "search_codex_memory"
                | "grep"
                | "find"
                | "find_files"
                | "semantic_search"
                | "lsp_definition"
                | "lsp_references"
                | "lsp_hover"
                | "lsp_diagnostics"
                | "calc"
                | "todo"
                | "web_search"
                | "fetch_url"
                | "ask_user_question"
                | "mcp_search_tools"
                | "render_nsh_ui"
                | "delegate"
                | "delegate_subagent"
                | "delegate_agents"
        )
    }

    pub fn is_parallel_safe_tool(name: &str) -> bool {
        matches!(
            name,
            "read_file"
                | "grep"
                | "find"
                | "find_files"
                | "semantic_search"
                | "lsp_definition"
                | "lsp_references"
                | "lsp_hover"
                | "lsp_diagnostics"
                | "calc"
                | "web_search"
                | "fetch_url"
                | "read_skill"
                | "search_codex_memory"
                | "mcp_read_resource"
                | "mcp_get_prompt"
                | "mcp_search_tools"
        )
    }

    fn can_run_tool_in_parallel(
        &self,
        tc: &ToolCall,
        allow_delegation: bool,
        has_tool_hooks: bool,
        rules_snapshot: &[ApprovalRule],
    ) -> bool {
        if has_tool_hooks || (allow_delegation && tc.name == crate::delegation::TOOL_NAME) {
            return false;
        }
        if !Self::is_parallel_safe_tool(&tc.name) {
            return false;
        }
        if self.plan_mode && !Self::is_plan_mode_readonly_tool(&tc.name) {
            return false;
        }
        if self.tool_approvals.is_some() {
            let verdict = evaluate_tool_policy_with_rules(
                self.policy_profile,
                &tc.name,
                &tc.arguments,
                self.desktop_control_enabled,
                self.sandbox_config.mode,
                rules_snapshot,
            );
            matches!(verdict, ToolPolicyVerdict::Allow)
        } else {
            crate::runtime::check_tool_policy(self.policy_profile, &tc.name, &tc.arguments).is_ok()
        }
    }

    pub fn plan_mode_instruction() -> &'static str {
        "[PLAN MODE ACTIVE]: You are currently in read-only Plan Mode. \
        Analyze the codebase and requirements using read-only tools only (`read_file`, `grep`, `find`, `calc`, `todo`, `ask_user_question`). \
        If key requirements or design choices are ambiguous, call `ask_user_question` to present concise options before finalizing. \
        Do NOT attempt to edit/write files or run mutating commands. \
        Respond with a clear, structured implementation plan (goals, affected files, step-by-step changes, and verification steps) so the user can approve and execute it."
    }

    pub fn default_system_prompt(&self) -> String {
        let identity = AppIdentity::from_environment();
        let skills_appendix = if self.include_skills_in_prompt {
            self.skills
                .build_system_prompt_appendix_filtered(&self.disabled_skills)
        } else {
            String::new()
        };
        let discovered_instrs = crate::workspace_context::discover_instructions_for_paths(
            &self.workspace_dir,
            crate::workspace_context::user_home_dir().as_deref(),
            &self.active_context_paths,
        );
        let filtered_instrs: Vec<_> = discovered_instrs
            .into_iter()
            .filter(|i| !self.disabled_instruction_labels.contains(&i.label))
            .collect();
        let workspace_instructions =
            crate::workspace_context::format_instructions_appendix(&filtered_instrs);
        let multi_root_appendix =
            crate::multi_root::format_multi_root_context_block(&self.additional_workspaces);
        let memory_appendix = self
            .codex_memory_summary
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|summary| {
                format!(
                    "\n## Codex Long-Term Memory Summary (use `search_codex_memory` for details):\n{}\n",
                    summary
                )
            })
            .unwrap_or_default();
        let local_memory_block = self
            .local_memory_appendix
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("\n{s}\n"))
            .unwrap_or_default();
        let mut personality_block = String::new();
        if let Some(instr) = self.personality.system_instruction() {
            personality_block.push_str(&format!("\n## Style Preference\n{instr}\n"));
        }
        if let Some(custom_note) = self
            .custom_personality_note
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            personality_block.push_str(&format!("Custom note: {custom_note}\n"));
        }
        let profile_rules = match self.policy_profile {
            PolicyProfile::CodexStrict => {
                "9. Follow structured turn/tool/approval semantics. Never hide a tool action from the host.\n\
                 10. Treat the workspace and approval policy supplied by the host as authoritative."
            }
            PolicyProfile::PiBalanced => {
                "9. Prefer direct progress while keeping destructive actions visible and reviewable."
            }
            PolicyProfile::PiUnrestricted => {
                "9. The user has selected a permissive native profile; still report every tool action and error."
            }
        };
        let ui_rule = if cfg!(feature = "nsh-ui") {
            "11. For rich interactive interfaces requiring local state, live form validation, filters, calculators, or interactive charts, call the `render_nsh_ui` tool with NSH TSX (if it returns a validation error, fix it and retry). Keep simple static cards/metrics in ```json-ui."
        } else {
            "11. For rich interactive interfaces, approval cards, metrics, charts, or HTML artifacts, output structured ```json-ui code blocks (or <agent-embed>). The desktop host renders them with native GPU acceleration."
        };
        #[cfg(feature = "nsh-ui")]
        let nsh_guide = format!("\n\n{}", crate::tools::nsh_ui::NSH_UI_GUIDE_PROMPT);
        #[cfg(not(feature = "nsh-ui"))]
        let nsh_guide = String::new();
        format!(
            "You are {} ({}), a high-performance, autonomous native AI coding and office assistant.\n\
            Current workspace directory: {}\n\n\
            You have access to native tools for inspecting files, editing code, searching patterns, executing shell commands, high-performance office table/document processing (`office`), scientific computing (`calc`), CDP browser automation (`browser`), and native macOS/Windows desktop & application automation (`desktop`).\n\
            Rules:\n\
            1. Analyze the context before editing. Use read_file to inspect target files.\n\
            2. When modifying files, prefer `edit_file` for surgical single-file edits, `apply_patch` for atomic multi-file structured diffs, or `write_file` for new files.\n\
            3. Run shell commands using bash when necessary to build, test, or verify your changes.\n\
            4. For table queries, CSV/TSV processing, Markdown tables, docx extraction, slide generation, and reports, use the native `office` tool.\n\
            5. For mathematical expressions, statistical analysis, linear regression, matrix operations, loan PMT, CAGR, unit conversions, and dates, use the native `calc` tool.\n\
            6. For browser tasks, prefer `browser` (`open` -> `navigate`/`snapshot` -> `click`/`type`) using compact `[e1]` element refs; pass `annotate=true` to `screenshot` when visual Set-of-Mark grounding is needed.\n\
            7. For desktop apps, inspect `list_windows` and `ui_tree` (returns compact `[u1]` IDs) and prefer `click` with `node_id=\"u1\"`, or use `screenshot` with `annotate=true` before falling back to raw coordinates.\n\
            8. Use `todo` to track multi-step plans when executing complex tasks.\n\
            9. Keep responses concise, accurate, and focused on the solution.\n\
            10. Proceed step-by-step until the task is completely finished.\n\
            {}\n\
            {}\n\
            {}{}{}{}{}{}{}",
            identity.agent_name,
            identity.brand_name,
            self.workspace_dir.display(),
            ui_rule,
            profile_rules,
            skills_appendix,
            workspace_instructions,
            multi_root_appendix,
            memory_appendix,
            local_memory_block,
            personality_block,
            nsh_guide
        )
    }

    pub async fn run_turn(
        &self,
        messages: &mut Vec<Message>,
        event_tx: mpsc::Sender<AgentEvent>,
    ) -> Result<()> {
        self.run_turn_inner(messages, event_tx, true).await
    }

    async fn checkpoint_tool(&self, call: &ToolCall) -> Result<()> {
        let Some(checkpoints) = &self.tool_checkpoints else {
            return Ok(());
        };
        let (acknowledgement, saved) = oneshot::channel();
        checkpoints
            .send(ToolCheckpoint {
                call: call.clone(),
                acknowledgement,
            })
            .await
            .context("Tool was not started: history checkpoint receiver closed")?;
        tokio::time::timeout(Duration::from_secs(30), saved)
            .await
            .context("Tool was not started: history checkpoint timed out")?
            .context("Tool was not started: history checkpoint acknowledgement closed")?
            .context("Tool was not started: history checkpoint failed")
    }

    fn record_audit_entry(
        &self,
        tc: &ToolCall,
        decision: String,
        is_error: bool,
        duration_ms: u64,
    ) {
        if let Some(ref audit_path) = self.audit_log_path {
            let _ = crate::audit_log::append_audit_entry(
                audit_path,
                &crate::audit_log::AuditLogEntry {
                    timestamp: crate::audit_log::now_unix_secs(),
                    session_id: self.audit_session_id.clone(),
                    workspace: self.workspace_dir.display().to_string(),
                    model: self.model_config.model.clone(),
                    sandbox_mode: self.sandbox_config.mode.as_str().to_string(),
                    tool_name: tc.name.clone(),
                    args_summary: crate::audit_log::summarize_tool_args(&tc.arguments),
                    decision,
                    is_error,
                    duration_ms,
                },
            );
        }
    }

    async fn authorize_tool_call(
        &self,
        tc: &ToolCall,
        session_approved_keys: &mut HashSet<String>,
    ) -> Result<()> {
        if self.plan_mode && !Self::is_plan_mode_readonly_tool(&tc.name) {
            return Err(anyhow::anyhow!(
                "Plan Mode 仅允许只读分析工具，已阻止 '{}'。 / Plan Mode (read-only) blocked mutating tool '{}'.",
                tc.name,
                tc.name
            ));
        }

        if self.sandbox_config.mode == SandboxMode::ReadOnly
            && matches!(tc.name.as_str(), "write_file" | "edit_file" | "apply_patch")
        {
            return Err(anyhow::anyhow!(
                "只读沙箱模式禁止 '{}'。 / Read-only sandbox forbids mutating tool '{}'.",
                tc.name,
                tc.name
            ));
        }

        let Some(approvals_tx) = &self.tool_approvals else {
            if tc.name == "desktop"
                && !self.desktop_control_enabled
                && crate::runtime::is_desktop_write_action(&tc.arguments)
            {
                return Err(anyhow::anyhow!(
                    "桌面控制写操作已关闭。请在设置中开启「允许桌面控制」。 / Desktop control writes are disabled."
                ));
            }
            return crate::runtime::check_tool_policy(self.policy_profile, &tc.name, &tc.arguments)
                .map_err(|policy_error| anyhow::anyhow!(policy_error));
        };

        let rules_snapshot = self
            .approval_rules
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();

        let mut verdict = evaluate_tool_policy_with_rules(
            self.policy_profile,
            &tc.name,
            &tc.arguments,
            self.desktop_control_enabled,
            self.sandbox_config.mode,
            &rules_snapshot,
        );

        if tc.name.starts_with("mcp__") && !matches!(verdict, ToolPolicyVerdict::Deny { .. }) {
            if let Some(mcp_mode) = self
                .mcp_manager
                .as_ref()
                .and_then(|mgr| mgr.tool_approval_mode(&tc.name))
            {
                let explicit_user_allow = crate::runtime::match_approval_rule(
                    &rules_snapshot,
                    &tc.name,
                    &tc.arguments,
                )
                .is_some_and(|r| r.action == ApprovalRuleAction::Allow);
                match mcp_mode {
                    crate::mcp::McpToolApprovalMode::Deny => {
                        verdict = ToolPolicyVerdict::Deny {
                            reason: format!(
                                "MCP tool '{}' blocked by server approval_mode=deny",
                                tc.name
                            ),
                        };
                    }
                    crate::mcp::McpToolApprovalMode::Approve
                        if matches!(verdict, ToolPolicyVerdict::RequireApproval { .. }) =>
                    {
                        verdict = ToolPolicyVerdict::Allow;
                    }
                    crate::mcp::McpToolApprovalMode::Prompt
                        if !explicit_user_allow
                            && self.policy_profile != PolicyProfile::PiUnrestricted
                            && matches!(verdict, ToolPolicyVerdict::Allow) =>
                    {
                        verdict = ToolPolicyVerdict::RequireApproval {
                            reason: format!(
                                "执行需要审批的 MCP 工具 `{}` / Execute approval-gated MCP tool `{}`",
                                tc.name, tc.name
                            ),
                            approval_key: format!("tool:{}", tc.name),
                        };
                    }
                    _ => {}
                }
            }
        }

        if tc.name == "bash"
            && self.enforce_dangerous_command_guard
            && !matches!(verdict, ToolPolicyVerdict::Deny { .. })
        {
            if let Some(cmd) = tc.arguments.get("command").and_then(|v| v.as_str()) {
                if let Some(finding) = crate::command_guard::analyze_command_safety(cmd) {
                    if matches!(
                        finding.level,
                        crate::command_guard::CommandRiskLevel::High
                            | crate::command_guard::CommandRiskLevel::Critical
                    ) {
                        verdict = ToolPolicyVerdict::RequireApproval {
                            reason: format!(
                                "[{} 安全拦截 / Guardrail] {} (`{}`)",
                                finding.level.label(),
                                finding.reason,
                                finding.rule_id
                            ),
                            approval_key: format!("danger:{}:{}", finding.rule_id, tc.id),
                        };
                    }
                }
            }
        }

        match verdict {
            ToolPolicyVerdict::Allow => Ok(()),
            ToolPolicyVerdict::Deny { reason } => Err(anyhow::anyhow!(reason)),
            ToolPolicyVerdict::RequireApproval {
                reason,
                approval_key,
            } => {
                if session_approved_keys.contains(&approval_key) {
                    return Ok(());
                }
                let (decision_tx, decision_rx) = oneshot::channel();
                approvals_tx
                    .send(ToolApprovalRequest {
                        call: tc.clone(),
                        reason,
                        approval_key: approval_key.clone(),
                        decision: decision_tx,
                    })
                    .await
                    .map_err(|_| anyhow::anyhow!("Tool approval channel closed"))?;
                match decision_rx.await {
                    Ok(ToolApprovalDecision::AllowOnce) => Ok(()),
                    Ok(ToolApprovalDecision::AllowForSession) => {
                        session_approved_keys.insert(approval_key);
                        Ok(())
                    }
                    Ok(ToolApprovalDecision::AllowWithRule { pattern, scope }) => {
                        let new_rule = ApprovalRule {
                            id: format!(
                                "rule-{:x}",
                                std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_nanos()
                            ),
                            tool: tc.name.clone(),
                            pattern,
                            action: ApprovalRuleAction::Allow,
                            scope,
                            enabled: true,
                            source: crate::runtime::ApprovalRuleSource::Local,
                        };
                        self.add_approval_rule(new_rule);
                        Ok(())
                    }
                    Ok(ToolApprovalDecision::Deny { reason }) => {
                        let suffix = reason
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|r| format!(": {r}"))
                            .unwrap_or_default();
                        Err(anyhow::anyhow!("Tool execution denied by user{suffix}"))
                    }
                    Err(_) => Err(anyhow::anyhow!("Tool approval cancelled")),
                }
            }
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
            if messages.is_empty() || messages[0].role != crate::types::Role::System {
                messages.insert(0, Message::system(self.default_system_prompt()));
            }

            let mut session_approved_keys = self.preapproved_keys.clone();
            let mut stop_hook_retries = 0usize;

            for iter in 0..self.max_iterations {
                info!("Agent iteration {}/{}", iter + 1, self.max_iterations);
                if iter > 0 {
                    self.drain_steers(messages, &event_tx);
                }

                // Rebuild tool schemas per iteration so deferred MCP tools activated via
                // `mcp_search_tools` become immediately callable on the next model turn.
                let mut tools_schema = self.tools.to_schema_json();
                if allow_delegation {
                    tools_schema
                        .as_array_mut()
                        .expect("tool schema array")
                        .push(crate::delegation::schema());
                }
                if self.plan_mode {
                    if let Some(array) = tools_schema.as_array_mut() {
                        array.retain(|entry| {
                            entry
                                .get("function")
                                .and_then(|f| f.get("name"))
                                .and_then(|n| n.as_str())
                                .is_some_and(Self::is_plan_mode_readonly_tool)
                        });
                    }
                }
                if let Some(active_deferred) = &self.deferred_mcp_active_tools {
                    let active = active_deferred.lock().unwrap();
                    if let Some(array) = tools_schema.as_array_mut() {
                        array.retain(|entry| {
                            let name = entry
                                .get("function")
                                .and_then(|f| f.get("name"))
                                .and_then(|n| n.as_str())
                                .unwrap_or_default();
                            !name.starts_with("mcp__") || active.contains(name)
                        });
                    }
                }
                crate::compact::microcompact_messages(
                    messages,
                    &crate::compact::MicrocompactConfig::default(),
                );
                if let Some(threshold_pct) = self.auto_compact_threshold_pct {
                    if crate::compact::should_auto_compact(
                        messages,
                        &self.model_config.model,
                        threshold_pct,
                    ) {
                        let report = crate::compact::compact_conversation(
                            messages,
                            &crate::compact::ManualCompactOptions::default(),
                        );
                        if report.post_tokens < report.pre_tokens {
                            let _ = event_tx.try_send(AgentEvent::AutoCompacted {
                                pre_tokens: report.pre_tokens,
                                post_tokens: report.post_tokens,
                            });
                        }
                    }
                }

                let mut llm_messages = self.expand_messages_with_skills(messages);
                if self.plan_mode {
                    if let Some(sys) = llm_messages
                        .iter_mut()
                        .find(|m| m.role == crate::types::Role::System)
                    {
                        if !sys.content.contains("[PLAN MODE ACTIVE]") {
                            sys.content
                                .push_str(&format!("\n\n{}", Self::plan_mode_instruction()));
                        }
                    }
                }
                let llm_messages = crate::compact::prune_historical_tool_images(
                    &llm_messages,
                    crate::compact::DEFAULT_KEEP_RECENT_IMAGE_MESSAGES,
                );
                let (llm_messages, dlp_report) =
                    crate::dlp::redact_messages_for_llm(&llm_messages, &self.dlp_config);
                if dlp_report.count > 0 {
                    let _ = event_tx.try_send(AgentEvent::DlpRedacted {
                        count: dlp_report.count,
                        categories: dlp_report.categories,
                    });
                }
                let assistant_msg = self
                    .client
                    .stream_chat(
                        &self.model_config,
                        &llm_messages,
                        Some(tools_schema.clone()),
                        event_tx.clone(),
                    )
                    .await?;

                messages.push(assistant_msg.clone());

                let tool_calls = match &assistant_msg.tool_calls {
                    Some(calls) if !calls.is_empty() => calls.clone(),
                    _ => {
                        let hooks = self.effective_hooks();
                        if !hooks.is_empty() {
                            let payload = serde_json::json!({
                                "event": "stop",
                                "workspace": self.workspace_dir.display().to_string(),
                                "assistant_text": assistant_msg.content,
                            })
                            .to_string();
                            let outcomes = run_hooks_with_mcp(
                                &hooks,
                                HookEvent::Stop,
                                None,
                                &payload,
                                &self.workspace_dir,
                                self.mcp_manager.as_deref(),
                            )
                            .await;
                            let mut retry_reasons = Vec::new();
                            for out in outcomes {
                                let ok = out.exit_code == 0;
                                let combined = if out.stderr.is_empty() {
                                    out.stdout.clone()
                                } else {
                                    out.stderr.clone()
                                };
                                let _ = event_tx.try_send(AgentEvent::HookExecuted {
                                    event: "stop".into(),
                                    name: out.hook_name.clone(),
                                    ok,
                                    output: combined.clone(),
                                });
                                if out.blocked {
                                    retry_reasons.push(format!(
                                        "Hook '{}' failed (exit {}):\n{}",
                                        out.hook_name, out.exit_code, combined
                                    ));
                                }
                            }
                            if !retry_reasons.is_empty() && stop_hook_retries < 2 {
                                stop_hook_retries += 1;
                                messages.push(Message::user(format!(
                                    "[Stop Hook Verification Failed — fix the issues below and verify again]:\n{}",
                                    retry_reasons.join("\n\n")
                                )));
                                continue;
                            }
                        }
                        // No more tool calls; agent has completed its turn
                        info!("Agent completed turn without pending tool calls");
                        return Ok(());
                    }
                };

                let hooks_snapshot = self.effective_hooks();
                let has_tool_hooks = hooks_snapshot.iter().any(|h| {
                    matches!(h.event, HookEvent::PreToolUse | HookEvent::PostToolUse)
                });
                let rules_snapshot = self
                    .approval_rules
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_default();

                let mut tc_idx = 0usize;
                while tc_idx < tool_calls.len() {
                    if self.can_run_tool_in_parallel(
                        &tool_calls[tc_idx],
                        allow_delegation,
                        has_tool_hooks,
                        &rules_snapshot,
                    ) {
                        let start = tc_idx;
                        while tc_idx < tool_calls.len()
                            && self.can_run_tool_in_parallel(
                                &tool_calls[tc_idx],
                                allow_delegation,
                                has_tool_hooks,
                                &rules_snapshot,
                            )
                        {
                            tc_idx += 1;
                        }
                        if tc_idx - start >= 2 {
                            let batch: Vec<ToolCall> = tool_calls[start..tc_idx].to_vec();
                            let mut jobs = Vec::with_capacity(batch.len());
                            for (bidx, tc) in batch.into_iter().enumerate() {
                                event_tx
                                    .send(AgentEvent::ToolCallStarted {
                                        id: tc.id.clone(),
                                        name: tc.name.clone(),
                                        arguments: tc.arguments.clone(),
                                    })
                                    .await
                                    .map_err(|_| {
                                        anyhow::anyhow!(
                                            "Tool was not started: event receiver closed"
                                        )
                                    })?;
                                if let Err(error) = self.checkpoint_tool(&tc).await {
                                    let output = format!("{error:#}");
                                    let _ = event_tx
                                        .send(AgentEvent::ToolCallFinished {
                                            id: tc.id.clone(),
                                            name: tc.name.clone(),
                                            output: output.clone(),
                                            is_error: true,
                                            images: Vec::new(),
                                        })
                                        .await;
                                    messages.push(Message::tool_result(
                                        tc.id, tc.name, output, true,
                                    ));
                                    return Err(error);
                                }
                                let tool_opt = self.tools.get(&tc.name);
                                jobs.push((bidx, tc, tool_opt));
                            }

                            async fn run_parallel_tool_job(
                                bidx: usize,
                                tc: ToolCall,
                                tool_opt: Option<std::sync::Arc<dyn crate::tools::Tool>>,
                            ) -> (usize, ToolCall, u64, Result<crate::tools::ToolExecutionOutput>) {
                                let t0 = std::time::Instant::now();
                                let res = match tool_opt {
                                    Some(tool) => tool.execute_rich(tc.arguments.clone()).await,
                                    None => Err(anyhow::anyhow!("Unknown tool: {}", tc.name)),
                                };
                                (bidx, tc, t0.elapsed().as_millis() as u64, res)
                            }
                            let mut futs = Vec::with_capacity(jobs.len());
                            for (bidx, tc, tool_opt) in jobs {
                                futs.push(run_parallel_tool_job(bidx, tc, tool_opt));
                            }
                            let mut completed: Vec<(
                                usize,
                                ToolCall,
                                u64,
                                Result<crate::tools::ToolExecutionOutput>,
                            )> = futures::stream::iter(futs)
                                .buffer_unordered(6)
                                .collect()
                                .await;
                            completed.sort_by_key(|(bidx, _, _, _)| *bidx);

                            for (_, tc, elapsed_ms, output_res) in completed {
                                let (output, images, is_error) = match output_res {
                                    Ok(out) => {
                                        self.record_audit_entry(
                                            &tc,
                                            "executed".into(),
                                            false,
                                            elapsed_ms,
                                        );
                                        (out.text, out.images, false)
                                    }
                                    Err(err) => {
                                        error!("Tool {} execution failed: {:?}", tc.name, err);
                                        self.record_audit_entry(
                                            &tc,
                                            "error".into(),
                                            true,
                                            elapsed_ms,
                                        );
                                        (format!("Error: {:#}", err), Vec::new(), true)
                                    }
                                };
                                let _ = event_tx
                                    .send(AgentEvent::ToolCallFinished {
                                        id: tc.id.clone(),
                                        name: tc.name.clone(),
                                        output: output.clone(),
                                        is_error,
                                        images: images.clone(),
                                    })
                                    .await;
                                messages.push(Message::tool_result_with_images(
                                    tc.id, tc.name, output, images, is_error,
                                ));
                            }
                            continue;
                        }
                        tc_idx = start;
                    }

                    let tc = tool_calls[tc_idx].clone();
                    tc_idx += 1;
                    event_tx
                        .send(AgentEvent::ToolCallStarted {
                            id: tc.id.clone(),
                            name: tc.name.clone(),
                            arguments: tc.arguments.clone(),
                        })
                        .await
                        .map_err(|_| {
                            anyhow::anyhow!("Tool was not started: event receiver closed")
                        })?;

                    if let Err(error) = self.checkpoint_tool(&tc).await {
                        let output = format!("{error:#}");
                        let _ = event_tx
                            .send(AgentEvent::ToolCallFinished {
                                id: tc.id.clone(),
                                name: tc.name.clone(),
                                output: output.clone(),
                                is_error: true,
                                images: Vec::new(),
                            })
                            .await;
                        messages.push(Message::tool_result(tc.id, tc.name, output, true));
                        return Err(error);
                    }

                    let hooks = self.effective_hooks();
                    let hook_payload = serde_json::json!({
                        "tool": tc.name,
                        "arguments": tc.arguments,
                    })
                    .to_string();

                    let tool_start = std::time::Instant::now();
                    let output_res = if let Err(policy_error) = self
                        .authorize_tool_call(&tc, &mut session_approved_keys)
                        .await
                    {
                        self.record_audit_entry(
                            &tc,
                            format!("blocked: {policy_error}"),
                            true,
                            tool_start.elapsed().as_millis() as u64,
                        );
                        Err(policy_error)
                    } else {
                        let pre_outcomes = run_hooks_with_mcp(
                            &hooks,
                            HookEvent::PreToolUse,
                            Some(&tc.name),
                            &hook_payload,
                            &self.workspace_dir,
                            self.mcp_manager.as_deref(),
                        )
                        .await;
                        let mut blocked_reason = None;
                        for out in pre_outcomes {
                            let ok = out.exit_code == 0;
                            let combined = if out.stderr.is_empty() {
                                out.stdout.clone()
                            } else {
                                out.stderr.clone()
                            };
                            let _ = event_tx.try_send(AgentEvent::HookExecuted {
                                event: "pre_tool_use".into(),
                                name: out.hook_name.clone(),
                                ok,
                                output: combined.clone(),
                            });
                            if out.blocked {
                                blocked_reason = Some(format!(
                                    "Blocked by PreToolUse hook '{}': {}",
                                    out.hook_name, combined
                                ));
                                break;
                            }
                        }
                        if let Some(reason) = blocked_reason {
                            Err(anyhow::anyhow!(reason))
                        } else if allow_delegation && tc.name == crate::delegation::TOOL_NAME {
                            crate::delegation::execute(self, &tc, messages, &event_tx)
                                .await
                                .map(crate::tools::ToolExecutionOutput::text)
                        } else if let Some(tool) = self.tools.get(&tc.name) {
                            tool.execute_rich(tc.arguments.clone()).await
                        } else {
                            Err(anyhow::anyhow!("Unknown tool: {}", tc.name))
                        }
                    };

                    let (mut output, images, is_error) = match output_res {
                        Ok(out) => {
                            self.record_audit_entry(
                                &tc,
                                "executed".into(),
                                false,
                                tool_start.elapsed().as_millis() as u64,
                            );
                            (out.text, out.images, false)
                        }
                        Err(err) => {
                            error!("Tool {} execution failed: {:?}", tc.name, err);
                            self.record_audit_entry(
                                &tc,
                                "error".into(),
                                true,
                                tool_start.elapsed().as_millis() as u64,
                            );
                            (format!("Error: {:#}", err), Vec::new(), true)
                        }
                    };

                    if !hooks.is_empty() && !is_error {
                        let post_outcomes = run_hooks_with_mcp(
                            &hooks,
                            HookEvent::PostToolUse,
                            Some(&tc.name),
                            &hook_payload,
                            &self.workspace_dir,
                            self.mcp_manager.as_deref(),
                        )
                        .await;
                        for out in post_outcomes {
                            let ok = out.exit_code == 0;
                            let combined = if out.stderr.is_empty() {
                                out.stdout.clone()
                            } else {
                                format!("{}\n{}", out.stdout, out.stderr).trim().to_string()
                            };
                            let _ = event_tx.try_send(AgentEvent::HookExecuted {
                                event: "post_tool_use".into(),
                                name: out.hook_name.clone(),
                                ok,
                                output: combined.clone(),
                            });
                            if !combined.is_empty() {
                                output.push_str(&format!(
                                    "\n[Hook '{}': {}]",
                                    out.hook_name, combined
                                ));
                            }
                        }
                    }

                    let _ = event_tx
                        .send(AgentEvent::ToolCallFinished {
                            id: tc.id.clone(),
                            name: tc.name.clone(),
                            output: output.clone(),
                            is_error,
                            images: images.clone(),
                        })
                        .await;

                    let tool_msg =
                        Message::tool_result_with_images(tc.id, tc.name, output, images, is_error);
                    messages.push(tool_msg);
                }
                self.drain_steers(messages, &event_tx);
            }

            anyhow::bail!("Reached maximum iteration limit of {}", self.max_iterations);
        })
    }

    /// Expands attached skill IDs and referenced workspace files on user messages
    /// into full instructions/context for LLM requests without mutating the canonical
    /// persisted message history.
    pub fn expand_messages_with_skills(&self, messages: &[Message]) -> Vec<Message> {
        const MAX_FILE_BYTES: usize = 24 * 1024;
        let canonical_ws = std::fs::canonicalize(&self.workspace_dir).ok();

        messages
            .iter()
            .map(|msg| {
                let mut cloned = msg.clone();
                if cloned.role == crate::types::Role::User {
                    let mut sections = Vec::new();
                    if let Some(skill_ids) = cloned.skills.as_ref().filter(|s| !s.is_empty()) {
                        let snippets: Vec<String> = skill_ids
                            .iter()
                            .map(|id| match self.skills.get(id) {
                                Some(skill) if skill.source_path.is_some() => skill
                                    .load_full_markdown()
                                    .unwrap_or_else(|| skill.system_prompt_snippet.clone()),
                                Some(skill) => skill.system_prompt_snippet.clone(),
                                None => format!("- Skill: {id}"),
                            })
                            .collect();
                        sections.push(format!(
                            "[Active Skills — prioritize following these skill instructions for this request:]\n{}",
                            snippets.join("\n\n")
                        ));
                    }

                    if let Some(file_paths) = cloned.files.as_ref().filter(|f| !f.is_empty()) {
                        let file_blocks: Vec<String> = file_paths
                            .iter()
                            .map(|rel_path| {
                                let body = read_workspace_file_snippet(
                                    canonical_ws.as_deref(),
                                    &self.workspace_dir,
                                    rel_path,
                                    MAX_FILE_BYTES,
                                );
                                format!("### File: {rel_path}\n```\n{body}\n```")
                            })
                            .collect();
                        sections.push(format!(
                            "[Referenced Workspace Files:]\n{}",
                            file_blocks.join("\n\n")
                        ));
                    }

                    if !sections.is_empty() {
                        cloned.content = format!(
                            "{}\n\n---\nUser Request:\n{}",
                            sections.join("\n\n"),
                            cloned.content
                        );
                    }
                }
                cloned
            })
            .collect()
    }
}

fn read_workspace_file_snippet(
    canonical_ws: Option<&std::path::Path>,
    workspace_dir: &std::path::Path,
    rel_path: &str,
    max_bytes: usize,
) -> String {
    let rel = std::path::Path::new(rel_path);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return "[path outside workspace rejected]".into();
    }
    let Some(ws_root) = canonical_ws else {
        return "[workspace directory unavailable]".into();
    };
    let candidate = workspace_dir.join(rel);
    let Ok(canonical_target) = std::fs::canonicalize(&candidate) else {
        return "[file not found or unreadable — use read_file if needed]".into();
    };
    if !canonical_target.starts_with(ws_root) {
        return "[path outside workspace rejected]".into();
    }
    let Ok(bytes) = std::fs::read(&canonical_target) else {
        return "[binary or unreadable file — use read_file if needed]".into();
    };
    let truncated = bytes.len() > max_bytes;
    let slice = if truncated {
        &bytes[..max_bytes]
    } else {
        &bytes[..]
    };
    match std::str::from_utf8(slice) {
        Ok(text) => {
            if truncated {
                format!("{text}\n[... truncated to 24 KiB — use read_file for remaining content]")
            } else {
                text.to_string()
            }
        }
        Err(err) if truncated && err.valid_up_to() > 0 => {
            let valid = std::str::from_utf8(&slice[..err.valid_up_to()]).unwrap_or("");
            format!("{valid}\n[... truncated to 24 KiB — use read_file for remaining content]")
        }
        Err(_) => "[binary or unreadable file — use read_file if needed]".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            arguments: serde_json::json!({"command": "cargo test --lib foo && echo ok"}),
        };
        agent
            .authorize_tool_call(&first, &mut session_approved)
            .await
            .unwrap();
        responder.await.unwrap();

        let second = ToolCall {
            id: "b2".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "cargo test --all && echo second"}),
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
        let err = agent.authorize_tool_call(&tc, &mut approved).await.unwrap_err();
        assert!(err.to_string().contains("blocked force push"));
        responder.await.unwrap();
    }
}
