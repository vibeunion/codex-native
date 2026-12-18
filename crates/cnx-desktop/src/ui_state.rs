use cnx_app::{desktop_state, file_browser, fts_index, workspace_trust};
use gpui_kit::component::input::InputState;
use gpui_kit::component::select::SelectState;
use gpui_kit::gpui::{Entity, FocusHandle, Pixels, Task, WindowHandle};
use gpui_kit::{gpui, Image, ScrollHandle};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use crate::{
    automation_ui, cdp_canvas, command_palette, floating_hud, installer, interactions, native_tray,
    panels, projects, settings, skill_capture, sub_views, voice_input, workbench,
    workflow_timeline, ActivityEvent, MessageFeedback, PastedSnippetChip, PendingMcpElicitation,
    PendingMcpSampling, PreviewInteractionMode, RightPanelTab, SidebarStatusFilter,
    ThreadViewFilter,
};

pub(crate) type UserMsgHeightCache =
    std::cell::RefCell<HashMap<(String, usize, i32, i32), Option<Pixels>>>;
pub(crate) type AssistantSegmentCache = std::cell::RefCell<
    HashMap<
        String,
        (
            usize,
            u64,
            std::sync::Arc<workbench::CachedAssistantContent>,
        ),
    >,
>;

#[derive(Clone)]
pub(crate) struct AssistantPrefixCacheEntry {
    pub(crate) workspace: PathBuf,
    pub(crate) prefix_len: usize,
    pub(crate) prefix_hash: u64,
    pub(crate) segments: Vec<workbench::CachedAssistantSegment>,
    pub(crate) has_table: bool,
}

pub(crate) type AssistantPrefixCache =
    std::cell::RefCell<HashMap<String, AssistantPrefixCacheEntry>>;
pub(crate) type CrossToolRulesCache =
    std::cell::RefCell<Option<(PathBuf, std::time::Instant, String)>>;
pub(crate) type TeamConfigExistsCache =
    std::cell::RefCell<Option<(PathBuf, std::time::Instant, bool)>>;
pub(crate) type InstallInfoCache =
    std::cell::RefCell<Option<(std::time::Instant, Option<PathBuf>)>>;
pub(crate) type ContextUsageCache = std::cell::RefCell<
    Option<(
        String,
        usize,
        usize,
        String,
        cnx_runtime::compact::ContextUsage,
    )>,
>;
pub(crate) type ThreadFindCache =
    std::cell::RefCell<Option<(String, String, usize, usize, Arc<Vec<String>>)>>;
pub(crate) type ReviewSymbolsCache =
    std::cell::RefCell<Option<(u64, std::sync::Arc<Vec<(String, usize)>>)>>;
pub(crate) type ReviewSearchHitsCache = std::cell::RefCell<Option<(u64, String, usize)>>;
pub(crate) type FileOutlineCache = std::cell::RefCell<
    Option<(
        String,
        usize,
        u64,
        std::sync::Arc<Vec<file_browser::FileSymbolItem>>,
    )>,
>;
pub(crate) type FileTestsCache = std::cell::RefCell<
    Option<(
        PathBuf,
        String,
        usize,
        u64,
        std::sync::Arc<Vec<file_browser::DetectedFileTest>>,
    )>,
>;
pub(crate) type TabularFilterCache =
    std::cell::RefCell<Option<(usize, usize, String, usize, std::sync::Arc<Vec<usize>>)>>;
pub(crate) type ContextInstructionsCache = std::cell::RefCell<
    Option<(
        PathBuf,
        u64,
        std::time::Instant,
        Vec<cnx_runtime::workspace_context::WorkspaceInstruction>,
    )>,
>;
pub(crate) type ContextXrayCache =
    std::cell::RefCell<Option<(u64, cnx_runtime::PromptContextBreakdown)>>;
pub(crate) type ActivityUsageCache = std::cell::RefCell<
    Option<(
        u64,
        settings::LocalUsage,
        f64,
        Vec<desktop_state::UsageBucketSummary>,
        Vec<desktop_state::UsageBucketSummary>,
        Vec<desktop_state::UsageBucketSummary>,
    )>,
>;
pub(crate) type SidebarListCache = std::cell::RefCell<Option<(u64, usize, Arc<Vec<usize>>)>>;
pub(crate) type UsageAnalyticsSummaryCache = std::cell::RefCell<
    Option<(
        usize,
        u64,
        Option<u64>,
        u64,
        Arc<cnx_runtime::usage_analytics::UsageAnalyticsSummary>,
    )>,
>;

pub(crate) type TranscriptHitCache =
    std::cell::RefCell<Option<(String, Vec<cnx_runtime::TranscriptSearchHit>)>>;
pub(crate) type SearchMemoryCache =
    std::cell::RefCell<Option<(String, u64, Vec<cnx_runtime::TranscriptSearchHit>)>>;
