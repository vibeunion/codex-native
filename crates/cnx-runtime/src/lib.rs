#[cfg(not(any(feature = "codex-harness", feature = "cnx-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or cnx-native");

pub mod activity_grouping;
pub mod agent;
pub mod approval_overrides;
pub mod branch_fanout;
#[cfg(feature = "codex-harness")]
pub mod codex_app_server;
pub mod compact;
pub mod context_breakdown;
pub mod identity;
pub mod keyboard_nav;
pub mod latency_and_logs;
pub mod model_resilience;
pub mod policy_dryrun;
pub mod prompt_profile;
pub mod review_comments;
pub mod review_resilience;
pub mod review_triage;
pub mod session_runtime;
pub mod subagent_tree;
pub mod swarm_bench;
pub mod turn_runner;
pub mod types;
pub mod ui_flow_prefs;
pub mod usage_analytics;
pub mod window_layout;
pub mod workflow;
pub mod workflow_control;
pub mod workflow_journal;

#[cfg(feature = "codex-harness")]
pub use cnx_integrations::bundled_harness::{
    bundled_harness_archive_path_for_exe, ensure_bundled_codex_harness_installed,
    managed_harness_binary_path, BUNDLED_HARNESS_ARCHIVE_NAME,
};
#[cfg(feature = "codex-harness")]
pub use cnx_integrations::codex_engine::{
    self, detect_codex_engine, install_managed_codex_engine, managed_codex_binary_path,
    uninstall_managed_codex_engine, CodexBinarySource, CodexEngineStatus,
    CODEX_ENGINE_MARKETPLACE_ID, CODEX_ENGINE_RELEASE_TAG,
};
#[cfg(feature = "codex-harness")]
pub use codex_app_server::{
    codex_approval_policy_wire_value, codex_sandbox_wire_value,
    compact_codex_thread_via_app_server, evict_unhealthy_warm_codex_daemons,
    fork_codex_thread_via_app_server, is_codex_app_server_compatible_model,
    prewarm_codex_app_server_daemon, request_requires_fresh_unsandboxed_approval,
    rollback_codex_thread_via_app_server, run_turn_with_codex_primary_and_fallback,
    should_route_turn_to_codex_app_server, CodexAppServerTurnOutcome, CodexAppServerTurnSpec,
};

pub use cnx_integrations::{
    agent_config, automation_draft, bg_scheduler, cli_handoff, codex_automations, codex_import,
    codex_plugins, cross_import, custom_prompts, dev_server, doc_cache, doctor, gist_sync,
    git_hooks, github_actions, ide_context, im_bot, im_steering, keep_awake, local_memory,
    managed_security, marketplace, monorepo, multi_root, otel_contract, project_tasks,
    prompt_templates, remote_control, rewind, scratchpad, skill_crystallizer, skill_eval,
    team_config, transcript_search, updater, voice_models, worktree, worktree_radar,
};
pub use cnx_mcp as mcp;
pub use cnx_policy::{audit_log, codex_rules, dlp, hook_trust, hooks, output_spool, runtime};
pub use cnx_protocol::session;
pub use cnx_providers::{
    auth, ccswitch, codex_config, endpoint_is_amazon_bedrock, endpoint_is_google_vertex,
    endpoint_supports_openai_service_tier, endpoint_supports_persistent_prompt_cache, keychain,
    local_llm, model_capabilities, provider, provider_registry, proxy, quota_otel,
};
pub use cnx_sandbox::{
    brush_shell, command_guard, container_runtime, devcontainer, extract_command_display_string,
    maybe_run_windows_sandbox_helper_from_args, network_guard, parse_shell_or_direct_arguments,
    prepend_bundled_windows_coreutils_to_process_path, process_manager, remote_sandbox, sandbox,
    ssh_bridge, windows_sandbox, DirectCommandSpec, ShellOrDirectCommand, WINDOWS_BRUSH_SHELL_ARG,
};
pub use cnx_tools::{
    codebase_index, codex_memories, lsp, multicall, office_region, skill_recorder, skills, tools,
    visual_verify, workspace_context, workspace_search,
};
pub use swarm_bench::{
    run_deterministic_swarm_stress_benchmark, SwarmBenchConfig, SwarmStressReport,
};

