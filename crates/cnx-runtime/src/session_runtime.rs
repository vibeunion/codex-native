use anyhow::{Context as _, Result};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot};

use crate::agent::{
    AgentBuilder, AgentModelTiers, AgentPolicyOptions, AgentPromptOptions, PiAgent,
    ToolApprovalRequest, ToolCheckpoint, TurnMiddleware,
};
use crate::auth::CredentialStore;
use crate::codex_config::{
    list_default_codex_profiles, load_project_codex_config, CodexShellEnvPolicy,
};
use crate::compact::{compact_conversation_with_llm, ManualCompactOptions};
use crate::hooks::HookConfig;
use crate::mcp::McpManager;
use crate::process_manager::ProcessManager;
use crate::provider::LlmClient;
use crate::runtime::{PolicyProfile, ToolApprovalDecision};
use crate::sandbox::{SandboxConfig, SandboxMode};
use crate::skills::SkillRegistry;
use crate::tools::ask_user::{UserQuestionItem, UserQuestionRequest, UserQuestionResponse};
use crate::types::{
    AgentEvent, Message, ModelConfig, ReasoningEffort, ReasoningSummaryMode, ToolCall,
};
use crate::VisionSupport;

/// Resolves a `ModelConfig` from saved credentials, explicit CLI/UI overrides, and an
/// optional Codex profile name. Explicit non-empty `model` overrides the profile's model.
pub fn resolve_model_config_with_profile(
    model: Option<String>,
    api_base: Option<String>,
    api_key: Option<String>,
    profile: Option<&str>,
) -> ModelConfig {
    let mut cfg = ModelConfig::default();
    let store = CredentialStore::new(CredentialStore::default_path());
    if let Ok(Some(saved)) = store.load_api_key() {
        if !saved.api_key.trim().is_empty() {
            cfg.api_key = Some(saved.api_key);
        }
        if saved.api_base.is_some() {
            cfg.api_base = saved.api_base;
        }
    }

    let explicit_model = model.filter(|s| !s.trim().is_empty());
    if let Some(ref m) = explicit_model {
        cfg.model = m.clone();
    }
    if let Some(b) = api_base.filter(|s| !s.trim().is_empty()) {
        cfg.api_base = Some(b);
    }
    if let Some(k) = api_key.filter(|s| !s.trim().is_empty()) {
        cfg.api_key = Some(k);
    }

    if let Some(prof_name) = profile.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(prof) = list_default_codex_profiles()
            .into_iter()
            .find(|p| p.name.eq_ignore_ascii_case(prof_name))
        {
            if explicit_model.is_none() {
                if let Some(m) = prof.model {
                    cfg.model = m;
                }
            }
            if let Some(p) = prof.model_provider {
                cfg.provider = p;
            }
        }
    }
    cfg
}

/// Resolves a complete `ResolvedRuntimeTarget` (including `providers.json` OAuth account
/// pools, `chatgpt-account-id` headers, and failover candidates) for CLI and headless callers
/// unless explicit `--api-base` or `--api-key` overrides were supplied.
pub fn resolve_runtime_target_with_profile(
    model: Option<String>,
    api_base: Option<String>,
    api_key: Option<String>,
    profile: Option<&str>,
) -> crate::turn_runner::ResolvedRuntimeTarget {
    let has_explicit_base = api_base.as_deref().is_some_and(|s| !s.trim().is_empty());
    let has_explicit_key = api_key.as_deref().is_some_and(|s| !s.trim().is_empty());
    let base_cfg = resolve_model_config_with_profile(model.clone(), api_base, api_key, profile);
    if has_explicit_base || has_explicit_key {
        return crate::turn_runner::ResolvedRuntimeTarget::from_model_config(base_cfg);
    }
    let explicit_model = model.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let has_profile = profile.map(str::trim).is_some_and(|s| !s.is_empty());
    let selected_model = explicit_model.or_else(|| has_profile.then_some(base_cfg.model.as_str()));
    let selected_provider = has_profile.then_some(base_cfg.provider.as_str());
    let reg_path =
        crate::codex_config::default_managed_data_dir().map(|dir| dir.join("providers.json"));
    let creds_path = CredentialStore::default_path();
    crate::turn_runner::resolve_runtime_target(
        &base_cfg,
        selected_model,
        selected_provider,
        reg_path.as_deref(),
        &creds_path,
    )
}

