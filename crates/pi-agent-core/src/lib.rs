#[cfg(not(any(feature = "codex-harness", feature = "pi-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or pi-native");

pub mod agent;
pub mod agent_config;
pub mod audit_log;
pub mod auth;
pub mod cli_handoff;
pub mod codebase_index;
pub mod codex_automations;
pub mod codex_config;
pub mod codex_import;
pub mod codex_memories;
pub mod codex_plugins;
pub mod codex_rules;
pub mod command_guard;
pub mod compact;
pub mod cross_import;
pub mod custom_prompts;
mod delegation;
pub mod dev_server;
pub mod devcontainer;
pub mod dlp;
pub mod doc_cache;
pub mod gist_sync;
pub mod git_hooks;
pub mod github_actions;
#[cfg(feature = "codex-harness")]
pub mod harness;
pub mod hooks;
pub mod identity;
pub mod local_llm;
pub mod local_memory;
pub mod lsp;
pub mod process_manager;
pub mod marketplace;
pub mod mcp;
pub mod multi_root;
pub mod network_guard;
pub mod provider;
pub mod provider_registry;
pub mod proxy;
pub mod remote_sandbox;
pub mod rewind;
pub mod runtime;
pub mod sandbox;
pub mod session;
pub mod skill_eval;
pub mod skill_recorder;
pub mod skills;
pub mod ssh_bridge;
pub mod team_config;
pub mod tools;
pub mod transcript_search;
pub mod types;
pub mod updater;
pub mod voice_models;
pub mod workflow;
pub mod workflow_control;
pub mod workspace_context;
pub mod workspace_search;
pub mod worktree;