pub use agent::delegation::{
    apply_all_swarm_worktree_patches_atomic, apply_swarm_worktree_patch, cleanup_swarm_worktree,
    list_persisted_subagent_runs, load_persisted_subagent_run,
    precheck_swarm_worktree_merge_matrix, reverse_patch_bytes_in_workspace,
    reverse_swarm_worktree_patch, PersistedSubagentRun,
};
pub use agent::{
    AgentBuilder, AgentModelTiers, AgentPolicyOptions, AgentPromptOptions, MiddlewareFlow,
    MiddlewarePipeline, PiAgent, RolloutBudgetVerdict, RolloutTokenBudget, ToolApprovalRequest,
    TurnMiddleware,
};
pub use audit_log::{default_audit_log_path, export_audit_csv, read_audit_entries, AuditLogEntry};
pub use cli_handoff::{
    default_shared_sessions_dir, list_shared_sessions, load_shared_session, save_shared_session,
};
pub use cnx_policy::deployment;
pub use cnx_policy::receipts;
pub use cnx_sandbox::encoding;
pub use cnx_sandbox::{decode_process_output, StreamingOutputDecoder};
pub use codebase_index::{CodeSearchHit, CodebaseIndex, EmbeddingConfig, IndexSyncStats};
pub use codex_automations::{
    discover_codex_automations, discover_default_codex_automations, parse_rrule_to_schedule,
    DiscoveredCodexAutomation,
};
pub use codex_config::{
    append_codex_always_allowed_app, default_managed_data_dir, list_codex_profiles,
    list_default_codex_profiles, load_codex_computer_use_config,
    load_default_codex_computer_use_config, load_default_model_catalog,
    load_default_shell_environment_policy, load_model_catalog, load_shell_environment_policy,
    write_codex_profile, CodexComputerUseConfig, CodexModelCatalogEntry, CodexProfileSpec,
    CodexShellEnvPolicy,
};
pub use codex_memories::{
    default_managed_codex_memories_dir, inspect_codex_memories, inspect_default_codex_memories,
    inspect_effective_codex_memories, search_codex_memories, snapshot_codex_memories_to_managed,
    CodexMemoryHit, CodexMemoryMigrationReport, CodexMemoryOverview, CodexMemorySource,
};
pub use codex_plugins::{
    apply_plugin_user_config_to_hook, apply_plugin_user_config_to_mcp, default_managed_plugins_dir,
    discover_codex_plugins, discover_default_codex_plugins,
    discover_managed_and_external_codex_plugins, discover_managed_plugins,
    expand_plugin_template_vars, install_local_plugins_to_managed, install_marketplace_from_url,
    install_marketplace_from_url_to_managed, install_marketplace_plugin_subpath_to_managed,
    migrate_codex_plugins_to_managed, resolve_plugin_data_dir, set_managed_plugin_enabled,
    sync_git_marketplace, sync_git_marketplace_to_managed, CodexMarketplaceConfig,
    CodexMarketplaceSourceType, CodexPluginCompatibility, CodexPluginMigrationReport,
    CodexPluginSnapshot, CodexPluginSource, DiscoveredCodexPlugin, MarketplaceSyncOutcome,
    PluginUserConfigField, PluginUserConfigFieldType,
};
pub use codex_rules::{
    codex_rules_to_approval_rules, import_codex_approval_rules, load_codex_approval_rules,
    load_default_codex_approval_rules, merge_codex_approval_rules, parse_codex_rules_str,
    CodexPrefixRule, CodexRuleDecision,
};
pub use command_guard::{analyze_command_safety, CommandRiskFinding, CommandRiskLevel};
pub use cross_import::{
    discover_all_cross_tool_imports, discover_cross_tool_imports_scoped, CrossImportScope,
    CrossToolImportSummary, ImportedPromptCommand, ImportedSkillFile,
};
pub use custom_prompts::{
    builtin_cua_prompt_templates, discover_custom_prompts_with_builtins,
    extract_template_variables, format_cua_templates_catalog_markdown, install_builtin_cua_prompts,
    render_prompt_template, resolve_cua_subcommand_slug, save_workspace_prompt_template,
    CustomPromptTemplate, CUA_COMPUTER_USE_SKILL_ID,
};
pub use dev_server::{DevServerManager, DevServerPreset, DevServerSnapshot};
pub use devcontainer::{
    detect_container_runtime, discover_devcontainer, start_or_attach_devcontainer,
    stop_devcontainer, DevContainerSpec,
};
pub use dlp::{DlpConfig, DlpRedactionReport};
pub use doc_cache::{
    default_docs_cache_dir, delete_cached_doc_for_workspace, fetch_and_cache_doc_scoped,
    format_knowledge_catalog_appendix, generate_workspace_wiki_baseline_sync,
    ingest_local_paths_to_kb_sync, list_cached_docs_for_workspace, save_artifact_to_kb_sync,
    sync_workspace_wiki_and_docs_manifest, CachedDocEntry, KnowledgeChunkHit, KnowledgeIndex,
    KnowledgeSectionView,
};
pub use gist_sync::{GistPullOutcome, GistPushResult, GistSyncConfig, GistSyncManifest};
pub use github_actions::{WorkflowExportSpec, WorkflowSchedule};
pub use hook_trust::{
    apply_hook_updated_input, spill_large_hook_context, HookExecutionPolicy, HookSourceKind,
    HookTrustStatus,
};
pub use hooks::{
    builtin_mimosa_security_hooks, compute_hook_trust_sha256, drain_completed_async_hook_outcomes,
    evaluate_hook_trust, has_mimosa_security_hooks, hook_trust_key, load_system_managed_hooks,
    run_hooks_with_mcp, run_hooks_with_policy, HookConfig, HookEvent, HookKind, HookRunOutcome,
    MIMOSA_HOOK_ID_PREFIX,
};
pub use ide_context::{
    build_external_editor_open_command, build_ide_context_snapshot_from_args,
    default_ide_context_path, format_ide_context_prompt, inspect_ide_bridge_extensions,
    install_ide_bridge_extension, jetbrains_bridge_script, jetbrains_bridge_script_with_exe,
    open_file_in_external_editor, read_ide_context_snapshot, uninstall_ide_bridge_extension,
    write_ide_context_from_args, write_ide_context_snapshot, IdeContextSnapshot, IdeDiagnostic,
    IdeExtensionStatus, IdeExtensionTarget,
};
pub use identity::AppIdentity;
pub use keep_awake::KeepAwakeController;
pub use local_llm::{
    discover_local_llm_providers, infer_model_capabilities, DiscoveredLocalModel,
    DiscoveredLocalProvider,
};
pub use local_memory::{
    apply_phase2_consolidation_response, build_phase1_rollout_extraction_prompt,
    build_phase2_consolidation_prompt, consolidate_session_memories_with_llm,
    default_consolidated_memories_root, default_memory_store_path, distill_session_memories,
    export_workspace_memory_md, format_memories_appendix, load_memories, merge_memories,
    parse_phase1_extraction_response, save_memories, toggle_memory_pin, toggle_memory_scope,
    update_memory_item, write_consolidated_memory_artifacts, MemoryConsolidationReport, MemoryItem,
    MemoryScope,
};
pub use marketplace::{
    builtin_offline_marketplace_index, load_cached_or_builtin_index, MarketplaceIndex,
    MarketplaceItem, MarketplaceItemKind, MarketplaceMcpSpec, DEFAULT_MARKETPLACE_REPO,
};
pub use mcp::{
    McpChangeNotification, McpClientCallbacks, McpConfigDiagnostic, McpDeferredStats,
    McpElicitationRequest, McpElicitationResponse, McpListChangedKind, McpSamplingMessage,
    McpSamplingRequest, McpSamplingResponse, DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD,
};
pub use model_capabilities::{
    builtin_model_capabilities, format_token_count_badge, parse_reasoning_effort_token,
    resolve_model_capabilities, resolve_model_capabilities_with_layer, ModelCapabilities,
    ModelMetadataLayer, VisionSupport,
};
pub use multi_root::MultiRootRepoStatus;
pub use network_guard::{domain_matches_allowlist, DomainFilterProxy};
pub use output_spool::{spool_large_tool_output, SpooledOutput, DEFAULT_TOOL_OUTPUT_INLINE_LIMIT};
pub use process_manager::{ExecCommandOutput, ProcessManager, ProcessSnapshot};
pub use project_tasks::{discover_project_tasks, ProjectTaskKind, ProjectTaskSpec};
pub use provider::{
    filter_active_gateway_models, is_non_chat_utility_model_id, is_superseded_gateway_model,
    resolve_wire_provider, should_exclude_raw_model_entry, ChatRequestContext, FetchedModelInfo,
    LlmClient, ModelProbeErrorKind, ModelProbeResult, RetryPolicy, WireProvider, WireStreamDecoder,
};
pub use proxy::{clear_mirror_health_cache, probe_github_mirrors, MirrorProbeResult, ProxyConfig};
pub use remote_control::{
    build_relay_pairing_url, build_remote_image_thumbnail, build_webhook_payload,
    default_relay_e2ee_key_path, default_remote_devices_path, detect_reachable_urls,
    fetch_relay_quota_http, normalize_remote_image_attachments, probe_network_cached,
    probe_network_interfaces_now, qr::QrMatrix as RemoteQrMatrix, refresh_network_probe_cache,
    send_remote_webhook_notification, NetworkProbeSnapshot, PairedRemoteDevice,
    PendingPairingChallenge, QueuedRemoteCommand, ReachableRemoteUrls, RelayClientSnapshot,
    RelayConnectionState, RelayE2eeKey, RemoteApprovalAction, RemoteAudioTranscriber,
    RemoteControlConfig, RemoteControlGateway, RemoteHostSnapshot, RemoteImagePreview,
    RemoteInboundCommand, RemoteMessageView, RemotePendingApprovalView, RemotePendingQuestionView,
    RemoteQrChannel, RemoteQuestionOptionView, RemoteQuestionPromptView, RemoteThreadSummary,
    DEFAULT_REMOTE_CONTROL_PORT, MAX_REMOTE_AUDIO_BYTES, MAX_REMOTE_IMAGES_PER_TURN,
};
pub use remote_sandbox::{
    builtin_plugin_catalog, CreateRemoteSandboxRequest, InstalledPluginState, PluginCatalogItem,
    RemoteSandboxClient, RemoteSandboxConfig, RemoteSandboxDiffSnapshot, RemoteSandboxInfo,
    MIMOSA_SECURITY_PLUGIN_ID, REMOTE_SANDBOX_PLUGIN_ID,
};
pub use runtime::{
    assess_tool_approval_risk, desktop_approval_key, evaluate_tool_policy,
    evaluate_tool_policy_full, evaluate_tool_policy_with_rules, is_cua_driver_write_call,
    is_desktop_write_action, normalize_desktop_app_id, suggest_command_prefix,
    ApprovalRiskAssessment, ApprovalRiskLevel, ApprovalRule, ApprovalRuleAction, ApprovalRuleScope,
    ApprovalRuleSource, EngineSelection, PolicyProfile, RuntimeCapabilities, ToolApprovalDecision,
    ToolPolicyVerdict,
};
pub use sandbox::{
    detect_sandbox_enforcement, is_sandbox_degraded, sandbox_status_summary, SandboxBackend,
    SandboxConfig, SandboxEnforcement, SandboxMode,
};
pub use session::{MessageBranchPoint, Session};
pub use session_runtime::{
    canonicalize_context_paths, connect_user_codex_mcp_servers, is_cli_workspace_trusted,
    is_cli_workspace_trusted_with_roots, parse_sandbox_and_policy,
    resolve_model_config_with_profile, resolve_runtime_target_with_profile, AgentAssembler,
    AgentAssemblySpec, SessionEvent, SessionHandle, SessionOp, SessionRuntime,
};
pub use skill_eval::{
    build_skill_ab_eval_prompt, evaluate_skill_triggers, parse_skill_eval_cases, SkillEvalCase,
    SkillEvalCaseResult, SkillEvalReport,
};
pub use skill_recorder::{
    extract_steps_from_session, render_skill_markdown, sanitize_skill_slug, save_recorded_skill,
    RecordedStep, SkillRecording,
};
pub use skills::{
    discover_github_repo_skills, import_skills_from_local_dir, install_github_skill, CliExample,
    GitHubSkillEntry, Skill, SkillCategory, SkillRegistry,
};
pub use ssh_bridge::{
    close_ssh_control_master, discover_default_ssh_config_hosts, discover_ssh_config_hosts,
    normalize_remote_workspace_path, DirectRemoteConfig, DirectRemoteMode, SshHostEntry,
    LOCAL_ONLY_HOST_TOOLS,
};
pub use team_config::{load_team_config, save_team_config, TeamWorkspaceConfig};
pub use tools::apply_patch::extract_patch_paths;
pub use tools::ask_user::{
    UserQuestionItem, UserQuestionOption, UserQuestionRequest, UserQuestionResponse,
};
pub use tools::browser::{
    activate_live_cdp_tab, apply_live_cdp_style_adjust, audit_live_cdp_dom_health,
    audit_live_cdp_network_and_perf, auto_guide_bridge_extension_install, bridge_dir,
    browser_bridge_status, capture_cdp_preview, check_live_cdp_preview_unsaved_changes,
    chrome_debug_launch_command, close_live_cdp_preview, close_live_cdp_tab,
    detect_browser_native_debug_support, ensure_bridge_runtime, extract_browser_site_origin,
    inspect_cdp_element_at, interact_cdp_preview, is_bridge_endpoint, is_browser_user_takeover,
    launch_chrome_with_bridge, launch_chrome_with_debugging, list_bridge_tabs, list_live_cdp_tabs,
    new_live_cdp_tab, open_browser_url, open_native_remote_debug_page, probe_chrome_cdp,
    remembered_browser_download_dir, run_bridge_install_wizard, set_browser_site_download_policies,
    set_browser_user_takeover, set_remembered_browser_download_dir,
    set_single_browser_site_download_policy, site_download_policy_for_url, BridgeConfig,
    BridgeInstallInfo, BrowserBridgeStatus, BrowserNativeDebugInfo, BrowserSiteDownloadPolicy,
    CdpDomHit, CdpInteractionKind, CdpPreviewCapture, CdpStyleAdjustPatch, CdpTabInfo,
    ChromeCdpProbe, ChromeCdpTab, PreviewViewport, BRIDGE_ENDPOINT,
};
pub use tools::image_gen::GenerateImageTool;
pub use tools::image_utils::render_visual_pins_overlay;
pub use tools::image_utils::VisualPin;
pub use tools::office::{
    extract_office_document_text, extract_pdf_preview, is_supported_office_document_path,
    DocxReader, DocxWriteOptions, DocxWriter, PdfPreview, PptxDeckPreview, PptxReader,
    PptxSlideContent, PptxSlideInput, PptxSlideLayout, PptxWriteOptions, PptxWriter, TableData,
    XlsxReader, XlsxSheetInput, XlsxWorkbookPreview, XlsxWriteOptions, XlsxWriter,
};
pub use tools::schedule_followup::{
    drain_scheduled_followups, enqueue_scheduled_followup, ScheduledFollowupRequest,
};
pub use tools::web::{WebSearchBackend, WebSearchConfig, WebSearchTool};
pub use tools::{Tool, ToolRegistry};
pub use transcript_search::TranscriptSearchHit;
pub use turn_runner::{
    is_model_failover_error, is_retryable_auth_or_limit_error, normalize_provider_tag,
    refresh_expired_account_token, resolve_runtime_target, run_turn_with_failover,
    ResolvedRuntimeTarget, TurnClientSettings, TurnFailoverOptions,
};
pub use types::{
    AgentEvent, AgentPersonality, EngineKind, ImageAttachment, Message, ModelConfig,
    ProviderRateLimitInfo, ReasoningEffort, ReasoningSummaryMode, Role, SessionSource, ToolCall,
    ToolResult,
};
pub use updater::{ReleaseAsset, UpdateCheckResult};
pub use voice_models::WhisperModelPreset;
pub use workflow_control::WorkflowRuntimeAmendment;
pub use workflow_journal::reconcile_crashed_workflow_journals;
pub use workspace_context::{
    build_prompt_context_breakdown, build_prompt_context_breakdown_full,
    discover_instructions_for_paths, estimate_tokens, PromptContextBreakdown, PromptContextItem,
    WorkspaceInstruction,
};
pub use workspace_search::{
    analyze_workspace_stats, apply_workspace_replace, preview_workspace_replace,
    scan_workspace_todos, LanguageStat, LargeFileStat, ReplaceFilePreview, ReplaceReport,
    SearchMatch, WorkspaceCodeStats, WorkspaceTodoItem, WorkspaceTodoReport,
};

