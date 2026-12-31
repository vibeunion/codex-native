use cnx_app::{desktop_state, file_browser};
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::gpui::{self, Entity, Task};
use std::collections::{HashMap, HashSet};

pub(crate) use cnx_desktop_review::{GitHubInputs, GitHubState, GitToolsState, ReviewUiState};
pub(crate) use cnx_desktop_workspace_tools::{
    DevPreviewInputs, DevPreviewState, FileDevToolsState, OpenFileTab, WorkspaceOpsState,
};

pub(crate) use cnx_desktop_settings::{
    AgentConfigState, CodexEcosystemState, CodexImportState, McpUiState, PolicyHooksState,
    SyncRemoteState,
};

pub(crate) use cnx_desktop_terminal::TerminalUiState;
pub(crate) use cnx_desktop_workflows::{
    AutomationInputs, AutomationState, SkillPromptInputs, SkillPromptState,
};

#[derive(Clone, Debug)]
pub(crate) struct BlockedActionNotice {
    pub(crate) tool_name: String,
    pub(crate) action_preview: String,
    pub(crate) reason: String,
}

pub(crate) struct AuxUiState {
    pub(crate) subagent_name_input: Entity<InputState>,
    pub(crate) subagent_desc_input: Entity<InputState>,
    pub(crate) subagent_tools_input: Entity<InputState>,
    pub(crate) subagent_prompt_input: Entity<TextareaState>,
    pub(crate) subagent_notice: String,
    pub(crate) subagent_steer_target: Option<(String, String)>,
    pub(crate) subagent_steer_input: Entity<InputState>,
    pub(crate) voice_cli_input: Entity<InputState>,
    pub(crate) voice_model_input: Entity<InputState>,
    pub(crate) voice_lang_input: Entity<InputState>,
    pub(crate) voice_download_busy: bool,
    pub(crate) voice_notice: String,
    pub(crate) voice_prefix: Option<String>,
    /// Finalized transcript segments accumulated across VAD chunks for the current recording.
    pub(crate) voice_committed: String,
    pub(crate) audio_transcribing: bool,
    pub(crate) side_chat_open: bool,
    pub(crate) side_chat_messages: Vec<cnx_runtime::Message>,
    pub(crate) side_chat_input: Entity<InputState>,
    pub(crate) side_chat_busy: bool,
    pub(crate) side_chat_error: Option<String>,
    pub(crate) side_chat_task: Option<Task<()>>,
    pub(crate) active_side_chat_id: Option<String>,
    pub(crate) dismissed_interrupted_sessions: HashSet<String>,
    pub(crate) last_blocked_action: Option<BlockedActionNotice>,
    pub(crate) worktree_checkout_warning: Option<String>,
    pub(crate) open_file_disk_stamp: Option<(String, u64, u128)>,
    pub(crate) browser_dirty_nav_confirm: Option<String>,
    pub(crate) status_popover_tab: u8,
    pub(crate) vim_pending_count: Option<usize>,
    pub(crate) vim_pending_d: bool,
    pub(crate) composer_redo_stack: Vec<String>,
    pub(crate) history_workbench_filter: u8,
    pub(crate) browser_dom_audit_summary: Option<String>,
    pub(crate) hooks_inspector_open: bool,
    pub(crate) presets_popover_open: bool,
    pub(crate) subagent_inspector_open: bool,
    pub(crate) selected_subagent_worker_id: Option<String>,
    pub(crate) pending_destructive_confirm: Option<(String, String, String)>,
    pub(crate) split_session_id: Option<String>,
    pub(crate) split_thread_list: gpui::ListState,
    pub(crate) split_thread_sig: std::cell::Cell<(u64, usize)>,
    pub(crate) split_composer_input: Entity<TextareaState>,
    pub(crate) best_of_n: usize,
    pub(crate) arena_models_input: Entity<InputState>,
    pub(crate) active_arena: Option<desktop_state::ArenaRun>,
    pub(crate) shortcut_action_selected: String,
    pub(crate) shortcut_key_input: Entity<InputState>,
    pub(crate) shortcut_notice: String,
    pub(crate) shortcuts_modal_open: bool,
    pub(crate) shortcuts_filter_input: Entity<InputState>,
    pub(crate) shortcut_search_input: Entity<InputState>,
    pub(crate) web_search_searxng_input: Entity<InputState>,
    pub(crate) web_search_brave_input: Entity<InputState>,
    pub(crate) web_search_tavily_input: Entity<InputState>,
    pub(crate) usage_ledger: Vec<desktop_state::UsageLedgerEntry>,
    pub(crate) usage_analytics_window_days: Option<u64>,
    pub(crate) usage_analytics_events: Vec<cnx_runtime::usage_analytics::UsageEventRecord>,
    pub(crate) usage_analytics_notice: String,
    pub(crate) export_notice: String,
    pub(crate) settings_bundle_path_input: Entity<InputState>,
    pub(crate) settings_bundle_notice: String,
    pub(crate) session_archive_path_input: Entity<InputState>,
    pub(crate) session_archive_notice: String,
    pub(crate) session_archive_busy: bool,
    pub(crate) session_import_path_input: Entity<InputState>,
    pub(crate) session_import_notice: String,
    pub(crate) thread_outline_open: bool,
    pub(crate) thread_find_open: bool,
    pub(crate) thread_find_input: Entity<InputState>,
    pub(crate) thread_find_cursor: usize,
    pub(crate) thread_notes_open: bool,
    pub(crate) thread_notes_input: Entity<TextareaState>,
    pub(crate) context_xray_open: bool,
    pub(crate) disabled_instruction_labels: HashSet<String>,
    pub(crate) context_include_skills: bool,
    pub(crate) context_include_memories: bool,
    pub(crate) context_include_docs: bool,
    pub(crate) xray_breakdown_open: bool,
    pub(crate) last_doctor_report: Option<cnx_runtime::doctor::DoctorReport>,
    pub(crate) last_cache_cleanup: Option<cnx_runtime::doctor::CacheCleanupResult>,
    pub(crate) last_provider_telemetry: Option<cnx_runtime::ProviderRateLimitInfo>,
    pub(crate) permissions_report: cnx_runtime::tools::desktop::DesktopPermissionsReport,
    pub(crate) permissions_notice: String,
    pub(crate) permissions_poll_task: Option<Task<()>>,
    pub(crate) pending_code_apply_preview:
        Option<(String, String, file_browser::CodeBlockDiffPreview)>,
    pub(crate) session_linked_issues: HashMap<String, u64>,
    pub(crate) editing_rewind_files: bool,
    pub(crate) tool_errors_only_filter: bool,
    pub(crate) vim_normal_mode: bool,
    pub(crate) composer_undo_stack: Vec<String>,
    pub(crate) restoring_composer_undo: bool,
    pub(crate) armed_goal_sessions: HashSet<String>,
    pub(crate) persistent_goal_sessions: HashSet<String>,
    pub(crate) model_picker_try_in_thread: bool,
    pub(crate) widget_states: crate::widget_state_model::SessionWidgetStateStore,
    pub(crate) draft_quote_chips:
        HashMap<String, Vec<crate::widget_state_model::ComposerQuoteChip>>,
    pub(crate) quote_chip_seq: u64,
    pub(crate) last_thread_interaction_at: Option<std::time::Instant>,
    pub(crate) review_repo_scope_filter: Option<String>,
    pub(crate) conversation_only_saved_chrome: Option<(bool, bool)>,
    pub(crate) budget_toast_alerted_level: HashMap<String, u8>,
    pub(crate) extension_slots: Vec<crate::extension_slots::ExtensionSlotDescriptor>,
    pub(crate) composer_ext_status_collapsed: bool,
    pub(crate) stopped_extension_ids: HashSet<String>,
    pub(crate) reconnecting_extension_ids: HashSet<String>,
    pub(crate) pending_codex_rollbacks: HashMap<String, u32>,
    /// Pointer is inside the composer input shell (for suggestion visibility).
    pub(crate) composer_shell_hovered: bool,
    /// Pointer is inside the composer suggestion popup.
    pub(crate) composer_popup_hovered: bool,
    /// Suggestions were dismissed because the pointer left the composer area.
    pub(crate) composer_suggestions_dismissed: bool,
    /// Cache key for the currently dragged external path set.
    pub(crate) composer_drop_preview_key: String,
    /// Pre-classified hover hint for external file drag over the composer.
    pub(crate) composer_drop_preview: Option<(bool, String)>,
}

macro_rules! impl_domain_state_slots {
    ($($ty:ty => $mask:expr),+ $(,)?) => {
        $(
            impl cnx_desktop_kernel::StateSlot for $ty {
                const DOMAIN_MASK: u8 = $mask;
            }
        )+
    };
}

impl_domain_state_slots!(
    AuxUiState => cnx_desktop_kernel::DOMAIN_COMPOSER | cnx_desktop_kernel::DOMAIN_TRANSCRIPT,
);
