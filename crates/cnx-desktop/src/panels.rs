use super::*;
use crate::ui_primitives::{action, icon_button};
use gpui::StatefulInteractiveElement;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder;
mod drawers;
mod extension_logs_pane;
mod files_panel;
mod files_preview;
mod files_tools;
mod files_tree;
mod github_actions;
mod github_panel;
mod github_prs;
mod github_tools;
mod panel_insights;
mod preview_search;
mod queue;
mod review_diff;
mod review_file_pane;
mod review_git_footer;
mod review_git_tools;
mod review_inspector;
mod review_layout;
mod review_scope;
mod review_toolbar;
mod review_view;
mod rich_file_viewer;
mod summary_pane;
pub(crate) mod trajectory_pane;
mod workspace_panels;

#[allow(unused_imports)]
pub(crate) use crate::ui_primitives::command_drawer_height;
#[cfg(test)]
pub(crate) use crate::ui_primitives::review_uses_single_column;

#[derive(Clone, Debug)]
struct CachedStyledLine {
    text: SharedString,
    highlights: Vec<(std::ops::Range<usize>, gpui::HighlightStyle)>,
}

#[derive(Clone, Debug)]
struct CachedSplitHalf {
    line_num: usize,
    bg_rgba: u32,
    prefix: &'static str,
    content: CachedStyledLine,
}

#[derive(Clone, Debug)]
struct CachedSplitRow {
    left: Option<CachedSplitHalf>,
    right: Option<CachedSplitHalf>,
}

#[derive(Clone, Debug)]
struct CachedUnifiedLine {
    line_num: usize,
    bg_rgba: u32,
    prefix: &'static str,
    prefix_color: u32,
    content: CachedStyledLine,
}

#[derive(Clone, Debug)]
enum CachedHunkRows {
    Split(Vec<CachedSplitRow>),
    Unified(Vec<CachedUnifiedLine>),
}

#[derive(Clone, Debug)]
struct CachedDiffHunk {
    header: SharedString,
    rows: CachedHunkRows,
}

#[derive(Clone, Debug)]
pub(crate) struct CachedReviewDiff {
    diff_version: u64,
    diff_len: usize,
    diff_hash: u64,
    selected_file: String,
    is_untracked: bool,
    dark: bool,
    split_view: bool,
    text_primary: u32,
    accent_green: u32,
    workflow_error: u32,
    hunks: std::sync::Arc<Vec<CachedDiffHunk>>,
}

#[derive(Clone, Debug)]
enum FlatReviewRow {
    HunkHeader { hunk_idx: usize },
    SplitRow { hunk_idx: usize, row_idx: usize },
    UnifiedLine { hunk_idx: usize, line_idx: usize },
    Comment { comment: review::ReviewComment },
    CommentComposer { hunk_idx: usize, line_idx: usize },
}

