use super::*;
use crate::workbench::{action, heading, icon_button};
use gpui::StatefulInteractiveElement;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder;
mod queue;

pub(super) const REVIEW_SIDE_PANE_WIDTH: Pixels = px(380.);
pub(super) const REVIEW_SINGLE_COLUMN_BREAKPOINT: Pixels = px(1180.);
const COMMAND_DRAWER_MAX_HEIGHT: Pixels = px(210.);
const COMMAND_DRAWER_VIEWPORT_RATIO: f32 = 0.3;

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

fn syntax_line_to_styled(file_path: &str, line: &str, dark: bool) -> CachedStyledLine {
    let spans = crate::syntax::highlight_code_line(file_path, line, dark);
    let mut text = String::with_capacity(line.len());
    let mut highlights = Vec::new();
    for (segment, col) in spans {
        let start = text.len();
        text.push_str(&segment);
        let end = text.len();
        if let Some(color_hex) = col {
            highlights.push((
                start..end,
                gpui::HighlightStyle {
                    color: Some(rgb(color_hex).into()),
                    ..gpui::HighlightStyle::default()
                },
            ));
        }
    }
    CachedStyledLine {
        text: text.into(),
        highlights,
    }
}

fn word_spans_to_styled(
    word_spans: Vec<review::DiffWordSpan>,
    word_bg_rgba: u32,
) -> CachedStyledLine {
    let total_len: usize = word_spans.iter().map(|w| w.text.len()).sum();
    let mut text = String::with_capacity(total_len);
    let mut highlights = Vec::new();
    let bg = rgba(word_bg_rgba);
    for w in word_spans {
        let start = text.len();
        text.push_str(&w.text);
        let end = text.len();
        if w.changed && end > start {
            highlights.push((
                start..end,
                gpui::HighlightStyle {
                    background_color: Some(bg.into()),
                    ..gpui::HighlightStyle::default()
                },
            ));
        }
    }
    CachedStyledLine {
        text: text.into(),
        highlights,
    }
}

