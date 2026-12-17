use super::*;
use crate::ui_primitives::{
    CycleModelQuick, Dismiss, EditPromptExternal, EmergencyStop, FindInThread, FocusComposer,
    NewTask, OpenProjectPicker, PasteImage, Settings, SettingsSection, ToggleActivityView,
    ToggleBrowserPreview, TogglePlanMode, TogglePromptHistorySearch, ToggleQuickAsk, ToggleReview,
    ToggleSearch, ToggleShortcutsModal, ToggleSidebar, ToggleTerminal, ZoomIn, ZoomOut, ZoomReset,
};
use gpui::StatefulInteractiveElement;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder;
mod activity_center;
mod approval_card;
mod automations_view;
mod chat;
mod clone_modal;
mod code_review_view;
mod composer;
mod composer_attachments;
mod composer_banners;
mod composer_footer;
mod composer_predictions;
mod composer_toolbar;
mod draft_prompts;
mod empty_suggestions;
mod header;
pub(crate) mod inline_diff_cards;
mod math_render;
pub(crate) mod mentions;
mod message;
mod message_actions;
mod message_content;
mod message_parts;
mod parity_v12_views;
mod presentation;
mod recovery;
pub(crate) mod run_notice;
mod sidebar;
mod sidebar_projects;
mod sidebar_search;
mod skills_view;
pub(crate) mod slash_commands;
pub(crate) mod specialized_tool_cards;
mod splitters;
mod views;
mod vim_slash;
pub(crate) mod work_group;
mod workbench_insights;
pub(crate) use presentation::ReasoningSummaryRoll;
pub(super) use presentation::*;

pub(crate) use approval_card::CachedApprovalPreview;
pub(crate) use slash_commands::{
    extract_active_slash_query, filter_slash_commands, format_slash_help, parse_slash_command,
    SlashCommand,
};

pub(crate) const DEFAULT_TRANSCRIPT_VISIBLE_LIMIT: usize = 120;
pub(crate) const TRANSCRIPT_PAGE_STEP: usize = 120;

pub(crate) use cnx_protocol::util::contains_ignore_case;

#[derive(Default)]
pub(crate) struct ComposerPopupData {
    pub slash_suggestions: Vec<&'static slash_commands::SlashCommandSpec>,
    pub custom_slash_suggestions: Vec<cnx_runtime::CustomPromptTemplate>,
    pub mcp_slash_suggestions: Vec<(String, String, cnx_runtime::mcp::McpPromptDescriptor)>,
    pub skill_mention_token: Option<usize>,
    pub skill_suggestions: Vec<cnx_runtime::Skill>,
    pub file_mention_token: Option<usize>,
    pub virtual_mention_suggestions: Vec<&'static mentions::VirtualMentionSpec>,
    pub dynamic_at_suggestions: Vec<(String, String)>,
    pub file_suggestions: Vec<String>,
}

pub(crate) struct CachedComposerPopup {
    pub draft_text: String,
    pub custom_prompts_len: usize,
    pub skills_len: usize,
    pub cached_docs_len: usize,
    pub workspace_files_len: usize,
    pub workspace_symbols_len: usize,
    pub subagents_ver: u64,
    pub is_zh: bool,
    pub built_at: std::time::Instant,
    pub data: Arc<ComposerPopupData>,
}

pub(crate) enum CachedMarkdownPart {
    Prose(SharedString),
    CodeBlock {
        header_label: SharedString,
        fenced: SharedString,
        code: SharedString,
        file_path: Option<SharedString>,
        is_shell: bool,
        file_exists: bool,
    },
}

pub(crate) enum CachedAssistantSegment {
    MarkdownParts(Vec<CachedMarkdownPart>),
    GenerativeUi(Box<crate::generative_ui::UiNode>),
}

pub(crate) struct CachedAssistantContent {
    pub segments: Vec<CachedAssistantSegment>,
    pub has_table: bool,
}

pub(crate) fn build_cached_assistant_content(
    text: &str,
    workspace_dir: &std::path::Path,
) -> CachedAssistantContent {
    CachedAssistantContent {
        segments: build_cached_assistant_segments(text, workspace_dir),
        has_table: has_markdown_table(text),
    }
}

pub(crate) fn build_cached_assistant_segments(
    text: &str,
    workspace_dir: &std::path::Path,
) -> Vec<CachedAssistantSegment> {
    crate::generative_ui::parse_message_segments_with_workspace(text, workspace_dir)
        .into_iter()
        .filter_map(|seg| match seg {
            crate::generative_ui::ContentSegment::Markdown(md) => {
                if md.is_empty() {
                    return None;
                }
                let parts = crate::generative_ui::split_markdown_code_blocks(&md)
                    .into_iter()
                    .map(|part| match part {
                        crate::generative_ui::MarkdownPart::Prose(p) => {
                            CachedMarkdownPart::Prose(p.into())
                        }
                        crate::generative_ui::MarkdownPart::CodeBlock {
                            lang,
                            file_path,
                            code,
                        } => {
                            let is_shell = matches!(
                                lang.as_str(),
                                "sh" | "bash" | "zsh" | "shell" | "console"
                            );
                            let file_exists = file_path
                                .as_deref()
                                .is_some_and(|rel| workspace_dir.join(rel).is_file());
                            let header_label: SharedString = match (&lang, &file_path) {
                                (l, Some(fp)) if !l.is_empty() => format!("{l} · {fp}").into(),
                                (_, Some(fp)) => fp.clone().into(),
                                (l, None) if !l.is_empty() => l.clone().into(),
                                _ => "code".into(),
                            };
                            let fenced: SharedString = format!("```{lang}\n{code}\n```").into();
                            CachedMarkdownPart::CodeBlock {
                                header_label,
                                fenced,
                                code: code.into(),
                                file_path: file_path.map(SharedString::from),
                                is_shell,
                                file_exists,
                            }
                        }
                    })
                    .collect();
                Some(CachedAssistantSegment::MarkdownParts(parts))
            }
            crate::generative_ui::ContentSegment::GenerativeUi(node) => {
                Some(CachedAssistantSegment::GenerativeUi(node))
            }
        })
        .collect()
}

pub(crate) fn compute_transcript_window(
    total: usize,
    limit: usize,
    anchor: Option<usize>,
) -> (usize, usize) {
    if total == 0 || limit == 0 {
        return (0, 0);
    }
    if total <= limit {
        return (0, total);
    }
    match anchor {
        None => (total - limit, total),
        Some(idx) => {
            let clamped = idx.min(total - 1);
            let half = limit / 2;
            let start = clamped.saturating_sub(half);
            let end = (start + limit).min(total);
            let start = end.saturating_sub(limit);
            (start, end)
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TaskFilter {
    #[default]
    All,
    WithChanges,
    WithGoal,
    WithErrors,
}

pub(crate) fn task_matches_filter(
    filter: TaskFilter,
    state: Option<&crate::task_state::TaskState>,
    messages: &[Message],
) -> bool {
    match filter {
        TaskFilter::All => true,
        TaskFilter::WithChanges => {
            state.is_some_and(|s| !s.file_changes.is_empty())
                || messages.iter().any(|msg| {
                    msg.tool_calls
                        .iter()
                        .flatten()
                        .any(|call| matches!(call.name.as_str(), "write_file" | "edit_file"))
                })
        }
        TaskFilter::WithGoal => state.is_some_and(|s| s.goal.is_some()),
        TaskFilter::WithErrors => {
            state.is_some_and(|s| s.error.is_some())
                || messages
                    .iter()
                    .any(|msg| msg.tool_result.as_ref().is_some_and(|r| r.is_error))
        }
    }
}

fn session_tags_contain(
    session: Option<&Session>,
    summary: Option<&crate::desktop_state::SessionSummary>,
    tag: &str,
) -> bool {
    session.is_some_and(|s| s.tags.iter().any(|t| t == tag))
        || summary.is_some_and(|sum| sum.tags.iter().any(|t| t == tag))
}

pub(crate) fn policy_mode_label(
    profile: cnx_runtime::PolicyProfile,
    chinese: bool,
) -> &'static str {
    match (profile, chinese) {
        (cnx_runtime::PolicyProfile::CodexStrict, true) => "变更前确认",
        (cnx_runtime::PolicyProfile::CodexStrict, false) => "Confirm before edit",
        (cnx_runtime::PolicyProfile::PiBalanced, true) => "均衡模式",
        (cnx_runtime::PolicyProfile::PiBalanced, false) => "Balanced",
        (cnx_runtime::PolicyProfile::PiUnrestricted, true) => "YOLO 模式",
        (cnx_runtime::PolicyProfile::PiUnrestricted, false) => "YOLO (Auto)",
    }
}

/// Shell geometry from the pinned Pi Desktop sidebar and header contract.
#[allow(dead_code)]
const SIDEBAR_WIDTH: Pixels = px(268.);
const SIDEBAR_HIDE_BREAKPOINT: Pixels = px(820.);
const WORKBENCH_HEADER_HEIGHT: Pixels = px(48.);
const SIDEBAR_NAV_ROW_HEIGHT: Pixels = px(32.);
const SIDEBAR_HISTORY_ROW_HEIGHT: Pixels = px(32.);
const SIDEBAR_NAV_RADIUS: Pixels = px(8.);
const SIDEBAR_NAV_TO_TASKS_GAP: Pixels = px(21.);
const HEADER_ACTION_SIZE: Pixels = px(28.);
const HEADER_COMPACT_ACTION_COUNT: f32 = 5.;
const HEADER_COMPACT_GAP: Pixels = px(8.);
const HEADER_COMPACT_LEFT_CLEARANCE: Pixels = px(96.);

fn sidebar_is_visible(preference: bool, viewport_width: Pixels) -> bool {
    preference && viewport_width >= SIDEBAR_HIDE_BREAKPOINT
}

fn header_uses_compact_navigation(viewport_width: Pixels) -> bool {
    viewport_width < SIDEBAR_HIDE_BREAKPOINT
}

/// Fixed-width cluster for New task / History / Skills / Automations / Settings.
fn compact_header_actions_width() -> Pixels {
    HEADER_ACTION_SIZE * HEADER_COMPACT_ACTION_COUNT
        + HEADER_COMPACT_GAP * (HEADER_COMPACT_ACTION_COUNT - 1.)
}

/// At the supported 480px minimum the compact header still keeps every
/// navigation target plus the trailing Review/Command actions on-screen.
fn compact_header_controls_fit(viewport_width: Pixels) -> bool {
    let trailing = HEADER_ACTION_SIZE * 2. + HEADER_COMPACT_GAP;
    let padding = px(24.);
    let title_floor = px(48.);
    viewport_width
        >= HEADER_COMPACT_LEFT_CLEARANCE
            + compact_header_actions_width()
            + trailing
            + padding
            + title_floor
}

/// Horizontal padding plus a truncating title. Optional pills and the longer
/// thread-action labels are only added when this reserve still leaves room.
const HEADER_CHROME_PAD: f32 = 24.;
const HEADER_TITLE_FLOOR: f32 = 72.;
/// Icon buttons plus the shorter thread labels (outline, notes, errors, view,
/// activity, CLI, HTML, open). Kept smaller than the full Chinese label row so
/// a typical 1366px window with the sidebar still shows those labels.
const HEADER_CORE_ACTIONS: f32 = 360.;
const HEADER_SANDBOX_PILL: f32 = 96.;
const HEADER_SECONDARY_ACTIONS: f32 = 160.;
/// Path, branch, model, Quick Ask, and worktree controls.
/// Sized so 1366px–1440px laptop viewports keep Git branch & Worktree handoff pills visible.
const HEADER_CONTEXT_PILLS: f32 = 320.;
/// Compact nav (five 28px targets) plus the Windows left inset.
const HEADER_COMPACT_CHROME: f32 = 188.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HeaderChrome {
    /// Red "sandbox degraded" warning. Omitted when the core row cannot spare it.
    sandbox_pill: bool,
    /// Expand/collapse-all, auto-title, and the duplicate tool-fold control.
    secondary_actions: bool,
    /// Workspace path, branch, model, Quick Ask, remote, pins, and worktree.
    context_pills: bool,
}

fn saturating_px_sub(width: Pixels, amount: Pixels) -> Pixels {
    if width >= amount {
        width - amount
    } else {
        px(0.)
    }
}

/// Decides which header adornments fit beside the thread actions.
///
/// Status pills live in a `flex_1` / `min_w_0` row whose overflow is visible, so
/// a pill that does not fit is painted on top of the action labels. Drop the
/// lower-priority groups first instead of letting them collide.
fn header_chrome(content_width: Pixels, compact: bool) -> HeaderChrome {
    let mut remaining = content_width;
    if compact {
        remaining = saturating_px_sub(remaining, px(HEADER_COMPACT_CHROME));
    }
    remaining = saturating_px_sub(
        remaining,
        px(HEADER_CHROME_PAD + HEADER_TITLE_FLOOR + HEADER_CORE_ACTIONS),
    );
    let sandbox_pill = remaining >= px(HEADER_SANDBOX_PILL);
    if sandbox_pill {
        remaining = saturating_px_sub(remaining, px(HEADER_SANDBOX_PILL));
    }
    let secondary_actions = remaining >= px(HEADER_SECONDARY_ACTIONS);
    if secondary_actions {
        remaining = saturating_px_sub(remaining, px(HEADER_SECONDARY_ACTIONS));
    }
    let context_pills = remaining >= px(HEADER_CONTEXT_PILLS);
    HeaderChrome {
        sandbox_pill,
        secondary_actions,
        context_pills,
    }
}

/// Title cluster: grows into leftover space and shrinks instead of covering
/// the thread actions. Overflow is clipped so a status pill cannot paint on
/// top of 目录 / 便签 / the other action labels. Optional pills are also
/// omitted by [`header_chrome`] before they would be cut in half.
fn header_title_cluster() -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex_shrink(1.)
        .overflow_hidden()
        .h_flex()
        .items_center()
        .gap_2()
}

/// Non-menu status pills. Clipped so a too-wide path or model name cannot
/// paint across the action buttons. Dropdowns stay outside this row.
fn header_context_pill_row() -> Div {
    div()
        .min_w_0()
        .flex_shrink(1.)
        .overflow_hidden()
        .h_flex()
        .items_center()
        .gap_2()
}

#[allow(dead_code)]
fn chat_content_width(
    viewport_width: Pixels,
    sidebar_preference: bool,
    side_pane_visible: bool,
    narrow_pane: bool,
) -> Pixels {
    let mut width = viewport_width;
    if sidebar_is_visible(sidebar_preference, viewport_width) {
        width -= SIDEBAR_WIDTH;
    }
    if side_pane_visible && !narrow_pane {
        width -= crate::ui_primitives::REVIEW_SIDE_PANE_WIDTH;
    }
    width
}

/// The split-pane thread shares the conversation row 50/50 with the main view.
/// The 1px divider sits between the two panes.
fn split_pane_content_width(width: Pixels, split_visible: bool, narrow_pane: bool) -> Pixels {
    if split_visible && !narrow_pane {
        ((width - px(1.)) / 2.).max(px(0.))
    } else {
        width.max(px(0.))
    }
}

fn sidebar_action(id: impl Into<ElementId>, label: impl Into<SharedString>, icon: Glyph) -> Button {
    action(id, label, icon)
        .h(SIDEBAR_NAV_ROW_HEIGHT)
        .rounded(SIDEBAR_NAV_RADIUS)
}

pub(crate) use crate::ui_primitives::{
    action, compact_token_count as ui_compact_token_count,
    conversation_composer_width as ui_conversation_composer_width, heading, icon_button,
};
fn compact_display_path(path: &std::path::Path) -> String {
    let raw = path.display().to_string();
    let display =
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            let home_str = std::path::Path::new(&home).display().to_string();
            if let Some(rest) = raw.strip_prefix(&home_str) {
                if rest.is_empty() {
                    "~".to_string()
                } else {
                    format!("~{rest}")
                }
            } else {
                raw
            }
        } else {
            raw
        };
    let parts: Vec<&str> = display
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() > 3 {
        let n = parts.len();
        format!("…/{}/{}", parts[n - 2], parts[n - 1])
    } else {
        display
    }
}
/// Automation forms use the reference label rhythm: 14px/20px subtle labels,
/// 6px label-to-control spacing and a 36px single-line control.
pub(super) fn automation_field(
    label: impl Into<SharedString>,
    input: &Entity<InputState>,
    c: &ThemeColors,
) -> Div {
    let label = label.into();
    div()
        .v_flex()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(14.))
                .line_height(px(20.))
                .text_color(rgba(c.foreground_subtle))
                .child(label.clone()),
        )
        .child(
            Input::new(input)
                .h(px(36.))
                .rounded(px(12.))
                .border_1()
                .border_color(rgba(c.settings_border))
                .bg(rgb(c.dock_bg))
                .aria_label(label),
        )
}
const AUTOMATION_GRID_BREAKPOINT: Pixels = px(1024.);
/// Pi Desktop uses Tailwind `lg:grid-cols-2` for the automation card list.
pub(super) fn automation_grid_columns(width: Pixels) -> u16 {
    if width >= AUTOMATION_GRID_BREAKPOINT {
        2
    } else {
        1
    }
}
/// Compact card schedule metadata; intentionally avoids duplicating a full timestamp.
pub(super) fn automation_schedule_label(minutes: u32, chinese: bool) -> String {
    if chinese {
        format!("每 {minutes} 分钟")
    } else {
        format!("Every {minutes} min")
    }
}
/// Pi Desktop conversation content column: `calc(100% - 6rem)`, max 4xl at the
/// 864px breakpoint, then `calc(100% - 24rem)`, max 6xl at 1280px.
#[allow(unused_imports)]
pub(crate) use ui_conversation_composer_width as conversation_composer_width;