pub(crate) type SearchMergedCache =
    std::cell::RefCell<Option<(String, u64, u64, Arc<Vec<cnx_runtime::TranscriptSearchHit>>)>>;
pub(crate) type ThreadOutlineCache = std::cell::RefCell<
    Option<(
        String,
        usize,
        u64,
        usize,
        Arc<Vec<workbench::ThreadOutlineItem>>,
    )>,
>;
pub(crate) type PtyFileRefsCache =
    std::cell::RefCell<Option<(u64, u64, PathBuf, Arc<Vec<file_browser::ExtractedFileRef>>)>>;
pub(crate) type TerminalSearchCache =
    std::cell::RefCell<Option<(u64, u64, String, Arc<Vec<usize>>)>>;
pub(crate) type MarketplaceViewCache = std::cell::RefCell<
    Option<(
        u64,
        Arc<Vec<usize>>,
        Arc<HashSet<String>>,
        Arc<HashSet<String>>,
        Arc<HashSet<String>>,
    )>,
>;
pub(crate) type SubagentProfilesData = Arc<(
    Vec<cnx_runtime::workspace_context::SubagentProfile>,
    Vec<cnx_runtime::workspace_context::ProfileDiagnostic>,
)>;

pub(crate) struct CachedSubagentProfiles {
    pub(crate) workspace: PathBuf,
    pub(crate) dirs_sig: u64,
    pub(crate) fetched_at: std::time::Instant,
    pub(crate) refreshing: bool,
    pub(crate) version: u64,
    pub(crate) data: Arc<(
        Vec<cnx_runtime::workspace_context::SubagentProfile>,
        Vec<cnx_runtime::workspace_context::ProfileDiagnostic>,
    )>,
}

pub(crate) struct CachedGeneralContext {
    pub(crate) workspace: PathBuf,
    pub(crate) fetched_at: std::time::Instant,
    pub(crate) refreshing: bool,
    pub(crate) labels: Vec<String>,
    pub(crate) has_ignore: bool,
}

pub(crate) struct CachedWorkspaceTrust {
    pub(crate) workspace: PathBuf,
    pub(crate) fetched_at: std::time::Instant,
    pub(crate) refreshing: bool,
    pub(crate) report: Arc<workspace_trust::WorkspaceTrustReport>,
}

pub(crate) struct CachedDiskSkills {
    pub(crate) workspace: PathBuf,
    pub(crate) fetched_at: std::time::Instant,
    pub(crate) refreshing: bool,
    pub(crate) entries: Arc<Vec<cnx_runtime::skills::DiskSkillEntry>>,
}