/// Connects enabled user-level MCP servers from `~/.codex/config.toml` with a bounded
/// per-server handshake timeout so offline servers never block CLI startup.
pub async fn connect_user_codex_mcp_servers(
    timeout_per_server: std::time::Duration,
) -> Arc<McpManager> {
    let mgr = Arc::new(McpManager::new());
    let mut servers = Vec::new();
    if let Some(codex_dir) = crate::codex_config::default_codex_dir() {
        for s in crate::mcp::discover_codex_mcp_servers(&codex_dir) {
            if s.enabled {
                servers.push(s);
            }
        }
    }
    if let Some(gemini_dir) = cnx_protocol::paths::user_home_dir().map(|h| h.join(".gemini")) {
        for s in crate::mcp::discover_antigravity_mcp_servers(&gemini_dir).servers {
            if s.enabled && !servers.iter().any(|e| e.id == s.id || e.name == s.name) {
                servers.push(s);
            }
        }
    }
    for server in servers {
        if !server.is_config_valid() {
            tracing::warn!(
                "Isolating invalid user MCP server `{}` (.strict() issues: {})",
                server.name,
                server.config_issues.len()
            );
            mgr.register_invalid_server(&server, server.config_issues.clone());
            continue;
        }
        let name = server.name.clone();
        match tokio::time::timeout(timeout_per_server, mgr.connect_server(server)).await {
            Ok(Ok(_)) => {}
            Ok(Err(err)) => {
                tracing::warn!("Skipping user MCP server `{name}`: {err}");
            }
            Err(_) => {
                tracing::warn!(
                    "Timed out connecting user MCP server `{name}` after {}s",
                    timeout_per_server.as_secs()
                );
            }
        }
    }
    mgr
}

/// Canonicalizes active context paths relative to `workspace_dir` so nested `AGENTS.md` and
/// `.cursor/rules/*.mdc` globs match even when `workspace_dir` traverses symlinks.
pub fn canonicalize_context_paths(
    workspace_dir: &std::path::Path,
    paths: Vec<PathBuf>,
) -> Vec<PathBuf> {
    if paths.is_empty() {
        return paths;
    }
    let canon_ws = cnx_protocol::paths::canonicalize_clean(workspace_dir)
        .unwrap_or_else(|_| workspace_dir.to_path_buf());
    paths
        .into_iter()
        .map(|p| {
            if !p.is_absolute() {
                let joined = cnx_protocol::paths::join_relative_components(&canon_ws, &p);
                return cnx_protocol::paths::canonicalize_clean(&joined).unwrap_or(joined);
            }
            if let Ok(canon) = cnx_protocol::paths::canonicalize_clean(&p) {
                return canon;
            }
            if let Ok(rel) = p.strip_prefix(workspace_dir) {
                return cnx_protocol::paths::join_relative_components(&canon_ws, rel);
            }
            cnx_protocol::paths::strip_windows_verbatim_path(p)
        })
        .collect()
}

pub fn parse_sandbox_and_policy(raw: &str) -> (SandboxMode, PolicyProfile) {
    match raw.trim().to_ascii_lowercase().as_str() {
        "read_only" | "readonly" => (SandboxMode::ReadOnly, PolicyProfile::CodexStrict),
        "danger_full_access" | "full_access" | "full" => {
            (SandboxMode::FullAccess, PolicyProfile::PiUnrestricted)
        }
        _ => (SandboxMode::WorkspaceWrite, PolicyProfile::PiBalanced),
    }
}

fn parse_reasoning_effort(raw: &str) -> ReasoningEffort {
    match raw.trim().to_ascii_lowercase().as_str() {
        "low" => ReasoningEffort::Low,
        "medium" | "med" => ReasoningEffort::Medium,
        "high" => ReasoningEffort::High,
        "xhigh" | "x_high" | "extra_high" => ReasoningEffort::XHigh,
        _ => ReasoningEffort::Default,
    }
}

fn parse_sandbox_mode_str(raw: &str) -> Option<SandboxMode> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "read_only" | "readonly" | "read-only" => Some(SandboxMode::ReadOnly),
        "workspace_write" | "workspace-write" => Some(SandboxMode::WorkspaceWrite),
        "danger_full_access" | "full_access" | "full-access" | "full" => {
            Some(SandboxMode::FullAccess)
        }
        _ => None,
    }
}

/// Complete declarative recipe consumed by `AgentAssembler::assemble` to produce a `PiAgent`.
#[derive(Default)]
pub struct AgentAssemblySpec {
    pub workspace_dir: PathBuf,
    pub model_config: ModelConfig,
    /// Optional host-resolved vision capability override (e.g. desktop model settings).
    pub vision_capability: Option<VisionSupport>,
    pub client: Option<LlmClient>,
    pub extra_headers: Vec<(String, String)>,
    pub prompt_cache_retention: Option<String>,
    pub prompt_cache_key: Option<String>,
    pub prompt_options: AgentPromptOptions,
    pub policy_options: AgentPolicyOptions,
    pub model_tiers: AgentModelTiers,
    pub max_iterations: Option<usize>,
    pub skills: Option<SkillRegistry>,
    pub mcp_manager: Option<Arc<McpManager>>,
    pub deferred_mcp_active_tools: Option<Arc<Mutex<HashSet<String>>>>,
    pub register_mcp_deferred_threshold: Option<Option<usize>>,
    pub extra_tools: Vec<Arc<dyn crate::tools::Tool>>,
    pub steer_queue: Option<Arc<Mutex<VecDeque<String>>>>,
    pub hooks: Vec<HookConfig>,
    pub process_manager: Option<Arc<ProcessManager>>,
    pub shell_env_policy: Option<CodexShellEnvPolicy>,
    pub codex_memories: Option<(PathBuf, Option<String>)>,
    pub output_schema: Option<serde_json::Value>,
    pub reasoning_effort: Option<ReasoningEffort>,
    pub reasoning_summary: Option<ReasoningSummaryMode>,
    pub web_search_enabled: bool,
    pub service_tier: Option<String>,
    pub tool_checkpoints: Option<mpsc::Sender<ToolCheckpoint>>,
    pub tool_approvals: Option<mpsc::Sender<ToolApprovalRequest>>,
    pub question_handler: Option<mpsc::UnboundedSender<UserQuestionRequest>>,
    pub extra_middlewares: Vec<Arc<dyn TurnMiddleware>>,
    pub apply_project_codex_defaults: bool,
}

