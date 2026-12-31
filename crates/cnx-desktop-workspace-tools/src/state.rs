//! Typed `StateSlot` structs (`DOMAIN_REVIEW`) and `WorkspaceToolsHost`-decoupled
//! dispatchers for file browser dev tools, workspace ops/search, and CDP dev preview.

use cnx_app::file_browser;
use cnx_desktop_kernel::{StateSlot, WorkspaceToolsHost, DOMAIN_COMPOSER, DOMAIN_REVIEW};
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::gpui::{self, Entity, FocusHandle, Pixels, ScrollHandle, SharedString, Task};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

pub struct FileDevToolsState {
    pub env_editor_open: bool,
    pub env_selected_file: String,
    pub env_snapshot: Option<file_browser::EnvFileSnapshot>,
    pub env_revealed_keys: HashSet<String>,
    pub env_new_key_input: Entity<InputState>,
    pub env_new_val_input: Entity<InputState>,
    pub env_notice: String,
    pub local_dev_ports: Vec<file_browser::ListeningPortEntry>,
    pub local_dev_ports_loading: bool,
    pub local_dev_ports_notice: String,
    pub containers_open: bool,
    pub containers_loading: bool,
    pub containers_runtime: String,
    pub local_containers: Vec<file_browser::LocalContainerInfo>,
    pub container_logs_preview: Option<(String, String)>,
    pub containers_notice: String,
    pub workspace_stats_open: bool,
    pub workspace_stats: Option<cnx_runtime::WorkspaceCodeStats>,
    pub workspace_stats_loading: bool,
    pub workspace_stats_notice: String,
    pub http_scratchpad_open: bool,
    pub http_scratchpad_busy: bool,
    pub http_scratchpad_method: String,
    pub http_scratchpad_url_input: Entity<InputState>,
    pub http_scratchpad_headers_input: Entity<TextareaState>,
    pub http_scratchpad_body_input: Entity<TextareaState>,
    pub http_scratchpad_response: Option<file_browser::LocalHttpResponseView>,
    pub http_scratchpad_error: String,
    pub ws_todos_open: bool,
    pub ws_todos_busy: bool,
    pub ws_todos_filter: String,
    pub ws_todos_report: Option<cnx_runtime::WorkspaceTodoReport>,
    pub ws_deps_open: bool,
    pub ws_deps_busy: bool,
    pub ws_deps_report: Option<file_browser::WorkspaceDependencyReport>,
    pub ws_deps_notice: String,
    pub ws_caches_open: bool,
    pub ws_caches_busy: bool,
    pub ws_caches: Vec<file_browser::BuildCacheEntry>,
    pub ws_cache_confirm_path: Option<String>,
    pub ws_caches_notice: String,
    pub file_outline_open: bool,
    pub file_more_tools_open: bool,
    pub file_preview_sqlite: Option<file_browser::SqliteSchemaPreview>,
    pub sqlite_sql_input: Entity<InputState>,
    pub sqlite_query_error: String,
    pub sqlite_busy: bool,
    pub quality_tools: Vec<file_browser::WorkspaceQualityTool>,
    pub quality_run_busy: bool,
    pub quality_last_result: Option<file_browser::QualityRunResult>,
    pub quality_last_refs: Vec<file_browser::ExtractedFileRef>,
    pub quality_last_output: SharedString,
    pub file_tests_open: bool,
    pub file_test_busy: bool,
    pub file_test_last_result: Option<(String, i32, String)>,
    pub file_preview_tabular: Option<file_browser::TabularFilePreview>,
    pub file_tabular_raw_mode: bool,
    pub file_tabular_filter_input: Entity<InputState>,
    pub file_preview_image: Option<Arc<gpui_kit::Image>>,
    pub file_preview_image_meta: Option<file_browser::ImageFileMeta>,
    pub file_preview_image_bytes: Option<Vec<u8>>,
    pub file_annotation_tool: Option<cnx_runtime::visual_verify::AnnotationShapeKind>,
    pub file_annotation_drag_start: Option<(f32, f32)>,
    pub file_annotation_bounds: Arc<std::sync::Mutex<Option<gpui::Bounds<Pixels>>>>,
    pub flaky_runner_open: bool,
    pub flaky_cmd_input: Option<Entity<InputState>>,
    pub flaky_busy: bool,
    pub flaky_report: Option<file_browser::RepeatRunReport>,
    pub flaky_failure_refs: Vec<file_browser::ExtractedFileRef>,
    pub flaky_failure_output: SharedString,
    pub workspace_tasks_open: bool,
    pub workspace_tasks: Vec<file_browser::WorkspaceTaskItem>,
    pub workspace_task_filter_input: Option<Entity<InputState>>,
    pub workspace_task_busy: bool,
    pub workspace_task_last_result: Option<(String, i32, String)>,
    pub workspace_task_last_refs: Vec<file_browser::ExtractedFileRef>,
    pub workspace_task_last_output: SharedString,
    pub file_preview_markdown: Option<Vec<file_browser::MarkdownPreviewBlock>>,
    pub file_markdown_raw_mode: bool,
    pub file_preview_json: Option<file_browser::JsonInspectResult>,
    pub file_diff_base: Option<(String, String)>,
    pub file_local_diff: Option<file_browser::LocalDiffReport>,
    pub file_binary_inspect: Option<file_browser::BinaryFileInspect>,
    pub file_hex_mode: bool,
    pub file_config_inspect: Option<file_browser::ConfigInspectResult>,
    pub file_preview_pptx: Option<cnx_runtime::PptxDeckPreview>,
    pub pptx_slide_idx: usize,
    pub pptx_zoom_pct: u16,
    pub file_preview_docx_blocks: Option<Vec<file_browser::DocxPreviewBlock>>,
    pub file_preview_xlsx: Option<cnx_runtime::XlsxWorkbookPreview>,
    pub pdf_raster_page: Option<file_browser::PdfRasterPage>,
    pub pdf_page_idx: usize,
    pub pdf_zoom_pct: u16,
    pub pdf_page_image: Option<Arc<gpui_kit::Image>>,
    pub pdf_search_input: Entity<InputState>,
    #[allow(dead_code)]
    pub pdf_pins: Vec<(usize, f32, f32, String)>,
    pub tabular_sort_col: Option<usize>,
    pub tabular_sort_order: file_browser::TabularSortOrder,
    pub archive_entries: Option<Vec<file_browser::ArchiveEntryMeta>>,
    pub archive_selected_path: Option<String>,
    pub archive_selected_member: Option<file_browser::ArchiveMemberPreview>,
    pub archive_member_image: Option<Arc<gpui_kit::Image>>,
    pub latex_compile_preview: Option<file_browser::LatexCompilePreview>,
    pub html_svg_preview: Option<file_browser::HtmlSvgPreview>,
    pub html_svg_raster_image: Option<Arc<gpui_kit::Image>>,
    pub html_svg_raw_mode: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenFileTab {
    pub rel_path: String,
    pub pinned: bool,
    pub unsaved_buffer: Option<String>,
    pub cursor_line: Option<usize>,
}

pub struct WorkspaceOpsState {
    pub open_file_tabs: Vec<OpenFileTab>,
    pub file_tabs_scroll: ScrollHandle,
    pub worktree_entries: Vec<cnx_runtime::worktree::WorktreeEntry>,
    pub worktree_health: Vec<cnx_runtime::worktree::WorktreeHealth>,
    pub worktree_loading: bool,
    pub worktree_notice: String,
    pub wt_setup_editor_open: bool,
    pub worktree_advanced_open: bool,
    pub wt_setup_script_input: Entity<TextareaState>,
    pub wt_setup_notice: String,
    pub wt_hydrate_json_input: Entity<TextareaState>,
    pub wt_hydrate_json_notice: String,
    pub ws_search_query_input: Entity<InputState>,
    pub ws_search_path_input: Entity<InputState>,
    pub ws_search_regex: bool,
    pub ws_search_case: bool,
    pub ws_search_hybrid: bool,
    pub ws_index_stats: Option<cnx_runtime::IndexSyncStats>,
    pub ws_hybrid_results: Vec<cnx_runtime::CodeSearchHit>,
    pub ws_search_results: Arc<Vec<cnx_runtime::SearchMatch>>,
    pub ws_search_busy: bool,
    pub ws_search_notice: String,
    pub ws_replace_open: bool,
    pub ws_replace_input: Entity<InputState>,
    pub ws_replace_preview: Option<cnx_runtime::ReplaceReport>,
    pub ws_replace_busy: bool,
    pub file_tree_expanded: HashSet<String>,
    pub selected_preview_file: Option<String>,
    pub preview_file_content: String,
    pub preview_line_start: Option<usize>,
    pub preview_line_end: Option<usize>,
    pub preview_edit_mode: bool,
    pub preview_edit_baseline: Option<String>,
    pub pending_dirty_close_tab: Option<String>,
    pub preview_edit_input: Entity<TextareaState>,
    pub preview_save_notice: String,
    pub file_preview_pdf: Option<cnx_runtime::PdfPreview>,
    pub pdf_find_input: Entity<InputState>,
    pub file_preview_generation: u64,
    pub file_tree_show_dotfiles: bool,
    pub file_tree_filter_input: Entity<InputState>,
    pub file_tree_new_path_input: Entity<InputState>,
    pub file_tree_rename_input: Entity<InputState>,
    pub file_tree_notice: String,
    pub preview_rename_notice: String,
    pub selected_checkpoint_turn: Option<String>,
    pub selected_checkpoint_file: Option<String>,
    pub checkpoint_diff_preview: String,
    pub lsp_manager: Option<Arc<cnx_runtime::lsp::LspManager>>,
    pub lsp_servers: Vec<cnx_runtime::lsp::LspServerStatus>,
    pub lsp_diagnostics: Vec<cnx_runtime::lsp::LspDiagnostic>,
    pub lsp_loading: bool,
    pub problems_diagnostics: Vec<cnx_runtime::lsp::LspDiagnostic>,
    pub problems_loading: bool,
    pub problems_severity_filter: u8,
    pub problems_notice: String,
    pub problems_more_tools_open: bool,
    pub detected_devcontainer: Option<cnx_runtime::DevContainerSpec>,
    pub devcontainer_busy: bool,
    pub clone_repo_input: Entity<InputState>,
    pub clone_repo_open: bool,
    pub clone_repo_busy: bool,
    pub clone_repo_notice: String,
    pub clone_repo_dest_parent: PathBuf,
    pub clone_repo_selecting_dir: bool,
    pub clone_repo_dir_task: Option<gpui::Task<()>>,
    pub clone_repo_prefilled_from_clipboard: bool,
    pub clone_repo_error: bool,
}

pub struct DevPreviewInputs {
    pub dev_server_cmd_input: Entity<InputState>,
    pub preview_pin_note_input: Entity<InputState>,
    pub preview_pin_x_input: Entity<InputState>,
    pub preview_pin_y_input: Entity<InputState>,
    pub preview_url_input: Entity<InputState>,
    pub preview_type_input: Entity<InputState>,
    pub agent_proc_stdin_input: Entity<InputState>,
    pub style_text_input: Entity<InputState>,
    pub style_font_input: Entity<InputState>,
    pub style_color_input: Entity<InputState>,
    pub style_bg_input: Entity<InputState>,
    pub style_padding_input: Entity<InputState>,
}

pub struct DevPreviewState {
    pub dev_server: Arc<cnx_runtime::DevServerManager>,
    pub agent_process_manager: Arc<cnx_runtime::ProcessManager>,
    pub dev_server_presets: Vec<cnx_runtime::DevServerPreset>,
    pub project_tasks: Vec<cnx_runtime::ProjectTaskSpec>,
    pub dev_server_poll_task: Option<Task<()>>,
    pub dev_server_notice: String,
    pub preview_snapshot_bytes: Option<Vec<u8>>,
    pub preview_snapshot_image: Option<Arc<gpui_kit::Image>>,
    pub preview_pins: Vec<cnx_runtime::VisualPin>,
    pub preview_pending_pin: Option<(f32, f32)>,
    pub preview_viewport: cnx_runtime::PreviewViewport,
    pub preview_console_errors: Vec<String>,
    pub preview_failed_requests: Vec<String>,
    pub preview_last_dom_hit: Option<cnx_runtime::CdpDomHit>,
    pub preview_tabs: Vec<cnx_runtime::CdpTabInfo>,
    pub preview_last_style_patch: Option<cnx_runtime::CdpStyleAdjustPatch>,
    pub preview_canvas_bounds: Arc<std::sync::Mutex<Option<gpui::Bounds<Pixels>>>>,
    pub preview_cdp_busy: bool,
    pub preview_live_auto_refresh: bool,
    pub preview_canvas_expanded: bool,
    pub preview_tools_open: bool,
    pub preview_canvas_focus: Option<FocusHandle>,
    pub preview_last_hover_at: Option<std::time::Instant>,
    pub agent_proc_expanded_id: Option<String>,
    pub agent_proc_show_exited: bool,
    pub inputs: Option<DevPreviewInputs>,
}

impl StateSlot for FileDevToolsState {
    const DOMAIN_MASK: u8 = DOMAIN_REVIEW;
}

impl StateSlot for WorkspaceOpsState {
    const DOMAIN_MASK: u8 = DOMAIN_REVIEW;
}

impl StateSlot for DevPreviewState {
    const DOMAIN_MASK: u8 = DOMAIN_REVIEW;
}

/// Attaches a resolved DOM source location to the composer draft via `WorkspaceToolsHost`.
pub fn dispatch_attach_dom_source(
    rel_path: String,
    line: Option<usize>,
    host: &mut dyn WorkspaceToolsHost,
) {
    host.attach_dom_source_location(rel_path, line);
    host.bump_epochs(DOMAIN_REVIEW | DOMAIN_COMPOSER);
}

/// Opens a new file tab or focuses/updates an existing tab, then asks the host to open its preview.
/// Returns `true` if a new tab was inserted.
pub fn dispatch_open_or_focus_file_tab(
    tabs: &mut Vec<OpenFileTab>,
    rel_path: &str,
    line: Option<usize>,
    host: &mut dyn WorkspaceToolsHost,
) -> bool {
    let inserted = if let Some(existing) = tabs.iter_mut().find(|t| t.rel_path == rel_path) {
        if line.is_some() {
            existing.cursor_line = line;
        }
        false
    } else {
        tabs.push(OpenFileTab {
            rel_path: rel_path.to_string(),
            pinned: false,
            unsaved_buffer: None,
            cursor_line: line,
        });
        true
    };
    host.open_workspace_file_preview(rel_path.to_string(), line);
    host.bump_epochs(DOMAIN_REVIEW);
    inserted
}

/// Closes a file tab by workspace-relative path. Returns `true` if a tab was removed.
pub fn dispatch_close_file_tab(
    tabs: &mut Vec<OpenFileTab>,
    rel_path: &str,
    host: &mut dyn WorkspaceToolsHost,
) -> bool {
    let before = tabs.len();
    tabs.retain(|t| t.rel_path != rel_path);
    let removed = tabs.len() != before;
    if removed {
        host.persist_active_session();
        host.bump_epochs(DOMAIN_REVIEW);
    }
    removed
}

/// Records a visual preview pin reference by attaching its source file location and staging
/// a concise annotation prompt into the composer draft.
pub fn dispatch_record_preview_pin_location(
    rel_path: String,
    line: Option<usize>,
    note: &str,
    host: &mut dyn WorkspaceToolsHost,
) {
    host.attach_dom_source_location(rel_path.clone(), line);
    let trimmed = note.trim();
    if !trimmed.is_empty() {
        let loc = match line {
            Some(ln) if ln > 0 => format!("{rel_path}:{ln}"),
            _ => rel_path,
        };
        host.stage_workspace_prompt(format!("[Preview pin @ {loc}] {trimmed}"));
    }
    host.bump_epochs(DOMAIN_REVIEW | DOMAIN_COMPOSER);
}

#[cfg(test)]
mod tests {
    use super::*;
    use cnx_desktop_kernel::{DesktopHost, HostEffectSink, KernelEffect, ShellSnapshot};