pub(crate) struct CachedWorkspaceHooks {
    pub(crate) workspace: PathBuf,
    pub(crate) fetched_at: std::time::Instant,
    pub(crate) refreshing: bool,
    pub(crate) hooks: Arc<Vec<cnx_runtime::HookConfig>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HookTrustAuditEntry {
    pub(crate) hook: cnx_runtime::HookConfig,
    pub(crate) trust_key: String,
    pub(crate) status: cnx_runtime::HookTrustStatus,
}

pub(crate) struct CachedHookTrustEntries {
    pub(crate) workspace: PathBuf,
    pub(crate) config_sig: u64,
    pub(crate) fetched_at: std::time::Instant,
    pub(crate) refreshing: bool,
    pub(crate) entries: Arc<Vec<HookTrustAuditEntry>>,
}

pub(crate) struct CachedPersistedSubagentRuns {
    pub(crate) fetched_at: std::time::Instant,
    pub(crate) refreshing: bool,
    pub(crate) runs: Arc<Vec<cnx_runtime::PersistedSubagentRun>>,
}

pub(crate) struct CachedWorkspaceMcpScan {
    pub(crate) workspace: PathBuf,
    pub(crate) fetched_at: std::time::Instant,
    pub(crate) refreshing: bool,
    pub(crate) report: Arc<file_browser::WorkspaceMcpScanReport>,
}

#[allow(dead_code)]
pub(crate) struct CachedWorkspaceGitTree {
    pub(crate) workspace: PathBuf,
    pub(crate) fetched_at: std::time::Instant,
    pub(crate) refreshing: bool,
    pub(crate) version: u64,
    pub(crate) map: Arc<HashMap<String, file_browser::FileGitStatus>>,
}

#[derive(Default)]
pub(crate) struct RenderCaches {
    pub(crate) tool_image_cache: std::cell::RefCell<HashMap<String, Arc<Image>>>,
    pub(crate) search_fts_cache: TranscriptHitCache,
    pub(crate) search_fts_ver: std::cell::Cell<u64>,
    pub(crate) search_memory_cache: SearchMemoryCache,
    pub(crate) search_merged_cache: SearchMergedCache,
    pub(crate) user_msg_height_cache: UserMsgHeightCache,
    pub(crate) assistant_segment_cache: AssistantSegmentCache,
    pub(crate) assistant_prefix_cache: AssistantPrefixCache,
    pub(crate) frame_telemetry: std::cell::RefCell<crate::frame_telemetry::FrameTelemetryStore>,
    pub(crate) last_remote_snapshot_at: std::cell::Cell<Option<std::time::Instant>>,
    pub(crate) cached_voice_ready: std::cell::Cell<Option<(std::time::Instant, bool)>>,
    pub(crate) review_symbols_cache: ReviewSymbolsCache,
    pub(crate) review_search_hits_cache: ReviewSearchHitsCache,
    pub(crate) file_outline_cache: FileOutlineCache,
    pub(crate) file_tests_cache: FileTestsCache,
    pub(crate) tabular_filter_cache: TabularFilterCache,
    pub(crate) last_synced_theme: std::cell::Cell<Option<(bool, i32)>>,
    pub(crate) context_usage_cache: ContextUsageCache,
    pub(crate) thread_find_cache: ThreadFindCache,
    pub(crate) thread_outline_cache: ThreadOutlineCache,
    pub(crate) context_instructions_cache: ContextInstructionsCache,
    pub(crate) context_xray_cache: ContextXrayCache,
    pub(crate) activity_usage_cache: ActivityUsageCache,
    pub(crate) transcript_window_cache:
        std::cell::RefCell<Option<Arc<workbench::CachedTranscriptWindow>>>,
    pub(crate) team_config_exists_cache: TeamConfigExistsCache,
    pub(crate) install_info_cache: InstallInfoCache,
    pub(crate) review_diff_cache: std::cell::RefCell<Option<panels::CachedReviewDiff>>,
    pub(crate) review_flat_rows_cache: std::cell::RefCell<Option<panels::CachedFlatReviewRows>>,
    pub(crate) review_all_files_cache:
        std::cell::RefCell<Option<(u64, std::sync::Arc<Vec<panels::AllFilesDiffRow>>)>>,
    pub(crate) sidebar_list_cache: SidebarListCache,
    pub(crate) subagent_profiles_cache: std::cell::RefCell<Option<CachedSubagentProfiles>>,
    pub(crate) general_context_cache: std::cell::RefCell<Option<CachedGeneralContext>>,
    pub(crate) workspace_trust_cache: std::cell::RefCell<Option<CachedWorkspaceTrust>>,
    pub(crate) disk_skills_cache: std::cell::RefCell<Option<CachedDiskSkills>>,
    pub(crate) workspace_hooks_cache: std::cell::RefCell<Option<CachedWorkspaceHooks>>,
    pub(crate) hook_trust_cache: std::cell::RefCell<Option<CachedHookTrustEntries>>,
    pub(crate) subagent_runs_cache: std::cell::RefCell<Option<CachedPersistedSubagentRuns>>,
    pub(crate) usage_analytics_summary_cache: UsageAnalyticsSummaryCache,
    pub(crate) composer_popup_cache: std::cell::RefCell<Option<workbench::CachedComposerPopup>>,
    pub(crate) approval_preview_cache: std::cell::RefCell<Option<workbench::CachedApprovalPreview>>,
    pub(crate) palette_items_cache:
        std::cell::RefCell<Option<(u64, Arc<Vec<command_palette::PaletteItem>>)>>,
    pub(crate) terminal_search_cache: TerminalSearchCache,
    pub(crate) pty_file_refs_cache: PtyFileRefsCache,
    pub(crate) pty_file_refs_inflight: std::cell::Cell<Option<(u64, u64)>>,
    pub(crate) file_preview_cache: std::cell::RefCell<Option<panels::CachedFilePreview>>,
    pub(crate) file_tree_cache: std::cell::RefCell<Option<panels::CachedFileTree>>,
    pub(crate) workspace_mcp_scan_cache: std::cell::RefCell<Option<CachedWorkspaceMcpScan>>,
    pub(crate) workspace_git_tree_cache: std::cell::RefCell<Option<CachedWorkspaceGitTree>>,
    pub(crate) skills_untranslated_cache: std::cell::RefCell<Option<(u64, usize)>>,
    pub(crate) marketplace_view_cache: MarketplaceViewCache,
    pub(crate) cross_tool_rules_cache: CrossToolRulesCache,
}

pub(crate) struct SettingsUiState {
    pub(crate) settings_general_language: Entity<SelectState<settings::SettingsChoices>>,
    pub(crate) settings_engine: Entity<SelectState<settings::SettingsChoices>>,
    pub(crate) settings_auth_provider: Entity<SelectState<settings::SettingsChoices>>,
    pub(crate) settings_appearance_theme: Entity<SelectState<settings::SettingsChoices>>,
    pub(crate) settings_footer_language: Entity<SelectState<settings::SettingsChoices>>,
    pub(crate) settings_footer_theme: Entity<SelectState<settings::SettingsChoices>>,
    pub(crate) settings_search_input: Entity<InputState>,
    pub(crate) settings_base_input: Entity<InputState>,
    pub(crate) settings_key_input: Entity<InputState>,
    pub(crate) settings_model_input: Entity<InputState>,
    pub(crate) settings_font_input: Entity<InputState>,
    pub(crate) settings_code_font_input: Entity<InputState>,
    pub(crate) settings_terminal_font_input: Entity<InputState>,
    pub(crate) usage_activity_mode: crate::usage_stats_model::UsageActivityMode,
    pub(crate) usage_trend_range: crate::usage_stats_model::UsageTrendRange,
    pub(crate) usage_hovered_cell: Option<(usize, usize)>,
    pub(crate) usage_hovered_trend_day: Option<usize>,
    pub(crate) show_settings: bool,
    pub(crate) settings_section: settings::Section,
    pub(crate) settings_expanded_cards: HashSet<&'static str>,
    pub(crate) settings_saved: bool,
    pub(crate) settings_error: String,
    pub(crate) extensions_tab: usize,
    pub(crate) usage_tab: usize,
    pub(crate) subagent_form_open: bool,
    pub(crate) custom_prompt_form_open: bool,
    pub(crate) rule_form_open: bool,
    pub(crate) hook_form_open: bool,
    pub(crate) shortcut_editor_open: bool,
    pub(crate) update_repo_editor_open: bool,
}

pub(crate) struct ProviderUiState {
    pub(crate) provider_registry_store: cnx_runtime::provider_registry::ProviderRegistryStore,
    pub(crate) provider_registry: cnx_runtime::provider_registry::ProviderRegistry,
    pub(crate) selected_node: settings::ProviderNavSelection,
    pub(crate) loaded_channel_id: Option<String>,
    pub(crate) account_label_input: Entity<InputState>,
    pub(crate) account_oauth_provider: Entity<SelectState<settings::SettingsChoices>>,
    pub(crate) channel_name_input: Entity<InputState>,
    pub(crate) channel_base_input: Entity<InputState>,
    pub(crate) channel_key_input: Entity<InputState>,
    pub(crate) channel_wire_api: cnx_runtime::provider_registry::WireApi,
    pub(crate) channel_fetching_id: Option<String>,
    pub(crate) model_search_input: Entity<InputState>,
    pub(crate) model_status_filter: settings::ModelStatusFilter,
    pub(crate) custom_model_input: Entity<InputState>,
    pub(crate) discovery_open: bool,
    pub(crate) discovery_channel_id: Option<String>,
    pub(crate) discovered_models: Vec<cnx_runtime::FetchedModelInfo>,
    pub(crate) discovery_selected_ids: HashSet<String>,
    pub(crate) discovery_search_input: Entity<InputState>,
    pub(crate) discovery_vendor_filter: Option<String>,
    pub(crate) discovery_unadded_only: bool,
    pub(crate) probing_model_key: Option<String>,
    pub(crate) model_probe_results: HashMap<String, cnx_runtime::ModelProbeResult>,
    pub(crate) editing_metadata_model_key: Option<String>,
    pub(crate) meta_display_name_input: Entity<InputState>,
    pub(crate) meta_context_window_input: Entity<InputState>,
    pub(crate) meta_max_output_input: Entity<InputState>,
    pub(crate) meta_vision_override: Option<bool>,
    pub(crate) ccswitch_link_input: Entity<InputState>,
    pub(crate) ccswitch_preview: Option<cnx_runtime::ccswitch::CcswitchCodexProvider>,
    pub(crate) ccswitch_activate: bool,
    pub(crate) ccswitch_error: String,
}

pub(crate) struct SidebarState {
    pub(crate) sidebar_visible: bool,
    pub(crate) search_open: bool,
    pub(crate) search_input: Entity<InputState>,
    pub(crate) task_filter: workbench::TaskFilter,
    pub(crate) sidebar_status_filter: SidebarStatusFilter,
    pub(crate) sidebar_tag_filter: Option<String>,
    pub(crate) tag_editor_session_id: Option<String>,
    pub(crate) tag_input: Entity<InputState>,
    pub(crate) sidebar_batch_mode: bool,
    pub(crate) sidebar_selected_ids: HashSet<String>,
    pub(crate) show_archived_sessions: bool,
    pub(crate) show_all_project_threads: bool,
    pub(crate) renaming_session_id: Option<String>,
    pub(crate) rename_session_input: Entity<InputState>,
    pub(crate) selected_nav: &'static str,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DraftExecutionTarget {
    #[default]
    Local,
    Worktree,
    Cloud,
}

pub(crate) struct ProjectNavState {
    pub(crate) project_menu: Entity<gpui_kit::component::list::ListState<projects::ProjectList>>,
    pub(crate) project_menu_open: bool,
    pub(crate) project_selecting: bool,
    pub(crate) project_navigation_generation: u64,
    pub(crate) project_error: String,
    pub(crate) project_trigger_focus: FocusHandle,
    pub(crate) project_selection: Option<Task<()>>,
    pub(crate) project_tree_groups: Vec<projects::ProjectTreeGroup>,
    pub(crate) collapsed_projects: HashSet<PathBuf>,
    pub(crate) standalone_threads: Vec<projects::ProjectThreadItem>,
    pub(crate) recents_collapsed: bool,
    pub(crate) draft_execution_target: DraftExecutionTarget,
    pub(crate) draft_execution_preparing: bool,
}

pub(crate) struct DraftState {
    pub(crate) drafts: HashMap<String, String>,
    pub(crate) draft_skills: HashMap<String, Vec<String>>,
    pub(crate) draft_files: HashMap<String, Vec<String>>,
    pub(crate) draft_images: HashMap<String, Vec<cnx_runtime::ImageAttachment>>,
    pub(crate) draft_pasted_snippets: HashMap<String, Vec<PastedSnippetChip>>,
    pub(crate) pasted_snippet_seq: u64,
    pub(crate) expanded_pasted_snippet_id: Option<String>,
    pub(crate) attachment_notice: Option<String>,
    pub(crate) attachment_notice_seq: u64,
    pub(crate) inline_annotations:
        HashMap<String, crate::inline_annotations::InlineAnnotationQueue>,
    pub(crate) active_annotation_target:
        Option<(crate::inline_annotations::AnnotationTargetKind, String, String, String)>,
}

pub(crate) struct ActivityState {
    pub(crate) activity_events: std::collections::VecDeque<ActivityEvent>,
    pub(crate) activity_next_id: u64,
    pub(crate) activity_unread: usize,
    pub(crate) activity_drawer_open: bool,
    pub(crate) activity_filter: u8,
    pub(crate) activity_status_filter: u8,
}

pub(crate) const DOMAIN_COMPOSER: u8 = 1 << 0;
pub(crate) const DOMAIN_TERMINAL: u8 = 1 << 1;
pub(crate) const DOMAIN_REVIEW: u8 = 1 << 2;
pub(crate) const DOMAIN_SIDEBAR: u8 = 1 << 3;
pub(crate) const DOMAIN_TRANSCRIPT: u8 = 1 << 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DomainRenderEpochs {
    pub(crate) root_broadcast: u64,
    pub(crate) composer: u64,
    pub(crate) terminal: u64,
    pub(crate) review: u64,
    pub(crate) sidebar: u64,
    pub(crate) transcript: u64,
}

impl DomainRenderEpochs {
    pub(crate) fn bump_mask(&mut self, mask: u8) {
        if mask & DOMAIN_COMPOSER != 0 {
            self.composer = self.composer.wrapping_add(1);
        }
        if mask & DOMAIN_TERMINAL != 0 {
            self.terminal = self.terminal.wrapping_add(1);
        }
        if mask & DOMAIN_REVIEW != 0 {
            self.review = self.review.wrapping_add(1);
        }
        if mask & DOMAIN_SIDEBAR != 0 {
            self.sidebar = self.sidebar.wrapping_add(1);
        }
        if mask & DOMAIN_TRANSCRIPT != 0 {
            self.transcript = self.transcript.wrapping_add(1);
        }
    }
}

#[derive(Default)]
pub(crate) struct SubViews {
    pub(crate) composer_view: Option<Entity<sub_views::ComposerView>>,
    pub(crate) terminal_view: Option<Entity<sub_views::TerminalDrawerView>>,
    pub(crate) review_pane_view: Option<Entity<sub_views::ReviewPaneView>>,
    pub(crate) sidebar_view: Option<Entity<sub_views::SidebarView>>,
    pub(crate) transcript_view: Option<Entity<sub_views::TranscriptView>>,
    pub(crate) epochs: std::cell::Cell<DomainRenderEpochs>,
    pub(crate) domain_gate_active: std::cell::Cell<bool>,
}

pub(crate) struct ScrollUiState {
    pub(crate) root_focus: FocusHandle,
    pub(crate) transcript_focus: FocusHandle,
    pub(crate) scroll_pinned: bool,
    pub(crate) scroll_memory: HashMap<String, (gpui::ListState, bool)>,
    pub(crate) transcript_list: gpui::ListState,
    pub(crate) transcript_list_sync: std::cell::Cell<(u64, usize, usize, usize)>,
    pub(crate) file_preview_scroll: gpui::UniformListScrollHandle,
    pub(crate) review_diff_list: gpui::ListState,
    pub(crate) review_diff_list_sig: std::cell::Cell<u64>,
    pub(crate) review_all_files_list: gpui::ListState,
    pub(crate) review_all_files_sig: std::cell::Cell<u64>,
    pub(crate) transcript_visible_limit: usize,
    pub(crate) transcript_window_anchor: Option<usize>,
    pub(crate) tool_output_scroll: std::cell::RefCell<HashMap<String, ScrollHandle>>,
    pub(crate) reasoning_scroll_follow:
        std::cell::RefCell<HashMap<String, std::rc::Rc<std::cell::Cell<bool>>>>,
    pub(crate) workflow_scroll: std::cell::RefCell<HashMap<String, workflow_timeline::Viewport>>,
    pub(crate) workflow_card_focus: std::cell::RefCell<HashMap<String, FocusHandle>>,
    pub(crate) message_action_focus: std::cell::RefCell<HashMap<String, FocusHandle>>,
    pub(crate) reasoning_summary_rolls:
        std::cell::RefCell<HashMap<String, workbench::ReasoningSummaryRoll>>,
    pub(crate) reasoning_roll_wake: std::cell::RefCell<Option<std::time::Instant>>,
    pub(crate) greeting_refresh: std::cell::RefCell<Option<Task<()>>>,
    pub(crate) copy_reset: std::cell::RefCell<Option<Task<()>>>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SplitterDragKind {
    Sidebar {
        start_x: f32,
        start_w: u16,
    },
    RightPanel {
        start_x: f32,
        start_w: u16,
    },
    Terminal {
        start_y: f32,
        start_h: u16,
    },
    #[allow(dead_code)]
    TerminalPane {
        group_id: String,
        split_id: String,
        axis: crate::terminal_split::SplitAxis,
        start_pos: f32,
        span_px: f32,
        start_ratio: f32,
    },
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PinnedInspectorTarget {
    File {
        rel_path: String,
        line: Option<usize>,
    },
    DiffFile {
        rel_path: Option<String>,
        mode: cnx_app::review::ReviewMode,
    },
    Trajectory {
        role_filter: u8,
    },
    Problems,
    Logs,
    Artifact {
        id: String,
        title: String,
        kind: String,
        content: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PinnedInspectorTab {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) target: PinnedInspectorTarget,
}

const MAX_PERSISTED_ARTIFACT_BYTES: usize = 32 * 1024;

impl PinnedInspectorTab {
    pub(crate) fn to_persisted(&self) -> cnx_app::desktop_state::PersistedPinnedInspectorTab {
        use cnx_app::desktop_state::{PersistedPinnedInspectorTab, PersistedPinnedInspectorTarget};
        let target = match &self.target {
            PinnedInspectorTarget::File { rel_path, line } => {
                PersistedPinnedInspectorTarget::File {
                    rel_path: rel_path.clone(),
                    line: *line,
                }
            }
            PinnedInspectorTarget::DiffFile { rel_path, mode } => {
                let mode_key = match mode {
                    cnx_app::review::ReviewMode::Unstaged => "unstaged",
                    cnx_app::review::ReviewMode::Staged => "staged",
                    cnx_app::review::ReviewMode::Branch => "branch",
                    cnx_app::review::ReviewMode::LastTurn => "last_turn",
                    cnx_app::review::ReviewMode::Untracked => "untracked",
                }
                .to_string();
                PersistedPinnedInspectorTarget::DiffFile {
                    rel_path: rel_path.clone(),
                    mode_key,
                }
            }
            PinnedInspectorTarget::Trajectory { role_filter } => {
                PersistedPinnedInspectorTarget::Trajectory {
                    role_filter: *role_filter,
                }
            }
            PinnedInspectorTarget::Problems => PersistedPinnedInspectorTarget::Problems,
            PinnedInspectorTarget::Logs => PersistedPinnedInspectorTarget::Logs,
            PinnedInspectorTarget::Artifact {
                id,
                title,
                kind,
                content,
            } => {
                let bounded = if content.len() <= MAX_PERSISTED_ARTIFACT_BYTES {
                    content.clone()
                } else {
                    let mut end = MAX_PERSISTED_ARTIFACT_BYTES;
                    while !content.is_char_boundary(end) {
                        end -= 1;
                    }
                    content[..end].to_string()
                };
                PersistedPinnedInspectorTarget::Artifact {
                    id: id.clone(),
                    title: title.clone(),
                    artifact_kind: kind.clone(),
                    content: bounded,
                }
            }
        };
        PersistedPinnedInspectorTab {
            id: self.id.clone(),
            label: self.label.clone(),
            target,
        }
    }

    pub(crate) fn from_persisted(
        saved: &cnx_app::desktop_state::PersistedPinnedInspectorTab,
    ) -> Self {
        use cnx_app::desktop_state::PersistedPinnedInspectorTarget;
        let target = match &saved.target {
            PersistedPinnedInspectorTarget::File { rel_path, line } => {
                PinnedInspectorTarget::File {
                    rel_path: rel_path.clone(),
                    line: *line,
                }
            }
            PersistedPinnedInspectorTarget::DiffFile { rel_path, mode_key } => {
                let mode = match mode_key.as_str() {
                    "staged" => cnx_app::review::ReviewMode::Staged,
                    "branch" => cnx_app::review::ReviewMode::Branch,
                    "last_turn" => cnx_app::review::ReviewMode::LastTurn,
                    "untracked" => cnx_app::review::ReviewMode::Untracked,
                    _ => cnx_app::review::ReviewMode::Unstaged,
                };
                PinnedInspectorTarget::DiffFile {
                    rel_path: rel_path.clone(),
                    mode,
                }
            }
            PersistedPinnedInspectorTarget::Trajectory { role_filter } => {
                PinnedInspectorTarget::Trajectory {
                    role_filter: *role_filter,
                }
            }
            PersistedPinnedInspectorTarget::Problems => PinnedInspectorTarget::Problems,
            PersistedPinnedInspectorTarget::Logs => PinnedInspectorTarget::Logs,
            PersistedPinnedInspectorTarget::Artifact {
                id,
                title,
                artifact_kind,
                content,
            } => PinnedInspectorTarget::Artifact {
                id: id.clone(),
                title: title.clone(),
                kind: artifact_kind.clone(),
                content: content.clone(),
            },
        };
        Self {
            id: saved.id.clone(),
            label: saved.label.clone(),
            target,
        }
    }
}

pub(crate) fn right_panel_tab_to_key(tab: RightPanelTab) -> &'static str {
    match tab {
        RightPanelTab::Summary => "summary",
        RightPanelTab::Diff => "diff",
        RightPanelTab::Files => "files",
        RightPanelTab::Search => "search",
        RightPanelTab::Preview => "preview",
        RightPanelTab::GitHub => "github",
        RightPanelTab::Worktrees => "worktrees",
        RightPanelTab::Checkpoints => "checkpoints",
        RightPanelTab::Problems => "problems",
        RightPanelTab::Logs => "logs",
    }
}

pub(crate) fn right_panel_tab_from_key(key: &str) -> RightPanelTab {
    match key.trim() {
        "summary" => RightPanelTab::Summary,
        "files" => RightPanelTab::Files,
        "search" => RightPanelTab::Search,
        "preview" => RightPanelTab::Preview,
        "github" => RightPanelTab::GitHub,
        "worktrees" => RightPanelTab::Worktrees,
        "checkpoints" => RightPanelTab::Checkpoints,
        "problems" => RightPanelTab::Problems,
        "logs" => RightPanelTab::Logs,
        _ => RightPanelTab::Diff,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EphemeralSlashCard {
    Status,
    Mcp,
}

pub(crate) struct OverlayUiState {
    pub(crate) palette_open: bool,
    pub(crate) palette_query: Entity<InputState>,
    pub(crate) palette_selected: usize,
    pub(crate) editing_message_id: Option<String>,
    pub(crate) user_question_input: Entity<InputState>,
    pub(crate) pending_mcp_elicitation: Option<PendingMcpElicitation>,
    pub(crate) pending_mcp_sampling: Option<PendingMcpSampling>,
    pub(crate) nav_back_stack: Vec<String>,
    pub(crate) nav_forward_stack: Vec<String>,
    pub(crate) right_panel_tab: RightPanelTab,
    pub(crate) preview_mode: PreviewInteractionMode,
    pub(crate) active_splitter_drag: Option<SplitterDragKind>,
    pub(crate) ephemeral_slash_card: Option<EphemeralSlashCard>,
    pub(crate) composer_prediction: Option<String>,
    pub(crate) summary_section_filter: u8,
    pub(crate) summary_draft_input: Entity<InputState>,
    pub(crate) trajectory_search_input: Entity<InputState>,
    pub(crate) trajectory_role_filter: u8,
    pub(crate) expanded_trajectory_keys: HashSet<String>,
    pub(crate) terminal_more_open: bool,
    pub(crate) review_toolbar_more_open: bool,
    pub(crate) pinned_inspector_tabs: Vec<PinnedInspectorTab>,
    pub(crate) active_pinned_tab_id: Option<String>,
    pub(crate) focused_island_index: u8,
    pub(crate) toast_stack: crate::toast_stack::ToastStack,
    pub(crate) toast_expiry_task: Option<Task<()>>,
    pub(crate) admission_popover_open: bool,
    pub(crate) read_admission_digests: HashSet<String>,
    pub(crate) ignored_admission_digests: HashSet<String>,
    pub(crate) ext_logs_source_filter: String,
    pub(crate) ext_logs_level_filter: u8,
    pub(crate) ext_logs_auto_scroll: bool,
    pub(crate) ext_logs_cleared_at_ms: i64,
    pub(crate) file_tree_create_open: bool,
    pub(crate) side_pane_full_view: bool,
    pub(crate) side_pane_float_minimized: bool,
    pub(crate) side_pane_float_answer_dismissed_id: Option<String>,
    pub(crate) expanded_plugin_config_id: Option<String>,
    pub(crate) annotation_comment_input: Entity<InputState>,
    pub(crate) pending_inline_clarifications:
        HashMap<String, Vec<cnx_runtime::UserQuestionItem>>,
    pub(crate) dismissed_worktree_bootstrap: HashSet<PathBuf>,
    pub(crate) share_selected_turns: HashSet<usize>,
    pub(crate) share_last_notice: String,
    pub(crate) automation_form_sandbox_mode: Option<cnx_runtime::SandboxMode>,
    pub(crate) automation_form_allow_network: Option<bool>,
    pub(crate) local_env_editor_open: bool,
    pub(crate) local_env_setup_input: Entity<InputState>,
    pub(crate) local_env_run_input: Entity<InputState>,
    pub(crate) local_env_test_input: Entity<InputState>,
    pub(crate) handoff_preflight_notice: Option<String>,
}

pub(crate) struct TranscriptUiState {
    pub(crate) expanded_tools: HashSet<String>,
    pub(crate) expanded_compaction_ids: HashSet<String>,
    pub(crate) thread_view_filter: ThreadViewFilter,
    pub(crate) copied_message: Option<String>,
    pub(crate) message_feedback: HashMap<String, MessageFeedback>,
}

pub(crate) struct NativePlatformState {
    pub(crate) voice_input: Arc<voice_input::VoiceInputController>,
    pub(crate) voice_status: voice_input::VoiceStatus,
    pub(crate) whisper_status: voice_input::WhisperBinaryStatus,
    pub(crate) browser_canvas: Arc<cdp_canvas::PureGpuiBrowserController>,
    pub(crate) live_skill_recorder: Arc<skill_capture::LiveSkillRecorder>,
    pub(crate) native_tray: Arc<native_tray::NativeTrayController>,
    pub(crate) native_helper_poller: Option<Task<()>>,
    pub(crate) show_onboard_banner: bool,
    pub(crate) coreutils_status: installer::windows_tools::CoreutilsStatus,
    #[cfg(feature = "codex-harness")]
    pub(crate) codex_engine_status: cnx_runtime::CodexEngineStatus,
    #[cfg(feature = "codex-harness")]
    pub(crate) codex_engine_probed: bool,
    #[cfg(feature = "codex-harness")]
    pub(crate) codex_engine_installing: bool,
    #[cfg(feature = "codex-harness")]
    pub(crate) codex_engine_notice_error: Option<String>,
    pub(crate) floating_hud_window: Option<WindowHandle<floating_hud::FloatingHudView>>,
    pub(crate) floating_hud_opening: bool,
    pub(crate) floating_hud_state: Option<Arc<std::sync::Mutex<floating_hud::HudSnapshot>>>,
    pub(crate) floating_hud_stop_tx: tokio::sync::mpsc::UnboundedSender<()>,
    pub(crate) _global_abort_hotkey: automation_ui::GlobalAbortHotkey,
    pub(crate) active_automation_tool: Option<automation_ui::ActiveAutomationTool>,
    pub(crate) keep_awake: Arc<cnx_runtime::KeepAwakeController>,
    pub(crate) remote_gateway: Arc<cnx_runtime::RemoteControlGateway>,
    pub(crate) remote_cmd_poller: Option<Task<()>>,
    pub(crate) last_user_activity_at: std::time::Instant,
    pub(crate) dismissed_cu_perm_wizard: bool,
    pub(crate) im_bot_poller: Option<Task<()>>,
    pub(crate) im_bot_bind_code: Option<(String, u64)>,
    pub(crate) im_bot_tg_token_input: Option<Entity<InputState>>,
    pub(crate) im_bot_feishu_webhook_input: Option<Entity<InputState>>,
    pub(crate) im_bot_notice: String,
}

pub(crate) struct WorkspaceIndexState {
    pub(crate) workspace_files: Vec<String>,
    pub(crate) workspace_files_loaded: bool,
    pub(crate) workspace_files_loading: bool,
    pub(crate) workspace_symbols: Vec<workbench::mentions::WorkspaceSymbol>,
    pub(crate) last_workspace_fingerprint: u64,
    pub(crate) dismissed_trust_workspaces: HashSet<String>,
}

pub(crate) struct PersistenceState {
    pub(crate) _store: Arc<std::sync::Mutex<desktop_state::Store>>,
    pub(crate) store_sessions_dir: PathBuf,
    pub(crate) session_switch_generation: u64,
    pub(crate) save_worker: desktop_state::SaveWorker,
    pub(crate) fts_index: Option<Arc<fts_index::FtsIndex>>,
    pub(crate) externalized_session_ids: HashSet<String>,
    pub(crate) last_saved_session_sigs: HashMap<String, u64>,
    pub(crate) last_saved_watermarks: HashMap<String, interactions::SavedSessionWatermark>,
    pub(crate) removed_session_ids: HashSet<String>,
    pub(crate) storage_error: String,
    pub(crate) storage_read_failed: bool,
    pub(crate) save_task: Option<Task<()>>,
}