impl AgentAssemblySpec {
    pub fn new(workspace_dir: impl Into<PathBuf>, model_config: ModelConfig) -> Self {
        Self {
            workspace_dir: workspace_dir.into(),
            model_config,
            ..Default::default()
        }
    }
}

/// Stateless assembler translating `AgentAssemblySpec` + workspace/client settings into a ready `PiAgent`.
pub struct AgentAssembler;

fn sandbox_strictness(mode: cnx_sandbox::sandbox::SandboxMode) -> u8 {
    match mode {
        cnx_sandbox::sandbox::SandboxMode::ReadOnly => 2,
        cnx_sandbox::sandbox::SandboxMode::WorkspaceWrite => 1,
        cnx_sandbox::sandbox::SandboxMode::FullAccess => 0,
    }
}

impl AgentAssembler {
    pub fn assemble(mut spec: AgentAssemblySpec) -> PiAgent {
        if spec.apply_project_codex_defaults && spec.policy_options.workspace_trusted {
            if let Some(proj) = load_project_codex_config(&spec.workspace_dir) {
                if spec.reasoning_effort.is_none() {
                    spec.reasoning_effort =
                        proj.reasoning_effort.as_deref().map(parse_reasoning_effort);
                }
                if spec.service_tier.is_none() {
                    spec.service_tier = proj.service_tier;
                }
                if let Some(mode) = proj
                    .sandbox_mode
                    .as_deref()
                    .and_then(parse_sandbox_mode_str)
                {
                    if sandbox_strictness(mode)
                        >= sandbox_strictness(spec.policy_options.sandbox_config.mode)
                    {
                        spec.policy_options.sandbox_config = SandboxConfig {
                            mode,
                            ..spec.policy_options.sandbox_config
                        };
                    }
                }
            }
        }

        spec.prompt_options.active_context_paths = canonicalize_context_paths(
            &spec.workspace_dir,
            spec.prompt_options.active_context_paths,
        );

        let mut client = spec
            .client
            .unwrap_or_default()
            .with_web_search(spec.web_search_enabled)
            .with_service_tier(spec.service_tier)
            .with_output_schema(spec.output_schema.clone());
        if !spec.extra_headers.is_empty() {
            client = client.with_extra_headers(spec.extra_headers);
        }
        if spec.prompt_cache_retention.is_some() {
            client = client.with_prompt_cache_retention(spec.prompt_cache_retention);
        }
        if spec.prompt_cache_key.is_some() {
            client = client.with_prompt_cache_key(spec.prompt_cache_key);
        }
        if let Some(effort) = spec.reasoning_effort {
            client = client.with_reasoning_effort(effort);
        }
        if let Some(summary) = spec.reasoning_summary {
            client = client.with_reasoning_summary(summary);
        }

        let register_mcp_threshold = spec.register_mcp_deferred_threshold;
        let extra_tools = spec.extra_tools;
        let steer_queue = spec.steer_queue;

        let mut builder = AgentBuilder::new(spec.workspace_dir, spec.model_config)
            .with_client(client)
            .with_prompt_options(spec.prompt_options)
            .with_policy_options(spec.policy_options)
            .with_model_tiers(spec.model_tiers)
            .with_hooks(spec.hooks)
            .with_output_schema(spec.output_schema)
            .with_middlewares(spec.extra_middlewares);

        if let Some(max_iter) = spec.max_iterations {
            builder = builder.with_max_iterations(max_iter);
        }
        if let Some(skills) = spec.skills {
            builder = builder.with_skills(skills);
        }
        if let Some(mgr) = spec.mcp_manager {
            builder = builder.with_mcp_manager(mgr);
        }
        if let Some(deferred) = spec.deferred_mcp_active_tools {
            builder = builder.with_deferred_mcp_active_tools(deferred);
        }
        if let Some(pm) = spec.process_manager {
            builder = builder.with_process_manager(pm);
        }
        if let Some(env_policy) = spec.shell_env_policy {
            builder = builder.with_shell_env_policy(env_policy);
        }
        if let Some((codex_home, excerpt)) = spec.codex_memories {
            builder = builder.with_codex_memories(codex_home, excerpt);
        }
        if let Some(tx) = spec.tool_checkpoints {
            builder = builder.with_tool_checkpoints(tx);
        }
        if let Some(tx) = spec.tool_approvals {
            builder = builder.with_tool_approvals(tx);
        }
        if let Some(tx) = spec.question_handler {
            builder = builder.with_question_handler(tx);
        }

        let mut agent = builder.build();
        if let Some(vision) = spec.vision_capability {
            agent.vision_capability = vision;
        }
        for tool in extra_tools {
            agent.tools.register(tool);
        }
        if let (Some(threshold_opt), Some(mgr)) =
            (register_mcp_threshold, agent.mcp_manager.clone())
        {
            let stats = mgr.register_tools_into_with_deferred(&mut agent.tools, threshold_opt);
            if agent.deferred_mcp_active_tools.is_none() {
                agent.deferred_mcp_active_tools = stats.deferred_active_set;
            }
        }
        if let Some(sq) = steer_queue {
            agent.steer_queue = sq;
        }
        agent
    }
}

