#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::component::*;
use gpui_kit::*;
use pi_agent_core::skills::{SkillCategory, SkillRegistry};
use pi_agent_core::{
    auth::CredentialStore, AgentEvent, AppIdentity, EngineKind, Message, ModelConfig, PiAgent,
    PolicyProfile, Session,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
mod agentconfig_links;
mod agentconfig_sources;
mod agentconfig_sync;
mod automation_ui;
mod codex_import;
mod command_palette;
mod desktop_state;
mod execution;
mod file_browser;
mod file_summary;
mod floating_hud;
mod fts_index;
mod generative_ui;
mod github;
mod i18n;
mod installer;
mod interactions;
mod mermaid;
mod native_tray;
mod native_webview;
mod notifications;
#[cfg(feature = "nsh-ui")]
mod nsh_runtime;
mod open_external;
mod panels;
mod popout_window;
mod projects;
mod provider_actions;
mod pty_terminal;
mod review;
mod screenshot_capture;
mod session_store;
mod settings;
mod sub_views;
mod single_instance;
mod skill_i18n;
mod syntax;
mod task_state;
mod theme;
mod transcript_scroll;
mod voice_input;
mod workbench;
mod workflow_pane;
mod workflow_timeline;
mod workflow_view;
use i18n::{I18nText, Language};
use theme::{ThemeColors, ThemePreference};

const MODELS: &[(&str, &str)] = &[
    ("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite"),
    ("GLM 5.2", "glm-5.2"),
    ("Kimi K3", "kimi-k3"),
    ("DeepSeek V4 Flash", "deepseek-v4-flash"),
    ("DeepSeek V4.1 Flash", "deepseek-v4.1-flash"),
    ("Claude 3.7 Sonnet", "claude-3-7-sonnet-20250219"),
    ("GPT-4o", "gpt-4o"),
];
#[derive(Clone)]
pub struct ConversationItem {
    pub id: String,
    pub title: String,
    pub is_active: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageFeedback {
    Like,
    Dislike,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArtifactPaneState {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub content: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ArtifactViewMode {
    #[default]
    Preview,
    Code,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RightPanelTab {
    #[default]
    Diff,
    Files,
    Search,
    Preview,
    GitHub,
    Worktrees,
    Checkpoints,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PreviewInteractionMode {
    #[default]
    Annotate,
    Interact,
}

pub struct PendingMcpElicitation {
    pub server_id: String,
    pub message: String,
    pub schema_preview: String,
    pub responder: Option<tokio::sync::oneshot::Sender<pi_agent_core::McpElicitationResponse>>,
}

pub struct PendingMcpSampling {
    pub server_id: String,
    pub prompt_preview: String,
    pub system_prompt: Option<String>,
    pub max_tokens: Option<u32>,
    pub messages: Vec<pi_agent_core::McpSamplingMessage>,
    pub responder: Option<tokio::sync::oneshot::Sender<pi_agent_core::McpSamplingResponse>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SidebarStatusFilter {
    #[default]
    All,
    Running,
    NeedsApproval,
    Unread,
}

type UserMsgHeightCache = std::cell::RefCell<HashMap<(String, usize, i32, i32), Option<Pixels>>>;
type AssistantSegmentCache = std::cell::RefCell<
    HashMap<(String, usize, u64), std::sync::Arc<Vec<generative_ui::ContentSegment>>>,
>;
type CrossToolRulesCache =
    std::cell::RefCell<Option<(PathBuf, std::time::Instant, String)>>;
type TeamConfigExistsCache =
    std::cell::RefCell<Option<(PathBuf, std::time::Instant, bool)>>;
type InstallInfoCache =
    std::cell::RefCell<Option<(std::time::Instant, Option<PathBuf>)>>;
type ContextUsageCache = std::cell::RefCell<
    Option<(
        String,
        usize,
        usize,
        String,
        pi_agent_core::compact::ContextUsage,
    )>,
>;
type ThreadFindCache =
    std::cell::RefCell<Option<(String, String, usize, usize, Arc<Vec<String>>)>>;
type ContextInstructionsCache = std::cell::RefCell<
    Option<(
        PathBuf,
        u64,
        std::time::Instant,
        Vec<pi_agent_core::workspace_context::WorkspaceInstruction>,
    )>,
>;
type ContextXrayCache =
    std::cell::RefCell<Option<(u64, pi_agent_core::PromptContextBreakdown)>>;
type ActivityUsageCache = std::cell::RefCell<
    Option<(
        u64,
        settings::LocalUsage,
        f64,
        Vec<desktop_state::UsageBucketSummary>,
        Vec<desktop_state::UsageBucketSummary>,
        Vec<desktop_state::UsageBucketSummary>,
    )>,
>;

pub struct PiDesktopApp {
    pub identity: AppIdentity,
    pub artifact_pane: Option<ArtifactPaneState>,
    pub artifact_visible: bool,
    pub artifact_view_mode: ArtifactViewMode,
    workspace_dir: PathBuf,
    project_menu: Entity<gpui_kit::component::list::ListState<projects::ProjectList>>,
    project_menu_open: bool,
    project_selecting: bool,
    project_navigation_generation: u64,
    project_error: String,
    project_trigger_focus: FocusHandle,
    project_selection: Option<Task<()>>,
    session: Session,
    session_history: HashMap<String, Session>,
    session_summaries: HashMap<String, desktop_state::SessionSummary>,
    session_lru: std::collections::VecDeque<String>,
    task_states: HashMap<String, task_state::TaskState>,
    review: review::ReviewState,
    review_visible: bool,
    workflow_pane: Option<workflow_pane::WorkflowPane>,
    terminal_visible: bool,
    terminal_input: Entity<InputState>,
    review_search: Entity<InputState>,
    review_files_scroll: ScrollHandle,
    #[allow(dead_code)]
    review_diff_scroll: ScrollHandle,
    #[allow(dead_code)]
    terminal_output_scroll: ScrollHandle,
    conversations: Vec<ConversationItem>,
    drafts: HashMap<String, String>,
    draft_skills: HashMap<String, Vec<String>>,
    draft_files: HashMap<String, Vec<String>>,
    draft_images: HashMap<String, Vec<pi_agent_core::ImageAttachment>>,
    plan_mode_sessions: HashSet<String>,
    renaming_session_id: Option<String>,
    rename_session_input: Entity<InputState>,
    show_archived_sessions: bool,
    project_tree_groups: Vec<projects::ProjectTreeGroup>,
    collapsed_projects: HashSet<PathBuf>,
    review_comment_target: Option<(String, usize)>,
    review_comment_input: Entity<InputState>,
    review_commit_input: Entity<InputState>,
    review_pr_title_input: Entity<InputState>,
    review_action_busy: bool,
    review_action_notice: String,
    ai_commit_busy: bool,
    pty_manager: pty_terminal::PtyManager,
    pty_poll_task: Option<Task<()>>,
    project_overrides: desktop_state::ProjectOverrides,
    editing_message_id: Option<String>,
    automation_inbox: Vec<desktop_state::AutomationInboxItem>,
    automations_tab: usize,
    automation_schedule_kind: desktop_state::AutomationScheduleKind,
    automation_cron_input: Entity<InputState>,
    automation_use_worktree: bool,
    palette_open: bool,
    palette_query: Entity<InputState>,
    palette_selected: usize,
    right_panel_tab: RightPanelTab,
    sidebar_status_filter: SidebarStatusFilter,
    approval_rules: Vec<pi_agent_core::ApprovalRule>,
    project_approval_rules: Vec<pi_agent_core::ApprovalRule>,
    rule_tool_input: Entity<InputState>,
    rule_pattern_input: Entity<InputState>,
    rule_action: pi_agent_core::ApprovalRuleAction,
    rule_scope: pi_agent_core::ApprovalRuleScope,
    lifecycle_hooks: Vec<pi_agent_core::HookConfig>,
    hook_name_input: Entity<InputState>,
    hook_command_input: Entity<InputState>,
    hook_matcher_input: Entity<InputState>,
    sandbox_domains_input: Entity<InputState>,
    hook_event: pi_agent_core::HookEvent,
    hook_block_on_failure: bool,
    mcp_form_open: bool,
    mcp_name_input: Entity<InputState>,
    mcp_command_or_url_input: Entity<InputState>,
    mcp_args_input: Entity<InputState>,
    mcp_header_input: Entity<InputState>,
    mcp_transport: pi_agent_core::mcp::McpTransport,
    mcp_notice: String,
    disabled_skills: HashSet<String>,
    skill_editor_open: bool,
    skill_editing_path: Option<PathBuf>,
    skill_slug_input: Entity<InputState>,
    skill_name_input: Entity<InputState>,
    #[allow(dead_code)]
    skill_name_en_input: Entity<InputState>,
    skill_desc_input: Entity<InputState>,
    #[allow(dead_code)]
    skill_desc_en_input: Entity<InputState>,
    skill_body_input: Entity<TextareaState>,
    skill_github_input: Entity<InputState>,
    skill_status_notice: String,
    #[allow(dead_code)]
    skill_i18n_cache: skill_i18n::SkillTranslationCache,
    #[allow(dead_code)]
    skill_translate_busy: bool,
    #[allow(dead_code)]
    skill_translate_task: Option<Task<()>>,
    file_tree_expanded: HashSet<String>,
    selected_preview_file: Option<String>,
    preview_file_content: String,
    preview_line_start: Option<usize>,
    preview_line_end: Option<usize>,
    gh_prs: Vec<github::GhPrSummary>,
    gh_issues: Vec<github::GhIssueSummary>,
    gh_loading: bool,
    gh_error: String,
    gh_selected_pr_comments: Vec<(u64, Vec<github::GhPrReviewComment>)>,
    worktree_entries: Vec<pi_agent_core::worktree::WorktreeEntry>,
    worktree_health: Vec<pi_agent_core::worktree::WorktreeHealth>,
    worktree_loading: bool,
    worktree_notice: String,
    selected_checkpoint_turn: Option<String>,
    selected_checkpoint_file: Option<String>,
    checkpoint_diff_preview: String,
    usage_ledger: Vec<desktop_state::UsageLedgerEntry>,
    export_notice: String,
    user_question_input: Entity<InputState>,
    proxy_http_input: Entity<InputState>,
    proxy_https_input: Entity<InputState>,
    proxy_all_input: Entity<InputState>,
    proxy_gh_clone_input: Entity<InputState>,
    proxy_gh_api_input: Entity<InputState>,
    proxy_notice: String,
    gist_id_input: Entity<InputState>,
    gist_passphrase_input: Entity<InputState>,
    gist_token_input: Entity<InputState>,
    gist_sync_busy: bool,
    gist_sync_status: String,
    gist_poll_task: Option<Task<()>>,
    remote_endpoint_input: Entity<InputState>,
    remote_token_input: Entity<InputState>,
    remote_image_input: Entity<InputState>,
    remote_repo_input: Entity<InputState>,
    remote_sandboxes: Vec<pi_agent_core::RemoteSandboxInfo>,
    remote_busy: bool,
    remote_notice: String,
    remote_files_cache: Vec<String>,
    remote_full_diff_cache: String,
    remote_file_preview_loading: bool,
    automation_gh_notice: String,
    update_repo_input: Entity<InputState>,
    update_checking: bool,
    update_downloading: bool,
    update_info: Option<pi_agent_core::UpdateCheckResult>,
    update_notice: String,
    update_downloaded_path: Option<PathBuf>,
    extra_repo_input: Entity<InputState>,
    multi_root_statuses: Vec<pi_agent_core::MultiRootRepoStatus>,
    multi_root_busy: bool,
    multi_root_notice: String,
    doc_url_input: Entity<InputState>,
    doc_slug_input: Entity<InputState>,
    cached_docs: Vec<pi_agent_core::CachedDocEntry>,
    doc_cache_busy: bool,
    doc_cache_notice: String,
    ws_search_query_input: Entity<InputState>,
    ws_search_path_input: Entity<InputState>,
    ws_search_regex: bool,
    ws_search_case: bool,
    ws_search_hybrid: bool,
    ws_index_stats: Option<pi_agent_core::IndexSyncStats>,
    ws_hybrid_results: Vec<pi_agent_core::CodeSearchHit>,
    ws_search_results: Vec<pi_agent_core::SearchMatch>,
    ws_search_busy: bool,
    ws_search_notice: String,
    custom_prompts: Vec<pi_agent_core::CustomPromptTemplate>,
    prompt_name_input: Entity<InputState>,
    prompt_desc_input: Entity<InputState>,
    prompt_body_input: Entity<TextareaState>,
    prompt_library_open: bool,
    prompt_selected_idx: Option<usize>,
    prompt_var_inputs: Vec<(String, Entity<InputState>)>,
    prompt_new_name_input: Entity<InputState>,
    prompt_new_desc_input: Entity<InputState>,
    prompt_notice: String,
    subagent_name_input: Entity<InputState>,
    subagent_desc_input: Entity<InputState>,
    subagent_tools_input: Entity<InputState>,
    subagent_prompt_input: Entity<TextareaState>,
    subagent_notice: String,
    gh_workflow_runs: Vec<github::GhWorkflowRun>,
    gh_actions_notice: String,
    voice_cli_input: Entity<InputState>,
    voice_model_input: Entity<InputState>,
    voice_lang_input: Entity<InputState>,
    voice_download_busy: bool,
    voice_notice: String,
    preview_edit_mode: bool,
    preview_edit_input: Entity<TextareaState>,
    preview_save_notice: String,
    dev_server: Arc<pi_agent_core::DevServerManager>,
    agent_process_manager: Arc<pi_agent_core::ProcessManager>,
    dev_server_cmd_input: Entity<InputState>,
    dev_server_presets: Vec<pi_agent_core::DevServerPreset>,
    dev_server_poll_task: Option<Task<()>>,
    dev_server_notice: String,
    review_git_tools_open: bool,
    stash_msg_input: Entity<InputState>,
    clone_repo_input: Entity<InputState>,
    clone_repo_open: bool,
    clone_repo_busy: bool,
    clone_repo_notice: String,
    shortcut_action_selected: String,
    shortcut_key_input: Entity<InputState>,
    shortcut_notice: String,
    direct_remote_target_input: Entity<InputState>,
    direct_remote_dir_input: Entity<InputState>,
    direct_remote_port_input: Entity<InputState>,
    direct_remote_key_input: Entity<InputState>,
    direct_remote_busy: bool,
    direct_remote_notice: String,
    side_chat_open: bool,
    side_chat_messages: Vec<pi_agent_core::Message>,
    side_chat_input: Entity<InputState>,
    side_chat_busy: bool,
    side_chat_error: Option<String>,
    side_chat_task: Option<Task<()>>,
    review_all_files_mode: bool,
    review_collapsed_files: HashSet<String>,
    review_all_diffs: HashMap<String, Vec<review::DiffHunk>>,
    terminal_action_editor_open: bool,
    terminal_action_label_input: Entity<InputState>,
    terminal_action_cmd_input: Entity<InputState>,
    prompt_history_cursor: Option<usize>,
    prompt_history_stashed_draft: String,
    vim_normal_mode: bool,
    composer_undo_stack: Vec<String>,
    skill_record_open: bool,
    skill_record_name_input: Entity<InputState>,
    skill_record_desc_input: Entity<InputState>,
    skill_record_notice: String,
    mcp_catalog_category: String,
    mcp_registry_search_input: Entity<InputState>,
    mcp_registry_results: Vec<pi_agent_core::mcp::McpCatalogEntry>,
    mcp_registry_loading: bool,
    mcp_registry_notice: String,
    marketplace_repo_input: Entity<InputState>,
    marketplace_search_input: Entity<InputState>,
    marketplace_kind_filter: Option<pi_agent_core::marketplace::MarketplaceItemKind>,
    marketplace_index: Option<pi_agent_core::marketplace::MarketplaceIndex>,
    marketplace_loading: bool,
    marketplace_notice: String,
    marketplace_installing_id: Option<String>,
    browser_cdp_url_input: Entity<InputState>,
    browser_cdp_probe: Option<pi_agent_core::ChromeCdpProbe>,
    browser_cdp_notice: String,
    gh_review_event: github::PrReviewEvent,
    gh_review_body_input: Entity<InputState>,
    session_linked_issues: HashMap<String, u64>,
    file_preview_pdf: Option<pi_agent_core::PdfPreview>,
    codex_plugins: Option<pi_agent_core::CodexPluginSnapshot>,
    #[allow(dead_code)]
    codex_plugin_notice: String,
    #[allow(dead_code)]
    codex_plugin_busy: bool,
    codex_ecosystem_refreshing: bool,
    has_external_codex_dir: bool,
    #[allow(dead_code)]
    codex_marketplace_url_input: Entity<InputState>,
    codex_approval_rules: Vec<pi_agent_core::ApprovalRule>,
    local_memories: Vec<pi_agent_core::MemoryItem>,
    memory_title_input: Entity<InputState>,
    memory_content_input: Entity<InputState>,
    memory_search_input: Entity<InputState>,
    memory_editing_id: Option<String>,
    memory_edit_title_input: Entity<InputState>,
    memory_edit_content_input: Entity<InputState>,
    memory_scope_workspace: bool,
    memory_notice: String,
    personality_note_input: Entity<InputState>,
    local_llm_providers: Vec<pi_agent_core::DiscoveredLocalProvider>,
    local_llm_scanning: bool,
    local_llm_notice: String,
    thread_find_open: bool,
    thread_find_input: Entity<InputState>,
    thread_find_cursor: usize,
    review_image_path: Option<String>,
    review_image_before: Option<Arc<gpui_kit::Image>>,
    review_image_after: Option<Arc<gpui_kit::Image>>,
    wt_setup_editor_open: bool,
    wt_setup_script_input: Entity<TextareaState>,
    wt_setup_notice: String,
    git_hook_status: pi_agent_core::git_hooks::LocalGitHookStatus,
    git_hook_cmd_input: Entity<InputState>,
    git_hook_secrets: bool,
    git_hook_notice: String,
    sidebar_tag_filter: Option<String>,
    tag_editor_session_id: Option<String>,
    tag_input: Entity<InputState>,
    sidebar_batch_mode: bool,
    sidebar_selected_ids: HashSet<String>,
    ai_review_findings: Vec<pi_agent_core::AiReviewFinding>,
    ai_review_session_id: Option<String>,
    ai_review_notice: String,
    review_highlight_line: Option<(String, usize)>,
    editing_rewind_files: bool,
    preview_snapshot_bytes: Option<Vec<u8>>,
    preview_snapshot_image: Option<Arc<gpui_kit::Image>>,
    preview_pins: Vec<pi_agent_core::VisualPin>,
    preview_pin_note_input: Entity<InputState>,
    preview_pin_x_input: Entity<InputState>,
    preview_pin_y_input: Entity<InputState>,
    split_session_id: Option<String>,
    split_scroll: ScrollHandle,
    split_composer_input: Entity<TextareaState>,
    ide_context: Option<pi_agent_core::IdeContextSnapshot>,
    ide_context_attached: bool,
    ide_bridge_notice: String,
    cross_import_notice: String,
    cross_import_busy: bool,
    pr_create_open: bool,
    pr_title_input: Entity<InputState>,
    pr_body_input: Entity<TextareaState>,
    pr_base_input: Entity<InputState>,
    pr_draft_mode: bool,
    pr_merge_strategy: github::PrMergeStrategy,
    active_pr_diff_number: Option<u64>,
    active_pr_diff_files: Vec<(String, String)>,
    active_pr_diff_selected: Option<String>,
    budget_daily_input: Entity<InputState>,
    budget_session_input: Entity<InputState>,
    budget_auto_input: Entity<InputState>,
    route_subagent_input: Entity<InputState>,
    route_compact_input: Entity<InputState>,
    route_summary_input: Entity<InputState>,
    route_fallback_input: Entity<InputState>,
    dlp_redacted_count: usize,
    budget_notice: String,
    mcp_inspector_server_id: Option<String>,
    mcp_inspector_tool_input: Entity<InputState>,
    mcp_inspector_args_input: Entity<TextareaState>,
    mcp_inspector_output: String,
    mcp_secret_env_key_input: Entity<InputState>,
    mcp_secret_name_input: Entity<InputState>,
    stash_diff_preview: String,
    automation_runs: Vec<desktop_state::AutomationRunRecord>,
    automation_run_starts: HashMap<String, u64>,
    best_of_n: usize,
    arena_models_input: Entity<InputState>,
    active_arena: Option<desktop_state::ArenaRun>,
    preview_url_input: Entity<InputState>,
    preview_viewport: pi_agent_core::PreviewViewport,
    preview_console_errors: Vec<String>,
    preview_failed_requests: Vec<String>,
    preview_last_dom_hit: Option<pi_agent_core::CdpDomHit>,
    preview_canvas_bounds: Arc<std::sync::Mutex<Option<gpui::Bounds<Pixels>>>>,
    preview_cdp_busy: bool,
    cli_handoff_notice: String,
    audit_entries: Vec<pi_agent_core::AuditLogEntry>,
    audit_filter_input: Entity<InputState>,
    audit_notice: String,
    automation_trigger_kind: desktop_state::AutomationTriggerKind,
    automation_trigger_filter_input: Entity<InputState>,
    automation_reuse_thread: bool,
    automation_watch_fingerprint: u64,
    automation_git_head: String,
    follow_up_queues: HashMap<String, Vec<desktop_state::QueuedPromptItem>>,
    ide_ext_statuses: Vec<pi_agent_core::IdeExtensionStatus>,
    terminal_search_input: Entity<InputState>,
    terminal_split_tab_id: Option<String>,
    terminal_pty_focus: FocusHandle,
    review_custom_base_ref: Option<String>,
    review_inline_edit_open: bool,
    review_inline_editor_input: Entity<TextareaState>,
    team_config_notice: String,
    gist_sync_dirty_at: Option<u64>,
    github_skill_repo_input: Entity<InputState>,
    github_skill_results: Vec<pi_agent_core::GitHubSkillEntry>,
    github_skill_busy: bool,
    github_skill_notice: String,
    codex_shell_env_policy: pi_agent_core::CodexShellEnvPolicy,
    codex_shell_env_from_managed: bool,
    codex_model_catalog: Vec<pi_agent_core::CodexModelCatalogEntry>,
    codex_model_catalog_from_managed: bool,
    codex_memory_overview: Option<pi_agent_core::CodexMemoryOverview>,
    preview_mode: PreviewInteractionMode,
    preview_live_auto_refresh: bool,
    preview_type_input: Entity<InputState>,
    pending_mcp_elicitation: Option<PendingMcpElicitation>,
    pending_mcp_sampling: Option<PendingMcpSampling>,
    mcp_elicitation_input: Entity<InputState>,
    mcp_resource_preview: Option<(String, String, String)>,
    subagent_steer_target: Option<(String, String)>,
    subagent_steer_input: Entity<InputState>,
    last_provider_telemetry: Option<pi_agent_core::ProviderRateLimitInfo>,
    workspace_symbols: Vec<workbench::mentions::WorkspaceSymbol>,
    lsp_manager: Option<Arc<pi_agent_core::lsp::LspManager>>,
    lsp_servers: Vec<pi_agent_core::lsp::LspServerStatus>,
    lsp_diagnostics: Vec<pi_agent_core::lsp::LspDiagnostic>,
    lsp_loading: bool,
    context_xray_open: bool,
    disabled_instruction_labels: HashSet<String>,
    context_include_skills: bool,
    context_include_memories: bool,
    detected_devcontainer: Option<pi_agent_core::DevContainerSpec>,
    devcontainer_busy: bool,
    native_webview: Arc<native_webview::NativeWebViewController>,
    native_tray: Arc<native_tray::NativeTrayController>,
    native_helper_poller: Option<Task<()>>,
    blame_visible: bool,
    blame_lines: Vec<review::GitBlameLine>,
    git_graph_entries: Vec<review::GitGraphEntry>,
    git_reflog_entries: Vec<review::GitReflogEntry>,
    git_history_subtab: u8,
    #[allow(dead_code)]
    expanded_turn_diffs: HashSet<String>,
    expanded_compaction_ids: HashSet<String>,
    web_search_searxng_input: Entity<InputState>,
    web_search_brave_input: Entity<InputState>,
    web_search_tavily_input: Entity<InputState>,
    expanded_tools: HashSet<String>,
    #[allow(dead_code)]
    hovered_message: Option<String>,
    #[allow(dead_code)]
    hovered_reasoning: Option<String>,
    #[allow(dead_code)]
    hovered_tool: Option<String>,
    copied_message: Option<String>,
    message_feedback: HashMap<String, MessageFeedback>,
    agent: Arc<PiAgent>,
    workflow_controls: pi_agent_core::workflow_control::WorkflowControls,
    input_state: Entity<TextareaState>,
    voice_input: Arc<voice_input::VoiceInputController>,
    voice_status: voice_input::VoiceStatus,
    voice_prefix: Option<String>,
    whisper_status: voice_input::WhisperBinaryStatus,
    audio_transcribing: bool,
    skill_eval_target_id: String,
    skill_eval_input: Entity<TextareaState>,
    skill_eval_report: Option<pi_agent_core::SkillEvalReport>,
    settings_general_language: Entity<SelectState<settings::SettingsChoices>>,
    settings_engine: Entity<SelectState<settings::SettingsChoices>>,
    settings_auth_provider: Entity<SelectState<settings::SettingsChoices>>,
    settings_appearance_theme: Entity<SelectState<settings::SettingsChoices>>,
    settings_footer_language: Entity<SelectState<settings::SettingsChoices>>,
    settings_footer_theme: Entity<SelectState<settings::SettingsChoices>>,
    settings_base_input: Entity<InputState>,
    settings_key_input: Entity<InputState>,
    settings_model_input: Entity<InputState>,
    settings_font_input: Entity<InputState>,
    agentconfig_password_input: Entity<InputState>,
    agentconfig_backup_password_input: Entity<InputState>,
    agentconfig_url_input: Entity<InputState>,
    agentconfig_model_select: Entity<SelectState<Vec<SharedString>>>,
    search_input: Entity<InputState>,
    skill_search_input: Entity<InputState>,
    shortcut_search_input: Entity<InputState>,
    selected_nav: &'static str,
    show_settings: bool,
    settings_section: settings::Section,
    settings_expanded_cards: HashSet<&'static str>,
    #[allow(dead_code)]
    extensions_tab: usize,
    #[allow(dead_code)]
    usage_tab: usize,
    #[allow(dead_code)]
    channel_advanced_open: bool,
    #[allow(dead_code)]
    oauth_panel_open: bool,
    #[allow(dead_code)]
    codex_sync_drawer_open: bool,
    #[allow(dead_code)]
    subagent_form_open: bool,
    #[allow(dead_code)]
    custom_prompt_form_open: bool,
    #[allow(dead_code)]
    rule_form_open: bool,
    #[allow(dead_code)]
    hook_form_open: bool,
    #[allow(dead_code)]
    shortcut_editor_open: bool,
    #[allow(dead_code)]
    update_repo_editor_open: bool,
    sidebar_visible: bool,
    search_open: bool,
    task_filter: workbench::TaskFilter,
    nav_back_stack: Vec<String>,
    nav_forward_stack: Vec<String>,
    show_onboard_banner: bool,
    show_powershell_upgrade_banner: bool,
    show_quick_actions: bool,
    powershell_info: installer::windows_tools::PowerShellInfo,
    coreutils_status: installer::windows_tools::CoreutilsStatus,
    language: Language,
    theme_preference: ThemePreference,
    preferences: desktop_state::Preferences,
    api_base: String,
    api_key: String,
    model_identifier: String,
    settings_saved: bool,
    settings_error: String,
    agentconfig_pending_raw: Option<String>,
    agentconfig_pending_preview: Option<pi_agent_core::agent_config::AgentConfigPreview>,
    agentconfig_resolved_import: Option<pi_agent_core::agent_config::ImportedConfig>,
    agentconfig_status: String,
    agentconfig_utility_status: String,
    agentconfig_backup_expanded: bool,
    agentconfig_configurations: Vec<agentconfig_sources::Configuration>,
    agentconfig_pending_source: Option<String>,
    agentconfig_source_checked_at: Option<u64>,
    agentconfig_pending_target: Option<String>,
    agentconfig_pending_original: Option<String>,
    agentconfig_fetch_generation: u64,
    agentconfig_fetching: bool,
    agentconfig_fetch_abort: Option<tokio::task::AbortHandle>,
    agentconfig_remove_target: Option<String>,
    codex_import_discovery: Option<pi_agent_core::codex_import::CodexDiscovery>,
    codex_import_selected_projects: HashSet<PathBuf>,
    codex_import_relocations: HashMap<PathBuf, PathBuf>,
    codex_import_include_archived: bool,
    codex_import_include_exec: bool,
    codex_import_update_existing: bool,
    codex_import_full_migration: bool,
    codex_import_scanning: bool,
    codex_import_running: bool,
    codex_import_status: String,
    codex_import_error: String,
    codex_import_candidate: Option<pi_agent_core::codex_config::CodexImportedConfig>,
    provider_registry_store: pi_agent_core::provider_registry::ProviderRegistryStore,
    provider_registry: pi_agent_core::provider_registry::ProviderRegistry,
    provider_tab: settings::ProviderTab,
    account_label_input: Entity<InputState>,
    account_oauth_provider: Entity<SelectState<settings::SettingsChoices>>,
    channel_form_open: bool,
    channel_editing_id: Option<String>,
    channel_name_input: Entity<InputState>,
    channel_base_input: Entity<InputState>,
    channel_key_input: Entity<InputState>,
    channel_models_input: Entity<InputState>,
    channel_wire_api: pi_agent_core::provider_registry::WireApi,
    channel_fetching_id: Option<String>,
    model_search_input: Entity<InputState>,
    model_filter_source: settings::ModelFilter,
    custom_model_input: Entity<InputState>,
    custom_model_target: Option<pi_agent_core::provider_registry::ModelSource>,
    codex_candidate_homes: Vec<PathBuf>,
    codex_workspace_unimported: usize,
    codex_auto_sync_dismissed: bool,
    codex_last_fingerprint: u64,
    codex_last_sync_at: Option<u64>,
    _codex_sync_watcher: Option<Task<()>>,
    status_message: String,
    tokens_used: usize,
    is_executing: bool,
    run_error: Option<String>,
    run_stopped: bool,
    run_generation: u64,
    active_runs: HashMap<String, execution::ActiveRun>,
    unread_completed_sessions: HashSet<String>,
    session_always_approved_tools: HashMap<String, HashSet<String>>,
    active_automation_tool: Option<automation_ui::ActiveAutomationTool>,
    floating_hud_window: Option<WindowHandle<floating_hud::FloatingHudView>>,
    floating_hud_state: Option<Arc<std::sync::Mutex<floating_hud::HudSnapshot>>>,
    floating_hud_stop_tx: tokio::sync::mpsc::UnboundedSender<()>,
    permissions_report: pi_agent_core::tools::desktop::DesktopPermissionsReport,
    permissions_notice: String,
    permissions_poll_task: Option<Task<()>>,
    _global_abort_hotkey: automation_ui::GlobalAbortHotkey,
    mcp_manager: Arc<pi_agent_core::mcp::McpManager>,
    tool_image_cache: std::cell::RefCell<HashMap<String, Arc<gpui_kit::Image>>>,
    runtime: tokio::runtime::Runtime,
    skill_registry: SkillRegistry,
    skill_category: Option<SkillCategory>,
    workspace_files: Vec<String>,
    workspace_files_loaded: bool,
    workspace_files_loading: bool,
    _store: Arc<std::sync::Mutex<desktop_state::Store>>,
    save_worker: desktop_state::SaveWorker,
    fts_index: Option<Arc<fts_index::FtsIndex>>,
    session_store: Option<Arc<session_store::SessionStore>>,
    search_fts_cache:
        std::cell::RefCell<Option<(String, Vec<pi_agent_core::TranscriptSearchHit>)>>,
    search_memory_cache:
        std::cell::RefCell<Option<(String, u64, Vec<pi_agent_core::TranscriptSearchHit>)>>,
    externalized_session_ids: HashSet<String>,
    last_saved_session_sigs: HashMap<String, u64>,
    last_saved_watermarks: HashMap<String, interactions::SavedSessionWatermark>,
    removed_session_ids: HashSet<String>,
    storage_error: String,
    storage_read_failed: bool,
    save_task: Option<Task<()>>,
    root_focus: FocusHandle,
    transcript_focus: FocusHandle,
    #[allow(dead_code)]
    scroll: ScrollHandle,
    scroll_pinned: bool,
    scroll_memory: HashMap<String, (gpui::ListState, bool)>,
    transcript_list: gpui::ListState,
    transcript_list_sync: std::cell::Cell<(u64, usize, usize, usize)>,
    file_preview_scroll: gpui::UniformListScrollHandle,
    terminal_pty_scroll: gpui::UniformListScrollHandle,
    terminal_split_scroll: gpui::UniformListScrollHandle,
    terminal_last_ver: std::cell::Cell<(u64, u64)>,
    terminal_split_last_ver: std::cell::Cell<(u64, u64)>,
    review_diff_list: gpui::ListState,
    review_diff_list_sig: std::cell::Cell<u64>,
    transcript_visible_limit: usize,
    transcript_window_anchor: Option<usize>,
    user_msg_height_cache: UserMsgHeightCache,
    assistant_segment_cache: AssistantSegmentCache,
    last_synced_theme: std::cell::Cell<Option<(bool, i32)>>,
    context_usage_cache: ContextUsageCache,
    thread_find_cache: ThreadFindCache,
    context_instructions_cache: ContextInstructionsCache,
    context_xray_cache: ContextXrayCache,
    activity_usage_cache: ActivityUsageCache,
    transcript_window_cache: std::cell::RefCell<Option<Arc<workbench::CachedTranscriptWindow>>>,
    team_config_exists_cache: TeamConfigExistsCache,
    #[allow(dead_code)]
    install_info_cache: InstallInfoCache,
    #[allow(dead_code)]
    review_diff_cache: std::cell::RefCell<Option<panels::CachedReviewDiff>>,
    file_preview_cache: std::cell::RefCell<Option<panels::CachedFilePreview>>,
    file_tree_cache: std::cell::RefCell<Option<panels::CachedFileTree>>,
    composer_view: Option<Entity<sub_views::ComposerView>>,
    terminal_view: Option<Entity<sub_views::TerminalDrawerView>>,
    review_pane_view: Option<Entity<sub_views::ReviewPaneView>>,
    sidebar_view: Option<Entity<sub_views::SidebarView>>,
    transcript_view: Option<Entity<sub_views::TranscriptView>>,
    #[allow(dead_code)]
    cross_tool_rules_cache: CrossToolRulesCache,
    tool_output_scroll: std::cell::RefCell<HashMap<String, ScrollHandle>>,
    reasoning_scroll_follow:
        std::cell::RefCell<HashMap<String, std::rc::Rc<std::cell::Cell<bool>>>>,
    workflow_scroll: std::cell::RefCell<HashMap<String, workflow_timeline::Viewport>>,
    workflow_card_focus: std::cell::RefCell<HashMap<String, FocusHandle>>,
    message_action_focus: std::cell::RefCell<HashMap<String, FocusHandle>>,
    reasoning_summary_rolls: std::cell::RefCell<HashMap<String, workbench::ReasoningSummaryRoll>>,
    /// Deadline of the detached hold timer. A later render must not schedule a second wake for the same slot.
    reasoning_roll_wake: std::cell::RefCell<Option<std::time::Instant>>,
    _subscriptions: Vec<Subscription>,
    automations: Vec<desktop_state::Automation>,
    automation_name: Entity<InputState>,
    automation_prompt: Entity<TextareaState>,
    automation_minutes: Entity<InputState>,
    automation_form: bool,
    automation_editing: Option<String>,
    automation_error: String,
    timer: Option<Task<()>>,
    /// Wakes the empty draft when the local greeting hour changes.
    greeting_refresh: std::cell::RefCell<Option<Task<()>>>,
    copy_reset: std::cell::RefCell<Option<Task<()>>>,
    #[cfg(feature = "nsh-ui")]
    nsh_surfaces: std::cell::RefCell<nsh_runtime::NshSurfaceCache>,
    #[cfg(feature = "nsh-ui")]
    _nsh_submission_poll: Option<Task<()>>,
}

#[allow(dead_code)]
fn mask_api_key(key: &str, language: Language) -> String {
    if key.trim().is_empty() {
        match language {
            Language::Chinese => "未配置",
            Language::English => "Not configured",
        }
        .into()
    } else {
        "••••••••".into()
    }
}
impl PiDesktopApp {
    pub(crate) fn cached_tool_image(
        &self,
        key: &str,
        attachment: &pi_agent_core::ImageAttachment,
    ) -> Option<Arc<gpui_kit::Image>> {
        if let Some(existing) = self.tool_image_cache.borrow().get(key).cloned() {
            return Some(existing);
        }
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&attachment.data_base64)
            .ok()?;
        if bytes.is_empty() {
            return None;
        }
        let fmt = if attachment.mime_type.eq_ignore_ascii_case("image/jpeg")
            || attachment.mime_type.eq_ignore_ascii_case("image/jpg")
        {
            gpui_kit::ImageFormat::Jpeg
        } else {
            gpui_kit::ImageFormat::Png
        };
        let image = Arc::new(gpui_kit::Image::from_bytes(fmt, bytes));
        let mut cache = self.tool_image_cache.borrow_mut();
        if cache.len() >= 64 {
            cache.clear();
        }
        cache.insert(key.to_string(), image.clone());
        Some(image)
    }

    fn ui_text(&self, base: f32) -> Pixels {
        px(desktop_state::ui_text_px(
            base,
            self.preferences.ui_font_size_px,
        ))
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let workspace_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self::for_workspace(workspace_dir, false, None, window, cx)
    }

    fn for_workspace(
        workspace_dir: PathBuf,
        start_task: bool,
        runtime_key: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let identity = AppIdentity::from_environment();
        let store = desktop_state::Store::for_workspace(&workspace_dir);
        let (mut meta, active_session_opt, legacy_sessions, externalized_session_ids, storage_error) =
            match store.load_metadata_and_active() {
                Ok((meta, active, legacy, externalized)) => {
                    (meta, active, legacy, externalized, String::new())
                }
                Err(error) => (
                    desktop_state::SavedDesktopMeta::default(),
                    None,
                    HashMap::new(),
                    HashSet::new(),
                    format!("History could not be read: {error}"),
                ),
            };
        let mut initial_sessions: HashMap<String, Session> = if !legacy_sessions.is_empty() {
            legacy_sessions
        } else if let Some(active) = active_session_opt {
            let mut map = HashMap::new();
            map.insert(active.id.clone(), active);
            map
        } else {
            HashMap::new()
        };
        let last_saved_session_sigs: HashMap<String, u64> = initial_sessions
            .iter()
            .map(|(id, s)| (id.clone(), interactions::session_change_sig(s)))
            .collect();
        let last_saved_watermarks: HashMap<String, interactions::SavedSessionWatermark> =
            initial_sessions
                .iter()
                .map(|(id, s)| (id.clone(), interactions::SavedSessionWatermark::for_session(s)))
                .collect();
        let fts_index = fts_index::FtsIndex::open(&store.state_dir())
            .map(Arc::new)
            .map_err(|err| tracing::warn!("Failed opening FTS5 search index: {err}"))
            .ok();
        let session_store = session_store::SessionStore::open_default()
            .map(Arc::new)
            .map_err(|err| tracing::warn!("Failed opening SQLite session store: {err}"))
            .ok();
        if let Some(ref sql_store) = session_store {
            let ws_key = workspace_dir.to_string_lossy().into_owned();
            let existing_list: Vec<Session> = initial_sessions.values().cloned().collect();
            let _ = sql_store.migrate_if_empty(&existing_list, &ws_key);
            if let Ok(db_sessions) = sql_store.load_workspace_sessions(&ws_key) {
                for s in db_sessions {
                    let replace = initial_sessions.get(&s.id).is_none_or(|cur| {
                        s.updated_at > cur.updated_at
                            || (s.updated_at == cur.updated_at
                                && s.messages.len() > cur.messages.len())
                    });
                    if replace {
                        initial_sessions.insert(s.id.clone(), s);
                    }
                }
            }
        }
        let store = Arc::new(std::sync::Mutex::new(store));
        let save_worker = desktop_state::SaveWorker::spawn_with_fts(store.clone(), fts_index.clone());
        workflow_view::migrate_disclosure_keys(&mut meta.expanded_tools, &meta.task_states);
        let now_ts = desktop_state::now();
        for job in &mut meta.automations {
            if job.enabled && job.next_run <= now_ts {
                job.next_run = job.next_run_after(now_ts);
            }
        }
        for state in meta.task_states.values_mut() {
            state.queue_paused = true;
            for workflow in &mut state.workflows {
                workflow.interrupt();
            }
        }
        for session in initial_sessions.values_mut() {
            if !session.engine.is_compiled() {
                session.set_engine(EngineKind::default());
            }
            execution::reconcile_interrupted_tools(&mut session.messages);
        }
        let saved = desktop_state::SavedDesktop {
            preferences: meta.preferences,
            sessions: initial_sessions,
            task_states: meta.task_states,
            active_id: meta.active_id,
            drafts: meta.drafts,
            draft_skills: meta.draft_skills,
            draft_files: meta.draft_files,
            draft_images: meta.draft_images,
            plan_mode_sessions: meta.plan_mode_sessions,
            expanded_tools: meta.expanded_tools,
            automations: meta.automations,
            automation_inbox: meta.automation_inbox,
            automation_runs: meta.automation_runs,
            project_overrides: meta.project_overrides,
            approval_rules: meta.approval_rules,
            project_approval_rules: meta.project_approval_rules,
            lifecycle_hooks: meta.lifecycle_hooks,
            disabled_skills: meta.disabled_skills,
            usage_ledger: meta.usage_ledger,
            agentconfig_configurations: meta.agentconfig_configurations,
        };
        let mut session_summaries = meta.session_summaries;
        for (id, s) in &saved.sessions {
            session_summaries
                .entry(id.clone())
                .or_insert_with(|| desktop_state::SessionSummary::from_session(s));
        }
        let mut saved = saved;
        saved.skip_missed_automations(desktop_state::now());
        let mut preferences = saved.preferences.clone();
        if !preferences.engine.is_compiled() {
            preferences.engine = EngineKind::default();
            preferences.policy_profile = PolicyProfile::default();
        }
        let language = preferences.language;
        let api_base = std::env::var("OPENAI_BASE_URL")
            .ok()
            .or(preferences.api_base.clone())
            .unwrap_or_else(|| "https://token.sensenova.cn/v1".into());
        let credential_store = CredentialStore::new(CredentialStore::default_path());
        let oauth_token = preferences
            .auth_provider
            .filter(|provider| provider.supplies_model_credential())
            .and_then(|provider| {
                credential_store
                    .load()
                    .ok()
                    .and_then(|records| records.get(&provider).cloned())
                    .map(|record| record.access_token)
            });
        let stored_api_key = if preferences.auth_provider.is_none() {
            credential_store
                .load_api_key()
                .ok()
                .flatten()
                .filter(|record| record.matches_api_base(&api_base))
                .map(|record| record.api_key)
        } else {
            None
        };
        let api_key = runtime_key.unwrap_or_else(|| {
            let configured = preferences.startup_api_key(
                std::env::var("SENSENOVA_API_KEY")
                    .or_else(|_| std::env::var("OPENAI_API_KEY"))
                    .ok(),
            );
            if !configured.trim().is_empty() {
                configured
            } else if let Some(stored) = stored_api_key.filter(|key| !key.trim().is_empty()) {
                stored
            } else {
                oauth_token.unwrap_or_default()
            }
        });
        let need_codex_import_probe =
            api_key.trim().is_empty() && !preferences.codex_import_prompt_dismissed;
        let codex_import_candidate = None;
        let mut model_identifier = preferences.model.clone();
        let mut api_base = api_base;
        let mut api_key = api_key;
        let provider_registry_store =
            pi_agent_core::provider_registry::ProviderRegistryStore::for_root(
                desktop_state::state_root(),
            );
        let mut provider_registry = provider_registry_store.load().unwrap_or_default();
        if provider_registry.accounts.is_empty()
            && provider_registry.channels.is_empty()
            && provider_registry.models.is_empty()
        {
            provider_registry.migrate_from_legacy(
                &api_base,
                &model_identifier,
                preferences.auth_provider,
                &credential_store,
                MODELS,
            );
            let _ = provider_registry_store.save(&provider_registry);
        }
        if let Some(target) = provider_registry.resolve_active_target(
            &credential_store,
            (!api_key.trim().is_empty()).then_some(api_key.as_str()),
        ) {
            model_identifier = target.model_id;
            api_base = target.base_url;
            if let Some(token) = target.bearer_token.filter(|t| !t.trim().is_empty()) {
                api_key = token;
            }
        }
        let t = language.text();
        let account_label_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_account_label)
        });
        let account_oauth_provider = cx.new(|cx| {
            SelectState::new(
                settings::settings_choices(settings::oauth_only_provider_labels(language)),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let channel_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_channel_name)
        });
        let channel_base_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://api.example.com/v1"));
        let channel_key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(t.api_key_placeholder)
        });
        let channel_models_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_channel_models)
        });
        let model_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_model_search)
        });
        let custom_model_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_custom_model)
        });
        let custom_model_target = provider_registry
            .channels
            .first()
            .map(|c| pi_agent_core::provider_registry::ModelSource::Channel {
                channel_id: c.id.clone(),
            })
            .or_else(|| {
                provider_registry
                    .accounts
                    .first()
                    .map(|a| pi_agent_core::provider_registry::ModelSource::ProviderPool {
                        provider: a.provider,
                    })
            });
        let agent = Arc::new(PiAgent::new(workspace_dir.clone(), ModelConfig::default()));
        let input_state = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 8)
                .submit_on_enter(true)
                .placeholder(language.text().input_placeholder_for(&identity))
        });
        let mut voice_cfg = voice_input::VoiceInputConfig::from_environment();
        if !preferences.voice_cli_path.trim().is_empty() {
            voice_cfg.binary_path = PathBuf::from(preferences.voice_cli_path.trim());
        }
        if !preferences.voice_model_path.trim().is_empty() {
            voice_cfg.model_path = Some(PathBuf::from(preferences.voice_model_path.trim()));
        }
        if !preferences.voice_language.trim().is_empty() {
            voice_cfg.language = preferences.voice_language.trim().to_string();
        }
        let whisper_status = voice_input::detect_whisper_cli(&voice_cfg.binary_path);
        let voice_input = Arc::new(voice_input::VoiceInputController::new(voice_cfg));
        let skill_eval_target_id = agent
            .skills
            .all()
            .first()
            .map(|s| s.id.clone())
            .unwrap_or_default();
        let skill_eval_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 6)
                .placeholder("+ positive test prompt\n- negative non-matching prompt")
        });
        let terminal_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_terminal_cmd));
        let review_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_review_search));
        let settings_general_language = cx.new(|cx| {
            SelectState::new(
                settings::settings_choices(vec!["中文".into(), "English".into()]),
                Some(IndexPath::new(if language == Language::Chinese {
                    0
                } else {
                    1
                })),
                window,
                cx,
            )
        });
        let settings_appearance_theme = cx.new(|cx| {
            SelectState::new(
                settings::settings_choices(settings::theme_labels(language)),
                Some(IndexPath::new(settings::theme_index(preferences.theme))),
                window,
                cx,
            )
        });
        let settings_engine = cx.new(|cx| {
            SelectState::new(
                settings::settings_choices(settings::engine_labels(language)),
                Some(IndexPath::new(settings::engine_index(preferences.engine))),
                window,
                cx,
            )
        });
        let settings_auth_provider = cx.new(|cx| {
            SelectState::new(
                settings::settings_choices(settings::auth_provider_labels(language)),
                Some(IndexPath::new(settings::auth_provider_index(
                    preferences.auth_provider,
                ))),
                window,
                cx,
            )
        });
        let settings_footer_language = cx.new(|cx| {
            SelectState::new(
                settings::settings_choices(vec!["中文".into(), "English".into()]),
                Some(IndexPath::new(if language == Language::Chinese {
                    0
                } else {
                    1
                })),
                window,
                cx,
            )
        });
        let settings_footer_theme = cx.new(|cx| {
            SelectState::new(
                settings::settings_choices(settings::theme_labels(language)),
                Some(IndexPath::new(settings::theme_index(preferences.theme))),
                window,
                cx,
            )
        });
        let settings_base_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://api.example.com/v1"));
        let settings_key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(language.text().api_key_placeholder)
        });
        let settings_model_input = cx.new(|cx| InputState::new(window, cx));
        let agentconfig_password_input = cx.new(|cx| InputState::new(window, cx).masked(true));
        let agentconfig_backup_password_input =
            cx.new(|cx| InputState::new(window, cx).masked(true));
        let agentconfig_url_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com/team.acfg"));
        let agentconfig_model_select =
            cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        let settings_font_input = cx.new(|cx| InputState::new(window, cx));
        settings_font_input.update(cx, |input, cx| {
            input.set_value(
                desktop_state::commit_ui_font_size(&preferences.ui_font_size_px.to_string(), 14)
                    .to_string(),
                window,
                cx,
            )
        });
        settings_base_input.update(cx, |input, cx| {
            input.set_value(api_base.clone(), window, cx)
        });
        settings_model_input.update(cx, |input, cx| {
            input.set_value(model_identifier.clone(), window, cx)
        });
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_search_tasks)
        });
        let skill_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.skills_search_placeholder)
        });
        let shortcut_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_search_shortcuts)
        });
        let rename_session_input = cx.new(|cx| InputState::new(window, cx));
        let review_comment_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_review_comment)
        });
        let review_commit_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_review_commit)
        });
        let review_pr_title_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_review_pr_title)
        });
        let palette_query = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_palette_query)
        });
        let automation_cron_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("0 9 * * *"));
        let rule_tool_input = cx.new(|cx| InputState::new(window, cx).placeholder("bash / *"));
        let rule_pattern_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("cargo test * / re:..."));
        let hook_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_hook_name));
        let hook_command_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("cargo check --quiet"));
        let hook_matcher_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("write_file|edit_file / *"));
        let sandbox_domains_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("github.com, *.npmjs.org, crates.io")
        });
        if !preferences.sandbox_allowed_domains.is_empty() {
            let joined = preferences.sandbox_allowed_domains.join(", ");
            sandbox_domains_input.update(cx, |input, cx| input.set_value(joined, window, cx));
        }
        let mcp_name_input = cx.new(|cx| InputState::new(window, cx).placeholder("GitHub MCP"));
        let mcp_command_or_url_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_mcp_command_or_url)
        });
        let mcp_args_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("-y @modelcontextprotocol/..."));
        let mcp_header_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Authorization=Bearer ..."));
        let skill_slug_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.skills_editor_slug_placeholder)
        });
        let skill_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.skills_editor_name_placeholder)
        });
        let skill_name_en_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t.skills_editor_name_en_placeholder)
        });
        let skill_desc_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.skills_editor_desc_placeholder)
        });
        let skill_desc_en_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t.skills_editor_desc_en_placeholder)
        });
        let skill_body_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(6, 12)
                .submit_on_enter(false)
        });
        let skill_github_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.skills_github_placeholder)
        });
        let user_question_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_user_question));
        let proxy_http_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("http://127.0.0.1:7890"));
        proxy_http_input.update(cx, |i, cx| {
            i.set_value(preferences.proxy.http_proxy.clone(), window, cx)
        });
        let proxy_https_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("http://127.0.0.1:7890"));
        proxy_https_input.update(cx, |i, cx| {
            i.set_value(preferences.proxy.https_proxy.clone(), window, cx)
        });
        let proxy_all_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("socks5://127.0.0.1:1080"));
        proxy_all_input.update(cx, |i, cx| {
            i.set_value(preferences.proxy.all_proxy.clone(), window, cx)
        });
        let proxy_gh_clone_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://gh-proxy.com/"));
        proxy_gh_clone_input.update(cx, |i, cx| {
            i.set_value(preferences.proxy.gh_clone_proxy.clone(), window, cx)
        });
        let proxy_gh_api_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://api.github.com"));
        proxy_gh_api_input.update(cx, |i, cx| {
            i.set_value(preferences.proxy.github_api_proxy.clone(), window, cx)
        });

        let gist_id_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_gist_id));
        gist_id_input.update(cx, |i, cx| {
            i.set_value(preferences.gist_sync.gist_id.clone(), window, cx)
        });
        let gist_passphrase_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(t.ph_gist_passphrase)
        });
        if let Ok(Some(saved_pass)) = credential_store.get_named_secret("gist_sync_passphrase") {
            gist_passphrase_input.update(cx, |i, cx| i.set_value(saved_pass, window, cx));
        }
        let gist_token_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(t.ph_gist_token)
        });
        if let Ok(Some(saved_tok)) = credential_store.get_named_secret("gist_sync_token") {
            gist_token_input.update(cx, |i, cx| i.set_value(saved_tok, window, cx));
        }

        let remote_endpoint_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("http://127.0.0.1:7433"));
        remote_endpoint_input.update(cx, |i, cx| {
            i.set_value(preferences.remote_sandbox.endpoint_url.clone(), window, cx)
        });
        let remote_token_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("SANDBOX_BEARER_TOKEN")
        });
        if let Ok(Some(rtok)) = credential_store.get_named_secret("remote_sandbox_token") {
            remote_token_input.update(cx, |i, cx| i.set_value(rtok, window, cx));
        }
        let remote_image_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("ubuntu:24.04"));
        remote_image_input.update(cx, |i, cx| {
            i.set_value(preferences.remote_sandbox.default_image.clone(), window, cx)
        });
        let remote_repo_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_remote_repo)
        });
        let update_repo_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_update_repo)
        });
        if !preferences.update_repo.trim().is_empty() {
            update_repo_input.update(cx, |i, cx| {
                i.set_value(preferences.update_repo.clone(), window, cx)
            });
        }
        let extra_repo_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_extra_repo)
        });
        let doc_url_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("https://docs.example.com/guide")
        });
        let doc_slug_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_doc_slug)
        });
        let initial_extra_roots: Vec<PathBuf> = saved
            .project_overrides
            .additional_workspaces
            .iter()
            .map(PathBuf::from)
            .collect();
        let multi_root_statuses =
            pi_agent_core::multi_root::inspect_additional_repos(&initial_extra_roots);
        let cached_docs = Vec::new();
        let ws_search_query_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_ws_search_query)
        });
        let ws_search_path_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_ws_search_path)
        });
        let custom_prompts = Vec::new();
        let prompt_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_prompt_name));
        let prompt_desc_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_prompt_desc));
        let prompt_body_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder(t.ph_prompt_body)
        });
        let prompt_new_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("team-review"));
        let prompt_new_desc_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Short description (optional)")
        });
        let subagent_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_subagent_name));
        let subagent_desc_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_subagent_desc));
        let subagent_tools_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_subagent_tools)
        });
        let subagent_prompt_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder(t.ph_subagent_prompt)
        });
        let voice_cli_input = cx.new(|cx| InputState::new(window, cx).placeholder("whisper-cli"));
        if !preferences.voice_cli_path.trim().is_empty() {
            voice_cli_input.update(cx, |i, cx| {
                i.set_value(preferences.voice_cli_path.clone(), window, cx)
            });
        }
        let voice_model_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("~/.codex-native/models/whisper/ggml-base-q5_1.bin")
        });
        if !preferences.voice_model_path.trim().is_empty() {
            voice_model_input.update(cx, |i, cx| {
                i.set_value(preferences.voice_model_path.clone(), window, cx)
            });
        }
        let voice_lang_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("auto / zh / en"));
        voice_lang_input.update(cx, |i, cx| {
            i.set_value(preferences.voice_language.clone(), window, cx)
        });
        let preview_edit_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(6, 20)
                .placeholder(t.ph_preview_edit)
        });
        let dev_server = Arc::new(pi_agent_core::DevServerManager::new());
        let agent_process_manager = Arc::new(pi_agent_core::ProcessManager::new());
        let dev_server_presets =
            pi_agent_core::dev_server::detect_dev_server_presets(&workspace_dir);
        let dev_server_cmd_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("npm run dev / cargo run"));
        if let Some(first_preset) = dev_server_presets.first() {
            dev_server_cmd_input.update(cx, |i, cx| {
                i.set_value(first_preset.command.clone(), window, cx)
            });
        }
        let stash_msg_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_stash_msg));
        let clone_repo_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_clone_repo)
        });
        let shortcut_key_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_shortcut_key));
        let direct_remote_target_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_direct_remote_target)
        });
        if !preferences.direct_remote.target.trim().is_empty() {
            direct_remote_target_input.update(cx, |i, cx| {
                i.set_value(preferences.direct_remote.target.clone(), window, cx)
            });
        }
        let direct_remote_dir_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("/workspace"));
        direct_remote_dir_input.update(cx, |i, cx| {
            i.set_value(preferences.direct_remote.remote_workdir.clone(), window, cx)
        });
        let direct_remote_port_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("22"));
        direct_remote_port_input.update(cx, |i, cx| {
            i.set_value(preferences.direct_remote.ssh_port.to_string(), window, cx)
        });
        let direct_remote_key_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_direct_remote_key)
        });
        if !preferences.direct_remote.identity_file.trim().is_empty() {
            direct_remote_key_input.update(cx, |i, cx| {
                i.set_value(preferences.direct_remote.identity_file.clone(), window, cx)
            });
        }
        let side_chat_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_side_chat)
        });
        let terminal_action_label_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_terminal_action_label));
        let terminal_action_cmd_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_terminal_action_cmd));
        let skill_record_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.skills_record_name_placeholder)
        });
        let skill_record_desc_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.skills_record_desc_placeholder)
        });
        let mcp_registry_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_mcp_registry_search));
        let marketplace_repo_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.market_repo_placeholder)
        });
        if !preferences.marketplace_repo.trim().is_empty() {
            marketplace_repo_input.update(cx, |i, cx| {
                i.set_value(preferences.marketplace_repo.clone(), window, cx)
            });
        }
        let marketplace_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.market_search_placeholder)
        });
        let marketplace_index = None;
        let browser_cdp_url_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("http://127.0.0.1:9222"));
        if !preferences.browser_cdp_url.trim().is_empty() {
            browser_cdp_url_input.update(cx, |i, cx| {
                i.set_value(preferences.browser_cdp_url.clone(), window, cx)
            });
        }
        let gh_review_body_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_gh_review_body));
        let codex_marketplace_url_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_codex_marketplace_url)
        });
        let local_memories =
            pi_agent_core::load_memories(&pi_agent_core::default_memory_store_path());
        let memory_title_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_memory_title));
        let memory_content_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_memory_content));
        let memory_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter memories..."));
        let memory_edit_title_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_memory_title));
        let memory_edit_content_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_memory_content));
        let personality_note_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.ph_personality_note)
        });
        if !preferences.custom_personality_note.trim().is_empty() {
            personality_note_input.update(cx, |i, cx| {
                i.set_value(preferences.custom_personality_note.clone(), window, cx)
            });
        }
        let thread_find_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_thread_find));
        let (_, wt_template) = pi_agent_core::worktree::read_worktree_setup_script(&workspace_dir);
        let wt_setup_script_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(5, 14)
                .placeholder("#!/bin/sh\n...")
        });
        wt_setup_script_input.update(cx, |i, cx| i.set_value(wt_template, window, cx));
        let git_hook_status = pi_agent_core::git_hooks::inspect_git_hooks(&workspace_dir);
        let git_hook_cmd_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_git_hook_cmd));
        let tag_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_tag_name));
        let preview_pin_note_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_preview_pin_note));
        let preview_pin_x_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("X (0-100%)");
            s.set_value("50", window, cx);
            s
        });
        let preview_pin_y_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("Y (0-100%)");
            s.set_value("50", window, cx);
            s
        });
        let split_composer_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 5)
                .placeholder(t.ph_split_composer)
        });
        let pr_title_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_pr_title));
        let pr_body_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder(t.ph_pr_body)
        });
        let pr_base_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("main");
            s.set_value("main", window, cx);
            s
        });
        let budget_daily_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(t.ph_budget_unlimited);
            if preferences.budget.daily_usd_limit > 0.0 {
                s.set_value(format!("{:.2}", preferences.budget.daily_usd_limit), window, cx);
            }
            s
        });
        let budget_session_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(t.ph_budget_unlimited);
            if preferences.budget.session_usd_limit > 0.0 {
                s.set_value(format!("{:.2}", preferences.budget.session_usd_limit), window, cx);
            }
            s
        });
        let budget_auto_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(t.ph_budget_unlimited);
            if preferences.budget.automation_usd_limit > 0.0 {
                s.set_value(format!("{:.2}", preferences.budget.automation_usd_limit), window, cx);
            }
            s
        });
        let route_subagent_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(t.ph_route_subagent);
            if !preferences.model_routing.subagent_model.trim().is_empty() {
                s.set_value(preferences.model_routing.subagent_model.clone(), window, cx);
            }
            s
        });
        let route_compact_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(t.ph_route_compact);
            if !preferences.model_routing.compact_model.trim().is_empty() {
                s.set_value(preferences.model_routing.compact_model.clone(), window, cx);
            }
            s
        });
        let route_summary_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(t.ph_route_summary);
            if !preferences.model_routing.summary_model.trim().is_empty() {
                s.set_value(preferences.model_routing.summary_model.clone(), window, cx);
            }
            s
        });
        let route_fallback_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("gpt-5,claude-sonnet-4-5,deepseek-chat");
            if !preferences.model_routing.fallback_models.is_empty() {
                s.set_value(preferences.model_routing.fallback_models.join(", "), window, cx);
            }
            s
        });
        let mcp_inspector_tool_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_mcp_inspector_tool));
        let arena_models_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("可选多模型逗号分隔，如 gpt-5.4,claude-sonnet-4")
        });
        let preview_url_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("http://localhost:3000");
            s.set_value("http://localhost:3000", window, cx);
            s
        });
        let audit_filter_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("搜索工具名 / 命令 / 决策...")
        });
        let automation_trigger_filter_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("可选过滤词 / glob / label (e.g. bug)")
        });
        let terminal_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("搜索终端输出...")
        });
        let review_inline_editor_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(6, 18)
                .placeholder("编辑当前 Review 文件内容并保存...")
        });
        let github_skill_repo_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("owner/repo 或 GitHub URL (如 anthropics/skills)");
            s.set_value("anthropics/skills", window, cx);
            s
        });
        let audit_entries =
            pi_agent_core::read_audit_entries(&pi_agent_core::default_audit_log_path(), 120);
        let ide_ext_statuses = pi_agent_core::inspect_ide_bridge_extensions();
        let terminal_pty_focus = cx.focus_handle();
        let mcp_inspector_args_input = cx.new(|cx| {
            let mut s = TextareaState::new(window, cx)
                .auto_grow(2, 6)
                .placeholder("{\"key\": \"value\"}");
            s.set_value("{}", window, cx);
            s
        });
        let mcp_secret_env_key_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_mcp_secret_env));
        let mcp_secret_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.ph_mcp_secret_name));
        let preview_type_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("在预览页面输入文本后点发送 / Type into preview...")
        });
        let mcp_elicitation_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("输入参数 JSON 或纯文本响应 / JSON or text response...")
        });
        let subagent_steer_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("向运行中 Subagent 发送纠偏指令...")
        });
        let web_search_searxng_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("https://searxng.local");
            if !preferences.web_search_config.searxng_url.trim().is_empty() {
                s.set_value(preferences.web_search_config.searxng_url.clone(), window, cx);
            }
            s
        });
        let web_search_brave_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).masked(true).placeholder("BRAVE_API_KEY");
            if let Some(ref k) = preferences.web_search_config.brave_api_key {
                s.set_value(k.clone(), window, cx);
            }
            s
        });
        let web_search_tavily_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).masked(true).placeholder("TAVILY_API_KEY");
            if let Some(ref k) = preferences.web_search_config.tavily_api_key {
                s.set_value(k.clone(), window, cx);
            }
            s
        });
        let ide_context = None;
        let ide_context_attached = false;
        let mut session_history = saved.sessions;
        let mut session = projects::project_session(
            &session_history,
            &saved.active_id,
            start_task,
            language.text().new_conversation,
        );
        if session.messages.is_empty() {
            session.set_engine(preferences.engine);
        }
        session_history.insert(session.id.clone(), session.clone());
        session_summaries.insert(
            session.id.clone(),
            desktop_state::SessionSummary::from_session(&session),
        );
        let mut session_lru = std::collections::VecDeque::new();
        session_lru.push_back(session.id.clone());
        let mut restored: Vec<&desktop_state::SessionSummary> =
            session_summaries.values().collect();
        restored.sort_by_key(|summary| std::cmp::Reverse(summary.updated_at));
        let conversations = restored
            .into_iter()
            .map(|entry| ConversationItem {
                is_active: entry.id == session.id,
                id: entry.id.clone(),
                title: entry.title.clone(),
            })
            .collect();
        input_state.update(cx, |input, cx| {
            input.set_value(
                saved.drafts.get(&session.id).cloned().unwrap_or_default(),
                window,
                cx,
            );
            input.focus(window, cx);
        });
        let mut subscriptions =
            vec![
                cx.subscribe_in(&input_state, window, |this, _, event, window, cx| {
                    match event {
                        InputEvent::PressEnter { shift: false, .. } => {
                            this.trigger_send(window, cx);
                            cx.notify();
                        }
                        InputEvent::Change => {
                            let value = this.input_state.read(cx).value().to_string();
                            if !this.workspace_files_loaded && value.contains('@') {
                                this.ensure_workspace_files_loaded(cx);
                            }
                            this.drafts.insert(this.session.id.clone(), value);
                            this.schedule_save(cx);
                            this.notify_composer(cx);
                        }
                        _ => {}
                    }
                }),
            ];
        let project_menu = cx.new(|cx| {
            gpui_kit::component::list::ListState::new(
                projects::ProjectList::new(vec![workspace_dir.clone()], workspace_dir.clone()),
                window,
                cx,
            )
            .searchable(true)
        });
        subscriptions.push(cx.subscribe_in(
            &project_menu,
            window,
            |this, list, event, window, cx| {
                use gpui_kit::component::list::ListEvent;
                match event {
                    ListEvent::Confirm(index) => {
                        let path = list.read(cx).delegate().path_at(*index).cloned();
                        if let Some(path) = path {
                            this.select_project(Some(path), window, cx);
                        }
                    }
                    ListEvent::Cancel => {
                        this.project_menu_open = false;
                        this.project_trigger_focus.focus(window, cx);
                        cx.notify();
                    }
                    _ => {}
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &agentconfig_url_input,
            window,
            |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.import_agentconfig_url(window, cx);
                } else if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &agentconfig_model_select,
            |this, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                if matches!(event, SelectEvent::Confirm(_)) {
                    this.agentconfig_resolved_import = None;
                    this.agentconfig_status.clear();
                    if this
                        .agentconfig_pending_preview
                        .as_ref()
                        .is_some_and(|preview| !preview.requires_password)
                    {
                        this.preview_agentconfig(cx);
                    }
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &agentconfig_password_input,
            |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && this
                        .agentconfig_pending_preview
                        .as_ref()
                        .is_some_and(|preview| preview.requires_password)
                {
                    this.agentconfig_resolved_import = None;
                    this.agentconfig_status.clear();
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &agentconfig_password_input,
            window,
            |this, _, event, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.preview_agentconfig(cx);
                }
            },
        ));
        subscriptions.push(
            cx.subscribe(&shortcut_search_input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        );
        subscriptions.push(cx.subscribe(
            &agentconfig_backup_password_input,
            |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &settings_general_language,
            window,
            |this, _, event: &SelectEvent<settings::SettingsChoices>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.change_language(
                        if value.as_ref() == "中文" {
                            Language::Chinese
                        } else {
                            Language::English
                        },
                        window,
                        cx,
                    );
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &settings_footer_language,
            window,
            |this, _, event: &SelectEvent<settings::SettingsChoices>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.change_language(
                        if value.as_ref() == "中文" {
                            Language::Chinese
                        } else {
                            Language::English
                        },
                        window,
                        cx,
                    );
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &settings_engine,
            window,
            |this, _, event: &SelectEvent<settings::SettingsChoices>, _, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.change_engine(value, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &settings_auth_provider,
            window,
            |this, _, event: &SelectEvent<settings::SettingsChoices>, _, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.change_auth_provider(value, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &settings_appearance_theme,
            window,
            |this, _, event: &SelectEvent<settings::SettingsChoices>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.change_theme(value, window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &settings_footer_theme,
            window,
            |this, _, event: &SelectEvent<settings::SettingsChoices>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.change_theme(value, window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &search_input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    if this.search_open {
                        let query = this.search_input.read(cx).value().trim().to_lowercase();
                        let target_id = this
                            .conversations
                            .iter()
                            .find(|entry| {
                                if query.is_empty() {
                                    true
                                } else {
                                    entry.title.to_lowercase().contains(&query)
                                }
                            })
                            .map(|entry| entry.id.clone());
                        if let Some(id) = target_id {
                            this.activate_conversation(&id, window, cx);
                            this.search_open = false;
                            this.focus_composer(window, cx);
                            cx.notify();
                        }
                    }
                }
                InputEvent::Change => {
                    if this.search_open {
                        cx.notify();
                    } else {
                        this.notify_sidebar(cx);
                    }
                }
                _ => {}
            },
        ));
        subscriptions.push(
            cx.subscribe(&skill_search_input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        );
        subscriptions.push(cx.subscribe_in(
            &settings_font_input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    return;
                }
                let next = desktop_state::commit_ui_font_size(
                    &input.read(cx).value(),
                    this.preferences.ui_font_size_px,
                );
                this.preferences.ui_font_size_px = next;
                this.settings_saved = true;
                this.persist_active_session();
                input.update(cx, |field, cx| {
                    field.set_value(next.to_string(), window, cx)
                });
                cx.notify();
            },
        ));
        for field in [
            &settings_base_input,
            &settings_key_input,
            &settings_model_input,
            &model_search_input,
        ] {
            subscriptions.push(cx.subscribe(field, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.settings_saved = false;
                    cx.notify();
                }
            }));
        }
        subscriptions.push(cx.on_app_quit(|this, cx| {
            this.drafts.insert(
                this.session.id.clone(),
                this.input_state.read(cx).value().to_string(),
            );
            this.persist_active_session_sync();
            async {}
        }));
        subscriptions.push(cx.on_release(|this, cx| {
            this.drafts.insert(
                this.session.id.clone(),
                this.input_state.read(cx).value().to_string(),
            );
            this.persist_active_session_sync();
        }));
        subscriptions.push(cx.on_focus_lost(window, |this, window, cx| {
            this.root_focus.focus(window, cx);
        }));
        subscriptions.push(cx.subscribe_in(
            &terminal_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.run_terminal(window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe(&review_search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.notify_review(cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(
            &thread_find_input,
            window,
            |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    this.thread_find_cursor = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.thread_find_step(1, cx);
                }
                _ => {}
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &rename_session_input,
            window,
            |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.commit_rename_conversation(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &review_comment_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_review_comment(window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &palette_query,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.palette_selected = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.activate_selected_palette_item(window, cx);
                }
                _ => {}
            },
        ));
        let codex_plugins = None;
        let codex_approval_rules = Vec::new();
        let (codex_shell_env_policy, codex_shell_env_from_managed) =
            match preferences.managed_shell_env_policy.as_ref() {
                Some(managed_policy) if !managed_policy.is_default() => {
                    (managed_policy.clone(), true)
                }
                _ => (pi_agent_core::CodexShellEnvPolicy::default(), false),
            };
        let (codex_model_catalog, codex_model_catalog_from_managed) =
            if !preferences.managed_model_catalog.is_empty() {
                (preferences.managed_model_catalog.clone(), true)
            } else {
                (Vec::new(), false)
            };
        let context_overrides: Vec<(String, usize)> = codex_model_catalog
            .iter()
            .filter_map(|m| m.context_window.map(|w| (m.slug.clone(), w)))
            .collect();
        if !context_overrides.is_empty() {
            pi_agent_core::compact::register_model_context_windows(&context_overrides);
        }
        let codex_memory_overview = None;
        let mut skill_registry = SkillRegistry::new();
        let skill_i18n_cache = skill_i18n::SkillTranslationCache::default();
        skill_i18n_cache.apply_to_registry(&mut skill_registry);
        let (global_abort_hotkey, mut hotkey_rx) = automation_ui::GlobalAbortHotkey::register_hub(
            preferences.quick_ask_hotkey_enabled,
            preferences.voice_ptt_hotkey_enabled,
        );
        let (hud_stop_tx, mut hud_stop_rx) = tokio::sync::mpsc::unbounded_channel();
        let mcp_manager = Arc::new(pi_agent_core::mcp::McpManager::new());
        let (elicit_tx, mut elicit_rx) =
            tokio::sync::mpsc::channel::<pi_agent_core::McpElicitationRequest>(8);
        let (sampling_tx, mut sampling_rx) =
            tokio::sync::mpsc::channel::<pi_agent_core::McpSamplingRequest>(8);
        let (mcp_change_tx, mut mcp_change_rx) =
            tokio::sync::mpsc::channel::<pi_agent_core::McpChangeNotification>(16);
        mcp_manager.set_elicitation_sender(elicit_tx);
        mcp_manager.set_sampling_sender(sampling_tx);
        mcp_manager.set_change_sender(mcp_change_tx);
        let runtime = tokio::runtime::Runtime::new().expect("desktop runtime");
        let enabled_mcp_servers: Vec<_> = preferences
            .mcp_servers
            .iter()
            .filter(|s| s.enabled)
            .cloned()
            .collect();
        for server in enabled_mcp_servers {
            let mgr = mcp_manager.clone();
            runtime.spawn(async move {
                let _ = mgr.connect_server(server).await;
            });
        }
        cx.spawn(async move |this, cx| {
            while let Some(kind) = hotkey_rx.recv().await {
                let ok = this.update_in(cx, |this, window, cx| match kind {
                    automation_ui::GlobalHotkeyEventKind::Abort => {
                        this.stop_all_executing_runs(cx);
                    }
                    automation_ui::GlobalHotkeyEventKind::QuickAsk => {
                        let app_weak = cx.entity().downgrade();
                        let lang = this.language;
                        crate::popout_window::open_quick_ask_window(app_weak, lang, cx);
                    }
                    automation_ui::GlobalHotkeyEventKind::VoicePttStart => {
                        this.start_voice_ptt(window, cx);
                    }
                    automation_ui::GlobalHotkeyEventKind::VoicePttStop => {
                        this.stop_voice_ptt(cx);
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while let Some(req) = elicit_rx.recv().await {
                let mut responder_opt = Some(req.responder);
                let schema_preview = serde_json::to_string_pretty(&req.requested_schema)
                    .unwrap_or_default()
                    .chars()
                    .take(600)
                    .collect::<String>();
                let srv = req.server_id;
                let msg = req.message;
                let accepted = this
                    .update_in(cx, |this, window, cx| {
                        this.pending_mcp_elicitation = Some(PendingMcpElicitation {
                            server_id: srv.clone(),
                            message: msg.clone(),
                            schema_preview,
                            responder: responder_opt.take(),
                        });
                        this.mcp_elicitation_input.update(cx, |inp, cx| inp.clean(window, cx));
                        if this.preferences.sound_chime_enabled {
                            crate::notifications::play_notification_chime(
                                crate::notifications::NotificationSoundKind::NeedsApproval,
                            );
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !accepted {
                    if let Some(tx) = responder_opt.take() {
                        let _ = tx.send(pi_agent_core::McpElicitationResponse::decline());
                    }
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while let Some(req) = sampling_rx.recv().await {
                let mut responder_opt = Some(req.responder);
                let prompt_preview = req
                    .messages
                    .iter()
                    .map(|m| format!("[{}] {}", m.role, m.content))
                    .collect::<Vec<_>>()
                    .join("\n")
                    .chars()
                    .take(800)
                    .collect::<String>();
                let srv = req.server_id;
                let sys = req.system_prompt;
                let max_tok = req.max_tokens;
                let msgs = req.messages;
                let accepted = this
                    .update_in(cx, |this, _, cx| {
                        this.pending_mcp_sampling = Some(PendingMcpSampling {
                            server_id: srv,
                            prompt_preview,
                            system_prompt: sys,
                            max_tokens: max_tok,
                            messages: msgs,
                            responder: responder_opt.take(),
                        });
                        if this.preferences.sound_chime_enabled {
                            crate::notifications::play_notification_chime(
                                crate::notifications::NotificationSoundKind::NeedsApproval,
                            );
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !accepted {
                    if let Some(tx) = responder_opt.take() {
                        let _ = tx.send(pi_agent_core::McpSamplingResponse {
                            approved: false,
                            model: String::new(),
                            content: String::new(),
                            stop_reason: None,
                        });
                    }
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while let Some(notif) = mcp_change_rx.recv().await {
                let srv_id = notif.server_id;
                let kind = notif.kind;
                let ok = this
                    .update(cx, |this, cx| {
                        let mgr = this.mcp_manager.clone();
                        let srv_task = srv_id.clone();
                        let task = this
                            .runtime
                            .spawn(async move { mgr.refresh_server_catalog(&srv_task).await });
                        cx.spawn(async move |this, cx| {
                            if let Ok(Ok(cnt)) = task.await {
                                let _ = this.update(cx, |this, cx| {
                                    this.mcp_notice = if this.language == Language::Chinese {
                                        format!("MCP 服务 {srv_id} 已热更新目录 ({kind:?}, {cnt} 工具)")
                                    } else {
                                        format!("MCP server {srv_id} reloaded ({kind:?}, {cnt} tools)")
                                    };
                                    cx.notify();
                                });
                            }
                        })
                        .detach();
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while hud_stop_rx.recv().await.is_some() {
                let ok = this.update(cx, |this, cx| {
                    this.stop_all_executing_runs(cx);
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
        let detected_devcontainer = None;
        let native_webview = native_webview::NativeWebViewController::new();
        let native_tray = native_tray::NativeTrayController::new();
        if preferences.native_tray_enabled {
            let _ = native_tray.start();
        }
        let mut app = Self {
            identity,
            workspace_dir: workspace_dir.clone(),
            project_menu,
            project_menu_open: false,
            project_selecting: false,
            project_navigation_generation: 0,
            project_error: String::new(),
            project_trigger_focus: cx.focus_handle(),
            project_selection: None,
            session,
            session_history,
            session_summaries,
            session_lru,
            task_states: saved.task_states,
            review: review::ReviewState::default(),
            review_visible: false,
            workflow_pane: None,
            terminal_visible: false,
            terminal_input,
            review_search,
            review_files_scroll: ScrollHandle::new(),
            review_diff_scroll: ScrollHandle::new(),
            terminal_output_scroll: ScrollHandle::new(),
            conversations,
            drafts: saved.drafts,
            draft_skills: saved.draft_skills,
            draft_files: saved.draft_files,
            draft_images: saved.draft_images,
            plan_mode_sessions: saved.plan_mode_sessions,
            renaming_session_id: None,
            rename_session_input,
            show_archived_sessions: false,
            project_tree_groups: Vec::new(),
            collapsed_projects: HashSet::new(),
            review_comment_target: None,
            review_comment_input,
            review_commit_input,
            review_pr_title_input,
            review_action_busy: false,
            review_action_notice: String::new(),
            ai_commit_busy: false,
            pty_manager: pty_terminal::PtyManager::default(),
            pty_poll_task: None,
            project_overrides: saved.project_overrides,
            editing_message_id: None,
            automation_inbox: saved.automation_inbox,
            automation_runs: saved.automation_runs,
            automation_run_starts: HashMap::new(),
            automations_tab: 0,
            automation_schedule_kind: desktop_state::AutomationScheduleKind::Interval,
            automation_cron_input,
            automation_use_worktree: true,
            palette_open: false,
            palette_query,
            palette_selected: 0,
            right_panel_tab: RightPanelTab::Diff,
            sidebar_status_filter: SidebarStatusFilter::All,
            approval_rules: saved.approval_rules,
            project_approval_rules: saved.project_approval_rules,
            rule_tool_input,
            rule_pattern_input,
            rule_action: pi_agent_core::ApprovalRuleAction::Allow,
            rule_scope: pi_agent_core::ApprovalRuleScope::Project,
            lifecycle_hooks: saved.lifecycle_hooks,
            hook_name_input,
            hook_command_input,
            hook_matcher_input,
            sandbox_domains_input,
            hook_event: pi_agent_core::HookEvent::Stop,
            hook_block_on_failure: false,
            mcp_form_open: false,
            mcp_name_input,
            mcp_command_or_url_input,
            mcp_args_input,
            mcp_header_input,
            mcp_transport: pi_agent_core::mcp::McpTransport::StreamableHttp,
            mcp_notice: String::new(),
            disabled_skills: saved.disabled_skills,
            skill_editor_open: false,
            skill_editing_path: None,
            skill_slug_input,
            skill_name_input,
            skill_name_en_input,
            skill_desc_input,
            skill_desc_en_input,
            skill_body_input,
            skill_github_input,
            skill_status_notice: String::new(),
            skill_i18n_cache,
            skill_translate_busy: false,
            skill_translate_task: None,
            file_tree_expanded: HashSet::new(),
            selected_preview_file: None,
            preview_file_content: String::new(),
            preview_line_start: None,
            preview_line_end: None,
            gh_prs: Vec::new(),
            gh_issues: Vec::new(),
            gh_loading: false,
            gh_error: String::new(),
            gh_selected_pr_comments: Vec::new(),
            worktree_entries: Vec::new(),
            worktree_health: Vec::new(),
            worktree_loading: false,
            worktree_notice: String::new(),
            selected_checkpoint_turn: None,
            selected_checkpoint_file: None,
            checkpoint_diff_preview: String::new(),
            usage_ledger: saved.usage_ledger,
            export_notice: String::new(),
            user_question_input,
            proxy_http_input,
            proxy_https_input,
            proxy_all_input,
            proxy_gh_clone_input,
            proxy_gh_api_input,
            proxy_notice: String::new(),
            gist_id_input,
            gist_passphrase_input,
            gist_token_input,
            gist_sync_busy: false,
            gist_sync_status: String::new(),
            gist_poll_task: None,
            remote_endpoint_input,
            remote_token_input,
            remote_image_input,
            remote_repo_input,
            remote_sandboxes: Vec::new(),
            remote_busy: false,
            remote_notice: String::new(),
            remote_files_cache: Vec::new(),
            remote_full_diff_cache: String::new(),
            remote_file_preview_loading: false,
            automation_gh_notice: String::new(),
            update_repo_input,
            update_checking: false,
            update_downloading: false,
            update_info: None,
            update_notice: String::new(),
            update_downloaded_path: None,
            extra_repo_input,
            multi_root_statuses,
            multi_root_busy: false,
            multi_root_notice: String::new(),
            doc_url_input,
            doc_slug_input,
            cached_docs,
            doc_cache_busy: false,
            doc_cache_notice: String::new(),
            ws_search_query_input,
            ws_search_path_input,
            ws_search_regex: false,
            ws_search_case: false,
            ws_search_hybrid: false,
            ws_index_stats: None,
            ws_hybrid_results: Vec::new(),
            ws_search_results: Vec::new(),
            ws_search_busy: false,
            ws_search_notice: String::new(),
            custom_prompts,
            prompt_name_input,
            prompt_desc_input,
            prompt_body_input,
            prompt_library_open: false,
            prompt_selected_idx: None,
            prompt_var_inputs: Vec::new(),
            prompt_new_name_input,
            prompt_new_desc_input,
            prompt_notice: String::new(),
            subagent_name_input,
            subagent_desc_input,
            subagent_tools_input,
            subagent_prompt_input,
            subagent_notice: String::new(),
            gh_workflow_runs: Vec::new(),
            gh_actions_notice: String::new(),
            voice_cli_input,
            voice_model_input,
            voice_lang_input,
            voice_download_busy: false,
            voice_notice: String::new(),
            preview_edit_mode: false,
            preview_edit_input,
            preview_save_notice: String::new(),
            dev_server,
            agent_process_manager,
            dev_server_cmd_input,
            dev_server_presets,
            dev_server_poll_task: None,
            dev_server_notice: String::new(),
            review_git_tools_open: false,
            stash_msg_input,
            clone_repo_input,
            clone_repo_open: false,
            clone_repo_busy: false,
            clone_repo_notice: String::new(),
            shortcut_action_selected: "new_task".into(),
            shortcut_key_input,
            shortcut_notice: String::new(),
            direct_remote_target_input,
            direct_remote_dir_input,
            direct_remote_port_input,
            direct_remote_key_input,
            direct_remote_busy: false,
            direct_remote_notice: String::new(),
            side_chat_open: false,
            side_chat_messages: Vec::new(),
            side_chat_input,
            side_chat_busy: false,
            side_chat_error: None,
            side_chat_task: None,
            review_all_files_mode: false,
            review_collapsed_files: HashSet::new(),
            review_all_diffs: HashMap::new(),
            terminal_action_editor_open: false,
            terminal_action_label_input,
            terminal_action_cmd_input,
            prompt_history_cursor: None,
            prompt_history_stashed_draft: String::new(),
            vim_normal_mode: false,
            composer_undo_stack: Vec::new(),
            skill_record_open: false,
            skill_record_name_input,
            skill_record_desc_input,
            skill_record_notice: String::new(),
            mcp_catalog_category: "All".into(),
            mcp_registry_search_input,
            mcp_registry_results: Vec::new(),
            mcp_registry_loading: false,
            mcp_registry_notice: String::new(),
            marketplace_repo_input,
            marketplace_search_input,
            marketplace_kind_filter: None,
            marketplace_index,
            marketplace_loading: false,
            marketplace_notice: String::new(),
            marketplace_installing_id: None,
            browser_cdp_url_input,
            browser_cdp_probe: None,
            browser_cdp_notice: String::new(),
            gh_review_event: github::PrReviewEvent::Comment,
            gh_review_body_input,
            session_linked_issues: HashMap::new(),
            file_preview_pdf: None,
            codex_plugins,
            codex_plugin_notice: String::new(),
            codex_plugin_busy: false,
            codex_ecosystem_refreshing: false,
            has_external_codex_dir: false,
            codex_marketplace_url_input,
            codex_approval_rules,
            local_memories,
            memory_title_input,
            memory_content_input,
            memory_search_input,
            memory_editing_id: None,
            memory_edit_title_input,
            memory_edit_content_input,
            memory_scope_workspace: true,
            memory_notice: String::new(),
            personality_note_input,
            local_llm_providers: Vec::new(),
            local_llm_scanning: false,
            local_llm_notice: String::new(),
            thread_find_open: false,
            thread_find_input,
            thread_find_cursor: 0,
            review_image_path: None,
            review_image_before: None,
            review_image_after: None,
            wt_setup_editor_open: false,
            wt_setup_script_input,
            wt_setup_notice: String::new(),
            git_hook_status,
            git_hook_cmd_input,
            git_hook_secrets: true,
            git_hook_notice: String::new(),
            sidebar_tag_filter: None,
            tag_editor_session_id: None,
            tag_input,
            sidebar_batch_mode: false,
            sidebar_selected_ids: HashSet::new(),
            ai_review_findings: Vec::new(),
            ai_review_session_id: None,
            ai_review_notice: String::new(),
            review_highlight_line: None,
            editing_rewind_files: false,
            preview_snapshot_bytes: None,
            preview_snapshot_image: None,
            preview_pins: Vec::new(),
            preview_pin_note_input,
            preview_pin_x_input,
            preview_pin_y_input,
            split_session_id: None,
            split_scroll: ScrollHandle::new(),
            split_composer_input,
            ide_context,
            ide_context_attached,
            ide_bridge_notice: String::new(),
            cross_import_notice: String::new(),
            cross_import_busy: false,
            pr_create_open: false,
            pr_title_input,
            pr_body_input,
            pr_base_input,
            pr_draft_mode: false,
            pr_merge_strategy: github::PrMergeStrategy::default(),
            active_pr_diff_number: None,
            active_pr_diff_files: Vec::new(),
            active_pr_diff_selected: None,
            budget_daily_input,
            budget_session_input,
            budget_auto_input,
            route_subagent_input,
            route_compact_input,
            route_summary_input,
            route_fallback_input,
            dlp_redacted_count: 0,
            budget_notice: String::new(),
            mcp_inspector_server_id: None,
            mcp_inspector_tool_input,
            mcp_inspector_args_input,
            mcp_inspector_output: String::new(),
            mcp_secret_env_key_input,
            mcp_secret_name_input,
            stash_diff_preview: String::new(),
            codex_shell_env_policy,
            best_of_n: 1,
            arena_models_input,
            active_arena: None,
            preview_url_input,
            preview_viewport: pi_agent_core::PreviewViewport::default(),
            preview_console_errors: Vec::new(),
            preview_failed_requests: Vec::new(),
            preview_last_dom_hit: None,
            preview_canvas_bounds: Arc::new(std::sync::Mutex::new(None)),
            preview_cdp_busy: false,
            cli_handoff_notice: String::new(),
            audit_entries,
            audit_filter_input,
            audit_notice: String::new(),
            automation_trigger_kind: desktop_state::AutomationTriggerKind::Schedule,
            automation_trigger_filter_input,
            automation_reuse_thread: false,
            automation_watch_fingerprint: 0,
            automation_git_head: String::new(),
            follow_up_queues: HashMap::new(),
            ide_ext_statuses,
            terminal_search_input,
            terminal_split_tab_id: None,
            terminal_pty_focus,
            review_custom_base_ref: None,
            review_inline_edit_open: false,
            review_inline_editor_input,
            team_config_notice: String::new(),
            gist_sync_dirty_at: None,
            github_skill_repo_input,
            github_skill_results: Vec::new(),
            github_skill_busy: false,
            github_skill_notice: String::new(),
            codex_shell_env_from_managed,
            codex_model_catalog,
            codex_model_catalog_from_managed,
            codex_memory_overview,
            preview_mode: PreviewInteractionMode::default(),
            preview_live_auto_refresh: false,
            preview_type_input,
            pending_mcp_elicitation: None,
            pending_mcp_sampling: None,
            mcp_elicitation_input,
            mcp_resource_preview: None,
            subagent_steer_target: None,
            subagent_steer_input,
            last_provider_telemetry: None,
            workspace_symbols: Vec::new(),
            lsp_manager: Some(Arc::new(pi_agent_core::lsp::LspManager::new(
                workspace_dir.clone(),
            ))),
            lsp_servers: Vec::new(),
            lsp_diagnostics: Vec::new(),
            lsp_loading: false,
            context_xray_open: false,
            disabled_instruction_labels: HashSet::new(),
            context_include_skills: true,
            context_include_memories: true,
            detected_devcontainer,
            devcontainer_busy: false,
            native_webview,
            native_tray,
            native_helper_poller: None,
            blame_visible: false,
            blame_lines: Vec::new(),
            git_graph_entries: Vec::new(),
            git_reflog_entries: Vec::new(),
            git_history_subtab: 0,
            expanded_turn_diffs: HashSet::new(),
            expanded_compaction_ids: HashSet::new(),
            web_search_searxng_input,
            web_search_brave_input,
            web_search_tavily_input,
            expanded_tools: saved.expanded_tools,
            hovered_message: None,
            hovered_reasoning: None,
            hovered_tool: None,
            copied_message: None,
            message_feedback: HashMap::new(),
            artifact_pane: None,
            artifact_visible: false,
            artifact_view_mode: ArtifactViewMode::Preview,
            agent,
            workflow_controls: Default::default(),
            input_state,
            voice_input,
            voice_status: voice_input::VoiceStatus::Idle,
            voice_prefix: None,
            whisper_status,
            audio_transcribing: false,
            skill_eval_target_id,
            skill_eval_input,
            skill_eval_report: None,
            settings_general_language,
            settings_engine,
            settings_auth_provider,
            settings_appearance_theme,
            settings_footer_language,
            settings_footer_theme,
            settings_base_input,
            settings_key_input,
            settings_model_input,
            settings_font_input,
            agentconfig_password_input,
            agentconfig_backup_password_input,
            agentconfig_url_input,
            agentconfig_model_select,
            search_input,
            skill_search_input,
            shortcut_search_input,
            selected_nav: "chat",
            show_settings: false,
            settings_section: settings::section_from_key(preferences.settings_section.as_deref()),
            settings_expanded_cards: HashSet::new(),
            extensions_tab: 0,
            usage_tab: 0,
            channel_advanced_open: false,
            oauth_panel_open: false,
            codex_sync_drawer_open: false,
            subagent_form_open: false,
            custom_prompt_form_open: false,
            rule_form_open: false,
            hook_form_open: false,
            shortcut_editor_open: false,
            update_repo_editor_open: false,
            sidebar_visible: true,
            search_open: false,
            task_filter: workbench::TaskFilter::All,
            nav_back_stack: Vec::new(),
            nav_forward_stack: Vec::new(),
            show_onboard_banner: true,
            show_powershell_upgrade_banner: true,
            show_quick_actions: true,
            powershell_info: installer::windows_tools::PowerShellInfo::not_detected(),
            coreutils_status: installer::InstallInfo::new()
                .ok()
                .map(|info| installer::windows_tools::detect_coreutils_status(&info.install_dir))
                .unwrap_or(installer::windows_tools::CoreutilsStatus::NotInstalled),
            language,
            theme_preference: preferences.theme,
            preferences,
            api_base,
            api_key,
            model_identifier,
            settings_saved: false,
            settings_error: String::new(),
            agentconfig_pending_raw: None,
            agentconfig_pending_preview: None,
            agentconfig_resolved_import: None,
            agentconfig_status: String::new(),
            agentconfig_utility_status: String::new(),
            agentconfig_backup_expanded: false,
            agentconfig_configurations: saved.agentconfig_configurations,
            agentconfig_pending_source: None,
            agentconfig_source_checked_at: None,
            agentconfig_pending_target: None,
            agentconfig_pending_original: None,
            agentconfig_fetch_generation: 0,
            agentconfig_fetching: false,
            agentconfig_fetch_abort: None,
            agentconfig_remove_target: None,
            codex_import_discovery: None,
            codex_import_selected_projects: HashSet::new(),
            codex_import_relocations: HashMap::new(),
            codex_import_include_archived: false,
            codex_import_include_exec: false,
            codex_import_update_existing: false,
            codex_import_full_migration: true,
            codex_import_scanning: false,
            codex_import_running: false,
            codex_import_status: String::new(),
            codex_import_error: String::new(),
            codex_import_candidate,
            provider_registry_store,
            provider_registry,
            provider_tab: settings::ProviderTab::Accounts,
            account_label_input,
            account_oauth_provider,
            channel_form_open: false,
            channel_editing_id: None,
            channel_name_input,
            channel_base_input,
            channel_key_input,
            channel_models_input,
            channel_wire_api: pi_agent_core::provider_registry::WireApi::ChatCompletions,
            channel_fetching_id: None,
            model_search_input,
            model_filter_source: settings::ModelFilter::All,
            custom_model_input,
            custom_model_target,
            codex_candidate_homes: Vec::new(),
            codex_workspace_unimported: 0,
            codex_auto_sync_dismissed: false,
            codex_last_fingerprint: 0,
            codex_last_sync_at: None,
            _codex_sync_watcher: None,
            status_message: String::new(),
            tokens_used: 0,
            is_executing: false,
            run_error: None,
            run_stopped: false,
            run_generation: 0,
            active_runs: HashMap::new(),
            unread_completed_sessions: HashSet::new(),
            session_always_approved_tools: HashMap::new(),
            active_automation_tool: None,
            floating_hud_window: None,
            floating_hud_state: None,
            floating_hud_stop_tx: hud_stop_tx,
            permissions_report: pi_agent_core::tools::desktop::DesktopPermissionsReport {
                platform: std::env::consts::OS.to_string(),
                abort_hotkey: pi_agent_core::tools::desktop::abort_hotkey_label().to_string(),
                items: Vec::new(),
            },
            permissions_notice: String::new(),
            permissions_poll_task: None,
            _global_abort_hotkey: global_abort_hotkey,
            mcp_manager,
            tool_image_cache: std::cell::RefCell::new(HashMap::new()),
            runtime,
            skill_registry,
            skill_category: None,
            workspace_files: Vec::new(),
            workspace_files_loaded: false,
            workspace_files_loading: false,
            _store: store,
            save_worker,
            fts_index: fts_index.clone(),
            session_store: session_store.clone(),
            search_fts_cache: std::cell::RefCell::new(None),
            search_memory_cache: std::cell::RefCell::new(None),
            externalized_session_ids,
            last_saved_session_sigs,
            last_saved_watermarks,
            removed_session_ids: HashSet::new(),
            storage_read_failed: !storage_error.is_empty(),
            storage_error,
            save_task: None,
            root_focus: cx.focus_handle(),
            transcript_focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            scroll_pinned: true,
            scroll_memory: HashMap::new(),
            transcript_list: gpui::ListState::new(0, gpui::ListAlignment::Bottom, px(300.)),
            transcript_list_sync: std::cell::Cell::new((0, 0, 0, 0)),
            file_preview_scroll: gpui::UniformListScrollHandle::new(),
            terminal_pty_scroll: gpui::UniformListScrollHandle::new(),
            terminal_split_scroll: gpui::UniformListScrollHandle::new(),
            terminal_last_ver: std::cell::Cell::new((0, 0)),
            terminal_split_last_ver: std::cell::Cell::new((0, 0)),
            review_diff_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(240.)),
            review_diff_list_sig: std::cell::Cell::new(0),
            transcript_visible_limit: workbench::DEFAULT_TRANSCRIPT_VISIBLE_LIMIT,
            transcript_window_anchor: None,
            user_msg_height_cache: std::cell::RefCell::new(HashMap::new()),
            assistant_segment_cache: std::cell::RefCell::new(HashMap::new()),
            last_synced_theme: std::cell::Cell::new(None),
            context_usage_cache: std::cell::RefCell::new(None),
            thread_find_cache: std::cell::RefCell::new(None),
            context_instructions_cache: std::cell::RefCell::new(None),
            context_xray_cache: std::cell::RefCell::new(None),
            activity_usage_cache: std::cell::RefCell::new(None),
            transcript_window_cache: std::cell::RefCell::new(None),
            team_config_exists_cache: std::cell::RefCell::new(None),
            install_info_cache: std::cell::RefCell::new(None),
            review_diff_cache: std::cell::RefCell::new(None),
            file_preview_cache: std::cell::RefCell::new(None),
            file_tree_cache: std::cell::RefCell::new(None),
            composer_view: None,
            terminal_view: None,
            review_pane_view: None,
            sidebar_view: None,
            transcript_view: None,
            cross_tool_rules_cache: std::cell::RefCell::new(None),
            tool_output_scroll: std::cell::RefCell::new(HashMap::new()),
            reasoning_scroll_follow: std::cell::RefCell::new(HashMap::new()),
            workflow_scroll: std::cell::RefCell::new(HashMap::new()),
            workflow_card_focus: std::cell::RefCell::new(HashMap::new()),
            message_action_focus: std::cell::RefCell::new(HashMap::new()),
            reasoning_summary_rolls: std::cell::RefCell::new(HashMap::new()),
            reasoning_roll_wake: std::cell::RefCell::new(None),
            _subscriptions: subscriptions,
            automations: saved.automations,
            automation_name: cx.new(|cx| InputState::new(window, cx)),
            automation_prompt: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(5, 7)
                    .submit_on_enter(false)
            }),
            automation_minutes: cx.new(|cx| InputState::new(window, cx).placeholder("60")),
            automation_form: false,
            automation_editing: None,
            automation_error: String::new(),
            timer: None,
            greeting_refresh: std::cell::RefCell::new(None),
            copy_reset: std::cell::RefCell::new(None),
            #[cfg(feature = "nsh-ui")]
            nsh_surfaces: std::cell::RefCell::new(nsh_runtime::NshSurfaceCache::default()),
            #[cfg(feature = "nsh-ui")]
            _nsh_submission_poll: None,
        };
        app.transcript_list = app.new_transcript_list(cx);
        cx.defer_in(window, |this, _, cx| {
            this.init_sub_views(cx);
            cx.notify();
        });
        app.restore_task_state();
        app.start_timer(window, cx);
        #[cfg(feature = "nsh-ui")]
        app.start_nsh_submission_poller(window, cx);
        app.start_gist_sync_poller(cx);
        interactions::apply_custom_keybindings(&app.preferences.keybinding_overrides, cx);
        app.start_codex_auto_discovery(window, cx);
        app.start_codex_live_sync_watcher(window, cx);
        {
            let probe_ws = app.workspace_dir.clone();
            let probe_auto_sync = app.preferences.codex_auto_sync_enabled;
            let probe_rules_enabled = app.preferences.codex_rules_enabled;
            let probe_memories_enabled = app.preferences.codex_memories_enabled;
            let probe_need_shell_env = !app.codex_shell_env_from_managed && probe_auto_sync;
            let probe_need_catalog = !app.codex_model_catalog_from_managed && probe_auto_sync;
            let probe_plugin_overrides = app.preferences.codex_plugin_overrides.clone();
            let startup_probe = cx.background_executor().spawn(async move {
                let codex_import_candidate = if need_codex_import_probe {
                    pi_agent_core::codex_config::discover_default()
                        .ok()
                        .flatten()
                        .filter(|config| config.has_importable_data())
                } else {
                    None
                };
                let custom_prompts = pi_agent_core::custom_prompts::discover_custom_prompts(
                    &probe_ws,
                    pi_agent_core::workspace_context::user_home_dir().as_deref(),
                );
                let ide_context = pi_agent_core::read_ide_context_snapshot(
                    &pi_agent_core::default_ide_context_path(),
                );
                let managed_plugins_dir = pi_agent_core::default_managed_plugins_dir();
                let ext_codex_home = pi_agent_core::codex_config::default_codex_dir();
                let codex_plugins = Some(
                    pi_agent_core::discover_managed_and_external_codex_plugins(
                        managed_plugins_dir.as_deref(),
                        ext_codex_home.as_deref(),
                        probe_auto_sync,
                    ),
                );
                let codex_approval_rules = if probe_rules_enabled && probe_auto_sync {
                    pi_agent_core::load_default_codex_approval_rules()
                } else {
                    Vec::new()
                };
                let shell_env_loaded = if probe_need_shell_env {
                    Some((pi_agent_core::load_default_shell_environment_policy(), false))
                } else {
                    None
                };
                let catalog_loaded = if probe_need_catalog {
                    Some(pi_agent_core::load_default_model_catalog())
                } else {
                    None
                };
                let managed_memories_dir = pi_agent_core::default_managed_codex_memories_dir();
                let codex_memory_overview = if probe_memories_enabled {
                    pi_agent_core::inspect_effective_codex_memories(
                        managed_memories_dir.as_deref(),
                        ext_codex_home.as_deref(),
                        probe_auto_sync,
                    )
                } else {
                    None
                };
                let discovered_mcp = if probe_auto_sync {
                    Some(
                        pi_agent_core::mcp::discover_all_mcp_servers(
                            &probe_ws,
                            ext_codex_home.as_deref(),
                        )
                        .servers,
                    )
                } else {
                    None
                };
                let active_plugin_skills = codex_plugins
                    .as_ref()
                    .map(|s| s.active_skills(&probe_plugin_overrides))
                    .unwrap_or_default();
                let mut skill_registry = SkillRegistry::with_workspace_and_plugin_skills(
                    &probe_ws,
                    active_plugin_skills,
                );
                let skill_i18n_cache = skill_i18n::SkillTranslationCache::load();
                skill_i18n_cache.apply_to_registry(&mut skill_registry);
                let detected_devcontainer = pi_agent_core::discover_devcontainer(&probe_ws);
                let permissions_report = pi_agent_core::tools::desktop::check_permissions();
                let has_external_codex_dir = ext_codex_home.as_deref().is_some_and(|p| p.is_dir());
                let cached_docs = pi_agent_core::doc_cache::list_cached_docs(
                    &pi_agent_core::default_docs_cache_dir(),
                );
                let marketplace_index = pi_agent_core::marketplace::load_cached_index(
                    &desktop_state::state_root().join("marketplace_cache.json"),
                );
                (
                    codex_import_candidate,
                    custom_prompts,
                    ide_context,
                    codex_plugins,
                    codex_approval_rules,
                    shell_env_loaded,
                    catalog_loaded,
                    codex_memory_overview,
                    discovered_mcp,
                    skill_registry,
                    skill_i18n_cache,
                    detected_devcontainer,
                    permissions_report,
                    has_external_codex_dir,
                    cached_docs,
                    marketplace_index,
                )
            });
            cx.spawn(async move |this, cx| {
                let (
                    codex_import_candidate,
                    custom_prompts,
                    ide_context,
                    codex_plugins,
                    codex_approval_rules,
                    shell_env_loaded,
                    catalog_loaded,
                    codex_memory_overview,
                    discovered_mcp,
                    skill_registry,
                    skill_i18n_cache,
                    detected_devcontainer,
                    permissions_report,
                    has_external_codex_dir,
                    cached_docs,
                    marketplace_index,
                ) = startup_probe.await;
                let _ = this.update(cx, |this, cx| {
                    if !this.preferences.codex_import_prompt_dismissed
                        && this.codex_import_candidate.is_none()
                    {
                        this.codex_import_candidate = codex_import_candidate;
                    }
                    if this.custom_prompts.is_empty() {
                        this.custom_prompts = custom_prompts;
                    }
                    if this.ide_context.is_none() {
                        this.ide_context_attached = ide_context.is_some();
                        this.ide_context = ide_context;
                    }
                    this.codex_plugins = codex_plugins;
                    if this.preferences.codex_rules_enabled && this.preferences.codex_auto_sync_enabled {
                        this.codex_approval_rules = codex_approval_rules;
                    }
                    if let Some((pol, from_managed)) = shell_env_loaded {
                        if !this.codex_shell_env_from_managed {
                            this.codex_shell_env_policy = pol;
                            this.codex_shell_env_from_managed = from_managed;
                        }
                    }
                    if let Some(cat) = catalog_loaded {
                        if !this.codex_model_catalog_from_managed {
                            let context_overrides: Vec<(String, usize)> = cat
                                .iter()
                                .filter_map(|m| m.context_window.map(|w| (m.slug.clone(), w)))
                                .collect();
                            if !context_overrides.is_empty() {
                                pi_agent_core::compact::register_model_context_windows(
                                    &context_overrides,
                                );
                            }
                            this.codex_model_catalog = cat;
                            this.codex_model_catalog_from_managed = false;
                        }
                    }
                    if this.preferences.codex_memories_enabled {
                        this.codex_memory_overview = codex_memory_overview;
                    }
                    let mut newly_added_enabled = Vec::new();
                    if let Some(servers) = discovered_mcp {
                        for srv in servers {
                            if !this
                                .preferences
                                .mcp_servers
                                .iter()
                                .any(|e| e.id == srv.id || e.name == srv.name)
                            {
                                if srv.enabled {
                                    newly_added_enabled.push(srv.clone());
                                }
                                this.preferences.mcp_servers.push(srv);
                            }
                        }
                    }
                    if let Some(ref snap) = this.codex_plugins {
                        for srv in snap.active_mcp_servers(&this.preferences.codex_plugin_overrides) {
                            let is_managed_plugin_srv = srv
                                .source
                                .as_deref()
                                .and_then(|s| s.strip_prefix("codex_plugin:"))
                                .is_some_and(|pid| {
                                    snap.plugins.iter().any(|p| {
                                        p.id == pid
                                            && p.source
                                                == pi_agent_core::CodexPluginSource::ManagedLocal
                                    })
                                });
                            if let Some(existing) = this
                                .preferences
                                .mcp_servers
                                .iter_mut()
                                .find(|e| e.id == srv.id || e.name == srv.name)
                            {
                                if is_managed_plugin_srv && existing.source == srv.source {
                                    existing.command = srv.command;
                                    existing.args = srv.args;
                                    existing.cwd = srv.cwd;
                                    existing.env = srv.env;
                                }
                            } else {
                                if srv.enabled {
                                    newly_added_enabled.push(srv.clone());
                                }
                                this.preferences.mcp_servers.push(srv);
                            }
                        }
                    }
                    for server in newly_added_enabled {
                        let mgr = this.mcp_manager.clone();
                        this.runtime.spawn(async move {
                            let _ = mgr.connect_server(server).await;
                        });
                    }
                    if this.skill_registry.skills().is_empty() {
                        this.skill_registry = skill_registry;
                    } else {
                        skill_i18n_cache.apply_to_registry(&mut this.skill_registry);
                    }
                    this.skill_i18n_cache = skill_i18n_cache;
                    if this.detected_devcontainer.is_none() {
                        this.detected_devcontainer = detected_devcontainer;
                    }
                    this.permissions_report = permissions_report;
                    this.has_external_codex_dir = has_external_codex_dir;
                    if this.cached_docs.is_empty() {
                        this.cached_docs = cached_docs;
                    }
                    if this.marketplace_index.is_none() {
                        this.marketplace_index = marketplace_index;
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        if app.preferences.auto_check_updates && !app.preferences.update_repo.trim().is_empty() {
            cx.spawn(async move |this, cx| {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                let _ = this.update(cx, |this, cx| {
                    this.check_for_updates_now(cx);
                });
            })
            .detach();
        }
        #[cfg(target_os = "windows")]
        {
            let probe = cx
                .background_executor()
                .spawn(async move { installer::windows_tools::detect_powershell_info() });
            cx.spawn(async move |this, cx| {
                let info = probe.await;
                let _ = this.update(cx, |this, cx| {
                    this.powershell_info = info;
                    cx.notify();
                });
            })
            .detach();
        }
        let backfill_store = app._store.clone();
        let backfill_targets: Vec<(String, i64)> = app
            .session_summaries
            .values()
            .filter(|s| s.message_count > 0)
            .map(|s| (s.id.clone(), s.updated_at))
            .collect();
        if let Some(fts_bg) = app.fts_index.clone() {
            cx.background_executor()
                .spawn(async move {
                    for (sid, updated_at) in backfill_targets {
                        if fts_bg.is_session_current(&sid, updated_at) {
                            continue;
                        }
                        let loaded = backfill_store
                            .lock()
                            .ok()
                            .and_then(|s| s.load_session(&sid).ok().flatten());
                        if let Some(session) = loaded {
                            let _ = fts_bg.upsert_session(&session);
                        }
                    }
                })
                .detach();
        }
        if app.preferences.native_tray_enabled {
            app.ensure_native_helper_poller(cx);
        }
        window.activate_window();
        cx.activate(true);
        app
    }
    pub fn t(&self) -> &'static I18nText {
        self.language.text()
    }
    fn tr(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.language == Language::Chinese {
            zh
        } else {
            en
        }
    }
    pub fn current_model(&self) -> String {
        if let Some(active) = self.provider_registry.active_model() {
            return active.display_name.clone();
        }
        MODELS
            .iter()
            .find(|(_, id)| *id == self.model_identifier)
            .map(|(name, _)| name.to_string())
            .unwrap_or_else(|| self.model_identifier.clone())
    }
    pub fn toggle_tool_expansion(&mut self, id: &str) {
        if !self.expanded_tools.remove(id) {
            self.expanded_tools.insert(id.to_string());
        }
        self.persist_active_session();
    }

    pub(crate) fn init_sub_views(&mut self, cx: &mut Context<Self>) {
        let app_entity = cx.entity();
        self.composer_view =
            Some(cx.new(|cx| sub_views::ComposerView::new(app_entity.clone(), cx)));
        self.terminal_view =
            Some(cx.new(|cx| sub_views::TerminalDrawerView::new(app_entity.clone(), cx)));
        self.review_pane_view =
            Some(cx.new(|cx| sub_views::ReviewPaneView::new(app_entity.clone(), cx)));
        self.sidebar_view =
            Some(cx.new(|cx| sub_views::SidebarView::new(app_entity.clone(), cx)));
        self.transcript_view = Some(cx.new(|cx| sub_views::TranscriptView::new(app_entity, cx)));
    }

    pub(crate) fn notify_transcript(&self, cx: &mut Context<Self>) {
        if let Some(view) = &self.transcript_view {
            view.update(cx, |_, cx| cx.notify());
        } else {
            cx.notify();
        }
    }

    pub(crate) fn notify_composer(&self, cx: &mut Context<Self>) {
        if let Some(view) = &self.composer_view {
            view.update(cx, |_, cx| cx.notify());
        } else {
            cx.notify();
        }
    }

    pub(crate) fn notify_terminal(&self, cx: &mut Context<Self>) {
        if let Some(view) = &self.terminal_view {
            view.update(cx, |_, cx| cx.notify());
        } else {
            cx.notify();
        }
    }

    pub(crate) fn notify_review(&self, cx: &mut Context<Self>) {
        if let Some(view) = &self.review_pane_view {
            view.update(cx, |_, cx| cx.notify());
        } else {
            cx.notify();
        }
    }

    pub(crate) fn notify_sidebar(&self, cx: &mut Context<Self>) {
        if let Some(view) = &self.sidebar_view {
            view.update(cx, |_, cx| cx.notify());
        } else {
            cx.notify();
        }
    }
    pub fn trigger_quick_task(&mut self, kind: &str, cx: &mut Context<Self>) {
        let command = match kind {
            "test" => "cargo test -p pi-agent-core",
            "clippy" => "cargo clippy -p pi-agent-core",
            "build" => "cargo check -p pi-desktop",
            _ => return,
        };
        self.submit_prompt(format!("$ {command}"), cx);
    }
}
fn main() {
    match installer::handle_cli_args() {
        Ok(true) => return,
        Ok(false) => {}
        Err(error) => {
            eprintln!("Startup command failed: {error:#}");
            std::process::exit(1);
        }
    }
    installer::windows_tools::prepend_bundled_coreutils_to_process_path();
    tracing_subscriber::fmt::init();
    let cli_payload =
        single_instance::parse_cli_launch_args(std::env::args().skip(1));
    let ipc_sock = single_instance::default_ipc_socket_path();
    if single_instance::try_forward_to_running_instance(&ipc_sock, &cli_payload) {
        return;
    }

    let identity = AppIdentity::from_environment();
    let (url_sender, mut url_receiver) = tokio::sync::mpsc::channel(16);
    let (cli_sender, mut cli_receiver) = tokio::sync::mpsc::channel(16);
    if !cli_payload.is_empty() {
        let _ = cli_sender.try_send(cli_payload);
    }
    single_instance::start_ipc_listener(ipc_sock, cli_sender.clone());
    for argument in std::env::args().skip(1) {
        agentconfig_links::enqueue_url(&url_sender, argument);
    }
    #[cfg(feature = "nsh-ui")]
    nsh_runtime::init_ui_sets();
    let application = gpui_kit::application().with_assets(gpui_kit::assets::AllAssets);
    let cli_sender_urls = cli_sender.clone();
    application.on_open_urls(move |urls| {
        for url in urls {
            if let Some(deep) = single_instance::parse_codex_deep_link(&url) {
                let _ = cli_sender_urls.try_send(deep);
            } else {
                agentconfig_links::enqueue_url(&url_sender, url);
            }
        }
    });
    application.run(move |cx| {
        gpui_kit::init(cx);
        interactions::bind_keys(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1200.), px(800.)),
                cx,
            ))),
            window_min_size: Some(size(px(480.), px(640.))),
            titlebar: Some(TitlebarOptions {
                title: Some(identity.brand_name.clone().into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(22.), px(23.))),
            }),
            ..Default::default()
        };
        let (window_handle, view) = gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| projects::DesktopShell::new(window, cx))
        })
        .expect("open workbench");
        let view_cli = view.clone();
        cx.spawn(async move |cx| {
            while let Some(url) = url_receiver.recv().await {
                if cx
                    .update_window(window_handle, |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.receive_agentconfig_url(&url, window, cx);
                        });
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            while let Some(payload) = cli_receiver.recv().await {
                if cx
                    .update_window(window_handle, |_, window, cx| {
                        view_cli.update(cx, |this, cx| {
                            this.handle_cli_launch(payload, window, cx);
                        });
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    });
}