    struct RecordingHost {
        snap: ShellSnapshot,
        effects: Vec<KernelEffect>,
    }

    impl HostEffectSink for RecordingHost {
        fn emit(&mut self, effect: KernelEffect) {
            self.effects.push(effect);
        }
    }

    impl DesktopHost for RecordingHost {
        fn shell(&self) -> &ShellSnapshot {
            &self.snap
        }
    }

    impl WorkspaceToolsHost for RecordingHost {}

    #[test]
    fn state_slots_carry_domain_review_mask() {
        assert_eq!(FileDevToolsState::DOMAIN_MASK, DOMAIN_REVIEW);
        assert_eq!(WorkspaceOpsState::DOMAIN_MASK, DOMAIN_REVIEW);
        assert_eq!(DevPreviewState::DOMAIN_MASK, DOMAIN_REVIEW);
    }

    #[test]
    fn dispatchers_manage_tabs_dom_sources_and_preview_pins_via_host() {
        let mut host = RecordingHost {
            snap: ShellSnapshot {
                workspace_dir: PathBuf::from("/tmp/ws-tools"),
                ..ShellSnapshot::default()
            },
            effects: Vec::new(),
        };
        let mut tabs = Vec::new();

        assert!(dispatch_open_or_focus_file_tab(
            &mut tabs,
            "src/app.tsx",
            Some(12),
            &mut host
        ));
        assert!(!dispatch_open_or_focus_file_tab(
            &mut tabs,
            "src/app.tsx",
            Some(34),
            &mut host
        ));
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].cursor_line, Some(34));

        assert!(dispatch_close_file_tab(&mut tabs, "src/app.tsx", &mut host));
        assert!(tabs.is_empty());
        assert!(!dispatch_close_file_tab(
            &mut tabs,
            "src/app.tsx",
            &mut host
        ));

        dispatch_attach_dom_source("src/Button.tsx".into(), Some(9), &mut host);
        dispatch_record_preview_pin_location(
            "src/Header.tsx".into(),
            Some(15),
            "Adjust spacing",
            &mut host,
        );

        assert!(host.effects.iter().any(|e| matches!(
            e,
            KernelEffect::OpenWorkspaceFile { rel_path, line: Some(12) } if rel_path == "src/app.tsx"
        )));
        assert!(host.effects.iter().any(|e| matches!(
            e,
            KernelEffect::AttachFileLocation { rel_path, line: Some(9) } if rel_path == "src/Button.tsx"
        )));
        assert!(host.effects.iter().any(|e| matches!(
            e,
            KernelEffect::StageComposerDraft { text, focus_composer: true }
                if text == "[Preview pin @ src/Header.tsx:15] Adjust spacing"
        )));
        assert!(host.effects.contains(&KernelEffect::PersistActiveSession));
    }
}