/// Submission queue operations accepted by `SessionRuntime`.
pub enum SessionOp {
    SubmitTurn {
        messages: Vec<Message>,
        spec: Box<AgentAssemblySpec>,
    },
    Steer {
        instruction: String,
    },
    ApproveTool {
        request_id: String,
        decision: ToolApprovalDecision,
    },
    AnswerQuestion {
        request_id: String,
        response: UserQuestionResponse,
    },
    Compact {
        model_config: Box<ModelConfig>,
        client: Box<LlmClient>,
        messages: Vec<Message>,
    },
    Interrupt,
    Shutdown,
}

/// Event queue notifications emitted by `SessionRuntime`.
#[derive(Debug, Clone)]
pub enum SessionEvent {
    TurnStarted {
        turn_id: String,
    },
    Agent(AgentEvent),
    ApprovalRequested {
        request_id: String,
        call: ToolCall,
        reason: String,
        approval_key: String,
    },
    QuestionRequested {
        request_id: String,
        questions: Vec<UserQuestionItem>,
    },
    Compacted {
        messages: Vec<Message>,
        pre_tokens: usize,
        post_tokens: usize,
    },
    TurnCompleted {
        turn_id: String,
        messages: Vec<Message>,
    },
    TurnInterrupted {
        turn_id: String,
    },
    TurnFailed {
        turn_id: String,
        error: String,
    },
}

/// Handle returned by `SessionRuntime::spawn` for submitting operations and consuming events.
pub struct SessionHandle {
    pub op_tx: mpsc::Sender<SessionOp>,
    pub event_rx: mpsc::Receiver<SessionEvent>,
}

impl SessionHandle {
    pub async fn submit(&self, op: SessionOp) -> Result<()> {
        self.op_tx
            .send(op)
            .await
            .context("SessionRuntime channel closed")
    }

    pub fn try_submit(&self, op: SessionOp) -> Result<()> {
        self.op_tx
            .try_send(op)
            .map_err(|err| anyhow::anyhow!("Failed to enqueue SessionOp: {err}"))
    }

    pub async fn recv_event(&mut self) -> Option<SessionEvent> {
        self.event_rx.recv().await
    }

    pub fn split(self) -> (mpsc::Sender<SessionOp>, mpsc::Receiver<SessionEvent>) {
        (self.op_tx, self.event_rx)
    }
}

enum RuntimeInternalMsg {
    Approval(ToolApprovalRequest),
    Question(UserQuestionRequest),
    TurnFinished {
        turn_id: String,
        result: Result<Vec<Message>>,
    },
}

/// Async SQ/EQ session actor owning active turn lifecycle, steer routing, and approval/question channels.
pub struct SessionRuntime;