fn render_cached_styled_line(
    line: &CachedStyledLine,
    text_primary: u32,
    wrap: bool,
) -> AnyElement {
    let styled = gpui::StyledText::new(line.text.clone())
        .with_highlights(line.highlights.iter().cloned());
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

/// Below this width Review replaces the conversation instead of sharing the row.
pub(super) fn review_uses_single_column(width: Pixels) -> bool {
    width < REVIEW_SINGLE_COLUMN_BREAKPOINT
}

/// Keep the command runner as a shallow bottom drawer, never a full terminal.
pub(crate) fn command_drawer_height(viewport_height: Pixels) -> Pixels {
    (viewport_height * COMMAND_DRAWER_VIEWPORT_RATIO).min(COMMAND_DRAWER_MAX_HEIGHT)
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
        let command = self.terminal_input.read(cx).value().trim().to_string();
        if command.is_empty() {
            return;
        }
        self.terminal_input
            .update(cx, |input, cx| input.clean(window, cx));
        if self.pty_manager.show_agent_logs {
            if self.is_executing {
                return;
            }
            self.submit_prompt(format!("$ {command}"), cx);
            self.terminal_visible = true;
            return;
        }
        let cwd = self.active_workspace_dir();
        match self.pty_manager.ensure_tab(&cwd) {
            Ok(tab) => {
                if let Err(err) = tab.write_line(&command) {
                    self.run_error = Some(err.to_string());
                } else {
                    self.terminal_output_scroll.scroll_to_bottom();
                }
            }
            Err(err) => {
                self.run_error = Some(err.to_string());
            }
        }
        self.terminal_visible = true;
        self.start_pty_poller(cx);
        cx.notify();
    }

    pub(crate) fn start_pty_poller(&mut self, cx: &mut Context<Self>) {
        if self.pty_poll_task.is_some() {
            return;
        }
        self.pty_poll_task = Some(cx.spawn(async move |this, cx| {
            let mut last_version = u64::MAX;
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(80))
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        if !this.terminal_visible {
                            this.pty_poll_task = None;
                            return false;
                        }
                        let current_version = this.pty_manager.output_version();
                        if current_version != last_version {
                            last_version = current_version;
                            this.notify_terminal(cx);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    pub fn toggle_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workflow_pane.is_some() {
            self.close_workflow_pane(window, cx);
        }
        self.review_visible = !self.review_visible;
        // The old side-pane control may unmount in the single-column layout.
        self.root_focus.focus(window, cx);
        if self.review_visible {
            self.refresh_review(cx);
        }
        cx.notify();
    }

    pub fn open_review_file(&mut self, file: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.workflow_pane.is_some() {
            self.close_workflow_pane(window, cx);
        }
        self.review_visible = true;
        self.root_focus.focus(window, cx);
        let ws = self.active_workspace_dir();
        let Some(relative) = review::workspace_relative_path(&ws, &file) else {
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
        self.review_search
            .update(cx, |input, cx| input.clean(window, cx));
        self.review.selected = Some(relative);
        self.refresh_review(cx);
        cx.notify();
    }

    pub fn toggle_terminal(&mut self, cx: &mut Context<Self>) {
        self.terminal_visible = !self.terminal_visible;
        if self.terminal_visible && !self.pty_manager.show_agent_logs {
            let cwd = self.active_workspace_dir();
            if let Err(err) = self.pty_manager.ensure_tab(&cwd) {
                self.run_error = Some(err.to_string());
            } else {
                self.start_pty_poller(cx);
            }
        } else if !self.terminal_visible {
            self.pty_poll_task = None;
        }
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
                                    this.remote_full_diff_cache = snap.diff.clone();
                                    this.remote_files_cache = all_files;
                                    this.review.files = snap.files.clone();
                                    this.review.conflicts.clear();
                                    let next_sel = selected
                                        .filter(|s| snap.files.contains(s))
                                        .or_else(|| snap.files.first().cloned());
                                    let next_diff = next_sel
                                        .as_deref()
                                        .map(|f| {
                                            pi_agent_core::remote_sandbox::extract_file_diff(
                                                &snap.diff,
                                                f,
                                            )
                                        })
                                        .unwrap_or_default();
                                    this.review.set_diff(next_diff);
                                    this.review.selected = next_sel;
                                    this.review.active_branch = format!("remote:{}", snap.branch);
                                    this.review.branches = vec![this.review.active_branch.clone()];
                                    this.review.pr_status = None;
                                }
                                Ok(Err(err)) => this.review.error = Some(err.to_string()),
                                Err(err) => this.review.error = Some(err.to_string()),
                            }
                            this.notify_review(cx);
                        });
                    })
                    .detach();
                    self.notify_review(cx);
                    return;
                }
            }
        }
        let workspace = self.active_workspace_dir();
        let mode = self.review.mode;
        let selected = self.review.selected.clone();
        let custom_base = self.review_custom_base_ref.clone();
        let ignore_ws = self.review.ignore_whitespace;
        let worker = self.runtime.spawn(async move {
            let (snap, (branches, active_branch), pr_status, stashes, commits) = tokio::join!(
                review::snapshot_with_options(
                    &workspace,
                    mode,
                    selected,
                    custom_base.as_deref(),
                    ignore_ws
                ),
                review::branch_state(&workspace),
                review::fetch_pr_status(&workspace),
                review::list_stashes(&workspace),
                review::list_recent_commits(&workspace, 15),
            );
            (snap, branches, active_branch, pr_status, stashes, commits)
        });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                if this.review.generation != generation {
                    return;
                }
                this.review.loading = false;
                match result {
                    Ok((Ok(snapshot), branches, active_branch, pr_status, stashes, commits)) => {
                        this.review.files = snapshot.files;
                        this.review.conflicts = snapshot.conflicts;
                        this.review.conflict_hunks = snapshot.conflict_hunks;
                        this.review.selected = snapshot.selected;
                        this.review.set_diff(snapshot.diff);
                        this.review.active_hunk_index = 0;
                        this.review.branches = branches;
                        this.review.active_branch = active_branch;
                        this.review.pr_status = pr_status;
                        this.review.stashes = stashes;
                        this.review.recent_commits = commits;
                        this.refresh_review_image_diff_if_needed(cx);
                    }
                    Ok((Err(error), branches, active_branch, pr_status, stashes, commits)) => {
                        this.review.error = Some(error.to_string());
                        this.review.branches = branches;
                        this.review.active_branch = active_branch;
                        this.review.pr_status = pr_status;
                        this.review.stashes = stashes;
                        this.review.recent_commits = commits;
                        this.refresh_review_image_diff_if_needed(cx);
                    }
                    Err(error) => this.review.error = Some(error.to_string()),
                }
                this.notify_review(cx);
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
        self.review_diff_list.scroll_to_reveal_item(row_ix);
        self.notify_review(cx);
    }

    pub(crate) fn generate_ai_commit_and_pr(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ai_commit_busy {
            return;
        }
        let Some((cfg, headers)) = self.resolve_basic_model_config() else {
            self.review_action_notice = self
                .tr(
                    "请先在设置中配置模型与凭据。",
                    "Configure a model credential in Settings first.",
                )
                .into();
            self.notify_review(cx);
            return;
        };
        self.ai_commit_busy = true;
        self.review_action_notice = self
            .tr("AI 正在分析变更并生成 Commit/PR...", "Generating commit & PR title...")
            .into();
        let workspace = self.active_workspace_dir();
        let worker = self.runtime.spawn(async move {
            let diff = review::diff_for_ai_summary(&workspace).await?;
            if diff.trim().is_empty() {
                anyhow::bail!("No staged or unstaged changes to summarize");
            }
            let snippet: String = diff.chars().take(12_000).collect();
            let prompt = format!(
                "Based on this git diff, output ONLY a JSON object with keys \"commit\" (conventional commit subject line <= 72 chars) and \"pr_title\" (concise PR title <= 80 chars):\n\n{snippet}"
            );
            let client = pi_agent_core::LlmClient::new().with_extra_headers(headers);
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
                    this.ai_commit_busy = false;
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
                                    this.review_commit_input
                                        .update(cx, |i, cx| i.set_value(cm.trim(), window, cx));
                                }
                                if let Some(pt) = json.get("pr_title").and_then(|v| v.as_str()) {
                                    this.review_pr_title_input
                                        .update(cx, |i, cx| i.set_value(pt.trim(), window, cx));
                                }
                            } else if let Some(first_line) = cleaned.lines().next() {
                                this.review_commit_input.update(cx, |i, cx| {
                                    i.set_value(first_line.trim(), window, cx)
                                });
                            }
                            this.review_action_notice = this
                                .tr("已由 AI 生成 Commit 与 PR 标题", "Generated commit & PR title")
                                .into();
                        }
                        Ok(Err(err)) => this.review_action_notice = err.to_string(),
                        Err(err) => this.review_action_notice = err.to_string(),
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn switch_review_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        if self.review_action_busy {
            return;
        }
        self.review_action_busy = true;
        self.review_action_notice.clear();
        let workspace = self.active_workspace_dir();
        let branch_label = branch.clone();
        let worker = self
            .runtime
            .spawn(async move { review::switch_branch(&workspace, branch).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_action_busy = false;
                match res {
                    Ok(Ok(())) => {
                        this.review_comment_target = None;
                        this.review_action_notice = if this.language == Language::Chinese {
                            format!("已切换到分支 {branch_label}")
                        } else {
                            format!("Switched to branch {branch_label}")
                        };
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.review_action_notice = err.to_string(),
                    Err(err) => this.review_action_notice = err.to_string(),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn stage_review_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.run_review_git_op(
            move |ws| async move { review::stage_file(&ws, &path).await },
            cx,
        );
    }

    pub(crate) fn unstage_review_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.run_review_git_op(
            move |ws| async move { review::unstage_file(&ws, &path).await },
            cx,
        );
    }

    pub(crate) fn discard_review_file(
        &mut self,
        path: String,
        mode: review::ReviewMode,
        cx: &mut Context<Self>,
    ) {
        self.run_review_git_op(
            move |ws| async move { review::discard_file(&ws, &path, mode).await },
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
        let Some(hunk) = hunks.get(hunk_idx) else {
            return;
        };
        let patch = review::build_hunk_patch(&file_path, hunk);
        self.run_review_git_op(
            move |ws| async move { review::apply_hunk_patch(&ws, &patch, cached, reverse).await },
            cx,
        );
    }

    pub(crate) fn run_review_git_op<F, Fut>(&mut self, op: F, cx: &mut Context<Self>)
    where
        F: FnOnce(PathBuf) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        if self.review_action_busy {
            return;
        }
        self.review_action_busy = true;
        self.review_action_notice.clear();
        let workspace = self.active_workspace_dir();
        let worker = self.runtime.spawn(op(workspace));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_action_busy = false;
                match res {
                    Ok(Ok(())) => this.refresh_review(cx),
                    Ok(Err(err)) => this.review_action_notice = err.to_string(),
                    Err(err) => this.review_action_notice = err.to_string(),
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
        self.review_comment_target = Some((file_path, line_number));
        self.review_comment_input.update(cx, |input, cx| {
            input.clean(window, cx);
            input.focus(window, cx);
        });
        self.notify_review(cx);
    }

    pub(crate) fn submit_review_comment(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((file_path, line_number)) = self.review_comment_target.take() else {
            return;
        };
        let body = self.review_comment_input.read(cx).value().trim().to_string();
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
        self.review_comment_input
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
        let message = self.review_commit_input.read(cx).value().trim().to_string();
        if message.is_empty() || self.review_action_busy {
            return;
        }
        if self.remote_sandbox_plugin_enabled() {
            if let Some(sid) = self.session.remote_sandbox_id.clone() {
                if let Ok(client) = self.current_remote_sandbox_client(cx) {
                    self.review_action_busy = true;
                    self.review_action_notice.clear();
                    let worker = self
                        .runtime
                        .spawn(async move { client.git_commit(&sid, &message, true).await });
                    let win_handle = window.window_handle();
                    cx.spawn(async move |this, cx| {
                        let res = worker.await;
                        let _ = cx.update_window(win_handle, |_, window, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.review_action_busy = false;
                                match res {
                                    Ok(Ok(out)) => {
                                        this.review_commit_input
                                            .update(cx, |input, cx| input.clean(window, cx));
                                        this.review_action_notice = format!("Remote commit: {out}");
                                        this.refresh_review(cx);
                                    }
                                    Ok(Err(err)) => this.review_action_notice = err.to_string(),
                                    Err(err) => this.review_action_notice = err.to_string(),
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
        self.review_action_busy = true;
        self.review_action_notice.clear();
        let workspace = self.active_workspace_dir();
        let worker = self
            .runtime
            .spawn(async move { review::commit_staged(&workspace, &message).await });
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.review_action_busy = false;
                    match res {
                        Ok(Ok(_)) => {
                            this.review_commit_input
                                .update(cx, |input, cx| input.clean(window, cx));
                            this.review_action_notice = this
                                .tr("已提交已暂存更改", "Committed staged changes")
                                .into();
                            this.refresh_review(cx);
                        }
                        Ok(Err(err)) => this.review_action_notice = err.to_string(),
                        Err(err) => this.review_action_notice = err.to_string(),
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn push_review_changes(&mut self, cx: &mut Context<Self>) {
        if self.review_action_busy {
            return;
        }
        self.review_action_busy = true;
        self.review_action_notice.clear();
        let workspace = self.active_workspace_dir();
        let worker = self
            .runtime
            .spawn(async move { review::push_current_branch(&workspace).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_action_busy = false;
                match res {
                    Ok(Ok(_)) => {
                        this.review_action_notice = this
                            .tr("已推送到远程分支", "Pushed branch to remote")
                            .into();
                    }
                    Ok(Err(err)) => this.review_action_notice = err.to_string(),
                    Err(err) => this.review_action_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn create_review_pr(&mut self, cx: &mut Context<Self>) {
        if self.review_action_busy {
            return;
        }
        let title = self.review_pr_title_input.read(cx).value().trim().to_string();
        let body_note = self
            .session_linked_issues
            .get(&self.session.id)
            .map(|n| format!("Closes #{n}"))
            .unwrap_or_default();
        if self.remote_sandbox_plugin_enabled() {
            if let Some(sid) = self.session.remote_sandbox_id.clone() {
                if let Ok(client) = self.current_remote_sandbox_client(cx) {
                    self.review_action_busy = true;
                    self.review_action_notice.clear();
                    let body_arg = body_note.clone();
                    let worker = self
                        .runtime
                        .spawn(async move { client.git_create_pr(&sid, &title, &body_arg).await });
                    cx.spawn(async move |this, cx| {
                        let res = worker.await;
                        let _ = this.update(cx, |this, cx| {
                            this.review_action_busy = false;
                            match res {
                                Ok(Ok(url)) => {
                                    this.review_action_notice = format!("Remote PR: {url}");
                                }
                                Ok(Err(err)) => this.review_action_notice = err.to_string(),
                                Err(err) => this.review_action_notice = err.to_string(),
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                    cx.notify();
                    return;
                }
            }
        }
        self.review_action_busy = true;
        self.review_action_notice.clear();
        let workspace = self.active_workspace_dir();
        let worker = self
            .runtime
            .spawn(async move { review::create_pull_request(&workspace, &title, &body_note).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_action_busy = false;
                match res {
                    Ok(Ok(url)) => {
                        this.review_action_notice = if url.is_empty() {
                            this.tr("PR 创建成功", "Pull Request created").into()
                        } else {
                            format!("PR: {url}")
                        };
                    }
                    Ok(Err(err)) => this.review_action_notice = err.to_string(),
                    Err(err) => this.review_action_notice = err.to_string(),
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
        let state = self.task_states.entry(self.session.id.clone()).or_default();
        state.queue_paused = false;
        state.error = None;
        self.run_error = None;
        if let Some(prompt) = state.next_prompt() {
            self.submit_prompt(prompt, cx);
        }
        self.persist_active_session();
        cx.notify();
    }

    pub fn review_view(&self, colors: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let query = self.review_search.read(cx).value().to_lowercase();
        let files: Vec<String> = self
            .review
            .files
            .iter()
            .filter(|path| path.to_lowercase().contains(&query))
            .cloned()
            .collect();
        let state = review_panel_state(
            self.review.loading,
            self.review.error.is_some(),
            files.len(),
        );
        let branch_label = if self.review.active_branch.is_empty() {
            "git".to_string()
        } else {
            self.review.active_branch.clone()
        };
        let header = div()
            .h_flex()
            .items_center()
            .h(px(48.))
            .px_3()
            .border_b_1()
            .border_color(rgba(colors.card_border))
            .gap_2()
            .child(
                div()
                    .text_size(self.ui_text(14.))
                    .font_semibold()
                    .text_color(rgb(colors.text_primary))
                    .child(self.tr("审查变更", "Review changes")),
            )
            .when(!self.review.branches.is_empty(), |row| {
                let branches = self.review.branches.clone();
                let active_branch = self.review.active_branch.clone();
                let app = cx.entity().downgrade();
                row.child(
                    Button::new("review-branch-picker")
                        .ghost()
                        .small()
                        .h(px(26.))
                        .px(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .rounded(px(6.))
                        .disabled(self.review_action_busy)
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(12.))
                                .text_color(rgba(colors.foreground_subtle))
                                .max_w(px(130.))
                                .child(div().truncate().child(branch_label.clone()))
                                .child(Icon::new(Glyph::ChevronDown).size(px(12.))),
                        )
                        .dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, _, _| {
                            for b in &branches {
                                let b_name = b.clone();
                                let app = app.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(b_name.clone())
                                        .checked(active_branch == b_name)
                                        .on_click(move |_, _, cx| {
                                            let b_name = b_name.clone();
                                            let _ = app.update(cx, |this, cx| {
                                                this.switch_review_branch(b_name, cx);
                                            });
                                        }),
                                );
                            }
                            menu
                        }),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new("review-all-files-toggle")
                    .ghost()
                    .small()
                    .h(px(24.))
                    .px(px(6.))
                    .selected(self.review_all_files_mode)
                    .tooltip(self.tr("切换 单文件 / 多文件总览", "Toggle Single / All Files Diff"))
                    .child(if self.review_all_files_mode {
                        self.tr("全文件", "All Files")
                    } else {
                        self.tr("单文件", "Single")
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_review_all_files_mode(cx);
                    })),
            )
            .when(self.review_all_files_mode, |hdr| {
                hdr.child(
                    Button::new("review-expand-all-btn")
                        .ghost()
                        .small()
                        .h(px(24.))
                        .px(px(6.))
                        .child(self.tr("全展开", "Expand"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.expand_all_review_files(cx);
                        })),
                )
                .child(
                    Button::new("review-collapse-all-btn")
                        .ghost()
                        .small()
                        .h(px(24.))
                        .px(px(6.))
                        .child(self.tr("全折叠", "Collapse"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.collapse_all_review_files(cx);
                        })),
                )
            })
            .child(
                Button::new("review-layout-toggle")
                    .ghost()
                    .small()
                    .h(px(24.))
                    .px(px(6.))
                    .tooltip(self.tr("切换 单栏 / 并排对比", "Toggle Unified / Split Diff"))
                    .child(if self.review.layout == review::DiffViewLayout::Split {
                        self.tr("并排", "Split")
                    } else {
                        self.tr("单栏", "Unified")
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.review.layout = match this.review.layout {
                            review::DiffViewLayout::Unified => review::DiffViewLayout::Split,
                            review::DiffViewLayout::Split => review::DiffViewLayout::Unified,
                        };
                        cx.notify();
                    })),
            )
            .child(
                icon_button(
                    "popout-review",
                    self.tr("弹出独立 Diff 窗口", "Pop out Diff window"),
                    Glyph::ExternalLink,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let ws = this.active_workspace_dir();
                    let lang = this.language;
                    crate::popout_window::open_popout_diff(ws, lang, cx);
                })),
            )
            .child(
                icon_button(
                    "refresh-review",
                    self.tr("刷新", "Refresh"),
                    Glyph::RefreshCw,
                )
                .disabled(self.review.loading)
                .on_click(cx.listener(|this, _, _, cx| this.refresh_review(cx))),
            )
            .child(
                icon_button("close-review", self.tr("关闭", "Close"), Glyph::X)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_review(window, cx))),
            );
        let tabs_bar = div()
            .h_flex()
            .items_center()
            .gap(px(2.))
            .px_3()
            .py(px(6.))
            .border_b_1()
            .border_color(rgba(colors.card_border))
            .children(
                [
                    (RightPanelTab::Diff, self.tr("Diff", "Diff")),
                    (RightPanelTab::Files, self.tr("文件树", "Files")),
                    (RightPanelTab::Search, self.tr("搜索", "Search")),
                    (RightPanelTab::Preview, self.tr("预览", "Preview")),
                    (RightPanelTab::GitHub, "GitHub"),
                    (RightPanelTab::Worktrees, "Worktrees"),
                    (RightPanelTab::Checkpoints, self.tr("快照", "Checkpoints")),
                ]
                .into_iter()
                .map(|(tab, label)| {
                    Button::new(format!("rp-tab-{tab:?}"))
                        .ghost()
                        .xsmall()
                        .selected(self.right_panel_tab == tab)
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.right_panel_tab = tab;
                            match tab {
                                RightPanelTab::GitHub
                                    if this.gh_prs.is_empty()
                                        && this.gh_issues.is_empty()
                                        && !this.gh_loading =>
                                {
                                    this.refresh_github_panel(cx);
                                }
                                RightPanelTab::Worktrees
                                    if this.worktree_entries.is_empty() && !this.worktree_loading =>
                                {
                                    this.refresh_worktrees_panel(cx);
                                }
                                _ => {}
                            }
                            this.notify_review(cx);
                        }))
                }),
            );

        if self.right_panel_tab != RightPanelTab::Diff {
            let panel_body = match self.right_panel_tab {
                RightPanelTab::Files => self.files_browser_panel(colors, cx),
                RightPanelTab::Search => self.workspace_search_panel(colors, cx),
                RightPanelTab::Preview => self.dev_server_preview_panel(colors, cx),
                RightPanelTab::GitHub => self.github_panel(colors, cx),
                RightPanelTab::Worktrees => self.worktrees_panel(colors, cx),
                RightPanelTab::Checkpoints => self.checkpoints_panel(colors, cx),
                RightPanelTab::Diff => unreachable!(),
            };
            let alt_header = div()
                .h_flex()
                .items_center()
                .h(px(44.))
                .px_3()
                .border_b_1()
                .border_color(rgba(colors.card_border))
                .justify_between()
                .child(
                    div()
                        .text_size(self.ui_text(14.))
                        .font_semibold()
                        .text_color(rgb(colors.text_primary))
                        .child(self.tr("工作区助手", "Workspace Inspector")),
                )
                .child(
                    icon_button("close-right-panel", self.tr("关闭", "Close"), Glyph::X)
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_review(window, cx))),
                );
            return div()
                .v_flex()
                .flex_1()
                .min_h_0()
                .h_full()
                .min_w_0()
                .bg(rgb(colors.root_bg))
                .child(alt_header)
                .child(tabs_bar)
                .child(panel_body)
                .into_any_element();
        }

        let mut content = div()
            .v_flex()
            .flex_1()
            .min_h_0()
            .h_full()
            .min_w_0()
            .p_3()
            .gap_3()
            .child(
                div().h_flex().w_full().flex_wrap().gap_1().children(
                    [
                        (review::ReviewMode::Unstaged, self.tr("未暂存", "Unstaged")),
                        (review::ReviewMode::Staged, self.tr("已暂存", "Staged")),
                        (
                            review::ReviewMode::Untracked,
                            self.tr("未跟踪", "Untracked"),
                        ),
                        (review::ReviewMode::Branch, self.tr("分支全量", "Branch")),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (mode, label))| {
                        action(format!("review-mode-{index}"), label, Glyph::File)
                            .selected(self.review.mode == mode)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.review.mode = mode;
                                this.review.selected = None;
                                this.refresh_review(cx);
                            }))
                    }),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(4.))
                        .mt(px(4.))
                        .child(
                            Button::new("review-copy-patch-btn")
                                .ghost()
                                .xsmall()
                                .disabled(self.review_action_busy)
                                .child(self.tr("复制 Patch", "Copy Patch"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.export_review_patch_action(true, cx);
                                })),
                        )
                        .child(
                            Button::new("review-export-patch-btn")
                                .ghost()
                                .xsmall()
                                .disabled(self.review_action_busy)
                                .child(self.tr("导出 .patch", "Export .patch"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.export_review_patch_action(false, cx);
                                })),
                        )
                        .child(
                            Button::new("review-apply-clip-patch-btn")
                                .ghost()
                                .xsmall()
                                .disabled(self.review_action_busy)
                                .child(self.tr("应用剪贴板 Patch", "Apply Clipboard Patch"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.apply_clipboard_patch_action(cx);
                                })),
                        )
                        .child(
                            Button::new("review-ignore-ws-btn")
                                .ghost()
                                .xsmall()
                                .selected(self.review.ignore_whitespace)
                                .child(self.tr("忽略空白 -w", "Ignore WS (-w)"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.review.ignore_whitespace = !this.review.ignore_whitespace;
                                    this.refresh_review(cx);
                                })),
                        )
                        .child(
                            Button::new("review-prev-hunk-btn")
                                .ghost()
                                .xsmall()
                                .child("↑ Hunk")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.step_review_hunk(-1, cx);
                                })),
                        )
                        .child(
                            Button::new("review-next-hunk-btn")
                                .ghost()
                                .xsmall()
                                .child("↓ Hunk")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.step_review_hunk(1, cx);
                                })),
                        ),
                ),
            )
            .when(self.review.mode == review::ReviewMode::Branch, |col| {
                let mut candidates: Vec<(Option<String>, String)> = vec![
                    (None, "Auto".into()),
                    (Some("HEAD~1".into()), "HEAD~1".into()),
                    (Some("HEAD~3".into()), "HEAD~3".into()),
                ];
                for br in self.review.branches.iter().take(4) {
                    if !candidates.iter().any(|(_, l)| l == br) {
                        candidates.push((Some(br.clone()), br.clone()));
                    }
                }
                col.child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(colors.foreground_subtle))
                                .child("Base:"),
                        )
                        .children(candidates.into_iter().enumerate().map(|(bidx, (val, lbl))| {
                            let active = self.review_custom_base_ref == val;
                            Button::new(format!("rev-base-{bidx}"))
                                .ghost()
                                .xsmall()
                                .selected(active)
                                .child(lbl)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_review_custom_base(val.clone(), cx);
                                }))
                        })),
                )
            })
            .when(!self.review.conflicts.is_empty(), |col| {
                let conflict_list = self.review.conflicts.clone();
                let busy = self.review_action_busy || self.is_executing;
                col.child(
                    div()
                        .p(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgba(colors.destructive_surface))
                        .v_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_semibold()
                                        .text_color(rgb(colors.workflow_error))
                                        .child(format!(
                                            "{} ({})",
                                            self.tr("检测到 Git 合并冲突", "Merge Conflicts Detected"),
                                            conflict_list.len()
                                        )),
                                )
                                .child(
                                    Button::new("conflict-ai-resolve-btn")
                                        .primary()
                                        .xsmall()
                                        .disabled(busy)
                                        .child(self.tr("AI 解决全部冲突", "Resolve with AI"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ask_agent_resolve_conflicts(cx);
                                        })),
                                ),
                        )
                        .children(conflict_list.into_iter().map(|cpath| {
                            let p_ours = cpath.clone();
                            let p_theirs = cpath.clone();
                            let hunks: &[review::ConflictHunk] = self
                                .review
                                .conflict_hunks
                                .get(&cpath)
                                .map(Vec::as_slice)
                                .unwrap_or(&[]);
                            div()
                                .v_flex()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(11.))
                                                .child(format!("{} ({} hunks)", cpath, hunks.len())),
                                        )
                                        .child(
                                            Button::new(format!("conf-ours-{cpath}"))
                                                .ghost()
                                                .xsmall()
                                                .disabled(busy)
                                                .child("All Ours")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.resolve_conflict_file_action(
                                                        p_ours.clone(),
                                                        true,
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("conf-theirs-{cpath}"))
                                                .ghost()
                                                .xsmall()
                                                .disabled(busy)
                                                .child("All Theirs")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.resolve_conflict_file_action(
                                                        p_theirs.clone(),
                                                        false,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                )
                                .when(!hunks.is_empty(), |box_col| {
                                    box_col.children(hunks.iter().enumerate().take(6).map(
                                        |(hidx, hunk)| {
                                            let cp1 = cpath.clone();
                                            let cp2 = cpath.clone();
                                            let cp3 = cpath.clone();
                                            let preview: String = hunk
                                                .ours
                                                .lines()
                                                .next()
                                                .unwrap_or("")
                                                .chars()
                                                .take(36)
                                                .collect();
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .pl(px(8.))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(px(10.))
                                                        .text_color(rgba(colors.foreground_subtle))
                                                        .child(format!("#{} {preview}", hidx + 1)),
                                                )
                                                .child(
                                                    Button::new(format!("ch-o-{cpath}-{hidx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .disabled(busy)
                                                        .child("Ours")
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.resolve_conflict_hunk_action(
                                                                cp1.clone(),
                                                                hidx,
                                                                review::ConflictResolutionChoice::Ours,
                                                                cx,
                                                            );
                                                        })),
                                                )
                                                .child(
                                                    Button::new(format!("ch-t-{cpath}-{hidx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .disabled(busy)
                                                        .child("Theirs")
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.resolve_conflict_hunk_action(
                                                                cp2.clone(),
                                                                hidx,
                                                                review::ConflictResolutionChoice::Theirs,
                                                                cx,
                                                            );
                                                        })),
                                                )
                                                .child(
                                                    Button::new(format!("ch-b-{cpath}-{hidx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .disabled(busy)
                                                        .child("Both")
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.resolve_conflict_hunk_action(
                                                                cp3.clone(),
                                                                hidx,
                                                                review::ConflictResolutionChoice::Both,
                                                                cx,
                                                            );
                                                        })),
                                                )
                                        },
                                    ))
                                })
                        })),
                )
            })
            .when_some(self.review.pr_status.clone(), |col, pr| {
                let pr_url = pr.url.clone();
                let pr_feedback = review::format_pr_feedback_prompt(&pr);
                col.child(
                    div()
                        .p(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgba(colors.card_user_bg))
                        .v_flex()
                        .gap(px(4.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(12.))
                                        .font_semibold()
                                        .child(format!("PR #{} · {}", pr.number, pr.title)),
                                )
                                .child(
                                    Button::new("open-pr-url")
                                        .ghost()
                                        .xsmall()
                                        .icon(Glyph::ExternalLink)
                                        .on_click(move |_, _, _| {
                                            let _ = crate::execution::open_external_url(&pr_url);
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(colors.foreground_subtle))
                                        .child(format!(
                                            "{} · ✓{} ✗{} ⏳{}",
                                            pr.state,
                                            pr.checks_passed,
                                            pr.checks_failed,
                                            pr.checks_pending
                                        )),
                                )
                                .child(
                                    Button::new("send-pr-feedback")
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.is_executing)
                                        .child(self.tr("修 PR 反馈", "Fix PR Feedback"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.submit_prompt(pr_feedback.clone(), cx);
                                        })),
                                ),
                        ),
                )
            })
            .when(!self.project_overrides.additional_workspaces.is_empty(), |col| {
                let extra_count = self.project_overrides.additional_workspaces.len();
                let busy = self.multi_root_busy;
                col.child(
                    div()
                        .p(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgba(colors.card_user_bg))
                        .v_flex()
                        .gap(px(4.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_semibold()
                                        .child(format!(
                                            "{} ({})",
                                            self.tr("多仓库协同", "Multi-Root Workspaces"),
                                            extra_count
                                        )),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .child(
                                            Button::new("mr-refresh-btn")
                                                .ghost()
                                                .xsmall()
                                                .disabled(busy)
                                                .child(self.tr("刷新", "Refresh"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.refresh_multi_root_statuses(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("mr-batch-commit-btn")
                                                .secondary()
                                                .xsmall()
                                                .disabled(busy)
                                                .child(self.tr("批量提交", "Batch Commit"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.batch_commit_multi_root_repos(window, cx);
                                                })),
                                        ),
                                ),
                        )
                        .children(self.multi_root_statuses.iter().map(|st| {
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(colors.foreground_subtle))
                                .child(format!(
                                    "• {} [{}] · {} changed",
                                    st.name,
                                    st.branch,
                                    st.changed_files.len()
                                ))
                        }))
                        .when(!self.multi_root_notice.is_empty(), |box_div| {
                            box_div.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(self.multi_root_notice.clone()),
                            )
                        }),
                )
            })
            .child(Input::new(&self.review_search).h(px(32.)))
            .child({
                let active_servers: Vec<String> = self
                    .lsp_servers
                    .iter()
                    .filter(|s| s.available)
                    .map(|s| {
                        if s.running {
                            format!("{}*", s.language)
                        } else {
                            s.language.clone()
                        }
                    })
                    .collect();
                let diags = self.lsp_diagnostics.clone();
                div()
                    .p(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgba(colors.card_user_bg))
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_medium()
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(if active_servers.is_empty() {
                                        format!(
                                            "{} ({})",
                                            self.tr("LSP 诊断", "LSP Diagnostics"),
                                            diags.len()
                                        )
                                    } else {
                                        format!(
                                            "LSP [{}] ({})",
                                            active_servers.join(", "),
                                            diags.len()
                                        )
                                    }),
                            )
                            .child(
                                Button::new("lsp-refresh-diags-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.lsp_loading)
                                    .child(if self.lsp_loading {
                                        self.tr("检查中...", "Scanning...")
                                    } else {
                                        self.tr("刷新 LSP", "Check LSP")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_lsp_diagnostics_action(cx);
                                    })),
                            ),
                    )
                    .when(!diags.is_empty(), |box_div| {
                        box_div.children(diags.into_iter().take(6).enumerate().map(
                            |(didx, d)| {
                                let sev_color = if d.severity == "error" {
                                    rgb(colors.workflow_error)
                                } else {
                                    rgb(0xf59e0b)
                                };
                                let df = d.file.clone();
                                let dl = d.line;
                                Button::new(format!("lsp-diag-jump-{didx}"))
                                    .ghost()
                                    .xsmall()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .font_semibold()
                                                    .text_color(sev_color)
                                                    .child(d.severity.to_uppercase()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .truncate()
                                                    .child(format!(
                                                        "{}:{} {}",
                                                        d.file, d.line, d.message
                                                    )),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.jump_to_lsp_diagnostic_action(
                                            df.clone(),
                                            dl,
                                            cx,
                                        );
                                    }))
                            },
                        ))
                    })
            })
            .when(
                !self.ai_review_notice.is_empty()
                    || self.ai_review_findings.iter().any(|f| !f.dismissed),
                |col| {
                    let visible_findings: Vec<(usize, pi_agent_core::AiReviewFinding)> = self
                        .ai_review_findings
                        .iter()
                        .cloned()
                        .enumerate()
                        .filter(|(_, f)| !f.dismissed)
                        .collect();
                    col.child(
                        div()
                            .p(px(8.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(colors.card_border))
                            .bg(rgba(colors.card_user_bg))
                            .v_flex()
                            .gap(px(6.))
                            .when(!self.ai_review_notice.is_empty(), |box_div| {
                                box_div.child(
                                    div()
                                        .text_size(px(11.))
                                        .font_medium()
                                        .text_color(rgb(colors.link))
                                        .child(self.ai_review_notice.clone()),
                                )
                            })
                            .children(visible_findings.into_iter().map(|(idx, f)| {
                                let sev_col = match f.severity {
                                    pi_agent_core::ReviewSeverity::P0 => rgb(colors.workflow_error),
                                    pi_agent_core::ReviewSeverity::P1 => rgb(0xf59e0b),
                                    pi_agent_core::ReviewSeverity::P2 => rgb(colors.link),
                                    pi_agent_core::ReviewSeverity::Nit => rgba(colors.foreground_subtle),
                                };
                                div()
                                    .p(px(6.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgba(colors.card_border))
                                    .bg(rgb(colors.card_bg))
                                    .v_flex()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(4.))
                                            .child(
                                                Button::new(format!("ai-find-jump-{idx}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .child(
                                                                div()
                                                                    .px(px(4.))
                                                                    .rounded(px(4.))
                                                                    .text_size(px(10.))
                                                                    .font_semibold()
                                                                    .text_color(sev_col)
                                                                    .child(f.severity.label()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.))
                                                                    .font_medium()
                                                                    .truncate()
                                                                    .child(format!(
                                                                        "{}:{} {}",
                                                                        f.file, f.line, f.title
                                                                    )),
                                                            ),
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.jump_to_ai_review_finding(idx, cx);
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .gap(px(2.))
                                                    .child(
                                                        Button::new(format!("ai-find-fix-{idx}"))
                                                            .secondary()
                                                            .xsmall()
                                                            .disabled(self.is_executing)
                                                            .child(self.tr("修复", "Fix"))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.fix_ai_review_finding(
                                                                        idx, cx,
                                                                    );
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new(format!("ai-find-pr-{idx}"))
                                                            .ghost()
                                                            .xsmall()
                                                            .child("PR")
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.post_ai_review_finding_to_pr(idx, cx);
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new(format!(
                                                            "ai-find-dismiss-{idx}"
                                                        ))
                                                        .ghost()
                                                        .xsmall()
                                                        .child("×")
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.dismiss_ai_review_finding(
                                                                    idx, cx,
                                                                );
                                                            },
                                                        )),
                                                    ),
                                            ),
                                    )
                                    .when(!f.body.trim().is_empty(), |card| {
                                        card.child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(colors.foreground_subtle))
                                                .child(f.body),
                                        )
                                    })
                            })),
                    )
                },
            );
        if let Some(pr_num) = self.active_pr_diff_number {
            let pr_files = self.active_pr_diff_files.clone();
            let active_file = self.active_pr_diff_selected.clone();
            content = content
                .child(
                    div()
                        .p(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(colors.link))
                        .bg(rgba(colors.card_user_bg))
                        .v_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_semibold()
                                        .child(format!(
                                            "PR #{pr_num} Diff ({} files)",
                                            pr_files.len()
                                        )),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .when(!self.review.comments.is_empty(), |r| {
                                            r.child(
                                                Button::new("pr-diff-publish-comments")
                                                    .primary()
                                                    .xsmall()
                                                    .child(self.tr("提交行内评论", "Post Comments"))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.submit_pr_review_action(
                                                                pr_num, window, cx,
                                                            );
                                                        },
                                                    )),
                                            )
                                        })
                                        .child(
                                            Button::new("pr-diff-close")
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("退出 PR Diff", "Exit PR Diff"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.close_active_pr_diff(cx);
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(4.))
                                .children(pr_files.into_iter().enumerate().map(|(fidx, (fpath, _))| {
                                    let is_sel = active_file.as_deref() == Some(fpath.as_str());
                                    let click_path = fpath.clone();
                                    Button::new(format!("pr-diff-file-{fidx}"))
                                        .ghost()
                                        .xsmall()
                                        .selected(is_sel)
                                        .child(fpath)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.select_pr_diff_file(click_path.clone(), cx);
                                        }))
                                })),
                        ),
                )
                .child(
                    div()
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .overflow_hidden()
                        .child(self.review_diff_body(colors, cx)),
                );
        } else {
            match state {
            ReviewPanelState::Loading => {
                content = content.child(self.review_status_surface(
                    colors,
                    self.tr("正在读取变更…", "Loading changes…"),
                    false,
                ));
            }
            ReviewPanelState::Error => {
                content = content.child(self.review_status_surface(
                    colors,
                    self.review.error.clone().unwrap_or_else(|| {
                        self.tr("无法读取变更", "Could not read changes")
                            .to_string()
                    }),
                    true,
                ));
            }
            ReviewPanelState::Empty => {
                let message = if self.review.files.is_empty() {
                    self.tr("此分类没有变更", "No changes in this category")
                } else {
                    self.tr("没有匹配的文件", "No matching files")
                };
                content = content.child(self.review_status_surface(colors, message, false));
            }
            ReviewPanelState::Ready => {
                let files_scroll = self.review_files_scroll.clone();
                content = content
                    .child(
                        div()
                            .v_flex()
                            .gap_1()
                            .child({
                                let viewed_cnt = files
                                    .iter()
                                    .filter(|p| self.review.viewed_files.contains(*p))
                                    .count();
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .child(format!(
                                                "{} · {}",
                                                self.tr("文件", "Files"),
                                                files.len()
                                            )),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded(px(5.))
                                            .bg(rgba(colors.card_user_bg))
                                            .text_size(px(10.))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .child(format!(
                                                "{}/{} {}",
                                                viewed_cnt,
                                                files.len(),
                                                self.tr("已审阅", "Viewed")
                                            )),
                                    )
                            })
                            .child(
                                div()
                                    .id("review-files")
                                    .v_flex()
                                    .gap(px(2.))
                                    .max_h(px(150.))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.review_files_scroll)
                                    .on_scroll(move |event: &gpui::ScrollEvent, window, cx| {
                                        let delta_y =
                                            event.delta.pixel_delta(window.line_height()).y
                                                / px(1.);
                                        let offset = -files_scroll.offset().y / px(1.);
                                        let maximum = files_scroll.max_offset().y / px(1.);
                                        if crate::transcript_scroll::nested_wheel_captures(
                                            delta_y, offset, maximum,
                                        ) {
                                            cx.stop_propagation();
                                        }
                                    })
                                    .children(files.clone().into_iter().map(|path| {
                                        let action_path = path.clone();
                                        let stage_path = path.clone();
                                        let discard_path = path.clone();
                                        let view_path = path.clone();
                                        let is_viewed = self.review.viewed_files.contains(&path);
                                        let mode = self.review.mode;
                                        let selected =
                                            self.review.selected.as_ref() == Some(&action_path);
                                        let busy = self.review_action_busy;
                                        div()
                                            .id(format!("review-file-row-{path}"))
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .w_full()
                                            .when(is_viewed, |row| row.opacity(0.65))
                                            .child(
                                                Button::new(format!("review-viewed-{path}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(is_viewed)
                                                    .child(if is_viewed { "✓" } else { "○" })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if !this.review.viewed_files.remove(&view_path) {
                                                            this.review.viewed_files.insert(view_path.clone());
                                                        }
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(
                                                        action(
                                                            format!("review-file-{path}"),
                                                            path.clone(),
                                                            Glyph::File,
                                                        )
                                                        .w_full()
                                                        .selected(selected)
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.review.selected =
                                                                    Some(action_path.clone());
                                                                this.review_comment_target = None;
                                                                this.refresh_review(cx);
                                                            },
                                                        )),
                                                    ),
                                            )
                                            .child(match mode {
                                                review::ReviewMode::Staged => icon_button(
                                                    format!("review-unstage-{stage_path}"),
                                                    self.tr("取消暂存", "Unstage file"),
                                                    Glyph::X,
                                                )
                                                .disabled(busy)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.unstage_review_file(
                                                        stage_path.clone(),
                                                        cx,
                                                    );
                                                })),
                                                _ => icon_button(
                                                    format!("review-stage-{stage_path}"),
                                                    self.tr("暂存文件", "Stage file"),
                                                    Glyph::Plus,
                                                )
                                                .disabled(busy)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.stage_review_file(stage_path.clone(), cx);
                                                })),
                                            })
                                            .child(
                                                icon_button(
                                                    format!("review-discard-{discard_path}"),
                                                    self.tr("丢弃更改", "Discard changes"),
                                                    Glyph::X,
                                                )
                                                .disabled(busy)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.discard_review_file(
                                                        discard_path.clone(),
                                                        mode,
                                                        cx,
                                                    );
                                                })),
                                            )
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_h_0()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(colors.card_border))
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px_3()
                                    .py_2()
                                    .border_b_1()
                                    .border_color(rgba(colors.card_border))
                                    .bg(rgba(colors.card_user_bg))
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(12.))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .truncate()
                                            .child(
                                                self.review
                                                    .selected
                                                    .clone()
                                                    .unwrap_or_else(|| self.tr("差异", "Diff").to_string()),
                                            ),
                                    )
                                    .when(self.review.selected.is_some(), |hdr| {
                                        hdr.child(
                                            Button::new("review-blame-toggle")
                                                .ghost()
                                                .xsmall()
                                                .selected(self.blame_visible)
                                                .child(self.tr("Blame 追溯", "Blame"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_git_blame_action(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("review-inline-edit-toggle")
                                                .ghost()
                                                .xsmall()
                                                .selected(self.review_inline_edit_open)
                                                .child(if self.review_inline_edit_open {
                                                    self.tr("取消编辑", "Cancel Edit")
                                                } else {
                                                    self.tr("行内编辑", "Inline Edit")
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.toggle_review_inline_editor(window, cx);
                                                })),
                                        )
                                    }),
                            )
                            .when_some(
                                Some(review::extract_diff_symbols(&self.review.diff))
                                    .filter(|v| !v.is_empty()),
                                |box_div, syms| {
                                    let target_file = self.review.selected.clone().unwrap_or_default();
                                    box_div.child(
                                        div()
                                            .px_2()
                                            .py_1()
                                            .border_b_1()
                                            .border_color(rgba(colors.card_border))
                                            .h_flex()
                                            .flex_wrap()
                                            .gap(px(4.))
                                            .children(syms.into_iter().take(8).enumerate().map(
                                                |(sidx, (sym, line))| {
                                                    let tf = target_file.clone();
                                                    Button::new(format!("diff-sym-{sidx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .child(format!("{sym} :{line}"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if !tf.is_empty() {
                                                                this.review_highlight_line =
                                                                    Some((tf.clone(), line));
                                                                cx.notify();
                                                            }
                                                        }))
                                                },
                                            )),
                                    )
                                },
                            )
                            .when(self.blame_visible && !self.blame_lines.is_empty(), |box_div| {
                                box_div.child(
                                    div()
                                        .id("review-blame-scroll")
                                        .max_h(px(220.))
                                        .overflow_y_scroll()
                                        .p_2()
                                        .border_b_1()
                                        .border_color(rgba(colors.card_border))
                                        .v_flex()
                                        .gap(px(2.))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(px(10.))
                                        .children(self.blame_lines.iter().take(120).map(|bl| {
                                            div()
                                                .h_flex()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .w(px(58.))
                                                        .text_color(rgb(colors.link))
                                                        .child(bl.commit_short.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(90.))
                                                        .truncate()
                                                        .text_color(rgba(colors.foreground_subtle))
                                                        .child(bl.author.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(34.))
                                                        .text_color(rgba(colors.foreground_subtlest))
                                                        .child(format!("L{}", bl.line_no)),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .child(bl.text.clone()),
                                                )
                                        })),
                                )
                            })
                            .when(self.review_inline_edit_open, |box_div| {
                                box_div.child(
                                    div()
                                        .p_2()
                                        .v_flex()
                                        .gap(px(6.))
                                        .border_b_1()
                                        .border_color(rgba(colors.card_border))
                                        .child(
                                            div().h(px(180.)).child(
                                                gpui_kit::component::input::Textarea::new(
                                                    &self.review_inline_editor_input,
                                                )
                                                .h_full(),
                                            ),
                                        )
                                        .child(
                                            Button::new("review-inline-edit-save")
                                                .primary()
                                                .xsmall()
                                                .child(self.tr("保存文件", "Save File"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.save_review_inline_edit(cx);
                                                })),
                                        ),
                                )
                            })
                            .child(if self.review_all_files_mode {
                                self.review_all_files_body(&files, colors, cx)
                            } else if self.review.selected.is_some() {
                                self.review_diff_body(colors, cx)
                            } else {
                                self.review_status_surface(
                                    colors,
                                    self.tr(
                                        "所选文件不在此分类中",
                                        "Selected file is not in this category",
                                    ),
                                    false,
                                )
                                .into_any_element()
                            }),
                    );
                }
            }
        }
        let git_footer = div()
            .v_flex()
            .flex_shrink_0()
            .gap(px(6.))
            .pt(px(4.))
            .border_t_1()
            .border_color(rgba(colors.card_border))
            .when(!self.review.comments.is_empty(), |box_col| {
                let count = self.review.comments.len();
                box_col.child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .bg(rgba(colors.card_user_bg))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(colors.text_primary))
                                .child(if self.language == Language::Chinese {
                                    format!("{count} 条行内评论")
                                } else {
                                    format!("{count} inline comment(s)")
                                }),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .child(
                                    Button::new("review-comments-clear")
                                        .ghost()
                                        .small()
                                        .child(self.tr("清空", "Clear"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.review.comments.clear();
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("review-comments-send")
                                        .primary()
                                        .small()
                                        .disabled(self.is_executing)
                                        .child(self.tr("发给 Agent", "Send to Agent"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.send_review_comments_to_agent(cx);
                                        })),
                                ),
                        ),
                )
            })
            .when(!self.review_action_notice.is_empty(), |box_col| {
                box_col.child(
                    div()
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .bg(rgba(colors.card_user_bg))
                        .text_size(px(11.))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(self.review_action_notice.clone()),
                )
            })
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().flex_1().child(Input::new(&self.review_commit_input).h(px(30.))))
                    .child(
                        Button::new("review-ai-commit-btn")
                            .ghost()
                            .small()
                            .disabled(self.ai_commit_busy || self.review_action_busy)
                            .tooltip(self.tr(
                                "由 AI 根据 Diff 生成 Commit 与 PR 标题",
                                "Generate Commit & PR title with AI",
                            ))
                            .icon(Glyph::Sparkles)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.generate_ai_commit_and_pr(window, cx);
                            })),
                    )
                    .child(
                        Button::new("review-commit-btn")
                            .primary()
                            .small()
                            .disabled(self.review_action_busy)
                            .child(self.tr("提交", "Commit"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.commit_review_changes(window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.review_pr_title_input).h(px(28.))),
                    )
                    .child(
                        Button::new("review-push-btn")
                            .ghost()
                            .small()
                            .disabled(self.review_action_busy)
                            .child("Push")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.push_review_changes(cx);
                            })),
                    )
                    .child(
                        Button::new("review-pr-btn")
                            .ghost()
                            .small()
                            .disabled(self.review_action_busy)
                            .child("PR")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.create_review_pr(cx);
                            })),
                    )
                    .child(
                        Button::new("review-ai-findings-btn")
                            .secondary()
                            .small()
                            .disabled(self.is_executing)
                            .child(self.tr("AI 审查", "AI Review"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.run_structured_ai_review(cx);
                            })),
                    )
                    .child(
                        Button::new("review-undo-soft-btn")
                            .ghost()
                            .small()
                            .disabled(self.review_action_busy)
                            .tooltip("git reset --soft HEAD~1")
                            .child(self.tr("撤销提交", "Undo Soft"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.undo_last_commit_soft_action(cx);
                            })),
                    )
                    .child(
                        Button::new("review-amend-btn")
                            .ghost()
                            .small()
                            .disabled(self.review_action_busy)
                            .tooltip("git commit --amend")
                            .child(self.tr("追加 Amend", "Amend"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.amend_last_commit_action(window, cx);
                            })),
                    )
                    .child(
                        Button::new("review-git-tools-toggle")
                            .ghost()
                            .small()
                            .selected(self.review_git_tools_open)
                            .child(self.tr("Stash/历史", "Stash/Log"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.review_git_tools_open = !this.review_git_tools_open;
                                cx.notify();
                            })),
                    ),
            )
            .when(self.review_git_tools_open, |box_col| {
                let busy = self.review_action_busy;
                box_col.child(
                    div()
                        .id("review-git-tools-scroll")
                        .p(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgba(colors.card_user_bg))
                        .v_flex()
                        .gap(px(6.))
                        .max_h(px(210.))
                        .overflow_y_scroll()
                        .child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .child(div().flex_1().child(Input::new(&self.stash_msg_input).h(px(26.))))
                                .child(
                                    Button::new("stash-push-btn")
                                        .secondary()
                                        .xsmall()
                                        .disabled(busy)
                                        .child("Stash")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.stash_push_action(window, cx);
                                        })),
                                ),
                        )
                        .when(!self.review.stashes.is_empty(), |col| {
                            col.children(self.review.stashes.iter().take(4).map(|st| {
                                let show_ref = st.reference.clone();
                                let pop_ref = st.reference.clone();
                                let drop_ref = st.reference.clone();
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(11.))
                                            .child(format!("{}: {}", st.reference, st.message)),
                                    )
                                    .child(
                                        Button::new(format!("stash-diff-{}", st.reference))
                                            .ghost()
                                            .xsmall()
                                            .disabled(busy)
                                            .child("Diff")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.preview_stash_diff_action(show_ref.clone(), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("stash-pop-{}", st.reference))
                                            .ghost()
                                            .xsmall()
                                            .disabled(busy)
                                            .child("Pop")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.stash_pop_action(pop_ref.clone(), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("stash-drop-{}", st.reference))
                                            .ghost()
                                            .xsmall()
                                            .disabled(busy)
                                            .child("Drop")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.stash_drop_action(drop_ref.clone(), cx);
                                            })),
                                    )
                            }))
                        })
                        .child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .children(
                                    [
                                        (0u8, self.tr("提交", "Commits")),
                                        (1u8, self.tr("分支图", "Graph")),
                                        (2u8, "Reflog"),
                                    ]
                                    .into_iter()
                                    .map(|(idx, lbl)| {
                                        Button::new(format!("git-hist-tab-{idx}"))
                                            .ghost()
                                            .xsmall()
                                            .selected(self.git_history_subtab == idx)
                                            .child(lbl)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.select_git_history_subtab(idx, cx);
                                            }))
                                    }),
                                ),
                        )
                        .when(
                            self.git_history_subtab == 0 && !self.review.recent_commits.is_empty(),
                            |col| {
                                col.children(self.review.recent_commits.iter().take(5).map(|cm| {
                                    let rev_hash = cm.hash.clone();
                                    let cp_hash = cm.hash.clone();
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(11.))
                                                .text_color(rgba(colors.foreground_subtle))
                                                .child(format!("{} {}", cm.short_hash, cm.subject)),
                                        )
                                        .child(
                                            Button::new(format!("cm-rev-{}", cm.short_hash))
                                                .ghost()
                                                .xsmall()
                                                .disabled(busy)
                                                .child("Revert")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.revert_commit_action(rev_hash.clone(), cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("cm-cp-{}", cm.short_hash))
                                                .ghost()
                                                .xsmall()
                                                .disabled(busy)
                                                .child("Pick")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.cherry_pick_commit_action(cp_hash.clone(), cx);
                                                })),
                                        )
                                }))
                            },
                        )
                        .when(
                            self.git_history_subtab == 1 && !self.git_graph_entries.is_empty(),
                            |col| {
                                col.children(self.git_graph_entries.iter().take(18).map(|g| {
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(px(10.))
                                        .child(div().text_color(rgb(colors.link)).child(g.graph_prefix.clone()))
                                        .child(div().text_color(rgba(colors.foreground_subtle)).child(g.hash.clone()))
                                        .when(!g.refs.is_empty(), |r| {
                                            r.child(div().text_color(rgb(colors.accent_green)).child(format!("({})", g.refs)))
                                        })
                                        .child(div().flex_1().min_w_0().truncate().child(g.subject.clone()))
                                }))
                            },
                        )
                        .when(
                            self.git_history_subtab == 2 && !self.git_reflog_entries.is_empty(),
                            |col| {
                                col.children(self.git_reflog_entries.iter().take(12).enumerate().map(
                                    |(ridx, rf)| {
                                        let h = rf.hash.clone();
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(10.))
                                                    .text_color(rgba(colors.foreground_subtle))
                                                    .child(format!(
                                                        "{} {} · {} ({})",
                                                        rf.hash, rf.selector, rf.action, rf.relative_time
                                                    )),
                                            )
                                            .child(
                                                Button::new(format!("rf-restore-{ridx}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .disabled(busy)
                                                    .child(self.tr("软恢复", "Soft Restore"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.restore_reflog_entry_action(
                                                            h.clone(),
                                                            cx,
                                                        );
                                                    })),
                                            )
                                    },
                                ))
                            },
                        )
                        .when(!self.stash_diff_preview.is_empty(), |col| {
                            col.child(
                                div()
                                    .v_flex()
                                    .gap(px(4.))
                                    .p_2()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgba(colors.card_border))
                                    .bg(rgb(colors.card_bg))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .font_semibold()
                                                    .child("Stash Diff Preview"),
                                            )
                                            .child(
                                                Button::new("stash-diff-close")
                                                    .ghost()
                                                    .xsmall()
                                                    .child("×")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.stash_diff_preview.clear();
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(10.))
                                            .child(self.stash_diff_preview.clone()),
                                    ),
                            )
                        }),
                )
            });
        div()
            .v_flex()
            .flex_1()
            .min_h_0()
            .h_full()
            .min_w_0()
            .bg(rgb(colors.root_bg))
            .child(header)
            .child(tabs_bar)
            .child(content)
            .child(div().px_3().pb_3().child(git_footer))
            .into_any_element()
    }

    fn cached_file_tree_rows(
        &self,
        ws: &PathBuf,
        cx: &mut Context<Self>,
    ) -> std::sync::Arc<Vec<crate::file_browser::FileTreeRow>> {
        use std::hash::{Hash, Hasher};
        let mut expanded_sig = 0u64;
        for dir in &self.file_tree_expanded {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            dir.hash(&mut h);
            expanded_sig = expanded_sig.wrapping_add(h.finish().rotate_left(11) ^ 0x9e37_79b9_7f4a_7c15);
        }
        let now = std::time::Instant::now();
        let mut cache = self.file_tree_cache.borrow_mut();
        let fresh = cache.as_ref().is_some_and(|c| {
            c.workspace == *ws
                && c.expanded_sig == expanded_sig
                && now.duration_since(c.refreshed_at) < std::time::Duration::from_secs(5)
        });
        if fresh {
            return cache.as_ref().unwrap().rows.clone();
        }
        let placeholder = cache
            .as_ref()
            .filter(|c| c.workspace == *ws)
            .map(|c| c.rows.clone())
            .unwrap_or_else(|| std::sync::Arc::new(Vec::new()));
        *cache = Some(CachedFileTree {
            workspace: ws.clone(),
            expanded_sig,
            refreshed_at: now,
            rows: placeholder.clone(),
        });
        drop(cache);
        let ws_bg = ws.clone();
        let ws_done = ws.clone();
        let expanded_bg = self.file_tree_expanded.clone();
        cx.spawn(async move |this, cx| {
            let built = cx
                .background_executor()
                .spawn(async move {
                    std::sync::Arc::new(crate::file_browser::build_visible_file_tree(
                        &ws_bg,
                        &expanded_bg,
                        160,
                    ))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let changed = {
                    let c = this.file_tree_cache.borrow();
                    c.as_ref()
                        .is_none_or(|prev| prev.workspace != ws_done || *prev.rows != *built)
                };
                *this.file_tree_cache.borrow_mut() = Some(CachedFileTree {
                    workspace: ws_done,
                    expanded_sig,
                    refreshed_at: std::time::Instant::now(),
                    rows: built,
                });
                if changed {
                    this.notify_review(cx);
                }
            });
        })
        .detach();
        placeholder
    }

    fn files_browser_panel(&self, colors: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let is_remote =
            self.remote_sandbox_plugin_enabled() && self.session.remote_sandbox_id.is_some();
        let ws = self.active_workspace_dir();
        let rows = if is_remote {
            std::sync::Arc::new(Vec::new())
        } else {
            self.cached_file_tree_rows(&ws, cx)
        };
        let dark = Theme::global(cx).is_dark();

        let tree_col = if is_remote {
            div()
                .id("file-browser-tree")
                .w(px(155.))
                .flex_shrink_0()
                .h_full()
                .overflow_y_scroll()
                .border_r_1()
                .border_color(rgba(colors.card_border))
                .p_2()
                .v_flex()
                .gap(px(1.))
                .child({
                    let remote_files = self.remote_files_cache.clone();
                    div()
                        .v_flex()
                        .gap(px(1.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .px(px(4.))
                                .pb(px(4.))
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgb(colors.accent_green))
                                        .child(self.tr("远端容器文件", "Remote Container")),
                                )
                                .child(
                                    Button::new("remote-files-refresh")
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("刷新", "Sync"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_review(cx);
                                        })),
                                ),
                        )
                        .children(remote_files.into_iter().map(|rel| {
                            let selected = self.selected_preview_file.as_deref() == Some(rel.as_str());
                            let rel_click = rel.clone();
                            Button::new(format!("rfb-{rel}"))
                                .ghost()
                                .xsmall()
                                .w_full()
                                .h(px(24.))
                                .px(px(6.))
                                .justify_start()
                                .selected(selected)
                                .child(div().text_size(px(11.)).truncate().child(rel))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_remote_file_preview(rel_click.clone(), cx);
                                }))
                        }))
                })
        } else {
            let app_tree = cx.entity();
            let rows_arc = rows.clone();
            let selected_preview = self.selected_preview_file.clone();
            div()
                .id("file-browser-tree")
                .w(px(155.))
                .flex_shrink_0()
                .h_full()
                .min_h_0()
                .border_r_1()
                .border_color(rgba(colors.card_border))
                .v_flex()
                .child(
                    gpui::uniform_list("file-browser-tree-list", rows_arc.len(), move |range, _window, _cx| {
                        range
                            .map(|idx| {
                                let row = &rows_arc[idx];
                                let rel = row.rel_path.clone();
                                let is_dir = row.is_dir;
                                let selected =
                                    !is_dir && selected_preview.as_deref() == Some(rel.as_str());
                                let pad_left = px(6. + (row.depth as f32) * 10.);
                                let app_click = app_tree.clone();
                                div()
                                    .pb(px(1.))
                                    .child(
                                        Button::new(format!("fb-{}", row.rel_path))
                                            .ghost()
                                            .xsmall()
                                            .w_full()
                                            .h(px(24.))
                                            .pl(pad_left)
                                            .pr(px(4.))
                                            .justify_start()
                                            .selected(selected)
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .min_w_0()
                                                    .child(
                                                        Icon::new(if is_dir {
                                                            if row.expanded {
                                                                Glyph::ChevronDown
                                                            } else {
                                                                Glyph::ChevronRight
                                                            }
                                                        } else {
                                                            Glyph::File
                                                        })
                                                        .size(px(11.))
                                                        .flex_shrink_0(),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .truncate()
                                                            .child(row.name.clone()),
                                                    ),
                                            )
                                            .on_click(move |_, _, cx| {
                                                let _ = app_click.update(cx, |this, cx| {
                                                    if is_dir {
                                                        this.toggle_file_tree_dir(rel.clone(), cx);
                                                    } else {
                                                        this.open_file_preview(rel.clone(), cx);
                                                    }
                                                });
                                            }),
                                    )
                                    .into_any_element()
                            })
                            .collect::<Vec<_>>()
                    })
                    .flex_1()
                    .size_full()
                    .p_2(),
                )
        };

        let preview_col = if let Some(rel_file) = self.selected_preview_file.clone() {
            let cached_lines: std::sync::Arc<Vec<CachedStyledLine>> = {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                self.preview_file_content.hash(&mut hasher);
                let content_len = self.preview_file_content.len();
                let content_hash = hasher.finish();
                let mut cache = self.file_preview_cache.borrow_mut();
                if let Some(cached) = cache.as_ref().filter(|c| {
                    c.path == rel_file
                        && c.content_len == content_len
                        && c.content_hash == content_hash
                        && c.dark == dark
                }) {
                    cached.lines.clone()
                } else {
                    let built: std::sync::Arc<Vec<CachedStyledLine>> = std::sync::Arc::new(
                        self.preview_file_content
                            .lines()
                            .take(4000)
                            .map(|line| syntax_line_to_styled(&rel_file, line, dark))
                            .collect(),
                    );
                    *cache = Some(CachedFilePreview {
                        path: rel_file.clone(),
                        content_len,
                        content_hash,
                        dark,
                        lines: built.clone(),
                    });
                    built
                }
            };
            let lo = self.preview_line_start;
            let hi = self.preview_line_end.or(lo);
            let range_badge = match (lo, hi) {
                (Some(a), Some(b)) => format!("L{}-L{}", a.min(b), a.max(b)),
                _ => self.tr("点击行号选择范围", "Click lines to select").into(),
            };
            div()
                .v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .px_2()
                        .py(px(6.))
                        .border_b_1()
                        .border_color(rgba(colors.card_border))
                        .child(
                            div()
                                .text_size(px(11.))
                                .truncate()
                                .font_medium()
                                .child(format!("{rel_file} · {range_badge}")),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .child({
                                    let is_pinned = self
                                        .project_overrides
                                        .pinned_files
                                        .contains(&rel_file);
                                    let pin_target = rel_file.clone();
                                    Button::new("pin-preview-file")
                                        .ghost()
                                        .xsmall()
                                        .selected(is_pinned)
                                        .child(if is_pinned {
                                            self.tr("取消固定", "Unpin")
                                        } else {
                                            self.tr("固定上下文", "Pin")
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_pin_workspace_file(
                                                pin_target.clone(),
                                                cx,
                                            );
                                        }))
                                })
                                .when(!is_remote, |r| {
                                    let edit_active = self.preview_edit_mode;
                                    r.child(
                                        Button::new("open-file-ide-btn")
                                            .ghost()
                                            .xsmall()
                                            .child("IDE")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_preview_file_in_ide(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("edit-preview-file-btn")
                                            .ghost()
                                            .xsmall()
                                            .selected(edit_active)
                                            .child(if edit_active {
                                                self.tr("预览模式", "Preview")
                                            } else {
                                                self.tr("编辑", "Edit")
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.toggle_preview_edit_mode(window, cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("send-file-snippet")
                                        .primary()
                                        .xsmall()
                                        .child(self.tr("引用片段到对话", "Add Snippet"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.send_preview_snippet_to_chat(window, cx);
                                        })),
                                ),
                        ),
                )
                .when(!self.preview_save_notice.is_empty(), |col| {
                    col.child(
                        div()
                            .px_2()
                            .py(px(3.))
                            .text_size(px(11.))
                            .text_color(rgb(colors.accent_green))
                            .child(self.preview_save_notice.clone()),
                    )
                })
                .child(if let Some(pdf) = &self.file_preview_pdf {
                    let page_text = pdf
                        .page_count
                        .map(|p| format!("{p} pages"))
                        .unwrap_or_else(|| "PDF".into());
                    let ext_path = self.active_workspace_dir().join(&rel_file);
                    div()
                        .id("pdf-preview-body")
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_3()
                        .gap_2()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .p_2()
                                .rounded(px(6.))
                                .bg(rgba(colors.card_user_bg))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(colors.foreground_subtle))
                                        .child(format!(
                                            "{page_text} · {} KB · {}{}",
                                            pdf.file_size_bytes / 1024,
                                            pdf.method,
                                            if pdf.truncated { " · truncated" } else { "" }
                                        )),
                                )
                                .child(
                                    Button::new("open-pdf-external-btn")
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("系统打开", "Open External"))
                                        .on_click(move |_, _, _| {
                                            let _ = crate::execution::open_external_url(
                                                &ext_path.display().to_string(),
                                            );
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(rgb(colors.text_primary))
                                .child(gpui_kit::base::SelectableText::new(
                                    "pdf-extracted-text",
                                    if pdf.text.is_empty() {
                                        self.tr("（未提取到可选中文本，可能是扫描版 PDF）", "(No selectable text extracted — scanned PDF?)").into()
                                    } else {
                                        pdf.text.clone()
                                    },
                                )),
                        )
                        .into_any_element()
                } else if self.preview_edit_mode {
                    div()
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .p_2()
                        .gap_2()
                        .child(div().flex_1().min_h_0().child(Textarea::new(&self.preview_edit_input)))
                        .child(
                            div()
                                .h_flex()
                                .justify_end()
                                .gap(px(6.))
                                .child(
                                    Button::new("save-preview-edit-btn")
                                        .primary()
                                        .small()
                                        .child(self.tr("保存修改", "Save File"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_preview_file_edit(cx);
                                        })),
                                ),
                        )
                        .into_any_element()
                } else {
                    let line_count = cached_lines.len();
                    let app_entity = cx.entity();
                    let text_primary = colors.text_primary;
                    let subtlest = colors.foreground_subtlest;
                    let sel_bg = colors.card_user_bg;
                    let mono_font = cx.theme().mono_font_family.clone();
                    let lines_for_list = cached_lines.clone();
                    gpui::uniform_list("file-preview-lines", line_count, move |range, _window, _cx| {
                        range
                            .map(|idx| {
                                let ln = idx + 1;
                                let is_sel =
                                    lo.zip(hi).is_some_and(|(a, b)| ln >= a.min(b) && ln <= a.max(b));
                                let styled = &lines_for_list[idx];
                                let app_row = app_entity.clone();
                                div()
                                    .id(format!("fp-line-{ln}"))
                                    .h(px(17.))
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .px_1()
                                    .rounded(px(3.))
                                    .when(is_sel, |row| row.bg(rgba(sel_bg)))
                                    .cursor_pointer()
                                    .on_click(move |_, _, cx| {
                                        let _ = app_row.update(cx, |this, cx| {
                                            this.select_preview_line(ln, cx);
                                        });
                                    })
                                    .child(
                                        div()
                                            .w(px(30.))
                                            .flex_shrink_0()
                                            .text_color(rgba(subtlest))
                                            .child(format!("{ln:>3}")),
                                    )
                                    .child(render_cached_styled_line(styled, text_primary, false))
                                    .into_any_element()
                            })
                            .collect::<Vec<_>>()
                    })
                    .flex_1()
                    .min_h_0()
                    .h_full()
                    .p_2()
                    .font_family(mono_font)
                    .text_size(px(11.))
                    .line_height(px(17.))
                    .track_scroll(&self.file_preview_scroll)
                    .into_any_element()
                })
                .into_any_element()
        } else {
            self.review_status_surface(
                colors,
                self.tr("从左侧选择文件进行语法高亮预览与片段引用", "Select a file on the left to preview and cite lines"),
                false,
            )
            .into_any_element()
        };

        div()
            .h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(tree_col)
            .child(preview_col)
            .into_any_element()
    }

    fn github_panel(&self, colors: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("github-panel-scroll")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .gap_3()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(self.ui_text(13.))
                            .font_semibold()
                            .child("GitHub PRs & Issues (gh CLI)"),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                Button::new("gh-toggle-create-pr")
                                    .primary()
                                    .xsmall()
                                    .child(if self.pr_create_open {
                                        self.tr("收起 PR", "Close")
                                    } else {
                                        self.tr("+ 创建 PR", "+ Create PR")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pr_create_open = !this.pr_create_open;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("gh-refresh-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh_loading)
                                    .child(if self.gh_loading {
                                        self.tr("加载中...", "Loading...")
                                    } else {
                                        self.tr("刷新", "Refresh")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_github_panel(cx);
                                    })),
                            ),
                    ),
            )
            .when(self.pr_create_open, |col| {
                col.child(
                    div()
                        .p_3()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgb(colors.card_bg))
                        .v_flex()
                        .gap_2()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_semibold()
                                        .child(self.tr("创建并推送 Pull Request", "Push & Create PR")),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .child(
                                            Button::new("gh-pr-ai-draft")
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("AI 草拟", "AI Draft"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.draft_pr_with_ai_action(window, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("gh-pr-draft-mode")
                                                .ghost()
                                                .xsmall()
                                                .selected(self.pr_draft_mode)
                                                .child("Draft")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.pr_draft_mode = !this.pr_draft_mode;
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        )
                        .child(Input::new(&self.pr_title_input).h(px(28.)))
                        .child(Input::new(&self.pr_base_input).h(px(28.)))
                        .child(
                            div().h(px(72.)).child(
                                gpui_kit::component::input::Textarea::new(&self.pr_body_input)
                                    .h_full(),
                            ),
                        )
                        .child(
                            Button::new("gh-pr-submit-create")
                                .primary()
                                .small()
                                .disabled(self.gh_loading)
                                .child(self.tr("推送分支并创建 PR", "Push & Create PR"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.create_github_pr_action(window, cx);
                                })),
                        ),
                )
            })
            .when(!self.gh_error.is_empty(), |col| {
                col.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .bg(rgba(colors.destructive_surface))
                        .text_size(px(11.))
                        .text_color(rgb(colors.workflow_error))
                        .child(self.gh_error.clone()),
                )
            })
            .when(!self.review.comments.is_empty(), |col| {
                let first_pr = self.gh_prs.first().map(|p| p.number);
                if let Some(pr_num) = first_pr {
                    col.child(
                        Button::new("gh-publish-local-comments")
                            .secondary()
                            .small()
                            .child(format!(
                                "{} -> PR #{pr_num}",
                                self.tr("将本地 Review 批注发布到 GitHub", "Publish local review comments")
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.publish_review_comments_to_pr(pr_num, cx);
                            })),
                    )
                } else {
                    col
                }
            })
            .child(
                div()
                    .text_size(px(12.))
                    .font_medium()
                    .text_color(rgba(colors.foreground_subtle))
                    .child(format!("Open Pull Requests ({})", self.gh_prs.len())),
            )
            .when(self.gh_prs.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgba(colors.foreground_subtlest))
                        .child(self.tr("暂无 Open PR（点击刷新拉取）", "No open PRs (click Refresh)")),
                )
            })
            .children(self.gh_prs.iter().map(|pr| {
                let pr_num = pr.number;
                let pr_checkout = pr.clone();
                let pr_wt = pr.clone();
                let pr_fix = pr.clone();
                let pr_url = pr.url.clone();
                let comments = self
                    .gh_selected_pr_comments
                    .iter()
                    .find(|(n, _)| *n == pr_num)
                    .map(|(_, c)| c.clone())
                    .unwrap_or_default();
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_semibold()
                                    .min_w_0()
                                    .truncate()
                                    .child(format!("#{} {}", pr.number, pr.title)),
                            )
                            .child(
                                Button::new(format!("gh-open-pr-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(Glyph::ExternalLink)
                                    .on_click(move |_, _, _| {
                                        let _ = crate::execution::open_external_url(&pr_url);
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgba(colors.foreground_subtle))
                            .child(format!(
                                "@{} · {} -> {} · {}",
                                pr.author, pr.head_ref, pr.base_ref, pr.checks_summary
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(4.))
                            .child(
                                Button::new(format!("gh-wt-review-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("Worktree 检出", "Checkout WT"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.checkout_pr_to_worktree(
                                            pr_checkout.clone(),
                                            true,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new(format!("gh-ai-review-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.is_executing || self.gh_loading)
                                    .child(self.tr("AI 审查 Diff", "AI Review PR"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.trigger_pr_ai_review(pr_wt.clone(), window, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("gh-comments-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("拉取批注", "Comments"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.load_pr_comments_panel(pr_num, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("gh-fix-ci-{pr_num}"))
                                    .secondary()
                                    .xsmall()
                                    .disabled(self.is_executing)
                                    .child(self.tr("修批注与 CI 报错", "Fix Feedback + CI"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.fix_pr_with_comments_and_ci(pr_fix.clone(), cx);
                                    })),
                            )
                            .child({
                                let pr_watch = pr.clone();
                                Button::new(format!("gh-watch-pr-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("监控 CI 与评论", "Watch CI & Comments"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.watch_github_pr(pr_watch.clone(), cx);
                                    }))
                            })
                            .child(
                                Button::new(format!("gh-inspect-diff-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh_loading)
                                    .child(self.tr("审阅 Diff", "Inspect Diff"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.load_pr_diff_into_review(pr_num, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("gh-merge-strat-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .child(self.pr_merge_strategy.label())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let all = github::PrMergeStrategy::ALL;
                                        let idx = all
                                            .iter()
                                            .position(|s| *s == this.pr_merge_strategy)
                                            .unwrap_or(0);
                                        this.pr_merge_strategy = all[(idx + 1) % all.len()];
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(format!("gh-merge-{pr_num}"))
                                    .primary()
                                    .xsmall()
                                    .disabled(self.gh_loading)
                                    .child(self.tr("合并 PR", "Merge"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.merge_github_pr_action(pr_num, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .v_flex()
                            .gap(px(4.))
                            .pt_1()
                            .border_t_1()
                            .border_color(rgba(colors.card_border))
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .children(github::PrReviewEvent::ALL.into_iter().enumerate().map(|(eidx, ev)| {
                                        let active = self.gh_review_event == ev;
                                        Button::new(format!("gh-rev-ev-{pr_num}-{eidx}"))
                                            .ghost()
                                            .xsmall()
                                            .selected(active)
                                            .child(ev.label())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.gh_review_event = ev;
                                                cx.notify();
                                            }))
                                    }))
                                    .child(
                                        Button::new(format!("gh-submit-review-{pr_num}"))
                                            .primary()
                                            .xsmall()
                                            .disabled(self.gh_loading)
                                            .child(format!(
                                                "{} ({})",
                                                self.tr("提交 Review", "Submit Review"),
                                                self.review.comments.len()
                                            ))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.submit_pr_review_action(pr_num, window, cx);
                                            })),
                                    ),
                            )
                            .child(Input::new(&self.gh_review_body_input).h(px(28.))),
                    )
                    .when(!comments.is_empty(), |card| {
                        card.child(
                            div()
                                .v_flex()
                                .gap(px(3.))
                                .pt_1()
                                .border_t_1()
                                .border_color(rgba(colors.card_border))
                                .children(comments.into_iter().take(6).map(|c| {
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(colors.foreground_subtle))
                                        .child(format!(
                                            "{}:{} (@{}): {}",
                                            c.path,
                                            c.line.unwrap_or(0),
                                            c.author,
                                            c.body.chars().take(120).collect::<String>()
                                        ))
                                })),
                        )
                    })
            }))
            .child(
                div()
                    .pt_2()
                    .text_size(px(12.))
                    .font_medium()
                    .text_color(rgba(colors.foreground_subtle))
                    .child(format!("Open Issues ({})", self.gh_issues.len())),
            )
            .children(self.gh_issues.iter().map(|issue| {
                let issue_num = issue.number;
                let issue_go = issue.clone();
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .v_flex()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_medium()
                                    .truncate()
                                    .child(format!("#{issue_num} {}", issue.title)),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(format!("@{}", issue.author)),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(4.))
                            .child(
                                Button::new(format!("gh-issue-wt-{issue_num}"))
                                    .primary()
                                    .xsmall()
                                    .child("Worktree")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.start_issue_worktree_task(
                                            issue_go.clone(),
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    )
            }))
            .child(
                div()
                    .pt_2()
                    .text_size(px(12.))
                    .font_medium()
                    .text_color(rgba(colors.foreground_subtle))
                    .child(format!(
                        "GitHub Actions Runs ({})",
                        self.gh_workflow_runs.len()
                    )),
            )
            .when(!self.gh_actions_notice.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(self.gh_actions_notice.clone()),
                )
            })
            .children(self.gh_workflow_runs.iter().map(|run| {
                let run_clone = run.clone();
                let wf_name = run.workflow_name.clone();
                let wf_url = run.url.clone();
                let failed = run.conclusion.eq_ignore_ascii_case("failure");
                let status_text = if run.conclusion.is_empty() {
                    run.status.clone()
                } else {
                    format!("{} · {}", run.status, run.conclusion)
                };
                div()
                    .p(px(8.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_medium()
                                    .child(format!("{} · {}", run.workflow_name, run.display_title)),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(if failed {
                                        rgb(colors.workflow_error)
                                    } else {
                                        rgb(colors.accent_green)
                                    })
                                    .child(status_text),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(4.))
                            .child(
                                Button::new(format!("gh-wf-dispatch-{}", run.database_id))
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("手动触发", "Dispatch"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.trigger_gh_workflow_action(wf_name.clone(), cx);
                                    })),
                            )
                            .when(failed, |r| {
                                r.child(
                                    Button::new(format!("gh-wf-fix-{}", run.database_id))
                                        .secondary()
                                        .xsmall()
                                        .disabled(self.is_executing)
                                        .child(self.tr("修失败日志", "Fix Failed"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.fix_failed_workflow_run(run_clone.clone(), cx);
                                        })),
                                )
                            })
                            .when(!wf_url.is_empty(), |r| {
                                r.child(
                                    Button::new(format!("gh-wf-open-{}", run.database_id))
                                        .ghost()
                                        .xsmall()
                                        .icon(Glyph::ExternalLink)
                                        .on_click(move |_, _, _| {
                                            let _ = crate::execution::open_external_url(&wf_url);
                                        }),
                                )
                            }),
                    )
            }))
            .into_any_element()
    }

    fn workspace_search_panel(&self, colors: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.ws_search_busy;
        let regex_on = self.ws_search_regex;
        let case_on = self.ws_search_case;
        let hybrid_on = self.ws_search_hybrid;
        let stats_caption = self.ws_index_stats.as_ref().map(|s| {
            if self.language == Language::Chinese {
                format!("索引: {} 文件 / {} 分块", s.files_scanned, s.total_chunks)
            } else {
                format!("Index: {} files / {} chunks", s.files_scanned, s.total_chunks)
            }
        });
        div()
            .id("ws-search-panel-scroll")
            .v_flex()
            .flex_1()
            .min_h_0()
            .p_3()
            .gap_2()
            .child(
                div()
                    .h_flex()
                    .gap(px(4.))
                    .child(div().flex_1().child(Input::new(&self.ws_search_query_input)))
                    .child(
                        Button::new("ws-search-go")
                            .primary()
                            .small()
                            .disabled(busy)
                            .child(self.tr("搜索", "Search"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.run_workspace_search(cx);
                            })),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .items_center()
                    .child(div().flex_1().child(Input::new(&self.ws_search_path_input)))
                    .child(
                        Button::new("ws-search-hybrid")
                            .ghost()
                            .xsmall()
                            .selected(hybrid_on)
                            .child(self.tr("混合索引", "Hybrid FTS5"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_ws_search_hybrid(cx);
                            })),
                    )
                    .child(
                        Button::new("ws-search-reindex")
                            .ghost()
                            .xsmall()
                            .disabled(busy)
                            .child(self.tr("重建索引", "Reindex"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reindex_workspace_action(cx);
                            })),
                    )
                    .child(
                        Button::new("ws-search-regex")
                            .ghost()
                            .xsmall()
                            .selected(regex_on)
                            .child(".*")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_ws_search_regex(cx);
                            })),
                    )
                    .child(
                        Button::new("ws-search-case")
                            .ghost()
                            .xsmall()
                            .selected(case_on)
                            .child("Aa")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_ws_search_case(cx);
                            })),
                    ),
            )
            .when_some(stats_caption, |col, cap| {
                col.child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgba(colors.foreground_subtlest))
                        .child(cap),
                )
            })
            .when(!self.ws_search_notice.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(self.ws_search_notice.clone()),
                )
            })
            .when(!self.ws_hybrid_results.is_empty(), |col| {
                col.child(
                    div()
                        .id("ws-hybrid-results-scroll")
                        .v_flex()
                        .max_h(px(220.))
                        .overflow_y_scroll()
                        .children(self.ws_hybrid_results.iter().enumerate().map(|(idx, hit)| {
                    let rel = hit.rel_path.clone();
                    let rel_ide = hit.rel_path.clone();
                    let ln = hit.start_line;
                    let header = if hit.symbol.is_empty() {
                        format!("{}:L{}-{} [{}]", hit.rel_path, hit.start_line, hit.end_line, hit.source)
                    } else {
                        format!(
                            "{}:L{}-{} ({}) [{}]",
                            hit.rel_path, hit.start_line, hit.end_line, hit.symbol, hit.source
                        )
                    };
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(2.))
                        .w_full()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    Button::new(format!("ws-hyb-{idx}"))
                                        .ghost()
                                        .small()
                                        .w_full()
                                        .justify_start()
                                        .px_2()
                                        .py_1()
                                        .child(
                                            div()
                                                .v_flex()
                                                .w_full()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .font_medium()
                                                        .text_color(rgb(colors.link))
                                                        .truncate()
                                                        .child(header),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(colors.foreground_subtle))
                                                        .truncate()
                                                        .child(hit.snippet.lines().next().unwrap_or("").to_string()),
                                                ),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_file_preview_at_line(rel.clone(), ln, cx);
                                        })),
                                ),
                        )
                        .child(
                            Button::new(format!("ws-hyb-ide-{idx}"))
                                .ghost()
                                .xsmall()
                                .icon(Glyph::ExternalLink)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_path_line_in_ide(rel_ide.clone(), ln, cx);
                                })),
                        )
                })),
                )
            })
            .when(!self.ws_search_results.is_empty(), |col| {
                let app_hits = cx.entity();
                let hits_arc = std::sync::Arc::new(self.ws_search_results.clone());
                let link_col = colors.link;
                let subtle_col = colors.foreground_subtle;
                col.child(
                    div().flex_1().min_h_0().v_flex().child(
                        gpui::uniform_list("ws-search-results-list", hits_arc.len(), move |range, _window, _cx| {
                            range
                                .map(|idx| {
                                    let hit = &hits_arc[idx];
                                    let rel = hit.rel_path.clone();
                                    let rel_ide = hit.rel_path.clone();
                                    let ln = hit.line_number;
                                    let app_open = app_hits.clone();
                                    let app_ide = app_hits.clone();
                                    div()
                                        .h(px(42.))
                                        .h_flex()
                                        .items_center()
                                        .gap(px(2.))
                                        .w_full()
                                        .child(
                                            div().flex_1().min_w_0().child(
                                                Button::new(format!("ws-hit-{idx}"))
                                                    .ghost()
                                                    .small()
                                                    .w_full()
                                                    .justify_start()
                                                    .px_2()
                                                    .py_1()
                                                    .child(
                                                        div()
                                                            .v_flex()
                                                            .w_full()
                                                            .min_w_0()
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.))
                                                                    .font_medium()
                                                                    .text_color(rgb(link_col))
                                                                    .truncate()
                                                                    .child(format!(
                                                                        "{}:L{}",
                                                                        hit.rel_path, hit.line_number
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.))
                                                                    .text_color(rgba(subtle_col))
                                                                    .truncate()
                                                                    .child(hit.line_text.clone()),
                                                            ),
                                                    )
                                                    .on_click(move |_, _, cx| {
                                                        let _ = app_open.update(cx, |this, cx| {
                                                            this.open_file_preview_at_line(
                                                                rel.clone(),
                                                                ln,
                                                                cx,
                                                            );
                                                        });
                                                    }),
                                            ),
                                        )
                                        .child(
                                            Button::new(format!("ws-hit-ide-{idx}"))
                                                .ghost()
                                                .xsmall()
                                                .icon(Glyph::ExternalLink)
                                                .on_click(move |_, _, cx| {
                                                    let _ = app_ide.update(cx, |this, cx| {
                                                        this.open_path_line_in_ide(
                                                            rel_ide.clone(),
                                                            ln,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                        .into_any_element()
                                })
                                .collect::<Vec<_>>()
                        })
                        .flex_1()
                        .size_full(),
                    ),
                )
            })
            .into_any_element()
    }

    fn dev_server_preview_panel(&self, colors: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let snap = self.dev_server.snapshot();
        div()
            .id("dev-server-preview-panel")
            .v_flex()
            .flex_1()
            .min_h_0()
            .p_3()
            .gap_2()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(self.ui_text(13.))
                            .font_semibold()
                            .child(self.tr("本地 Dev Server 预览闭环", "Local Dev Server & Preview")),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(if snap.running {
                                rgb(colors.accent_green)
                            } else {
                                rgba(colors.foreground_subtle)
                            })
                            .child(if snap.running {
                                self.tr("运行中", "Running")
                            } else {
                                self.tr("已停止", "Stopped")
                            }),
                    ),
            )
            .when(!self.dev_server_presets.is_empty(), |col| {
                col.child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(4.))
                        .children(self.dev_server_presets.iter().enumerate().map(|(i, p)| {
                            let cmd = p.command.clone();
                            Button::new(format!("ds-preset-{i}"))
                                .ghost()
                                .xsmall()
                                .child(p.name.clone())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.dev_server_cmd_input
                                        .update(cx, |inp, cx| inp.set_value(cmd.clone(), window, cx));
                                    this.start_dev_server_from_input(cx);
                                }))
                        })),
                )
            })
            .child(
                div()
                    .h_flex()
                    .gap(px(4.))
                    .child(div().flex_1().child(Input::new(&self.dev_server_cmd_input)))
                    .child(
                        Button::new("ds-start-btn")
                            .primary()
                            .small()
                            .disabled(snap.running)
                            .child(self.tr("启动", "Start"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_dev_server_from_input(cx);
                            })),
                    )
                    .child(
                        Button::new("ds-restart-btn")
                            .secondary()
                            .small()
                            .child(self.tr("重启", "Restart"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.restart_dev_server_action(cx);
                            })),
                    )
                    .child(
                        Button::new("ds-stop-btn")
                            .ghost()
                            .small()
                            .disabled(!snap.running)
                            .child(self.tr("停止", "Stop"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.stop_dev_server_action(cx);
                            })),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .items_center()
                    .child(div().flex_1().min_w(px(160.)).child(Input::new(&self.preview_url_input).h(px(26.))))
                    .children(pi_agent_core::PreviewViewport::ALL.into_iter().map(|vp| {
                        let active = self.preview_viewport == vp;
                        Button::new(format!("ds-vp-{}", vp.label()))
                            .ghost()
                            .xsmall()
                            .selected(active)
                            .child(vp.label())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.preview_viewport = vp;
                                this.notify_review(cx);
                            }))
                    }))
                    .child(
                        Button::new("ds-cdp-capture-btn")
                            .primary()
                            .xsmall()
                            .disabled(self.preview_cdp_busy)
                            .child(if self.preview_cdp_busy {
                                self.tr("抓取中...", "Capturing...")
                            } else {
                                self.tr("CDP 实时抓屏", "Live CDP Snapshot")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.capture_cdp_preview_action(cx);
                            })),
                    )
                    .child(
                        Button::new("ds-mode-toggle-btn")
                            .secondary()
                            .xsmall()
                            .selected(self.preview_mode == PreviewInteractionMode::Interact)
                            .child(if self.preview_mode == PreviewInteractionMode::Interact {
                                self.tr("交互浏览", "Interact")
                            } else {
                                self.tr("打点标注", "Annotate")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preview_mode =
                                    if this.preview_mode == PreviewInteractionMode::Interact {
                                        PreviewInteractionMode::Annotate
                                    } else {
                                        PreviewInteractionMode::Interact
                                    };
                                let _ = this.native_webview.set_annotate(
                                    this.preview_mode == PreviewInteractionMode::Annotate,
                                );
                                this.notify_review(cx);
                            })),
                    )
                    .child(
                        Button::new("ds-auto-live-btn")
                            .ghost()
                            .xsmall()
                            .selected(self.preview_live_auto_refresh)
                            .child(self.tr("实时流", "Auto Live"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_preview_live_auto_refresh(cx);
                            })),
                    )
                    .child(
                        Button::new("ds-native-webview-btn")
                            .secondary()
                            .xsmall()
                            .selected(self.native_webview.is_open())
                            .child(if self.native_webview.is_open() {
                                self.tr("关闭原生 WebView", "Close Native WebView")
                            } else {
                                self.tr("原生交互 WebView", "Native WebView")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_native_webview_action(cx);
                            })),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .items_center()
                    .child(
                        Button::new("ds-nav-back-btn")
                            .ghost()
                            .xsmall()
                            .disabled(self.preview_cdp_busy)
                            .child("←")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preview_cdp_interact_action(
                                    pi_agent_core::CdpInteractionKind::Back,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("ds-nav-fwd-btn")
                            .ghost()
                            .xsmall()
                            .disabled(self.preview_cdp_busy)
                            .child("→")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preview_cdp_interact_action(
                                    pi_agent_core::CdpInteractionKind::Forward,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("ds-nav-reload-btn")
                            .ghost()
                            .xsmall()
                            .disabled(self.preview_cdp_busy)
                            .child("↻")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preview_cdp_interact_action(
                                    pi_agent_core::CdpInteractionKind::Reload,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("ds-scroll-up-btn")
                            .ghost()
                            .xsmall()
                            .disabled(self.preview_cdp_busy)
                            .child("↑")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preview_cdp_interact_action(
                                    pi_agent_core::CdpInteractionKind::Scroll {
                                        x_norm: 0.5,
                                        y_norm: 0.5,
                                        delta_y: -360.0,
                                    },
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("ds-scroll-down-btn")
                            .ghost()
                            .xsmall()
                            .disabled(self.preview_cdp_busy)
                            .child("↓")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preview_cdp_interact_action(
                                    pi_agent_core::CdpInteractionKind::Scroll {
                                        x_norm: 0.5,
                                        y_norm: 0.5,
                                        delta_y: 360.0,
                                    },
                                    cx,
                                );
                            })),
                    )
                    .when(self.preview_mode == PreviewInteractionMode::Interact, |row| {
                        row.child(div().flex_1().min_w(px(120.)).child(Input::new(&self.preview_type_input).h(px(24.))))
                            .child(
                                Button::new("ds-type-send-btn")
                                    .secondary()
                                    .xsmall()
                                    .child(self.tr("输入+回车", "Type & Enter"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.preview_send_typed_text(true, window, cx);
                                    })),
                            )
                    }),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .items_center()
                    .when_some(snap.detected_url.clone(), |row, url| {
                        let open_url = url.clone();
                        row.child(
                            Button::new("ds-open-url-btn")
                                .secondary()
                                .xsmall()
                                .child(format!("↗ {url}"))
                                .on_click(move |_, _, _| {
                                    let _ = crate::execution::open_external_url(&open_url);
                                }),
                        )
                    })
                    .child(
                        Button::new("ds-verify-ai-btn")
                            .primary()
                            .xsmall()
                            .disabled(self.is_executing)
                            .child(self.tr("浏览器截图并反馈 AI", "Inspect Preview with AI"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.capture_preview_and_ask_agent(cx);
                            })),
                    )
                    .child(
                        Button::new("ds-visual-snap-btn")
                            .secondary()
                            .xsmall()
                            .child(self.tr("区域截图打点", "Region & Annotate"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.capture_preview_snapshot_for_pins(cx);
                            })),
                    ),
            )
            .child(self.agent_processes_strip(colors, cx))
            .when(
                !self.preview_console_errors.is_empty() || !self.preview_failed_requests.is_empty(),
                |col| {
                    col.child(
                        div()
                            .p(px(6.))
                            .rounded(px(6.))
                            .bg(rgba(colors.destructive_surface))
                            .v_flex()
                            .gap(px(2.))
                            .children(self.preview_console_errors.iter().take(4).map(|err| {
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(colors.workflow_error))
                                    .truncate()
                                    .child(format!("[console] {err}"))
                            }))
                            .children(self.preview_failed_requests.iter().take(4).map(|req| {
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(colors.workflow_error))
                                    .truncate()
                                    .child(format!("[http] {req}"))
                            })),
                    )
                },
            )
            .when_some(self.preview_snapshot_image.clone(), |col, img_handle| {
                let bounds_write = self.preview_canvas_bounds.clone();
                let bounds_read = self.preview_canvas_bounds.clone();
                col.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgb(colors.card_bg))
                        .v_flex()
                        .gap_2()
                        .child(
                            div()
                                .id("ds-preview-click-canvas")
                                .relative()
                                .cursor_crosshair()
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                                        if let Ok(guard) = bounds_read.lock() {
                                            if let Some(b) = *guard {
                                                let w = f32::from(b.size.width).max(1.0);
                                                let h = f32::from(b.size.height).max(1.0);
                                                let x = (f32::from(ev.position.x - b.origin.x) / w)
                                                    .clamp(0.0, 1.0);
                                                let y = (f32::from(ev.position.y - b.origin.y) / h)
                                                    .clamp(0.0, 1.0);
                                                if this.preview_mode
                                                    == PreviewInteractionMode::Interact
                                                {
                                                    this.preview_cdp_interact_action(
                                                        pi_agent_core::CdpInteractionKind::Click {
                                                            x_norm: x,
                                                            y_norm: y,
                                                        },
                                                        cx,
                                                    );
                                                } else {
                                                    this.handle_preview_canvas_click(
                                                        x, y, window, cx,
                                                    );
                                                }
                                            }
                                        }
                                    }),
                                )
                                .child(
                                    gpui_kit::img(img_handle)
                                        .max_h(px(240.))
                                        .w_full()
                                        .object_fit(gpui_kit::ObjectFit::Contain)
                                        .rounded(px(6.)),
                                )
                                .child(
                                    div().absolute().inset_0().child(
                                        gpui::canvas(
                                            move |bounds, _, _| bounds,
                                            move |_bounds, bounds, _, _| {
                                                if let Ok(mut slot) = bounds_write.lock() {
                                                    *slot = Some(bounds);
                                                }
                                            },
                                        )
                                        .size_full(),
                                    ),
                                ),
                        )
                        .when_some(self.preview_last_dom_hit.as_ref().filter(|h| !h.selector.is_empty()), |box_div, hit| {
                            let rect_tag = match (hit.rect_x, hit.rect_y, hit.rect_w, hit.rect_h) {
                                (Some(rx), Some(ry), Some(rw), Some(rh)) => format!(
                                    " @({:.0}%,{:.0}% {:.0}x{:.0}%)",
                                    rx * 100.0,
                                    ry * 100.0,
                                    rw * 100.0,
                                    rh * 100.0
                                ),
                                _ => String::new(),
                            };
                            box_div.child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(colors.link))
                                    .truncate()
                                    .child(format!("Picked DOM: `{}`{} ({})", hit.selector, rect_tag, hit.styles)),
                            )
                        })
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .child(div().w(px(52.)).child(Input::new(&self.preview_pin_x_input).h(px(26.))))
                                .child(div().w(px(52.)).child(Input::new(&self.preview_pin_y_input).h(px(26.))))
                                .child(div().flex_1().child(Input::new(&self.preview_pin_note_input).h(px(26.))))
                                .child(
                                    Button::new("ds-add-pin-btn")
                                        .secondary()
                                        .xsmall()
                                        .child(self.tr("打点", "+ Pin"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.add_preview_visual_pin(window, cx);
                                        })),
                                ),
                        )
                        .when(!self.preview_pins.is_empty(), |box_div| {
                            box_div.child(
                                div()
                                    .v_flex()
                                    .gap(px(2.))
                                    .children(self.preview_pins.iter().enumerate().map(|(i, p)| {
                                        let sel = p
                                            .selector
                                            .as_deref()
                                            .filter(|s| !s.is_empty())
                                            .map(|s| format!(" [`{s}`]"))
                                            .unwrap_or_default();
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .child(format!(
                                                "#{} ({:.0}%, {:.0}%){} {}",
                                                i + 1,
                                                p.x_norm * 100.0,
                                                p.y_norm * 100.0,
                                                sel,
                                                p.note
                                            ))
                                    })),
                            )
                        })
                        .child(
                            div()
                                .h_flex()
                                .justify_between()
                                .gap_2()
                                .child(
                                    Button::new("ds-clear-pins-btn")
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("清空标记", "Clear Pins"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.clear_preview_visual_pins(cx);
                                        })),
                                )
                                .child(
                                    Button::new("ds-send-pins-btn")
                                        .primary()
                                        .xsmall()
                                        .disabled(self.is_executing)
                                        .child(self.tr("发送批注给 AI 修复", "Send Annotated UI to AI"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.send_preview_visual_comments_to_composer(cx);
                                        })),
                                ),
                        ),
                )
            })
            .when(!self.dev_server_notice.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(self.dev_server_notice.clone()),
                )
            })
            .child(
                div()
                    .id("ds-logs-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(px(11.))
                    .v_flex()
                    .gap(px(2.))
                    .children(snap.logs.into_iter().rev().take(80).rev().map(|line| {
                        div().text_color(rgba(colors.foreground_subtle)).child(line)
                    })),
            )
            .into_any_element()
    }

    fn worktrees_panel(&self, colors: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("worktrees-panel-scroll")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .gap_3()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(self.ui_text(13.))
                            .font_semibold()
                            .child(self.tr("Git Worktree 控制台", "Git Worktrees")),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(4.))
                            .child(
                                Button::new("wt-create-local-btn")
                                    .primary()
                                    .xsmall()
                                    .disabled(self.is_executing || self.worktree_loading)
                                    .child(self.tr("带本地改动新建", "New w/ Local Diff"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.create_worktree_with_local_changes_action(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("wt-setup-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.wt_setup_editor_open)
                                    .child(self.tr("Setup 脚本", "Setup Script"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_wt_setup_editor(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("wt-prune-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.worktree_loading)
                                    .child(self.tr("清理已合并", "Prune Merged"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.prune_merged_worktrees_action(cx);
                                    })),
                            )
                            .child(
                                Button::new("wt-prune-stale-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.worktree_loading)
                                    .child(self.tr("清理陈旧(7d)", "Prune Stale"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.prune_stale_worktrees_action(cx);
                                    })),
                            )
                            .child(
                                Button::new("wt-refresh-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.worktree_loading)
                                    .child(self.tr("刷新", "Refresh"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_worktrees_panel(cx);
                                    })),
                            ),
                    ),
            )
            .when_some(self.detected_devcontainer.clone(), |col, spec| {
                let dc_name = spec.name.clone().unwrap_or_else(|| "DevContainer".into());
                let dc_src = spec
                    .image
                    .clone()
                    .or_else(|| spec.dockerfile.clone())
                    .unwrap_or_else(|| "devcontainer.json".into());
                let dc_busy = self.devcontainer_busy;
                let attached = self.preferences.direct_remote.enabled
                    && self.preferences.direct_remote.mode == pi_agent_core::DirectRemoteMode::DockerExec;
                col.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if attached {
                            rgb(colors.link)
                        } else {
                            rgba(colors.card_border)
                        })
                        .bg(rgba(colors.card_user_bg))
                        .v_flex()
                        .gap(px(4.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_medium()
                                        .child(format!("DevContainer: {dc_name} ({dc_src})")),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .child(
                                            Button::new("wt-dc-start")
                                                .primary()
                                                .xsmall()
                                                .disabled(dc_busy)
                                                .child(if attached {
                                                    self.tr("重新挂载", "Re-attach")
                                                } else {
                                                    self.tr("启动容器环境", "Start & Attach")
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.start_devcontainer_action(window, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("wt-dc-stop")
                                                .ghost()
                                                .xsmall()
                                                .disabled(dc_busy)
                                                .child(self.tr("停止", "Stop"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.stop_devcontainer_action(cx);
                                                })),
                                        ),
                                ),
                        ),
                )
            })
            .when(self.wt_setup_editor_open, |col| {
                col.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgb(colors.card_bg))
                        .v_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_semibold()
                                .child(".codex/worktree-setup.sh"),
                        )
                        .child(
                            div()
                                .h(px(120.))
                                .w_full()
                                .child(Textarea::new(&self.wt_setup_script_input).h_full()),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgba(colors.foreground_subtle))
                                        .child(self.wt_setup_notice.clone()),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .child(
                                            Button::new("wt-setup-save-btn")
                                                .outline()
                                                .xsmall()
                                                .child(self.tr("保存", "Save"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.save_wt_setup_script(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("wt-setup-test-btn")
                                                .primary()
                                                .xsmall()
                                                .child(self.tr("测试运行", "Test Run"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.test_run_wt_setup_script(cx);
                                                })),
                                        ),
                                ),
                        ),
                )
            })
            .when(!self.worktree_notice.is_empty(), |col| {
                col.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .bg(rgba(colors.card_user_bg))
                        .text_size(px(11.))
                        .child(self.worktree_notice.clone()),
                )
            })
            .children(self.worktree_entries.iter().enumerate().map(|(idx, entry)| {
                let path = entry.path.clone();
                let path_rm = entry.path.clone();
                let path_ide = entry.path.clone();
                let branch = entry.branch.clone();
                let size_mb = (entry.disk_bytes as f64) / (1024.0 * 1024.0);
                let health = self.worktree_health.iter().find(|h| h.path == entry.path).cloned();
                let sync_badge = health.as_ref().and_then(|h| {
                    if entry.is_main {
                        None
                    } else if h.ahead_of_base > 0 || h.behind_base > 0 {
                        Some(format!("+{} / -{}", h.ahead_of_base, h.behind_base))
                    } else {
                        Some("synced".to_string())
                    }
                });
                let stale_badge = health.as_ref().and_then(|h| {
                    h.is_stale.then(|| match h.last_commit_age_days {
                        Some(d) => format!("stale ({d}d)"),
                        None => "stale".to_string(),
                    })
                });
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_semibold()
                                    .child(if entry.is_main {
                                        format!("Main ({})", entry.branch)
                                    } else {
                                        entry.branch.clone()
                                    }),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .when_some(sync_badge, |row, lbl| {
                                        row.child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(6.))
                                                .bg(rgba(colors.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgba(colors.foreground_subtle))
                                                .child(lbl),
                                        )
                                    })
                                    .when_some(stale_badge, |row, lbl| {
                                        row.child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(6.))
                                                .bg(rgba(colors.destructive_surface))
                                                .text_size(px(10.))
                                                .text_color(rgb(colors.workflow_error))
                                                .child(lbl),
                                        )
                                    })
                                    .when(entry.merged_into_base, |row| {
                                        row.child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(6.))
                                                .bg(rgba(colors.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgb(colors.accent_green))
                                                .child(self.tr("已合并", "Merged")),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgba(colors.foreground_subtle))
                            .truncate()
                            .child(format!(
                                "{} · dirty: {} · {:.1} MB",
                                entry.path.display(),
                                entry.dirty_files,
                                size_mb
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(4.))
                            .child(
                                Button::new(format!("wt-term-{idx}"))
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("开终端", "Shell"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.pty_manager.show_agent_logs = false;
                                        let _ = this.pty_manager.open_tab(&path);
                                        this.terminal_visible = true;
                                        this.start_pty_poller(cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(format!("wt-finder-{idx}"))
                                    .ghost()
                                    .xsmall()
                                    .child("IDE / Finder")
                                    .on_click(move |_, _, _| {
                                        if let Some(target) =
                                            crate::open_external::detect_available_targets().into_iter().next()
                                        {
                                            let _ = crate::open_external::open_workspace_in(
                                                target,
                                                &path_ide,
                                            );
                                        }
                                    }),
                            )
                            .when(!entry.is_main, |row| {
                                let base_ref = if self.review.active_branch.trim().is_empty() {
                                    "main".to_string()
                                } else {
                                    self.review.active_branch.clone()
                                };
                                let p_sync = path_rm.clone();
                                let b_sync = base_ref.clone();
                                let p_rebase = path_rm.clone();
                                let b_rebase = base_ref.clone();
                                let p_apply = path_rm.clone();
                                let br_apply = branch.clone();
                                let b_apply = base_ref.clone();
                                let p_squash = path_rm.clone();
                                let br_squash = branch.clone();
                                let b_squash = base_ref;
                                row.child(
                                    Button::new(format!("wt-sync-{idx}"))
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.worktree_loading)
                                        .child(self.tr("同步主干", "Sync Base"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.sync_worktree_from_base_action(
                                                p_sync.clone(),
                                                b_sync.clone(),
                                                false,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(format!("wt-rebase-{idx}"))
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.worktree_loading)
                                        .child("Rebase")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.rebase_worktree_panel_entry(
                                                p_rebase.clone(),
                                                b_rebase.clone(),
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(format!("wt-apply-{idx}"))
                                        .ghost()
                                        .xsmall()
                                        .child("Apply")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.merge_worktree_panel_entry(
                                                p_apply.clone(),
                                                br_apply.clone(),
                                                b_apply.clone(),
                                                pi_agent_core::worktree::WorktreeMergeStrategy::ApplyPatch,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(format!("wt-squash-{idx}"))
                                        .ghost()
                                        .xsmall()
                                        .child("Squash")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.merge_worktree_panel_entry(
                                                p_squash.clone(),
                                                br_squash.clone(),
                                                b_squash.clone(),
                                                pi_agent_core::worktree::WorktreeMergeStrategy::SquashCommit,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(format!("wt-rm-{idx}"))
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("删除", "Remove"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.remove_worktree_panel_entry(
                                                path_rm.clone(),
                                                branch.clone(),
                                                cx,
                                            );
                                        })),
                                )
                            }),
                    )
            }))
            .into_any_element()
    }

    fn checkpoints_panel(&self, colors: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let mut rewinds: Vec<_> = self
            .task_states
            .get(&self.session.id)
            .map(|s| s.rewind_records.values().cloned().collect())
            .unwrap_or_default();
        rewinds.sort_by(|a, b| a.turn_id.cmp(&b.turn_id));

        div()
            .id("checkpoints-panel-scroll")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .gap_3()
            .child(
                div()
                    .text_size(self.ui_text(13.))
                    .font_semibold()
                    .child(self.tr("按文件粒度 Checkpoint 时间线", "Per-File Checkpoints")),
            )
            .when(rewinds.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(self.tr("当前会话暂无文件修改快照", "No file checkpoints captured in this session yet")),
                )
            })
            .children(rewinds.into_iter().rev().map(|rec| {
                let turn_id = rec.turn_id.clone();
                let turn_for_whole = rec.turn_id.clone();
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_medium()
                                    .child(format!(
                                        "Turn {} ({} file(s)){}",
                                        rec.turn_id.chars().take(8).collect::<String>(),
                                        rec.files.len(),
                                        if rec.rewound { " · rewound" } else { "" }
                                    )),
                            )
                            .when(!rec.rewound, |row| {
                                row.child(
                                    Button::new(format!("cp-all-{}", turn_for_whole))
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("回滚整轮", "Rewind Turn"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.rewind_turn_files(&turn_for_whole, cx);
                                        })),
                                )
                            }),
                    )
                    .children(rec.files.into_iter().map(|file| {
                        let f_prev = file.path.clone();
                        let t_prev = turn_id.clone();
                        let f_rw = file.path.clone();
                        let t_rw = turn_id.clone();
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(4.))
                            .child(
                                Button::new(format!("cp-prev-{turn_id}-{}", file.path))
                                    .ghost()
                                    .xsmall()
                                    .flex_1()
                                    .justify_start()
                                    .child(div().truncate().text_size(px(11.)).child(file.path))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.preview_checkpoint_file(
                                            t_prev.clone(),
                                            f_prev.clone(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new(format!("cp-restore-{turn_id}-{}", f_rw))
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("还原此文件", "Restore File"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.rewind_checkpoint_single_file_action(
                                            t_rw.clone(),
                                            f_rw.clone(),
                                            cx,
                                        );
                                    })),
                            )
                    }))
            }))
            .when(!self.checkpoint_diff_preview.is_empty(), |col| {
                col.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgb(colors.root_bg))
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(px(11.))
                        .child(gpui_kit::base::SelectableText::new(
                            "checkpoint-diff-preview",
                            self.checkpoint_diff_preview.clone(),
                        )),
                )
            })
            .into_any_element()
    }

    fn review_status_surface(
        &self,
        colors: &ThemeColors,
        message: impl Into<SharedString>,
        error: bool,
    ) -> Div {
        div()
            .rounded(px(8.))
            .border_1()
            .border_color(rgba(if error {
                colors.destructive_border
            } else {
                colors.card_border
            }))
            .bg(if error {
                rgba(colors.destructive_surface)
            } else {
                rgb(colors.card_bg)
            })
            .p_3()
            .text_size(px(13.))
            .text_color(if error {
                rgb(colors.workflow_error)
            } else {
                rgba(colors.foreground_subtle)
            })
            .child(message.into())
    }

    fn review_all_files_body(
        &self,
        files: &[String],
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> AnyElement {
        let dark = Theme::global(cx).is_dark();
        let query = self.review_search.read(cx).value().trim().to_lowercase();
        let visible_files: Vec<String> = files
            .iter()
            .filter(|f| query.is_empty() || f.to_lowercase().contains(&query))
            .take(30)
            .cloned()
            .collect();
        div()
            .id("review-all-files-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_2()
            .v_flex()
            .gap_2()
            .children(visible_files.into_iter().map(|path| {
                let collapsed = self.review_collapsed_files.contains(&path);
                let toggle_path = path.clone();
                let hunks = self.review_all_diffs.get(&path).cloned().unwrap_or_default();
                div()
                    .v_flex()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .overflow_hidden()
                    .child(
                        Button::new(format!("rev-all-toggle-{path}"))
                            .ghost()
                            .small()
                            .w_full()
                            .justify_start()
                            .px_2()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .w_full()
                                    .child(div().text_size(px(12.)).font_medium().truncate().child(path.clone()))
                                    .child(div().text_size(px(11.)).text_color(rgba(colors.foreground_subtle)).child(if collapsed { "▸" } else { "▾" })),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_review_file_collapsed(&toggle_path, cx);
                            })),
                    )
                    .when(!collapsed, |card| {
                        if hunks.is_empty() {
                            card.child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .text_size(px(11.))
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(self.tr("（无文本 hunk 或加载中）", "(No diff hunks / loading)")),
                            )
                        } else {
                            card.children(hunks.into_iter().map(|hunk| {
                                div()
                                    .v_flex()
                                    .border_t_1()
                                    .border_color(rgba(colors.card_border))
                                    .child(
                                        div()
                                            .px_2()
                                            .py(px(2.))
                                            .bg(rgba(colors.card_user_bg))
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(11.))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .child(hunk.header),
                                    )
                                    .children(hunk.lines.into_iter().take(80).map(|line| {
                                        let (bg, prefix) = match line.kind {
                                            review::DiffLineKind::Added => (rgba(0x16a34a20), "+"),
                                            review::DiffLineKind::Removed => (rgba(0xe0313120), "-"),
                                            review::DiffLineKind::Context => (rgba(0x00000000), " "),
                                        };
                                        let col = if dark { rgb(0xe5e9f0) } else { rgb(0x1e293b) };
                                        div()
                                            .px_2()
                                            .bg(bg)
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(11.))
                                            .text_color(col)
                                            .child(format!("{prefix}{}", line.text))
                                    }))
                            }))
                        }
                    })
            }))
            .into_any_element()
    }

    fn review_diff_body(&self, colors: &ThemeColors, cx: &Context<Self>) -> AnyElement {
        let selected_file = self.review.selected.clone().unwrap_or_default();
        let is_untracked = self.review.mode == review::ReviewMode::Untracked;
        let dark = Theme::global(cx).is_dark();
        let split_view = self.review.layout == review::DiffViewLayout::Split;
        let container = div().id("review-diff").flex_1().min_h_0().h_full().v_flex();

        if !selected_file.is_empty() && self.review.viewed_files.contains(&selected_file) {
            let unmark_file = selected_file.clone();
            return container
                .p_4()
                .v_flex()
                .items_center()
                .justify_center()
                .gap_3()
                .child(
                    div()
                        .text_size(self.ui_text(13.))
                        .font_semibold()
                        .text_color(rgba(colors.foreground_subtle))
                        .child(format!(
                            "✓ {} — {}",
                            selected_file,
                            self.tr("此文件已标记为已审阅（已自动折叠）", "File marked as viewed (collapsed)")
                        )),
                )
                .child(
                    Button::new("review-unmark-viewed-btn")
                        .secondary()
                        .xsmall()
                        .child(self.tr("取消已审阅并展开 Diff", "Unmark Viewed & Expand Diff"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.review.viewed_files.remove(&unmark_file);
                            this.notify_review(cx);
                        })),
                )
                .into_any_element();
        }

        if let Some(selected_path) = self.review.selected.as_deref() {
            if self.review_image_path.as_deref() == Some(selected_path)
                && (self.review_image_before.is_some() || self.review_image_after.is_some())
            {
            let before_card = self.review_image_before.clone().map(|img_handle| {
                div()
                    .flex_1()
                    .min_w_0()
                    .v_flex()
                    .gap(px(4.))
                    .p_2()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_semibold()
                            .text_color(rgb(colors.workflow_error))
                            .child("Before (HEAD)"),
                    )
                    .child(
                        gpui_kit::img(img_handle)
                            .max_h(px(220.))
                            .max_w_full()
                            .object_fit(gpui_kit::ObjectFit::Contain)
                            .rounded(px(4.)),
                    )
            });
            let after_card = self.review_image_after.clone().map(|img_handle| {
                div()
                    .flex_1()
                    .min_w_0()
                    .v_flex()
                    .gap(px(4.))
                    .p_2()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_semibold()
                            .text_color(rgb(colors.accent_green))
                            .child("After (Working)"),
                    )
                    .child(
                        gpui_kit::img(img_handle)
                            .max_h(px(220.))
                            .max_w_full()
                            .object_fit(gpui_kit::ObjectFit::Contain)
                            .rounded(px(4.)),
                    )
            });
            return container
                .p_3()
                .v_flex()
                .gap_3()
                .child(
                    div()
                        .h_flex()
                        .items_start()
                        .gap_3()
                        .children(before_card)
                        .children(after_card),
                )
                .into_any_element();
            }
        }

        let need_rebuild = {
            let cache = self.review_diff_cache.borrow();
            match cache.as_ref() {
                Some(c) => {
                    c.is_untracked != is_untracked
                        || c.dark != dark
                        || c.split_view != split_view
                        || c.text_primary != colors.text_primary
                        || c.accent_green != colors.accent_green
                        || c.workflow_error != colors.workflow_error
                        || c.selected_file != selected_file
                        || c.diff_version != self.review.diff_version
                        || c.diff_len != self.review.diff.len()
                }
                None => true,
            }
        };
        if need_rebuild {
            let parsed = if !is_untracked {
                review::parse_unified_diff(&self.review.diff)
            } else {
                Vec::new()
            };
            let hunks = parsed
                .into_iter()
                .map(|hunk| {
                    let rows = if split_view {
                        let split_rows = review::build_split_rows(&hunk);
                        let built = split_rows
                            .into_iter()
                            .map(|srow| {
                                let (word_left, word_right) = match (&srow.left, &srow.right) {
                                    (Some(l), Some(r))
                                        if l.kind == review::DiffLineKind::Removed
                                            && r.kind == review::DiffLineKind::Added =>
                                    {
                                        let (lw, rw) =
                                            review::compute_word_diff_pair(&l.text, &r.text);
                                        (Some(lw), Some(rw))
                                    }
                                    _ => (None, None),
                                };
                                let build_half = |line_opt: Option<review::DiffLine>,
                                                  word_opt: Option<Vec<review::DiffWordSpan>>| {
                                    line_opt.map(|line| {
                                        let line_num =
                                            line.new_line.or(line.old_line).unwrap_or(0);
                                        let (bg_rgba, word_bg_rgba, prefix) = match line.kind {
                                            review::DiffLineKind::Added => {
                                                (0x16a34a20, 0x16a34a48, "+")
                                            }
                                            review::DiffLineKind::Removed => {
                                                (0xe0313120, 0xe0313148, "-")
                                            }
                                            review::DiffLineKind::Context => {
                                                (0x00000000, 0x00000000, " ")
                                            }
                                        };
                                        let content = if let Some(wspans) = word_opt {
                                            word_spans_to_styled(wspans, word_bg_rgba)
                                        } else {
                                            syntax_line_to_styled(
                                                &selected_file,
                                                &line.text,
                                                dark,
                                            )
                                        };
                                        CachedSplitHalf {
                                            line_num,
                                            bg_rgba,
                                            prefix,
                                            content,
                                        }
                                    })
                                };
                                CachedSplitRow {
                                    left: build_half(srow.left, word_left),
                                    right: build_half(srow.right, word_right),
                                }
                            })
                            .collect();
                        CachedHunkRows::Split(built)
                    } else {
                        let mut paired_words: Vec<Option<Vec<review::DiffWordSpan>>> =
                            vec![None; hunk.lines.len()];
                        for idx in 0..hunk.lines.len().saturating_sub(1) {
                            if hunk.lines[idx].kind == review::DiffLineKind::Removed
                                && hunk.lines[idx + 1].kind == review::DiffLineKind::Added
                                && paired_words[idx].is_none()
                                && paired_words[idx + 1].is_none()
                            {
                                let (lw, rw) = review::compute_word_diff_pair(
                                    &hunk.lines[idx].text,
                                    &hunk.lines[idx + 1].text,
                                );
                                paired_words[idx] = Some(lw);
                                paired_words[idx + 1] = Some(rw);
                            }
                        }
                        let built = hunk
                            .lines
                            .into_iter()
                            .zip(paired_words)
                            .map(|(line, word_opt)| {
                                let line_num = line.new_line.or(line.old_line).unwrap_or(0);
                                let (bg_rgba, word_bg_rgba, prefix, prefix_color) =
                                    match line.kind {
                                        review::DiffLineKind::Added => (
                                            0x16a34a20,
                                            0x16a34a48,
                                            "+",
                                            colors.accent_green,
                                        ),
                                        review::DiffLineKind::Removed => (
                                            0xe0313120,
                                            0xe0313148,
                                            "-",
                                            colors.workflow_error,
                                        ),
                                        review::DiffLineKind::Context => (
                                            0x00000000,
                                            0x00000000,
                                            " ",
                                            colors.text_primary,
                                        ),
                                    };
                                let content = if let Some(wspans) = word_opt {
                                    word_spans_to_styled(wspans, word_bg_rgba)
                                } else {
                                    syntax_line_to_styled(&selected_file, &line.text, dark)
                                };
                                CachedUnifiedLine {
                                    line_num,
                                    bg_rgba,
                                    prefix,
                                    prefix_color,
                                    content,
                                }
                            })
                            .collect();
                        CachedHunkRows::Unified(built)
                    };
                    CachedDiffHunk {
                        header: hunk.header.into(),
                        rows,
                    }
                })
                .collect();
            let diff_hash = {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                self.review.diff.hash(&mut hasher);
                selected_file.hash(&mut hasher);
                split_view.hash(&mut hasher);
                dark.hash(&mut hasher);
                hasher.finish()
            };
            *self.review_diff_cache.borrow_mut() = Some(CachedReviewDiff {
                diff_version: self.review.diff_version,
                diff_len: self.review.diff.len(),
                diff_hash,
                selected_file: selected_file.clone(),
                is_untracked,
                dark,
                split_view,
                text_primary: colors.text_primary,
                accent_green: colors.accent_green,
                workflow_error: colors.workflow_error,
                hunks: std::sync::Arc::new(hunks),
            });
        }

        let cache_guard = self.review_diff_cache.borrow();
        let cached = cache_guard.as_ref().expect("review diff cache populated");
        if cached.hunks.is_empty() {
            return container
                .p_3()
                .overflow_y_scroll()
                .font_family(cx.theme().mono_font_family.clone())
                .text_size(self.ui_text(13.))
                .line_height(px(19.))
                .text_color(rgb(colors.text_primary))
                .child(gpui_kit::base::SelectableText::new(
                    "review-text",
                    self.review.diff.clone(),
                ))
                .into_any_element();
        }

        let hunks_arc = cached.hunks.clone();
        let diff_hash = cached.diff_hash;
        drop(cache_guard);

        let mut flat_rows: Vec<FlatReviewRow> = Vec::new();
        for (hunk_idx, hunk) in hunks_arc.iter().enumerate() {
            flat_rows.push(FlatReviewRow::HunkHeader { hunk_idx });
            match &hunk.rows {
                CachedHunkRows::Split(split_rows) => {
                    for row_idx in 0..split_rows.len() {
                        flat_rows.push(FlatReviewRow::SplitRow { hunk_idx, row_idx });
                    }
                }
                CachedHunkRows::Unified(lines) => {
                    for (line_idx, line) in lines.iter().enumerate() {
                        let line_num = line.line_num;
                        flat_rows.push(FlatReviewRow::UnifiedLine { hunk_idx, line_idx });
                        for comment in self
                            .review
                            .comments
                            .iter()
                            .filter(|c| c.file_path == selected_file && c.line_number == line_num)
                        {
                            flat_rows.push(FlatReviewRow::Comment {
                                comment: comment.clone(),
                            });
                        }
                        if self.review_comment_target.as_ref()
                            == Some(&(selected_file.clone(), line_num))
                        {
                            flat_rows.push(FlatReviewRow::CommentComposer {
                                hunk_idx,
                                line_idx,
                            });
                        }
                    }
                }
            }
        }

        let list_sig = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            diff_hash.hash(&mut hasher);
            flat_rows.len().hash(&mut hasher);
            self.review.comments.len().hash(&mut hasher);
            self.review_comment_target.hash(&mut hasher);
            hasher.finish()
        };
        if self.review_diff_list_sig.get() != list_sig {
            self.review_diff_list_sig.set(list_sig);
            self.review_diff_list
                .reset_with_uniform_height(flat_rows.len(), px(20.));
        }

        let flat_rows = std::sync::Arc::new(flat_rows);
        let app_entity = cx.entity();
        let colors_copy = *colors;
        let mode = self.review.mode;
        let busy = self.review_action_busy;
        let mono_font = cx.theme().mono_font_family.clone();
        let highlight_line = self.review_highlight_line.clone();
        let comment_input = self.review_comment_input.clone();
        let stage_lbl: SharedString = self.tr("暂存块", "Stage").into();
        let discard_lbl: SharedString = self.tr("丢弃", "Discard").into();
        let unstage_lbl: SharedString = self.tr("取消暂存", "Unstage").into();
        let add_comment_tip: SharedString = self.tr("添加行内评论", "Add inline comment").into();
        let del_comment_tip: SharedString = self.tr("删除评论", "Delete comment").into();
        let add_lbl: SharedString = self.tr("添加", "Add").into();
        let cancel_lbl: SharedString = self.tr("取消", "Cancel").into();
        let selected_file_clone = selected_file.clone();
        let active_hunk_idx = self.review.active_hunk_index;

        let virtual_list = gpui::list(self.review_diff_list.clone(), move |ix, _window, _cx| {
            let row = &flat_rows[ix];
            match row {
                FlatReviewRow::HunkHeader { hunk_idx } => {
                    let hidx = *hunk_idx;
                    let header_text = hunks_arc[hidx].header.clone();
                    let is_active_hunk = hidx == active_hunk_idx;
                    let app_stage = app_entity.clone();
                    let app_discard = app_entity.clone();
                    let app_unstage = app_entity.clone();
                    div()
                        .w_full()
                        .pt(if hidx == 0 { px(0.) } else { px(8.) })
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .px(px(8.))
                                .py(px(4.))
                                .rounded_t(px(6.))
                                .bg(if is_active_hunk {
                                    rgba(0x3b82f624)
                                } else {
                                    rgba(colors_copy.card_user_bg)
                                })
                                .border_1()
                                .border_color(if is_active_hunk {
                                    rgba(0x3b82f6aa)
                                } else {
                                    rgba(colors_copy.card_border)
                                })
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(mono_font.clone())
                                        .text_size(px(11.))
                                        .text_color(rgba(colors_copy.foreground_subtle))
                                        .child(header_text),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .flex_shrink_0()
                                        .when(mode == review::ReviewMode::Unstaged, |row| {
                                            let app_s = app_stage.clone();
                                            let app_d = app_discard.clone();
                                            let s_lbl = stage_lbl.clone();
                                            let d_lbl = discard_lbl.clone();
                                            row.child(
                                                Button::new(format!("hunk-stage-{hidx}"))
                                                    .ghost()
                                                    .small()
                                                    .h(px(20.))
                                                    .px(px(6.))
                                                    .disabled(busy)
                                                    .child(s_lbl)
                                                    .on_click(move |_, _, cx| {
                                                        let _ = app_s.update(cx, |this, cx| {
                                                            this.apply_review_hunk(
                                                                hidx, true, false, cx,
                                                            );
                                                        });
                                                    }),
                                            )
                                            .child(
                                                Button::new(format!("hunk-discard-{hidx}"))
                                                    .ghost()
                                                    .small()
                                                    .h(px(20.))
                                                    .px(px(6.))
                                                    .disabled(busy)
                                                    .child(d_lbl)
                                                    .on_click(move |_, _, cx| {
                                                        let _ = app_d.update(cx, |this, cx| {
                                                            this.apply_review_hunk(
                                                                hidx, false, true, cx,
                                                            );
                                                        });
                                                    }),
                                            )
                                        })
                                        .when(mode == review::ReviewMode::Staged, |row| {
                                            let app_u = app_unstage.clone();
                                            let u_lbl = unstage_lbl.clone();
                                            row.child(
                                                Button::new(format!("hunk-unstage-{hidx}"))
                                                    .ghost()
                                                    .small()
                                                    .h(px(20.))
                                                    .px(px(6.))
                                                    .disabled(busy)
                                                    .child(u_lbl)
                                                    .on_click(move |_, _, cx| {
                                                        let _ = app_u.update(cx, |this, cx| {
                                                            this.apply_review_hunk(
                                                                hidx, true, true, cx,
                                                            );
                                                        });
                                                    }),
                                            )
                                        }),
                                ),
                        )
                        .into_any_element()
                }
                FlatReviewRow::SplitRow { hunk_idx, row_idx } => {
                    let hidx = *hunk_idx;
                    let ridx = *row_idx;
                    let CachedHunkRows::Split(split_rows) = &hunks_arc[hidx].rows else {
                        return div().into_any_element();
                    };
                    let srow = &split_rows[ridx];
                    let render_half = |half_opt: Option<&CachedSplitHalf>, side_id: &str| {
                        let Some(half) = half_opt else {
                            return div()
                                .flex_1()
                                .min_w_0()
                                .px(px(6.))
                                .py(px(1.))
                                .bg(rgba(0x00000008))
                                .into_any_element();
                        };
                        div()
                            .id(format!("split-{hidx}-{ridx}-{side_id}"))
                            .h_flex()
                            .flex_1()
                            .min_w_0()
                            .px(px(4.))
                            .py(px(1.))
                            .bg(rgba(half.bg_rgba))
                            .font_family(mono_font.clone())
                            .text_size(px(11.))
                            .line_height(px(17.))
                            .child(
                                div()
                                    .w(px(28.))
                                    .flex_shrink_0()
                                    .text_color(rgba(colors_copy.foreground_subtlest))
                                    .child(format!("{:>3}", half.line_num)),
                            )
                            .child(div().w(px(10.)).flex_shrink_0().child(half.prefix))
                            .child(render_cached_styled_line(
                                &half.content,
                                colors_copy.text_primary,
                                false,
                            ))
                            .into_any_element()
                    };
                    div()
                        .h_flex()
                        .w_full()
                        .border_x_1()
                        .border_b_1()
                        .border_color(rgba(colors_copy.card_border))
                        .child(render_half(srow.left.as_ref(), "L"))
                        .child(div().w(px(1.)).bg(rgba(colors_copy.card_border)))
                        .child(render_half(srow.right.as_ref(), "R"))
                        .into_any_element()
                }
                FlatReviewRow::UnifiedLine { hunk_idx, line_idx } => {
                    let hidx = *hunk_idx;
                    let lidx = *line_idx;
                    let CachedHunkRows::Unified(lines) = &hunks_arc[hidx].rows else {
                        return div().into_any_element();
                    };
                    let line = &lines[lidx];
                    let line_num = line.line_num;
                    let comment_file = selected_file_clone.clone();
                    let is_highlighted = highlight_line
                        .as_ref()
                        .is_some_and(|(f, l)| f == &selected_file_clone && *l == line_num);
                    let is_changed_line = line.prefix == "+" || line.prefix == "-";
                    let line_can_stage =
                        is_changed_line && !is_untracked && mode == review::ReviewMode::Unstaged;
                    let line_can_unstage =
                        is_changed_line && !is_untracked && mode == review::ReviewMode::Staged;
                    let app_comment = app_entity.clone();
                    let app_line_stage = app_entity.clone();
                    let app_line_discard = app_entity.clone();
                    div()
                        .id(format!("diff-line-{hidx}-{lidx}"))
                        .h_flex()
                        .items_start()
                        .w_full()
                        .px(px(6.))
                        .py(px(1.))
                        .border_x_1()
                        .border_color(rgba(colors_copy.card_border))
                        .bg(if is_highlighted {
                            rgba(0xf59e0b38)
                        } else {
                            rgba(line.bg_rgba)
                        })
                        .when(is_highlighted, |row| {
                            row.border_l_2().border_color(rgb(0xf59e0b))
                        })
                        .font_family(mono_font.clone())
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .child(
                            Button::new(format!("diff-comment-btn-{hidx}-{lidx}"))
                                .ghost()
                                .small()
                                .w(px(34.))
                                .h(px(18.))
                                .p_0()
                                .flex_shrink_0()
                                .tooltip(add_comment_tip.clone())
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(colors_copy.foreground_subtlest))
                                        .child(format!("{line_num:>3}")),
                                )
                                .on_click(move |_, window, cx| {
                                    let _ = app_comment.update(cx, |this, cx| {
                                        this.open_review_comment_composer(
                                            comment_file.clone(),
                                            line_num,
                                            window,
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .when(line_can_stage, |row| {
                            let app_s = app_line_stage.clone();
                            let app_d = app_line_discard.clone();
                            row.child(
                                Button::new(format!("line-stage-{hidx}-{lidx}"))
                                    .ghost()
                                    .xsmall()
                                    .w(px(16.))
                                    .h(px(18.))
                                    .p_0()
                                    .disabled(busy)
                                    .tooltip("Stage line")
                                    .child("+")
                                    .on_click(move |_, _, cx| {
                                        let _ = app_s.update(cx, |this, cx| {
                                            this.apply_review_diff_line(hidx, lidx, true, false, cx);
                                        });
                                    }),
                            )
                            .child(
                                Button::new(format!("line-discard-{hidx}-{lidx}"))
                                    .ghost()
                                    .xsmall()
                                    .w(px(16.))
                                    .h(px(18.))
                                    .p_0()
                                    .disabled(busy)
                                    .tooltip("Discard line")
                                    .child("↩")
                                    .on_click(move |_, _, cx| {
                                        let _ = app_d.update(cx, |this, cx| {
                                            this.apply_review_diff_line(hidx, lidx, false, true, cx);
                                        });
                                    }),
                            )
                        })
                        .when(line_can_unstage, |row| {
                            let app_u = app_line_stage.clone();
                            row.child(
                                Button::new(format!("line-unstage-{hidx}-{lidx}"))
                                    .ghost()
                                    .xsmall()
                                    .w(px(16.))
                                    .h(px(18.))
                                    .p_0()
                                    .disabled(busy)
                                    .tooltip("Unstage line")
                                    .child("-")
                                    .on_click(move |_, _, cx| {
                                        let _ = app_u.update(cx, |this, cx| {
                                            this.apply_review_diff_line(hidx, lidx, true, true, cx);
                                        });
                                    }),
                            )
                        })
                        .child(
                            div()
                                .w(px(14.))
                                .flex_shrink_0()
                                .text_color(rgb(line.prefix_color))
                                .child(line.prefix),
                        )
                        .child(render_cached_styled_line(
                            &line.content,
                            colors_copy.text_primary,
                            true,
                        ))
                        .into_any_element()
                }
                FlatReviewRow::Comment { comment } => {
                    let remove_id = comment.id.clone();
                    let body = comment.body.clone();
                    let cid = comment.id.clone();
                    let app_del = app_entity.clone();
                    div()
                        .w_full()
                        .border_x_1()
                        .border_color(rgba(colors_copy.card_border))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .mx(px(8.))
                                .my(px(2.))
                                .px(px(8.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(rgb(colors_copy.link))
                                .bg(rgb(colors_copy.card_bg))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(12.))
                                        .text_color(rgb(colors_copy.text_primary))
                                        .child(body),
                                )
                                .child(
                                    icon_button(
                                        format!("rm-comment-{cid}"),
                                        del_comment_tip.clone(),
                                        Glyph::X,
                                    )
                                    .on_click(move |_, _, cx| {
                                        let _ = app_del.update(cx, |this, cx| {
                                            this.remove_review_comment(&remove_id, cx);
                                        });
                                    }),
                                ),
                        )
                        .into_any_element()
                }
                FlatReviewRow::CommentComposer {
                    hunk_idx,
                    line_idx,
                } => {
                    let hidx = *hunk_idx;
                    let lidx = *line_idx;
                    let app_save = app_entity.clone();
                    let app_cancel = app_entity.clone();
                    div()
                        .w_full()
                        .border_x_1()
                        .border_color(rgba(colors_copy.card_border))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .mx(px(8.))
                                .my(px(4.))
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(&comment_input).h(px(28.))),
                                )
                                .child(
                                    Button::new(format!("save-comment-{hidx}-{lidx}"))
                                        .primary()
                                        .small()
                                        .child(add_lbl.clone())
                                        .on_click(move |_, window, cx| {
                                            let _ = app_save.update(cx, |this, cx| {
                                                this.submit_review_comment(window, cx);
                                            });
                                        }),
                                )
                                .child(
                                    Button::new(format!("cancel-comment-{hidx}-{lidx}"))
                                        .ghost()
                                        .small()
                                        .child(cancel_lbl.clone())
                                        .on_click(move |_, _, cx| {
                                            let _ = app_cancel.update(cx, |this, cx| {
                                                this.review_comment_target = None;
                                                cx.notify();
                                            });
                                        }),
                                ),
                        )
                        .into_any_element()
                }
            }
        })
        .flex_1()
        .min_h_0()
        .h_full()
        .w_full()
        .p_2();

        container.child(virtual_list).into_any_element()
    }

    pub fn terminal_drawer(
        &self,
        colors: &ThemeColors,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dark = Theme::global(cx).is_dark();
        let show_logs = self.pty_manager.show_agent_logs;
        let outputs: Vec<&pi_agent_core::ToolResult> = self
            .session
            .messages
            .iter()
            .filter_map(|message| message.tool_result.as_ref())
            .filter(|tool| tool.name == "bash")
            .collect();
        let state = command_drawer_state(!outputs.is_empty(), self.is_executing);
        let close = icon_button("terminal-close", self.tr("关闭", "Close"), Glyph::X)
            .on_click(cx.listener(|this, _, _, cx| this.toggle_terminal(cx)));

        let body = if show_logs {
            match state {
                CommandDrawerState::Empty | CommandDrawerState::Running if outputs.is_empty() => {
                    self.terminal_status_surface(
                        colors,
                        if state == CommandDrawerState::Running {
                            self.tr("正在运行命令…", "Running command…")
                        } else {
                            self.tr(
                                "尚无 Agent bash 日志。",
                                "No Agent bash tool logs yet.",
                            )
                        },
                    )
                }
                _ => {
                    let output_scroll = self.terminal_output_scroll.clone();
                    div()
                        .id("terminal-output")
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_2()
                        .overflow_y_scroll()
                        .track_scroll(&self.terminal_output_scroll)
                        .on_scroll(move |event: &gpui::ScrollEvent, window, cx| {
                            let delta_y = event.delta.pixel_delta(window.line_height()).y / px(1.);
                            let offset = -output_scroll.offset().y / px(1.);
                            let maximum = output_scroll.max_offset().y / px(1.);
                            if crate::transcript_scroll::nested_wheel_captures(
                                delta_y, offset, maximum,
                            ) {
                                cx.stop_propagation();
                            }
                        })
                        .children(outputs.into_iter().map(|tool| {
                            let border = if tool.is_error {
                                colors.destructive_border
                            } else {
                                colors.settings_border
                            };
                            let text_color = if tool.is_error {
                                rgb(colors.workflow_error)
                            } else {
                                rgba(colors.foreground_subtle)
                            };
                            let background = if tool.is_error {
                                rgba(colors.destructive_surface)
                            } else {
                                rgb(colors.root_bg)
                            };
                            div()
                                .flex_shrink_0()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgba(border))
                                .bg(background)
                                .p_2()
                                .child(
                                    div()
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(px(14.))
                                        .line_height(px(20.))
                                        .text_color(text_color)
                                        .child(gpui_kit::base::SelectableText::new(
                                            format!("terminal-{}", tool.tool_call_id),
                                            tool.output.clone(),
                                        )),
                                )
                        }))
                        .into_any_element()
                }
            }
        } else if let Some(tab) = self.pty_manager.active_tab() {
            let approx_rows = ((height / px(18.)).floor() as u16).max(8);
            let _ = tab.resize(approx_rows, 110);
            let term_query = self.terminal_search_input.read(cx).value().trim().to_lowercase();
            let lines = tab.snapshot_styled_lines_cached(dark);
            let matched_indices: Option<std::sync::Arc<Vec<usize>>> = if term_query.is_empty() {
                None
            } else {
                Some(std::sync::Arc::new(
                    lines
                        .iter()
                        .enumerate()
                        .filter_map(|(i, l)| l.plain_lower.contains(&term_query).then_some(i))
                        .collect(),
                ))
            };
            let visible_count = matched_indices.as_ref().map_or(lines.len(), |v| v.len());
            let tab_hash = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                tab.id.hash(&mut h);
                h.finish()
            };
            let ver = tab.output_version();
            if term_query.is_empty() && self.terminal_last_ver.get() != (tab_hash, ver) {
                self.terminal_last_ver.set((tab_hash, ver));
                self.terminal_pty_scroll.scroll_to_bottom();
            }
            let split_tab = self
                .terminal_split_tab_id
                .as_deref()
                .filter(|id| *id != tab.id)
                .and_then(|id| self.pty_manager.tabs.iter().find(|t| t.id == id));
            let focus_handle = self.terminal_pty_focus.clone();
            let app_entity = cx.entity();
            let mono_font = cx.theme().mono_font_family.clone();
            let card_border = colors.card_border;
            let root_bg = colors.root_bg;
            let text_primary = colors.text_primary;
            let render_pty_box = |pane_id: &'static str,
                                  pane_lines: std::sync::Arc<Vec<crate::pty_terminal::CachedPtyLine>>,
                                  indices: Option<std::sync::Arc<Vec<usize>>>,
                                  scroll_handle: &gpui::UniformListScrollHandle| {
                let count = indices.as_ref().map_or(pane_lines.len(), |v| v.len());
                let app_list = app_entity.clone();
                gpui::uniform_list(pane_id, count, move |range, _window, _cx| {
                    range
                        .map(|pos| {
                            let lidx = indices.as_ref().map_or(pos, |idxs| idxs[pos]);
                            let line = &pane_lines[lidx];
                            let app_jump = app_list.clone();
                            div()
                                .h(px(18.))
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_color(rgb(text_primary))
                                        .child(
                                            gpui::StyledText::new(line.text.clone())
                                                .with_highlights(line.highlights.iter().cloned()),
                                        ),
                                )
                                .when_some(line.file_ref.clone(), |row, (fpath, fline)| {
                                    row.child(
                                        Button::new(format!("{pane_id}-jump-{lidx}"))
                                            .ghost()
                                            .xsmall()
                                            .child(format!("↗ :{fline}"))
                                            .on_click(move |_, _, cx| {
                                                let _ = app_jump.update(cx, |this, cx| {
                                                    this.open_file_preview_at_line(
                                                        fpath.clone(),
                                                        fline,
                                                        cx,
                                                    );
                                                });
                                            }),
                                    )
                                })
                                .into_any_element()
                        })
                        .collect::<Vec<_>>()
                })
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .rounded(px(8.))
                .border_1()
                .border_color(rgba(card_border))
                .bg(rgb(root_bg))
                .p_2()
                .font_family(mono_font.clone())
                .text_size(px(13.))
                .line_height(px(18.))
                .track_scroll(scroll_handle)
            };
            if visible_count == 0 && split_tab.is_none() && !tab.has_output() {
                self.terminal_status_surface(
                    colors,
                    format!(
                        "{} ({})",
                        self.tr("交互式 PTY 终端已就绪，在下方输入或点击终端直接按键", "Interactive PTY ready — type below or click terminal to send keys"),
                        tab.cwd.display()
                    ),
                )
            } else {
                let split_el = split_tab.map(|st| {
                    let _ = st.resize(approx_rows, 80);
                    let shash = {
                        use std::hash::{Hash, Hasher};
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        st.id.hash(&mut h);
                        h.finish()
                    };
                    let sver = st.output_version();
                    if self.terminal_split_last_ver.get() != (shash, sver) {
                        self.terminal_split_last_ver.set((shash, sver));
                        self.terminal_split_scroll.scroll_to_bottom();
                    }
                    let slines = st.snapshot_styled_lines_cached(dark);
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .h_full()
                        .v_flex()
                        .child(render_pty_box(
                            "terminal-pty-split-output",
                            slines,
                            None,
                            &self.terminal_split_scroll,
                        ))
                });
                let primary_el = div()
                    .id("terminal-pty-wrap")
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .h_full()
                    .v_flex()
                    .track_focus(&self.terminal_pty_focus)
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |_, _, window, cx| {
                            window.focus(&focus_handle, cx);
                        }),
                    )
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        this.handle_terminal_pty_key_down(event, cx);
                        cx.stop_propagation();
                    }))
                    .child(render_pty_box(
                        "terminal-pty-output",
                        lines,
                        matched_indices,
                        &self.terminal_pty_scroll,
                    ));
                div()
                    .h_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .child(primary_el)
                    .children(split_el)
                    .into_any_element()
            }
        } else {
            self.terminal_status_surface(
                colors,
                self.tr("点击 + 打开新终端会话", "Click + to open a new PTY tab"),
            )
        };

        let active_tab_id = self.pty_manager.active_tab_id.clone();
        div()
            .w_full()
            .h(height)
            .flex_shrink_0()
            .overflow_hidden()
            .p_3()
            .border_t_1()
            .border_color(rgba(colors.card_border))
            .bg(rgb(colors.card_bg))
            .v_flex()
            .gap_2()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(heading(self.tr("终端", "Terminal")))
                    .when(!show_logs, |hdr| {
                        hdr.children(self.pty_manager.tabs.iter().map(|t| {
                            let tid = t.id.clone();
                            let close_tid = t.id.clone();
                            let selected = active_tab_id.as_deref() == Some(t.id.as_str());
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(2.))
                                .child(
                                    Button::new(format!("pty-tab-{}", t.id))
                                        .ghost()
                                        .xsmall()
                                        .selected(selected)
                                        .child(t.title.clone())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.pty_manager.active_tab_id = Some(tid.clone());
                                            this.notify_terminal(cx);
                                        })),
                                )
                                .when(self.pty_manager.tabs.len() > 1, |row| {
                                    row.child(
                                        Button::new(format!("pty-close-{}", t.id))
                                            .ghost()
                                            .xsmall()
                                            .icon(Glyph::X)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.pty_manager.close_tab(&close_tid);
                                                this.notify_terminal(cx);
                                            })),
                                    )
                                })
                        }))
                        .child(
                            icon_button("pty-new-tab", self.tr("新建终端标签", "New terminal tab"), Glyph::Plus)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let cwd = this.active_workspace_dir();
                                    let _ = this.pty_manager.open_tab(&cwd);
                                    this.start_pty_poller(cx);
                                    this.notify_terminal(cx);
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .when(!show_logs, |hdr| {
                        hdr.child(div().w(px(130.)).child(Input::new(&self.terminal_search_input).h(px(24.))))
                            .child(
                                Button::new("pty-split-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.terminal_split_tab_id.is_some())
                                    .child(self.tr("分屏", "Split"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_terminal_split_tab(cx);
                                    })),
                            )
                            .child(
                                Button::new("pty-ask-ai-btn")
                                    .secondary()
                                    .xsmall()
                                    .disabled(self.is_executing)
                                    .child(self.tr("AI 修报错", "Ask AI to Fix"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ask_ai_to_fix_terminal_output(cx);
                                    })),
                            )
                            .child(
                                Button::new("pty-tab-key")
                                .ghost()
                                .xsmall()
                                .child("Tab")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(tab) = this.pty_manager.active_tab() {
                                        let _ = tab.send_tab();
                                    }
                                    this.notify_terminal(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-up-key")
                                .ghost()
                                .xsmall()
                                .child("↑")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(tab) = this.pty_manager.active_tab() {
                                        let _ = tab.send_up_arrow();
                                    }
                                    this.notify_terminal(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-down-key")
                                .ghost()
                                .xsmall()
                                .child("↓")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(tab) = this.pty_manager.active_tab() {
                                        let _ = tab.send_down_arrow();
                                    }
                                    this.notify_terminal(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-ctrl-c")
                                .ghost()
                                .xsmall()
                                .child("Ctrl+C")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(tab) = this.pty_manager.active_tab() {
                                        let _ = tab.send_ctrl_c();
                                    }
                                    this.notify_terminal(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-ctrl-d")
                                .ghost()
                                .xsmall()
                                .child("Ctrl+D")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(tab) = this.pty_manager.active_tab() {
                                        let _ = tab.send_ctrl_d();
                                    }
                                    this.notify_terminal(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-ctrl-l")
                                .ghost()
                                .xsmall()
                                .child("Ctrl+L")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(tab) = this.pty_manager.active_tab() {
                                        let _ = tab.send_ctrl_l();
                                    }
                                    this.notify_terminal(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-copy")
                                .ghost()
                                .xsmall()
                                .child(self.tr("复制", "Copy"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(tab) = this.pty_manager.active_tab() {
                                        let text = tab.tail_plain_text(200);
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                                    }
                                })),
                        )
                        .child(
                            Button::new("pty-clear")
                                .ghost()
                                .xsmall()
                                .child(self.tr("清空", "Clear"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(tab) = this.pty_manager.active_tab() {
                                        tab.clear();
                                    }
                                    this.notify_terminal(cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("terminal-mode-toggle")
                            .ghost()
                            .xsmall()
                            .selected(show_logs)
                            .child(if show_logs {
                                self.tr("切回 PTY", "Back to PTY")
                            } else {
                                self.tr("Agent 日志", "Agent Logs")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pty_manager.show_agent_logs =
                                    !this.pty_manager.show_agent_logs;
                                if !this.pty_manager.show_agent_logs {
                                    let cwd = this.active_workspace_dir();
                                    let _ = this.pty_manager.ensure_tab(&cwd);
                                    this.start_pty_poller(cx);
                                }
                                this.notify_terminal(cx);
                            })),
                    )
                    .child(close),
            )
            .child({
                let ws_key = self.active_workspace_dir().display().to_string();
                let saved_actions = self
                    .preferences
                    .saved_terminal_actions
                    .get(&ws_key)
                    .cloned()
                    .unwrap_or_default();
                div()
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .children(saved_actions.into_iter().map(|act| {
                                let cmd = act.command.clone();
                                let del_id = act.id.clone();
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgba(colors.card_border))
                                    .bg(rgba(colors.card_user_bg))
                                    .child(
                                        Button::new(format!("term-act-run-{}", act.id))
                                            .ghost()
                                            .xsmall()
                                            .child(act.label)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.run_saved_terminal_action(cmd.clone(), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("term-act-del-{}", act.id))
                                            .ghost()
                                            .xsmall()
                                            .icon(Glyph::X)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.delete_terminal_action(&del_id, cx);
                                            })),
                                    )
                            }))
                            .child(
                                Button::new("term-act-toggle-new")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.terminal_action_editor_open)
                                    .child(self.tr("+ 快捷命令", "+ Action"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.terminal_action_editor_open =
                                            !this.terminal_action_editor_open;
                                        this.notify_terminal(cx);
                                    })),
                            ),
                    )
                    .when(self.terminal_action_editor_open, |col| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .w(px(120.))
                                        .child(Input::new(&self.terminal_action_label_input)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(&self.terminal_action_cmd_input)),
                                )
                                .child(
                                    Button::new("term-act-save-btn")
                                        .primary()
                                        .xsmall()
                                        .child(self.tr("保存", "Save"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.save_terminal_action(window, cx);
                                        })),
                                ),
                        )
                    })
            })
            .child(self.agent_processes_strip(colors, cx))
            .child(body)
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.terminal_input)),
                    )
                    .child(
                        action("terminal-run", self.tr("运行", "Run"), Glyph::Play)
                            .disabled(show_logs && self.is_executing)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.run_terminal(window, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn agent_processes_strip(&self, colors: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let procs = self.agent_process_manager.list_processes();
        let active: Vec<_> = procs.into_iter().filter(|p| p.running).take(6).collect();
        if active.is_empty() {
            return div().into_any_element();
        }
        div()
            .p(px(6.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgba(colors.card_border))
            .bg(rgb(colors.card_bg))
            .v_flex()
            .gap(px(4.))
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(self.ui_text(11.))
                            .font_semibold()
                            .text_color(rgb(colors.text_primary))
                            .child(format!(
                                "{} ({})",
                                self.tr("Agent 后台/PTY 进程", "Agent Background / PTY Processes"),
                                active.len()
                            )),
                    ),
            )
            .children(active.into_iter().map(|proc| {
                let stop_id = proc.id.clone();
                let mode_tag = if proc.tty { "TTY" } else { "BG" };
                let tail_line = proc
                    .recent_output
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .map(|l| l.trim().chars().take(72).collect::<String>())
                    .unwrap_or_default();
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .px(px(6.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .bg(rgba(colors.card_user_bg))
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_medium()
                                    .text_color(rgb(colors.text_primary))
                                    .truncate()
                                    .child(format!("[{mode_tag}] {} · {}", proc.id, proc.command)),
                            )
                            .when(!tail_line.is_empty(), |row| {
                                row.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgba(colors.foreground_subtle))
                                        .truncate()
                                        .child(tail_line),
                                )
                            }),
                    )
                    .child(
                        Button::new(format!("stop-agent-proc-{}", proc.id))
                            .danger()
                            .xsmall()
                            .child(self.tr("停止", "Stop"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let pm = this.agent_process_manager.clone();
                                let id = stop_id.clone();
                                let stop_id_notice = stop_id.clone();
                                let handle = this.runtime.spawn(async move { pm.stop_process(&id).await });
                                cx.spawn(async move |this_weak, cx| {
                                    let _ = handle.await;
                                    let _ = this_weak.update(cx, |this, cx| {
                                        this.worktree_notice =
                                            format!("Stopped agent process {stop_id_notice}");
                                        cx.notify();
                                    });
                                })
                                .detach();
                            })),
                    )
            }))
            .into_any_element()
    }

    fn terminal_status_surface(
        &self,
        colors: &ThemeColors,
        message: impl Into<SharedString>,
    ) -> AnyElement {
        div()
            .flex_1()
            .min_h_0()
            .rounded(px(8.))
            .border_1()
            .border_color(rgba(colors.card_border))
            .bg(rgb(colors.root_bg))
            .p_3()
            .text_size(px(13.))
            .text_color(rgba(colors.foreground_subtle))
            .child(message.into())
            .into_any_element()
    }

    pub fn queue_view(
        &self,
        content_width: Pixels,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self
            .task_states
            .get(&self.session.id)
            .cloned()
            .unwrap_or_default();
        if state.queue.is_empty() {
            return div().into_any_element();
        }
        let queue_len = state.queue.len();
        let paused = state.queue_paused;
        let empty = !self
            .session
            .messages
            .iter()
            .any(|m| m.role != pi_agent_core::Role::System);
        let target_width = if empty {
            content_width.min(px(672.))
        } else {
            crate::workbench::conversation_composer_width(content_width)
        };
        queue::wrapper(empty)
            .id("pending-queue")
            .role(Role::Group)
            .aria_label(format!(
                "{} · {queue_len}",
                self.tr("待发送队列", "Queued prompts")
            ))
            .child(
                queue::column(target_width, empty).child(
                    queue::surface(self.ui_text(14.), colors)
                        .when(paused || self.run_error.is_some(), queue::standalone)
                        .when(paused, |surface| {
                            surface.child(
                                queue::paused_banner(colors)
                                    .child(queue::paused_message(
                                        self.tr("队列已暂停", "Queue paused"),
                                    ))
                                    .child(
                                        queue::resume_button(
                                            self.tr("继续", "Resume"),
                                            self.ui_text(14.),
                                            colors,
                                            self.is_executing,
                                            cx,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.resume_queue(cx)),
                                        ),
                                    ),
                            )
                        })
                        .child(
                            queue::items().children(state.queue.into_iter().enumerate().map(
                                |(index, prompt)| {
                                    let full_prompt = prompt.clone();
                                    queue::row(colors)
                                        .child(
                                            queue::prompt_label()
                                                .id(("queue-prompt", index))
                                                .tooltip(move |window, cx| {
                                                    tooltip::Tooltip::new(full_prompt.clone())
                                                        .build(window, cx)
                                                })
                                                .child(prompt),
                                        )
                                        .child(
                                            queue::item_button(
                                                format!("queue-edit-{index}"),
                                                self.tr("编辑", "Edit"),
                                                Glyph::Pencil,
                                                colors,
                                                cx,
                                            )
                                            .on_click(
                                                cx.listener(move |this, _, window, cx| {
                                                    if let Some(text) = this
                                                        .task_states
                                                        .entry(this.session.id.clone())
                                                        .or_default()
                                                        .queue
                                                        .remove(index)
                                                    {
                                                        this.input_state.update(cx, |input, cx| {
                                                            input.set_value(
                                                                text.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        });
                                                        this.drafts
                                                            .insert(this.session.id.clone(), text);
                                                        this.persist_active_session();
                                                        this.focus_composer(window, cx);
                                                        cx.notify();
                                                    }
                                                }),
                                            ),
                                        )
                                        .child(
                                            queue::item_button(
                                                format!("queue-remove-{index}"),
                                                self.tr("移除", "Remove"),
                                                Glyph::Trash,
                                                colors,
                                                cx,
                                            )
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    this.task_states
                                                        .entry(this.session.id.clone())
                                                        .or_default()
                                                        .queue
                                                        .remove(index);
                                                    this.persist_active_session();
                                                    cx.notify();
                                                }),
                                            ),
                                        )
                                },
                            )),
                        ),
                ),
            )
            .into_any_element()
    }

    pub fn artifact_pane_view(
        &self,
        colors: &ThemeColors,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(pane) = &self.artifact_pane else {
            return div().into_any_element();
        };

        let title = pane.title.clone();
        let kind = pane.kind.clone();
        let content = pane.content.clone();
        let view_mode = self.artifact_view_mode;
        let mode_label = if view_mode == ArtifactViewMode::Preview {
            self.tr("源码", "Source")
        } else {
            self.tr("预览", "Preview")
        };
        let is_web = matches!(
            kind.to_lowercase().as_str(),
            "html" | "html5" | "canvas" | "svg" | "web"
        );

        let header = div()
            .h_flex()
            .items_center()
            .justify_between()
            .h(px(48.))
            .px_3()
            .border_b_1()
            .border_color(rgba(colors.card_border))
            .bg(rgb(colors.root_bg))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(rgba(colors.hover))
                            .text_size(self.ui_text(10.))
                            .font_semibold()
                            .text_color(rgb(colors.link))
                            .child(kind.to_uppercase()),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(13.))
                            .font_semibold()
                            .text_color(rgb(colors.text_primary))
                            .child(title.clone()),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new("artifact-toggle-mode")
                            .accessibility_label(mode_label)
                            .h(px(26.))
                            .rounded(px(6.))
                            .px_2()
                            .ghost()
                            .child(div().text_size(self.ui_text(11.)).child(mode_label))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.artifact_view_mode = match this.artifact_view_mode {
                                    ArtifactViewMode::Preview => ArtifactViewMode::Code,
                                    ArtifactViewMode::Code => ArtifactViewMode::Preview,
                                };
                                cx.notify();
                            })),
                    )
                    .when(is_web, |actions| {
                        let content_c = content.clone();
                        actions.child(
                            Button::new("artifact-open-web-win")
                                .accessibility_label(self.tr("浏览器预览", "Browser Preview"))
                                .h(px(26.))
                                .rounded(px(6.))
                                .px_2()
                                .ghost()
                                .child(
                                    div()
                                        .text_size(self.ui_text(11.))
                                        .child(self.tr("浏览器预览", "Browser Preview")),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_html_preview(&content_c, window, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("artifact-close-btn")
                            .accessibility_label(self.tr("关闭产物预览", "Close artifact preview"))
                            .h(px(26.))
                            .rounded(px(6.))
                            .px_2()
                            .ghost()
                            .child(div().text_size(self.ui_text(12.)).child("✕"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.artifact_visible = false;
                                cx.notify();
                            })),
                    ),
            );

        let body = match view_mode {
            ArtifactViewMode::Preview => {
                #[cfg(feature = "nsh-ui")]
                if kind.eq_ignore_ascii_case("nsh_ui") {
                    let compiled_opt = self
                        .nsh_surfaces
                        .borrow()
                        .sidebar_bundle(&pane.id)
                        .map(str::to_string)
                        .or_else(|| {
                            pi_agent_core::tools::nsh_ui::compile_and_verify_nsh_tsx(&content)
                                .ok()
                                .map(|verified| {
                                    self.nsh_surfaces
                                        .borrow_mut()
                                        .remember_sidebar_bundle(&pane.id, &verified.compiled_js);
                                    verified.compiled_js
                                })
                        });
                    if let Some(compiled_js) = compiled_opt {
                        let surface_key = format!("sidebar:{}", pane.id);
                        let view = self.nsh_surfaces.borrow_mut().get_or_create(
                            &surface_key,
                            &compiled_js,
                            _window,
                            cx,
                        );
                        return div()
                            .size_full()
                            .v_flex()
                            .bg(rgb(colors.panel_bg))
                            .child(header)
                            .child(div().flex_1().min_h_0().child(view))
                            .into_any_element();
                    }
                }
                let content_c = content.clone();
                div()
                    .flex_1()
                    .p_3()
                    .v_flex()
                    .gap_3()
                    .child(
                        div()
                            .w_full()
                            .p_3()
                            .rounded(px(10.))
                            .bg(rgb(colors.card_bg))
                            .border_1()
                            .border_color(rgba(colors.card_border))
                            .v_flex()
                            .gap_2()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(self.ui_text(13.))
                                            .font_semibold()
                                            .text_color(rgb(colors.text_primary))
                                            .child(self.tr("HTML 预览", "HTML Preview")),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(4.))
                                            .bg(rgba(colors.accent_green & 0x00ffffff | 0x20000000))
                                            .text_size(self.ui_text(11.))
                                            .text_color(rgb(colors.accent_green))
                                            .child("HTML5"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(format!(
                                        "{} · {} bytes. {}",
                                        kind.to_uppercase(),
                                        content.len(),
                                        self.tr(
                                            "点击下方按钮，请求在默认浏览器中打开。",
                                            "Use the button below to request opening in the default browser.",
                                        )
                                    )),
                            )
                            .child(
                                Button::new("artifact-launch-btn")
                                    .accessibility_label(
                                        self.tr("在默认浏览器中打开", "Open in Default Browser"),
                                    )
                                    .h(px(30.))
                                    .rounded(px(6.))
                                    .secondary()
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .font_medium()
                                            .child(self.tr("在默认浏览器中打开", "Open in Default Browser")),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_html_preview(&content_c, window, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .p_3()
                            .rounded(px(8.))
                            .bg(rgba(colors.inline_code_bg))
                            .overflow_hidden()
                            .child(
                                div()
                                    .text_size(self.ui_text(11.))
                                    .font_family(".AppleSystemUIFontMonospaced")
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(content),
                            ),
                    )
            }
            ArtifactViewMode::Code => {
                let content_c = content.clone();
                let lines: Vec<String> = content.lines().map(|s| s.to_string()).collect();
                let line_count = lines.len().max(1);

                div()
                    .flex_1()
                    .v_flex()
                    .bg(rgba(colors.inline_code_bg))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_1()
                            .p_3()
                            .h_flex()
                            .gap(px(12.))
                            .child(div().v_flex().items_end().children((1..=line_count).map(
                                |line_no| {
                                    div()
                                        .text_size(self.ui_text(11.))
                                        .font_family(".AppleSystemUIFontMonospaced")
                                        .text_color(rgba(colors.foreground_subtlest))
                                        .child(format!("{}", line_no))
                                },
                            )))
                            .child(div().flex_1().v_flex().children(lines.into_iter().map(
                                |line| {
                                    let text = if line.is_empty() {
                                        " ".to_string()
                                    } else {
                                        line
                                    };
                                    div()
                                        .text_size(self.ui_text(11.))
                                        .font_family(".AppleSystemUIFontMonospaced")
                                        .text_color(rgb(colors.text_primary))
                                        .child(text)
                                },
                            ))),
                    )
                    .child(
                        div()
                            .p_2()
                            .border_t_1()
                            .border_color(rgba(colors.card_border))
                            .h_flex()
                            .justify_end()
                            .child(
                                Button::new("artifact-copy-all-btn")
                                    .h(px(26.))
                                    .rounded(px(6.))
                                    .px_3()
                                    .secondary()
                                    .child(
                                        div()
                                            .text_size(self.ui_text(11.))
                                            .font_medium()
                                            .child(self.tr("复制代码", "Copy Code")),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            content_c.clone(),
                                        ));
                                        this.status_message = this
                                            .tr("已复制源码到剪贴板", "Source copied to clipboard")
                                            .to_string();
                                        cx.notify();
                                    })),
                            ),
                    )
            }
        };

        div()
            .w_full()
            .h_full()
            .v_flex()
            .bg(rgb(colors.root_bg))
            .child(header)
            .child({
                let ws_key = self.active_workspace_dir().display().to_string();
                let saved_actions = self
                    .preferences
                    .saved_terminal_actions
                    .get(&ws_key)
                    .cloned()
                    .unwrap_or_default();
                div()
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .children(saved_actions.into_iter().map(|act| {
                                let cmd = act.command.clone();
                                let del_id = act.id.clone();
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgba(colors.card_border))
                                    .bg(rgba(colors.card_user_bg))
                                    .child(
                                        Button::new(format!("term-act-run-{}", act.id))
                                            .ghost()
                                            .xsmall()
                                            .child(act.label)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.run_saved_terminal_action(cmd.clone(), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("term-act-del-{}", act.id))
                                            .ghost()
                                            .xsmall()
                                            .icon(Glyph::X)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.delete_terminal_action(&del_id, cx);
                                            })),
                                    )
                            }))
                            .child(
                                Button::new("term-act-toggle-new")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.terminal_action_editor_open)
                                    .child(self.tr("+ 快捷命令", "+ Action"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.terminal_action_editor_open =
                                            !this.terminal_action_editor_open;
                                        this.notify_terminal(cx);
                                    })),
                            ),
                    )
                    .when(self.terminal_action_editor_open, |col| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .w(px(120.))
                                        .child(Input::new(&self.terminal_action_label_input)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(&self.terminal_action_cmd_input)),
                                )
                                .child(
                                    Button::new("term-act-save-btn")
                                        .primary()
                                        .xsmall()
                                        .child(self.tr("保存", "Save"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.save_terminal_action(window, cx);
                                        })),
                                ),
                        )
                    })
            })
            .child(body)
            .into_any_element()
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
    fn review_switches_to_a_single_column_below_1180() {
        assert!(review_uses_single_column(px(1179.)));
        assert!(!review_uses_single_column(px(1180.)));
        assert!(!review_uses_single_column(px(1440.)));
    }

    #[test]
    fn command_drawer_is_thirty_percent_of_the_viewport_capped_at_210() {
        assert_eq!(command_drawer_height(px(480.)), px(144.));
        assert_eq!(command_drawer_height(px(760.)), px(210.));
        assert_eq!(command_drawer_height(px(1200.)), px(210.));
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
}