/// `@md/conversation` uses Tailwind's default 28rem container breakpoint
/// (448px), rather than the 768px viewport breakpoint. A turn is `px-4`
/// below it and `px-6` from it. The composer dock stays `px-4`.
fn transcript_turn_padding(content_width: Pixels) -> Pixels {
    if content_width >= px(448.) {
        px(24.)
    } else {
        px(16.)
    }
}

/// Width available to a transcript row after its own horizontal padding.
fn transcript_content_width(content_width: Pixels) -> Pixels {
    let column = conversation_composer_width(content_width).min(content_width);
    let padding = transcript_turn_padding(content_width);
    (column - padding - padding).max(px(0.))
}

/// Space above a visible transcript row. A user bubble opens a turn with 56px,
/// and a later turn also keeps the previous turn's 20px bottom padding.
/// Consecutive reasoning and tool rows use the work-group 16px gap.
fn transcript_row_top(index: usize, user: bool, continues_work: bool) -> Pixels {
    if user {
        px(if index == 0 { 56. } else { 76. })
    } else if index == 0 || continues_work {
        px(16.)
    } else {
        px(20.)
    }
}

/// Reasoning and tool rows share one work group. Assistant prose does not.
fn transcript_message_is_work(message: &cnx_runtime::Message) -> bool {
    match message.role {
        cnx_runtime::Role::Tool => true,
        cnx_runtime::Role::Assistant => {
            message.content.trim().is_empty()
                && (message
                    .reasoning
                    .as_ref()
                    .is_some_and(|text| !text.trim().is_empty())
                    || message
                        .tool_calls
                        .as_ref()
                        .is_some_and(|calls| !calls.is_empty()))
        }
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolSummaryPhase {
    Running,
    Stopped,
    Done,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolFamily {
    Terminal,
    Read,
    Write,
    Edit,
    Search,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ToolKindLabel {
    Localized(&'static str, &'static str),
    Raw(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ToolSummaryCopy {
    icon: Glyph,
    kind: ToolKindLabel,
    detail: String,
    status: Option<(&'static str, &'static str)>,
}

fn tool_summary_family(name: &str) -> ToolFamily {
    match name {
        "bash" | "execute" | "shell" => ToolFamily::Terminal,
        "read" | "read_file" => ToolFamily::Read,
        "write" | "write_file" => ToolFamily::Write,
        "edit" | "edit_file" => ToolFamily::Edit,
        "grep" | "find" | "search" => ToolFamily::Search,
        _ => ToolFamily::Other,
    }
}

fn argument_text<'a>(arguments: Option<&'a serde_json::Value>, key: &str) -> Option<&'a str> {
    arguments
        .and_then(|value| value.get(key))
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn collapse_whitespace(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn tool_summary_detail(
    name: &str,
    family: ToolFamily,
    arguments: Option<&serde_json::Value>,
) -> String {
    match family {
        ToolFamily::Terminal => argument_text(arguments, "command")
            .map(collapse_whitespace)
            .unwrap_or_default(),
        ToolFamily::Read | ToolFamily::Write | ToolFamily::Edit => argument_text(arguments, "path")
            .unwrap_or_default()
            .to_string(),
        ToolFamily::Search => argument_text(arguments, "pattern")
            .unwrap_or_default()
            .to_string(),
        ToolFamily::Other => match name {
            "calc" => argument_text(arguments, "action")
                .unwrap_or_default()
                .to_string(),
            "office" => argument_text(arguments, "file_path")
                .or_else(|| argument_text(arguments, "action"))
                .unwrap_or_default()
                .to_string(),
            "render_nsh_ui" | "delegate_agents" => argument_text(arguments, "title")
                .unwrap_or_default()
                .to_string(),
            "todo" => arguments
                .and_then(|v| v.get("items"))
                .and_then(|v| v.as_array())
                .map(|arr| format!("{} steps", arr.len()))
                .or_else(|| argument_text(arguments, "action").map(str::to_string))
                .unwrap_or_default(),
            "ask_user_question" | "ask_question" => arguments
                .and_then(|v| v.get("questions"))
                .and_then(|v| v.as_array())
                .and_then(|arr| arr.first())
                .and_then(|q| q.get("question"))
                .and_then(|v| v.as_str())
                .map(collapse_whitespace)
                .unwrap_or_default(),
            _ => String::new(),
        },
    }
}

pub(super) fn tool_file_path_for_display(
    name: &str,
    arguments: Option<&serde_json::Value>,
) -> Option<String> {
    match name {
        "read" | "read_file" | "write" | "write_file" | "edit" | "edit_file" => {
            argument_text(arguments, "path")
                .or_else(|| argument_text(arguments, "file_path"))
                .or_else(|| argument_text(arguments, "file"))
                .map(str::to_owned)
        }
        "apply_patch" => {
            let patch =
                argument_text(arguments, "patch").or_else(|| argument_text(arguments, "input"))?;
            for line in patch.lines() {
                let trimmed = line.trim();
                for prefix in [
                    "*** Update File: ",
                    "*** Add File: ",
                    "*** Delete File: ",
                    "+++ b/",
                    "--- a/",
                ] {
                    if let Some(rest) = trimmed.strip_prefix(prefix) {
                        let clean = rest.trim();
                        if !clean.is_empty() && clean != "/dev/null" {
                            return Some(clean.to_string());
                        }
                    }
                }
            }
            None
        }
        "office" => argument_text(arguments, "file_path").map(str::to_owned),
        _ => None,
    }
}

fn tool_summary_status(
    family: ToolFamily,
    phase: ToolSummaryPhase,
) -> Option<(&'static str, &'static str)> {
    if phase == ToolSummaryPhase::Failed {
        return Some(("执行失败", "Failed"));
    }
    if family != ToolFamily::Other {
        return None;
    }
    Some(match phase {
        ToolSummaryPhase::Running => ("执行中", "Running"),
        ToolSummaryPhase::Stopped => ("已停止", "Stopped"),
        ToolSummaryPhase::Done => ("已执行", "Completed"),
        ToolSummaryPhase::Failed => unreachable!(),
    })
}

/// Compact tool row from `ToolSummaryRow` / `ToolLayout`. Known families use the
/// reference kind words and argument detail. Success does not add a status word.
fn tool_summary_copy(
    name: &str,
    arguments: Option<&serde_json::Value>,
    phase: ToolSummaryPhase,
) -> ToolSummaryCopy {
    let family = tool_summary_family(name);
    let detail = tool_summary_detail(name, family, arguments);
    let (icon, kind) = match family {
        ToolFamily::Terminal => (
            Glyph::SquareTerminal,
            ToolKindLabel::Localized(
                if phase == ToolSummaryPhase::Running {
                    "正在执行"
                } else {
                    "终端"
                },
                if phase == ToolSummaryPhase::Running {
                    "Running"
                } else {
                    "Terminal"
                },
            ),
        ),
        ToolFamily::Read => (
            Glyph::Search,
            ToolKindLabel::Localized(
                if phase == ToolSummaryPhase::Running {
                    "正在读取"
                } else {
                    "读取"
                },
                if phase == ToolSummaryPhase::Running {
                    "Reading"
                } else {
                    "Read"
                },
            ),
        ),
        ToolFamily::Write => (
            Glyph::FilePen,
            ToolKindLabel::Localized(
                if phase == ToolSummaryPhase::Running {
                    "正在写入"
                } else {
                    "写入"
                },
                if phase == ToolSummaryPhase::Running {
                    "Writing"
                } else {
                    "Write"
                },
            ),
        ),
        ToolFamily::Edit => (
            Glyph::FilePen,
            ToolKindLabel::Localized(
                if phase == ToolSummaryPhase::Running {
                    "正在编辑"
                } else {
                    "编辑"
                },
                if phase == ToolSummaryPhase::Running {
                    "Editing"
                } else {
                    "Edit"
                },
            ),
        ),
        ToolFamily::Search => (
            Glyph::Search,
            ToolKindLabel::Localized(
                if phase == ToolSummaryPhase::Running {
                    "正在搜索"
                } else {
                    "搜索"
                },
                if phase == ToolSummaryPhase::Running {
                    "Searching"
                } else {
                    "Search"
                },
            ),
        ),
        ToolFamily::Other => match name {
            "todo" => (
                Glyph::CircleCheck,
                ToolKindLabel::Localized("任务清单", "Task Plan"),
            ),
            "ask_user_question" | "ask_question" => (
                Glyph::MessageCircle,
                ToolKindLabel::Localized("澄清提问", "Question"),
            ),
            "delegate_agents" => (
                Glyph::Workflow,
                ToolKindLabel::Localized("并行子代理", "Subagents"),
            ),
            _ => (
                match name {
                    "calc" => Glyph::Calculator,
                    "office" => Glyph::File,
                    _ => Glyph::Wrench,
                },
                ToolKindLabel::Raw(name.to_string()),
            ),
        },
    };
    ToolSummaryCopy {
        icon,
        kind,
        detail,
        status: tool_summary_status(family, phase),
    }
}

struct TranscriptRenderIndex<'a> {
    last_message_id: Option<&'a str>,
    tool_call_args: std::collections::HashMap<&'a str, &'a serde_json::Value>,
    completed_tool_ids: std::collections::HashSet<&'a str>,
}

pub(crate) struct CachedTranscriptRenderIndex {
    pub(crate) last_message_id: Option<String>,
    pub(crate) tool_call_args: std::collections::HashMap<String, serde_json::Value>,
    pub(crate) completed_tool_ids: std::collections::HashSet<String>,
}

pub(crate) struct CachedTranscriptWindow {
    pub(crate) session_id: String,
    pub(crate) msg_count: usize,
    pub(crate) last_msg_len: usize,
    pub(crate) last_tool_len: usize,
    pub(crate) total_visible: usize,
    pub(crate) window_start: usize,
    pub(crate) window_end: usize,
    pub(crate) task_changes_len: usize,
    pub(crate) session_executing: bool,
    pub(crate) visible_msg_indices: Vec<usize>,
    pub(crate) continues_work: Vec<bool>,
    pub(crate) render_index: CachedTranscriptRenderIndex,
    pub(crate) summary_start: usize,
    pub(crate) file_summaries: std::collections::HashMap<usize, crate::file_summary::TurnSummary>,
    pub(crate) work_groups: std::collections::HashMap<usize, work_group::WorkGroupMembership>,
}

fn build_cached_transcript_window(
    session: &Session,
    task_state: Option<&crate::task_state::TaskState>,
    limit: usize,
    anchor: Option<usize>,
    session_executing: bool,
) -> CachedTranscriptWindow {
    let mut visible_msg_indices = Vec::with_capacity(session.messages.len());
    let mut visible_messages: Vec<&Message> = Vec::with_capacity(session.messages.len());
    for (raw_idx, msg) in session.messages.iter().enumerate() {
        if msg.role != cnx_runtime::Role::System {
            visible_msg_indices.push(raw_idx);
            visible_messages.push(msg);
        }
    }
    let total_visible = visible_messages.len();
    let (window_start, window_end) = compute_transcript_window(total_visible, limit, anchor);
    let windowed_messages = &visible_messages[window_start..window_end];
    let borrowed = build_transcript_render_index(&visible_messages, windowed_messages);
    let render_index = CachedTranscriptRenderIndex {
        last_message_id: borrowed.last_message_id.map(str::to_owned),
        tool_call_args: borrowed
            .tool_call_args
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.clone()))
            .collect(),
        completed_tool_ids: borrowed
            .completed_tool_ids
            .into_iter()
            .map(str::to_owned)
            .collect(),
    };
    let continues_work: Vec<bool> = windowed_messages
        .iter()
        .enumerate()
        .map(|(index, message)| {
            let global_index = window_start + index;
            global_index > 0
                && transcript_message_is_work(visible_messages[global_index - 1])
                && transcript_message_is_work(message)
        })
        .collect();
    let summary_start = if windowed_messages.is_empty() {
        window_start
    } else {
        visible_messages[..=window_start]
            .iter()
            .rposition(|m| m.role == cnx_runtime::Role::User)
            .unwrap_or(window_start)
    };
    let file_summaries = if windowed_messages.is_empty() {
        std::collections::HashMap::new()
    } else {
        crate::file_summary::by_row(&visible_messages[summary_start..window_end], task_state)
    };
    let work_groups = work_group::compute_work_groups(
        &session.id,
        &visible_messages,
        window_start,
        window_end,
        &render_index.completed_tool_ids,
        session_executing,
    );
    let (last_msg_len, last_tool_len) = session
        .messages
        .last()
        .map(|m| {
            (
                m.content.len()
                    + m.reasoning.as_ref().map_or(0, String::len)
                    + m.tool_result.as_ref().map_or(0, |r| r.output.len()),
                m.tool_calls.as_ref().map_or(0, Vec::len),
            )
        })
        .unwrap_or((0, 0));
    CachedTranscriptWindow {
        session_id: session.id.clone(),
        msg_count: session.messages.len(),
        last_msg_len,
        last_tool_len,
        total_visible,
        window_start,
        window_end,
        task_changes_len: task_state.map_or(0, |s| s.file_changes.len()),
        session_executing,
        visible_msg_indices,
        continues_work,
        render_index,
        summary_start,
        file_summaries,
        work_groups,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_transcript_render_index<'a>(
    all_messages: &[&'a Message],
    windowed_messages: &[&'a Message],
) -> TranscriptRenderIndex<'a> {
    let last_message_id = all_messages.last().map(|m| m.id.as_str());
    let mut needed_arg_ids = std::collections::HashSet::new();
    let mut needed_completion_ids = std::collections::HashSet::new();
    for msg in windowed_messages {
        if let Some(tr) = &msg.tool_result {
            needed_arg_ids.insert(tr.tool_call_id.as_str());
        }
        if let Some(calls) = &msg.tool_calls {
            for call in calls {
                needed_completion_ids.insert(call.id.as_str());
            }
        }
    }
    let mut tool_call_args = std::collections::HashMap::with_capacity(needed_arg_ids.len());
    let mut completed_tool_ids =
        std::collections::HashSet::with_capacity(needed_completion_ids.len());
    if !needed_arg_ids.is_empty() || !needed_completion_ids.is_empty() {
        for msg in all_messages.iter().rev() {
            if let Some(calls) = &msg.tool_calls {
                for call in calls {
                    if needed_arg_ids.contains(call.id.as_str()) {
                        tool_call_args
                            .entry(call.id.as_str())
                            .or_insert(&call.arguments);
                    }
                }
            }
            if let Some(tr) = &msg.tool_result {
                if needed_completion_ids.contains(tr.tool_call_id.as_str()) {
                    completed_tool_ids.insert(tr.tool_call_id.as_str());
                }
            }
            if tool_call_args.len() == needed_arg_ids.len()
                && completed_tool_ids.len() == needed_completion_ids.len()
            {
                break;
            }
        }
    }
    TranscriptRenderIndex {
        last_message_id,
        tool_call_args,
        completed_tool_ids,
    }
}

/// Thinking stays on the running label only until this turn produces text or a tool call.
fn reasoning_summary_is_streaming(
    executing: bool,
    is_last: bool,
    content_empty: bool,
    has_tool_call: bool,
) -> bool {
    executing && is_last && content_empty && !has_tool_call
}

struct ToolSummary {
    id_key: SharedString,
    icon: Glyph,
    kind: SharedString,
    detail: SharedString,
    status: SharedString,
    file_path: Option<String>,
    diff_counts: Option<(usize, usize)>,
    is_dark: bool,
    reduced_motion: bool,
    text_size: Pixels,
    chevron_open: Option<bool>,
    chevron_opacity: f32,
    chevron_radians: f32,
    chevron_group: Option<SharedString>,
    emphasis: KindEmphasis,
}

enum KindEmphasis {
    Quiet,
    Running,
    Sweep(SharedString),
}

fn tool_summary_content(summary: &ToolSummary, c: &ThemeColors) -> Div {
    let muted = rgba(c.foreground_subtlest);
    let show_collapsed_diff = summary.chevron_open != Some(true) && summary.diff_counts.is_some();
    div()
        .h_flex()
        .items_center()
        .gap(px(8.))
        .min_w_0()
        .max_w_full()
        .text_size(summary.text_size)
        .child(
            Icon::new(summary.icon)
                .size(px(16.))
                .flex_shrink_0()
                .text_color(muted),
        )
        .child(tool_kind_label(summary, c))
        .when_some(summary.file_path.as_deref(), |row, file_path| {
            row.child(
                div()
                    .min_w_0()
                    .child(crate::brand_icons::file_display_inline(
                        file_path,
                        summary.text_size,
                        true,
                        summary.is_dark,
                        c,
                    )),
            )
        })
        .when(
            summary.file_path.is_none() && !summary.detail.is_empty(),
            |row| {
                row.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(muted)
                        .child(summary.detail.clone()),
                )
            },
        )
        .when(show_collapsed_diff, |row| {
            let (add_n, del_n) = summary.diff_counts.unwrap_or((0, 0));
            let id_base = if summary.id_key.is_empty() {
                "tool-diff"
            } else {
                summary.id_key.as_ref()
            };
            row.child(
                div()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .gap(px(4.))
                    .when(add_n > 0, |d| {
                        d.child(crate::brand_icons::flip_metric_delta(
                            id_base,
                            "+",
                            add_n,
                            c.accent_green,
                            px(12.),
                            summary.reduced_motion,
                        ))
                    })
                    .when(del_n > 0, |d| {
                        d.child(crate::brand_icons::flip_metric_delta(
                            id_base,
                            "-",
                            del_n,
                            c.workflow_error,
                            px(12.),
                            summary.reduced_motion,
                        ))
                    }),
            )
        })
        .when(!summary.status.is_empty(), |row| {
            row.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_color(muted)
                    .child(summary.status.clone()),
            )
        })
        .when(summary.chevron_open.is_some(), |row| {
            let group_hover = if summary.chevron_open == Some(false) {
                summary.chevron_group.clone()
            } else {
                None
            };
            let base_opacity = if summary.chevron_open == Some(true) {
                1.
            } else if group_hover.is_some() {
                0.
            } else {
                summary.chevron_opacity
            };
            row.child(
                div()
                    .flex_shrink_0()
                    .opacity(base_opacity)
                    .when_some(group_hover, |el, group| {
                        el.group_hover(group, |s| s.opacity(1.))
                    })
                    .child(
                        Icon::new(Glyph::ChevronRight)
                            .size(px(16.))
                            .text_color(muted)
                            .rotate(gpui::radians(summary.chevron_radians)),
                    ),
            )
        })
}

fn tool_kind_label(summary: &ToolSummary, colors: &ThemeColors) -> AnyElement {
    match &summary.emphasis {
        KindEmphasis::Quiet => medium_label(summary.kind.clone(), rgba(colors.foreground_subtlest)),
        KindEmphasis::Running => medium_label(summary.kind.clone(), gradient_text_strong(colors)),
        KindEmphasis::Sweep(id) => sweeping_medium_label(
            id.clone(),
            summary.kind.clone(),
            gradient_text_strong(colors),
        ),
    }
}

#[cfg(test)]
fn gradient_glyph_alphas(text: &str, progress: f32) -> Vec<f32> {
    let count = text.chars().count().max(1) as f32;
    (0..text.chars().count())
        .map(|glyph| gradient_text_alpha(progress, (glyph as f32 + 0.5) / count))
        .collect()
}

pub(super) use ui_compact_token_count as compact_token_count;

pub(super) fn estimate_draft_tokens(text: &str) -> usize {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 0;
    }
    let mut ascii_chars = 0usize;
    let mut non_ascii_chars = 0usize;
    for ch in trimmed.chars() {
        if ch.is_ascii() {
            ascii_chars += 1;
        } else {
            non_ascii_chars += 1;
        }
    }
    let est = ascii_chars.div_ceil(4) + (non_ascii_chars * 3).div_ceil(2);
    est.max(1)
}

fn split_md_table_row(line: &str) -> Vec<String> {
    let mut s = line.trim();
    if let Some(rest) = s.strip_prefix('|') {
        s = rest;
    }
    if let Some(rest) = s.strip_suffix('|') {
        s = rest;
    }
    s.split('|').map(|cell| cell.trim().to_string()).collect()
}

fn is_md_table_separator(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.contains('|') || !trimmed.contains('-') {
        return false;
    }
    let mut s = trimmed;
    if let Some(rest) = s.strip_prefix('|') {
        s = rest;
    }
    if let Some(rest) = s.strip_suffix('|') {
        s = rest;
    }
    let mut count = 0usize;
    for cell in s.split('|') {
        count += 1;
        let ct = cell.trim();
        if ct.is_empty()
            || !ct.contains('-')
            || !ct.chars().all(|ch| ch == '-' || ch == ':' || ch == ' ')
        {
            return false;
        }
    }
    count > 0
}

pub(super) fn has_markdown_table(md: &str) -> bool {
    let mut lines = md.lines();
    let Some(mut prev2) = lines.next() else {
        return false;
    };
    let Some(mut prev1) = lines.next() else {
        return false;
    };
    for cur in lines {
        let header = prev2.trim();
        let sep = prev1.trim();
        let row = cur.trim();
        if header.contains('|')
            && is_md_table_separator(sep)
            && !row.is_empty()
            && row.contains('|')
        {
            return true;
        }
        prev2 = prev1;
        prev1 = cur;
    }
    false
}

fn format_delimited_cell(cell: &str, delimiter: char) -> String {
    if cell.contains(delimiter) || cell.contains('"') || cell.contains('\n') || cell.contains('\r')
    {
        format!("\"{}\"", cell.replace('"', "\"\""))
    } else {
        cell.to_string()
    }
}

pub(super) fn extract_first_markdown_table_delimited(md: &str, delimiter: char) -> Option<String> {
    let lines: Vec<&str> = md.lines().collect();
    for i in 0..lines.len().saturating_sub(2) {
        let header = lines[i].trim();
        let sep = lines[i + 1].trim();
        if !header.contains('|') || !is_md_table_separator(sep) {
            continue;
        }
        let header_cells = split_md_table_row(header);
        if header_cells.is_empty() {
            continue;
        }
        let mut rows: Vec<Vec<String>> = vec![header_cells];
        for row_line in &lines[i + 2..] {
            let trimmed = row_line.trim();
            if trimmed.is_empty() || !trimmed.contains('|') {
                break;
            }
            rows.push(split_md_table_row(trimmed));
        }
        if rows.len() < 2 {
            continue;
        }
        let delim_str = delimiter.to_string();
        let out = rows
            .into_iter()
            .map(|r| {
                r.into_iter()
                    .map(|c| format_delimited_cell(&c, delimiter))
                    .collect::<Vec<_>>()
                    .join(&delim_str)
            })
            .collect::<Vec<_>>()
            .join("\n");
        return Some(out);
    }
    None
}

impl Render for PiDesktopApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = match self.theme_preference {
            ThemePreference::Dark => true,
            ThemePreference::Light => false,
            ThemePreference::Auto => matches!(
                window.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        if Theme::global(cx).is_dark() != dark {
            Theme::change(
                if dark {
                    ThemeMode::Dark
                } else {
                    ThemeMode::Light
                },
                Some(window),
                cx,
            );
        }
        let colors = if dark {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        let theme_key = (dark, i32::from(self.preferences.ui_font_size_px));
        if self.caches.last_synced_theme.get() != Some(theme_key) {
            sync_component_theme(&colors, self.ui_text(14.), cx);
            self.caches.last_synced_theme.set(Some(theme_key));
        }
        self.sync_workflow_pane();
        let viewport_width = window.viewport_size().width;
        let compact = header_uses_compact_navigation(viewport_width);
        let sidebar = sidebar_is_visible(self.sidebar.sidebar_visible, viewport_width)
            && !self.settings_ui.show_settings;
        let narrow_review =
            crate::ui_primitives::review_uses_single_column(window.viewport_size().width);
        let workflow_pane = self.workflow_pane_active();
        if self.skill_prompt.prompt_library_open || self.skill_prompt.prompt_history_search_open {
            self.ensure_skill_prompt_inputs(window, cx);
        }
        if self.overlay_ui.pending_mcp_elicitation.is_some() {
            self.ensure_mcp_ui_inputs(window, cx);
        }
        if self.terminal_ui.terminal_visible && self.dev_preview.agent_proc_expanded_id.is_some() {
            self.ensure_dev_preview_inputs(window, cx);
        }
        if self.review_ui.review_visible {
            match self.overlay_ui.right_panel_tab {
                RightPanelTab::GitHub => self.ensure_github_inputs(window, cx),
                RightPanelTab::Preview => self.ensure_dev_preview_inputs(window, cx),
                _ => {}
            }
        }
        let body = if self.settings_ui.show_settings {
            self.ensure_sync_remote_inputs(window, cx);
            self.ensure_policy_hooks_inputs(window, cx);
            self.ensure_mcp_ui_inputs(window, cx);
            self.ensure_skill_prompt_inputs(window, cx);
            self.settings_view(window, &colors, cx)
        } else {
            let _ = workflow_pane;
            if self.is_side_pane_narrow_docked_open(viewport_width) {
                if self.overlay_ui.right_panel_tab == RightPanelTab::GitHub {
                    self.ensure_github_inputs(window, cx);
                } else if self.overlay_ui.right_panel_tab == RightPanelTab::Preview {
                    self.ensure_dev_preview_inputs(window, cx);
                }
                self.sub_views
                    .review_pane_view
                    .clone()
                    .map(|v| v.into_any_element())
                    .unwrap_or_else(|| self.review_view_with_window(Some(window), &colors, cx))
            } else {
                match self.sidebar.selected_nav {
                    "activity" => self.activity_center_view(&colors, cx),
                    "code_review" => self.code_review_view(cx),
                    "skills" => {
                        self.ensure_skill_prompt_inputs(window, cx);
                        self.ensure_sync_remote_inputs(window, cx);
                        self.skills(&colors, cx)
                    }
                    "automations" => {
                        self.ensure_automation_inputs(window, cx);
                        self.automations_view(window, &colors, cx)
                    }
                    "review" => {
                        if self.overlay_ui.right_panel_tab == RightPanelTab::GitHub {
                            self.ensure_github_inputs(window, cx);
                        } else if self.overlay_ui.right_panel_tab == RightPanelTab::Preview {
                            self.ensure_dev_preview_inputs(window, cx);
                        }
                        self.sub_views
                            .review_pane_view
                            .clone()
                            .map(|v| v.into_any_element())
                            .unwrap_or_else(|| {
                                self.review_view_with_window(Some(window), &colors, cx)
                            })
                    }
                    _ => {
                        if !narrow_review && self.aux_ui.split_session_id.is_some() {
                            div()
                                .h_flex()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .h_full()
                                .child(
                                    self.sub_views
                                        .transcript_view
                                        .clone()
                                        .map(|v| v.into_any_element())
                                        .unwrap_or_else(|| self.chat(window, &colors, cx)),
                                )
                                .child(div().w(px(1.)).h_full().bg(rgba(colors.card_border)))
                                .child(self.split_pane_thread(window, &colors, cx))
                                .into_any_element()
                        } else {
                            self.sub_views
                                .transcript_view
                                .clone()
                                .map(|v| v.into_any_element())
                                .unwrap_or_else(|| self.chat(window, &colors, cx))
                        }
                    }
                }
            }
        };
        div()
            .id("pi-workbench")
            .key_context("Desktop")
            .track_focus(&self.scroll_ui.root_focus)
            .on_action(
                cx.listener(|this, _: &NewTask, window, cx| this.new_conversation(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar.sidebar_visible = !this.sidebar.sidebar_visible;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSearch, window, cx| {
                this.open_command_palette(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Settings, _, cx| {
                this.settings_ui.show_settings = !this.settings_ui.show_settings;
                cx.notify();
            }))
            .on_action(
                cx.listener(|this, _: &FocusComposer, window, cx| this.focus_composer(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ToggleReview, window, cx| this.toggle_review(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleBrowserPreview, window, cx| {
                this.toggle_browser_preview_shortcut(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleTerminal, _, cx| this.toggle_terminal(cx)))
            .on_action(
                cx.listener(|this, _: &PasteImage, _, cx| this.paste_image_from_clipboard(cx)),
            )
            .on_action(cx.listener(|this, _: &TogglePlanMode, _, cx| this.toggle_plan_mode(cx)))
            .on_action(
                cx.listener(|this, _: &FindInThread, window, cx| {
                    this.toggle_thread_find(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleShortcutsModal, window, cx| {
                this.toggle_shortcuts_modal(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &TogglePromptHistorySearch, window, cx| {
                    this.toggle_prompt_history_search(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleQuickAsk, _, cx| {
                crate::popout_window::open_quick_ask_window(
                    cx.entity().downgrade(),
                    this.language,
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &ToggleActivityView, _, cx| {
                this.toggle_activity_view_action(cx)
            }))
            .on_action(cx.listener(|this, _: &CycleModelQuick, window, cx| {
                this.cycle_model_quick_action(window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenProjectPicker, window, cx| {
                this.open_project_picker_action(window, cx)
            }))
            .on_action(cx.listener(|this, _: &EditPromptExternal, window, cx| {
                this.edit_prompt_external_action(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ZoomIn, _, cx| this.adjust_ui_zoom_action(Some(1), cx)),
            )
            .on_action(
                cx.listener(|this, _: &ZoomOut, _, cx| this.adjust_ui_zoom_action(Some(-1), cx)),
            )
            .on_action(
                cx.listener(|this, _: &ZoomReset, _, cx| this.adjust_ui_zoom_action(None, cx)),
            )
            .on_action(cx.listener(
                |this, _: &crate::ui_primitives::ToggleDetachTerminal, _, cx| {
                    this.toggle_detach_terminal_action(cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::ui_primitives::ToggleDetachReview, _, cx| {
                    this.toggle_detach_side_pane_action(cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::ui_primitives::FocusNextIsland, window, cx| {
                    this.cycle_workspace_island_focus(1, window, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::ui_primitives::FocusPrevIsland, window, cx| {
                    this.cycle_workspace_island_focus(-1, window, cx);
                },
            ))
            .on_action(cx.listener(|this, _: &EmergencyStop, _, cx| {
                if this.is_executing {
                    this.stop_run(cx);
                }
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                this.native_ui.last_user_activity_at = std::time::Instant::now();
                if event.keystroke.key.eq_ignore_ascii_case("f9") {
                    this.toggle_voice_mute_f9_action(cx);
                    cx.stop_propagation();
                    return;
                }
                if this.handle_numbered_nav_shortcut(event, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                let mods = event.keystroke.modifiers;
                if mods.shift
                    && !mods.alt
                    && !mods.control
                    && !mods.platform
                    && !this.settings_ui.show_settings
                    && this.sidebar.selected_nav == "activity"
                {
                    match event.keystroke.key.as_str() {
                        "up" => {
                            this.activity.activity_status_filter =
                                if this.activity.activity_status_filter == 0 {
                                    4
                                } else {
                                    this.activity.activity_status_filter - 1
                                };
                            cx.notify();
                            cx.stop_propagation();
                            return;
                        }
                        "down" => {
                            this.activity.activity_status_filter =
                                (this.activity.activity_status_filter + 1) % 5;
                            cx.notify();
                            cx.stop_propagation();
                            return;
                        }
                        _ => {}
                    }
                }
                if mods.alt
                    && !mods.control
                    && !mods.platform
                    && this.review_ui.review_visible
                    && this.overlay_ui.right_panel_tab == RightPanelTab::Diff
                {
                    match event.keystroke.key.as_str() {
                        "up" => {
                            this.step_review_hunk(-1, cx);
                            cx.stop_propagation();
                        }
                        "down" => {
                            this.step_review_hunk(1, cx);
                            cx.stop_propagation();
                        }
                        _ => {}
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| {
                if this.ws_ops.clone_repo_open {
                    this.close_clone_repo_modal(window, cx);
                    return;
                }
                if this.aux_ui.shortcuts_modal_open {
                    this.aux_ui.shortcuts_modal_open = false;
                    this.focus_composer(window, cx);
                    cx.notify();
                    return;
                }
                if this.skill_prompt.prompt_history_search_open {
                    this.skill_prompt.prompt_history_search_open = false;
                    this.focus_composer(window, cx);
                    cx.notify();
                    return;
                }
                if this.overlay_ui.palette_open {
                    this.close_command_palette(window, cx);
                    return;
                }
                if this.aux_ui.thread_find_open {
                    this.close_thread_find(cx);
                    this.focus_composer(window, cx);
                    return;
                }
                if this.sidebar.search_open {
                    this.sidebar.search_open = false;
                    this.focus_composer(window, cx);
                    cx.notify();
                    return;
                }
                if !this.sidebar.search_input.read(cx).value().is_empty() {
                    this.sidebar.search_input.update(cx, |input, cx| {
                        input.set_value(String::new(), window, cx);
                    });
                    cx.notify();
                    return;
                }
                if this
                    .sidebar
                    .search_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
                {
                    this.focus_composer(window, cx);
                    return;
                }
                if this.active_pending_approval().is_some() {
                    let sid = this.session.id.clone();
                    this.resolve_tool_approval(
                        &sid,
                        cnx_runtime::ToolApprovalDecision::Deny { reason: None },
                        cx,
                    );
                    return;
                }
                if this.workflow_pane_active() {
                    this.close_workflow_pane(window, cx);
                    return;
                }
                this.review_ui.review_visible = false;
                this.terminal_ui.terminal_visible = false;
                this.auto_state.automation_form = false;
                this.settings_ui.show_settings = false;
                this.focus_composer(window, cx);
            }))
            .relative()
            .size_full()
            .h_flex()
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, window, cx| {
                this.handle_workbench_splitter_mouse_move(ev, window, cx);
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseUpEvent, _, cx| {
                    this.handle_workbench_splitter_mouse_up(cx);
                }),
            )
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseUpEvent, _, cx| {
                    this.handle_workbench_splitter_mouse_up(cx);
                }),
            )
            .on_drop::<gpui::ExternalPaths>(cx.listener(
                |this, paths: &gpui::ExternalPaths, window, cx| {
                    this.handle_dropped_external_paths(&paths.0, window, cx);
                },
            ))
            .bg(rgb(if !self.settings_ui.show_settings {
                colors.sidebar_bg
            } else {
                colors.root_bg
            }))
            .font_family(crate::theme::UI_FONT_FAMILY)
            .text_color(rgb(colors.text_primary))
            .text_size(self.type_scale().body)
            .when(sidebar, |root| {
                root.child(
                    self.sub_views
                        .sidebar_view
                        .clone()
                        .map(|v| v.into_any_element())
                        .unwrap_or_else(|| self.sidebar(&colors, cx)),
                )
                .child(self.sidebar_resize_splitter(cx))
            })
            .child({
                if self.settings_ui.show_settings {
                    div()
                        .v_flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .bg(rgb(colors.root_bg))
                        .when(!self.persistence.storage_error.is_empty(), |root| {
                            root.child(
                                div()
                                    .p_2()
                                    .text_size(px(12.))
                                    .text_color(rgb(colors.workflow_error))
                                    .child(self.persistence.storage_error.clone()),
                            )
                        })
                        .child(
                            div()
                                .h_flex()
                                .items_stretch()
                                .flex_1()
                                .min_h_0()
                                .min_w_0()
                                .child(body),
                        )
                        .into_any_element()
                } else {
                    // ZCode 3-Island Independent Workspace Topology:
                    // Left Column = ConversationIsland + 4px Sky Splitter + TerminalIsland
                    // Right Column = 4px Sky Splitter + Full-Height SidePaneIsland (100% height)
                    let is_dark = Theme::global(cx).is_dark();
                    let inset = px(crate::theme::WORKBENCH_STAGE_INSET_PX);
                    let terminal_docked = self.is_terminal_docked_open();
                    let side_pane_docked = self.is_side_pane_docked_open(viewport_width);

                    let conversation_island = div()
                        .id("workspace-conversation-island")
                        .v_flex()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .bg(rgb(colors.root_bg))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(
                            if (terminal_docked || side_pane_docked)
                                && self.overlay_ui.focused_island_index == 0
                            {
                                gpui::Hsla::from(rgb(splitters::splitter_sky_hex(is_dark)))
                                    .opacity(0.55)
                            } else {
                                rgba(colors.card_border).into()
                            },
                        )
                        .overflow_hidden()
                        .shadow(crate::theme::stage_frame_shadows(is_dark))
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if this.overlay_ui.focused_island_index != 0 {
                                    this.overlay_ui.focused_island_index = 0;
                                    cx.notify();
                                }
                            }),
                        )
                        .child(self.header(window, compact, viewport_width, &colors, cx))
                        .when(!self.persistence.storage_error.is_empty(), |root| {
                            root.child(
                                div()
                                    .p_2()
                                    .text_size(px(12.))
                                    .text_color(rgb(colors.workflow_error))
                                    .child(self.persistence.storage_error.clone()),
                            )
                        })
                        .child(
                            div()
                                .h_flex()
                                .items_stretch()
                                .flex_1()
                                .min_h_0()
                                .min_w_0()
                                .child(body)
                                .when(self.aux_ui.side_chat_open, |root| {
                                    root.child(self.side_chat_drawer(&colors, cx))
                                }),
                        );

                    let left_column = div()
                        .v_flex()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .h_full()
                        .child(conversation_island)
                        .when(terminal_docked, |col| {
                            let vp_h = window.viewport_size().height;
                            let term_island_border: gpui::Hsla =
                                if self.overlay_ui.focused_island_index == 1 {
                                    gpui::Hsla::from(rgb(splitters::splitter_sky_hex(is_dark)))
                                        .opacity(0.55)
                                } else {
                                    rgba(colors.card_border).into()
                                };
                            let terminal_surface = self
                                .sub_views
                                .terminal_view
                                .clone()
                                .map(|v| v.into_any_element())
                                .unwrap_or_else(|| {
                                    self.terminal_drawer(
                                        &colors,
                                        crate::ui_primitives::effective_terminal_drawer_height(
                                            vp_h,
                                            self.preferences.terminal_height_px,
                                        ),
                                        cx,
                                    )
                                });
                            col.child(self.terminal_resize_splitter(vp_h, cx)).child(
                                div()
                                    .id("workspace-terminal-island")
                                    .w_full()
                                    .flex_shrink_0()
                                    .bg(rgb(colors.root_bg))
                                    .rounded(px(12.))
                                    .border_1()
                                    .border_color(term_island_border)
                                    .overflow_hidden()
                                    .shadow(crate::theme::stage_frame_shadows(is_dark))
                                    .child(terminal_surface),
                            )
                        });

                    div()
                        .h_flex()
                        .items_stretch()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .h_full()
                        .py(inset)
                        .pr(inset)
                        .when(!sidebar, |frame| frame.pl(inset))
                        .child(left_column)
                        .when(side_pane_docked, |frame| {
                            let right_w = crate::ui_primitives::effective_right_panel_width(
                                viewport_width,
                                self.preferences.right_panel_width_px,
                            );
                            let side_island_border: gpui::Hsla =
                                if self.overlay_ui.focused_island_index == 2 {
                                    gpui::Hsla::from(rgb(splitters::splitter_sky_hex(is_dark)))
                                        .opacity(0.55)
                                } else {
                                    rgba(colors.card_border).into()
                                };
                            let side_surface = self
                                .sub_views
                                .review_pane_view
                                .clone()
                                .map(|v| v.into_any_element())
                                .unwrap_or_else(|| {
                                    self.review_view_with_window(Some(window), &colors, cx)
                                });
                            frame
                                .child(self.right_panel_resize_splitter(viewport_width, cx))
                                .child(
                                    div()
                                        .id("workspace-side-pane-island")
                                        .w(right_w)
                                        .flex_shrink_0()
                                        .h_full()
                                        .bg(rgb(colors.root_bg))
                                        .rounded(px(12.))
                                        .border_1()
                                        .border_color(side_island_border)
                                        .overflow_hidden()
                                        .shadow(crate::theme::stage_frame_shadows(is_dark))
                                        .child(side_surface),
                                )
                        })
                        .into_any_element()
                }
            })
            .when(self.sidebar.search_open, |root| {
                root.child(self.search_modal(&colors, cx))
            })
            .when(self.overlay_ui.palette_open, |root| {
                root.child(self.command_palette_overlay(&colors, cx))
            })
            .when(self.aux_ui.shortcuts_modal_open, |root| {
                root.child(self.shortcuts_modal_overlay(&colors, cx))
            })
            .when(self.ws_ops.clone_repo_open, |root| {
                root.child(self.clone_repo_modal_overlay(&colors, cx))
            })
            .when(
                self.native_ui.floating_hud_window.is_none()
                    && automation_ui::should_show_floating_stop_bar(
                        self.is_executing,
                        self.native_ui.active_automation_tool.as_ref(),
                    ),
                |root| root.child(self.automation_stop_bar(&colors, cx)),
            )
    }
}

/// Keep gpui-kit controls (Input, Select, Switch and menus) on the same Zai
/// palette as the application-owned GPUI surfaces. Without this projection,
/// those controls silently retain gpui-kit defaults even when the surrounding
/// page has switched theme.
fn sync_component_theme(colors: &ThemeColors, font_size: Pixels, cx: &mut Context<PiDesktopApp>) {
    let mut palette = Theme::global(cx).colors;
    let dark = Theme::global(cx).is_dark();
    let primary = rgb(if dark { 0xffffff } else { 0x000000 });
    let inverse = rgb(if dark { 0x000000 } else { 0xffffff });
    palette.background = rgb(colors.root_bg).into();
    palette.foreground = rgb(colors.text_primary).into();
    palette.border = rgba(colors.settings_border).into();
    palette.input = rgba(colors.settings_border).into();
    palette.sidebar = rgb(colors.sidebar_bg).into();
    palette.sidebar_foreground = palette.foreground;
    palette.primary = primary.into();
    palette.primary_foreground = inverse.into();
    palette.primary_hover = primary.alpha(0.8).into();
    palette.primary_active = palette.primary_hover;
    palette.button_primary = palette.primary;
    palette.button_primary_foreground = palette.primary_foreground;
    palette.button_primary_hover = palette.primary_hover;
    palette.button_primary_active = palette.primary_active;
    palette.button = rgb(colors.card_bg).into();
    palette.button_foreground = palette.foreground;
    palette.button_hover = rgba(colors.hover).into();
    palette.button_active = rgba(colors.selected).into();
    // Ghost buttons use the secondary interaction tokens; keep hover one step
    // lighter than the persistent selected surface, matching the Zai theme.
    palette.secondary_hover = rgba(colors.hover).into();
    palette.secondary_active = rgba(colors.selected).into();
    palette.button_secondary_hover = palette.secondary_hover;
    palette.button_secondary_active = palette.secondary_active;
    palette.switch = primary.alpha(0.3).into();
    palette.switch_thumb = inverse.into();
    palette.muted_foreground = rgba(colors.foreground_subtle).into();
    palette.popover = rgb(colors.card_bg).into();
    palette.popover_foreground = palette.foreground;
    palette.ring = rgba(colors.dock_border_active).into();
    palette.list = palette.popover;
    palette.accent = rgb(colors.menu_hover).into();
    palette.accent_foreground = palette.foreground;
    palette.list_hover = rgb(colors.menu_hover).into();
    palette.list_active = palette.list_hover;
    if Theme::global(cx).colors == palette && Theme::global(cx).font_size == font_size {
        return;
    }
    // update reconciles component tokens and the Base theme, unlike global_mut.
    Theme::update(cx, |theme| {
        theme.colors = palette;
        theme.font_size = font_size;
    });
}

pub(crate) use presentation::compute_context_heavy_items;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThreadOutlineItem {
    pub turn_number: usize,
    pub message_id: String,
    pub preview: String,
    pub pinned: bool,
    pub has_checkpoint: bool,
}

pub(crate) fn build_thread_outline_items(
    session: &Session,
    checkpoint_turn_ids: &HashSet<String>,
) -> Vec<ThreadOutlineItem> {
    let mut out = Vec::new();
    let mut turn_number = 0usize;
    for msg in &session.messages {
        if msg.role != cnx_runtime::Role::User {
            continue;
        }
        turn_number += 1;
        let raw_line = msg
            .content
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim();
        let preview = if raw_line.is_empty() {
            "(empty)".to_string()
        } else if raw_line.chars().count() > 72 {
            format!("{}…", raw_line.chars().take(72).collect::<String>())
        } else {
            raw_line.to_string()
        };
        out.push(ThreadOutlineItem {
            turn_number,
            message_id: msg.id.clone(),
            preview,
            pinned: msg.pinned,
            has_checkpoint: checkpoint_turn_ids.contains(&msg.id),
        });
    }
    out
}

pub(crate) fn message_matches_thread_filter(
    msg: &cnx_runtime::Message,
    filter: ThreadViewFilter,
    pinned_ids: &[String],
) -> bool {
    match filter {
        ThreadViewFilter::All => true,
        ThreadViewFilter::PinnedOnly => msg.pinned || pinned_ids.iter().any(|id| id == &msg.id),
        ThreadViewFilter::CodeOnly => {
            msg.content.contains("```")
                || msg
                    .tool_result
                    .as_ref()
                    .is_some_and(|t| t.is_error || t.output.contains('\n'))
        }
    }
}

pub(crate) fn generate_local_session_title(session: &Session) -> Option<String> {
    let first_user = session
        .messages
        .iter()
        .find(|m| m.role == cnx_runtime::Role::User && !m.content.trim().is_empty())?;
    let cleaned = cnx_protocol::clean_session_title_text(&first_user.content, 48);
    (!cleaned.is_empty()).then_some(cleaned)
}

#[cfg(test)]
mod tests {
    use super::{
        assistant_heading_size, assistant_heading_weight, assistant_message_is_streaming,
        assistant_stream_motion, assistant_table_frame, assistant_table_header_weight,
        automation_grid_columns, automation_schedule_label, chat_content_width, civil_day_number,
        clean_reasoning_line, compact_header_actions_width, compact_header_controls_fit,
        compact_token_count, compute_transcript_window, conversation_composer_width,
        empty_greeting, error_banner_tone, execute_command_key, execute_command_limit,
        execute_command_overflows, execute_command_text_width, extract_live_reasoning_preview,
        extract_reasoning_digest, format_message_time, format_reasoning_duration,
        gradient_glyph_alphas, gradient_text_alpha, greeting_slot, header_uses_compact_navigation,
        message_action_fade_ms, message_actions_are_revealed, next_greeting_delay_ms,
        parse_slash_command, raw_tool_output_font_size, raw_tool_output_presentation,
        reasoning_follow_after_wheel, reasoning_roll_enter, reasoning_roll_exit,
        reasoning_scroll_at_bottom, reasoning_scroll_mask, reasoning_streaming_summary_is_shown,
        reasoning_streaming_summary_line, reasoning_summary_is_overflowing,
        reasoning_summary_is_streaming, reasoning_summary_row_width, reasoning_summary_scroll_left,
        reasoning_summary_text_budget, replace_reasoning_roll, resolve_greeting_font_size,
        resolve_queued_summary_playback, settle_reasoning_roll, sidebar_is_visible,
        skills_list_surface, split_pane_content_width, split_user_input_epilogue,
        summary_disclosure_is_visible, sync_reasoning_summary_roll, terminal_summary_hides_detail,
        tool_output_chrome, tool_summary_copy, transcript_content_width,
        transcript_message_is_work, transcript_row_top, transcript_turn_padding,
        trim_epilogue_lead, user_message_bubble_width, user_message_content_is_expandable,
        user_message_line_height, visible_reasoning_summary, CivilTime, ErrorBannerTone, Glyph,
        GreetingSlot, ReasoningSummaryRoll, SlashCommand, ThemeColors, ToolKindLabel,
        ToolSummaryPhase, ASSISTANT_BLOCK_GAP_REM, ASSISTANT_CODE_FONT, ASSISTANT_CODE_RADIUS,
        ASSISTANT_HEADING_PADDING_BOTTOM, ASSISTANT_HEADING_PADDING_TOP,
        ASSISTANT_TABLE_CELL_PADDING_Y, ASSISTANT_TABLE_RADIUS, DRAFT_SUGGESTED_PROMPTS,
        SIDEBAR_HIDE_BREAKPOINT, SIDEBAR_HISTORY_ROW_HEIGHT, SIDEBAR_NAV_RADIUS,
        SIDEBAR_NAV_ROW_HEIGHT, SIDEBAR_NAV_TO_TASKS_GAP, SIDEBAR_WIDTH,
        SUMMARY_ROLL_DRIFT_SKIP_MS, SUMMARY_ROLL_TOTAL_MS,
    };
    use cnx_runtime::Role;
    use gpui_kit::base::LengthExt;
    use gpui_kit::{px, relative, rgb, FlexDirection, Hsla, Overflow, Styled};

    #[test]
    fn composer_insets_stay_fixed_when_interface_rem_size_changes() {
        for empty in [false, true] {
            let mut dock = super::composer_dock(empty);
            let mut column = super::composer_column(px(672.), empty);
            for rem_size in 12..=20 {
                let rem = px(rem_size as f32);
                let inset = if empty {
                    dock.style().padding.left
                } else {
                    column.style().padding.left
                };
                assert_eq!(inset.unwrap().to_pixels(px(480.).into(), rem), px(16.));
                let bottom = dock.style().padding.bottom;
                assert_eq!(bottom, (!empty).then(|| px(16.).into()));
            }
            assert_eq!(dock.style().padding.left, empty.then(|| px(16.).into()));
            assert_eq!(
                column.style().padding.left,
                (!empty).then(|| px(16.).into())
            );
            assert_eq!(column.style().max_size.width, Some(px(672.).into()));
            assert_eq!(dock.style().flex_shrink, Some(0.));
            assert_eq!(column.style().flex_shrink, Some(0.));
            assert_eq!(column.style().min_size.width, Some(px(0.).into()));
        }
    }

    #[test]
    fn draft_bottom_dock_keeps_one_fixed_gap_and_natural_content_height() {
        let mut dock = super::draft_bottom_dock();
        let style = dock.style();
        assert_eq!(style.size.width, Some(relative(1.).into()));
        assert_eq!(style.min_size.width, Some(px(0.).into()));
        assert_eq!(style.flex_direction, Some(FlexDirection::Column));
        assert_eq!(style.flex_shrink, Some(0.));
        assert_eq!(style.margin.top, Some(px(12.).into()));
        assert!(style.size.height.is_none());
        assert!(style.max_size.height.is_none());
        assert!(style.overflow.y.is_none());
        assert!(style.padding.top.is_none());
        assert!(style.gap.height.is_none());
        for rem in 12..=20 {
            assert_eq!(
                style
                    .margin
                    .top
                    .unwrap()
                    .to_pixels(px(640.).into(), px(rem as f32)),
                Some(px(12.))
            );
        }
    }

    #[test]
    fn composer_surface_spacing_is_fixed_without_resizing_the_editor() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            let mut surface = super::composer_input_surface(&colors);
            let style = surface.style();
            assert_eq!(style.size.width, Some(relative(1.).into()));
            assert_eq!(style.min_size.width, Some(px(0.).into()));
            assert_eq!(style.flex_direction, Some(FlexDirection::Column));
            assert_eq!(style.overflow.x, Some(Overflow::Hidden));
            assert_eq!(style.overflow.y, Some(Overflow::Hidden));
            assert_eq!(style.corner_radii.top_left, Some(px(16.).into()));
            assert_eq!(style.background, Some(gpui_kit::rgb(colors.dock_bg).into()));
            assert_eq!(
                style.border_color,
                Some(gpui_kit::rgba(colors.dock_border).into())
            );
            assert!(style.size.height.is_none());
            assert!(style.text.font_size.is_none());
            for rem in 12..=20 {
                for inset in [
                    style.padding.left,
                    style.padding.right,
                    style.padding.top,
                    style.padding.bottom,
                    style.gap.width,
                    style.gap.height,
                ] {
                    assert_eq!(
                        inset.unwrap().to_pixels(px(480.).into(), px(rem as f32)),
                        px(12.)
                    );
                }
            }
        }
    }

    #[test]
    fn composer_context_header_keeps_reference_padding_and_wraps() {
        let mut header = super::composer_context_header();
        let style = header.style();
        assert_eq!(style.min_size.width, Some(px(0.).into()));
        assert_eq!(style.flex_wrap, Some(gpui_kit::FlexWrap::Wrap));
        assert_eq!(style.gap.width, Some(px(0.).into()));
        assert_eq!(style.gap.height, Some(px(0.).into()));
        assert!(style.size.height.is_none());
        for rem in 12..=20 {
            for inset in [
                style.padding.left,
                style.padding.right,
                style.padding.top,
                style.padding.bottom,
            ] {
                assert_eq!(
                    inset.unwrap().to_pixels(px(480.).into(), px(rem as f32)),
                    px(6.)
                );
            }
        }
    }

    #[test]
    fn composer_workspace_frame_keeps_reference_insets_and_width_limit() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for label in ["选择项目", "Select Project"] {
                let mut button = super::composer_workspace_button(label, px(20.), &colors);
                let style = button.style();
                assert_eq!(style.size.height, Some(px(28.).into()));
                assert!(style.size.width.is_none());
                assert_eq!(style.min_size.width, Some(px(0.).into()));
                assert_eq!(style.max_size.width, Some(px(240.).into()));
                assert_eq!(style.border_widths.left, Some(px(1.).into()));
                for rem in 12..=20 {
                    assert_eq!(
                        style
                            .padding
                            .left
                            .unwrap()
                            .to_pixels(px(480.).into(), px(rem as f32)),
                        px(12.)
                    );
                    assert_eq!(
                        style
                            .padding
                            .right
                            .unwrap()
                            .to_pixels(px(480.).into(), px(rem as f32)),
                        px(8.)
                    );
                }
            }
        }
    }

    #[test]
    fn composer_workspace_text_scales_without_changing_fixed_spacing() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for label in ["选择项目", "Select Project"] {
                for size in 12..=20 {
                    let mut content =
                        super::composer_workspace_content(label, px(size as f32), &colors);
                    let style = content.style();
                    assert_eq!(style.text.font_size, Some(px(size as f32).into()));
                    assert_eq!(style.text.line_height, Some(relative(1.625)));
                    assert_eq!(style.gap.width, Some(px(4.).into()));
                    assert_eq!(style.min_size.width, Some(px(0.).into()));
                    assert_eq!(
                        style.text.color,
                        Some(gpui_kit::rgb(colors.text_primary).into())
                    );
                }
            }
        }
    }

    #[test]
    fn skills_list_keeps_its_natural_height_for_the_parent_scroll_region() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            let mut list = skills_list_surface(&colors);
            let style = list.style();
            assert_eq!(style.flex_shrink, Some(0.));
            assert_eq!(style.flex_direction, Some(FlexDirection::Column));
            assert_eq!(style.size.width, Some(relative(1.).into()));
            assert_eq!(style.min_size.width, Some(px(0.).into()));
            assert!(style.size.height.is_none());
            assert!(style.max_size.height.is_none());
            assert_eq!(style.overflow.x, Some(Overflow::Hidden));
            assert_eq!(style.overflow.y, Some(Overflow::Hidden));
        }
    }

    #[test]
    fn sidebar_visibility_and_chat_width_share_the_820px_breakpoint() {
        assert!(!sidebar_is_visible(false, px(1180.)));
        assert!(!sidebar_is_visible(true, px(819.)));
        assert!(sidebar_is_visible(true, px(820.)));
        assert_eq!(chat_content_width(px(1180.), true, false, false), px(912.));
        assert_eq!(chat_content_width(px(1180.), true, true, false), px(492.));
        assert_eq!(chat_content_width(px(1179.), true, true, true), px(911.));
        assert_eq!(chat_content_width(px(819.), true, false, true), px(819.));
    }

    #[test]
    fn split_pane_halves_the_conversation_width() {
        assert_eq!(split_pane_content_width(px(912.), true, false), px(455.5));
        assert_eq!(split_pane_content_width(px(912.), false, false), px(912.));
        assert_eq!(split_pane_content_width(px(912.), true, true), px(912.));
        assert_eq!(split_pane_content_width(px(0.), true, false), px(0.));
    }

    #[test]
    fn compact_header_keeps_all_navigation_targets_at_minimum_width() {
        assert!(header_uses_compact_navigation(px(819.)));
        assert!(!header_uses_compact_navigation(px(820.)));
        // Five 28px targets and four 8px gaps.
        assert_eq!(compact_header_actions_width(), px(172.));
        assert!(compact_header_controls_fit(px(480.)));
        assert!(!compact_header_controls_fit(px(360.)));
    }

    #[test]
    fn header_title_cluster_shrinks_and_context_pills_clip() {
        let mut title = super::header_title_cluster();
        let style = title.style();
        assert_eq!(style.flex_grow, Some(1.));
        assert_eq!(style.flex_shrink, Some(1.));
        assert_eq!(style.min_size.width, Some(px(0.).into()));
        assert_eq!(style.flex_direction, Some(FlexDirection::Row));
        assert_eq!(style.overflow.x, Some(Overflow::Hidden));
        assert_eq!(style.overflow.y, Some(Overflow::Hidden));

        let mut pills = super::header_context_pill_row();
        let pills_style = pills.style();
        assert_eq!(pills_style.flex_shrink, Some(1.));
        assert_eq!(pills_style.min_size.width, Some(px(0.).into()));
        assert_eq!(pills_style.overflow.x, Some(Overflow::Hidden));
        assert_eq!(pills_style.overflow.y, Some(Overflow::Hidden));
    }

    #[test]
    fn header_chrome_keeps_action_labels_clear_of_status_pills() {
        // 1440px and 1366px laptops with 268px sidebar keep active Git branch &
        // Worktree handoff context pills visible alongside decluttered thread actions.
        let typical = super::header_chrome(px(1440.) - super::SIDEBAR_WIDTH, false);
        assert!(typical.sandbox_pill);
        assert!(typical.secondary_actions);
        assert!(typical.context_pills);

        let laptop = super::header_chrome(px(1366.) - super::SIDEBAR_WIDTH, false);
        assert!(laptop.secondary_actions);
        assert!(laptop.sandbox_pill);
        assert!(laptop.context_pills);

        // Full HD with the sidebar fits the context pills beside the actions.
        let wide = super::header_chrome(px(1920.) - super::SIDEBAR_WIDTH, false);
        assert!(wide.context_pills && wide.secondary_actions && wide.sandbox_pill);

        // Narrow compact header: optional pills and the long labels drop out
        // so the 480px navigation contract is not crowded over.
        let narrow = super::header_chrome(px(480.), true);
        assert!(!narrow.context_pills);
        assert!(!narrow.secondary_actions);
        assert!(!narrow.sandbox_pill);
        assert!(super::compact_header_controls_fit(px(480.)));
    }

    #[test]
    fn tool_summaries_follow_the_reference_row() {
        let command = serde_json::json!({"command": "ls\n-la", "timeout_secs": 60});
        let running = tool_summary_copy("bash", Some(&command), ToolSummaryPhase::Running);
        assert_eq!(running.icon, Glyph::SquareTerminal);
        assert_eq!(
            running.kind,
            ToolKindLabel::Localized("正在执行", "Running")
        );
        assert_eq!(running.detail, "ls -la");
        assert!(running.status.is_none());

        let done = tool_summary_copy("bash", Some(&command), ToolSummaryPhase::Done);
        assert_eq!(done.kind, ToolKindLabel::Localized("终端", "Terminal"));
        assert!(done.status.is_none());

        let failed = tool_summary_copy(
            "read_file",
            Some(&serde_json::json!({"path": "src/main.rs"})),
            ToolSummaryPhase::Failed,
        );
        assert_eq!(failed.icon, Glyph::Search);
        assert_eq!(failed.kind, ToolKindLabel::Localized("读取", "Read"));
        assert_eq!(failed.detail, "src/main.rs");
        assert_eq!(failed.status, Some(("执行失败", "Failed")));

        let editing = tool_summary_copy(
            "edit_file",
            Some(&serde_json::json!({"path": "a.rs"})),
            ToolSummaryPhase::Running,
        );
        assert_eq!(editing.icon, Glyph::FilePen);
        assert_eq!(
            editing.kind,
            ToolKindLabel::Localized("正在编辑", "Editing")
        );

        let search = tool_summary_copy(
            "grep",
            Some(&serde_json::json!({"pattern": "foo"})),
            ToolSummaryPhase::Done,
        );
        assert_eq!(search.kind, ToolKindLabel::Localized("搜索", "Search"));
        assert_eq!(search.detail, "foo");
        assert!(search.status.is_none());

        let generic = tool_summary_copy(
            "calc",
            Some(&serde_json::json!({"action": "sum"})),
            ToolSummaryPhase::Done,
        );
        assert_eq!(generic.icon, Glyph::Calculator);
        assert_eq!(generic.kind, ToolKindLabel::Raw("calc".into()));
        assert_eq!(generic.detail, "sum");
        assert_eq!(generic.status, Some(("已执行", "Completed")));

        let stopped = tool_summary_copy("office", None, ToolSummaryPhase::Stopped);
        assert_eq!(stopped.icon, Glyph::File);
        assert_eq!(stopped.status, Some(("已停止", "Stopped")));

        let unknown = tool_summary_copy("custom", None, ToolSummaryPhase::Running);
        assert_eq!(unknown.icon, Glyph::Wrench);
        assert_eq!(unknown.status, Some(("执行中", "Running")));

        assert!(reasoning_summary_is_streaming(true, true, true, false));
        assert!(!reasoning_summary_is_streaming(true, true, false, false));
        assert!(!reasoning_summary_is_streaming(true, true, true, true));
        assert!(!reasoning_summary_is_streaming(false, true, true, false));
    }

    #[test]
    fn message_times_follow_the_locale_calendar() {
        let now = CivilTime {
            year: 2026,
            month: 3,
            day: 1,
            hour: 15,
            minute: 0,
            second: 0,
        };
        let today = CivilTime {
            hour: 14,
            minute: 5,
            ..now
        };
        assert_eq!(format_message_time(today, now, true), "14:05");
        assert_eq!(format_message_time(today, now, false), "02:05 PM");
        assert_eq!(
            format_message_time(
                CivilTime {
                    hour: 0,
                    minute: 0,
                    ..today
                },
                now,
                false
            ),
            "12:00 AM"
        );
        assert_eq!(
            format_message_time(
                CivilTime {
                    hour: 12,
                    minute: 0,
                    ..today
                },
                now,
                false
            ),
            "12:00 PM"
        );
        let yesterday = CivilTime {
            year: 2026,
            month: 2,
            day: 28,
            hour: 9,
            minute: 7,
            second: 0,
        };
        assert_eq!(format_message_time(yesterday, now, true), "昨天 09:07");
        assert_eq!(
            format_message_time(yesterday, now, false),
            "Yesterday 09:07 AM"
        );
        let earlier = CivilTime {
            day: 2,
            ..yesterday
        };
        assert_eq!(format_message_time(earlier, now, true), "2/2 09:07");
        assert_eq!(format_message_time(earlier, now, false), "2/2, 09:07 AM");
        let last_year = CivilTime {
            year: 2025,
            month: 1,
            day: 3,
            hour: 9,
            minute: 7,
            second: 0,
        };
        assert_eq!(format_message_time(last_year, now, true), "2025/1/3 09:07");
        assert_eq!(
            format_message_time(last_year, now, false),
            "1/3/2025, 09:07 AM"
        );
        assert_eq!(
            civil_day_number(CivilTime {
                year: 1970,
                month: 1,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0,
            }),
            0
        );
    }

    #[test]
    fn reasoning_chevron_appears_on_hover_or_when_open() {
        assert!(!summary_disclosure_is_visible(false, false));
        assert!(summary_disclosure_is_visible(false, true));
        assert!(summary_disclosure_is_visible(true, false));
        assert!(summary_disclosure_is_visible(true, true));
    }

    #[test]
    fn collapsed_reasoning_summary_scrolls_the_full_line_to_its_end() {
        assert!(!reasoning_streaming_summary_is_shown(false, false));
        assert!(!reasoning_streaming_summary_is_shown(true, true));
        assert!(reasoning_streaming_summary_is_shown(true, false));

        let alpha = reasoning_streaming_summary_line("alpha\n \n\t").unwrap();
        assert_eq!(alpha.text, "alpha");
        assert_eq!(alpha.index, 0);
        let second = reasoning_streaming_summary_line("a\r\nb\r").unwrap();
        assert_eq!(second.text, "b");
        assert_eq!(second.index, 1);
        assert_eq!(reasoning_streaming_summary_line("a\rb").unwrap().text, "b");
        assert_eq!(
            reasoning_streaming_summary_line("  padded  ").unwrap().text,
            "padded"
        );
        assert!(reasoning_streaming_summary_line("\r\n").is_none());

        assert_eq!(reasoning_summary_row_width(px(912.)), px(768.));
        assert_eq!(reasoning_summary_row_width(px(480.)), px(432.));
        assert_eq!(reasoning_summary_row_width(px(1180.)), px(848.));
        assert_eq!(reasoning_summary_row_width(px(447.)), px(415.));
        assert_eq!(reasoning_summary_row_width(px(448.)), px(400.));
        assert_eq!(reasoning_summary_row_width(px(767.)), px(719.));
        assert_eq!(reasoning_summary_row_width(px(768.)), px(720.));
        assert_eq!(reasoning_summary_row_width(px(0.)), px(0.));
        assert_eq!(
            reasoning_summary_text_budget(px(200.), px(40.), px(8.)),
            px(88.)
        );
        assert_eq!(
            reasoning_summary_text_budget(px(70.), px(20.), px(10.)),
            px(0.)
        );

        let per_char = |text: &str| px(text.chars().count() as f32);
        let fitted = visible_reasoning_summary("newest tail", None, px(11.), per_char).unwrap();
        assert_eq!(fitted.text, "newest tail");
        assert_eq!(fitted.client_width, px(11.));
        assert_eq!(fitted.scroll_left, px(0.));
        assert!(!fitted.masked);
        let scrolled = visible_reasoning_summary("newest tail", None, px(4.), per_char).unwrap();
        assert_eq!(scrolled.text, "newest tail");
        assert_eq!(scrolled.client_width, px(4.));
        assert_eq!(scrolled.scroll_left, px(7.));
        assert!(scrolled.masked);
        let partial = visible_reasoning_summary("ééé", None, px(1.), per_char).unwrap();
        assert_eq!(partial.text, "ééé");
        assert_eq!(partial.client_width, px(1.));
        assert_eq!(partial.scroll_left, px(2.));
        assert!(partial.masked);
        let wider = visible_reasoning_summary("ab", None, px(1.), |text| {
            px(text.chars().count() as f32 * 2.)
        })
        .unwrap();
        assert_eq!(wider.text, "ab");
        assert_eq!(wider.client_width, px(1.));
        assert_eq!(wider.scroll_left, px(3.));
        assert!(wider.masked);
        let squeezed = visible_reasoning_summary("keep", None, px(0.), per_char).unwrap();
        assert_eq!(squeezed.text, "keep");
        assert_eq!(squeezed.client_width, px(0.));
        assert_eq!(squeezed.scroll_left, px(4.));
        assert!(squeezed.masked);
        assert!(visible_reasoning_summary("", None, px(8.), per_char).is_none());
        let within_slop = visible_reasoning_summary("abcd", None, px(3.5), per_char).unwrap();
        assert_eq!(within_slop.client_width, px(3.5));
        assert_eq!(within_slop.scroll_left, px(0.5));
        assert!(!within_slop.masked);
        assert!(!reasoning_summary_is_overflowing(px(11.), px(10.)));
        assert!(reasoning_summary_is_overflowing(px(11.01), px(10.)));
        assert_eq!(reasoning_summary_scroll_left(px(40.), px(10.)), px(30.));
        assert_eq!(reasoning_summary_scroll_left(px(4.), px(10.)), px(0.));
    }

    #[test]
    fn reasoning_scroll_mask_follows_the_one_pixel_edges() {
        assert_eq!(reasoning_scroll_mask(0., 0.), (false, false));
        assert_eq!(reasoning_scroll_mask(0., 1.), (false, false));
        assert_eq!(reasoning_scroll_mask(0., 100.), (false, true));
        assert_eq!(reasoning_scroll_mask(1., 100.), (false, true));
        assert_eq!(reasoning_scroll_mask(1.1, 100.), (true, true));
        assert_eq!(reasoning_scroll_mask(99., 100.), (true, false));
        assert_eq!(reasoning_scroll_mask(98.9, 100.), (true, true));
    }

    #[test]
    fn reasoning_follow_releases_beyond_two_pixels_and_relocks_at_the_end() {
        assert!(reasoning_scroll_at_bottom(100., 100.));
        assert!(reasoning_scroll_at_bottom(98., 100.));
        assert!(!reasoning_scroll_at_bottom(97.9, 100.));
        assert!(!reasoning_follow_after_wheel(100., 100., 3.));
        assert!(reasoning_follow_after_wheel(100., 100., 2.));
        assert!(reasoning_follow_after_wheel(90., 100., -12.));
        assert!(!reasoning_follow_after_wheel(90., 100., -7.));
    }

    #[test]
    fn reasoning_summary_holds_a_line_before_playing_the_next() {
        let start = std::time::Instant::now();
        let at = |millis: u64| start + std::time::Duration::from_millis(millis);
        let mut state = ReasoningSummaryRoll {
            line_index: 0,
            generation: 0,
            incoming: "first".into(),
            outgoing: None,
            pending: Vec::new(),
            hold_until: None,
        };
        assert!(sync_reasoning_summary_roll(&mut state, 0, "first more", at(0), true).is_none());
        assert_eq!(state.incoming, "first more");
        assert!(state.outgoing.is_none());
        assert_eq!(state.generation, 0);

        let hold = sync_reasoning_summary_roll(&mut state, 1, "second", at(10), true).unwrap();
        assert_eq!(hold, at(10 + SUMMARY_ROLL_TOTAL_MS));
        assert_eq!(state.incoming, "second");
        assert_eq!(state.outgoing.as_deref(), Some("first more"));
        assert_eq!(state.generation, 1);

        assert_eq!(
            sync_reasoning_summary_roll(&mut state, 1, "second more", at(20), true),
            Some(hold)
        );
        assert_eq!(state.incoming, "second more");
        assert!(state.pending.is_empty());

        sync_reasoning_summary_roll(&mut state, 2, "third", at(30), true);
        sync_reasoning_summary_roll(&mut state, 3, "fourth", at(40), true);
        sync_reasoning_summary_roll(&mut state, 4, "fifth", at(50), true);
        sync_reasoning_summary_roll(&mut state, 4, "fifth more", at(60), true);
        assert_eq!(
            state
                .pending
                .iter()
                .map(|item| (item.line_index, item.text.as_str()))
                .collect::<Vec<_>>(),
            vec![(2, "third"), (4, "fifth more")]
        );
        assert_eq!(state.incoming, "second more");

        assert!(settle_reasoning_roll(
            &mut state,
            at(10 + SUMMARY_ROLL_TOTAL_MS)
        ));
        assert_eq!(state.incoming, "third");
        assert_eq!(state.outgoing.as_deref(), Some("second more"));
        assert_eq!(state.pending.len(), 1);

        let mut late = ReasoningSummaryRoll {
            line_index: 0,
            generation: 0,
            incoming: "a".into(),
            outgoing: None,
            pending: Vec::new(),
            hold_until: None,
        };
        sync_reasoning_summary_roll(&mut late, 1, "b", at(0), true);
        sync_reasoning_summary_roll(&mut late, 2, "c", at(10), true);
        sync_reasoning_summary_roll(&mut late, 3, "d", at(20), true);
        sync_reasoning_summary_roll(
            &mut late,
            4,
            "e",
            at(SUMMARY_ROLL_TOTAL_MS + SUMMARY_ROLL_DRIFT_SKIP_MS + 1),
            true,
        );
        assert_eq!(late.incoming, "e");
        assert!(late.pending.is_empty());
        assert_eq!(late.outgoing.as_deref(), Some("b"));

        let queued = state.pending.clone();
        let pair = [queued[0].clone(), queued[0].clone()];
        assert_eq!(
            resolve_queued_summary_playback(&pair, SUMMARY_ROLL_DRIFT_SKIP_MS).len(),
            2
        );
        assert_eq!(
            resolve_queued_summary_playback(&pair, SUMMARY_ROLL_DRIFT_SKIP_MS + 1).len(),
            1
        );

        replace_reasoning_roll(&mut state, 9, "snapped");
        assert_eq!(state.incoming, "snapped");
        assert!(state.outgoing.is_none());
        assert!(state.pending.is_empty());
        assert!(state.hold_until.is_none());

        let per_char = |text: &str| px(text.chars().count() as f32);
        let visible =
            visible_reasoning_summary("held line", Some("older"), px(4.), per_char).unwrap();
        assert_eq!(visible.text, "held line");
        assert_eq!(visible.client_width, px(4.));
        assert_eq!(visible.scroll_left, px(5.));
        assert_eq!(visible.outgoing.as_deref(), Some("older"));
        assert_eq!(visible.outgoing_scroll_left, px(1.));
        assert!(visible.masked);
        let short_incoming =
            visible_reasoning_summary("ab", Some("older line"), px(10.), per_char).unwrap();
        assert_eq!(short_incoming.text, "ab");
        assert_eq!(short_incoming.client_width, px(2.));
        assert_eq!(short_incoming.scroll_left, px(0.));
        assert_eq!(short_incoming.outgoing.as_deref(), Some("older line"));
        assert_eq!(short_incoming.outgoing_scroll_left, px(8.));
        assert!(short_incoming.masked);

        assert_eq!(reasoning_roll_enter(0.0), (0.8, 0.0));
        assert_eq!(reasoning_roll_enter(1.0), (0.0, 1.0));
        assert_eq!(reasoning_roll_exit(0.0), (0.0, 1.0));
        assert_eq!(reasoning_roll_exit(1.0), (-0.8, 0.0));
    }

    #[test]
    fn running_labels_follow_the_gradient_sweep() {
        assert_eq!(gradient_text_alpha(0.0, 0.5), 1.0);
        assert_eq!(gradient_text_alpha(0.5, 0.5), 1.0);
        assert!((gradient_text_alpha(0.25, 0.5) - 0.22).abs() < 0.001);
        assert!((gradient_text_alpha(0.125, 0.0) - 0.22).abs() < 0.001);
        assert!((gradient_text_alpha(0.375, 1.0) - 0.22).abs() < 0.001);

        let sweeping = gradient_glyph_alphas("正在思考", 0.25);
        assert!(sweeping[1] < sweeping[0]);
        assert!(sweeping[2] < sweeping[3]);
        assert!(sweeping.iter().all(|alpha| (0.22..=1.0).contains(alpha)));
        assert!(gradient_glyph_alphas("正在思考", 0.0)
            .iter()
            .all(|alpha| *alpha == 1.0));
        assert!(gradient_glyph_alphas("Thinking", 0.5)
            .iter()
            .all(|alpha| *alpha == 1.0));
    }

    #[test]
    fn reasoning_duration_digest_and_live_preview_format_cleanly() {
        assert_eq!(format_reasoning_duration(None, true), "持续了几秒");
        assert_eq!(format_reasoning_duration(Some(420), true), "<1 秒");
        assert_eq!(format_reasoning_duration(Some(3240), true), "3.2 秒");
        assert_eq!(format_reasoning_duration(Some(14_600), false), "15s");
        assert_eq!(format_reasoning_duration(Some(75_000), true), "1 分 15 秒");

        assert_eq!(
            clean_reasoning_line("### **Inspecting `desktop` files**"),
            "Inspecting desktop files"
        );
        assert_eq!(
            extract_reasoning_digest("first line\n**Checking directory**\nmore details", 48)
                .as_deref(),
            Some("Checking directory")
        );
        assert_eq!(
            extract_live_reasoning_preview("a\n\n- **b**\nc\nd", 3),
            "b\nc\nd"
        );
    }

    #[test]
    fn message_actions_reveal_on_hover_or_focus_within() {
        assert!(!message_actions_are_revealed(false, false));
        assert!(message_actions_are_revealed(true, false));
        assert!(message_actions_are_revealed(false, true));
        assert!(message_actions_are_revealed(true, true));
        assert_eq!(message_action_fade_ms(false), 150);
        assert_eq!(message_action_fade_ms(true), 0);
    }

    #[test]
    fn message_feedback_toggles_correctly() {
        use crate::MessageFeedback;
        let mut feedback = std::collections::HashMap::new();
        let id = "msg-1".to_string();
        assert_eq!(feedback.get(&id), None);
        feedback.insert(id.clone(), MessageFeedback::Like);
        assert_eq!(feedback.get(&id), Some(&MessageFeedback::Like));
        feedback.remove(&id);
        assert_eq!(feedback.get(&id), None);
        feedback.insert(id.clone(), MessageFeedback::Dislike);
        assert_eq!(feedback.get(&id), Some(&MessageFeedback::Dislike));
    }

    #[test]
    fn compute_transcript_window_handles_empty_tail_and_clamped_anchors() {
        assert_eq!(compute_transcript_window(0, 120, None), (0, 0));
        assert_eq!(compute_transcript_window(50, 0, None), (0, 0));
        assert_eq!(compute_transcript_window(50, 120, None), (0, 50));
        assert_eq!(compute_transcript_window(500, 120, None), (380, 500));
        assert_eq!(compute_transcript_window(500, 120, Some(250)), (190, 310));
        assert_eq!(compute_transcript_window(500, 120, Some(10)), (0, 120));
        assert_eq!(compute_transcript_window(500, 120, Some(495)), (380, 500));
        assert_eq!(compute_transcript_window(500, 120, Some(999)), (380, 500));
    }

    #[test]
    fn transcript_rows_follow_the_turn_spacing() {
        assert_eq!(transcript_row_top(0, true, false), px(56.));
        assert_eq!(transcript_row_top(1, true, false), px(76.));
        assert_eq!(transcript_row_top(0, false, false), px(16.));
        assert_eq!(transcript_row_top(2, false, false), px(20.));
        assert_eq!(transcript_row_top(2, false, true), px(16.));
        assert_eq!(transcript_row_top(1, true, true), px(76.));
        assert_eq!(transcript_turn_padding(px(447.)), px(16.));
        assert_eq!(transcript_turn_padding(px(448.)), px(24.));
        assert_eq!(transcript_content_width(px(447.)), px(415.));
        assert_eq!(transcript_content_width(px(448.)), px(400.));

        let prose = cnx_runtime::Message::assistant("done");
        assert!(!transcript_message_is_work(&prose));
        let mut reasoning = cnx_runtime::Message::assistant("");
        reasoning.reasoning = Some("thinking".into());
        assert!(transcript_message_is_work(&reasoning));
        let mut blank = cnx_runtime::Message::assistant("  ");
        blank.reasoning = Some("  ".into());
        assert!(!transcript_message_is_work(&blank));
        assert!(transcript_message_is_work(
            &cnx_runtime::Message::tool_result("1", "bash", "ok", false)
        ));
        assert!(!transcript_message_is_work(&cnx_runtime::Message::user(
            "hi"
        )));
    }

    #[test]
    fn conversation_composer_follows_reference_content_column() {
        assert_eq!(conversation_composer_width(px(480.)), px(480.));
        assert_eq!(conversation_composer_width(px(864.)), px(768.));
        assert_eq!(conversation_composer_width(px(1180.)), px(896.));
        assert_eq!(conversation_composer_width(px(1440.)), px(1056.));
    }

    #[test]
    fn user_bubble_spacing_and_measurement_share_fixed_insets() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for content_width in [px(480.), px(623.), px(624.), px(864.), px(1280.)] {
                let width = user_message_bubble_width(content_width);
                let mut bubble = super::user_message_bubble_frame(width, &colors);
                let style = bubble.style();
                assert_eq!(style.min_size.width, Some(px(0.).into()));
                assert_eq!(style.max_size.width, Some(width.into()));
                assert!(style.size.width.is_none());
                assert_eq!(
                    style.background,
                    Some(gpui_kit::rgba(colors.card_user_bg).into())
                );
                assert_eq!(
                    style.border_color,
                    Some(gpui_kit::rgba(colors.card_border).into())
                );
                assert_eq!(style.corner_radii.top_left, Some(px(12.).into()));
                assert_eq!(style.corner_radii.top_right, Some(px(2.).into()));
                for border in [
                    style.border_widths.left,
                    style.border_widths.right,
                    style.border_widths.top,
                    style.border_widths.bottom,
                ] {
                    assert_eq!(border, Some(px(1.).into()));
                }
                for size in 12..=20 {
                    let rem = px(size as f32);
                    let left = style.padding.left.unwrap().to_pixels(width.into(), rem);
                    let right = style.padding.right.unwrap().to_pixels(width.into(), rem);
                    assert_eq!(left, px(16.));
                    assert_eq!(right, px(16.));
                    assert_eq!(
                        super::user_message_text_width(width),
                        width - left - right - px(2.)
                    );
                    for inset in [style.padding.top, style.padding.bottom] {
                        assert_eq!(inset.unwrap().to_pixels(width.into(), rem), px(12.));
                    }
                    for gap in [style.gap.width, style.gap.height] {
                        assert_eq!(gap.unwrap().to_pixels(width.into(), rem), px(8.));
                    }
                }
            }
        }
        for width in [px(0.), px(1.), px(33.), px(34.), px(35.)] {
            assert_eq!(super::user_message_text_width(width), px(1.));
        }
    }

    #[test]
    fn user_disclosure_keeps_the_reference_icon_padding_and_frame() {
        let mut button = super::user_message_disclosure_button("message-disclosure", false);
        let style = button.style();
        assert_eq!(style.size.width, Some(px(34.).into()));
        assert_eq!(style.size.height, Some(px(24.).into()));
        assert_eq!(style.padding.left, Some(px(8.).into()));
        assert_eq!(style.padding.right, Some(px(8.).into()));
        for border in [
            style.border_widths.left,
            style.border_widths.right,
            style.border_widths.top,
            style.border_widths.bottom,
        ] {
            assert_eq!(border, Some(px(1.).into()));
        }
    }

    #[test]
    fn user_disclosure_shadow_converts_css_blur_to_gpui_sigma() {
        use gpui_kit::{hsla, point};

        for expanded in [false, true] {
            let mut button = super::user_message_disclosure_button("message-disclosure", expanded);
            let shadows = button.style().box_shadow.as_ref().unwrap();
            assert_eq!(shadows.len(), 2);
            for (shadow, blur, spread) in [
                (&shadows[0], px(1.5), px(0.)),
                (&shadows[1], px(1.), px(-1.)),
            ] {
                assert_eq!(shadow.offset, point(px(0.), px(1.)));
                assert_eq!(shadow.blur_radius, blur);
                assert_eq!(shadow.spread_radius, spread);
                assert_eq!(shadow.color, hsla(0., 0., 0., 0.1));
                assert!(!shadow.inset);
            }
        }
    }

    #[test]
    fn user_disclosure_paint_matches_hover_and_expanded_reference_states() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for expanded in [false, true] {
                for hovered in [false, true] {
                    let paint = super::user_message_disclosure_paint(&colors, hovered, expanded);
                    let expected_background: Hsla = if hovered || expanded {
                        rgb(colors.dock_bg).alpha(0.5).into()
                    } else {
                        rgb(colors.root_bg).into()
                    };
                    let expected_border: Hsla = gpui_kit::rgba(if hovered {
                        colors.dock_border_active
                    } else {
                        colors.card_border
                    })
                    .into();
                    assert_eq!(paint.background, expected_background);
                    assert_eq!(paint.border, expected_border);
                }
            }
            assert_eq!(
                super::user_message_disclosure_paint(&colors, true, false),
                super::user_message_disclosure_paint(&colors, true, true)
            );
            assert_ne!(
                super::user_message_disclosure_paint(&colors, false, false),
                super::user_message_disclosure_paint(&colors, false, true)
            );
        }
    }

    #[test]
    fn user_disclosure_color_motion_respects_reduced_motion() {
        assert_eq!(
            super::user_message_disclosure_color_duration(false),
            std::time::Duration::from_millis(150)
        );
        assert_eq!(
            super::user_message_disclosure_color_duration(true),
            std::time::Duration::ZERO
        );
    }

    #[test]
    fn user_epilogue_control_keeps_natural_height_and_reference_text() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for label in ["工作流引擎指令", "Workflow engine instructions"] {
                for expanded in [false, true] {
                    for size in 12..=20 {
                        let font_size = px(crate::desktop_state::ui_text_px(10., size));
                        let mut button = super::user_epilogue_toggle(
                            "epilogue-toggle",
                            label,
                            expanded,
                            font_size,
                            &colors,
                        );
                        let style = button.style();
                        assert_eq!(style.text.font_size, Some(font_size.into()));
                        assert_eq!(style.text.line_height, Some(relative(1.5)));
                        assert_eq!(
                            style.text.color,
                            Some(gpui_kit::rgba(colors.foreground_subtlest).into())
                        );
                        assert_eq!(style.gap.width, Some(px(4.).into()));
                        assert_eq!(style.corner_radii.top_left, Some(px(6.).into()));
                        assert!(style.size.height.is_none());
                        assert!(style.size.width.is_none());
                        assert!(style.background.is_none());
                        assert!(style.border_widths.left.is_none());
                        assert_eq!(style.padding.left, Some(px(0.).into()));
                    }
                }
            }
        }
    }

    #[test]
    fn user_message_measurement_uses_the_rendered_line_height() {
        for size in 12..=20 {
            let font_size = px(crate::desktop_state::ui_text_px(14., size));
            let line_height = user_message_line_height(font_size);
            assert_eq!(line_height, font_size * 1.5);
            let fitting_lines = (120. / line_height.as_f32()).floor();
            assert!(!user_message_content_is_expandable(
                line_height * fitting_lines
            ));
            assert!(user_message_content_is_expandable(
                line_height * (fitting_lines + 1.)
            ));
        }
        let line_height = user_message_line_height(px(14.));
        assert_eq!(line_height, px(21.));
        assert!(!user_message_content_is_expandable(line_height * 5.));
        assert!(user_message_content_is_expandable(line_height * 6.));
    }

    #[test]
    fn expanded_user_messages_keep_the_collapse_control_after_reflow() {
        for height in [None, Some(px(0.)), Some(px(84.)), Some(px(121.))] {
            assert!(super::user_message_disclosure_is_visible(true, height));
            assert!(!super::user_message_disclosure_is_visible(false, height));
        }
        for expanded in [false, true] {
            assert!(super::user_message_disclosure_is_visible(
                expanded,
                Some(px(121.01))
            ));
        }
    }

    #[test]
    fn user_message_height_targets_follow_state_and_current_measurements() {
        for expanded in [false, true] {
            assert_eq!(super::user_message_height_target(expanded, None), None);
            for height in [0., 84., 120., 121., 300., 640.] {
                assert_eq!(
                    super::user_message_height_target(expanded, Some(px(height))),
                    Some(px(if expanded { height.max(120.) } else { 120. }))
                );
            }
        }
        let states = [
            (false, Some(px(300.)), Some(px(120.))),
            (true, Some(px(300.)), Some(px(300.))),
            (false, Some(px(300.)), Some(px(120.))),
            (true, Some(px(640.)), Some(px(640.))),
            (true, Some(px(84.)), Some(px(120.))),
            (false, Some(px(84.)), Some(px(120.))),
            (true, None, None),
        ];
        for (expanded, measured, target) in states {
            assert_eq!(
                super::user_message_height_target(expanded, measured),
                target
            );
        }
    }

    #[test]
    fn user_message_content_frame_clips_at_the_sampled_height_not_the_target() {
        for height in [None, Some(px(120.)), Some(px(210.)), Some(px(300.))] {
            let mut body = super::user_message_content_frame(px(14.), height);
            let style = body.style();
            assert_eq!(style.max_size.height, height.map(Into::into));
            assert!(style.size.height.is_none());
            assert_eq!(style.overflow.x, Some(Overflow::Hidden));
            assert_eq!(style.overflow.y, Some(Overflow::Hidden));
            assert_eq!(style.text.line_height, Some(px(21.).into()));
        }
    }

    #[test]
    fn user_message_motion_uses_reference_timing_and_immediate_fallbacks() {
        assert_eq!(
            super::user_message_height_duration(false, true, &mut true),
            std::time::Duration::from_millis(300)
        );
        for (reduced, measured) in [(true, true), (true, false), (false, false)] {
            assert_eq!(
                super::user_message_height_duration(reduced, measured, &mut true),
                std::time::Duration::ZERO
            );
        }
        assert_eq!(super::USER_MESSAGE_HEIGHT_EASE, [0., 0., 0.2, 1.]);
    }

    #[test]
    fn expanded_user_message_recovers_measurement_without_reclipping() {
        let mut previously_measured = false;
        for (measured, reduced, expected_target, expected_ms) in [
            (Some(px(300.)), false, Some(px(300.)), 0),
            (Some(px(300.)), false, Some(px(300.)), 300),
            (None, false, None, 0),
            (None, false, None, 0),
            (Some(px(300.)), false, Some(px(300.)), 0),
            (Some(px(640.)), false, Some(px(640.)), 300),
            (Some(px(640.)), true, Some(px(640.)), 0),
            (None, true, None, 0),
            (Some(px(300.)), false, Some(px(300.)), 0),
        ] {
            let target = super::user_message_height_target(true, measured);
            assert_eq!(target, expected_target);
            assert_eq!(
                super::user_message_height_duration(
                    reduced,
                    target.is_some(),
                    &mut previously_measured,
                ),
                std::time::Duration::from_millis(expected_ms)
            );
            assert_eq!(previously_measured, measured.is_some());
        }
    }

    #[test]
    fn user_message_fade_tracks_the_last_thirty_percent_during_collapse() {
        for (measured, cap, expected) in [
            (Some(px(300.)), Some(px(300.)), px(90.)),
            (Some(px(300.)), Some(px(210.)), px(63.)),
            (Some(px(300.)), Some(px(120.)), px(36.)),
            (Some(px(126.)), Some(px(300.)), px(37.8)),
            (None, None, px(36.)),
        ] {
            assert!((super::user_message_fade_height(measured, cap) - expected).abs() < px(0.001));
        }
    }

    #[test]
    fn user_bubbles_use_the_reference_width_and_overflow_tolerance() {
        assert_eq!(user_message_bubble_width(px(0.)), px(0.));
        assert_eq!(user_message_bubble_width(px(447.)), px(415.));
        assert_eq!(user_message_bubble_width(px(448.)), px(400.));
        assert_eq!(user_message_bubble_width(px(480.)), px(432.));
        assert_eq!(user_message_bubble_width(px(623.)), px(575.));
        assert_eq!(user_message_bubble_width(px(624.)), px(576.));
        assert_eq!(user_message_bubble_width(px(625.)), px(576.));
        assert_eq!(user_message_bubble_width(px(647.)), px(576.));
        assert_eq!(user_message_bubble_width(px(671.)), px(576.));
        assert_eq!(user_message_bubble_width(px(672.)), px(576.));
        assert_eq!(user_message_bubble_width(px(1180.)), px(576.));
        for width in 0..1600 {
            assert!(
                user_message_bubble_width(px(width as f32))
                    <= transcript_content_width(px(width as f32))
            );
        }
        assert!(!user_message_content_is_expandable(px(121.)));
        assert!(user_message_content_is_expandable(px(121.01)));
    }

    #[test]
    fn expanded_tool_output_uses_the_execute_panel_or_fallback_surface() {
        let terminal = tool_output_chrome("execute");
        assert_eq!(terminal.pad_x, px(16.));
        assert_eq!(terminal.pad_y, px(12.));
        assert_eq!(terminal.radius, px(12.));
        assert_eq!(terminal.before, px(8.));
        assert_eq!(terminal.after, px(8.));
        assert!(terminal.bordered);
        assert!(tool_output_chrome("bash").bordered);
        assert!(tool_output_chrome("shell").bordered);

        let fallback = tool_output_chrome("read_file");
        assert_eq!(fallback.pad_x, px(16.));
        assert_eq!(fallback.pad_y, px(12.));
        assert_eq!(fallback.before, px(12.));
        assert_eq!(fallback.after, px(0.));
        assert!(!fallback.bordered);
    }

    #[test]
    fn raw_tool_output_uses_terminal_or_fallback_metrics() {
        assert_eq!(raw_tool_output_presentation("bash"), (px(14.), px(100.)));
        assert_eq!(raw_tool_output_presentation("execute"), (px(14.), px(100.)));
        assert_eq!(raw_tool_output_presentation("shell"), (px(14.), px(100.)));
        assert_eq!(
            raw_tool_output_presentation("read_file"),
            (px(10.), px(200.))
        );
        assert_eq!(raw_tool_output_font_size("bash", 16.), px(16.));
        assert_eq!(raw_tool_output_font_size("read_file", 14.), px(10.));
        assert_eq!(raw_tool_output_font_size("read_file", 12.), px(8.));
    }

    #[test]
    fn execute_command_preview_keeps_three_lines_and_opens_to_ten() {
        assert_eq!(execute_command_limit(false), px(60.));
        assert_eq!(execute_command_limit(true), px(200.));
        assert!(!execute_command_overflows(px(60.)));
        assert!(!execute_command_overflows(px(61.)));
        assert!(execute_command_overflows(px(61.01)));
        assert_eq!(execute_command_text_width(px(448.), px(8.)), px(398.));
        assert_eq!(execute_command_text_width(px(768.), px(12.)), px(714.));
        assert_eq!(execute_command_text_width(px(30.), px(8.)), px(1.));
    }

    #[test]
    fn execute_command_disclosures_do_not_leak_between_conversations() {
        assert_ne!(
            execute_command_key("chat-a", "call-1"),
            execute_command_key("chat-b", "call-1")
        );
        assert_ne!(
            execute_command_key("a:b", "c"),
            execute_command_key("a", "b:c")
        );
        assert_eq!(
            execute_command_key("chat-a", "call-1"),
            execute_command_key("chat-a", "call-1")
        );
    }

    #[test]
    fn open_terminal_moves_existing_command_out_of_the_summary() {
        assert!(terminal_summary_hides_detail("bash", true, true));
        assert!(terminal_summary_hides_detail("execute", true, true));
        assert!(terminal_summary_hides_detail("shell", true, true));
        assert!(!terminal_summary_hides_detail("bash", false, true));
        assert!(!terminal_summary_hides_detail("read", true, true));
        assert!(!terminal_summary_hides_detail("bash", true, false));
    }

    #[test]
    fn assistant_streaming_uses_the_reference_fade() {
        let motion = assistant_stream_motion();
        assert_eq!(motion.stream_fade(), std::time::Duration::from_millis(900));
        assert_eq!(motion.stream_fade_stagger(), std::time::Duration::ZERO);
    }

    #[test]
    fn assistant_headings_follow_the_interface_font() {
        assert_eq!(assistant_heading_size(1, 14.), 18.);
        assert_eq!(assistant_heading_size(2, 14.), 16.);
        assert_eq!(assistant_heading_size(3, 14.), 14.);
        assert_eq!(assistant_heading_size(6, 20.), 20.);
        assert_eq!(assistant_heading_size(1, 12.), 16.);
        assert_eq!(assistant_heading_weight(1), gpui_kit::FontWeight::SEMIBOLD);
        assert_eq!(assistant_heading_weight(4), gpui_kit::FontWeight::SEMIBOLD);
        assert_eq!(assistant_heading_weight(5), gpui_kit::FontWeight::MEDIUM);
        assert_eq!(assistant_heading_weight(6), gpui_kit::FontWeight::NORMAL);
    }

    #[test]
    fn empty_greeting_follows_local_hour_bands() {
        assert_eq!(greeting_slot(4), GreetingSlot::LateNight);
        assert_eq!(greeting_slot(5), GreetingSlot::MorningEarly);
        assert_eq!(greeting_slot(8), GreetingSlot::MorningEarly);
        assert_eq!(greeting_slot(9), GreetingSlot::Morning);
        assert_eq!(greeting_slot(12), GreetingSlot::Noon);
        assert_eq!(greeting_slot(14), GreetingSlot::Afternoon);
        assert_eq!(greeting_slot(18), GreetingSlot::Evening);
        assert_eq!(greeting_slot(23), GreetingSlot::LateNight);
        assert_eq!(
            empty_greeting(5),
            ("早上好呀，新的一天开始啦", "Morning, ready when you are")
        );
        assert_eq!(empty_greeting(12).0, "中午好呀，要不要先休息一下");
        assert_eq!(next_greeting_delay_ms(4, 59, 59, 0), 1_000);
        assert_eq!(next_greeting_delay_ms(5, 0, 0, 0), 4 * 3_600_000);
        assert_eq!(next_greeting_delay_ms(23, 0, 0, 0), 6 * 3_600_000);
        assert_eq!(resolve_greeting_font_size(406., 360.), 30.);
        assert_eq!(resolve_greeting_font_size(359., 360.), 29.);
        assert_eq!(resolve_greeting_font_size(300., 360.), 25.);
        assert_eq!(resolve_greeting_font_size(120., 360.), 20.);
        assert_eq!(resolve_greeting_font_size(0., 360.), 30.);
        assert_eq!(resolve_greeting_font_size(406., f32::NAN), 30.);
    }

    #[test]
    fn draft_greeting_frame_matches_timeline_gutters_and_viewport_breakpoint() {
        for (content, viewport, width, bottom) in [
            (480., 480., 448., 40.),
            (639., 639., 607., 40.),
            (640., 640., 608., 32.),
            (1200., 1200., 672., 32.),
            (480., 1200., 448., 32.),
            (24., 1200., 0., 32.),
        ] {
            let mut frame = super::draft_greeting_frame(px(content), px(viewport));
            assert_eq!(frame.style().size.width, Some(px(width).into()));
            assert_eq!(frame.style().margin.bottom, Some(px(bottom).into()));
            assert_eq!(frame.style().flex_shrink, Some(0.));
        }
    }

    #[test]
    fn draft_greeting_measurement_matches_fixed_text_insets_at_every_interface_size() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for content in [24., 480., 639., 640., 1200.] {
                let width = super::draft_greeting_width(px(content));
                let measured = (width - px(32.)).max(px(0.));
                let mut text = super::draft_greeting_text(30., &colors);
                let left = text.style().padding.left.unwrap();
                let right = text.style().padding.right.unwrap();
                for rem_size in 12..=20 {
                    let rem = px(rem_size as f32);
                    let rendered = (width
                        - left.to_pixels(width.into(), rem)
                        - right.to_pixels(width.into(), rem))
                    .max(px(0.));
                    assert_eq!(rendered, measured);
                    assert_eq!(left.to_pixels(width.into(), rem), px(16.));
                    assert_eq!(right.to_pixels(width.into(), rem), px(16.));
                }
            }
        }
        let available = super::draft_greeting_width(px(480.)) - px(32.);
        assert_eq!(available, px(416.));
        assert_eq!(resolve_greeting_font_size(available / px(1.), 448.), 27.);
    }

    #[test]
    fn assistant_tables_and_links_follow_the_message_contract() {
        assert_eq!(ASSISTANT_TABLE_RADIUS, px(12.));
        assert_eq!(ASSISTANT_TABLE_CELL_PADDING_Y, px(8.));
        assert_eq!(
            assistant_table_header_weight(),
            gpui_kit::FontWeight::NORMAL
        );
        assert_eq!(ThemeColors::light().link, 0x0066dd);
        assert_eq!(ThemeColors::dark().link, 0x80beff);
        assert_eq!(ASSISTANT_CODE_RADIUS, px(12.));
        assert_eq!(ASSISTANT_CODE_FONT, px(14.));
        assert_eq!(ASSISTANT_BLOCK_GAP_REM, 1.);
        assert_eq!(ASSISTANT_HEADING_PADDING_TOP, 8.);
        assert_eq!(ASSISTANT_HEADING_PADDING_BOTTOM, 16.);
    }

    #[test]
    fn assistant_tables_enable_native_horizontal_scroll_without_forcing_nowrap() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            let table = assistant_table_frame(&colors);
            assert_eq!(table.overflow.x, Some(gpui_kit::Overflow::Scroll));
            assert!(table.overflow.y.is_none());
            assert!(table.size.width.is_none());
            assert!(table.size.height.is_none());
            assert!(table.min_size.width.is_none());
            assert!(table.max_size.width.is_none());
            assert!(table.text.white_space.is_none());
            assert_eq!(table.background, Some(gpui_kit::rgb(colors.root_bg).into()));
            for radius in [
                table.corner_radii.top_left,
                table.corner_radii.top_right,
                table.corner_radii.bottom_left,
                table.corner_radii.bottom_right,
            ] {
                assert_eq!(radius, Some(px(12.).into()));
            }
        }
    }

    #[test]
    fn only_the_current_assistant_text_row_is_streaming() {
        assert!(assistant_message_is_streaming(true, true, &Role::Assistant));
        assert!(!assistant_message_is_streaming(
            false,
            true,
            &Role::Assistant
        ));
        assert!(!assistant_message_is_streaming(
            true,
            false,
            &Role::Assistant
        ));
        assert!(!assistant_message_is_streaming(true, true, &Role::User));
    }

    #[test]
    fn large_token_counts_use_compact_labels() {
        assert_eq!(compact_token_count(999), "999 tok");
        assert_eq!(compact_token_count(12_345), "12.3k tok");
        assert_eq!(compact_token_count(1_234_567), "1.2m tok");
    }

    #[test]
    fn extract_first_markdown_table_delimited_handles_quoting_and_non_tables() {
        assert!(
            super::extract_first_markdown_table_delimited("plain text\nno table", ',').is_none()
        );
        let md = "Intro line\n\n| Name | Value, Note |\n| :--- | ---: |\n| alpha | 1,234 |\n| beta | a\"b |\n\nAfter";
        let csv = super::extract_first_markdown_table_delimited(md, ',').unwrap();
        assert_eq!(
            csv,
            "Name,\"Value, Note\"\nalpha,\"1,234\"\nbeta,\"a\"\"b\""
        );
        let tsv = super::extract_first_markdown_table_delimited(md, '\t').unwrap();
        assert_eq!(tsv, "Name\tValue, Note\nalpha\t1,234\nbeta\t\"a\"\"b\"");
    }

    #[test]
    fn automation_cards_switch_to_two_columns_at_1024px() {
        assert_eq!(automation_grid_columns(px(1023.)), 1);
        assert_eq!(automation_grid_columns(px(1024.)), 2);
        assert_eq!(automation_grid_columns(px(1440.)), 2);
    }

    #[test]
    fn automation_schedule_metadata_is_compact_and_localized() {
        assert_eq!(automation_schedule_label(1, true), "每 1 分钟");
        assert_eq!(automation_schedule_label(60, false), "Every 60 min");
    }

    #[test]
    fn draft_suggested_prompts_match_reference_contract() {
        assert_eq!(DRAFT_SUGGESTED_PROMPTS.len(), 4);
        assert_eq!(DRAFT_SUGGESTED_PROMPTS[0].id, "review-changes");
        assert_eq!(DRAFT_SUGGESTED_PROMPTS[0].label_zh, "代码审查");
        assert_eq!(DRAFT_SUGGESTED_PROMPTS[0].label_en, "Review changes");
        assert_eq!(DRAFT_SUGGESTED_PROMPTS[1].id, "bug-fix");
        assert_eq!(DRAFT_SUGGESTED_PROMPTS[1].label_zh, "定位修错");
        assert_eq!(DRAFT_SUGGESTED_PROMPTS[2].id, "arch-map");
        assert_eq!(DRAFT_SUGGESTED_PROMPTS[3].id, "add-tests");
        for prompt in DRAFT_SUGGESTED_PROMPTS {
            assert!(!prompt.prompt_zh.is_empty());
            assert!(!prompt.prompt_en.is_empty());
        }

        let clean = super::resolve_repo_aware_draft_prompts(false, 0, 0, 0, true);
        assert_eq!(clean.len(), 4);
        assert_eq!(clean[0].id, "review-changes");
        assert_eq!(clean[2].id, "arch-map");

        let dirty = super::resolve_repo_aware_draft_prompts(false, 3, 42, 11, true);
        assert_eq!(dirty.len(), 4);
        assert_eq!(dirty[0].id, "review-changes");
        assert!(dirty[0].label.as_ref().contains("+42 -11"));
        assert_eq!(dirty[3].id, "draft-commit");

        let standalone = super::resolve_repo_aware_draft_prompts(true, 5, 10, 2, false);
        assert_eq!(standalone.len(), 4);
        assert_eq!(standalone[0].id, "quick-script");
        assert_eq!(standalone[1].id, "tech-design");
    }

    #[test]
    fn error_banner_distinguishes_stopped_and_failure() {
        assert_eq!(error_banner_tone(true), ErrorBannerTone::Stopped);
        assert_eq!(error_banner_tone(false), ErrorBannerTone::Failure);
    }

    #[test]
    fn estimate_draft_tokens_handles_empty_ascii_and_cjk() {
        assert_eq!(super::estimate_draft_tokens(""), 0);
        assert_eq!(super::estimate_draft_tokens("   \n\t "), 0);
        assert_eq!(super::estimate_draft_tokens("hello"), 2);
        let cjk = super::estimate_draft_tokens("修复本地环境变量");
        assert!(cjk >= 10);
    }

    #[test]
    fn user_input_epilogue_split_and_trim_match_reference_contract() {
        let ask = "Summarize the repo";
        let epilogue = "\n\n---\nStandard for this result:\n- Every finding cites what you read.";
        let full = format!("{ask}{epilogue}");

        let (body, found_epilogue) = split_user_input_epilogue(&full, Some(ask.len()));
        assert_eq!(body, ask);
        assert_eq!(found_epilogue, Some(epilogue));
        let trimmed = trim_epilogue_lead(found_epilogue.unwrap());
        assert_eq!(
            trimmed,
            "Standard for this result:\n- Every finding cites what you read."
        );
        assert!(!trimmed.starts_with("---"));

        let nudge = "You ended your turn without submitting a result.";
        let (nudge_body, nudge_epilogue) = split_user_input_epilogue(nudge, Some(0));
        assert!(nudge_body.is_empty());
        assert_eq!(nudge_epilogue, Some(nudge));
        assert_eq!(trim_epilogue_lead(nudge_epilogue.unwrap()), nudge);

        let (out_body, out_epilogue) = split_user_input_epilogue(&full, Some(full.len() + 10));
        assert_eq!(out_body, full.as_str());
        assert!(out_epilogue.is_none());

        let plain = "Plain user question";
        let (plain_body, plain_epilogue) = split_user_input_epilogue(plain, None);
        assert_eq!(plain_body, plain);
        assert!(plain_epilogue.is_none());

        let (auto_body, auto_epilogue) = split_user_input_epilogue(&full, None);
        assert_eq!(auto_body, ask);
        assert_eq!(auto_epilogue, Some(epilogue));
    }

    #[test]
    fn slash_command_parsing_matches_reference_contract() {
        assert_eq!(parse_slash_command("/compact"), Some(SlashCommand::Compact));
        assert_eq!(
            parse_slash_command("/compress"),
            Some(SlashCommand::Compact)
        );
        assert_eq!(parse_slash_command("/goal"), Some(SlashCommand::EmptyGoal));
        assert_eq!(parse_slash_command("/goal "), Some(SlashCommand::EmptyGoal));
        assert_eq!(
            parse_slash_command("/goal resume"),
            Some(SlashCommand::ResumeGoal)
        );
        assert_eq!(
            parse_slash_command("/goal clear"),
            Some(SlashCommand::ClearGoal)
        );
        assert_eq!(
            parse_slash_command("/goal Run overnight tests"),
            Some(SlashCommand::SendGoal {
                objective: "Run overnight tests".into(),
            })
        );
        assert_eq!(
            parse_slash_command("/goal replace Implement login"),
            Some(SlashCommand::SendGoal {
                objective: "Implement login".into(),
            })
        );
        assert_eq!(
            parse_slash_command("/target Deploy app"),
            Some(SlashCommand::SendGoal {
                objective: "Deploy app".into(),
            })
        );
        assert_eq!(parse_slash_command("regular user prompt"), None);
    }

    #[test]
    fn sidebar_primary_navigation_order_and_metrics_match_contract() {
        assert_eq!(SIDEBAR_NAV_ROW_HEIGHT, px(32.));
        assert_eq!(SIDEBAR_HISTORY_ROW_HEIGHT, px(32.));
        assert_eq!(SIDEBAR_NAV_RADIUS, px(8.));
        assert_eq!(SIDEBAR_WIDTH, px(268.));
        assert_eq!(SIDEBAR_HIDE_BREAKPOINT, px(820.));
        assert_eq!(SIDEBAR_NAV_TO_TASKS_GAP, px(21.));
    }

    #[test]
    fn task_filter_matches_changes_goals_and_errors() {
        let mut state = crate::task_state::TaskState::default();
        let clean_msgs = vec![
            cnx_runtime::Message::user("hi"),
            cnx_runtime::Message::assistant("ok"),
        ];
        assert!(super::task_matches_filter(
            super::TaskFilter::All,
            Some(&state),
            &clean_msgs
        ));
        assert!(!super::task_matches_filter(
            super::TaskFilter::WithGoal,
            Some(&state),
            &clean_msgs
        ));

        state.set_goal("Ship".into());
        assert!(super::task_matches_filter(
            super::TaskFilter::WithGoal,
            Some(&state),
            &clean_msgs
        ));

        state.interrupted("failed".into());
        assert!(super::task_matches_filter(
            super::TaskFilter::WithErrors,
            Some(&state),
            &clean_msgs
        ));

        let err_msgs = vec![cnx_runtime::Message::tool_result("1", "bash", "err", true)];
        assert!(super::task_matches_filter(
            super::TaskFilter::WithErrors,
            None,
            &err_msgs
        ));
    }

    #[test]
    fn policy_mode_labels_localize_all_profiles() {
        assert_eq!(
            super::policy_mode_label(cnx_runtime::PolicyProfile::CodexStrict, false),
            "Confirm before edit"
        );
        assert_eq!(
            super::policy_mode_label(cnx_runtime::PolicyProfile::PiBalanced, true),
            "均衡模式"
        );
        assert_eq!(
            super::policy_mode_label(cnx_runtime::PolicyProfile::PiUnrestricted, false),
            "YOLO (Auto)"
        );
    }

    #[test]
    fn transcript_render_index_resolves_cross_window_tool_calls_and_results() {
        let mut call_before = cnx_runtime::Message::assistant("");
        call_before.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: "call-1".into(),
            name: "bash".into(),
            arguments: serde_json::json!({ "command": "echo old" }),
        }]);
        let mut res_inside = cnx_runtime::Message::tool_result("call-1", "bash", "old", false);
        res_inside.id = "res-1".into();

        let mut call_inside = cnx_runtime::Message::assistant("");
        call_inside.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: "call-2".into(),
            name: "read_file".into(),
            arguments: serde_json::json!({ "path": "Cargo.toml" }),
        }]);
        let res_after = cnx_runtime::Message::tool_result("call-2", "read_file", "ok", false);

        let mut call_pending = cnx_runtime::Message::assistant("");
        call_pending.id = "pending-msg".into();
        call_pending.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: "call-3".into(),
            name: "bash".into(),
            arguments: serde_json::json!({ "command": "sleep 1" }),
        }]);

        let all = vec![
            &call_before,
            &res_inside,
            &call_inside,
            &res_after,
            &call_pending,
        ];
        let windowed = vec![&res_inside, &call_inside, &call_pending];
        let index = super::build_transcript_render_index(&all, &windowed);

        assert_eq!(index.last_message_id, Some("pending-msg"));
        assert_eq!(
            index
                .tool_call_args
                .get("call-1")
                .and_then(|v| v.get("command"))
                .and_then(|v| v.as_str()),
            Some("echo old")
        );
        assert!(index.completed_tool_ids.contains("call-2"));
        assert!(!index.completed_tool_ids.contains("call-3"));
    }

    #[test]
    fn builds_thread_outline_with_pin_and_checkpoint_badges() {
        let mut s = cnx_runtime::Session::new("outline-1", "Outline Test");
        let mut u1 = cnx_runtime::Message::user("First line of turn one\nsecond line");
        u1.id = "turn-a".into();
        u1.pinned = true;
        let a1 = cnx_runtime::Message::assistant("Reply 1");
        let mut u2 = cnx_runtime::Message::user("Second turn question");
        u2.id = "turn-b".into();
        s.messages.push(u1);
        s.messages.push(a1);
        s.messages.push(u2);

        let cps: std::collections::HashSet<String> = ["turn-b".to_string()].into_iter().collect();
        let items = super::build_thread_outline_items(&s, &cps);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].turn_number, 1);
        assert!(items[0].pinned);
        assert!(!items[0].has_checkpoint);
        assert_eq!(items[0].preview, "First line of turn one");
        assert_eq!(items[1].turn_number, 2);
        assert!(!items[1].pinned);
        assert!(items[1].has_checkpoint);
    }

    #[test]
    fn contains_ignore_case_handles_ascii_empty_and_unicode() {
        assert!(super::contains_ignore_case("HelloWorld", ""));
        assert!(super::contains_ignore_case("HelloWorld", "lowo"));
        assert!(!super::contains_ignore_case("Hi", "longer"));
        assert!(!super::contains_ignore_case("HelloWorld", "xyz"));
        assert!(super::contains_ignore_case("项目总结 Report", "总结 r"));
    }

    #[test]
    fn build_cached_assistant_segments_presplits_code_blocks_and_checks_workspace_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), "pub fn ok() {}\n").unwrap();

        let md = "Intro.\n\n```rust:src/lib.rs\npub fn ok() {}\n```\n\n```bash\ncargo test\n```";
        let segs = super::build_cached_assistant_segments(md, dir.path());
        assert_eq!(segs.len(), 1);
        match &segs[0] {
            super::CachedAssistantSegment::MarkdownParts(parts) => {
                assert_eq!(parts.len(), 3);
                assert!(
                    matches!(&parts[0], super::CachedMarkdownPart::Prose(p) if p.contains("Intro."))
                );
                assert!(matches!(
                    &parts[1],
                    super::CachedMarkdownPart::CodeBlock {
                        header_label,
                        is_shell: false,
                        file_exists: true,
                        file_path: Some(fp),
                        ..
                    } if header_label.as_ref() == "rust · src/lib.rs" && fp.as_ref() == "src/lib.rs"
                ));
                assert!(matches!(
                    &parts[2],
                    super::CachedMarkdownPart::CodeBlock {
                        header_label,
                        is_shell: true,
                        file_exists: false,
                        fenced,
                        ..
                    } if header_label.as_ref() == "bash" && fenced.as_ref() == "```bash\ncargo test\n```"
                ));
            }
            _ => panic!("expected markdown parts"),
        }
    }

    #[test]
    fn has_markdown_table_matches_extract_and_cached_content_flags_table() {
        let dir = tempfile::tempdir().unwrap();
        let plain = "No table here.\n| only header |\n| --- |\n";
        assert!(!super::has_markdown_table(plain));
        assert!(super::extract_first_markdown_table_delimited(plain, ',').is_none());
        let plain_cached = super::build_cached_assistant_content(plain, dir.path());
        assert!(!plain_cached.has_table);

        let with_tbl = "Summary:\n| Name | Score |\n| :--- | ---: |\n| Alice | 98 |\n";
        assert!(super::has_markdown_table(with_tbl));
        assert!(super::extract_first_markdown_table_delimited(with_tbl, ',').is_some());
        let tbl_cached = super::build_cached_assistant_content(with_tbl, dir.path());
        assert!(tbl_cached.has_table);
    }

    #[test]
    fn compute_context_heavy_items_ranks_largest_turns_and_tools() {
        let mut u = cnx_runtime::Message::user("short question");
        u.id = "m-user".into();
        let mut t1 = cnx_runtime::Message::tool_result("tc1", "grep", "a".repeat(2000), false);
        t1.id = "m-grep".into();
        let mut t2 = cnx_runtime::Message::tool_result("tc2", "bash", "b".repeat(120), true);
        t2.id = "m-bash".into();
        let ranked = super::compute_context_heavy_items(&[u, t1, t2], 2);
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].message_id, "m-grep");
        assert!(ranked[0].can_fold_tool);
        assert!(ranked[0].pct > 80.0);
        assert_eq!(ranked[1].message_id, "m-bash");
        assert!(!ranked[1].can_fold_tool);
    }

    #[test]
    fn thread_filter_and_auto_title_work_cleanly() {
        let mut s = cnx_runtime::Session::new("s-title", "New Conversation");
        let mut u = cnx_runtime::Message::user(
            "/plan\nImplement SQLite readonly preview panel\nMore details",
        );
        u.id = "u1".into();
        let mut a_code =
            cnx_runtime::Message::assistant("Here is code:\n```rust\nfn main() {}\n```");
        a_code.id = "a1".into();
        let mut a_plain = cnx_runtime::Message::assistant("All done.");
        a_plain.id = "a2".into();
        s.messages = vec![u.clone(), a_code.clone(), a_plain.clone()];

        let title = super::generate_local_session_title(&s).unwrap();
        assert_eq!(title, "Implement SQLite readonly preview panel");

        let pinned_ids = vec!["a2".to_string()];
        assert!(super::message_matches_thread_filter(
            &a_code,
            crate::ThreadViewFilter::CodeOnly,
            &pinned_ids
        ));
        assert!(!super::message_matches_thread_filter(
            &a_plain,
            crate::ThreadViewFilter::CodeOnly,
            &pinned_ids
        ));
        assert!(super::message_matches_thread_filter(
            &a_plain,
            crate::ThreadViewFilter::PinnedOnly,
            &pinned_ids
        ));
        assert!(!super::message_matches_thread_filter(
            &u,
            crate::ThreadViewFilter::PinnedOnly,
            &pinned_ids
        ));
    }
}