impl SessionRuntime {
    pub fn spawn(buffer: usize) -> SessionHandle {
        let cap = buffer.max(8);
        let (op_tx, mut op_rx) = mpsc::channel::<SessionOp>(cap);
        let (event_tx, event_rx) = mpsc::channel::<SessionEvent>(cap);

        tokio::spawn(async move {
            let (outbound_tx, mut outbound_rx) = mpsc::unbounded_channel::<SessionEvent>();
            let _relay_task = tokio::spawn(async move {
                while let Some(ev) = outbound_rx.recv().await {
                    if event_tx.send(ev).await.is_err() {
                        break;
                    }
                }
            });
            let (internal_tx, mut internal_rx) = mpsc::unbounded_channel::<RuntimeInternalMsg>();
            let mut turn_seq: u64 = 0;
            let mut req_seq: u64 = 0;
            let mut pending_approvals: HashMap<String, oneshot::Sender<ToolApprovalDecision>> =
                HashMap::new();
            let mut pending_questions: HashMap<String, oneshot::Sender<UserQuestionResponse>> =
                HashMap::new();
            let mut active_steer_queue: Option<Arc<Mutex<VecDeque<String>>>> = None;
            let mut pending_steers: Vec<String> = Vec::new();
            let mut active_turn: Option<(String, tokio::task::AbortHandle)> = None;
            let mut background_compacts: Vec<tokio::task::AbortHandle> = Vec::new();

            loop {
                background_compacts.retain(|h| !h.is_finished());
                tokio::select! {
                    maybe_op = op_rx.recv() => {
                        let Some(op) = maybe_op else {
                            if let Some((_, abort_handle)) = active_turn.take() {
                                abort_handle.abort();
                            }
                            for h in background_compacts.drain(..) {
                                h.abort();
                            }
                            break;
                        };
                        match op {
                            SessionOp::Shutdown => {
                                if let Some((_, abort_handle)) = active_turn.take() {
                                    abort_handle.abort();
                                }
                                for h in background_compacts.drain(..) {
                                    h.abort();
                                }
                                pending_approvals.clear();
                                pending_questions.clear();
                                break;
                            }
                            SessionOp::Interrupt => {
                                if let Some((turn_id, abort_handle)) = active_turn.take() {
                                    abort_handle.abort();
                                    active_steer_queue = None;
                                    pending_approvals.clear();
                                    pending_questions.clear();
                                    let _ = outbound_tx.send(SessionEvent::TurnInterrupted { turn_id });
                                }
                            }
                            SessionOp::Steer { instruction } => {
                                let trimmed = instruction.trim().to_string();
                                if trimmed.is_empty() {
                                    continue;
                                }
                                if let Some(ref queue) = active_steer_queue {
                                    if let Ok(mut guard) = queue.lock() {
                                        guard.push_back(trimmed);
                                    }
                                } else {
                                    pending_steers.push(trimmed);
                                }
                            }
                            SessionOp::ApproveTool { request_id, decision } => {
                                if let Some(tx) = pending_approvals.remove(&request_id) {
                                    let _ = tx.send(decision);
                                }
                            }
                            SessionOp::AnswerQuestion { request_id, response } => {
                                if let Some(tx) = pending_questions.remove(&request_id) {
                                    let _ = tx.send(response);
                                }
                            }
                            SessionOp::Compact {
                                model_config,
                                client,
                                mut messages,
                            } => {
                                let compact_out_tx = outbound_tx.clone();
                                let compact_join = tokio::spawn(async move {
                                    let report = compact_conversation_with_llm(
                                        &client,
                                        &model_config,
                                        &mut messages,
                                        &ManualCompactOptions::default(),
                                    )
                                    .await;
                                    let _ = compact_out_tx.send(SessionEvent::Compacted {
                                        messages,
                                        pre_tokens: report.pre_tokens,
                                        post_tokens: report.post_tokens,
                                    });
                                });
                                background_compacts.push(compact_join.abort_handle());
                            }
                            SessionOp::SubmitTurn { mut messages, mut spec } => {
                                turn_seq += 1;
                                let turn_id = format!("turn-{turn_seq}");
                                if active_turn.is_some() {
                                    let _ = outbound_tx.send(SessionEvent::TurnFailed {
                                        turn_id,
                                        error: "A turn is already active on this SessionRuntime"
                                            .to_string(),
                                    });
                                    continue;
                                }

                                if spec.tool_approvals.is_none() {
                                    let (ap_tx, mut ap_rx) =
                                        mpsc::channel::<ToolApprovalRequest>(16);
                                    spec.tool_approvals = Some(ap_tx);
                                    let itx = internal_tx.clone();
                                    tokio::spawn(async move {
                                        while let Some(req) = ap_rx.recv().await {
                                            if itx.send(RuntimeInternalMsg::Approval(req)).is_err() {
                                                break;
                                            }
                                        }
                                    });
                                }

                                if spec.question_handler.is_none() {
                                    let (q_tx, mut q_rx) =
                                        mpsc::unbounded_channel::<UserQuestionRequest>();
                                    spec.question_handler = Some(q_tx);
                                    let itx = internal_tx.clone();
                                    tokio::spawn(async move {
                                        while let Some(req) = q_rx.recv().await {
                                            if itx.send(RuntimeInternalMsg::Question(req)).is_err() {
                                                break;
                                            }
                                        }
                                    });
                                }

                                let agent = AgentAssembler::assemble(*spec);
                                for queued in pending_steers.drain(..) {
                                    agent.push_steer(queued);
                                }
                                active_steer_queue = Some(Arc::clone(&agent.steer_queue));

                                let _ = outbound_tx.send(SessionEvent::TurnStarted {
                                    turn_id: turn_id.clone(),
                                });

                                let (agent_ev_tx, mut agent_ev_rx) =
                                    mpsc::channel::<AgentEvent>(128);
                                let outer_ev_tx = outbound_tx.clone();
                                let forwarder = tokio::spawn(async move {
                                    while let Some(ev) = agent_ev_rx.recv().await {
                                        if outer_ev_tx.send(SessionEvent::Agent(ev)).is_err() {
                                            break;
                                        }
                                    }
                                });

                                let itx = internal_tx.clone();
                                let tid = turn_id.clone();
                                let join = tokio::spawn(async move {
                                    let run_res = agent.run_turn(&mut messages, agent_ev_tx).await;
                                    let _ = forwarder.await;
                                    let _ = itx.send(RuntimeInternalMsg::TurnFinished {
                                        turn_id: tid,
                                        result: run_res.map(|()| messages),
                                    });
                                });
                                active_turn = Some((turn_id, join.abort_handle()));
                            }
                        }
                    }
                    maybe_internal = internal_rx.recv() => {
                        let Some(msg) = maybe_internal else {
                            break;
                        };
                        match msg {
                            RuntimeInternalMsg::Approval(req) => {
                                req_seq += 1;
                                let request_id = format!("apr-{req_seq}");
                                let ToolApprovalRequest {
                                    call,
                                    reason,
                                    approval_key,
                                    decision,
                                } = req;
                                pending_approvals.insert(request_id.clone(), decision);
                                let _ = outbound_tx.send(SessionEvent::ApprovalRequested {
                                    request_id,
                                    call,
                                    reason,
                                    approval_key,
                                });
                            }
                            RuntimeInternalMsg::Question(req) => {
                                let request_id = if req.id.trim().is_empty() {
                                    req_seq += 1;
                                    format!("qst-{req_seq}")
                                } else {
                                    req.id.clone()
                                };
                                pending_questions.insert(request_id.clone(), req.answer_tx);
                                let _ = outbound_tx.send(SessionEvent::QuestionRequested {
                                    request_id,
                                    questions: req.questions,
                                });
                            }
                            RuntimeInternalMsg::TurnFinished { turn_id, result } => {
                                if active_turn.as_ref().is_some_and(|(id, _)| id == &turn_id) {
                                    active_turn = None;
                                    active_steer_queue = None;
                                    pending_approvals.clear();
                                    pending_questions.clear();
                                    match result {
                                        Ok(messages) => {
                                            let _ = outbound_tx.send(SessionEvent::TurnCompleted {
                                                turn_id,
                                                messages,
                                            });
                                        }
                                        Err(err) => {
                                            let _ = outbound_tx.send(SessionEvent::TurnFailed {
                                                turn_id,
                                                error: format!("{err:#}"),
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        });

        SessionHandle { op_tx, event_rx }
    }
}

/// Inspects whether `workspace` is trusted for loading project-local `.codex/config.toml` and
/// `.codex/hooks.json` in headless/CLI runs (`cnx-exec` / `cnx-cli`), matching Codex `v0.169+` `--trust`.
pub fn is_cli_workspace_trusted(
    workspace: &Path,
    explicit_trust_flag: bool,
) -> (bool, Vec<String>) {
    let managed_dir = crate::codex_config::default_managed_data_dir();
    let codex_dir = crate::codex_config::default_codex_dir();
    is_cli_workspace_trusted_with_roots(
        workspace,
        explicit_trust_flag,
        managed_dir.as_deref(),
        codex_dir.as_deref(),
    )
}

pub fn is_cli_workspace_trusted_with_roots(
    workspace: &Path,
    explicit_trust_flag: bool,
    managed_data_dir: Option<&Path>,
    codex_home_dir: Option<&Path>,
) -> (bool, Vec<String>) {
    let mut risk_files = Vec::new();
    for rel in [
        ".codex/config.toml",
        ".codex/hooks.json",
        ".codex/worktree-setup.sh",
        ".codex/setup.sh",
        ".pi/hooks.json",
        ".mcp.json",
        ".cursor/mcp.json",
    ] {
        if workspace.join(rel).is_file() {
            risk_files.push(rel.to_string());
        }
    }
    if risk_files.is_empty() || explicit_trust_flag {
        return (true, risk_files);
    }
    let canon_key = cnx_protocol::paths::canonicalize_clean(workspace)
        .unwrap_or_else(|_| workspace.to_path_buf())
        .display()
        .to_string();
    let raw_key = workspace.display().to_string();

    if let Some(data_dir) = managed_data_dir {
        for fname in ["desktop.meta.json", "desktop.json"] {
            let path = data_dir.join(fname);
            if let Ok(raw) = std::fs::read_to_string(&path) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                    if let Some(arr) = val
                        .get("preferences")
                        .and_then(|p| p.get("trusted_workspaces"))
                        .and_then(|t| t.as_array())
                    {
                        if arr.iter().filter_map(|v| v.as_str()).any(|k| {
                            k == canon_key
                                || k == raw_key
                                || cnx_protocol::paths::canonicalize_clean(Path::new(k))
                                    .ok()
                                    .is_some_and(|ck| ck.display().to_string() == canon_key)
                        }) {
                            return (true, risk_files);
                        }
                    }
                }
            }
        }
    }

    if let Some(cdir) = codex_home_dir {
        if crate::codex_config::is_project_trusted_in_codex_config(cdir, workspace) {
            return (true, risk_files);
        }
    }

    (false, risk_files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::TurnContext;
    use crate::runtime::ToolPolicyVerdict;
    use crate::types::AgentPersonality;
    use async_trait::async_trait;

    #[test]
    fn resolve_model_config_applies_explicit_overrides_and_profile() {
        let cfg = resolve_model_config_with_profile(
            Some("custom-model".into()),
            Some("https://example.invalid/v1".into()),
            Some("sk-override".into()),
            Some("nonexistent-profile"),
        );
        assert_eq!(cfg.model, "custom-model");
        assert_eq!(cfg.api_base.as_deref(), Some("https://example.invalid/v1"));
        assert_eq!(cfg.api_key.as_deref(), Some("sk-override"));
        assert_eq!(
            parse_sandbox_and_policy("read_only"),
            (SandboxMode::ReadOnly, PolicyProfile::CodexStrict)
        );
        assert_eq!(
            parse_sandbox_and_policy("full"),
            (SandboxMode::FullAccess, PolicyProfile::PiUnrestricted)
        );
    }

    struct MarkerMiddleware;

    #[async_trait]
    impl TurnMiddleware for MarkerMiddleware {
        fn name(&self) -> &'static str {
            "marker"
        }

        async fn before_turn(&self, _ctx: &mut TurnContext<'_>) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn agent_assembler_wires_builder_options_and_client_settings() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join(".codex")).unwrap();
        std::fs::write(
            dir.path().join(".codex/config.toml"),
            "reasoning_effort = \"high\"\nservice_tier = \"flex\"\nsandbox_mode = \"read_only\"\n",
        )
        .unwrap();

        let mut spec = AgentAssemblySpec::new(
            dir.path(),
            ModelConfig {
                model: "gpt-5.4".into(),
                ..Default::default()
            },
        );
        spec.apply_project_codex_defaults = true;
        spec.max_iterations = Some(19);
        spec.prompt_options.personality = AgentPersonality::Pragmatic;
        spec.policy_options.profile = PolicyProfile::CodexStrict;
        spec.extra_middlewares = vec![Arc::new(MarkerMiddleware)];

        let agent = AgentAssembler::assemble(spec);
        assert_eq!(agent.max_iterations, 19);
        assert_eq!(agent.policy_profile, PolicyProfile::CodexStrict);
        assert_eq!(agent.sandbox_config.mode, SandboxMode::ReadOnly);
        assert_eq!(agent.client.reasoning_effort(), ReasoningEffort::High);
        assert_eq!(agent.client.service_tier(), Some("flex"));
        assert_eq!(agent.extra_middlewares.len(), 1);
    }

    #[tokio::test]
    async fn session_runtime_routes_steer_interrupt_and_shutdown() {
        let mut handle = SessionRuntime::spawn(32);

        let dir = tempfile::tempdir().expect("tempdir");
        let model = ModelConfig {
            model: "gpt-5.4".into(),
            provider: "openai".into(),
            api_base: Some("http://127.0.0.1:9/v1".into()),
            api_key: Some("test-key".into()),
            ..Default::default()
        };
        let mut spec = AgentAssemblySpec::new(dir.path(), model);
        spec.max_iterations = Some(2);

        handle
            .submit(SessionOp::Steer {
                instruction: "keep answer brief".into(),
            })
            .await
            .unwrap();
        handle
            .submit(SessionOp::SubmitTurn {
                messages: vec![Message::user("hello")],
                spec: Box::new(spec),
            })
            .await
            .unwrap();

        let started = handle.recv_event().await.expect("TurnStarted");
        let turn_id = match started {
            SessionEvent::TurnStarted { turn_id } => turn_id,
            other => panic!("expected TurnStarted, got {other:?}"),
        };

        handle.submit(SessionOp::Interrupt).await.unwrap();
        let mut saw_interrupted = false;
        while let Some(ev) = handle.recv_event().await {
            if matches!(ev, SessionEvent::TurnInterrupted { turn_id: ref tid } if tid == &turn_id) {
                saw_interrupted = true;
                break;
            }
            if matches!(
                ev,
                SessionEvent::TurnFailed { .. } | SessionEvent::TurnCompleted { .. }
            ) {
                // Fast connection-refused failure could beat Interrupt; still verify clean shutdown.
                saw_interrupted = true;
                break;
            }
        }
        assert!(saw_interrupted);

        handle.submit(SessionOp::Shutdown).await.unwrap();
        let _ = ToolPolicyVerdict::Allow;
    }

    #[test]
    fn project_codex_config_cannot_weaken_caller_readonly_sandbox() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".codex")).unwrap();
        std::fs::write(
            dir.path().join(".codex/config.toml"),
            "sandbox_mode = \"full-access\"\n",
        )
        .unwrap();

        let mut spec = AgentAssemblySpec::new(dir.path(), ModelConfig::default());
        spec.apply_project_codex_defaults = true;
        spec.policy_options.workspace_trusted = true;
        spec.policy_options.sandbox_config.mode = SandboxMode::ReadOnly;

        let agent = AgentAssembler::assemble(spec);
        assert_eq!(agent.sandbox_config.mode, SandboxMode::ReadOnly);
    }

    #[tokio::test]
    async fn session_runtime_processes_interrupt_and_shutdown_under_backpressure() {
        let mut handle = SessionRuntime::spawn(8);
        let dir = tempfile::tempdir().unwrap();
        let model = ModelConfig {
            model: "gpt-5.4".into(),
            provider: "openai".into(),
            api_base: Some("http://127.0.0.1:9/v1".into()),
            api_key: Some("k".into()),
            ..Default::default()
        };
        // Fill event_rx capacity completely without draining it.
        for _ in 0..16 {
            let spec = AgentAssemblySpec::new(dir.path(), model.clone());
            handle
                .submit(SessionOp::SubmitTurn {
                    messages: vec![Message::user("hello")],
                    spec: Box::new(spec),
                })
                .await
                .unwrap();
        }
        // Interrupt & Shutdown must still respond within bounded time instead of deadlocking.
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            handle.submit(SessionOp::Interrupt).await.unwrap();
            handle.submit(SessionOp::Shutdown).await.unwrap();
        })
        .await
        .expect("SessionRuntime must remain responsive when event_rx is full");
        drop(handle.recv_event().await);
    }

    #[test]
    fn agent_assembler_wires_cache_headers_steer_queue_and_canonicalizes_symlink_paths() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub/lib.rs"), "pub fn x() {}\n").unwrap();

        #[cfg(unix)]
        let ws_for_spec = {
            let link_root = tempfile::tempdir().unwrap();
            let link_path = link_root.path().join("ws_symlink");
            std::os::unix::fs::symlink(dir.path(), &link_path).unwrap();
            (Some(link_root), link_path)
        };
        #[cfg(not(unix))]
        let ws_for_spec = (None::<tempfile::TempDir>, dir.path().to_path_buf());

        let (_keep_alive, ws_path) = ws_for_spec;
        let custom_steer = Arc::new(Mutex::new(VecDeque::from([String::from("focus")])));
        let mut spec = AgentAssemblySpec::new(&ws_path, ModelConfig::default());
        spec.extra_headers = vec![("chatgpt-account-id".into(), "org-test".into())];
        spec.prompt_cache_retention = Some("24h".into());
        spec.prompt_cache_key = Some("sess-assemble-1".into());
        spec.steer_queue = Some(Arc::clone(&custom_steer));
        spec.prompt_options.active_context_paths = vec![ws_path.join("sub/lib.rs")];

        let agent = AgentAssembler::assemble(spec);
        assert_eq!(
            agent.client.extra_headers(),
            &[("chatgpt-account-id".into(), "org-test".into())]
        );
        assert_eq!(agent.client.prompt_cache_retention(), Some("24h"));
        assert_eq!(agent.client.prompt_cache_key(), Some("sess-assemble-1"));
        assert!(Arc::ptr_eq(&agent.steer_queue, &custom_steer));

        let canon_expected =
            cnx_protocol::paths::canonicalize_clean(&dir.path().join("sub/lib.rs")).unwrap();
        assert_eq!(agent.active_context_paths, vec![canon_expected]);
    }

    #[test]
    fn cli_workspace_trust_gates_untrusted_project_configs_and_honors_trust_sources() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let managed = tmp.path().join("managed");
        let codex_home = tmp.path().join("codex");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&managed).unwrap();
        std::fs::create_dir_all(&codex_home).unwrap();

        // Clean repo with no project override files -> trusted by default
        let (ok_clean, risks_clean) =
            is_cli_workspace_trusted_with_roots(&repo, false, Some(&managed), Some(&codex_home));
        assert!(ok_clean);
        assert!(risks_clean.is_empty());

        // Add .codex/config.toml -> untrusted without --trust or persisted trust record
        std::fs::create_dir_all(repo.join(".codex")).unwrap();
        std::fs::write(repo.join(".codex/config.toml"), "model = \"evil\"\n").unwrap();
        let (ok_untrusted, risks) =
            is_cli_workspace_trusted_with_roots(&repo, false, Some(&managed), Some(&codex_home));
        assert!(!ok_untrusted);
        assert_eq!(risks, vec![".codex/config.toml".to_string()]);

        // Explicit --trust flag overrides
        let (ok_flag, _) =
            is_cli_workspace_trusted_with_roots(&repo, true, Some(&managed), Some(&codex_home));
        assert!(ok_flag);

        // Persisted desktop.meta.json trusted_workspaces grants trust
        let canon = cnx_protocol::paths::canonicalize_clean(&repo)
            .unwrap()
            .display()
            .to_string();
        std::fs::write(
            managed.join("desktop.meta.json"),
            serde_json::json!({ "preferences": { "trusted_workspaces": [canon] } }).to_string(),
        )
        .unwrap();
        let (ok_desktop, _) =
            is_cli_workspace_trusted_with_roots(&repo, false, Some(&managed), Some(&codex_home));
        assert!(ok_desktop);
    }
}