#[derive(Clone, Debug)]
pub(crate) enum AllFilesDiffRow {
    FileHeader {
        path: String,
        collapsed: bool,
    },
    EmptyNotice,
    HunkHeader(SharedString),
    Line {
        bg_rgba: u32,
        prefix: &'static str,
        text: SharedString,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct CachedFlatReviewRows {
    sig: u64,
    rows: std::sync::Arc<Vec<FlatReviewRow>>,
}

fn compute_flat_review_rows_sig(
    diff_hash: u64,
    selected_file: &str,
    comments: &[review::ReviewComment],
    comment_target: Option<&(String, usize)>,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    diff_hash.hash(&mut hasher);
    selected_file.hash(&mut hasher);
    comment_target.hash(&mut hasher);
    for comment in comments {
        if comment.file_path == selected_file {
            comment.id.hash(&mut hasher);
            comment.line_number.hash(&mut hasher);
            comment.line_content.hash(&mut hasher);
            comment.body.hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn matches_hash_number_query(num: u64, q: &str) -> bool {
    let trimmed = q.trim();
    if trimmed.is_empty() {
        return true;
    }
    let q_digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if !q_digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let mut buf = [0u8; 24];
    let mut pos = buf.len();
    let mut n = num;
    loop {
        pos -= 1;
        buf[pos] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    pos -= 1;
    buf[pos] = b'#';
    let s = std::str::from_utf8(&buf[pos..]).unwrap_or("");
    let q_check = if trimmed.starts_with('#') {
        trimmed
    } else {
        q_digits
    };
    s.contains(q_check)
}

#[derive(Clone, Debug)]
pub(crate) struct CachedFilePreview {
    path: String,
    content_len: usize,
    content_hash: u64,
    dark: bool,
    lines: std::sync::Arc<Vec<CachedStyledLine>>,
}

#[derive(Clone)]
pub(crate) struct CachedFileTree {
    workspace: PathBuf,
    expanded_sig: u64,
    refreshed_at: std::time::Instant,
    rows: std::sync::Arc<Vec<crate::file_browser::FileTreeRow>>,
}

fn syntax_line_to_styled(file_path: &str, line: String, dark: bool) -> CachedStyledLine {
    let ranges = crate::syntax::highlight_code_line_ranges(file_path, &line, dark);
    let mut highlights = Vec::with_capacity(ranges.len());
    for (range, color_hex) in ranges {
        highlights.push((
            range,
            gpui::HighlightStyle {
                color: Some(rgb(color_hex).into()),
                ..gpui::HighlightStyle::default()
            },
        ));
    }
    CachedStyledLine {
        text: line.into(),
        highlights,
    }
}

fn word_range_to_styled(
    line: String,
    changed_range: Option<std::ops::Range<usize>>,
    word_bg_rgba: u32,
) -> CachedStyledLine {
    let highlights = match changed_range {
        Some(range) if range.end > range.start => vec![(
            range,
            gpui::HighlightStyle {
                background_color: Some(rgba(word_bg_rgba).into()),
                ..gpui::HighlightStyle::default()
            },
        )],
        _ => Vec::new(),
    };
    CachedStyledLine {
        text: line.into(),
        highlights,
    }
}

fn render_cached_styled_line(line: &CachedStyledLine, text_primary: u32, wrap: bool) -> AnyElement {
    let styled =
        gpui::StyledText::new(line.text.clone()).with_highlights(line.highlights.iter().cloned());
    let d = div().flex_1().min_w_0().text_color(rgb(text_primary));
    if wrap {
        d.child(styled).into_any_element()
    } else {
        d.overflow_hidden()
            .whitespace_nowrap()
            .child(styled)
            .into_any_element()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReviewPanelState {
    Loading,
    Error,
    Empty,
    Ready,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CommandDrawerState {
    Empty,
    Running,
    Ready,
}

pub(super) fn review_panel_state(
    loading: bool,
    has_error: bool,
    visible_file_count: usize,
) -> ReviewPanelState {
    if loading {
        ReviewPanelState::Loading
    } else if has_error {
        ReviewPanelState::Error
    } else if visible_file_count == 0 {
        ReviewPanelState::Empty
    } else {
        ReviewPanelState::Ready
    }
}

pub(super) fn command_drawer_state(has_output: bool, running: bool) -> CommandDrawerState {
    if has_output {
        CommandDrawerState::Ready
    } else if running {
        CommandDrawerState::Running
    } else {
        CommandDrawerState::Empty
    }
}

impl PiDesktopApp {
    pub(super) fn cached_file_tests(
        &self,
        rel_file: &str,
    ) -> std::sync::Arc<Vec<file_browser::DetectedFileTest>> {
        use std::hash::{Hash, Hasher};
        let ws = self.active_workspace_dir();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.ws_ops.preview_file_content.hash(&mut h);
        let content_hash = h.finish();
        let content_len = self.ws_ops.preview_file_content.len();
        let mut cache = self.caches.file_tests_cache.borrow_mut();
        if let Some((c_ws, c_rel, c_len, c_hash, c_tests)) = cache.as_ref() {
            if c_ws == &ws && c_rel == rel_file && *c_len == content_len && *c_hash == content_hash
            {
                return c_tests.clone();
            }
        }
        let built = std::sync::Arc::new(file_browser::detect_file_tests(
            &ws,
            rel_file,
            &self.ws_ops.preview_file_content,
        ));
        *cache = Some((
            ws,
            rel_file.to_string(),
            content_len,
            content_hash,
            built.clone(),
        ));
        built
    }

    pub fn capture_task_state(&mut self) {
        let state = self.task_states.entry(self.session.id.clone()).or_default();
        state.error = self.run_error.clone();
        state.tokens = self.tokens_used;
    }

    pub fn restore_task_state(&mut self) {
        let state = self
            .task_states
            .get(&self.session.id)
            .cloned()
            .unwrap_or_default();
        self.run_error = state.error;
        self.tokens_used = state.tokens;
        self.sync_active_run_view();
    }

    pub fn run_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let command = self
            .terminal_ui
            .terminal_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if command.is_empty() {
            return;
        }
        self.terminal_ui
            .terminal_input
            .update(cx, |input, cx| input.clean(window, cx));
        if self.pty_manager.show_agent_logs {
            if self.is_executing {
                return;
            }
            self.submit_prompt(format!("$ {command}"), cx);
            self.terminal_ui.terminal_visible = true;
            return;
        }
        let cwd = self.active_workspace_dir();
        match self.pty_manager.ensure_tab(&cwd) {
            Ok(tab) => {
                if let Err(err) = tab.write_line(&command) {
                    self.run_error = Some(err.to_string());
                } else {
                    self.terminal_ui.terminal_output_scroll.scroll_to_bottom();
                }
            }
            Err(err) => {
                self.run_error = Some(err.to_string());
            }
        }
        self.terminal_ui.terminal_visible = true;
        self.start_pty_poller(cx);
        cx.notify();
    }

    pub(crate) fn start_pty_poller(&mut self, cx: &mut Context<Self>) {
        if self.terminal_ui.pty_poll_task.is_some() {
            return;
        }
        self.terminal_ui.pty_poll_task = Some(cx.spawn(async move |this, cx| {
            let mut last_version = u64::MAX;
            let mut idle_ticks = 0u32;
            loop {
                let delay_ms = match idle_ticks {
                    0..=2 => 60,
                    3..=8 => 120,
                    9..=20 => 250,
                    _ => 500,
                };
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(delay_ms))
                    .await;
                let outcome = this
                    .update(cx, |this, cx| {
                        if !this.terminal_ui.terminal_visible && !this.terminal_ui.terminal_detached
                        {
                            this.terminal_ui.pty_poll_task = None;
                            return None;
                        }
                        let current_version = this.pty_manager.output_version();
                        if current_version != last_version {
                            last_version = current_version;
                            this.notify_terminal(cx);
                            Some(true)
                        } else {
                            Some(false)
                        }
                    })
                    .ok()
                    .flatten();
                match outcome {
                    Some(true) => idle_ticks = 0,
                    Some(false) => idle_ticks = idle_ticks.saturating_add(1),
                    None => break,
                }
            }
        }));
    }

    pub fn toggle_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review_ui.side_pane_detached {
            self.dock_back_side_pane(cx);
            return;
        }
        if self.workflow_pane.is_some() {
            self.close_workflow_pane(window, cx);
        }
        self.review_ui.review_visible = !self.review_ui.review_visible;
        // The old side-pane control may unmount in the single-column layout.
        self.scroll_ui.root_focus.focus(window, cx);
        if self.review_ui.review_visible {
            self.refresh_review(cx);
        }
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn open_review_file(&mut self, file: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.workflow_pane.is_some() {
            self.close_workflow_pane(window, cx);
        }
        self.review_ui.review_visible = true;
        self.overlay_ui.right_panel_tab = RightPanelTab::Diff;
        self.scroll_ui.root_focus.focus(window, cx);
        let ws = self.active_workspace_dir();
        let extra_roots: Vec<PathBuf> = self
            .project_overrides
            .additional_workspaces
            .iter()
            .map(PathBuf::from)
            .collect();
        let Some(relative) = review::multi_repo_relative_path(&ws, &extra_roots, &file) else {
            self.review.generation += 1;
            self.review.loading = false;
            self.review.selected = None;
            self.review.clear_diff();
            self.review.error = Some(
                self.tr(
                    "文件不在当前工作区内",
                    "File is outside the current workspace",
                )
                .into(),
            );
            cx.notify();
            return;
        };
        self.review_ui
            .review_search
            .update(cx, |input, cx| input.clean(window, cx));
        self.review.selected = Some(relative);
        self.refresh_review(cx);
        cx.notify();
    }

    pub fn toggle_terminal(&mut self, cx: &mut Context<Self>) {
        if self.terminal_ui.terminal_detached {
            // Dock back immediately when toggled from main window while torn off.
            self.dock_back_terminal(cx);
            return;
        }
        self.terminal_ui.terminal_visible = !self.terminal_ui.terminal_visible;
        if self.terminal_ui.terminal_visible && !self.pty_manager.show_agent_logs {
            let cwd = self.active_workspace_dir();
            if let Err(err) = self.pty_manager.ensure_tab(&cwd) {
                self.run_error = Some(err.to_string());
            } else {
                self.sync_terminal_workspaces(cx);
                self.start_pty_poller(cx);
            }
        } else if !self.terminal_ui.terminal_visible && !self.terminal_ui.terminal_detached {
            self.terminal_ui.pty_poll_task = None;
        }
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn refresh_review(&mut self, cx: &mut Context<Self>) {
        self.review.loading = true;
        self.review.error = None;
        self.review.generation += 1;
        let generation = self.review.generation;
        if self.remote_sandbox_plugin_enabled() {
            if let Some(sid) = self.session.remote_sandbox_id.clone() {
                if let Ok(client) = self.current_remote_sandbox_client(cx) {
                    let selected = self.review.selected.clone();
                    let worker = self.runtime.spawn(async move {
                        let snap = client.git_diff_snapshot(&sid).await?;
                        let all_files = client.list_files(&sid).await.unwrap_or_default();
                        Ok::<_, anyhow::Error>((snap, all_files))
                    });
                    cx.spawn(async move |this, cx| {
                        let result = worker.await;
                        let _ = this.update(cx, |this, cx| {
                            if this.review.generation != generation {
                                return;
                            }
                            this.review.loading = false;
                            match result {
                                Ok(Ok((snap, all_files))) => {
                                    this.sync_remote.remote_full_diff_cache = snap.diff.clone();
                                    this.sync_remote.remote_files_cache = all_files;
                                    this.review.files = snap.files.clone();
                                    this.review.conflicts.clear();
                                    let next_sel = selected
                                        .filter(|s| snap.files.contains(s))
                                        .or_else(|| snap.files.first().cloned());
                                    let next_diff = next_sel
                                        .as_deref()
                                        .map(|f| {
                                            cnx_runtime::remote_sandbox::extract_file_diff(
                                                &snap.diff, f,
                                            )
                                        })
                                        .unwrap_or_default();
                                    this.review.set_diff(next_diff);
                                    this.review.selected = next_sel;
                                    (this.review.total_additions, this.review.total_deletions) =
                                        review::count_unified_diff_lines(&snap.diff);
                                    this.review.active_branch = format!("remote:{}", snap.branch);
                                    this.review.branches = vec![this.review.active_branch.clone()];
                                    this.review.upstream_sync = None;
                                    this.review.tags.clear();
                                    this.review.submodules.clear();
                                    this.review.pr_status = None;
                                    this.sync_default_collapsed_test_files();
                                }
                                Ok(Err(err)) => this.review.error = Some(err.to_string()),
                                Err(err) => this.review.error = Some(err.to_string()),
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                    self.notify_review(cx);
                    return;
                }
            }
        }
        let workspace = self.active_workspace_dir();
        let extra_roots: Vec<PathBuf> = self
            .project_overrides
            .additional_workspaces
            .iter()
            .map(PathBuf::from)
            .collect();
        let mode = self.review.mode;
        let review_turn_id = self.review_ui.review_turn_id.clone();
        let last_turn_paths = (mode == review::ReviewMode::LastTurn).then(|| {
            let refs: Vec<&cnx_runtime::Message> = self.session.messages.iter().collect();
            let state = self.task_states.get(&self.session.id);
            match review_turn_id.as_deref() {
                Some("__task__") => {
                    crate::file_summary::collect_session_touched_files(&refs, state)
                        .into_iter()
                        .map(|(path, _)| path)
                        .collect()
                }
                Some(turn_id) => {
                    crate::file_summary::collect_turn_touched_files(&refs, state, turn_id)
                }
                None => crate::file_summary::collect_latest_turn_touched_files(&refs, state),
            }
        });
        let selected = self.review.selected.clone();
        let custom_base = self.review_ui.review_custom_base_ref.clone();
        let ignore_ws = self.review.ignore_whitespace;
        let context_lines = self.review.effective_context_lines();
        let worker = self.runtime.spawn(async move {
            let (
                (snap, (branches, active_branch), pr_status, stashes, commits, upstream_sync),
                (tags, submodules),
            ) = tokio::join!(
                async {
                    tokio::join!(
                        review::snapshot_multi_roots_scoped(
                            &workspace,
                            &extra_roots,
                            mode,
                            selected,
                            custom_base.as_deref(),
                            ignore_ws,
                            context_lines,
                            last_turn_paths.as_deref(),
                        ),
                        review::branch_state(&workspace),
                        review::fetch_pr_status(&workspace),
                        review::list_stashes(&workspace),
                        review::list_recent_commits(&workspace, 15),
                        review::upstream_sync_status(&workspace),
                    )
                },
                async {
                    tokio::join!(
                        review::list_git_tags(&workspace, 10),
                        review::list_git_submodules(&workspace),
                    )
                },
            );
            (
                snap,
                branches,
                active_branch,
                pr_status,
                stashes,
                commits,
                upstream_sync,
                tags,
                submodules,
            )
        });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                if this.review.generation != generation {
                    return;
                }
                this.review.loading = false;
                match result {
                    Ok((
                        Ok(snapshot),
                        branches,
                        active_branch,
                        pr_status,
                        stashes,
                        commits,
                        upstream_sync,
                        tags,
                        submodules,
                    )) => {
                        this.review.files = snapshot.files;
                        this.review.conflicts = snapshot.conflicts;
                        this.review.conflict_hunks = snapshot.conflict_hunks;
                        this.review.selected = snapshot.selected;
                        this.review.set_diff(snapshot.diff);
                        this.review.total_additions = snapshot.total_additions;
                        this.review.total_deletions = snapshot.total_deletions;
                        this.review.active_hunk_index = 0;
                        this.review.branches = branches;
                        this.review.active_branch = active_branch;
                        this.review.pr_status = pr_status;
                        this.review.stashes = stashes;
                        this.review.recent_commits = commits;
                        this.review.upstream_sync = upstream_sync;
                        this.review.tags = tags;
                        this.review.submodules = submodules;
                        this.sync_default_collapsed_test_files();
                        this.refresh_review_image_diff_if_needed(cx);
                    }
                    Ok((
                        Err(error),
                        branches,
                        active_branch,
                        pr_status,
                        stashes,
                        commits,
                        upstream_sync,
                        tags,
                        submodules,
                    )) => {
                        this.review.error = Some(error.to_string());
                        this.review.total_additions = 0;
                        this.review.total_deletions = 0;
                        this.review.branches = branches;
                        this.review.active_branch = active_branch;
                        this.review.pr_status = pr_status;
                        this.review.stashes = stashes;
                        this.review.recent_commits = commits;
                        this.review.upstream_sync = upstream_sync;
                        this.review.tags = tags;
                        this.review.submodules = submodules;
                        this.refresh_review_image_diff_if_needed(cx);
                    }
                    Err(error) => {
                        this.review.error = Some(error.to_string());
                        this.review.total_additions = 0;
                        this.review.total_deletions = 0;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn step_review_hunk(&mut self, delta: isize, cx: &mut Context<Self>) {
        let hunks = review::parse_unified_diff(&self.review.diff);
        if hunks.is_empty() {
            return;
        }
        let next = if delta >= 0 {
            (self.review.active_hunk_index + delta as usize) % hunks.len()
        } else {
            let back = (-delta) as usize;
            if self.review.active_hunk_index >= back {
                self.review.active_hunk_index - back
            } else {
                hunks.len().saturating_sub(1)
            }
        };
        self.review.active_hunk_index = next;
        let split_view = self.review.layout == review::DiffViewLayout::Split;
        let mut row_ix = 0usize;
        for (hidx, hunk) in hunks.iter().enumerate() {
            if hidx == next {
                break;
            }
            let body_rows = if split_view {
                review::build_split_rows(hunk).len()
            } else {
                hunk.lines.len()
            };
            row_ix += 1 + body_rows;
        }
        self.scroll_ui
            .review_diff_list
            .scroll_to_reveal_item(row_ix);
        self.notify_review(cx);
    }

    pub(crate) fn generate_ai_commit_and_pr(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.review_ui.ai_commit_busy {
            return;
        }
        let Some((cfg, headers)) = self.resolve_basic_model_config() else {
            self.review_ui.review_action_notice = self
                .tr(
                    "请先在设置中配置模型与凭据。",
                    "Configure a model credential in Settings first.",
                )
                .into();
            self.notify_review(cx);
            return;
        };
        self.review_ui.ai_commit_busy = true;
        self.review_ui.review_action_notice = self
            .tr(
                "AI 正在分析变更并生成 Commit/PR...",
                "Generating commit & PR title...",
            )
            .into();
        let workspace = self.active_workspace_dir();
        let worker = self.runtime.spawn(async move {
            let diff = review::diff_for_ai_summary(&workspace).await?;
            if diff.trim().is_empty() {
                anyhow::bail!("No staged or unstaged changes to summarize");
            }
            let prompt = review::build_commit_message_prompt(&diff);
            let client = cnx_runtime::LlmClient::new().with_extra_headers(headers);
            let (tx, _rx) = tokio::sync::mpsc::channel(16);
            let reply = client
                .stream_chat(&cfg, &[Message::user(prompt)], None, tx)
                .await?;
            Ok::<String, anyhow::Error>(reply.content)
        });
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.review_ui.ai_commit_busy = false;
                    match res {
                        Ok(Ok(raw)) => {
                            let cleaned = raw
                                .trim()
                                .trim_start_matches("```json")
                                .trim_start_matches("```")
                                .trim_end_matches("```")
                                .trim();
                            if let Ok(json) = serde_json::from_str::<serde_json::Value>(cleaned) {
                                if let Some(cm) = json.get("commit").and_then(|v| v.as_str()) {
                                    this.review_ui
                                        .review_commit_input
                                        .update(cx, |i, cx| i.set_value(cm.trim(), window, cx));
                                }
                                if let Some(pt) = json.get("pr_title").and_then(|v| v.as_str()) {
                                    this.review_ui
                                        .review_pr_title_input
                                        .update(cx, |i, cx| i.set_value(pt.trim(), window, cx));
                                }
                            } else if let Some(first_line) = cleaned.lines().next() {
                                this.review_ui
                                    .review_commit_input
                                    .update(cx, |i, cx| i.set_value(first_line.trim(), window, cx));
                            }
                            this.review_ui.review_action_notice = this
                                .tr(
                                    "已由 AI 生成 Commit 与 PR 标题",
                                    "Generated commit & PR title",
                                )
                                .into();
                        }
                        Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                        Err(err) => this.review_ui.review_action_notice = err.to_string(),
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn switch_review_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        self.review_ui.review_action_busy = true;
        self.review_ui.review_action_notice.clear();
        let workspace = self.active_workspace_dir();
        let branch_label = branch.clone();
        let worker = self
            .runtime
            .spawn(async move { review::switch_branch(&workspace, branch).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(())) => {
                        this.review_ui.review_comment_target = None;
                        this.review_ui.review_action_notice = if this.language == Language::Chinese
                        {
                            format!("已切换到分支 {branch_label}")
                        } else {
                            format!("Switched to branch {branch_label}")
                        };
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                    Err(err) => this.review_ui.review_action_notice = err.to_string(),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn stage_review_file(&mut self, path: String, cx: &mut Context<Self>) {
        let extras: Vec<PathBuf> = self
            .project_overrides
            .additional_workspaces
            .iter()
            .map(PathBuf::from)
            .collect();
        self.run_review_git_op(
            move |ws| async move {
                let (repo, rel) = review::resolve_multi_repo_target(&ws, &extras, &path);
                review::stage_file(&repo, &rel).await
            },
            cx,
        );
    }

    pub(crate) fn unstage_review_file(&mut self, path: String, cx: &mut Context<Self>) {
        let extras: Vec<PathBuf> = self
            .project_overrides
            .additional_workspaces
            .iter()
            .map(PathBuf::from)
            .collect();
        self.run_review_git_op(
            move |ws| async move {
                let (repo, rel) = review::resolve_multi_repo_target(&ws, &extras, &path);
                review::unstage_file(&repo, &rel).await
            },
            cx,
        );
    }

    pub(crate) fn discard_review_file(
        &mut self,
        path: String,
        mode: review::ReviewMode,
        cx: &mut Context<Self>,
    ) {
        let confirm_key = format!("discard:{path}:{mode:?}");
        match self.verify_or_arm_checkout_guarded_confirm(&confirm_key) {
            crate::interactions::parity_v12_actions::CheckoutConfirmGuardOutcome::ArmedFirstClick => {
                self.status_message = if self.language == Language::Chinese {
                    format!("再次点击以确认放弃 {path} 的变更")
                } else {
                    format!("Click Revert again to confirm discarding changes in {path}")
                };
                cx.notify();
                return;
            }
            crate::interactions::parity_v12_actions::CheckoutConfirmGuardOutcome::AbortedCheckoutChanged => {
                self.status_message = self
                    .tr(
                        "确认期间工作区检出（分支/Worktree）已切换，已自动取消操作，请在新检出中重试。",
                        "Checkout changed while confirming Revert; cancelled for safety—please try again in the new checkout.",
                    )
                    .into();
                cx.notify();
                return;
            }
            crate::interactions::parity_v12_actions::CheckoutConfirmGuardOutcome::ConfirmedSameCheckout => {}
        }
        let extras: Vec<PathBuf> = self
            .project_overrides
            .additional_workspaces
            .iter()
            .map(PathBuf::from)
            .collect();
        self.run_review_git_op(
            move |ws| async move {
                let (repo, rel) = review::resolve_multi_repo_target(&ws, &extras, &path);
                review::discard_file(&repo, &rel, mode).await
            },
            cx,
        );
    }

    pub(crate) fn apply_review_hunk(
        &mut self,
        hunk_idx: usize,
        cached: bool,
        reverse: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(file_path) = self.review.selected.clone() else {
            return;
        };
        let hunks = review::parse_unified_diff(&self.review.diff);
        let Some(hunk) = hunks.get(hunk_idx).cloned() else {
            return;
        };
        let extras: Vec<PathBuf> = self
            .project_overrides
            .additional_workspaces
            .iter()
            .map(PathBuf::from)
            .collect();
        self.run_review_git_op(
            move |ws| async move {
                let (repo, rel) = review::resolve_multi_repo_target(&ws, &extras, &file_path);
                let patch = review::build_hunk_patch(&rel, &hunk);
                review::apply_hunk_patch(&repo, &patch, cached, reverse).await
            },
            cx,
        );
    }

    pub(crate) fn run_review_git_op<F, Fut>(&mut self, op: F, cx: &mut Context<Self>)
    where
        F: FnOnce(PathBuf) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        if self.review_ui.review_action_busy {
            return;
        }
        self.review_ui.review_action_busy = true;
        self.review_ui.review_action_notice.clear();
        let workspace = self.active_workspace_dir();
        let worker = self.runtime.spawn(op(workspace));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(())) => this.refresh_review(cx),
                    Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                    Err(err) => this.review_ui.review_action_notice = err.to_string(),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn open_review_comment_composer(
        &mut self,
        file_path: String,
        line_number: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.review_ui.review_comment_target = Some((file_path, line_number));
        self.review_ui.review_comment_input.update(cx, |input, cx| {
            input.clean(window, cx);
            input.focus(window, cx);
        });
        self.notify_review(cx);
    }

    pub(crate) fn submit_review_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((file_path, line_number)) = self.review_ui.review_comment_target.take() else {
            return;
        };
        let body = self
            .review_ui
            .review_comment_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if body.is_empty() {
            self.notify_review(cx);
            return;
        }
        let snippet = review::parse_unified_diff(&self.review.diff)
            .into_iter()
            .flat_map(|h| h.lines)
            .find(|l| l.new_line == Some(line_number) || l.old_line == Some(line_number))
            .map(|l| l.text)
            .unwrap_or_default();
        self.review.comments.push(review::ReviewComment {
            id: desktop_state::new_id(),
            file_path,
            line_number,
            line_content: snippet,
            body,
        });
        self.review_ui
            .review_comment_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.notify_review(cx);
    }

    pub(crate) fn remove_review_comment(&mut self, id: &str, cx: &mut Context<Self>) {
        self.review.comments.retain(|c| c.id != id);
        self.notify_review(cx);
    }

    pub(crate) fn send_review_comments_to_agent(&mut self, cx: &mut Context<Self>) {
        if self.review.comments.is_empty() || self.is_executing {
            return;
        }
        let prompt = review::format_review_comments_prompt(&self.review.comments);
        self.review.comments.clear();
        self.submit_prompt(prompt, cx);
        cx.notify();
    }

    pub(crate) fn commit_review_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let message = self
            .review_ui
            .review_commit_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if message.is_empty() || self.review_ui.review_action_busy {
            return;
        }
        if self.remote_sandbox_plugin_enabled() {
            if let Some(sid) = self.session.remote_sandbox_id.clone() {
                if let Ok(client) = self.current_remote_sandbox_client(cx) {
                    self.review_ui.review_action_busy = true;
                    self.review_ui.review_action_notice.clear();
                    let worker = self
                        .runtime
                        .spawn(async move { client.git_commit(&sid, &message, true).await });
                    let win_handle = window.window_handle();
                    cx.spawn(async move |this, cx| {
                        let res = worker.await;
                        let _ = cx.update_window(win_handle, |_, window, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.review_ui.review_action_busy = false;
                                match res {
                                    Ok(Ok(out)) => {
                                        this.review_ui
                                            .review_commit_input
                                            .update(cx, |input, cx| input.clean(window, cx));
                                        this.review_ui.review_action_notice =
                                            format!("Remote commit: {out}");
                                        this.refresh_review(cx);
                                    }
                                    Ok(Err(err)) => {
                                        this.review_ui.review_action_notice = err.to_string()
                                    }
                                    Err(err) => {
                                        this.review_ui.review_action_notice = err.to_string()
                                    }
                                }
                                cx.notify();
                            });
                        });
                    })
                    .detach();
                    cx.notify();
                    return;
                }
            }
        }
        self.review_ui.review_action_busy = true;
        self.review_ui.review_action_notice.clear();
        let workspace = self.active_workspace_dir();
        let worker = self
            .runtime
            .spawn(async move { review::commit_staged(&workspace, &message).await });
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.review_ui.review_action_busy = false;
                    match res {
                        Ok(Ok(_)) => {
                            this.review_ui
                                .review_commit_input
                                .update(cx, |input, cx| input.clean(window, cx));
                            this.review_ui.review_action_notice = this
                                .tr("已提交已暂存更改", "Committed staged changes")
                                .into();
                            this.refresh_review(cx);
                        }
                        Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                        Err(err) => this.review_ui.review_action_notice = err.to_string(),
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn push_review_changes(&mut self, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        self.review_ui.review_action_busy = true;
        self.review_ui.review_action_notice.clear();
        let workspace = self.active_workspace_dir();
        let worker = self
            .runtime
            .spawn(async move { review::push_current_branch(&workspace).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(_)) => {
                        this.review_ui.review_action_notice = this
                            .tr("已推送到远程分支", "Pushed branch to remote")
                            .into();
                    }
                    Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                    Err(err) => this.review_ui.review_action_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn resume_queue(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let sid = self.session.id.clone();
        {
            let state = self.task_states.entry(sid.clone()).or_default();
            state.queue_paused = false;
            state.error = None;
        }
        self.run_error = None;
        self.drain_next_queued_prompt(&sid, cx);
        self.persist_active_session();
        cx.notify();
    }
}

#[cfg(test)]
mod layout_tests {
    use super::{
        command_drawer_height, command_drawer_state, review_panel_state, review_uses_single_column,
        CommandDrawerState, ReviewPanelState,
    };
    use gpui_kit::px;

    #[test]
    fn review_switches_to_a_single_column_below_960() {
        assert!(review_uses_single_column(px(959.)));
        assert!(!review_uses_single_column(px(960.)));
        assert!(!review_uses_single_column(px(1280.)));
        assert!(!review_uses_single_column(px(1440.)));
    }

    #[test]
    fn command_drawer_scales_up_to_sixty_five_percent_with_240_default() {
        assert_eq!(command_drawer_height(px(240.)), px(160.));
        assert_eq!(command_drawer_height(px(480.)), px(240.));
        assert_eq!(command_drawer_height(px(1200.)), px(240.));
    }

    #[test]
    fn review_states_prefer_loading_then_error_then_empty() {
        assert_eq!(review_panel_state(true, true, 3), ReviewPanelState::Loading);
        assert_eq!(review_panel_state(false, true, 3), ReviewPanelState::Error);
        assert_eq!(review_panel_state(false, false, 0), ReviewPanelState::Empty);
        assert_eq!(review_panel_state(false, false, 1), ReviewPanelState::Ready);
    }

    #[test]
    fn command_drawer_distinguishes_empty_running_and_output() {
        assert_eq!(
            command_drawer_state(false, false),
            CommandDrawerState::Empty
        );
        assert_eq!(
            command_drawer_state(false, true),
            CommandDrawerState::Running
        );
        assert_eq!(command_drawer_state(true, true), CommandDrawerState::Ready);
        assert_eq!(command_drawer_state(true, false), CommandDrawerState::Ready);
    }

    #[test]
    fn flat_review_rows_sig_tracks_diff_comments_and_target() {
        use super::compute_flat_review_rows_sig;
        let comments = vec![
            crate::review::ReviewComment {
                id: "c1".into(),
                file_path: "src/lib.rs".into(),
                line_number: 10,
                line_content: "let x = 1;".into(),
                body: "nit".into(),
            },
            crate::review::ReviewComment {
                id: "c2".into(),
                file_path: "src/other.rs".into(),
                line_number: 5,
                line_content: "let y = 2;".into(),
                body: "ignored for lib.rs".into(),
            },
        ];
        let base = compute_flat_review_rows_sig(42, "src/lib.rs", &comments, None);
        assert_eq!(
            base,
            compute_flat_review_rows_sig(42, "src/lib.rs", &comments, None)
        );
        assert_ne!(
            base,
            compute_flat_review_rows_sig(43, "src/lib.rs", &comments, None)
        );
        assert_ne!(
            base,
            compute_flat_review_rows_sig(
                42,
                "src/lib.rs",
                &comments,
                Some(&("src/lib.rs".into(), 10))
            )
        );
        // Comment on another file does not affect src/lib.rs cache key
        assert_eq!(
            base,
            compute_flat_review_rows_sig(42, "src/lib.rs", &comments[..1], None)
        );
        // Removing or changing comment on selected file invalidates cache key
        assert_ne!(
            base,
            compute_flat_review_rows_sig(42, "src/lib.rs", &comments[1..], None)
        );
    }
}