pub use agent::{PiAgent, ToolApprovalRequest};
pub use tools::image_gen::GenerateImageTool;
#[cfg(feature = "codex-harness")]
pub use harness::{CodexHarnessServer, JsonRpcRequest, JsonRpcResponse};
pub mod headless;
pub mod ide_context;
pub use headless::{
    build_structured_review_prompt, collect_git_diff_for_review, parse_ai_review_findings,
    AiReviewFinding, HeadlessArgs, HeadlessCommand, ReviewSeverity,
};
pub use tools::image_utils::render_visual_pins_overlay;
pub use ide_context::{
    default_ide_context_path, format_ide_context_prompt, inspect_ide_bridge_extensions,
    install_ide_bridge_extension, jetbrains_bridge_script, read_ide_context_snapshot,
    uninstall_ide_bridge_extension, write_ide_context_snapshot, IdeContextSnapshot,
    IdeDiagnostic, IdeExtensionStatus, IdeExtensionTarget,
};
pub use audit_log::{
    default_audit_log_path, export_audit_csv, read_audit_entries, AuditLogEntry,
};
pub use cli_handoff::{
    default_shared_sessions_dir, list_shared_sessions, load_shared_session, save_shared_session,
};
pub use codebase_index::{CodeSearchHit, CodebaseIndex, EmbeddingConfig, IndexSyncStats};
pub use command_guard::{analyze_command_safety, CommandRiskFinding, CommandRiskLevel};
pub use team_config::{load_team_config, save_team_config, TeamWorkspaceConfig};
pub use cross_import::{discover_all_cross_tool_imports, CrossToolImportSummary};
pub use custom_prompts::{
    extract_template_variables, render_prompt_template, save_workspace_prompt_template,
    CustomPromptTemplate,
};
pub use delegation::{apply_swarm_worktree_patch, cleanup_swarm_worktree};
pub use dev_server::{DevServerManager, DevServerPreset, DevServerSnapshot};
pub use devcontainer::{
    detect_container_runtime, discover_devcontainer, start_or_attach_devcontainer,
    stop_devcontainer, DevContainerSpec,
};
pub use doc_cache::{default_docs_cache_dir, CachedDocEntry};
pub use identity::AppIdentity;
pub use gist_sync::{GistPullOutcome, GistPushResult, GistSyncConfig, GistSyncManifest};
pub use github_actions::{WorkflowExportSpec, WorkflowSchedule};
pub use codex_automations::{
    discover_codex_automations, discover_default_codex_automations, parse_rrule_to_schedule,
    DiscoveredCodexAutomation,
};
pub use codex_config::{
    default_managed_data_dir, load_default_model_catalog, load_default_shell_environment_policy,
    load_model_catalog, load_shell_environment_policy, CodexModelCatalogEntry, CodexShellEnvPolicy,
};
pub use codex_memories::{
    default_managed_codex_memories_dir, inspect_codex_memories, inspect_default_codex_memories,
    inspect_effective_codex_memories, search_codex_memories, snapshot_codex_memories_to_managed,
    CodexMemoryHit, CodexMemoryMigrationReport, CodexMemoryOverview, CodexMemorySource,
};
pub use codex_plugins::{
    default_managed_plugins_dir, discover_codex_plugins, discover_default_codex_plugins,
    discover_managed_and_external_codex_plugins, discover_managed_plugins,
    install_marketplace_from_url, install_marketplace_from_url_to_managed,
    migrate_codex_plugins_to_managed, set_managed_plugin_enabled, sync_git_marketplace,
    sync_git_marketplace_to_managed, CodexMarketplaceConfig, CodexMarketplaceSourceType,
    CodexPluginCompatibility, CodexPluginMigrationReport, CodexPluginSnapshot, CodexPluginSource,
    DiscoveredCodexPlugin, MarketplaceSyncOutcome,
};
pub use codex_rules::{
    codex_rules_to_approval_rules, import_codex_approval_rules, load_codex_approval_rules,
    load_default_codex_approval_rules, merge_codex_approval_rules, parse_codex_rules_str,
    CodexPrefixRule, CodexRuleDecision,
};
pub use hooks::{run_hooks_with_mcp, HookConfig, HookEvent, HookKind, HookRunOutcome};
pub use local_llm::{
    discover_local_llm_providers, infer_model_capabilities, DiscoveredLocalModel,
    DiscoveredLocalProvider,
};
pub use local_memory::{
    default_memory_store_path, distill_session_memories, export_workspace_memory_md,
    format_memories_appendix, load_memories, merge_memories, save_memories, MemoryItem,
    MemoryScope,
};
pub use marketplace::{
    MarketplaceIndex, MarketplaceItem, MarketplaceItemKind, MarketplaceMcpSpec,
    DEFAULT_MARKETPLACE_REPO,
};
pub use multi_root::MultiRootRepoStatus;
pub use dlp::{DlpConfig, DlpRedactionReport};
pub use process_manager::{ExecCommandOutput, ProcessManager, ProcessSnapshot};
pub use provider::{LlmClient, RetryPolicy};
pub use proxy::ProxyConfig;
pub use remote_sandbox::{
    builtin_plugin_catalog, CreateRemoteSandboxRequest, InstalledPluginState, PluginCatalogItem,
    RemoteSandboxClient, RemoteSandboxConfig, RemoteSandboxDiffSnapshot, RemoteSandboxInfo,
    REMOTE_SANDBOX_PLUGIN_ID,
};
pub use runtime::{
    evaluate_tool_policy, evaluate_tool_policy_full, evaluate_tool_policy_with_rules,
    suggest_command_prefix, ApprovalRule, ApprovalRuleAction, ApprovalRuleScope,
    ApprovalRuleSource, EngineSelection, PolicyProfile, RuntimeCapabilities, ToolApprovalDecision,
    ToolPolicyVerdict,
};
pub use network_guard::{domain_matches_allowlist, DomainFilterProxy};
pub use sandbox::{
    detect_sandbox_enforcement, is_sandbox_degraded, sandbox_status_summary, SandboxBackend,
    SandboxConfig, SandboxEnforcement, SandboxMode,
};
pub use mcp::{
    McpChangeNotification, McpClientCallbacks, McpDeferredStats, McpElicitationRequest,
    McpElicitationResponse, McpListChangedKind, McpSamplingMessage, McpSamplingRequest,
    McpSamplingResponse, DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD,
};
pub use tools::apply_patch::extract_patch_paths;
pub use tools::web::{WebSearchBackend, WebSearchConfig, WebSearchTool};
pub use session::{MessageBranchPoint, Session};
pub use skill_eval::{
    build_skill_ab_eval_prompt, evaluate_skill_triggers, parse_skill_eval_cases, SkillEvalCase,
    SkillEvalCaseResult, SkillEvalReport,
};
pub use skill_recorder::{
    extract_steps_from_session, render_skill_markdown, sanitize_skill_slug, save_recorded_skill,
    RecordedStep, SkillRecording,
};
pub use skills::{
    discover_github_repo_skills, install_github_skill, CliExample, GitHubSkillEntry, Skill,
    SkillCategory, SkillRegistry,
};
pub use ssh_bridge::{DirectRemoteConfig, DirectRemoteMode};
pub use tools::ask_user::{UserQuestionItem, UserQuestionOption, UserQuestionRequest, UserQuestionResponse};
pub use tools::browser::{
    capture_cdp_preview, chrome_debug_launch_command, inspect_cdp_element_at,
    interact_cdp_preview, launch_chrome_with_debugging, probe_chrome_cdp, CdpDomHit,
    CdpInteractionKind, CdpPreviewCapture, ChromeCdpProbe, ChromeCdpTab, PreviewViewport,
};
pub use tools::image_utils::VisualPin;
pub use tools::office::{extract_pdf_preview, PdfPreview};
pub use tools::{Tool, ToolRegistry};
pub use types::{
    AgentEvent, AgentPersonality, EngineKind, ImageAttachment, Message, ModelConfig,
    ProviderRateLimitInfo, ReasoningEffort, Role, SessionSource, ToolCall, ToolResult,
};
pub use transcript_search::TranscriptSearchHit;
pub use updater::{ReleaseAsset, UpdateCheckResult};
pub use voice_models::WhisperModelPreset;
pub use workspace_context::{
    build_prompt_context_breakdown, discover_instructions_for_paths, estimate_tokens,
    PromptContextBreakdown, PromptContextItem, WorkspaceInstruction,
};
pub use workspace_search::SearchMatch;