pub use agent::middleware::policy::wrap_tool_approvals_with_auto_reviewer;
pub use cnx_integrations::design_audit;
pub use cnx_policy::{
    detect_outbound_submission_command, evaluate_auto_approval_review,
    extract_outbound_submission_preview, ApprovalsReviewerMode, AutoReviewVerdict,
    OutboundSubmissionKind, OutboundSubmissionPreview, AUTO_REVIEW_RECEIPT_BADGE,
};
pub use cnx_protocol::{
    classify_subprocess_exit_code, configure_isolated_companion_command, cua_env,
    effective_session_initiator, format_subprocess_exit_diagnostic, is_default_new_task_title,
    next_numbered_fork_title, strip_fork_title_suffix, MessageSemanticKind, ReplyLanguage,
    SessionInitiator, SessionLifecycleState, SidebarSourceFilter, SubprocessCrashKind,
    SystemGuardKind, WorkbenchMode,
};
pub use cnx_providers::{
    build_quota_pause_schedule, parse_quota_reset_delay_secs, QuotaPauseSchedule,
};
pub use cnx_tools::tools::desktop::{
    clear_session_virtual_cursor, inspect_session_virtual_cursor, VirtualCursorState,
};
pub use cnx_tools::workspace_context::validate_subagent_profile_inline;
