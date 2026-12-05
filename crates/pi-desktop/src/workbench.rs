use super::*;
use gpui::StatefulInteractiveElement;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder;
use interactions::*;
mod approval_card;
mod composer_toolbar;
mod draft_prompts;
pub(crate) mod mentions;
mod recovery;
mod run_notice;
mod slash_commands;

pub(crate) use slash_commands::{
    extract_active_slash_query, filter_slash_commands, format_slash_help, parse_slash_command,
    SlashCommand,
};

pub(crate) const DEFAULT_TRANSCRIPT_VISIBLE_LIMIT: usize = 120;
pub(crate) const TRANSCRIPT_PAGE_STEP: usize = 120;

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TaskFilter {
    #[default]
    All,
    WithChanges,
    WithGoal,
    WithErrors,
}

pub(crate) fn toolbar_mode_extra_fits(surface_width: Pixels) -> bool {
    surface_width >= px(480.)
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

pub(crate) fn policy_mode_label(
    profile: pi_agent_core::PolicyProfile,
    chinese: bool,
) -> &'static str {
    match (profile, chinese) {
        (pi_agent_core::PolicyProfile::CodexStrict, true) => "变更前确认",
        (pi_agent_core::PolicyProfile::CodexStrict, false) => "Confirm before edit",
        (pi_agent_core::PolicyProfile::PiBalanced, true) => "均衡模式",
        (pi_agent_core::PolicyProfile::PiBalanced, false) => "Balanced",
        (pi_agent_core::PolicyProfile::PiUnrestricted, true) => "自动放行",
        (pi_agent_core::PolicyProfile::PiUnrestricted, false) => "Unrestricted",
    }
}

/// Shell geometry from the pinned Pi Desktop sidebar and header contract.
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
        width -= crate::panels::REVIEW_SIDE_PANE_WIDTH;
    }
    width
}

fn sidebar_action(id: impl Into<ElementId>, label: impl Into<SharedString>, icon: Glyph) -> Button {
    action(id, label, icon)
        .h(SIDEBAR_NAV_ROW_HEIGHT)
        .rounded(SIDEBAR_NAV_RADIUS)
}

pub(super) fn action(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Glyph,
) -> Button {
    let label = label.into();
    Button::new(id)
        .ghost()
        .small()
        .h(px(28.))
        .rounded(px(8.))
        .justify_start()
        .child(
            div()
                .w_full()
                .h_flex()
                .items_center()
                .gap_2()
                .child(Icon::new(icon).size(px(16.)))
                .child(div().min_w_0().truncate().child(label.clone())),
        )
        .accessibility_label(label)
}
pub(super) fn icon_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Glyph,
) -> Button {
    let label = label.into();
    Button::new(id)
        .ghost()
        .small()
        .h(px(28.))
        .w(px(28.))
        .rounded(px(8.))
        .icon(icon)
        .tooltip(label.clone())
        .accessibility_label(label)
}
pub(super) fn heading(title: impl Into<SharedString>) -> Div {
    div().text_size(px(18.)).font_semibold().child(title.into())
}
fn compact_display_path(path: &std::path::Path) -> String {
    let raw = path.display().to_string();
    let display = if let Some(home) =
        std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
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
pub(crate) fn conversation_composer_width(width: Pixels) -> Pixels {
    if width >= px(1280.) {
        (width - px(384.)).clamp(px(0.), px(1152.))
    } else if width >= px(864.) {
        (width - px(96.)).clamp(px(0.), px(896.))
    } else {
        width
    }
}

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
fn transcript_message_is_work(message: &pi_agent_core::Message) -> bool {
    match message.role {
        pi_agent_core::Role::Tool => true,
        pi_agent_core::Role::Assistant => {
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
            "render_nsh_ui" => argument_text(arguments, "title")
                .unwrap_or_default()
                .to_string(),
            _ => String::new(),
        },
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
        ToolFamily::Other => (
            match name {
                "calc" => Glyph::Calculator,
                "office" => Glyph::File,
                _ => Glyph::Wrench,
            },
            ToolKindLabel::Raw(name.to_string()),
        ),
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
    pub(crate) visible_msg_indices: Vec<usize>,
    pub(crate) continues_work: Vec<bool>,
    pub(crate) render_index: CachedTranscriptRenderIndex,
    pub(crate) summary_start: usize,
    pub(crate) file_summaries: std::collections::HashMap<usize, crate::file_summary::TurnSummary>,
}

fn build_cached_transcript_window(
    session: &Session,
    task_state: Option<&crate::task_state::TaskState>,
    limit: usize,
    anchor: Option<usize>,
) -> CachedTranscriptWindow {
    let mut visible_msg_indices = Vec::with_capacity(session.messages.len());
    let mut visible_messages: Vec<&Message> = Vec::with_capacity(session.messages.len());
    for (raw_idx, msg) in session.messages.iter().enumerate() {
        if msg.role != pi_agent_core::Role::System {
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
            .rposition(|m| m.role == pi_agent_core::Role::User)
            .unwrap_or(window_start)
    };
    let file_summaries = if windowed_messages.is_empty() {
        std::collections::HashMap::new()
    } else {
        crate::file_summary::by_row(&visible_messages[summary_start..window_end], task_state)
    };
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
        visible_msg_indices,
        continues_work,
        render_index,
        summary_start,
        file_summaries,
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
    icon: Glyph,
    kind: SharedString,
    detail: SharedString,
    status: SharedString,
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
        .when(!summary.detail.is_empty(), |row| {
            row.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(muted)
                    .child(summary.detail.clone()),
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

fn medium_label(text: SharedString, color: Rgba) -> AnyElement {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(color)
        .child(text)
        .into_any_element()
}

/// Zai animated-gradient-text: a 300% ink gradient whose soft notch crosses the label.
fn sweeping_medium_label(id: SharedString, text: SharedString, strong: Rgba) -> AnyElement {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .font_weight(gpui::FontWeight::MEDIUM)
        .with_animation(
            id,
            gpui::Animation::new(std::time::Duration::from_secs(4)).repeat(),
            move |row, progress| row.child(gradient_styled_text(&text, progress, strong)),
        )
        .into_any_element()
}

fn gradient_styled_text(text: &str, progress: f32, strong: Rgba) -> gpui::StyledText {
    let count = text.chars().count().max(1) as f32;
    let highlights = text.char_indices().enumerate().map(|(glyph, (start, ch))| {
        let alpha = gradient_text_alpha(progress, (glyph as f32 + 0.5) / count);
        (
            start..start + ch.len_utf8(),
            gpui::HighlightStyle {
                color: Some(strong.opacity(alpha).into()),
                font_weight: Some(gpui::FontWeight::MEDIUM),
                ..gpui::HighlightStyle::default()
            },
        )
    });
    gpui::StyledText::new(text.to_owned()).with_highlights(highlights)
}

/// Light ink is #0d0d0d and dark ink is white. The soft stop is the same ink at 22%.
fn gradient_text_strong(colors: &ThemeColors) -> Rgba {
    if colors.root_bg == ThemeColors::dark().root_bg {
        rgba(0xffffffff)
    } else {
        rgba(0x0d0d0dff)
    }
}

const GRADIENT_TEXT_SOFT: f32 = 0.22;

fn gradient_text_alpha(progress: f32, glyph_center: f32) -> f32 {
    let progress = progress.clamp(0.0, 1.0);
    let position = if progress < 0.5 {
        1.0 - progress * 2.0
    } else {
        0.0
    };
    let sample = (2.0 / 3.0) * position + glyph_center.clamp(0.0, 1.0) / 3.0;
    if sample <= 0.34 || sample >= 0.66 {
        1.0
    } else if sample <= 0.5 {
        let traveled = (sample - 0.34) / 0.16;
        1.0 + (GRADIENT_TEXT_SOFT - 1.0) * traveled
    } else {
        let traveled = (sample - 0.5) / 0.16;
        GRADIENT_TEXT_SOFT + (1.0 - GRADIENT_TEXT_SOFT) * traveled
    }
}

#[cfg(test)]
fn gradient_glyph_alphas(text: &str, progress: f32) -> Vec<f32> {
    let count = text.chars().count().max(1) as f32;
    (0..text.chars().count())
        .map(|glyph| gradient_text_alpha(progress, (glyph as f32 + 0.5) / count))
        .collect()
}

fn clip_tooltip(value: &str) -> String {
    let mut chars = value.chars();
    let clipped: String = chars.by_ref().take(280).collect();
    if chars.next().is_some() {
        format!("{clipped}...")
    } else {
        clipped
    }
}

fn summary_label(kind: &str, detail: &str, status: &str) -> String {
    let mut label = kind.to_string();
    if !detail.is_empty() {
        label.push(' ');
        label.push_str(detail);
    }
    if !status.is_empty() {
        label.push(' ');
        label.push_str(status);
    }
    label
}

/// Keep large usage counts from widening the narrow composer toolbar.
pub(super) fn compact_token_count(tokens: usize) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}m tok", tokens as f64 / 1_000_000.)
    } else if tokens >= 1_000 {
        format!("{:.1}k tok", tokens as f64 / 1_000.)
    } else {
        format!("{tokens} tok")
    }
}

fn skills_list_surface(c: &ThemeColors) -> Div {
    // Keep clipped rows at their natural height so the parent can scroll them.
    div()
        .w_full()
        .min_w_0()
        .v_flex()
        .flex_shrink_0()
        .rounded(px(12.))
        .overflow_hidden()
        .bg(rgba(c.card_user_bg))
}

fn composer_dock(empty: bool) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .when(empty, |dock| dock.px(px(16.)))
        .when(!empty, |dock| dock.pb(px(16.)))
        .v_flex()
        .items_center()
}

fn composer_column(width: Pixels, empty: bool) -> Div {
    div()
        .w_full()
        .max_w(width)
        .min_w_0()
        .flex_shrink_0()
        .when(!empty, |column| column.px(px(16.)))
        .v_flex()
}

fn draft_bottom_dock() -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .mt(px(12.))
        .v_flex()
        .items_center()
}

fn composer_context_header() -> Div {
    div()
        .min_w_0()
        .p(px(6.))
        .h_flex()
        .flex_wrap()
        .items_center()
        .gap(px(0.))
}

fn composer_workspace_content(
    label: impl Into<SharedString>,
    font_size: Pixels,
    colors: &ThemeColors,
) -> Div {
    div()
        .h_flex()
        .min_w_0()
        .items_center()
        .gap(px(4.))
        .text_size(font_size)
        .line_height(relative(1.625))
        .font_normal()
        .whitespace_nowrap()
        .text_color(rgb(colors.text_primary))
        .child(
            Icon::new(Glyph::Folder)
                .size(px(16.))
                .flex_shrink_0()
                .text_color(rgba(colors.foreground_subtle)),
        )
        .child(div().min_w_0().truncate().child(label.into()))
        .child(
            Icon::new(Glyph::ChevronDown)
                .size(px(14.))
                .flex_shrink_0()
                .text_color(rgba(colors.foreground_subtle)),
        )
}

fn composer_workspace_button(
    label: impl Into<SharedString>,
    font_size: Pixels,
    colors: &ThemeColors,
) -> Button {
    let label = label.into();
    Button::new("composer-workspace")
        .ghost()
        .small()
        .h(px(28.))
        .min_w_0()
        .max_w(px(240.))
        .pl(px(12.))
        .pr(px(8.))
        .border_1()
        .border_color(rgba(0x00000000))
        .rounded(px(14.))
        .child(composer_workspace_content(label.clone(), font_size, colors))
        .accessibility_label(label)
}

fn composer_input_surface(colors: &ThemeColors) -> Div {
    div()
        .w_full()
        .min_w_0()
        .v_flex()
        .gap(px(12.))
        .p(px(12.))
        .rounded(px(16.))
        .overflow_hidden()
        .bg(rgb(colors.dock_bg))
        .border_1()
        .border_color(rgba(colors.dock_border))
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
        if self.last_synced_theme.get() != Some(theme_key) {
            sync_component_theme(&colors, self.ui_text(14.), cx);
            self.last_synced_theme.set(Some(theme_key));
        }
        self.sync_workflow_pane();
        let viewport_width = window.viewport_size().width;
        let compact = header_uses_compact_navigation(viewport_width);
        let sidebar =
            sidebar_is_visible(self.sidebar_visible, viewport_width) && !self.show_settings;
        let narrow_review = crate::panels::review_uses_single_column(window.viewport_size().width);
        let workflow_pane = self.workflow_pane_active();
        let body = if self.show_settings {
            self.settings_view(window, &colors, cx)
        } else {
            if workflow_pane && narrow_review {
                self.workflow_pane_view(&colors, cx)
            } else if self.review_visible && narrow_review {
                self.review_pane_view
                    .clone()
                    .map(|v| v.into_any_element())
                    .unwrap_or_else(|| self.review_view(&colors, cx))
            } else {
                match self.selected_nav {
                    "skills" => self.skills(&colors, cx),
                    "automations" => self.automations_view(window, &colors, cx),
                    "review" => self
                        .review_pane_view
                        .clone()
                        .map(|v| v.into_any_element())
                        .unwrap_or_else(|| self.review_view(&colors, cx)),
                    _ => {
                        if !narrow_review && self.split_session_id.is_some() {
                            div()
                                .h_flex()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .h_full()
                                .child(
                                    self.transcript_view
                                        .clone()
                                        .map(|v| v.into_any_element())
                                        .unwrap_or_else(|| self.chat(window, &colors, cx)),
                                )
                                .child(div().w(px(1.)).h_full().bg(rgba(colors.card_border)))
                                .child(self.split_pane_thread(window, &colors, cx))
                                .into_any_element()
                        } else {
                            self.transcript_view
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
            .track_focus(&self.root_focus)
            .on_action(
                cx.listener(|this, _: &NewTask, window, cx| this.new_conversation(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar_visible = !this.sidebar_visible;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSearch, window, cx| {
                this.open_command_palette(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Settings, _, cx| {
                this.show_settings = !this.show_settings;
                cx.notify();
            }))
            .on_action(
                cx.listener(|this, _: &FocusComposer, window, cx| this.focus_composer(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ToggleReview, window, cx| this.toggle_review(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleTerminal, _, cx| this.toggle_terminal(cx)))
            .on_action(cx.listener(|this, _: &PasteImage, _, cx| {
                this.paste_image_from_clipboard(cx)
            }))
            .on_action(cx.listener(|this, _: &TogglePlanMode, _, cx| {
                this.toggle_plan_mode(cx)
            }))
            .on_action(cx.listener(|this, _: &FindInThread, window, cx| {
                this.toggle_thread_find(window, cx);
            }))
            .on_action(cx.listener(|this, _: &EmergencyStop, _, cx| {
                if this.is_executing {
                    this.stop_run(cx);
                }
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                let mods = event.keystroke.modifiers;
                if mods.alt && !mods.control && !mods.platform
                    && this.review_visible
                    && this.right_panel_tab == RightPanelTab::Diff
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
                if this.palette_open {
                    this.close_command_palette(window, cx);
                    return;
                }
                if this.thread_find_open {
                    this.close_thread_find(cx);
                    this.focus_composer(window, cx);
                    return;
                }
                if this.search_open {
                    this.search_open = false;
                    this.focus_composer(window, cx);
                    cx.notify();
                    return;
                }
                if !this.search_input.read(cx).value().is_empty() {
                    this.search_input.update(cx, |input, cx| {
                        input.set_value(String::new(), window, cx);
                    });
                    cx.notify();
                    return;
                }
                if this
                    .search_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
                {
                    this.focus_composer(window, cx);
                    return;
                }
                if this.workflow_pane_active() {
                    this.close_workflow_pane(window, cx);
                    return;
                }
                this.review_visible = false;
                this.terminal_visible = false;
                this.automation_form = false;
                this.show_settings = false;
                this.focus_composer(window, cx);
            }))
            .relative()
            .size_full()
            .h_flex()
            .on_drop::<gpui::ExternalPaths>(cx.listener(
                |this, paths: &gpui::ExternalPaths, window, cx| {
                    this.handle_dropped_external_paths(&paths.0, window, cx);
                },
            ))
            .bg(rgb(colors.root_bg))
            .text_color(rgb(colors.text_primary))
            .text_size(px(14.))
            .when(sidebar, |root| {
                root.child(
                    self.sidebar_view
                        .clone()
                        .map(|v| v.into_any_element())
                        .unwrap_or_else(|| self.sidebar(&colors, cx)),
                )
            })
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(!self.show_settings, |view| {
                        view.child(self.header(compact, viewport_width, &colors, cx))
                    })
                    .when(!self.storage_error.is_empty(), |root| {
                        root.child(
                            div()
                                .p_2()
                                .text_size(px(12.))
                                .text_color(rgb(colors.workflow_error))
                                .child(self.storage_error.clone()),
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
                            .when(workflow_pane && !narrow_review, |root| {
                                root.child(
                                    div()
                                        .w(crate::panels::REVIEW_SIDE_PANE_WIDTH)
                                        .flex_shrink_0()
                                        .h_full()
                                        .border_l_1()
                                        .border_color(rgba(colors.card_border))
                                        .child(self.workflow_pane_view(&colors, cx)),
                                )
                            })
                            .when(
                                self.review_visible
                                    && !workflow_pane
                                    && !narrow_review
                                    && !self.show_settings,
                                |root| {
                                    root.child(
                                        div()
                                            .w(crate::panels::REVIEW_SIDE_PANE_WIDTH)
                                            .flex_shrink_0()
                                            .h_full()
                                            .border_l_1()
                                            .border_color(rgba(colors.card_border))
                                            .child(
                                                self.review_pane_view
                                                    .clone()
                                                    .map(|v| v.into_any_element())
                                                    .unwrap_or_else(|| {
                                                        self.review_view(&colors, cx)
                                                    }),
                                            ),
                                    )
                                },
                            )
                            .when(
                                self.artifact_visible
                                    && self.artifact_pane.is_some()
                                    && !workflow_pane
                                    && !self.review_visible
                                    && !narrow_review
                                    && !self.show_settings,
                                |root| {
                                    root.child(
                                        div()
                                            .w(crate::panels::REVIEW_SIDE_PANE_WIDTH)
                                            .flex_shrink_0()
                                            .h_full()
                                            .border_l_1()
                                            .border_color(rgba(colors.card_border))
                                            .child(self.artifact_pane_view(&colors, window, cx)),
                                    )
                                },
                            )
                            .when(self.side_chat_open && !self.show_settings, |root| {
                                root.child(self.side_chat_drawer(&colors, cx))
                            }),
                    )
                    .when(self.terminal_visible && !self.show_settings, |root| {
                        root.child(
                            self.terminal_view
                                .clone()
                                .map(|v| v.into_any_element())
                                .unwrap_or_else(|| {
                                    self.terminal_drawer(
                                        &colors,
                                        crate::panels::command_drawer_height(
                                            window.viewport_size().height,
                                        ),
                                        cx,
                                    )
                                }),
                        )
                    }),
            )
            .when(self.search_open, |root| {
                root.child(self.search_modal(&colors, cx))
            })
            .when(self.palette_open, |root| {
                root.child(self.command_palette_overlay(&colors, cx))
            })
            .when(
                self.floating_hud_window.is_none()
                    && automation_ui::should_show_floating_stop_bar(
                        self.is_executing,
                        self.active_automation_tool.as_ref(),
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
    // Searchable Select rows use the component accent token for their
    // highlighted/selected background, not `list_hover`. Project it to the
    // reference menu-hover surface so keyboard and pointer states stay neutral.
    palette.accent = rgb(colors.menu_hover).into();
    palette.accent_foreground = palette.foreground;
    // Select/Combobox popup rows use the reference menu-hover surface, not the
    // semi-transparent page selection token.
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
impl PiDesktopApp {
    pub(crate) fn sidebar(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let query = self.search_input.read(cx).value().to_lowercase();
        let archived_count = self
            .conversations
            .iter()
            .filter(|entry| {
                let (is_archived, has_history) = if entry.id == self.session.id {
                    (self.session.archived, !self.session.messages.is_empty())
                } else if let Some(s) = self.session_history.get(&entry.id) {
                    (s.archived, !s.messages.is_empty())
                } else if let Some(summary) = self.session_summaries.get(&entry.id) {
                    (summary.archived, summary.message_count > 0)
                } else {
                    (false, false)
                };
                is_archived && has_history
            })
            .count();
        let mut visible_conversations: Vec<_> = self
            .conversations
            .iter()
            .filter(|entry| {
                let session = if entry.id == self.session.id {
                    Some(&self.session)
                } else {
                    self.session_history.get(&entry.id)
                };
                let summary = self.session_summaries.get(&entry.id);
                let (has_history, messages, is_archived) = match session {
                    Some(s) => (!s.messages.is_empty(), s.messages.as_slice(), s.archived),
                    None => match summary {
                        Some(sum) => (sum.message_count > 0, &[][..], sum.archived),
                        None => (false, &[][..], false),
                    },
                };
                let running = self.is_session_executing(&entry.id);
                let state = self.task_states.get(&entry.id);
                let filter_match = match self.task_filter {
                    TaskFilter::WithChanges if session.is_none() => {
                        state.is_some_and(|s| !s.file_changes.is_empty())
                            || summary.is_some_and(|sum| sum.has_changes)
                    }
                    TaskFilter::WithErrors if session.is_none() => {
                        state.is_some_and(|s| s.error.is_some())
                            || summary.is_some_and(|sum| sum.has_errors)
                    }
                    _ => task_matches_filter(self.task_filter, state, messages),
                };
                (has_history || running)
                    && (!is_archived || self.show_archived_sessions)
                    && (query.is_empty() || entry.title.to_lowercase().contains(&query))
                    && filter_match
                    && match self.sidebar_status_filter {
                        SidebarStatusFilter::All => true,
                        SidebarStatusFilter::Running => running,
                        SidebarStatusFilter::NeedsApproval => self.session_needs_approval(&entry.id),
                        SidebarStatusFilter::Unread => {
                            self.unread_completed_sessions.contains(&entry.id)
                        }
                    }
                    && self.sidebar_tag_filter.as_ref().is_none_or(|tag| {
                        self.preferences
                            .session_tags
                            .get(&entry.id)
                            .is_some_and(|tags| tags.iter().any(|t| t == tag))
                    })
            })
            .collect();
        visible_conversations.sort_by_key(|entry| {
            let pinned = if entry.id == self.session.id {
                self.session.pinned
            } else if let Some(s) = self.session_history.get(&entry.id) {
                s.pinned
            } else {
                self.session_summaries
                    .get(&entry.id)
                    .is_some_and(|sum| sum.pinned)
            };
            std::cmp::Reverse(pinned)
        });
        let skills_active = self.selected_nav == "skills" && !self.show_settings;
        let automations_active = self.selected_nav == "automations" && !self.show_settings;
        div()
            .id("workbench-sidebar")
            .v_flex()
            .w(SIDEBAR_WIDTH)
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(c.sidebar_bg))
            // The 56px top strip matches the desktop drag/title clearance.
            // On macOS: traffic lights take ~96px, followed by sidebar toggle, back, and forward.
            .child(
                div()
                    .pt(px(10.))
                    .h(px(56.))
                    .pl(px(if cfg!(target_os = "macos") { 96. } else { 16. }))
                    .pr_2()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                icon_button(
                                    "sidebar-hide",
                                    self.tr("收起侧栏", "Hide sidebar"),
                                    Glyph::PanelLeftClose,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.sidebar_visible = false;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                Button::new("sidebar-nav-back")
                                    .ghost()
                                    .small()
                                    .h(px(28.))
                                    .w(px(28.))
                                    .p_0()
                                    .icon(Glyph::ArrowLeft)
                                    .tooltip(self.tr("返回", "Back"))
                                    .disabled(self.nav_back_stack.is_empty())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.navigate_back(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("sidebar-nav-forward")
                                    .ghost()
                                    .small()
                                    .h(px(28.))
                                    .w(px(28.))
                                    .p_0()
                                    .icon(Glyph::ArrowRight)
                                    .tooltip(self.tr("前进", "Forward"))
                                    .disabled(self.nav_forward_stack.is_empty())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.navigate_forward(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(2.))
                            .child(
                                icon_button(
                                    "toggle-search",
                                    self.tr("搜索 (⌘K)", "Search (⌘K)"),
                                    Glyph::Search,
                                )
                                .selected(self.search_open)
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.search_open = !this.search_open;
                                        if this.search_open {
                                            this.search_input
                                                .read(cx)
                                                .focus_handle(cx)
                                                .focus(window, cx);
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                icon_button(
                                    "filter-tasks",
                                    self.tr("筛选", "Filter"),
                                    Glyph::SlidersHorizontal,
                                )
                                .selected(self.task_filter != TaskFilter::All)
                                .dropdown_menu_with_anchor(
                                    Anchor::BottomLeft,
                                    {
                                        let app = cx.entity().downgrade();
                                        let active_filter = self.task_filter;
                                        let all_label = self.tr("全部任务", "All tasks");
                                        let changes_label =
                                            self.tr("有文件变更", "With file changes");
                                        let goal_label = self.tr("含持续目标", "With active goal");
                                        let errors_label = self.tr("出错任务", "With errors");
                                        move |menu, _, _| {
                                            let entries = [
                                                (TaskFilter::All, all_label),
                                                (TaskFilter::WithChanges, changes_label),
                                                (TaskFilter::WithGoal, goal_label),
                                                (TaskFilter::WithErrors, errors_label),
                                            ];
                                            let mut menu = menu;
                                            for (filter, label) in entries {
                                                let app = app.clone();
                                                menu = menu.item(
                                                    PopupMenuItem::new(label)
                                                        .checked(active_filter == filter)
                                                        .on_click(move |_, _, cx| {
                                                            let _ = app.update(cx, |this, cx| {
                                                                this.task_filter = filter;
                                                                this.notify_sidebar(cx);
                                                            });
                                                        }),
                                                );
                                            }
                                            menu
                                        }
                                    },
                                ),
                            ),
                    ),
            )
            // Primary navigation: reference px-2, 4px rhythm, 32px rows.
            .child(
                div()
                    .v_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .px_2()
                    .pt_1()
                    .pb_1()
                    .child(
                        Button::new("new-task")
                            .ghost()
                            .small()
                            .h(SIDEBAR_NAV_ROW_HEIGHT)
                            .rounded(SIDEBAR_NAV_RADIUS)
                            .justify_start()
                            .w_full()
                            .child(
                                div()
                                    .w_full()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Icon::new(Glyph::CirclePlus).size(px(16.)).flex_shrink_0(),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .child(self.tr("新建任务", "New Task")),
                                    )
                                    .child(
                                        div()
                                            .ml_auto()
                                            .flex_shrink_0()
                                            .text_size(px(11.))
                                            .font_normal()
                                            .text_color(rgba(c.foreground_subtlest))
                                            .child(if cfg!(target_os = "macos") {
                                                "⌘ N"
                                            } else {
                                                "Ctrl+N"
                                            }),
                                    ),
                            )
                            .accessibility_label(self.tr("新建任务", "New Task"))
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.new_conversation(window, cx)
                                }),
                            ),
                    )
                    .child(
                        sidebar_action(
                            "automation-nav",
                            self.tr("自动化", "Automations"),
                            Glyph::CalendarClock,
                        )
                        .w_full()
                        .selected(automations_active)
                        .toggled(automations_active)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.selected_nav = "automations";
                            this.show_settings = false;
                            cx.notify();
                        })),
                    )
                    .child(
                        sidebar_action("skills-nav", self.t().skills_tools, Glyph::Blocks)
                            .w_full()
                            .selected(skills_active)
                            .toggled(skills_active)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.selected_nav = "skills";
                                this.show_settings = false;
                                cx.notify();
                            })),
                    ),
            )
            // Spacing to divider: 21pt (42 Retina px), landing divider at Retina y=352
            .child(div().h(SIDEBAR_NAV_TO_TASKS_GAP))
            // 1px horizontal divider matching Pi Desktop 3.16.2 reference at Retina y=352
            .child(div().w_full().px_3().child(div().w_full().h(px(1.)).bg(
                if Theme::global(cx).is_dark() {
                    rgb(0x3d3d3d)
                } else {
                    rgba(c.card_border)
                },
            )))
            // Projects and tasks list
            .child(
                div().v_flex().flex_1().min_h_0().child(
                    div()
                        .id("history-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .v_flex()
                        .gap_1()
                        .px_2()
                        .pb_2()
                        .child(
                            div()
                                .pt(px(16.))
                                .px_2()
                                .h(px(28.))
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_medium()
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(self.tr("项目", "Projects")),
                                )
                                .child(
                                    icon_button(
                                        "new-project",
                                        self.tr("打开项目目录", "Open project folder"),
                                        Glyph::Plus,
                                    )
                                    .disabled(self.project_selecting)
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            this.select_project(None, window, cx);
                                        },
                                    )),
                                ),
                        )
                        .when(
                            self.project_tree_groups.is_empty() && !visible_conversations.is_empty(),
                            |list| {
                                list.child(
                                    Button::new("sidebar-workspace")
                                        .ghost()
                                        .small()
                                        .h(SIDEBAR_NAV_ROW_HEIGHT)
                                        .rounded(SIDEBAR_NAV_RADIUS)
                                        .justify_start()
                                        .px(px(8.))
                                        .w_full()
                                        .disabled(self.project_selecting)
                                        .tooltip(self.workspace_dir.display().to_string())
                                        .accessibility_label(self.workspace_name())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.select_project(None, window, cx);
                                        }))
                                        .child(
                                            div()
                                                .w_full()
                                                .h_flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    Icon::new(Glyph::Folder)
                                                        .size(px(16.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .flex_shrink_0(),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(px(14.))
                                                        .child(self.workspace_name()),
                                                ),
                                        ),
                                )
                            },
                        )
                        .children(self.project_tree_groups.iter().map(|group| {
                            let is_collapsed = self.collapsed_projects.contains(&group.root);
                            let active_group = group.root == self.workspace_dir;
                            let root_for_toggle = group.root.clone();
                            let root_for_new = group.root.clone();
                            let root_for_wt = group.root.clone();
                            let running_count = group.threads.iter().filter(|t| t.running).count();
                            let other_threads: Vec<_> = if !active_group && !is_collapsed {
                                group
                                    .threads
                                    .iter()
                                    .filter(|t| {
                                        !t.archived
                                            && (query.is_empty()
                                                || t.title.to_lowercase().contains(&query))
                                    })
                                    .take(12)
                                    .cloned()
                                    .collect()
                            } else {
                                Vec::new()
                            };
                            let app = cx.entity().downgrade();
                            let new_thread_lbl = self.tr("新建线程", "New Thread");
                            let new_wt_lbl =
                                self.tr("新建 Worktree 隔离线程", "New Worktree Thread");
                            let remote_enabled = self.remote_sandbox_plugin_enabled();
                            let new_remote_lbl =
                                self.tr("新建远程容器线程", "New Remote Sandbox Thread");
                            div()
                                .id(format!("proj-group-{}", group.root.to_string_lossy()))
                                .v_flex()
                                .w_full()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(2.))
                                        .w_full()
                                        .child(
                                            Button::new(format!(
                                                "proj-hdr-{}",
                                                group.root.to_string_lossy()
                                            ))
                                            .ghost()
                                            .small()
                                            .h_auto()
                                            .py(px(4.))
                                            .rounded(SIDEBAR_NAV_RADIUS)
                                            .justify_start()
                                            .px(px(6.))
                                            .selected(active_group)
                                            .flex_1()
                                            .min_w_0()
                                            .tooltip(group.root.display().to_string())
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(5.))
                                                    .child(
                                                        Icon::new(if is_collapsed {
                                                            Glyph::ChevronRight
                                                        } else {
                                                            Glyph::ChevronDown
                                                        })
                                                        .size(px(12.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .flex_shrink_0(),
                                                    )
                                                    .child(
                                                        Icon::new(Glyph::Folder)
                                                            .size(px(14.))
                                                            .text_color(if active_group {
                                                                gpui::Hsla::from(rgb(c.link))
                                                            } else {
                                                                gpui::Hsla::from(rgba(
                                                                    c.foreground_subtle,
                                                                ))
                                                            })
                                                            .flex_shrink_0(),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .flex_1()
                                                            .v_flex()
                                                            .gap(px(1.))
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(px(13.))
                                                                    .when(active_group, |d| {
                                                                        d.font_semibold()
                                                                    })
                                                                    .child(group.name.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(px(10.5))
                                                                    .text_color(rgba(
                                                                        c.foreground_subtlest,
                                                                    ))
                                                                    .child(compact_display_path(
                                                                        &group.root,
                                                                    )),
                                                            ),
                                                    )
                                                    .when(!group.exists_on_disk, |row| {
                                                        row.child(
                                                            div()
                                                                .px(px(4.))
                                                                .py(px(1.))
                                                                .rounded(px(4.))
                                                                .bg(rgba(c.card_user_bg))
                                                                .text_size(px(9.5))
                                                                .text_color(rgba(
                                                                    c.foreground_subtle,
                                                                ))
                                                                .child(self.tr("离线", "Offline")),
                                                        )
                                                    })
                                                    .when(running_count > 0, |row| {
                                                        row.child(
                                                            div()
                                                                .px(px(5.))
                                                                .py(px(1.))
                                                                .rounded_full()
                                                                .bg(rgba(c.card_user_bg))
                                                                .text_size(px(10.))
                                                                .text_color(rgb(c.accent_green))
                                                                .child(format!("{running_count}")),
                                                        )
                                                    }),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_project_collapse(
                                                    root_for_toggle.clone(),
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            Button::new(format!(
                                                "proj-add-{}",
                                                group.root.to_string_lossy()
                                            ))
                                            .ghost()
                                            .small()
                                            .w(px(24.))
                                            .h(px(24.))
                                            .p_0()
                                            .flex_shrink_0()
                                            .icon(Glyph::Plus)
                                            .tooltip(new_thread_lbl)
                                            .dropdown_menu_with_anchor(
                                                Anchor::BottomRight,
                                                move |menu, _, _| {
                                                    let app1 = app.clone();
                                                    let app2 = app.clone();
                                                    let app3 = app.clone();
                                                    let r1 = root_for_new.clone();
                                                    let r2 = root_for_wt.clone();
                                                    let r3 = root_for_wt.clone();
                                                    let menu = menu
                                                        .item(
                                                            PopupMenuItem::new(new_thread_lbl)
                                                                .on_click(move |_, _, cx| {
                                                                    let _ = app1.update(
                                                                        cx,
                                                                        |this, cx| {
                                                                            this.open_project_thread(
                                                                                r1.clone(),
                                                                                None,
                                                                                true,
                                                                                false,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                }),
                                                        )
                                                        .item(
                                                            PopupMenuItem::new(new_wt_lbl)
                                                                .on_click(move |_, _, cx| {
                                                                    let _ = app2.update(
                                                                        cx,
                                                                        |this, cx| {
                                                                            this.open_project_thread(
                                                                                r2.clone(),
                                                                                None,
                                                                                false,
                                                                                true,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                }),
                                                        );
                                                    if remote_enabled {
                                                        menu.item(
                                                            PopupMenuItem::new(new_remote_lbl)
                                                                .on_click(move |_, window, cx| {
                                                                    let _ = app3.update(cx, |_this, cx| {
                                                                        let dir = r3.clone();
                                                                        let worker = cx
                                                                            .background_executor()
                                                                            .spawn(async move {
                                                                                std::process::Command::new("git")
                                                                                    .args(["remote", "get-url", "origin"])
                                                                                    .current_dir(&dir)
                                                                                    .output()
                                                                                    .ok()
                                                                                    .filter(|o| o.status.success())
                                                                                    .map(|o| {
                                                                                        String::from_utf8_lossy(&o.stdout)
                                                                                            .trim()
                                                                                            .to_string()
                                                                                    })
                                                                                    .filter(|s| !s.is_empty())
                                                                            });
                                                                        cx.spawn_in(
                                                                            window,
                                                                            async move |this, cx| {
                                                                                let repo_url =
                                                                                    worker.await;
                                                                                let _ = this
                                                                                    .update_in(
                                                                                        cx,
                                                                                        |this,
                                                                                         window,
                                                                                         cx| {
                                                                                            this.new_remote_sandbox_conversation(
                                                                                                repo_url,
                                                                                                window,
                                                                                                cx,
                                                                                            );
                                                                                        },
                                                                                    );
                                                                            },
                                                                        )
                                                                        .detach();
                                                                    });
                                                                }),
                                                        )
                                                    } else {
                                                        menu
                                                    }
                                                },
                                            ),
                                        ),
                                )
                                .when(!other_threads.is_empty(), |col| {
                                    col.child(div().v_flex().pl(px(14.)).gap(px(1.)).children(
                                        other_threads.into_iter().map(|thread| {
                                            let r = group.root.clone();
                                            let tid = thread.id.clone();
                                            let pop_tid = thread.id.clone();
                                            let pop_lbl = self.tr("独立窗口监控", "Pop out live window");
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
                                                            Button::new(format!(
                                                                "proj-thread-{}-{}",
                                                                group.root.to_string_lossy(),
                                                                thread.id
                                                            ))
                                                            .ghost()
                                                            .small()
                                                            .h(px(26.))
                                                            .rounded(SIDEBAR_NAV_RADIUS)
                                                            .justify_start()
                                                            .px(px(8.))
                                                            .w_full()
                                                            .child(
                                                                div()
                                                                    .w_full()
                                                                    .h_flex()
                                                                    .items_center()
                                                                    .gap(px(6.))
                                                                    .when(thread.needs_approval, |row| {
                                                                        row.child(
                                                                            Icon::new(Glyph::Hand)
                                                                                .size(px(12.))
                                                                                .text_color(rgb(c.workflow_active))
                                                                                .flex_shrink_0(),
                                                                        )
                                                                    })
                                                                    .when(
                                                                        !thread.needs_approval && thread.running,
                                                                        |row| {
                                                                            row.child(
                                                                                Icon::new(Glyph::Loader)
                                                                                    .size(px(12.))
                                                                                    .text_color(rgb(c.accent_green))
                                                                                    .flex_shrink_0(),
                                                                            )
                                                                        },
                                                                    )
                                                                    .when(thread.pinned, |row| {
                                                                        row.child(
                                                                            Icon::new(Glyph::Sparkles)
                                                                                .size(px(11.))
                                                                                .text_color(rgb(c.link))
                                                                                .flex_shrink_0(),
                                                                        )
                                                                    })
                                                                    .child(
                                                                        div()
                                                                            .min_w_0()
                                                                            .flex_1()
                                                                            .truncate()
                                                                            .text_size(px(12.))
                                                                            .text_color(rgba(c.foreground_subtle))
                                                                            .child(thread.title),
                                                                    ),
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.open_project_thread(
                                                                    r.clone(),
                                                                    Some(tid.clone()),
                                                                    false,
                                                                    false,
                                                                    cx,
                                                                );
                                                            })),
                                                        ),
                                                )
                                                .child({
                                                    let split_tid = pop_tid.clone();
                                                    let is_split = self.split_session_id.as_deref()
                                                        == Some(split_tid.as_str());
                                                    icon_button(
                                                        format!(
                                                            "proj-split-{}-{}",
                                                            group.root.to_string_lossy(),
                                                            split_tid
                                                        ),
                                                        self.tr("分屏并排打开", "Open in Split Pane"),
                                                        Glyph::PanelRightOpen,
                                                    )
                                                    .w(px(22.))
                                                    .h(px(22.))
                                                    .flex_shrink_0()
                                                    .selected(is_split)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.toggle_split_pane_session(
                                                            split_tid.clone(),
                                                            cx,
                                                        );
                                                    }))
                                                })
                                                .child(
                                                    icon_button(
                                                        format!(
                                                            "proj-popout-{}-{}",
                                                            group.root.to_string_lossy(),
                                                            pop_tid
                                                        ),
                                                        pop_lbl,
                                                        Glyph::ExternalLink,
                                                    )
                                                    .w(px(22.))
                                                    .h(px(22.))
                                                    .flex_shrink_0()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.popout_session_live(pop_tid.clone(), cx);
                                                    })),
                                                )
                                        }),
                                    ))
                                })
                        }))
                        .when(
                            self.codex_workspace_unimported > 0 && !self.codex_auto_sync_dismissed,
                            |list| {
                                let count = self.codex_workspace_unimported;
                                let sync_title = match self.language {
                                    Language::Chinese => format!("发现 {count} 条 Codex 会话"),
                                    Language::English => format!("{count} Codex sessions found"),
                                };
                                list.child(
                                    div()
                                        .mx_2()
                                        .mt_2()
                                        .p(px(10.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgba(c.settings_border))
                                        .bg(rgb(c.card_bg))
                                        .v_flex()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(4.))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .font_medium()
                                                        .text_color(rgb(c.text_primary))
                                                        .truncate()
                                                        .child(sync_title),
                                                )
                                                .child(
                                                    Button::new("sidebar-codex-dismiss")
                                                        .ghost()
                                                        .xsmall()
                                                        .w(px(20.))
                                                        .h(px(20.))
                                                        .p_0()
                                                        .icon(Glyph::X)
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.codex_auto_sync_dismissed = true;
                                                            cx.notify();
                                                        })),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(
                                                    Button::new("sidebar-codex-sync-now")
                                                        .primary()
                                                        .xsmall()
                                                        .h(px(24.))
                                                        .px(px(8.))
                                                        .rounded(px(6.))
                                                        .disabled(self.codex_import_running || self.is_executing)
                                                        .child(self.tr("导入", "Import"))
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            this.sync_current_workspace_codex_sessions(window, cx);
                                                        })),
                                                )
                                                .child(
                                                    Button::new("sidebar-codex-manage")
                                                        .ghost()
                                                        .xsmall()
                                                        .h(px(24.))
                                                        .px(px(8.))
                                                        .rounded(px(6.))
                                                        .child(self.tr("管理", "Manage"))
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            this.open_codex_import_wizard(window, cx);
                                                        })),
                                                ),
                                        ),
                                )
                            },
                        )
                        .when(
                            self.codex_workspace_unimported == 0 && !self.codex_auto_sync_dismissed,
                            |list| {
                                let suggested_aliases = self.suggested_codex_workspace_aliases();
                                if suggested_aliases.is_empty() {
                                    return list;
                                }
                                let alias_count: usize =
                                    suggested_aliases.iter().map(|(_, count)| *count).sum();
                                let alias_paths: Vec<PathBuf> = suggested_aliases
                                    .iter()
                                    .map(|(path, _)| path.clone())
                                    .collect();
                                let first_path = suggested_aliases
                                    .first()
                                    .map(|(path, _)| path.display().to_string())
                                    .unwrap_or_default();
                                let path_caption = if suggested_aliases.len() > 1 {
                                    format!("{first_path} (+{})", suggested_aliases.len() - 1)
                                } else {
                                    first_path
                                };
                                let title = match self.language {
                                    Language::Chinese => {
                                        format!("发现 {alias_count} 条历史 Codex 会话")
                                    }
                                    Language::English => {
                                        format!("{alias_count} historical Codex sessions")
                                    }
                                };
                                list.child(
                                    div()
                                        .mx_2()
                                        .mt_2()
                                        .p(px(10.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgba(c.settings_border))
                                        .bg(rgb(c.card_bg))
                                        .v_flex()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(4.))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .font_medium()
                                                        .text_color(rgb(c.text_primary))
                                                        .truncate()
                                                        .child(title),
                                                )
                                                .child(
                                                    Button::new("sidebar-codex-alias-dismiss")
                                                        .ghost()
                                                        .xsmall()
                                                        .w(px(20.))
                                                        .h(px(20.))
                                                        .p_0()
                                                        .icon(Glyph::X)
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.codex_auto_sync_dismissed = true;
                                                            cx.notify();
                                                        })),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .truncate()
                                                .child(path_caption),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(
                                                    Button::new("sidebar-codex-alias-import")
                                                        .primary()
                                                        .xsmall()
                                                        .h(px(24.))
                                                        .px(px(8.))
                                                        .rounded(px(6.))
                                                        .disabled(
                                                            self.codex_import_running
                                                                || self.is_executing,
                                                        )
                                                        .child(self.tr("关联并导入", "Link & Import"))
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.bind_codex_aliases_and_sync(
                                                                    alias_paths.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new("sidebar-codex-alias-manage")
                                                        .ghost()
                                                        .xsmall()
                                                        .h(px(24.))
                                                        .px(px(8.))
                                                        .rounded(px(6.))
                                                        .child(self.tr("管理", "Manage"))
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.open_codex_import_wizard(
                                                                    window, cx,
                                                                );
                                                            },
                                                        )),
                                                ),
                                        ),
                                )
                            },
                        )
                        .child(
                            div()
                                .mx_2()
                                .mt_2()
                                .when(self.clone_repo_open || self.clone_repo_busy, |card_div| {
                                    card_div
                                        .p(px(8.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgba(c.settings_border))
                                        .bg(rgb(c.card_bg))
                                })
                                .v_flex()
                                .gap(px(4.))
                                .child(
                                    Button::new("sidebar-clone-repo-toggle")
                                        .ghost()
                                        .small()
                                        .w_full()
                                        .h(px(26.))
                                        .rounded(SIDEBAR_NAV_RADIUS)
                                        .justify_start()
                                        .px(px(6.))
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(
                                                    Icon::new(
                                                        if self.clone_repo_open
                                                            || self.clone_repo_busy
                                                        {
                                                            Glyph::ChevronDown
                                                        } else {
                                                            Glyph::ChevronRight
                                                        },
                                                    )
                                                    .size(px(12.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .flex_shrink_0(),
                                                )
                                                .child(
                                                    Icon::new(Glyph::Download)
                                                        .size(px(12.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .flex_shrink_0(),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .font_medium()
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .truncate()
                                                        .child(self.tr(
                                                            "从 GitHub 克隆项目",
                                                            "Clone GitHub Repo",
                                                        )),
                                                ),
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.clone_repo_open = !this.clone_repo_open;
                                            this.notify_sidebar(cx);
                                        })),
                                )
                                .when(self.clone_repo_open || self.clone_repo_busy, |body| {
                                    body.child(
                                        div()
                                            .h_flex()
                                            .gap(px(4.))
                                            .child(
                                                div().flex_1().child(
                                                    Input::new(&self.clone_repo_input).h(px(26.)),
                                                ),
                                            )
                                            .child(
                                                Button::new("sidebar-clone-repo-btn")
                                                    .secondary()
                                                    .xsmall()
                                                    .disabled(self.clone_repo_busy)
                                                    .child(self.tr("克隆", "Clone"))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.clone_github_repo_from_input(
                                                            window, cx,
                                                        );
                                                    })),
                                            ),
                                    )
                                    .when(!self.clone_repo_notice.is_empty(), |box_div| {
                                        box_div.child(
                                            div()
                                                .text_size(px(10.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .truncate()
                                                .child(self.clone_repo_notice.clone()),
                                        )
                                    })
                                }),
                        )
                        .child(
                            div()
                                .px_2()
                                .pt(px(16.))
                                .pb_1()
                                .v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_medium()
                                        .text_color(rgba(c.foreground_subtlest))
                                        .child(self.tr("任务", "Tasks")),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .gap(px(2.))
                                        .children(
                                            [
                                                (SidebarStatusFilter::All, self.tr("全部", "All")),
                                                (
                                                    SidebarStatusFilter::Running,
                                                    self.tr("运行中", "Run"),
                                                ),
                                                (
                                                    SidebarStatusFilter::NeedsApproval,
                                                    self.tr("待审批", "Appr"),
                                                ),
                                                (
                                                    SidebarStatusFilter::Unread,
                                                    self.tr("未读", "Unread"),
                                                ),
                                            ]
                                            .into_iter()
                                            .map(|(f, lbl)| {
                                                Button::new(format!("sb-filter-{f:?}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .h(px(20.))
                                                    .px(px(5.))
                                                    .selected(self.sidebar_status_filter == f)
                                                    .child(lbl)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.sidebar_status_filter = f;
                                                        this.notify_sidebar(cx);
                                                    }))
                                            }),
                                        )
                                        .child(
                                            Button::new("sb-batch-toggle")
                                                .ghost()
                                                .xsmall()
                                                .h(px(20.))
                                                .px(px(5.))
                                                .selected(self.sidebar_batch_mode)
                                                .child(self.tr("批量", "Batch"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_sidebar_batch_mode(cx);
                                                })),
                                        ),
                                )
                                .when(!self.preferences.session_tags.is_empty(), |col| {
                                    let mut all_tags: Vec<String> = self
                                        .preferences
                                        .session_tags
                                        .values()
                                        .flatten()
                                        .cloned()
                                        .collect();
                                    all_tags.sort();
                                    all_tags.dedup();
                                    col.child(
                                        div()
                                            .h_flex()
                                            .flex_wrap()
                                            .gap(px(2.))
                                            .children(all_tags.into_iter().map(|tag| {
                                                let active = self.sidebar_tag_filter.as_deref()
                                                    == Some(tag.as_str());
                                                let t_click = tag.clone();
                                                Button::new(format!("sb-tag-filter-{tag}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .h(px(18.))
                                                    .px(px(5.))
                                                    .selected(active)
                                                    .child(format!("#{tag}"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.set_sidebar_tag_filter(
                                                            Some(t_click.clone()),
                                                            cx,
                                                        );
                                                    }))
                                            })),
                                    )
                                })
                                .when(
                                    self.sidebar_batch_mode && !self.sidebar_selected_ids.is_empty(),
                                    |col| {
                                        let count = self.sidebar_selected_ids.len();
                                        col.child(
                                            Button::new("sb-batch-archive-btn")
                                                .outline()
                                                .xsmall()
                                                .h(px(22.))
                                                .child(if self.language == Language::Chinese {
                                                    format!("归档已选 ({count})")
                                                } else {
                                                    format!("Archive Selected ({count})")
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.archive_selected_sessions(cx);
                                                })),
                                        )
                                    },
                                ),
                        )
                        .when(
                            visible_conversations.is_empty() && query.is_empty(),
                            |list| {
                                list.child(
                                    div()
                                        .px_3()
                                        .py(px(8.))
                                        .text_size(px(13.))
                                        .text_color(rgba(c.foreground_subtlest))
                                        .child(self.tr("暂无任务", "No tasks")),
                                )
                            },
                        )
                        .when(
                            !query.is_empty() && visible_conversations.is_empty(),
                            |list| {
                                list.child(
                                    div()
                                        .px_3()
                                        .py_3()
                                        .text_size(px(13.))
                                        .text_color(rgba(c.foreground_subtlest))
                                        .child(self.tr("无匹配会话", "No matching threads")),
                                )
                            },
                        )
                        .children(visible_conversations.into_iter().map(|entry| {
                            let id = entry.id.clone();
                            let batch_id = entry.id.clone();
                            let pin_id = entry.id.clone();
                            let rename_id = entry.id.clone();
                            let tag_id = entry.id.clone();
                            let tag_commit_id = entry.id.clone();
                            let fork_id = entry.id.clone();
                            let archive_id = entry.id.clone();
                            let delete_id = entry.id.clone();
                            let app = cx.entity().downgrade();
                            let row_tags = self
                                .preferences
                                .session_tags
                                .get(&entry.id)
                                .cloned()
                                .unwrap_or_default();
                            let is_tagging =
                                self.tag_editor_session_id.as_deref() == Some(entry.id.as_str());
                            let is_batch_selected = self.sidebar_selected_ids.contains(&entry.id);
                            let tag_label = self.tr("标签", "Tags");
                            let (row_pinned, row_archived, row_worktree) =
                                if entry.id == self.session.id {
                                    (
                                        self.session.pinned,
                                        self.session.archived,
                                        self.session.worktree_branch.is_some(),
                                    )
                                } else if let Some(s) = self.session_history.get(&entry.id) {
                                    (s.pinned, s.archived, s.worktree_branch.is_some())
                                } else if let Some(sum) = self.session_summaries.get(&entry.id) {
                                    (sum.pinned, sum.archived, sum.worktree_branch.is_some())
                                } else {
                                    (false, false, false)
                                };
                            let is_renaming =
                                self.renaming_session_id.as_deref() == Some(entry.id.as_str());
                            let pin_label = if row_pinned {
                                self.tr("取消置顶", "Unpin")
                            } else {
                                self.tr("置顶会话", "Pin thread")
                            };
                            let rename_label = self.tr("重命名", "Rename");
                            let fork_label = self.tr("分叉会话", "Fork session");
                            let archive_label = if row_archived {
                                self.tr("取消归档", "Unarchive")
                            } else {
                                self.tr("归档", "Archive")
                            };
                            let delete_label = self.tr("删除会话", "Delete session");
                            let row_executing = self.is_session_executing(&entry.id);
                            let row_needs_approval = self.session_needs_approval(&entry.id);
                            let row_unread = self.unread_completed_sessions.contains(&entry.id)
                                || self.automation_inbox.iter().any(|i| !i.archived && i.unread && i.session_id == entry.id);
                            let row_queued = self
                                .task_states
                                .get(&entry.id)
                                .map_or(0, |s| s.queue.len());
                            let row_workflows = self
                                .task_states
                                .get(&entry.id)
                                .map_or(0, |s| s.workflows.len());
                            let row_has_error = self
                                .task_states
                                .get(&entry.id)
                                .and_then(|s| s.error.as_ref())
                                .is_some();
                            if is_renaming {
                                return div()
                                    .w_full()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .px(px(4.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(Input::new(&self.rename_session_input).h(px(28.))),
                                    )
                                    .child(
                                        icon_button(
                                            format!("rename-save-{}", entry.id),
                                            self.tr("保存名称", "Save title"),
                                            Glyph::Check,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.commit_rename_conversation(cx);
                                        })),
                                    )
                                    .child(
                                        icon_button(
                                            format!("rename-cancel-{}", entry.id),
                                            self.tr("取消", "Cancel"),
                                            Glyph::X,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.renaming_session_id = None;
                                            this.notify_sidebar(cx);
                                        })),
                                    )
                                    .into_any_element();
                            }
                            div()
                                .w_full()
                                .v_flex()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .w_full()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(2.))
                                        .when(self.sidebar_batch_mode, |row| {
                                            row.child(
                                                Button::new(format!("batch-sel-{}", entry.id))
                                                    .ghost()
                                                    .xsmall()
                                                    .w(px(20.))
                                                    .h(px(20.))
                                                    .p_0()
                                                    .selected(is_batch_selected)
                                                    .child(if is_batch_selected { "☑" } else { "☐" })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.toggle_sidebar_selected(
                                                            batch_id.clone(),
                                                            cx,
                                                        );
                                                    })),
                                            )
                                        })
                                        .child(
                                            Button::new(format!("history-{}", entry.id))
                                        .ghost()
                                        .small()
                                        .h(SIDEBAR_HISTORY_ROW_HEIGHT)
                                        .rounded(SIDEBAR_NAV_RADIUS)
                                        .justify_start()
                                        .px(px(8.))
                                        .selected(entry.is_active)
                                        .toggled(entry.is_active)
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .w_full()
                                                .h_flex()
                                                .items_center()
                                                .gap_2()
                                                .when(row_needs_approval, |row| {
                                                    row.child(
                                                        Icon::new(Glyph::Hand)
                                                            .size(px(14.))
                                                            .flex_shrink_0()
                                                            .text_color(rgb(c.workflow_active)),
                                                    )
                                                })
                                                .when(!row_needs_approval && row_executing, |row| {
                                                    row.child(
                                                        Icon::new(Glyph::Loader)
                                                            .size(px(14.))
                                                            .flex_shrink_0()
                                                            .text_color(rgba(c.foreground_subtle)),
                                                    )
                                                })
                                                .when(
                                                    !row_needs_approval
                                                        && !row_executing
                                                        && row_unread,
                                                    |row| {
                                                        row.child(
                                                            div()
                                                                .size(px(7.))
                                                                .flex_shrink_0()
                                                                .rounded_full()
                                                                .bg(rgb(c.accent_green)),
                                                        )
                                                    },
                                                )
                                                .when(
                                                    !row_needs_approval
                                                        && !row_executing
                                                        && !row_unread
                                                        && row_has_error,
                                                    |row| {
                                                        row.child(
                                                            div()
                                                                .size(px(7.))
                                                                .flex_shrink_0()
                                                                .rounded_full()
                                                                .bg(rgb(c.workflow_error)),
                                                        )
                                                    },
                                                )
                                                .when(row_pinned, |row| {
                                                    row.child(
                                                        Icon::new(Glyph::Sparkles)
                                                            .size(px(12.))
                                                            .flex_shrink_0()
                                                            .text_color(rgb(c.link)),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .flex_1()
                                                        .truncate()
                                                        .text_size(px(14.))
                                                        .child(entry.title.clone()),
                                                )
                                                .when(row_worktree, |row| {
                                                    row.child(
                                                        div()
                                                            .px(px(4.))
                                                            .rounded(px(4.))
                                                            .bg(rgba(c.card_user_bg))
                                                            .text_size(px(10.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child("WT"),
                                                    )
                                                })
                                                .when(row_queued > 0, |row| {
                                                    row.child(
                                                        div()
                                                            .px(px(4.))
                                                            .rounded(px(4.))
                                                            .bg(rgba(c.card_user_bg))
                                                            .text_size(px(10.))
                                                            .text_color(rgb(c.link))
                                                            .child(format!("Q:{row_queued}")),
                                                    )
                                                })
                                                .when(row_workflows > 0, |row| {
                                                    row.child(
                                                        div()
                                                            .px(px(4.))
                                                            .rounded(px(4.))
                                                            .bg(rgba(c.card_user_bg))
                                                            .text_size(px(10.))
                                                            .text_color(rgb(c.link))
                                                            .child(format!("WF:{row_workflows}")),
                                                    )
                                                }),
                                        )
                                        .accessibility_label(entry.title.clone())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.activate_conversation(&id, window, cx)
                                        })),
                                )
                                .child(
                                    Button::new(format!("history-menu-{}", entry.id))
                                        .ghost()
                                        .small()
                                        .h(px(24.))
                                        .w(px(24.))
                                        .p_0()
                                        .flex_shrink_0()
                                        .icon(Glyph::Ellipsis)
                                        .disabled(row_executing)
                                        .accessibility_label(self.tr("会话操作", "Session actions"))
                                        .dropdown_menu_with_anchor(
                                            Anchor::BottomRight,
                                            move |menu, _, _| {
                                                let pin_app = app.clone();
                                                let rename_app = app.clone();
                                                let tag_app = app.clone();
                                                let fork_app = app.clone();
                                                let archive_app = app.clone();
                                                let del_app = app.clone();
                                                let pin_target = pin_id.clone();
                                                let rename_target = rename_id.clone();
                                                let tag_target = tag_id.clone();
                                                let fork_target = fork_id.clone();
                                                let archive_target = archive_id.clone();
                                                let del_target = delete_id.clone();
                                                menu.item(PopupMenuItem::new(pin_label).on_click(
                                                    move |_, _, cx| {
                                                        let _ = pin_app.update(cx, |this, cx| {
                                                            this.toggle_pin_conversation(
                                                                &pin_target,
                                                                cx,
                                                            );
                                                        });
                                                    },
                                                ))
                                                .item(PopupMenuItem::new(rename_label).on_click(
                                                    move |_, window, cx| {
                                                        let _ = rename_app.update(cx, |this, cx| {
                                                            this.start_rename_conversation(
                                                                &rename_target,
                                                                window,
                                                                cx,
                                                            );
                                                        });
                                                    },
                                                ))
                                                .item(PopupMenuItem::new(tag_label).on_click(
                                                    move |_, window, cx| {
                                                        let _ = tag_app.update(cx, |this, cx| {
                                                            this.open_tag_editor_for_session(
                                                                tag_target.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        });
                                                    },
                                                ))
                                                .item(PopupMenuItem::new(fork_label).on_click(
                                                    move |_, window, cx| {
                                                        let _ = fork_app.update(cx, |this, cx| {
                                                            this.fork_conversation(
                                                                &fork_target,
                                                                window,
                                                                cx,
                                                            );
                                                        });
                                                    },
                                                ))
                                                .item(PopupMenuItem::new(archive_label).on_click(
                                                    move |_, _, cx| {
                                                        let _ =
                                                            archive_app.update(cx, |this, cx| {
                                                                this.toggle_archive_conversation(
                                                                    &archive_target,
                                                                    cx,
                                                                );
                                                            });
                                                    },
                                                ))
                                                .item(PopupMenuItem::new(delete_label).on_click(
                                                    move |_, window, cx| {
                                                        let _ = del_app.update(cx, |this, cx| {
                                                            this.delete_conversation(
                                                                &del_target,
                                                                window,
                                                                cx,
                                                            );
                                                        });
                                                    },
                                                ))
                                            },
                                        ),
                                )
                                )
                                .when(!row_tags.is_empty(), |col| {
                                    let sid = entry.id.clone();
                                    col.child(
                                        div()
                                            .pl(px(8.))
                                            .h_flex()
                                            .flex_wrap()
                                            .gap(px(2.))
                                            .children(row_tags.into_iter().map(|tg| {
                                                let s = sid.clone();
                                                let t = tg.clone();
                                                Button::new(format!("row-tag-{s}-{tg}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .h(px(16.))
                                                    .px(px(4.))
                                                    .tooltip(self.tr("点击移除标签", "Click to remove tag"))
                                                    .child(
                                                        div()
                                                            .text_size(px(10.))
                                                            .text_color(rgb(c.link))
                                                            .child(format!("#{tg} ×")),
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.remove_session_tag(&s, &t, cx);
                                                    }))
                                            })),
                                    )
                                })
                                .when(is_tagging, |col| {
                                    col.child(
                                        div()
                                            .px(px(4.))
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(Input::new(&self.tag_input).h(px(24.))),
                                            )
                                            .child(
                                                Button::new(format!("tag-add-{}", entry.id))
                                                    .outline()
                                                    .xsmall()
                                                    .child(self.tr("添加", "Add"))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.add_tag_from_input(
                                                                &tag_commit_id,
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            )
                                            .child(
                                                icon_button(
                                                    format!("tag-close-{}", entry.id),
                                                    self.tr("关闭", "Close"),
                                                    Glyph::X,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.tag_editor_session_id = None;
                                                    this.notify_sidebar(cx);
                                                })),
                                            ),
                                    )
                                })
                                .into_any_element()
                        }))
                        .when(archived_count > 0, |list| {
                            let toggle_text = if self.show_archived_sessions {
                                if self.language == Language::Chinese {
                                    format!("隐藏已归档 ({archived_count})")
                                } else {
                                    format!("Hide archived ({archived_count})")
                                }
                            } else if self.language == Language::Chinese {
                                format!("显示已归档 ({archived_count})")
                            } else {
                                format!("Show archived ({archived_count})")
                            };
                            list.child(
                                Button::new("toggle-archived-sessions")
                                    .ghost()
                                    .small()
                                    .h(px(26.))
                                    .justify_start()
                                    .px(px(8.))
                                    .w_full()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgba(c.foreground_subtlest))
                                            .child(toggle_text),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_archived_sessions = !this.show_archived_sessions;
                                        this.notify_sidebar(cx);
                                    })),
                            )
                        }),
                ),
            )
            // Footer: Left User profile "连接使用", Right Smartphone + Settings gear
            .child(
                div()
                    .flex_shrink_0()
                    .px_3()
                    .pt_2()
                    .pb_4()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        Button::new("sidebar-profile")
                            .ghost()
                            .small()
                            .h(px(32.))
                            .rounded(px(8.))
                            .px_2()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_settings = true;
                                this.settings_section = settings::Section::Providers;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .w(px(22.))
                                            .h(px(22.))
                                            .rounded_full()
                                            .bg(rgba(c.card_border))
                                            .h_flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                div()
                                                    .w(px(10.))
                                                    .h(px(10.))
                                                    .rounded_full()
                                                    .bg(if self.has_active_model_credential() {
                                                        rgb(c.accent_green)
                                                    } else {
                                                        rgba(c.foreground_subtle)
                                                    }),
                                            ),
                                    )
                                    .child({
                                        let (en_acct, _, en_ch, _, _, _) =
                                            self.provider_registry.enabled_counts();
                                        let connected = self.has_active_model_credential();
                                        let label: SharedString = if connected && (en_acct > 0 || en_ch > 0) {
                                            match self.language {
                                                Language::Chinese => {
                                                    format!("{en_acct} 账户 · {en_ch} 渠道").into()
                                                }
                                                Language::English => {
                                                    format!("{en_acct} acct · {en_ch} ch").into()
                                                }
                                            }
                                        } else {
                                            self.tr("连接使用", "Connect").into()
                                        };
                                        div()
                                            .text_size(px(13.))
                                            .font_normal()
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(label)
                                    }),
                            )
                            .tooltip(self.tr("模型服务与登录设置", "Provider & Login Settings")),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(2.))
                            .child(
                                Button::new("sidebar-mobile")
                                    .ghost()
                                    .small()
                                    .h(px(28.))
                                    .w(px(28.))
                                    .p_0()
                                    .icon(Glyph::FileKey)
                                    .tooltip(self.tr("配置同步与分享", "Config Sync & Share"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_settings = true;
                                        this.settings_section = settings::Section::AgentConfig;
                                        this.settings_expanded_cards.insert("advanced-sync");
                                        cx.notify();
                                    })),
                            )
                            .child(
                                sidebar_action("settings-nav", self.t().settings, Glyph::Settings)
                                    .selected(self.show_settings)
                                    .toggled(self.show_settings)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_settings = !this.show_settings;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
    pub(super) fn workspace_name(&self) -> String {
        self.workspace_dir
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.workspace_dir.display().to_string())
    }
    fn search_modal(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let query = self.search_input.read(cx).value().trim().to_lowercase();
        let has_query = !query.is_empty();

        let fulltext_hits: Vec<pi_agent_core::TranscriptSearchHit> = if has_query {
            let mut memory_sig = interactions::session_change_sig(&self.session);
            for s in self.session_history.values() {
                if s.id != self.session.id && !s.messages.is_empty() {
                    let sig = interactions::session_change_sig(s);
                    memory_sig = memory_sig.wrapping_add(sig.rotate_left(13) ^ 0x9e37_79b9_7f4a_7c15);
                }
            }
            let cached_mem = {
                let cache = self.search_memory_cache.borrow();
                cache
                    .as_ref()
                    .filter(|(cq, csig, _)| cq == &query && *csig == memory_sig)
                    .map(|(_, _, hits)| hits.clone())
            };
            let memory_hits = if let Some(hits) = cached_mem {
                hits
            } else {
                let mut refs: Vec<&pi_agent_core::Session> = Vec::new();
                refs.push(&self.session);
                for s in self.session_history.values() {
                    if s.id != self.session.id && !s.messages.is_empty() {
                        refs.push(s);
                    }
                }
                let hits =
                    pi_agent_core::transcript_search::search_sessions_fulltext(&refs, &query, 24);
                *self.search_memory_cache.borrow_mut() =
                    Some((query.clone(), memory_sig, hits.clone()));
                hits
            };
            let fts_hits = if let Some(fts) = self.fts_index.clone() {
                let mut cache = self.search_fts_cache.borrow_mut();
                if let Some((cached_q, hits)) = cache.as_ref() {
                    if cached_q == &query {
                        hits.clone()
                    } else {
                        let prev = hits.clone();
                        *cache = Some((query.clone(), prev.clone()));
                        drop(cache);
                        let q_bg = query.clone();
                        cx.spawn(async move |this, cx| {
                            let hits = cx
                                .background_executor()
                                .spawn(async move {
                                    let rows = fts.search(&q_bg, 24);
                                    (q_bg, rows)
                                })
                                .await;
                            let _ = this.update(cx, |this, cx| {
                                let (done_q, rows) = hits;
                                let changed = {
                                    let cache = this.search_fts_cache.borrow();
                                    cache
                                        .as_ref()
                                        .is_none_or(|(cq, _)| cq == &done_q)
                                };
                                if changed {
                                    *this.search_fts_cache.borrow_mut() = Some((done_q, rows));
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                        prev
                    }
                } else {
                    *cache = Some((query.clone(), Vec::new()));
                    drop(cache);
                    let q_bg = query.clone();
                    cx.spawn(async move |this, cx| {
                        let hits = cx
                            .background_executor()
                            .spawn(async move {
                                let rows = fts.search(&q_bg, 24);
                                (q_bg, rows)
                            })
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            let (done_q, rows) = hits;
                            let changed = {
                                let cache = this.search_fts_cache.borrow();
                                cache.as_ref().is_none_or(|(cq, _)| cq == &done_q)
                            };
                            if changed {
                                *this.search_fts_cache.borrow_mut() = Some((done_q, rows));
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            let mut merged = Vec::with_capacity(24);
            let mut seen = std::collections::HashSet::new();
            for hit in memory_hits.into_iter().chain(fts_hits.into_iter()) {
                if seen.insert((hit.session_id.clone(), hit.message_id.clone())) {
                    merged.push(hit);
                }
            }
            merged.sort_by_key(|h| std::cmp::Reverse(h.updated_at));
            merged.truncate(24);
            merged
        } else {
            Vec::new()
        };

        let matching_conversations: Vec<_> = self
            .conversations
            .iter()
            .filter(|entry| {
                let has_history = if entry.id == self.session.id {
                    !self.session.messages.is_empty()
                } else if let Some(s) = self.session_history.get(&entry.id) {
                    !s.messages.is_empty()
                } else {
                    self.session_summaries
                        .get(&entry.id)
                        .is_some_and(|sum| sum.message_count > 0)
                };
                has_history && (!has_query || entry.title.to_lowercase().contains(&query))
            })
            .collect();

        div()
            .id("search-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000055))
            .h_flex()
            .justify_center()
            .items_start()
            .pt(px(90.))
            .on_click(cx.listener(|this, _, window, cx| {
                this.search_open = false;
                this.focus_composer(window, cx);
                cx.notify();
            }))
            .child(
                div()
                    .id("search-modal-card")
                    .w(px(640.))
                    .max_w(px(640.))
                    .bg(rgb(c.card_bg))
                    .border_1()
                    .border_color(rgba(c.card_border))
                    .rounded(px(16.))
                    .shadow_xl()
                    .overflow_hidden()
                    .v_flex()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .h(px(52.))
                            .px_4()
                            .h_flex()
                            .items_center()
                            .gap_3()
                            .border_b_1()
                            .border_color(rgba(c.card_border))
                            .child(
                                Icon::new(Glyph::Search)
                                    .size(px(18.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.search_input)),
                            )
                            .child(
                                Button::new("close-search-modal-esc")
                                    .ghost()
                                    .small()
                                    .h(px(24.))
                                    .px(px(6.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgba(c.card_border))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_medium()
                                            .text_color(rgba(c.foreground_subtle))
                                            .child("Esc"),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.search_open = false;
                                        this.focus_composer(window, cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .px_4()
                            .pt_3()
                            .pb_1()
                            .text_size(px(12.))
                            .font_medium()
                            .text_color(rgba(c.foreground_subtlest))
                            .child(if has_query {
                                self.tr("搜索结果", "Search Results")
                            } else {
                                self.tr("最近任务", "Recent Tasks")
                            }),
                    )
                    .child(
                        div()
                            .id("search-modal-results")
                            .px_2()
                            .pb_2()
                            .max_h(px(360.))
                            .overflow_y_scroll()
                            .v_flex()
                            .gap(px(2.))
                            .when(matching_conversations.is_empty() && fulltext_hits.is_empty(), |list| {
                                list.child(
                                    div()
                                        .h_flex()
                                        .v_flex()
                                        .items_center()
                                        .justify_center()
                                        .py_8()
                                        .gap_2()
                                        .child(
                                            Icon::new(Glyph::Search)
                                                .size(px(24.))
                                                .text_color(rgba(c.foreground_subtlest)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(13.))
                                                .text_color(rgba(c.foreground_subtlest))
                                                .child(if has_query {
                                                    self.tr("暂无搜索结果", "No results found")
                                                } else {
                                                    self.tr("暂无任务", "No tasks")
                                                }),
                                        ),
                                )
                            })
                            .children(matching_conversations.into_iter().map(|entry| {
                                let id = entry.id.clone();
                                let is_active = entry.is_active;
                                Button::new(format!("search-modal-item-{}", entry.id))
                                    .ghost()
                                    .small()
                                    .h(px(38.))
                                    .rounded(px(8.))
                                    .justify_start()
                                    .px_3()
                                    .w_full()
                                    .selected(is_active)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_conversation(&id, window, cx);
                                        this.search_open = false;
                                        this.focus_composer(window, cx);
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .w_full()
                                            .h_flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(13.))
                                                    .font_medium()
                                                    .text_color(rgb(c.text_primary))
                                                    .child(entry.title.clone()),
                                            )
                                            .when(is_active, |row| {
                                                row.child(
                                                    div()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded(px(4.))
                                                        .bg(rgba(c.selected))
                                                        .text_size(px(11.))
                                                        .font_medium()
                                                        .text_color(rgb(c.link))
                                                        .child(self.tr("当前任务", "Current")),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(rgba(c.foreground_subtlest))
                                                    .child(self.workspace_name()),
                                            ),
                                    )
                            }))
                            .when(!fulltext_hits.is_empty(), |list| {
                                list.child(
                                    div()
                                        .px_3()
                                        .pt_2()
                                        .pb_1()
                                        .text_size(px(11.))
                                        .font_medium()
                                        .text_color(rgba(c.foreground_subtlest))
                                        .child(format!(
                                            "{} ({})",
                                            self.tr("全文对话命中", "Full-Text Content Matches"),
                                            fulltext_hits.len()
                                        )),
                                )
                                .children(fulltext_hits.into_iter().enumerate().map(|(idx, hit)| {
                                    let sid = hit.session_id.clone();
                                    Button::new(format!("search-ft-item-{idx}"))
                                        .ghost()
                                        .small()
                                        .h(px(48.))
                                        .rounded(px(8.))
                                        .justify_start()
                                        .px_3()
                                        .w_full()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.activate_conversation(&sid, window, cx);
                                            this.search_open = false;
                                            this.focus_composer(window, cx);
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .w_full()
                                                .v_flex()
                                                .gap(px(1.))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .font_medium()
                                                        .text_color(rgb(c.text_primary))
                                                        .truncate()
                                                        .child(format!(
                                                            "{} · [{}]",
                                                            hit.session_title, hit.role
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .truncate()
                                                        .child(hit.snippet),
                                                ),
                                        )
                                }))
                            }),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_4()
                            .px_4()
                            .py_2()
                            .border_t_1()
                            .border_color(rgba(c.card_border))
                            .text_size(px(11.))
                            .text_color(rgba(c.foreground_subtlest))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(rgba(c.card_border))
                                            .child("↑"),
                                    )
                                    .child(
                                        div()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(rgba(c.card_border))
                                            .child("↓"),
                                    )
                                    .child(self.tr("选择", "Select")),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(rgba(c.card_border))
                                            .child("↵"),
                                    )
                                    .child(self.tr("打开", "Open")),
                            ),
                    ),
            )
            .into_any_element()
    }
    fn header(
        &self,
        compact: bool,
        viewport_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = if self.show_settings {
            self.t().settings.into()
        } else {
            match self.selected_nav {
                "skills" => self.t().skills_tools.into(),
                "automations" => self.t().automations.into(),
                _ => self.session.title.clone(),
            }
        };
        div()
            .h(WORKBENCH_HEADER_HEIGHT)
            .flex_shrink_0()
            .h_flex()
            .items_center()
            .gap_2()
            .px_3()
            .when(!self.session.messages.is_empty(), |row| {
                row.border_b_1().border_color(rgba(c.card_border))
            })
            .when(compact || !self.sidebar_visible, |row| {
                row.pl(px(if cfg!(target_os = "macos") { 96. } else { 16. }))
            })
            .when(!compact && !self.sidebar_visible, |row| {
                row.child(
                    icon_button(
                        "show-sidebar",
                        self.tr("展开侧栏", "Show sidebar"),
                        Glyph::PanelLeftOpen,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sidebar_visible = true;
                        cx.notify();
                    })),
                )
                .child(
                    icon_button(
                        "header-new-task",
                        self.t().new_conversation,
                        Glyph::SquarePen,
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.new_conversation(window, cx))),
                )
            })
            .when(compact, |row| {
                row.children([
                    icon_button("compact-new", self.t().new_conversation, Glyph::SquarePen)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.new_conversation(window, cx)),
                        ),
                    icon_button(
                        "compact-history",
                        self.t().conversation_history,
                        Glyph::MessagesSquare,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.selected_nav = "history";
                        this.show_settings = false;
                        cx.notify();
                    })),
                    icon_button("compact-skills", self.t().skills_tools, Glyph::Sparkles).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.selected_nav = "skills";
                            this.show_settings = false;
                            cx.notify();
                        }),
                    ),
                    icon_button("compact-auto", self.t().automations, Glyph::CalendarClock)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.selected_nav = "automations";
                            this.show_settings = false;
                            cx.notify();
                        })),
                    icon_button("compact-settings", self.t().settings, Glyph::Settings).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.show_settings = !this.show_settings;
                            cx.notify();
                        }),
                    ),
                ])
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .when(
                        !self.show_settings && !self.session.messages.is_empty(),
                        |title_row| {
                            let header_ws = self
                                .session
                                .cwd
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(PathBuf::from)
                                .unwrap_or_else(|| self.active_workspace_dir());
                            let header_ws_full = header_ws.display().to_string();
                            let header_ws_short = compact_display_path(&header_ws);
                            let header_branch = self
                                .session
                                .worktree_branch
                                .is_none()
                                .then(|| self.session.git_branch.clone())
                                .flatten()
                                .filter(|b| !b.trim().is_empty());
                            let header_model = self
                                .session
                                .model
                                .clone()
                                .filter(|m| !m.trim().is_empty());
                            title_row
                                .child(
                                    Button::new("header-workspace-folder")
                                        .ghost()
                                        .small()
                                        .h(px(28.))
                                        .w(px(28.))
                                        .rounded(px(8.))
                                        .icon(Glyph::Folder)
                                        .tooltip(header_ws_full.clone())
                                        .accessibility_label(self.workspace_name()),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(self.ui_text(14.))
                                        .font_semibold()
                                        .text_color(rgb(c.text_primary))
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .id("header-workspace-path-pill")
                                        .max_w(px(180.))
                                        .px(px(7.))
                                        .py(px(2.))
                                        .rounded_full()
                                        .border_1()
                                        .border_color(rgba(c.card_border))
                                        .bg(rgba(c.card_user_bg))
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .tooltip(move |window, cx| {
                                            gpui_kit::component::tooltip::Tooltip::new(
                                                header_ws_full.clone(),
                                            )
                                            .build(window, cx)
                                        })
                                        .child(header_ws_short),
                                )
                                .when_some(header_branch, |row, branch| {
                                    row.child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .max_w(px(140.))
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded_full()
                                            .border_1()
                                            .border_color(rgba(c.card_border))
                                            .bg(rgba(c.card_user_bg))
                                            .child(
                                                Icon::new(Glyph::GitBranch)
                                                    .size(px(11.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .flex_shrink_0(),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(11.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(branch),
                                            ),
                                    )
                                })
                                .when_some(header_model, |row, model| {
                                    row.child(
                                        div()
                                            .max_w(px(130.))
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded_full()
                                            .border_1()
                                            .border_color(rgba(c.card_border))
                                            .bg(rgba(c.card_user_bg))
                                            .truncate()
                                            .text_size(px(11.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(model),
                                    )
                                })
                                .when_some(
                                    self.session.worktree_branch.clone(),
                                    |row, wt_branch| {
                                        let busy = self.is_executing;
                                        row.child(
                                            div()
                                                .id("header-worktree-pill")
                                                .h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .px(px(8.))
                                                .py(px(2.))
                                                .rounded_full()
                                                .border_1()
                                                .border_color(rgba(c.card_border))
                                                .bg(rgba(c.card_user_bg))
                                                .child(
                                                    div()
                                                        .max_w(px(140.))
                                                        .truncate()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(wt_branch),
                                                )
                                                .child({
                                                    let app = cx.entity().downgrade();
                                                    let is_zh = self.language == Language::Chinese;
                                                    Button::new("worktree-apply-btn")
                                                        .ghost()
                                                        .small()
                                                        .h(px(20.))
                                                        .px(px(6.))
                                                        .tooltip(self.tr(
                                                            "合并 / 应用 Worktree 修改回原分支",
                                                            "Apply or Merge worktree changes to base branch",
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
                                                                .child(self.tr("应用 / 合并", "Merge ▾")),
                                                        )
                                                        .dropdown_menu_with_anchor(
                                                            Anchor::BottomLeft,
                                                            move |menu, _, _| {
                                                                let strategies = [
                                                                    (
                                                                        pi_agent_core::worktree::WorktreeMergeStrategy::ApplyPatch,
                                                                        if is_zh { "补丁应用 (保留工作区未提交)" } else { "Apply Patch" },
                                                                    ),
                                                                    (
                                                                        pi_agent_core::worktree::WorktreeMergeStrategy::SquashCommit,
                                                                        if is_zh { "Squash 合并为单次提交" } else { "Squash & Commit" },
                                                                    ),
                                                                    (
                                                                        pi_agent_core::worktree::WorktreeMergeStrategy::MergeCommit,
                                                                        if is_zh { "Merge Commit 保留分支历史" } else { "Merge Commit (--no-ff)" },
                                                                    ),
                                                                ];
                                                                let mut m = menu;
                                                                for (strategy, label) in strategies {
                                                                    let app = app.clone();
                                                                    m = m.item(PopupMenuItem::new(label).on_click(
                                                                        move |_, _, cx| {
                                                                            let _ = app.update(cx, |this, cx| {
                                                                                this.merge_active_worktree(strategy, cx);
                                                                            });
                                                                        },
                                                                    ));
                                                                }
                                                                m
                                                            },
                                                        )
                                                })
                                                .child(
                                                    Button::new("worktree-diff-btn")
                                                        .ghost()
                                                        .small()
                                                        .h(px(20.))
                                                        .px(px(6.))
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
                                                                .child(self.tr("差异", "Diff")),
                                                        )
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                if !this.review_visible {
                                                                    this.toggle_review(window, cx);
                                                                } else {
                                                                    this.refresh_review(cx);
                                                                }
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new("worktree-clean-btn")
                                                        .ghost()
                                                        .small()
                                                        .h(px(20.))
                                                        .px(px(6.))
                                                        .disabled(busy)
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
                                                                .child(self.tr("清理", "Clean")),
                                                        )
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.cleanup_active_worktree(cx);
                                                        })),
                                                ),
                                        )
                                    },
                                )
                                .when_some(
                                    self.session.remote_sandbox_id.clone(),
                                    |row, remote_id| {
                                        let short_id: String = remote_id.chars().take(10).collect();
                                        let tooltip = self
                                            .session
                                            .remote_sandbox_endpoint
                                            .clone()
                                            .unwrap_or_else(|| {
                                                self.preferences.remote_sandbox.endpoint_url.clone()
                                            });
                                        row.child(
                                            div()
                                                .id("header-remote-pill")
                                                .h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .px(px(8.))
                                                .py(px(2.))
                                                .rounded_full()
                                                .border_1()
                                                .border_color(rgba(c.card_border))
                                                .bg(rgba(c.card_user_bg))
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgb(c.accent_green))
                                                        .child(format!("Remote: {short_id} ({tooltip})")),
                                                ),
                                        )
                                    },
                                )
                                .when(
                                    self.session.remote_sandbox_id.is_none()
                                        && self.preferences.direct_remote.enabled
                                        && !self.preferences.direct_remote.target.trim().is_empty(),
                                    |row| {
                                        let label = format!(
                                            "{}: {}",
                                            self.preferences.direct_remote.mode.label(),
                                            self.preferences.direct_remote.target.trim()
                                        );
                                        row.child(
                                            div()
                                                .id("header-direct-remote-pill")
                                                .h_flex()
                                                .items_center()
                                                .px(px(8.))
                                                .py(px(2.))
                                                .rounded_full()
                                                .border_1()
                                                .border_color(rgba(c.card_border))
                                                .bg(rgba(c.card_user_bg))
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgb(c.accent_green))
                                                        .child(label),
                                                ),
                                        )
                                    },
                                )
                                .when(
                                    pi_agent_core::is_sandbox_degraded(self.effective_sandbox_config()),
                                    |row| {
                                        row.child(
                                            div()
                                                .px(px(8.))
                                                .py(px(2.))
                                                .rounded_full()
                                                .bg(rgba(c.destructive_surface))
                                                .text_size(px(11.))
                                                .text_color(rgb(c.workflow_error))
                                                .child(self.tr("沙箱已降级", "Sandbox Degraded")),
                                        )
                                    },
                                )
                                .when_some(
                                    self.update_info.as_ref().filter(|u| u.has_update).cloned(),
                                    |row, upd| {
                                        row.child(
                                            Button::new("header-update-pill")
                                                .ghost()
                                                .xsmall()
                                                .h(px(22.))
                                                .px(px(8.))
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgb(c.accent_green))
                                                        .child(format!("↑ {}", upd.latest_version)),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.show_settings = true;
                                                    this.settings_section = settings::Section::General;
                                                    cx.notify();
                                                })),
                                        )
                                    },
                                )
                                .child(
                                    Button::new("header-quick-ask-btn")
                                        .ghost()
                                        .xsmall()
                                        .h(px(22.))
                                        .px(px(8.))
                                        .tooltip("Quick Ask Launcher (⌘⇧Space)")
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .child("Quick Ask"),
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let app_weak = cx.entity().downgrade();
                                            let lang = this.language;
                                            crate::popout_window::open_quick_ask_window(app_weak, lang, cx);
                                        })),
                                )
                                .when(!self.project_overrides.pinned_files.is_empty(), |row| {
                                    let pin_n = self.project_overrides.pinned_files.len();
                                    row.child(
                                        Button::new("header-pinned-pill")
                                            .ghost()
                                            .xsmall()
                                            .h(px(22.))
                                            .px(px(8.))
                                            .tooltip(self.project_overrides.pinned_files.join(", "))
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(rgb(c.link))
                                                    .child(format!("Pin: {pin_n}")),
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.right_panel_tab = RightPanelTab::Files;
                                                if !this.review_visible {
                                                    this.toggle_review(window, cx);
                                                } else {
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                })
                                .when(!self.active_runs.is_empty(), |row| {
                                    let run_n = self.active_runs.len();
                                    let app_n = self
                                        .active_runs
                                        .values()
                                        .filter(|r| r.pending_approval.is_some())
                                        .count();
                                    row.child(
                                        Button::new("header-bg-activity-pill")
                                            .ghost()
                                            .xsmall()
                                            .h(px(22.))
                                            .px(px(8.))
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(if app_n > 0 {
                                                        rgb(c.workflow_active)
                                                    } else {
                                                        rgb(c.accent_green)
                                                    })
                                                    .child(if app_n > 0 {
                                                        format!("Run: {run_n} · Wait: {app_n}")
                                                    } else {
                                                        format!("Run: {run_n}")
                                                    }),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.sidebar_status_filter = if app_n > 0 {
                                                    SidebarStatusFilter::NeedsApproval
                                                } else {
                                                    SidebarStatusFilter::Running
                                                };
                                                cx.notify();
                                            })),
                                    )
                                })
                        },
                    ),
            )
            .child(icon_button(
                "header-help",
                self.tr("帮助", "Help"),
                Glyph::CircleQuestionMark,
            ))
            .when(!self.session.messages.is_empty(), |row| {
                row.child(
                    icon_button(
                        "find-in-thread-btn",
                        self.tr("在当前会话中查找 (⌘F)", "Find in thread"),
                        Glyph::Search,
                    )
                    .selected(self.thread_find_open)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_thread_find(window, cx);
                    })),
                )
                .child({
                    let is_split = self.split_session_id.is_some();
                    icon_button(
                        "split-pane-toggle",
                        self.tr("双线程分屏", "Toggle Split-Pane Thread"),
                        Glyph::PanelRightOpen,
                    )
                    .selected(is_split)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let target = this
                            .split_session_id
                            .clone()
                            .unwrap_or_else(|| this.session.id.clone());
                        this.toggle_split_pane_session(target, cx);
                    }))
                })
                .child(
                    Button::new("handoff-cli-thread")
                        .ghost()
                        .xsmall()
                        .tooltip(if self.cli_handoff_notice.is_empty() {
                            self.tr("复制 codex-cli resume 命令在终端继续", "Handoff & resume this session in codex-cli").to_string()
                        } else {
                            self.cli_handoff_notice.clone()
                        })
                        .child("CLI")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.handoff_session_to_cli_action(cx);
                        })),
                )
                .child(
                    icon_button(
                        "popout-thread",
                        self.tr("弹出实时独立窗口", "Pop out live conversation"),
                        Glyph::ExternalLink,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.popout_session_live(this.session.id.clone(), cx);
                    })),
                )
            })
            .child({
                let is_zh = self.language == Language::Chinese;
                let app = cx.entity().downgrade();
                Button::new("export-session-menu")
                    .ghost()
                    .small()
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(8.))
                    .tooltip(if self.export_notice.is_empty() {
                        self.tr("导出会话 / 分享 Gist", "Export Session / Share GitHub Gist")
                            .to_string()
                    } else {
                        self.export_notice.clone()
                    })
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(Icon::new(Glyph::Share2).size(px(14.)))
                            .when(!self.export_notice.is_empty(), |row| {
                                row.child(
                                    div()
                                        .w(px(6.))
                                        .h(px(6.))
                                        .rounded_full()
                                        .bg(rgb(c.accent_green)),
                                )
                            }),
                    )
                    .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                        let app_md = app.clone();
                        let app_js = app.clone();
                        let app_gist = app.clone();
                        let md_lbl = if is_zh { "导出 Markdown (.md)" } else { "Export Markdown (.md)" };
                        let js_lbl = if is_zh { "导出 JSON (.json)" } else { "Export JSON (.json)" };
                        let gist_lbl = if is_zh { "创建 GitHub Gist" } else { "Share as GitHub Gist" };
                        menu.item(PopupMenuItem::new(md_lbl).on_click(move |_, _, cx| {
                            let _ = app_md.update(cx, |this, cx| this.export_active_session_markdown(cx));
                        }))
                        .item(PopupMenuItem::new(js_lbl).on_click(move |_, _, cx| {
                            let _ = app_js.update(cx, |this, cx| this.export_active_session_json(cx));
                        }))
                        .item(PopupMenuItem::new(gist_lbl).on_click(move |_, _, cx| {
                            let _ = app_gist.update(cx, |this, cx| this.share_active_session_gist(cx));
                        }))
                    })
            })
            .child({
                let is_zh = self.language == Language::Chinese;
                let targets = crate::open_external::detect_available_targets();
                let app = cx.entity().downgrade();
                Button::new("open-external-menu")
                    .ghost()
                    .small()
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(8.))
                    .tooltip(self.tr("在外部 IDE / 访达中打开", "Open in IDE / Finder"))
                    .accessibility_label(self.tr("打开方式", "Open in"))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(Icon::new(Glyph::Folder).size(px(14.)))
                            .child(self.tr("打开", "Open"))
                            .child(Icon::new(Glyph::ChevronDown).size(px(12.))),
                    )
                    .dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, _, _| {
                        for target in &targets {
                            let target = *target;
                            let app = app.clone();
                            menu = menu.item(
                                PopupMenuItem::new(target.label(is_zh)).on_click(
                                    move |_, _, cx| {
                                        let _ = app.update(cx, |this, cx| {
                                            let path = this.active_workspace_dir();
                                            if let Err(err) =
                                                crate::open_external::open_workspace_in(
                                                    target, &path,
                                                )
                                            {
                                                this.run_error = Some(err.to_string());
                                                cx.notify();
                                            }
                                        });
                                    },
                                ),
                            );
                        }
                        menu
                    })
            })
            .child(
                icon_button(
                    "toggle-side-chat",
                    self.tr("临时侧边问答 (/side)", "Toggle Side-Chat (/side)"),
                    Glyph::MessageSquare,
                )
                .selected(self.side_chat_open)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_side_chat(window, cx))),
            )
            .child(
                icon_button(
                    "toggle-terminal",
                    self.tr("终端", "Toggle terminal"),
                    Glyph::Terminal,
                )
                .selected(self.terminal_visible)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_terminal(cx))),
            )
            .child(
                icon_button(
                    "toggle-review",
                    if self.workflow_pane_active() {
                        self.tr("收起工作流侧栏", "Close workflow side pane")
                    } else {
                        self.tr("变更审查", "Toggle side panel")
                    },
                    if self.review_visible || self.workflow_pane_active() {
                        Glyph::PanelRightClose
                    } else {
                        Glyph::PanelRightOpen
                    },
                )
                .selected(self.review_visible || self.workflow_pane_active())
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.workflow_pane_active() {
                        this.close_workflow_pane(window, cx);
                    } else {
                        this.toggle_review(window, cx);
                    }
                })),
            )
            .when(
                self.is_executing && compact_header_controls_fit(viewport_width),
                |row| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr("运行中", "Running")),
                    )
                },
            )
            .into_any_element()
    }
    fn side_chat_drawer(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        div()
            .w(px(340.))
            .flex_shrink_0()
            .h_full()
            .border_l_1()
            .border_color(rgba(c.card_border))
            .bg(rgb(c.card_bg))
            .v_flex()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgba(c.card_border))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(Icon::new(Glyph::MessageSquare).size(px(14.)).text_color(rgb(c.link)))
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_semibold()
                                    .child(self.tr("临时侧边问答 (Side-Chat)", "Ephemeral Side-Chat")),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(4.))
                            .child(
                                Button::new("side-chat-insert")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.side_chat_messages.is_empty())
                                    .child(self.tr("插入主会话", "Insert"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.insert_side_chat_into_main(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("side-chat-clear")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("清空", "Clear"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.clear_side_chat(cx);
                                    })),
                            )
                            .child(
                                icon_button("side-chat-close", self.tr("关闭", "Close"), Glyph::X)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_side_chat(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("side-chat-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .v_flex()
                    .p_3()
                    .gap_2()
                    .when(self.side_chat_messages.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.tr(
                                    "随时提问，不会污染当前主线程上下文或触发文件修改；可将回答一键插入主输入框。",
                                    "Ask quick questions without modifying your active thread context. Insert any useful answer back into main chat.",
                                )),
                        )
                    })
                    .children(self.side_chat_messages.iter().enumerate().map(|(idx, msg)| {
                        let is_user = msg.role == pi_agent_core::Role::User;
                        div()
                            .p_2()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(if is_user { rgba(c.card_user_bg) } else { rgb(c.root_bg) })
                            .v_flex()
                            .gap(px(3.))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .font_semibold()
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(if is_user { "You" } else { "Assistant" }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .line_height(px(18.))
                                    .text_color(rgb(c.text_primary))
                                    .child(gpui_kit::base::SelectableText::new(
                                        format!("side-msg-{idx}"),
                                        msg.content.clone(),
                                    )),
                            )
                    }))
                    .when_some(self.side_chat_error.clone(), |col, err| {
                        col.child(
                            div()
                                .p_2()
                                .rounded(px(6.))
                                .bg(rgba(c.destructive_surface))
                                .text_size(px(11.))
                                .text_color(rgb(c.workflow_error))
                                .child(err),
                        )
                    }),
            )
            .child(
                div()
                    .h_flex()
                    .gap(px(6.))
                    .p_2()
                    .border_t_1()
                    .border_color(rgba(c.card_border))
                    .child(div().flex_1().child(Input::new(&self.side_chat_input)))
                    .child(
                        Button::new("side-chat-send")
                            .primary()
                            .small()
                            .disabled(self.side_chat_busy)
                            .child(if self.side_chat_busy {
                                self.tr("思考中", "...")
                            } else {
                                self.tr("发送", "Ask")
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.send_side_chat_prompt(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn arm_greeting_refresh(&self, cx: &mut Context<Self>) {
        if self.greeting_refresh.borrow().is_some() {
            return;
        }
        let (hour, minute, second, millis) = local_clock();
        let delay =
            std::time::Duration::from_millis(next_greeting_delay_ms(hour, minute, second, millis));
        *self.greeting_refresh.borrow_mut() = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                *this.greeting_refresh.borrow_mut() = None;
                cx.notify();
            });
        }));
    }

    fn split_pane_thread(
        &self,
        _window: &mut Window,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(split_id) = self.split_session_id.clone() else {
            return div().into_any_element();
        };
        let split_session = self.session_ref(&split_id).cloned();
        let title = split_session
            .as_ref()
            .map(|s| s.title.clone())
            .unwrap_or_else(|| split_id.clone());
        let messages: Vec<Message> = split_session
            .map(|s| {
                s.messages
                    .into_iter()
                    .filter(|m| m.role != pi_agent_core::Role::System)
                    .collect()
            })
            .unwrap_or_default();
        let is_running = self.active_runs.contains_key(&split_id);
        let focus_id = split_id.clone();
        let close_id = split_id.clone();

        div()
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .bg(rgb(c.root_bg))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgba(c.card_border))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_medium()
                                    .truncate()
                                    .child(format!("{} · {title}", self.tr("分屏", "Split"))),
                            )
                            .when(is_running, |row| {
                                row.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(6.))
                                        .bg(rgba(c.card_user_bg))
                                        .text_size(px(11.))
                                        .text_color(rgb(c.link))
                                        .child(self.tr("运行中", "Running")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new("split-focus-main")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("切到主视图", "Focus Main"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_conversation(&focus_id, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("split-close-pane")
                                    .ghost()
                                    .xsmall()
                                    .child(Icon::new(Glyph::X).size(px(12.)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_split_pane_session(close_id.clone(), cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("split-pane-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.split_scroll)
                    .v_flex()
                    .p_3()
                    .gap_2()
                    .when(messages.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(self.ui_text(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.tr("该线程暂无消息", "No messages in this thread yet")),
                        )
                    })
                    .children(messages.into_iter().map(|m| {
                        let is_user = m.role == pi_agent_core::Role::User;
                        let role_label = if is_user {
                            "You"
                        } else if m.role == pi_agent_core::Role::Assistant {
                            "Assistant"
                        } else {
                            "Tool"
                        };
                        let preview = if m.content.trim().is_empty() {
                            m.tool_result
                                .as_ref()
                                .map(|r| r.output.clone())
                                .unwrap_or_default()
                        } else {
                            m.content.clone()
                        };
                        div()
                            .p(px(10.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(if is_user {
                                rgba(c.card_user_bg)
                            } else {
                                rgb(c.card_bg)
                            })
                            .v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_semibold()
                                    .text_color(if is_user {
                                        rgb(c.link)
                                    } else {
                                        rgba(c.foreground_subtle)
                                    })
                                    .child(role_label),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .line_height(px(20.))
                                    .text_color(rgb(c.text_primary))
                                    .child(preview),
                            )
                    })),
            )
            .child(
                div()
                    .p_3()
                    .border_t_1()
                    .border_color(rgba(c.card_border))
                    .h_flex()
                    .items_end()
                    .gap_2()
                    .child(
                        div().flex_1().child(
                            gpui_kit::component::input::Textarea::new(&self.split_composer_input)
                                .min_h(px(40.))
                                .max_h(px(96.))
                                .rounded(px(10.)),
                        ),
                    )
                    .child(
                        Button::new("split-send-btn")
                            .primary()
                            .small()
                            .disabled(is_running)
                            .child(self.tr("发送", "Send"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_split_pane_prompt(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn composer_content_width(&self, window: &Window) -> Pixels {
        chat_content_width(
            window.viewport_size().width,
            self.sidebar_visible,
            self.review_visible || self.workflow_pane_active(),
            crate::panels::review_uses_single_column(window.viewport_size().width),
        )
    }

    pub(crate) fn chat(&self, window: &mut Window, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let content_width = self.composer_content_width(window);

        if self.selected_nav == "history" {
            return div()
                .id("compact-history-list")
                .v_flex()
                .flex_1()
                .overflow_y_scroll()
                .p_4()
                .gap_2()
                .child(heading(self.t().conversation_history))
                .children(self.conversations.iter().map(|entry| {
                    let id = entry.id.clone();
                    action(
                        format!("compact-task-{}", id),
                        entry.title.clone(),
                        Glyph::MessageSquare,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_conversation(&id, window, cx)
                    }))
                }))
                .into_any_element();
        }
        let empty = !self
            .session
            .messages
            .iter()
            .any(|message| message.role != pi_agent_core::Role::System);
        if empty && self.run_error.is_none() && !self.is_executing {
            self.arm_greeting_refresh(cx);
            let (hour, _, _, _) = local_clock();
            let (greeting_zh, greeting_en) = empty_greeting(hour);
            let greeting: SharedString = self.tr(greeting_zh, greeting_en).into();
            let mut font = window.text_style().font();
            font.weight = gpui::FontWeight::MEDIUM;
            let run = gpui::TextRun {
                len: greeting.len(),
                font,
                color: rgb(c.text_primary).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let natural_width = window
                .text_system()
                .shape_line(greeting.clone(), px(30.), &[run], None)
                .width;
            let available_width = (draft_greeting_width(content_width) - px(32.)).max(px(0.));
            let greeting_size =
                resolve_greeting_font_size(available_width / px(1.), natural_width / px(1.));
            let logo_width = (window.viewport_size().width * 0.72).min(px(400.));
            let logo_height = logo_width * 0.8;
            let dark = Theme::global(cx).is_dark();
            let draft_scroll = window
                .use_keyed_state("empty-conversation-scroll", cx, |_, _| ScrollHandle::new())
                .read(cx)
                .clone();
            return div()
                .id("empty-conversation")
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&draft_scroll)
                .children(self.goal_banner(c, cx))
                .child(
                    div()
                        .v_flex()
                        .min_h_full()
                        .items_center()
                        // Pi Desktop's draft timeline uses a viewport-based leading spacer,
                        // then lets the trailing space absorb the remaining height.
                        .child(
                            div()
                                .w_full()
                                .min_h(px(52.))
                                .flex_basis(window.viewport_size().height * 0.29),
                        )
                        .child(
                            draft_greeting_frame(content_width, window.viewport_size().width)
                                .child(
                                    div()
                                        .absolute()
                                        .top(relative(0.5))
                                        .left(relative(0.5))
                                        .w(logo_width)
                                        .h(logo_height)
                                        .ml(logo_width * -0.5)
                                        .mt(logo_height * -0.5 - px(40.))
                                        .child(
                                            gpui::img(empty_logo_image(
                                                dark,
                                                c.foreground_subtlest,
                                            ))
                                            .w(logo_width)
                                            .h(logo_height),
                                        ),
                                )
                                .child(draft_greeting_text(greeting_size, c).child(greeting)),
                        )
                        .child(
                            draft_bottom_dock()
                                .children(self.pending_recovery_banner(content_width, c, cx))
                                .children(self.powershell_upgrade_notice(
                                    content_width,
                                    true,
                                    c,
                                    cx,
                                ))
                                .children(self.draft_onboard_banner(content_width, c, cx))
                                .child(self.queue_view(content_width, c, cx))
                                .child(
                                    self.composer_view
                                        .clone()
                                        .map(|v| v.into_any_element())
                                        .unwrap_or_else(|| {
                                            self.composer(content_width, c, window, cx)
                                        }),
                                )
                                .children(self.draft_suggested_prompts(
                                    content_width,
                                    c,
                                    &draft_scroll,
                                    window,
                                    cx,
                                )),
                        )
                        .child(div().w_full().min_h(px(16.)).flex_1()),
                )
                .into_any_element();
        }
        if self.scroll_pinned {
            self.transcript_list.set_follow_mode(gpui::FollowMode::Tail);
            self.transcript_list.scroll_to_end();
        }
        let find_matches: std::sync::Arc<Vec<String>> = if self.thread_find_open {
            let query = self.thread_find_input.read(cx).value().to_string();
            let msg_count = self.session.messages.len();
            let last_msg_len = self
                .session
                .messages
                .last()
                .map(|m| {
                    m.content.len()
                        + m.reasoning.as_ref().map_or(0, String::len)
                        + m.tool_result.as_ref().map_or(0, |r| r.output.len())
                })
                .unwrap_or(0);
            let mut cache = self.thread_find_cache.borrow_mut();
            if let Some((cq, csid, cmc, cml, cached)) = cache.as_ref() {
                if cq == &query
                    && csid == &self.session.id
                    && *cmc == msg_count
                    && *cml == last_msg_len
                {
                    cached.clone()
                } else {
                    let computed =
                        std::sync::Arc::new(self.thread_find_matching_ids_for_active(cx));
                    *cache = Some((
                        query,
                        self.session.id.clone(),
                        msg_count,
                        last_msg_len,
                        computed.clone(),
                    ));
                    computed
                }
            } else {
                let computed = std::sync::Arc::new(self.thread_find_matching_ids_for_active(cx));
                *cache = Some((
                    query,
                    self.session.id.clone(),
                    msg_count,
                    last_msg_len,
                    computed.clone(),
                ));
                computed
            }
        } else {
            std::sync::Arc::new(Vec::new())
        };
        let active_find_id = find_matches
            .get(self.thread_find_cursor.min(find_matches.len().saturating_sub(1)))
            .cloned();
        let find_counter = if find_matches.is_empty() {
            "0/0".to_string()
        } else {
            let idx = self
                .thread_find_cursor
                .min(find_matches.len().saturating_sub(1))
                + 1;
            format!("{idx}/{}", find_matches.len())
        };
        div()
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .children(self.goal_banner(c, cx))
            .when_some(self.active_arena.clone(), |col, arena| {
                col.child(
                    div()
                        .w_full()
                        .px_3()
                        .py_2()
                        .border_b_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgba(c.card_user_bg))
                        .v_flex()
                        .gap_2()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(self.ui_text(12.))
                                        .font_semibold()
                                        .text_color(rgb(c.text_primary))
                                        .child(format!(
                                            "{} ({} parallel worktrees)",
                                            self.tr("Best-of-N 并行竞技场", "Best-of-N Parallel Arena"),
                                            arena.candidates.len()
                                        )),
                                )
                                .child(
                                    Button::new("arena-dismiss-btn")
                                        .ghost()
                                        .xsmall()
                                        .child("×")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.dismiss_active_arena(cx);
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap_2()
                                .children(arena.candidates.into_iter().map(|cand| {
                                    let view_id = cand.session_id.clone();
                                    let pick_id = cand.session_id.clone();
                                    let done = cand.status == "completed";
                                    div()
                                        .flex_1()
                                        .min_w(px(190.))
                                        .p_2()
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgba(c.card_border))
                                        .bg(rgb(c.card_bg))
                                        .v_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .font_semibold()
                                                        .child(cand.label.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.))
                                                        .text_color(if done {
                                                            rgb(c.accent_green)
                                                        } else {
                                                            rgb(c.link)
                                                        })
                                                        .child(cand.status.clone()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .truncate()
                                                .child(format!(
                                                    "{} · {} tok · {}s",
                                                    cand.model_id, cand.tokens, cand.elapsed_secs
                                                )),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .gap_1()
                                                .child(
                                                    Button::new(format!("arena-view-{}", cand.session_id))
                                                        .ghost()
                                                        .xsmall()
                                                        .child(self.tr("查看", "View"))
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            this.activate_conversation(&view_id, window, cx);
                                                        })),
                                                )
                                                .child(
                                                    Button::new(format!("arena-pick-{}", cand.session_id))
                                                        .primary()
                                                        .xsmall()
                                                        .disabled(!done)
                                                        .child(self.tr("采纳胜出", "Pick Winner"))
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            this.select_arena_winner_action(
                                                                pick_id.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        )
                                })),
                        ),
                )
            })
            .when(self.thread_find_open, |col| {
                col.child(
                    div()
                        .w_full()
                        .px_3()
                        .py_1()
                        .border_b_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.card_bg))
                        .h_flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .max_w(px(340.))
                                .child(Input::new(&self.thread_find_input).h(px(28.))),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(find_counter),
                        )
                        .child(
                            icon_button(
                                "find-prev-btn",
                                self.tr("上一处", "Previous match"),
                                Glyph::ChevronUp,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.thread_find_step(-1, cx);
                            })),
                        )
                        .child(
                            icon_button(
                                "find-next-btn",
                                self.tr("下一处", "Next match"),
                                Glyph::ChevronDown,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.thread_find_step(1, cx);
                            })),
                        )
                        .child(
                            icon_button(
                                "find-close-btn",
                                self.tr("关闭查找", "Close find"),
                                Glyph::X,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_thread_find(cx);
                            })),
                        ),
                )
            })
            .child({
                let cached_window = self.get_or_build_transcript_window();
                let total_visible = cached_window.total_visible;
                let window_start = cached_window.window_start;
                let window_end = cached_window.window_end;
                let window_len = window_end.saturating_sub(window_start);
                let find_match_set: std::sync::Arc<std::collections::HashSet<String>> =
                    std::sync::Arc::new(find_matches.iter().cloned().collect());
                let show_top_banner = window_start > 0
                    || self.transcript_visible_limit > DEFAULT_TRANSCRIPT_VISIBLE_LIMIT
                    || self.transcript_window_anchor.is_some();
                let show_bottom_banner = window_end < total_visible;
                let show_collapse = self.transcript_visible_limit > DEFAULT_TRANSCRIPT_VISIBLE_LIMIT
                    || self.transcript_window_anchor.is_some();
                let total_rows =
                    window_len + usize::from(show_top_banner) + usize::from(show_bottom_banner);
                let session_hash = {
                    use std::hash::{Hash, Hasher};
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    self.session.id.hash(&mut hasher);
                    hasher.finish()
                };
                let (prev_sid_hash, prev_ws, _prev_we, prev_rows) = self.transcript_list_sync.get();
                if prev_sid_hash != session_hash || prev_ws != window_start {
                    self.transcript_list.reset(total_rows);
                    if self.scroll_pinned {
                        self.transcript_list.set_follow_mode(gpui::FollowMode::Tail);
                        self.transcript_list.scroll_to_end();
                    }
                } else if prev_rows != total_rows {
                    if total_rows > prev_rows {
                        self.transcript_list
                            .splice(prev_rows..prev_rows, total_rows - prev_rows);
                    } else {
                        self.transcript_list.reset(total_rows);
                    }
                    if self.scroll_pinned {
                        self.transcript_list.set_follow_mode(gpui::FollowMode::Tail);
                        self.transcript_list.scroll_to_end();
                    }
                }
                self.transcript_list_sync
                    .set((session_hash, window_start, window_end, total_rows));

                let earlier_label: SharedString = match self.language {
                    Language::Chinese => format!("加载更早消息（还有 {window_start} 条）").into(),
                    Language::English => {
                        format!("Load earlier messages ({window_start} earlier)").into()
                    }
                };
                let collapse_label: SharedString =
                    self.tr("收起至最新 120 条", "Collapse to latest 120").into();
                let jump_label: SharedString = match self.language {
                    Language::Chinese => {
                        let later = total_visible.saturating_sub(window_end);
                        format!("跳回最新消息（下方还有 {later} 条）").into()
                    }
                    Language::English => {
                        let later = total_visible.saturating_sub(window_end);
                        format!("Jump to latest ({later} newer)").into()
                    }
                };
                let app_entity = cx.entity();
                let colors_copy = *c;
                let active_find_clone = active_find_id.clone();
                let top_offset = usize::from(show_top_banner);
                let cw_for_list = cached_window.clone();
                let list_el = gpui::list(self.transcript_list.clone(), move |ix, window, cx| {
                    let app_row = app_entity.clone();
                    if show_top_banner && ix == 0 {
                        let app_earlier = app_row.clone();
                        let app_collapse = app_row.clone();
                        return div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .w_full()
                                    .max_w(conversation_composer_width(content_width))
                                    .px(transcript_turn_padding(content_width))
                                    .pt(px(12.))
                                    .h_flex()
                                    .justify_center()
                                    .gap(px(8.))
                                    .when(window_start > 0, |row| {
                                        let lbl = earlier_label.clone();
                                        row.child(
                                            Button::new("transcript-load-earlier")
                                                .outline()
                                                .small()
                                                .rounded_full()
                                                .child(lbl)
                                                .on_click(move |_, _, cx| {
                                                    let _ = app_earlier.update(cx, |this, cx| {
                                                        this.transcript_visible_limit = this
                                                            .transcript_visible_limit
                                                            .saturating_add(TRANSCRIPT_PAGE_STEP);
                                                        this.notify_transcript(cx);
                                                    });
                                                }),
                                        )
                                    })
                                    .when(show_collapse, |row| {
                                        let lbl = collapse_label.clone();
                                        row.child(
                                            Button::new("transcript-collapse-latest")
                                                .ghost()
                                                .small()
                                                .rounded_full()
                                                .child(lbl)
                                                .on_click(move |_, _, cx| {
                                                    let _ = app_collapse.update(cx, |this, cx| {
                                                        this.transcript_visible_limit =
                                                            DEFAULT_TRANSCRIPT_VISIBLE_LIMIT;
                                                        this.transcript_window_anchor = None;
                                                        this.scroll_pinned = true;
                                                        this.transcript_list
                                                            .set_follow_mode(gpui::FollowMode::Tail);
                                                        this.transcript_list.scroll_to_end();
                                                        this.notify_transcript(cx);
                                                    });
                                                }),
                                        )
                                    }),
                            )
                            .into_any_element();
                    }
                    let msg_index = ix - top_offset;
                    if show_bottom_banner && msg_index >= window_len {
                        let app_jump = app_row.clone();
                        let lbl = jump_label.clone();
                        return div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .w_full()
                                    .max_w(conversation_composer_width(content_width))
                                    .px(transcript_turn_padding(content_width))
                                    .pt(px(12.))
                                    .h_flex()
                                    .justify_center()
                                    .child(
                                        Button::new("transcript-jump-latest")
                                            .outline()
                                            .small()
                                            .rounded_full()
                                            .child(lbl)
                                            .on_click(move |_, _, cx| {
                                                let _ = app_jump.update(cx, |this, cx| {
                                                    this.transcript_window_anchor = None;
                                                    this.transcript_visible_limit =
                                                        DEFAULT_TRANSCRIPT_VISIBLE_LIMIT;
                                                    this.scroll_pinned = true;
                                                    this.transcript_list
                                                        .set_follow_mode(gpui::FollowMode::Tail);
                                                    this.transcript_list.scroll_to_end();
                                                    this.notify_transcript(cx);
                                                });
                                            }),
                                    ),
                            )
                            .into_any_element();
                    }
                    let global_index = window_start + msg_index;
                    let cw = &cw_for_list;
                    let fms = &find_match_set;
                    let af = active_find_clone.as_deref();
                    app_entity.update(cx, |this, cx| {
                        let Some(&raw_idx) = cw.visible_msg_indices.get(global_index) else {
                            return div().into_any_element();
                        };
                        let Some(message) = this.session.messages.get(raw_idx) else {
                            return div().into_any_element();
                        };
                        let continues_work = cw.continues_work.get(msg_index).copied().unwrap_or(false);
                        let is_find_hit = fms.contains(message.id.as_str());
                        let is_find_active = af == Some(message.id.as_str());
                        let mut row = div()
                            .w_full()
                            .max_w(conversation_composer_width(content_width))
                            .min_w_0()
                            .px(transcript_turn_padding(content_width))
                            .v_flex()
                            .items_stretch()
                            .gap(px(20.))
                            .pt(transcript_row_top(
                                global_index,
                                message.role == pi_agent_core::Role::User,
                                continues_work,
                            ))
                            .when(is_find_hit && !is_find_active, |el| {
                                el.rounded(px(10.))
                                    .border_1()
                                    .border_color(rgba(colors_copy.card_border))
                            })
                            .when(is_find_active, |el| {
                                el.rounded(px(10.))
                                    .border_1()
                                    .border_color(rgb(colors_copy.link))
                                    .bg(rgba(colors_copy.selected))
                            })
                            .child(this.message(
                                message,
                                &cw.render_index,
                                content_width,
                                &colors_copy,
                                window,
                                cx,
                            ));
                        if let Some(state) = this.task_states.get(&this.session.id) {
                            for workflow in state
                                .workflows
                                .iter()
                                .filter(|w| w.parent_message_id == message.id)
                            {
                                row = row.child(this.workflow_card(workflow, &colors_copy, cx));
                            }
                        }
                        let summary_key = msg_index + (window_start - cw.summary_start);
                        if let Some(summary) = cw.file_summaries.get(&summary_key) {
                            row = row.child(this.file_summary_panel(
                                &summary.turn_id,
                                &summary.changes,
                                &colors_copy,
                                window,
                                cx,
                            ));
                        }
                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .child(row)
                            .into_any_element()
                    })
                })
                .flex_1()
                .min_h_0()
                .size_full()
                .pb(px(20.));

                div()
                    .id("transcript")
                    .track_focus(&self.transcript_focus)
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .v_flex()
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                        let modifiers = event.keystroke.modifiers;
                        if !this.transcript_focus.is_focused(window)
                            || modifiers.control
                            || modifiers.platform
                            || modifiers.alt
                        {
                            return;
                        }
                        let page = window.viewport_size().height * 0.75;
                        match (event.keystroke.key.as_str(), modifiers.shift) {
                            ("home", false) => {
                                this.scroll_pinned = false;
                                this.transcript_list.scroll_to(gpui::ListOffset {
                                    item_ix: 0,
                                    offset_in_item: px(0.),
                                });
                            }
                            ("end", false) => {
                                this.scroll_pinned = true;
                                this.transcript_list
                                    .set_follow_mode(gpui::FollowMode::Tail);
                                this.transcript_list.scroll_to_end();
                            }
                            ("pageup", false) | ("space", true) => {
                                this.scroll_pinned = false;
                                this.transcript_list.scroll_by(-page);
                            }
                            ("pagedown", false) | ("space", false) => {
                                this.scroll_pinned = false;
                                this.transcript_list.scroll_by(page);
                            }
                            ("up", false) => {
                                this.scroll_pinned = false;
                                this.transcript_list.scroll_by(px(-40.));
                            }
                            ("down", false) => {
                                this.scroll_pinned = false;
                                this.transcript_list.scroll_by(px(40.));
                            }
                            _ => return,
                        }
                        cx.stop_propagation();
                        this.notify_transcript(cx);
                    }))
                    .child(list_el)
            })
            .children(self.pending_recovery_banner(content_width, c, cx))
            .children(self.powershell_upgrade_notice(content_width, false, c, cx))
            .children(self.codex_import_notice(content_width, false, c, cx))
            .child(self.queue_view(content_width, c, cx))
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(
                        self.composer_view
                            .clone()
                            .map(|v| v.into_any_element())
                            .unwrap_or_else(|| self.composer(content_width, c, window, cx)),
                    )
                    .when(
                        !self.scroll_pinned
                            && !self.transcript_list.is_following_tail()
                            && !self.session.messages.is_empty(),
                        |dock| {
                            dock.child(
                                Button::new("transcript-bottom")
                                    .outline()
                                    .absolute()
                                    .top(px(-40.))
                                    .left(relative(0.5))
                                    .ml(px(-16.))
                                    .w(px(32.))
                                    .h(px(32.))
                                    .rounded_full()
                                    .shadow_sm()
                                    .bg(rgb(c.card_bg))
                                    .accessibility_label(self.tr("回到底部", "Scroll to bottom"))
                                    .tooltip(self.tr("回到底部", "Scroll to bottom"))
                                    .child(Icon::new(Glyph::ArrowDown).size(px(16.)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.scroll_pinned = true;
                                        this.transcript_list
                                            .set_follow_mode(gpui::FollowMode::Tail);
                                        this.transcript_list.scroll_to_end();
                                        cx.notify();
                                    })),
                            )
                        },
                    ),
            )
            .into_any_element()
    }
    fn present_summary(
        &self,
        copy: ToolSummaryCopy,
        chevron_open: Option<bool>,
        emphasis: KindEmphasis,
    ) -> (ToolSummary, String) {
        let kind = match copy.kind {
            ToolKindLabel::Localized(zh, en) => self.tr(zh, en).to_string(),
            ToolKindLabel::Raw(name) => name,
        };
        let status = copy
            .status
            .map(|(zh, en)| self.tr(zh, en).to_string())
            .unwrap_or_default();
        let label = summary_label(&kind, &copy.detail, &status);
        let summary = ToolSummary {
            icon: copy.icon,
            kind: kind.into(),
            detail: copy.detail.into(),
            status: status.into(),
            text_size: self.ui_text(14.),
            chevron_open,
            chevron_opacity: if chevron_open.is_some() { 1. } else { 0. },
            chevron_radians: if chevron_open == Some(true) {
                std::f32::consts::FRAC_PI_2
            } else {
                0.
            },
            chevron_group: None,
            emphasis,
        };
        (summary, label)
    }
    fn track_message_hover(
        &self,
        id: String,
        row: Div,
        _cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let group_name = SharedString::from(format!("message-hover-{id}"));
        row.id(group_name.clone()).group(group_name)
    }

    fn arm_copy_reset(&self, id: String, cx: &mut Context<Self>) {
        *self.copy_reset.borrow_mut() = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1200))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.copied_message.as_deref() == Some(id.as_str()) {
                    this.copied_message = None;
                    this.notify_transcript(cx);
                }
            });
        }));
    }

    fn arm_reasoning_roll_wake(&self, deadline: std::time::Instant, cx: &mut Context<Self>) {
        if self
            .reasoning_roll_wake
            .borrow()
            .is_some_and(|current| current <= deadline)
        {
            return;
        }
        *self.reasoning_roll_wake.borrow_mut() = Some(deadline);
        let delay = deadline.saturating_duration_since(std::time::Instant::now());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                let now = std::time::Instant::now();
                let next = {
                    let mut rolls = this.reasoning_summary_rolls.borrow_mut();
                    let mut next: Option<std::time::Instant> = None;
                    for state in rolls.values_mut() {
                        settle_reasoning_roll(state, now);
                        if let Some(until) = state.hold_until.filter(|until| *until > now) {
                            next = Some(match next {
                                Some(current) => current.min(until),
                                None => until,
                            });
                        }
                    }
                    next
                };
                {
                    let mut armed = this.reasoning_roll_wake.borrow_mut();
                    if *armed == Some(deadline) {
                        *armed = None;
                    }
                }
                if let Some(until) = next {
                    this.arm_reasoning_roll_wake(until, cx);
                }
                this.notify_transcript(cx);
            });
        })
        .detach();
    }

    fn message_action_focus(&self, message_id: &str, cx: &mut Context<Self>) -> FocusHandle {
        self.message_action_focus
            .borrow_mut()
            .entry(message_id.to_owned())
            .or_insert_with(|| cx.focus_handle().tab_stop(false))
            .clone()
    }

    #[cfg(feature = "nsh-ui")]
    fn render_nsh_ui_tool_card(
        &self,
        message_id: &str,
        ui: &pi_agent_core::tools::nsh_ui::NshUiToolOutput,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui_id = ui.id.clone();
        let ui_title = ui.title.clone();
        let ui_tsx = ui.tsx.clone();
        let ui_compiled = ui.compiled_js.clone();
        let copy_tsx = ui_tsx.clone();
        let copy_label = self.tr("复制 TSX", "Copy TSX").to_string();
        let sidebar_label = self.tr("侧栏预览", "Sidebar").to_string();

        let header = div()
            .w_full()
            .h_flex()
            .items_center()
            .justify_between()
            .px_3()
            .py_2()
            .bg(rgba(c.card_user_bg))
            .border_b_1()
            .border_color(rgba(c.card_border))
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
                            .bg(rgba(c.hover))
                            .text_size(px(10.))
                            .font_semibold()
                            .text_color(rgb(c.link))
                            .child("NSH"),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(13.))
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(ui_title.clone()),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(11.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(format!(
                                "{} nodes · {:.0}ms",
                                ui.node_count, ui.compile_ms
                            )),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new(format!("nsh-copy-{message_id}"))
                            .accessibility_label(copy_label.clone())
                            .h(px(24.))
                            .rounded(px(6.))
                            .px_2()
                            .ghost()
                            .child(div().text_size(px(11.)).child(copy_label))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    copy_tsx.clone(),
                                ));
                                this.status_message =
                                    this.tr("已复制 NSH TSX 源码", "Copied NSH TSX source").into();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(format!("nsh-sidebar-{message_id}"))
                            .accessibility_label(sidebar_label.clone())
                            .h(px(24.))
                            .rounded(px(6.))
                            .px_2()
                            .secondary()
                            .child(div().text_size(px(11.)).child(sidebar_label))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.nsh_surfaces
                                    .borrow_mut()
                                    .remember_sidebar_bundle(&ui_id, &ui_compiled);
                                this.artifact_pane = Some(crate::ArtifactPaneState {
                                    id: ui_id.clone(),
                                    title: ui_title.clone(),
                                    kind: "nsh_ui".to_string(),
                                    content: ui_tsx.clone(),
                                });
                                this.artifact_visible = true;
                                this.artifact_view_mode = crate::ArtifactViewMode::Preview;
                                cx.notify();
                            })),
                    ),
            );

        let body: AnyElement = if ui.placement == "sidebar" {
            div()
                .w_full()
                .p_3()
                .text_size(self.ui_text(12.))
                .text_color(rgba(c.foreground_subtle))
                .child(self.tr(
                    "交互界面已在右侧栏打开，可点击右上角「侧栏预览」重新唤起。",
                    "Interactive NSH panel opened in the right sidebar. Click Sidebar above to reopen.",
                ))
                .into_any_element()
        } else {
            let surface_key = format!("inline:{message_id}:{}", ui.id);
            let nsh_view = self.nsh_surfaces.borrow_mut().get_or_create(
                &surface_key,
                &ui.compiled_js,
                window,
                cx,
            );
            div()
                .w_full()
                .h(px(ui.height_px as f32))
                .overflow_hidden()
                .child(nsh_view)
                .into_any_element()
        };

        div()
            .mt(px(6.))
            .mb(px(4.))
            .w_full()
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(c.card_border))
            .bg(rgb(c.panel_bg))
            .overflow_hidden()
            .v_flex()
            .child(header)
            .child(body)
            .into_any_element()
    }

    fn render_assistant_content(
        &self,
        message_id: &str,
        text: &str,
        c: &ThemeColors,
        fade: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let segments = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            text.hash(&mut hasher);
            self.workspace_dir.hash(&mut hasher);
            let key = (message_id.to_string(), text.len(), hasher.finish());
            if let Some(cached) = self.assistant_segment_cache.borrow().get(&key).cloned() {
                cached
            } else {
                let parsed = std::sync::Arc::new(
                    crate::generative_ui::parse_message_segments_with_workspace(
                        text,
                        &self.workspace_dir,
                    ),
                );
                let mut cache = self.assistant_segment_cache.borrow_mut();
                if cache.len() >= 256 {
                    cache.clear();
                }
                cache.insert(key, parsed.clone());
                parsed
            }
        };
        let font_size = f32::from(self.preferences.ui_font_size_px);
        let is_dark = Theme::global(cx).is_dark();
        let mut elements = Vec::new();

        for (idx, segment) in segments.iter().enumerate() {
            match segment {
                crate::generative_ui::ContentSegment::Markdown(md) => {
                    if !md.is_empty() {
                        elements.push(
                            assistant_markdown(
                                font_size,
                                format!("assistant-{message_id}-{idx}"),
                                md.clone(),
                                c,
                                fade && idx == 0,
                                cx,
                            )
                            .into_any_element(),
                        );
                    }
                }
                crate::generative_ui::ContentSegment::GenerativeUi(node) => {
                    elements.push(
                        div()
                            .my_2()
                            .child(crate::generative_ui::render_ui_node(
                                node.as_ref(),
                                c,
                                font_size,
                                is_dark,
                                |action, app: &mut PiDesktopApp, window, cx| {
                                    app.handle_generative_ui_action(action, window, cx);
                                },
                                cx,
                            ))
                            .into_any_element(),
                    );
                }
            }
        }

        elements
    }

    fn message_actions(
        &self,
        message_id: &str,
        text: String,
        time_label: Option<String>,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let focus = self.message_action_focus(message_id, cx);
        let copied = self.copied_message.as_deref() == Some(message_id);
        let is_pinned = self
            .session
            .messages
            .iter()
            .any(|m| m.id == message_id && m.pinned);
        let focused = focus.contains_focused(window, cx);
        let always_visible = focused || copied || is_pinned;
        let copy_label = if copied {
            self.tr("已复制", "Copied")
        } else {
            self.tr("复制", "Copy")
        };
        let id = message_id.to_string();
        let copy_id = id.clone();
        let is_assistant = time_label.is_some();
        let feedback = self.message_feedback.get(message_id).copied();
        let like_active = feedback == Some(MessageFeedback::Like);
        let dislike_active = feedback == Some(MessageFeedback::Dislike);
        let like_id = id.clone();
        let dislike_id = id.clone();
        let edit_text = text.clone();
        let like_label = self.tr("赞同", "Helpful");
        let dislike_label = self.tr("不满意", "Unhelpful");
        let edit_label = self.tr("编辑", "Edit");
        let mut row = div()
            .track_focus(&focus)
            .tab_stop(false)
            .mt(px(4.))
            .h_flex()
            .items_center()
            .gap(px(4.))
            .opacity(if always_visible { 1. } else { 0. })
            .when(!always_visible, |row| {
                row.group_hover(
                    SharedString::from(format!("message-hover-{message_id}")),
                    |s| s.opacity(1.),
                )
            })
            .child(
                Button::new(format!("copy-{message_id}"))
                    .ghost()
                    .w(px(24.))
                    .h(px(24.))
                    .p_0()
                    .rounded(px(6.))
                    .tooltip(copy_label)
                    .accessibility_label(copy_label)
                    .child(
                        Icon::new(if copied { Glyph::Check } else { Glyph::Copy })
                            .size(px(14.))
                            .text_color(if copied {
                                rgb(c.accent_green)
                            } else {
                                rgb(c.text_primary)
                            }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
                        this.copied_message = Some(copy_id.clone());
                        this.arm_copy_reset(copy_id.clone(), cx);
                        this.notify_transcript(cx);
                    })),
            );

        if is_assistant {
            row = row
                .child(
                    Button::new(format!("like-{message_id}"))
                        .ghost()
                        .w(px(24.))
                        .h(px(24.))
                        .p_0()
                        .rounded(px(6.))
                        .tooltip(like_label)
                        .accessibility_label(like_label)
                        .child(Icon::new(Glyph::ThumbsUp).size(px(14.)).text_color(
                            if like_active {
                                rgb(c.accent_green)
                            } else {
                                rgba(c.foreground_subtle)
                            },
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match this.message_feedback.get(&like_id) {
                                Some(MessageFeedback::Like) => {
                                    this.message_feedback.remove(&like_id);
                                }
                                _ => {
                                    this.message_feedback
                                        .insert(like_id.clone(), MessageFeedback::Like);
                                }
                            }
                            this.notify_transcript(cx);
                        })),
                )
                .child(
                    Button::new(format!("dislike-{message_id}"))
                        .ghost()
                        .w(px(24.))
                        .h(px(24.))
                        .p_0()
                        .rounded(px(6.))
                        .tooltip(dislike_label)
                        .accessibility_label(dislike_label)
                        .child(Icon::new(Glyph::ThumbsDown).size(px(14.)).text_color(
                            if dislike_active {
                                rgb(c.workflow_active)
                            } else {
                                rgba(c.foreground_subtle)
                            },
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match this.message_feedback.get(&dislike_id) {
                                Some(MessageFeedback::Dislike) => {
                                    this.message_feedback.remove(&dislike_id);
                                }
                                _ => {
                                    this.message_feedback
                                        .insert(dislike_id.clone(), MessageFeedback::Dislike);
                                }
                            }
                            this.notify_transcript(cx);
                        })),
                );
            if let Some(label) = time_label {
                row = row.child(
                    div()
                        .text_size(self.ui_text(12.))
                        .text_color(rgba(c.foreground_subtlest))
                        .child(label),
                );
            }
            let regen_id = id.clone();
            row = row.child(
                Button::new(format!("regen-{message_id}"))
                    .ghost()
                    .w(px(24.))
                    .h(px(24.))
                    .p_0()
                    .rounded(px(6.))
                    .disabled(self.is_executing)
                    .tooltip(self.tr("重新生成此回复", "Regenerate response"))
                    .child(
                        Icon::new(Glyph::RefreshCw)
                            .size(px(13.))
                            .text_color(rgba(c.foreground_subtle)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.regenerate_assistant_message(&regen_id, cx);
                    })),
            );
        } else {
            let edit_msg_id = id.clone();
            let fork_msg_id = id.clone();
            let rewind_msg_id = id.clone();
            let can_rewind = self
                .task_states
                .get(&self.session.id)
                .is_some_and(|s| s.can_rewind_turn(message_id));
            let busy = self.is_executing;
            let _ = edit_text;
            row = row
                .child(
                    Button::new(format!("edit-{message_id}"))
                        .ghost()
                        .w(px(24.))
                        .h(px(24.))
                        .p_0()
                        .rounded(px(6.))
                        .disabled(busy)
                        .tooltip(self.tr("编辑并从此处重发", "Edit & resend from here"))
                        .accessibility_label(edit_label)
                        .child(
                            Icon::new(Glyph::Pencil)
                                .size(px(14.))
                                .text_color(rgba(c.foreground_subtle)),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_edit_user_message(&edit_msg_id, window, cx);
                        })),
                )
                .child(
                    Button::new(format!("fork-msg-{message_id}"))
                        .ghost()
                        .w(px(24.))
                        .h(px(24.))
                        .p_0()
                        .rounded(px(6.))
                        .disabled(busy)
                        .tooltip(self.tr("从此节点分叉新线程", "Fork thread from here"))
                        .child(
                            Icon::new(Glyph::Blocks)
                                .size(px(13.))
                                .text_color(rgba(c.foreground_subtle)),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.fork_from_message(&fork_msg_id, window, cx);
                        })),
                )
                .when(can_rewind, |r| {
                    r.child(
                        Button::new(format!("rewind-msg-{message_id}"))
                            .ghost()
                            .w(px(24.))
                            .h(px(24.))
                            .p_0()
                            .rounded(px(6.))
                            .disabled(busy)
                            .tooltip(self.tr("撤销本轮文件修改", "Rewind files from this turn"))
                            .child(
                                Icon::new(Glyph::RefreshCw)
                                    .size(px(13.))
                                    .text_color(rgba(c.foreground_subtle)),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.rewind_turn_files(&rewind_msg_id, cx);
                            })),
                    )
                });
        }

        row = row
            .when(is_pinned, |r| {
                r.child(
                    div()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(px(5.))
                        .bg(rgba(c.card_user_bg))
                        .text_size(px(10.))
                        .text_color(rgb(c.link))
                        .child(self.tr("📌 已固定", "📌 Pinned")),
                )
            })
            .child({
                let pin_id = id.clone();
                Button::new(format!("pin-{message_id}"))
                    .ghost()
                    .w(px(24.))
                    .h(px(24.))
                    .p_0()
                    .rounded(px(6.))
                    .selected(is_pinned)
                    .tooltip(if is_pinned {
                        self.tr("取消固定 (/compact 不再保留)", "Unpin from /compact")
                    } else {
                        self.tr("固定消息 (/compact 时原样保留)", "Pin across /compact")
                    })
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(if is_pinned {
                                rgb(c.link)
                            } else {
                                rgba(c.foreground_subtle)
                            })
                            .child("📌"),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_message_pin(&pin_id, cx);
                    }))
            });

        if let Some(pos) = self.session.messages.iter().position(|m| m.id == id) {
            if let Some((cur, total)) = self.session.branch_indicator(pos) {
                row = row.child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(2.))
                        .px(px(4.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .child(
                            Button::new(format!("branch-prev-{message_id}"))
                                .ghost()
                                .w(px(18.))
                                .h(px(20.))
                                .p_0()
                                .disabled(self.is_executing)
                                .child("<")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.switch_message_branch(pos, -1, cx);
                                })),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(format!("{cur}/{total}")),
                        )
                        .child(
                            Button::new(format!("branch-next-{message_id}"))
                                .ghost()
                                .w(px(18.))
                                .h(px(20.))
                                .p_0()
                                .disabled(self.is_executing)
                                .child(">")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.switch_message_branch(pos, 1, cx);
                                })),
                        ),
                );
            }
        }

        row
    }

    fn cached_context_usage(&self, eff_model: &str) -> pi_agent_core::compact::ContextUsage {
        let msg_count = self.session.messages.len();
        let last_msg_len = self
            .session
            .messages
            .last()
            .map(|m| {
                m.content.len()
                    + m.reasoning.as_ref().map_or(0, String::len)
                    + m.tool_result.as_ref().map_or(0, |r| r.output.len())
            })
            .unwrap_or(0);
        let mut cache = self.context_usage_cache.borrow_mut();
        if let Some((csid, cmc, cml, cmodel, usage)) = cache.as_ref() {
            if csid == &self.session.id
                && *cmc == msg_count
                && *cml == last_msg_len
                && cmodel == eff_model
            {
                return *usage;
            }
        }
        let computed =
            pi_agent_core::compact::estimate_context_usage(&self.session.messages, eff_model);
        *cache = Some((
            self.session.id.clone(),
            msg_count,
            last_msg_len,
            eff_model.to_string(),
            computed,
        ));
        computed
    }

    fn get_or_build_transcript_window(&self) -> std::sync::Arc<CachedTranscriptWindow> {
        let msg_count = self.session.messages.len();
        let (last_msg_len, last_tool_len) = self
            .session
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
        let task_state = self.task_states.get(&self.session.id);
        let task_changes_len = task_state.map_or(0, |s| s.file_changes.len());
        let mut cache = self.transcript_window_cache.borrow_mut();
        if let Some(cached) = cache.as_ref() {
            let total_est = cached.total_visible;
            let (ws, we) = compute_transcript_window(
                total_est,
                self.transcript_visible_limit,
                self.transcript_window_anchor,
            );
            if cached.session_id == self.session.id
                && cached.msg_count == msg_count
                && cached.last_msg_len == last_msg_len
                && cached.last_tool_len == last_tool_len
                && cached.task_changes_len == task_changes_len
                && cached.window_start == ws
                && cached.window_end == we
            {
                return cached.clone();
            }
        }
        let built = std::sync::Arc::new(build_cached_transcript_window(
            &self.session,
            task_state,
            self.transcript_visible_limit,
            self.transcript_window_anchor,
        ));
        *cache = Some(built.clone());
        built
    }

    fn message(
        &self,
        message: &Message,
        render_index: &CachedTranscriptRenderIndex,
        content_width: Pixels,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let user = message.role == pi_agent_core::Role::User;
        let mut view = div().w_full().min_w_0().v_flex().gap(px(16.));
        if user {
            let (body, epilogue) = split_user_input_epilogue(&message.content, None);
            let attached_skills = message.skills.as_deref().unwrap_or(&[]);
            let attached_files = message.files.as_deref().unwrap_or(&[]);
            let attached_images = message.images.as_deref().unwrap_or(&[]);
            if body.trim().is_empty()
                && epilogue.is_none()
                && attached_skills.is_empty()
                && attached_files.is_empty()
                && attached_images.is_empty()
            {
                return div().into_any_element();
            }
            let bubble_width = user_message_bubble_width(content_width);
            let bubble_surface = rgb(c.root_bg).blend(rgba(c.card_user_bg));
            let message_id = message.id.clone();
            let copy_text = message.content.clone();

            let mut bubble_card = user_message_bubble_frame(bubble_width, c);

            if !attached_skills.is_empty() || !attached_files.is_empty() {
                let inspect_hint = self.tr("点击查看说明", "Click to view instructions");
                let file_hint = self.tr("点击查看文件变更", "Click to open in review");
                let skill_pills = attached_skills.iter().map(|skill_id| {
                    let display_name = self.skill_display_name(skill_id);
                    let skill_opt = self.skill_registry.get(skill_id).cloned();
                    let tooltip = format!("{display_name} · {inspect_hint}");
                    Button::new(format!("msg-skill-{}-{skill_id}", message.id))
                        .ghost()
                        .small()
                        .h(px(22.))
                        .px(px(8.))
                        .rounded_full()
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.card_bg))
                        .tooltip(tooltip)
                        .accessibility_label(display_name.clone())
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .min_w_0()
                                .max_w(px(220.))
                                .child(
                                    Icon::new(Glyph::WandSparkles)
                                        .size(px(12.))
                                        .flex_shrink_0()
                                        .text_color(rgba(c.foreground_subtle)),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(self.ui_text(12.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(display_name),
                                ),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(skill) = skill_opt.as_ref() {
                                this.open_skill_detail(skill, window, cx);
                            }
                        }))
                });
                let file_pills = attached_files.iter().enumerate().map(|(idx, rel_path)| {
                    let short_name = rel_path.rsplit('/').next().unwrap_or(rel_path).to_string();
                    let path_for_click = rel_path.clone();
                    let tooltip = format!("{rel_path} · {file_hint}");
                    Button::new(format!("msg-file-{}-{idx}", message.id))
                        .ghost()
                        .small()
                        .h(px(22.))
                        .px(px(8.))
                        .rounded_full()
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.card_bg))
                        .tooltip(tooltip)
                        .accessibility_label(rel_path.clone())
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .min_w_0()
                                .max_w(px(220.))
                                .child(
                                    Icon::new(Glyph::FileText)
                                        .size(px(12.))
                                        .flex_shrink_0()
                                        .text_color(rgba(c.foreground_subtle)),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(self.ui_text(12.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(short_name),
                                ),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_review_file(path_for_click.clone(), window, cx);
                        }))
                });
                bubble_card = bubble_card.child(
                    div()
                        .id(format!("user-skills-{}", message.id))
                        .w_full()
                        .min_w_0()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .children(skill_pills)
                        .children(file_pills),
                );
            }

            if !attached_images.is_empty() {
                let thumbs: Vec<_> = attached_images
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, img_att)| {
                        let key = format!("msg-img-{}-{idx}", message.id);
                        let img_res = self.cached_tool_image(&key, img_att)?;
                        Some(
                            div()
                                .id(format!("user-msg-img-{}-{idx}", message.id))
                                .rounded(px(8.))
                                .overflow_hidden()
                                .border_1()
                                .border_color(rgba(c.card_border))
                                .bg(rgb(c.card_bg))
                                .child(
                                    gpui::img(gpui::ImageSource::Image(img_res))
                                        .max_w(px(180.))
                                        .max_h(px(120.))
                                        .object_fit(gpui::ObjectFit::Contain),
                                )
                                .into_any_element(),
                        )
                    })
                    .collect();
                if !thumbs.is_empty() {
                    bubble_card = bubble_card.child(
                        div()
                            .w_full()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .children(thumbs),
                    );
                }
            }

            if !body.trim().is_empty() {
                let text: SharedString = body.to_string().into();
                let ui_font_size = self.ui_text(14.);
                let max_text_width = user_message_text_width(bubble_width);
                let cache_key = (
                    message.id.clone(),
                    body.len(),
                    (f32::from(max_text_width) * 10.0).round() as i32,
                    (f32::from(ui_font_size) * 10.0).round() as i32,
                );
                let cached_height = self.user_msg_height_cache.borrow().get(&cache_key).copied();
                let text_height = match cached_height {
                    Some(height) => height,
                    None => {
                        let run = gpui::TextRun {
                            len: text.len(),
                            font: window.text_style().font(),
                            color: rgb(c.text_primary).into(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let measured = window
                            .text_system()
                            .shape_text(
                                text.clone(),
                                ui_font_size,
                                &[run],
                                Some(max_text_width),
                                None,
                            )
                            .ok()
                            .map(|lines| {
                                lines
                                    .iter()
                                    .map(|line| {
                                        line.size(user_message_line_height(ui_font_size)).height
                                    })
                                    .sum::<Pixels>()
                            });
                        let mut cache = self.user_msg_height_cache.borrow_mut();
                        if cache.len() >= 512 {
                            cache.clear();
                        }
                        cache.insert(cache_key, measured);
                        measured
                    }
                };
                let expand_key = user_message_disclosure_key(&self.session.id, &message.id, body);
                let expanded = self.expanded_tools.contains(&expand_key);
                let expandable = user_message_disclosure_is_visible(expanded, text_height);
                let max_height = user_message_height_motion(
                    expand_key.clone().into(),
                    expanded,
                    text_height,
                    self.preferences.reduced_motion,
                    window,
                    cx,
                );
                let toggle_label = if expanded {
                    self.tr("收起消息", "Collapse message")
                } else {
                    self.tr("展开消息", "Expand message")
                };

                let body_element = div()
                    .relative()
                    .min_w_0()
                    .v_flex()
                    .child(
                        user_message_content_frame(self.ui_text(14.), max_height).child(
                            gpui_kit::base::SelectableText::new(
                                format!("user-{}", message.id),
                                text,
                            ),
                        ),
                    )
                    .when(expandable, |body| {
                        body.child(
                            div()
                                .w_full()
                                .h_flex()
                                .justify_center()
                                .when(!expanded, |toggle| {
                                    toggle.absolute().bottom_0().left_0().child(
                                        div()
                                            .absolute()
                                            .bottom_0()
                                            .left_0()
                                            .right_0()
                                            .h(user_message_fade_height(text_height, max_height))
                                            .bg(gpui::linear_gradient(
                                                180.,
                                                gpui::linear_color_stop(
                                                    bubble_surface.alpha(0.),
                                                    0.,
                                                ),
                                                gpui::linear_color_stop(bubble_surface, 1.),
                                            )),
                                    )
                                })
                                .when(expanded, |toggle| toggle.pt(px(8.)))
                                .child(UserMessageDisclosure {
                                    id: expand_key.clone().into(),
                                    expanded,
                                    colors: *c,
                                    reduced_motion: self.preferences.reduced_motion,
                                    button: user_message_disclosure_button(
                                        expand_key.clone(),
                                        expanded,
                                    )
                                    .tooltip(toggle_label)
                                    .accessibility_label(toggle_label)
                                    .child(
                                        Icon::new(if expanded {
                                            Glyph::ChevronUp
                                        } else {
                                            Glyph::ChevronDown
                                        })
                                        .size(px(16.)),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_tool_expansion(&expand_key);
                                        this.notify_transcript(cx);
                                    })),
                                }),
                        )
                    });

                bubble_card = bubble_card.child(body_element);
            }

            if let Some(epilogue_text) = epilogue {
                let epilogue_key = format!("user-epilogue-{}-{}", self.session.id, message.id);
                let epilogue_open = self.expanded_tools.contains(&epilogue_key);
                let epilogue_label = self.tr("工作流引擎指令", "Workflow engine instructions");
                let epilogue_trimmed = trim_epilogue_lead(epilogue_text);

                let epilogue_element = div()
                    .id(format!("epilogue-{}", message.id))
                    .v_flex()
                    .items_start()
                    .gap(px(4.))
                    .min_w_0()
                    .w_full()
                    .child(
                        user_epilogue_toggle(
                            format!("epilogue-toggle-{}", message.id),
                            epilogue_label,
                            epilogue_open,
                            self.ui_text(10.),
                            c,
                        )
                        .on_click(cx.listener({
                            let key = epilogue_key.clone();
                            move |this, _, _, cx| {
                                this.toggle_tool_expansion(&key);
                                this.notify_transcript(cx);
                            }
                        })),
                    )
                    .when(epilogue_open, |f| {
                        f.child(
                            div()
                                .id(format!("epilogue-body-{}", message.id))
                                .w_full()
                                .max_h(px(240.))
                                .overflow_y_scroll()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(self.ui_text(12.))
                                .line_height(relative(1.5))
                                .text_color(rgba(c.foreground_subtle))
                                .child(gpui_kit::base::SelectableText::new(
                                    format!("epilogue-text-{}", message.id),
                                    epilogue_trimmed.to_string(),
                                )),
                        )
                    });

                bubble_card = bubble_card.child(epilogue_element);
            }

            return self
                .track_message_hover(message_id.clone(), view.items_end(), cx)
                .child(
                    div()
                        .min_w_0()
                        .max_w(bubble_width)
                        .v_flex()
                        .items_end()
                        .child(bubble_card)
                        .when(!copy_text.is_empty(), |column| {
                            column.child(self.message_actions(
                                &message_id,
                                copy_text,
                                None,
                                c,
                                window,
                                cx,
                            ))
                        }),
                )
                .into_any_element();
        }
        if let Some(tool) = &message.tool_result {
            let id = tool.tool_call_id.clone();
            let expanded = self.expanded_tools.contains(&id);
            let arguments = render_index.tool_call_args.get(id.as_str());
            let command_text = argument_text(arguments, "command")
                .filter(|_| matches!(tool.name.as_str(), "bash" | "execute" | "shell"))
                .map(str::to_owned);
            let mut copy = tool_summary_copy(
                &tool.name,
                arguments,
                if tool.is_error {
                    ToolSummaryPhase::Failed
                } else {
                    ToolSummaryPhase::Done
                },
            );
            // An open terminal row moves the command into the panel.
            if terminal_summary_hides_detail(&tool.name, expanded, command_text.is_some()) {
                copy.detail.clear();
            }
            let (mut summary, label) =
                self.present_summary(copy, Some(expanded), KindEmphasis::Quiet);
            let group_name: SharedString = format!("tool-hover-{id}").into();
            let (_opacity, radians) = disclosure_motion(
                DisclosureMotionOptions {
                    id: format!("tool-chevron-{id}").into(),
                    revealed: expanded,
                    expanded,
                    reduced_motion: self.preferences.reduced_motion,
                    duration_ms: 200,
                    ease: [0.0, 0.0, 0.2, 1.0],
                },
                window,
                cx,
            );
            summary.chevron_opacity = if expanded { 1. } else { 0. };
            summary.chevron_radians = radians;
            summary.chevron_group = Some(group_name.clone());
            let tooltip = if tool.is_error && !tool.output.trim().is_empty() {
                clip_tooltip(tool.output.trim())
            } else {
                label.clone()
            };
            return view
                .gap(px(0.))
                .child(
                    div()
                        .id(group_name.clone())
                        .group(group_name)
                        .max_w_full()
                        .self_start()
                        .child(
                            Button::new(format!("tool-{id}"))
                                .text()
                                .h_auto()
                                .p_0()
                                .w_auto()
                                .max_w_full()
                                .self_start()
                                .justify_start()
                                .toggled(expanded)
                                .accessibility_label(label)
                                .tooltip(tooltip)
                                .child(tool_summary_content(&summary, c))
                                .on_click({
                                    let toggle_id = id.clone();
                                    cx.listener(move |this, _, _, cx| {
                                        if this.expanded_tools.contains(&toggle_id) {
                                            let command_key =
                                                execute_command_key(&this.session.id, &toggle_id);
                                            this.expanded_tools.remove(&command_key);
                                            this.tool_output_scroll
                                                .borrow_mut()
                                                .remove(&format!("{command_key}:scroll"));
                                        }
                                        this.toggle_tool_expansion(&toggle_id);
                                        this.notify_transcript(cx);
                                    })
                                }),
                        ),
                )
                .when(
                    matches!(tool.name.as_str(), "desktop" | "browser") && !tool.images.is_empty(),
                    |view| {
                        let mut cards = view;
                        for (idx, attachment) in tool.images.iter().enumerate() {
                            let cache_key = format!("{}:{idx}", message.id);
                            let Some(img_handle) = self.cached_tool_image(&cache_key, attachment)
                            else {
                                continue;
                            };
                            let dims = match (attachment.width, attachment.height) {
                                (Some(w), Some(h)) => format!("{w}×{h}"),
                                _ => attachment.mime_type.clone(),
                            };
                            let action_label =
                                argument_text(arguments, "action").unwrap_or("screenshot");
                            cards = cards.child(
                                div()
                                    .mt(px(6.))
                                    .mb(px(4.))
                                    .p(px(10.))
                                    .rounded(px(10.))
                                    .border_1()
                                    .border_color(rgba(c.settings_border))
                                    .bg(rgb(c.panel_bg))
                                    .v_flex()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.))
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(format!("{} · {}", tool.name, action_label))
                                            .child(dims),
                                    )
                                    .child(
                                        gpui_kit::img(img_handle)
                                            .max_h(px(220.))
                                            .max_w_full()
                                            .object_fit(gpui_kit::ObjectFit::Contain)
                                            .rounded(px(6.)),
                                    ),
                            );
                        }
                        cards
                    },
                )
                .when_some(
                    {
                        #[cfg(feature = "nsh-ui")]
                        {
                            if tool.name == "render_nsh_ui" && !tool.is_error {
                                pi_agent_core::tools::nsh_ui::parse_nsh_ui_tool_output(
                                    &tool.output,
                                )
                            } else {
                                None
                            }
                        }
                        #[cfg(not(feature = "nsh-ui"))]
                        {
                            Option::<()>::None
                        }
                    },
                    |view, ui| {
                        #[cfg(feature = "nsh-ui")]
                        {
                            view.child(self.render_nsh_ui_tool_card(
                                &message.id,
                                &ui,
                                c,
                                window,
                                cx,
                            ))
                        }
                        #[cfg(not(feature = "nsh-ui"))]
                        {
                            _ = &ui;
                            view
                        }
                    },
                )
                .when(expanded, |view| {
                    let (_, output_max_height) = raw_tool_output_presentation(&tool.name);
                    let output_font_size = raw_tool_output_font_size(
                        &tool.name,
                        f32::from(self.preferences.ui_font_size_px),
                    );
                    let chrome = tool_output_chrome(&tool.name);
                    let scroll_id = format!("tool-output-scroll-{}", message.id);
                    let scroll = self
                        .tool_output_scroll
                        .borrow_mut()
                        .entry(scroll_id.clone())
                        .or_default()
                        .clone();
                    let wheel_scroll = scroll.clone();
                    let output = tool.output.clone();
                    let empty_output = chrome.bordered && output.trim().is_empty();
                    let no_output = self.tr("没有输出。", "No output.").to_string();
                    view.child(
                        div()
                            .min_w_0()
                            .mt(chrome.before)
                            .mb(chrome.after)
                            .px(chrome.pad_x)
                            .py(chrome.pad_y)
                            .rounded(chrome.radius)
                            .v_flex()
                            .gap(px(12.))
                            .bg(if chrome.bordered {
                                rgb(c.panel_bg)
                            } else {
                                rgba(c.card_user_bg)
                            })
                            .when(chrome.bordered, |panel| {
                                panel.border_1().border_color(rgba(c.settings_border))
                            })
                            .when(command_text.is_some(), |panel| {
                                panel.child(self.execute_command_block(
                                    &id,
                                    command_text.as_deref().unwrap_or_default(),
                                    content_width,
                                    c,
                                    window,
                                    cx,
                                ))
                            })
                            .child(if empty_output {
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(output_font_size)
                                    .line_height(px(20.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(no_output)
                                    .into_any_element()
                            } else {
                                div()
                                    .id(scroll_id)
                                    .min_w_0()
                                    .max_h(output_max_height)
                                    .overflow_y_scroll()
                                    .track_scroll(&scroll)
                                    .on_scroll(move |event: &gpui::ScrollEvent, window, cx| {
                                        let delta_y =
                                            event.delta.pixel_delta(window.line_height()).y
                                                / px(1.);
                                        let offset = -wheel_scroll.offset().y / px(1.);
                                        let maximum = wheel_scroll.max_offset().y / px(1.);
                                        if crate::transcript_scroll::nested_wheel_captures(
                                            delta_y, offset, maximum,
                                        ) {
                                            cx.stop_propagation();
                                        }
                                    })
                                    .text_size(output_font_size)
                                    .line_height(px(20.))
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(gpui_kit::base::SelectableText::new(
                                        format!("tool-output-{}", message.id),
                                        output,
                                    ))
                                    .into_any_element()
                            }),
                    )
                })
                .into_any_element();
        }
        let last_message_id = render_index.last_message_id.as_deref();
        if let Some(reasoning) = &message.reasoning {
            let id = format!("reasoning-{}", message.id);
            let expanded = self.expanded_tools.contains(&id);
            let streaming_reasoning = reasoning_summary_is_streaming(
                self.is_executing,
                last_message_id == Some(message.id.as_str()),
                message.content.is_empty(),
                message
                    .tool_calls
                    .as_ref()
                    .is_some_and(|calls| !calls.is_empty()),
            );
            let thought = if streaming_reasoning {
                self.tr("正在思考", "Thinking")
            } else {
                self.tr("思考", "Thought")
            };
            let duration = self.tr("持续了几秒", "a few seconds");
            let muted = rgba(c.foreground_subtlest);
            let text_size = self.ui_text(14.);
            // Playback can still be showing the held line, so scroll that line rather than the latest one.
            let streaming_summary =
                if reasoning_streaming_summary_is_shown(streaming_reasoning, expanded) {
                    reasoning_streaming_summary_line(reasoning).and_then(|line| {
                        let (generation, incoming, outgoing, wake) = remember_reasoning_summary(
                            &self.reasoning_summary_rolls,
                            &message.id,
                            line.index,
                            line.text,
                            std::time::Instant::now(),
                            !self.preferences.reduced_motion,
                        );
                        if let Some(deadline) = wake {
                            self.arm_reasoning_roll_wake(deadline, cx);
                        }
                        let label_width =
                            shaped_text_width(window, thought, text_size, gpui::FontWeight::MEDIUM);
                        let dot_width =
                            shaped_text_width(window, "·", text_size, gpui::FontWeight::NORMAL);
                        let budget = reasoning_summary_text_budget(
                            reasoning_summary_row_width(content_width),
                            label_width,
                            dot_width,
                        );
                        visible_reasoning_summary(
                            &incoming,
                            outgoing.as_deref(),
                            budget,
                            |sample| {
                                shaped_text_width(
                                    window,
                                    sample,
                                    text_size,
                                    gpui::FontWeight::NORMAL,
                                )
                            },
                        )
                        .map(|window| (window, generation))
                    })
                } else {
                    self.reasoning_summary_rolls
                        .borrow_mut()
                        .remove(&message.id);
                    None
                };
            let reasoning_label = if let Some((summary, _)) = streaming_summary.as_ref() {
                if summary.text.is_empty() {
                    thought.to_string()
                } else {
                    format!("{thought} · {}", summary.text)
                }
            } else if streaming_reasoning {
                thought.to_string()
            } else {
                format!("{thought} · {duration}")
            };
            let reasoning_group: SharedString = format!("reasoning-hover-{id}").into();
            let (_reasoning_opacity, reasoning_radians) = disclosure_motion(
                DisclosureMotionOptions {
                    id: format!("reasoning-chevron-{}", message.id).into(),
                    revealed: expanded,
                    expanded,
                    reduced_motion: self.preferences.reduced_motion,
                    duration_ms: 150,
                    ease: [0.4, 0.0, 0.2, 1.0],
                },
                window,
                cx,
            );
            view = view
                .child(
                    div()
                        .id(reasoning_group.clone())
                        .group(reasoning_group.clone())
                        .max_w_full()
                        .self_start()
                        .child(
                            Button::new(id.clone())
                                .text()
                                .h_auto()
                                .p_0()
                                .w_auto()
                                .max_w_full()
                                .self_start()
                                .justify_start()
                                .toggled(expanded)
                                .accessibility_label(reasoning_label.clone())
                                .tooltip(reasoning_label)
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .min_w_0()
                                        .max_w_full()
                                        .text_size(text_size)
                                        .child(
                                            Icon::new(Glyph::Brain)
                                                .size(px(16.))
                                                .flex_shrink_0()
                                                .text_color(muted),
                                        )
                                        .child(if streaming_reasoning {
                                            if self.preferences.reduced_motion {
                                                medium_label(
                                                    thought.into(),
                                                    gradient_text_strong(c),
                                                )
                                            } else {
                                                sweeping_medium_label(
                                                    format!("reasoning-sweep-{}", message.id)
                                                        .into(),
                                                    thought.into(),
                                                    gradient_text_strong(c),
                                                )
                                            }
                                        } else {
                                            medium_label(thought.into(), muted)
                                        })
                                        .when(!streaming_reasoning, |row| {
                                            row.child(
                                                div().flex_shrink_0().text_color(muted).child("·"),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .whitespace_nowrap()
                                                    .text_color(muted)
                                                    .child(duration),
                                            )
                                        })
                                        .when_some(
                                            streaming_summary,
                                            |row, (summary, generation)| {
                                                let surface = rgb(c.root_bg);
                                                let summary_color = rgba(c.foreground_subtle);
                                                row.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .font_weight(gpui::FontWeight::NORMAL)
                                                        .text_color(muted)
                                                        .child("·"),
                                                )
                                                .child(
                                                    div()
                                                        .relative()
                                                        .overflow_hidden()
                                                        .flex_shrink_0()
                                                        .when(
                                                            summary.scroll_left > px(0.),
                                                            |line| {
                                                                line.w(summary.client_width)
                                                                    .min_w(summary.client_width)
                                                                    .max_w(summary.client_width)
                                                            },
                                                        )
                                                        .font_weight(gpui::FontWeight::NORMAL)
                                                        .text_color(summary_color)
                                                        .child(rolling_reasoning_summary(
                                                            format!(
                                                                "reasoning-roll-{}-{generation}",
                                                                message.id
                                                            )
                                                            .into(),
                                                            summary.text,
                                                            summary.outgoing,
                                                            summary.scroll_left,
                                                            summary.outgoing_scroll_left,
                                                            text_size,
                                                            summary_color,
                                                        ))
                                                        .when(summary.masked, |line| {
                                                            let line_height = text_size * 2.;
                                                            line.child(reasoning_summary_edge(
                                                                ReasoningSummaryEdge::Leading,
                                                                surface,
                                                                line_height,
                                                            ))
                                                            .child(reasoning_summary_edge(
                                                                ReasoningSummaryEdge::Trailing,
                                                                surface,
                                                                line_height,
                                                            ))
                                                        }),
                                                )
                                            },
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .opacity(if expanded { 1. } else { 0. })
                                                .when(!expanded, |el| {
                                                    el.group_hover(reasoning_group, |s| s.opacity(1.))
                                                })
                                                .child(
                                                    Icon::new(Glyph::ChevronRight)
                                                        .size(px(16.))
                                                        .text_color(muted)
                                                        .rotate(gpui::radians(reasoning_radians)),
                                                ),
                                        ),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_tool_expansion(&id);
                                    cx.notify();
                                })),
                        ),
                )
                .when(expanded, |view| {
                    let scroll_id = format!("reasoning-scroll-{}", message.id);
                    let scroll = self
                        .tool_output_scroll
                        .borrow_mut()
                        .entry(scroll_id.clone())
                        .or_default()
                        .clone();
                    let follow = self
                        .reasoning_scroll_follow
                        .borrow_mut()
                        .entry(scroll_id.clone())
                        .or_insert_with(|| std::rc::Rc::new(std::cell::Cell::new(true)))
                        .clone();
                    let wheel_scroll = scroll.clone();
                    let wheel_follow = follow.clone();
                    let scroll_top = -f32::from(scroll.offset().y);
                    let max_scroll = f32::from(scroll.max_offset().y);
                    let (mask_top, mask_bottom) = reasoning_scroll_mask(scroll_top, max_scroll);
                    let surface = rgb(c.root_bg);
                    let pin_scroll = scroll.clone();
                    let pin_follow = follow.clone();
                    let pin_entity = cx.entity_id();
                    view.child(
                        div()
                            .relative()
                            .pt(px(12.))
                            .child(
                                div()
                                    .id(scroll_id)
                                    .ml(px(8.))
                                    .pl(px(14.))
                                    .border_l_1()
                                    .border_color(rgba(c.settings_border))
                                    .max_h(px(240.))
                                    .min_w_0()
                                    .overflow_y_scroll()
                                    .track_scroll(&scroll)
                                    .on_scroll(move |event: &gpui::ScrollEvent, window, cx| {
                                        let delta_y =
                                            event.delta.pixel_delta(window.line_height()).y
                                                / px(1.);
                                        let offset = -wheel_scroll.offset().y / px(1.);
                                        let maximum = wheel_scroll.max_offset().y / px(1.);
                                        if delta_y != 0. {
                                            wheel_follow.set(reasoning_follow_after_wheel(
                                                offset, maximum, delta_y,
                                            ));
                                        }
                                        if crate::transcript_scroll::nested_wheel_captures(
                                            delta_y, offset, maximum,
                                        ) {
                                            cx.stop_propagation();
                                        }
                                    })
                                    .text_size(text_size)
                                    .line_height(px(text_size.as_f32() * 1.5))
                                    .text_color(muted)
                                    .child(gpui_kit::base::SelectableText::new(
                                        format!("reasoning-text-{}", message.id),
                                        reasoning.clone(),
                                    )),
                            )
                            .child(
                                gpui::canvas(
                                    |_, _, _| (),
                                    move |_, _, _, cx| {
                                        if !pin_follow.get() {
                                            return;
                                        }
                                        let top = -f32::from(pin_scroll.offset().y);
                                        let maximum = f32::from(pin_scroll.max_offset().y);
                                        if maximum - top > REASONING_BOTTOM_LOCK {
                                            let offset = pin_scroll.offset();
                                            pin_scroll.set_offset(point(offset.x, px(-maximum)));
                                            cx.notify(pin_entity);
                                        }
                                    },
                                )
                                .absolute()
                                .w(px(0.))
                                .h(px(0.)),
                            )
                            .when(mask_top, |body| {
                                body.child(reasoning_scroll_fade(true, surface))
                            })
                            .when(mask_bottom, |body| {
                                body.child(reasoning_scroll_fade(false, surface))
                            }),
                    )
                })
                .when(!expanded, |view| {
                    if let Some(follow) = self
                        .reasoning_scroll_follow
                        .borrow()
                        .get(&format!("reasoning-scroll-{}", message.id))
                    {
                        follow.set(true);
                    }
                    view
                });
        }
        if let Some(calls) = &message.tool_calls {
            for call in calls {
                let finished = render_index
                    .completed_tool_ids
                    .contains(call.id.as_str());
                if !finished {
                    let copy = tool_summary_copy(
                        &call.name,
                        Some(&call.arguments),
                        if self.is_executing {
                            ToolSummaryPhase::Running
                        } else {
                            ToolSummaryPhase::Stopped
                        },
                    );
                    let emphasis = if self.is_executing {
                        if self.preferences.reduced_motion {
                            KindEmphasis::Running
                        } else {
                            KindEmphasis::Sweep(format!("tool-sweep-{}", call.id).into())
                        }
                    } else {
                        KindEmphasis::Quiet
                    };
                    let (summary, _) = self.present_summary(copy, None, emphasis);
                    view = view.child(tool_summary_content(&summary, c));
                }
            }
        }
        let streaming = assistant_message_is_streaming(
            self.is_executing,
            last_message_id == Some(message.id.as_str()),
            &message.role,
        );
        let copy_text = message.content.clone();
        let message_id = message.id.clone();
        let time_label = message_time_label(message.timestamp, self.language == Language::Chinese);
        let show_actions = !streaming && !copy_text.is_empty();
        let work_before_text = message
            .reasoning
            .as_ref()
            .is_some_and(|text| !text.trim().is_empty())
            || message.tool_calls.as_ref().is_some_and(|calls| {
                calls
                    .iter()
                    .any(|call| !render_index.completed_tool_ids.contains(call.id.as_str()))
            });
        // The work cluster uses the 16px flex gap. Prose after it is a separate
        // flow item, so add the remaining 4px to reach the 20px turn gap.
        let is_compacted_card = copy_text.starts_with("[Compacted history:");
        let compaction_expanded =
            is_compacted_card && self.expanded_compaction_ids.contains(&message_id);
        let rendered = view.when(!copy_text.is_empty(), |view| {
            if is_compacted_card {
                let first_line = copy_text
                    .lines()
                    .next()
                    .unwrap_or("[Compacted history]")
                    .to_string();
                let approx_tok = copy_text.chars().count().div_ceil(4);
                let toggle_cid = message_id.clone();
                let copy_summary_text = copy_text.clone();
                let copy_summary_id = message_id.clone();
                return view.child(
                    div()
                        .w_full()
                        .p_3()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgba(c.card_user_bg))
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
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(5.))
                                                .bg(rgb(c.card_bg))
                                                .text_size(px(10.))
                                                .font_semibold()
                                                .text_color(rgb(c.link))
                                                .child(self.tr("压缩摘要", "Compaction Summary")),
                                        )
                                        .child(
                                            div()
                                                .text_size(self.ui_text(12.))
                                                .font_medium()
                                                .text_color(rgb(c.text_primary))
                                                .child(format!("{first_line} (~{approx_tok} tok)")),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            Button::new(format!("compact-copy-{copy_summary_id}"))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("复制摘要", "Copy"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.write_to_clipboard(
                                                        gpui::ClipboardItem::new_string(
                                                            copy_summary_text.clone(),
                                                        ),
                                                    );
                                                    this.copied_message =
                                                        Some(copy_summary_id.clone());
                                                    this.arm_copy_reset(
                                                        copy_summary_id.clone(),
                                                        cx,
                                                    );
                                                    this.notify_transcript(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("compact-toggle-{message_id}"))
                                                .secondary()
                                                .xsmall()
                                                .child(if compaction_expanded {
                                                    self.tr("收起", "Collapse")
                                                } else {
                                                    self.tr("展开详情", "Expand")
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if !this
                                                        .expanded_compaction_ids
                                                        .remove(&toggle_cid)
                                                    {
                                                        this.expanded_compaction_ids
                                                            .insert(toggle_cid.clone());
                                                    }
                                                    this.notify_transcript(cx);
                                                })),
                                        ),
                                ),
                        )
                        .when(compaction_expanded, |card| {
                            card.child(
                                div()
                                    .p_2()
                                    .rounded(px(6.))
                                    .bg(rgb(c.card_bg))
                                    .children(self.render_assistant_content(
                                        &message_id,
                                        &copy_text,
                                        c,
                                        false,
                                        cx,
                                    )),
                            )
                        }),
                );
            }
            view.child(
                div()
                    .w_full()
                    .min_w_0()
                    .when(work_before_text, |text| text.mt(px(4.)))
                    .children(self.render_assistant_content(
                        &message_id,
                        &copy_text,
                        c,
                        !self.preferences.reduced_motion && streaming,
                        cx,
                    ))
                    .when(show_actions, |column| {
                        column.child(self.message_actions(
                            &message_id,
                            copy_text,
                            time_label,
                            c,
                            window,
                            cx,
                        ))
                    }),
            )
        });
        if show_actions {
            self.track_message_hover(message_id, rendered, cx)
                .into_any_element()
        } else {
            rendered.into_any_element()
        }
    }

    fn execute_command_block(
        &self,
        tool_id: &str,
        command: &str,
        content_width: Pixels,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let key = execute_command_key(&self.session.id, tool_id);
        let open = self.expanded_tools.contains(&key);
        let font_size = self.ui_text(14.);
        let mut font = window.text_style().font();
        font.family = cx.theme().mono_font_family.clone();
        font.weight = gpui::FontWeight::NORMAL;
        let sample: SharedString = command.to_owned().into();
        let run = gpui::TextRun {
            len: sample.len(),
            font: font.clone(),
            color: rgb(c.text_primary).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let ch_run = gpui::TextRun {
            len: 1,
            font,
            color: rgb(c.text_primary).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let ch_width = window
            .text_system()
            .shape_line("0".into(), font_size, &[ch_run], None)
            .width;
        let text_width =
            execute_command_text_width(reasoning_summary_row_width(content_width), ch_width);
        let measured = window
            .text_system()
            .shape_text(sample.clone(), font_size, &[run], Some(text_width), None)
            .ok()
            .map(|lines| {
                lines
                    .iter()
                    .map(|line| line.size(px(EXECUTE_COMMAND_LINE_PX)).height)
                    .sum::<Pixels>()
            })
            .unwrap_or(px(EXECUTE_COMMAND_LINE_PX));
        let overflows = execute_command_overflows(measured);
        let toggle_label = if open {
            self.tr("收起", "Collapse")
        } else {
            self.tr("展开命令", "Show full command")
        };
        let command_scroll = self
            .tool_output_scroll
            .borrow_mut()
            .entry(format!("{key}:scroll"))
            .or_default()
            .clone();
        let wheel_scroll = command_scroll.clone();
        let keyboard_scroll = command_scroll.clone();
        let toggle_scroll = command_scroll.clone();
        let chevron = Icon::new(Glyph::ChevronDown).size(px(12.));
        let chevron = if open {
            chevron.rotate(gpui::radians(std::f32::consts::PI))
        } else {
            chevron
        };
        div()
            .min_w_0()
            .v_flex()
            .gap(px(4.))
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(font_size)
            .line_height(px(EXECUTE_COMMAND_LINE_PX))
            .child(
                div()
                    .id(format!("{key}:viewport"))
                    .min_w_0()
                    .mr(px(-12.))
                    .pr(px(12.))
                    .max_h(execute_command_limit(open))
                    .track_scroll(&command_scroll)
                    .when(open, |body| body.overflow_y_scroll().focusable())
                    .when(!open, |body| body.overflow_hidden())
                    .on_scroll(move |event: &gpui::ScrollEvent, window, cx| {
                        let delta_y = event.delta.pixel_delta(window.line_height()).y / px(1.);
                        let offset = -wheel_scroll.offset().y / px(1.);
                        let maximum = wheel_scroll.max_offset().y / px(1.);
                        if crate::transcript_scroll::nested_wheel_captures(delta_y, offset, maximum)
                        {
                            cx.stop_propagation();
                        }
                    })
                    .on_key_down(move |event: &gpui::KeyDownEvent, window, cx| {
                        let modifiers = event.keystroke.modifiers;
                        if !open || modifiers.control || modifiers.platform || modifiers.alt {
                            return;
                        }
                        let offset = keyboard_scroll.offset();
                        if let Some((top, _)) = crate::transcript_scroll::keyboard_target(
                            &event.keystroke.key,
                            modifiers.shift,
                            -offset.y / px(1.),
                            keyboard_scroll.max_offset().y / px(1.),
                            keyboard_scroll.bounds().size.height / px(1.),
                        ) {
                            keyboard_scroll.set_offset(point(offset.x, px(-top)));
                            cx.stop_propagation();
                            window.refresh();
                        }
                    })
                    .child(
                        div()
                            .h_flex()
                            .items_start()
                            .gap(px(8.))
                            .min_w_0()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(rgba(c.foreground_subtle))
                                    .child("$"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(rgb(c.text_primary))
                                    .child(gpui_kit::base::SelectableText::new(
                                        format!("{key}:text"),
                                        sample,
                                    )),
                            ),
                    ),
            )
            .when(overflows || open, |block| {
                block.child(
                    div().pl(ch_width + px(8.)).child(
                        Button::new(format!("execute-command-toggle-{tool_id}"))
                            .text()
                            .h_auto()
                            .px_0()
                            .font_family(cx.theme().font_family.clone())
                            .accessibility_label(toggle_label)
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .text_size(self.ui_text(12.))
                                    .font_weight(gpui::FontWeight::NORMAL)
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(toggle_label)
                                    .child(chevron),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                toggle_scroll.set_offset(point(px(0.), px(0.)));
                                this.toggle_tool_expansion(&key);
                                this.notify_transcript(cx);
                            })),
                    ),
                )
            })
    }

    pub(crate) fn composer(
        &self,
        content_width: Pixels,
        c: &ThemeColors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let empty = !self
            .session
            .messages
            .iter()
            .any(|message| message.role != pi_agent_core::Role::System);
        // Pi Desktop: draft composer is max-w-2xl; an existing conversation uses the
        // same responsive content column as the timeline (896px wide, then 1152px
        // once the 1280px status-panel breakpoint applies).
        let target_width = if empty {
            content_width.min(px(672.))
        } else {
            conversation_composer_width(content_width)
        };
        let compact = content_width < px(680.);
        let token_label = if compact {
            compact_token_count(self.tokens_used)
        } else {
            format!("{} tokens", self.tokens_used)
        };
        let mode_label = policy_mode_label(
            self.preferences.policy_profile,
            self.language == Language::Chinese,
        );
        let draft_text = self.input_state.read(cx).value().to_string();
        let active_slash_q = (!self.is_executing)
            .then(|| extract_active_slash_query(&draft_text))
            .flatten();
        let slash_suggestions: Vec<&'static slash_commands::SlashCommandSpec> = active_slash_q
            .map(|query| filter_slash_commands(query).into_iter().take(6).collect())
            .unwrap_or_default();
        let custom_slash_suggestions: Vec<pi_agent_core::CustomPromptTemplate> = active_slash_q
            .map(|query| {
                let q = query.trim().to_lowercase();
                self.custom_prompts
                    .iter()
                    .filter(|p| {
                        q.is_empty()
                            || p.name.to_lowercase().contains(&q)
                            || p.description.to_lowercase().contains(&q)
                    })
                    .take(5)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let mcp_slash_suggestions: Vec<(String, String, pi_agent_core::mcp::McpPromptDescriptor)> =
            active_slash_q
                .map(|query| {
                    let q = query.trim().to_lowercase();
                    self.mcp_manager
                        .all_prompts()
                        .into_iter()
                        .filter(|(server_id, server_name, p)| {
                            if q.is_empty() {
                                return true;
                            }
                            let cmd = format!("mcp:{}:{}", server_id, p.name).to_lowercase();
                            cmd.contains(&q)
                                || server_name.to_lowercase().contains(&q)
                                || p.name.to_lowercase().contains(&q)
                                || p.description.to_lowercase().contains(&q)
                        })
                        .take(6)
                        .collect()
                })
                .unwrap_or_default();
        let (
            skill_mention_token,
            skill_suggestions,
            file_mention_token,
            virtual_mention_suggestions,
            dynamic_at_suggestions,
            file_suggestions,
        ) = if !self.is_executing
            && slash_suggestions.is_empty()
            && custom_slash_suggestions.is_empty()
            && mcp_slash_suggestions.is_empty()
        {
            match mentions::extract_active_mention(&draft_text) {
                Some(mentions::ActiveMention::Skill { token_start, query }) => (
                    Some(token_start),
                    mentions::filter_skills(self.skill_registry.all(), query),
                    None,
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                ),
                Some(mentions::ActiveMention::File { token_start, query }) => {
                    let q_low = query.trim().to_lowercase();
                    let mut dyn_hits: Vec<(String, String)> = Vec::new();
                    let home = pi_agent_core::workspace_context::user_home_dir();
                    let extra_agent_dirs = self.active_plugin_agent_dirs();
                    let (subagents, _) =
                        pi_agent_core::workspace_context::discover_subagent_profiles_with_extra_dirs(
                            &self.workspace_dir,
                            home.as_deref(),
                            &extra_agent_dirs,
                        );
                    let is_zh = self.language == Language::Chinese;
                    for sa in subagents {
                        let tok = format!("@agent:{}", sa.name);
                        let sa_desc = sa.localized_description(is_zh);
                        if q_low.is_empty()
                            || tok.to_lowercase().contains(&q_low)
                            || sa_desc.to_lowercase().contains(&q_low)
                        {
                            dyn_hits.push((tok, sa_desc.to_string()));
                        }
                    }
                    for doc in &self.cached_docs {
                        let tok = format!("@doc:{}", doc.slug);
                        if q_low.is_empty() || tok.to_lowercase().contains(&q_low) || doc.title.to_lowercase().contains(&q_low) {
                            dyn_hits.push((tok, doc.title.clone()));
                        }
                    }
                    for (server_id, _server_name, res) in self.mcp_manager.all_resources() {
                        let tok = format!("@mcp:{}:{}", server_id, res.uri);
                        let desc = if res.name.is_empty() {
                            res.description
                        } else {
                            res.name
                        };
                        if q_low.is_empty()
                            || tok.to_lowercase().contains(&q_low)
                            || desc.to_lowercase().contains(&q_low)
                        {
                            dyn_hits.push((tok, desc));
                        }
                    }
                    for sym in mentions::filter_workspace_symbols(&self.workspace_symbols, query) {
                        let tok = format!("@sym:{}:{}:{}", sym.file_path, sym.line, sym.name);
                        let desc = format!("{} {} ({}:{})", sym.kind, sym.name, sym.file_path, sym.line);
                        dyn_hits.push((tok, desc));
                    }
                    dyn_hits.truncate(8);
                    (
                        None,
                        Vec::new(),
                        Some(token_start),
                        mentions::filter_virtual_mentions(query),
                        dyn_hits,
                        mentions::filter_workspace_files(&self.workspace_files, query),
                    )
                }
                None => (None, Vec::new(), None, Vec::new(), Vec::new(), Vec::new()),
            }
        } else {
            (None, Vec::new(), None, Vec::new(), Vec::new(), Vec::new())
        };
        let model_label = if empty && self.model_identifier.is_empty() {
            self.tr("管理模型", "Manage Models").to_string()
        } else {
            self.current_model()
        };
        // Both column modes spend 32px on gutters and 26px on shell padding/border.
        let surface_width = if empty {
            target_width.min((content_width - px(32.)).max(px(0.)))
        } else {
            target_width - px(32.)
        };
        let is_zh = self.language == Language::Chinese;
        let reasoning_label = if is_zh {
            self.preferences.reasoning_effort.label_zh()
        } else {
            self.preferences.reasoning_effort.label_en()
        };
        let plan_active = self.is_plan_mode_active();
        let show_plan_approve_bar = plan_active
            && !self.is_executing
            && self
                .session
                .messages
                .iter()
                .any(|m| m.role == pi_agent_core::Role::Assistant);
        let plan_pill_width = if toolbar_mode_extra_fits(surface_width) {
            px(148.)
        } else {
            px(64.)
        };
        let toolbar_fit = composer_toolbar::fit(
            (surface_width - px(26.) - plan_pill_width).max(px(0.)),
            shaped_text_width(
                window,
                mode_label,
                self.ui_text(14.),
                gpui::FontWeight::NORMAL,
            ),
            shaped_text_width(
                window,
                &model_label,
                self.ui_text(14.),
                gpui::FontWeight::NORMAL,
            ),
            (self.tokens_used > 0).then(|| {
                shaped_text_width(
                    window,
                    &token_label,
                    self.ui_text(12.),
                    gpui::FontWeight::NORMAL,
                )
            }),
            self.is_executing,
        );
        let attached_skills = self.active_draft_skills().to_vec();
        let attached_files = self.active_draft_files().to_vec();
        let attached_images = self.active_draft_images().to_vec();
        let composer_inspect_hint = self.tr("点击查看说明", "Click to view instructions");
        let composer_remove_label = self.tr("移除技能", "Remove skill");
        let composer_remove_file_label = self.tr("移除文件", "Remove file");
        let composer_remove_image_label = self.tr("移除图片", "Remove image");
        let composer_busy = self.is_executing;
        let voice_recording = matches!(self.voice_status, voice_input::VoiceStatus::Recording);
        let voice_transcribing =
            matches!(self.voice_status, voice_input::VoiceStatus::Transcribing);
        let voice_icon = if voice_recording {
            Glyph::MicOff
        } else {
            Glyph::Mic
        };
        let voice_label = if voice_recording {
            self.tr("停止语音输入", "Stop voice input")
        } else if voice_transcribing {
            self.tr("正在转写", "Transcribing")
        } else {
            self.tr("语音输入", "Voice input")
        };
        let user_question_card = self.active_pending_question().map(|pq| {
            let sid_submit = self.session.id.clone();
            let sid_cancel = self.session.id.clone();
            let is_zh = self.language == Language::Chinese;
            div()
                .id(format!("uq-card-{}", pq.id))
                .w(target_width)
                .max_w_full()
                .mb(px(8.))
                .p(px(12.))
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(c.link))
                .bg(rgb(c.card_bg))
                .v_flex()
                .gap(px(8.))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(6.))
                        .child(Icon::new(Glyph::MessageCircle).size(px(15.)).text_color(rgb(c.link)))
                        .child(
                            div()
                                .font_medium()
                                .text_size(self.ui_text(13.))
                                .child(self.tr("请确认选择以继续", "Clarification requested")),
                        ),
                )
                .children(pq.questions.iter().enumerate().map(|(q_idx, q)| {
                    let chosen = pq.selections.get(q_idx);
                    div()
                        .v_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(self.ui_text(12.))
                                .font_medium()
                                .child(format!(
                                    "{}{}",
                                    q.question,
                                    if q.multi_select {
                                        if is_zh { " (可多选)" } else { " (multi-select)" }
                                    } else {
                                        ""
                                    }
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(6.))
                                .children(q.options.iter().enumerate().map(|(o_idx, opt)| {
                                    let is_selected =
                                        chosen.is_some_and(|set| set.contains(&opt.label));
                                    let lbl = opt.label.clone();
                                    let lbl_click = opt.label.clone();
                                    let sid_opt = self.session.id.clone();
                                    let mut btn = Button::new(format!("uq-opt-{q_idx}-{o_idx}"))
                                        .ghost()
                                        .small()
                                        .selected(is_selected)
                                        .border_1()
                                        .border_color(rgba(c.card_border))
                                        .child(lbl);
                                    if let Some(desc) = &opt.description {
                                        btn = btn.tooltip(desc.clone());
                                    }
                                    btn.on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_user_question_option(
                                            &sid_opt,
                                            q_idx,
                                            lbl_click.clone(),
                                            cx,
                                        );
                                    }))
                                })),
                        )
                }))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().flex_1().child(Input::new(&self.user_question_input).h(px(30.))))
                        .child(
                            Button::new("uq-cancel")
                                .ghost()
                                .small()
                                .child(self.tr("取消", "Cancel"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.cancel_user_question(&sid_cancel, cx);
                                })),
                        )
                        .child(
                            Button::new("uq-submit")
                                .primary()
                                .small()
                                .child(self.tr("确认提交", "Submit Answer"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.submit_user_question_response(&sid_submit, window, cx);
                                })),
                        ),
                )
        });

        composer_dock(empty)
            .children(self.approval_card(target_width, empty, c, cx))
            .children(user_question_card)
            .children(self.run_notice(target_width, empty, c, cx))
            .when_some(
                self.follow_up_queues
                    .get(&self.session.id)
                    .filter(|q| !q.is_empty())
                    .cloned(),
                |dock, items| {
                    dock.child(
                        div()
                            .w(target_width)
                            .max_w_full()
                            .mb(px(6.))
                            .p(px(8.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(rgb(c.card_bg))
                            .v_flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_semibold()
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(format!(
                                        "{} ({})",
                                        self.tr("待执行后续指令队列", "Queued Follow-Up Prompts"),
                                        items.len()
                                    )),
                            )
                            .children(items.into_iter().map(|item| {
                                let id_mode = item.id.clone();
                                let id_up = item.id.clone();
                                let id_down = item.id.clone();
                                let id_run = item.id.clone();
                                let id_del = item.id.clone();
                                let is_steer = item.mode == desktop_state::QueuedPromptMode::SteerNow;
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(4.))
                                    .px(px(6.))
                                    .py(px(3.))
                                    .rounded(px(6.))
                                    .bg(rgba(c.card_user_bg))
                                    .child(
                                        Button::new(format!("q-mode-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .selected(is_steer)
                                            .child(if is_steer { "Steer" } else { "Next" })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_queue_item_mode(&id_mode, cx);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.))
                                            .child(item.text),
                                    )
                                    .child(
                                        Button::new(format!("q-up-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .child("↑")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.move_queue_item(&id_up, -1, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("q-down-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .child("↓")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.move_queue_item(&id_down, 1, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("q-run-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .child("▶")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.run_queue_item_now(&id_run, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("q-del-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .child("×")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.remove_queue_item(&id_del, cx);
                                            })),
                                    )
                            })),
                    )
                },
            )
            .when_some(self.ide_context.clone(), |dock, ctx| {
                let fname = ctx
                    .active_file
                    .as_deref()
                    .and_then(|p| std::path::Path::new(p).file_name())
                    .and_then(|n| n.to_str())
                    .unwrap_or("IDE")
                    .to_string();
                let line_part = match (ctx.selection_start_line, ctx.selection_end_line) {
                    (Some(a), Some(b)) if b >= a => format!("L{a}-{b}"),
                    _ => ctx
                        .cursor_line
                        .map(|l| format!("L{l}"))
                        .unwrap_or_default(),
                };
                let diag_count = ctx.diagnostics.len();
                let attached = self.ide_context_attached;
                let editor = if ctx.editor.trim().is_empty() {
                    "IDE".to_string()
                } else {
                    ctx.editor
                };
                dock.child(
                    div()
                        .w(target_width)
                        .max_w_full()
                        .mb(px(6.))
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(if attached {
                            rgb(c.link)
                        } else {
                            rgba(c.card_border)
                        })
                        .bg(rgb(c.card_bg))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            Button::new("ide-ctx-toggle")
                                .ghost()
                                .xsmall()
                                .child(format!(
                                    "{}: {} {} {} ({})",
                                    editor,
                                    fname,
                                    line_part,
                                    if diag_count > 0 {
                                        format!("· {diag_count} diag")
                                    } else {
                                        String::new()
                                    },
                                    if attached {
                                        self.tr("已附加", "Attached")
                                    } else {
                                        self.tr("未附加", "Muted")
                                    }
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_ide_context_attached(cx);
                                })),
                        )
                        .child(
                            Button::new("ide-ctx-clear")
                                .ghost()
                                .xsmall()
                                .child(Icon::new(Glyph::X).size(px(12.)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clear_ide_context(cx);
                                })),
                        ),
                )
            })
            .child({
                let xray = self.compute_context_xray_breakdown(cx);
                let xray_open = self.context_xray_open;
                let active_rules = xray.instruction_items.iter().filter(|i| i.enabled).count();
                div()
                    .w(target_width)
                    .max_w_full()
                    .mb(px(6.))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(if xray_open {
                        rgb(c.link)
                    } else {
                        rgba(c.card_border)
                    })
                    .bg(rgb(c.card_bg))
                    .v_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                Button::new("ctx-xray-toggle")
                                    .ghost()
                                    .xsmall()
                                    .child(format!(
                                        "{}: ~{} tok · {} rules · {} hist",
                                        self.tr("上下文透视", "Context X-Ray"),
                                        xray.total_tokens,
                                        active_rules,
                                        xray.history_tokens
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_context_xray_action(cx);
                                    })),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        Button::new("ctx-xray-skills")
                                            .ghost()
                                            .xsmall()
                                            .selected(self.context_include_skills)
                                            .child(format!("Skills ~{}", xray.skills_tokens))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_context_skills_action(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("ctx-xray-mem")
                                            .ghost()
                                            .xsmall()
                                            .selected(self.context_include_memories)
                                            .child(format!("Mem ~{}", xray.memories_tokens))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_context_memories_action(cx);
                                            })),
                                    )
                                    .when(self.dlp_redacted_count > 0, |row| {
                                        row.child(
                                            div()
                                                .px(px(6.))
                                                .py(px(2.))
                                                .rounded(px(6.))
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(format!(
                                                    "🛡 DLP: {}",
                                                    self.dlp_redacted_count
                                                )),
                                        )
                                    }),
                            ),
                    )
                    .when(xray_open, |card| {
                        let deferred_preview = self.mcp_manager.deferred_stats_preview(
                            self.preferences
                                .mcp_deferred_loading
                                .then_some(pi_agent_core::DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD),
                        );
                        let summary_line = if deferred_preview.deferred_tools > 0 {
                            format!(
                                "System: ~{} tok · Tools Schema: ~{} tok (MCP Deferred -~{} tok / {} tools) · IDE: ~{} tok · History: ~{} tok",
                                xray.system_tokens,
                                xray.tools_tokens,
                                deferred_preview.estimated_tokens_saved,
                                deferred_preview.deferred_tools,
                                xray.ide_tokens,
                                xray.history_tokens
                            )
                        } else {
                            format!(
                                "System: ~{} tok · Tools Schema: ~{} tok · IDE: ~{} tok · History: ~{} tok",
                                xray.system_tokens,
                                xray.tools_tokens,
                                xray.ide_tokens,
                                xray.history_tokens
                            )
                        };
                        card.child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(summary_line),
                        )
                        .when(!xray.instruction_items.is_empty(), |card| {
                            card.child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .children(xray.instruction_items.into_iter().enumerate().map(
                                        |(idx, item)| {
                                            let lbl = item.label.clone();
                                            Button::new(format!("ctx-xray-rule-{idx}"))
                                                .ghost()
                                                .xsmall()
                                                .selected(item.enabled)
                                                .child(format!(
                                                    "{} {} (~{})",
                                                    if item.enabled { "[x]" } else { "[ ]" },
                                                    item.label,
                                                    item.tokens
                                                ))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_instruction_label_action(
                                                        lbl.clone(),
                                                        cx,
                                                    );
                                                }))
                                        },
                                    )),
                            )
                        })
                    })
            })
            .when(self.editing_message_id.is_some(), |dock| {
                dock.child(
                    div()
                        .w(target_width)
                        .max_w_full()
                        .mb(px(6.))
                        .px(px(12.))
                        .py(px(6.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(rgb(c.link))
                        .bg(rgb(c.card_bg))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .text_size(self.ui_text(12.))
                                .text_color(rgb(c.text_primary))
                                .child(self.tr(
                                    "正在编辑历史消息，发送后将分叉重跑该节点。",
                                    "Editing message — sending will create a sibling branch.",
                                )),
                        )
                        .child(
                            Button::new("edit-rewind-toggle")
                                .ghost()
                                .small()
                                .selected(self.editing_rewind_files)
                                .child(self.tr("回滚该轮文件", "Rewind files"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.editing_rewind_files = !this.editing_rewind_files;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("cancel-edit-msg")
                                .ghost()
                                .small()
                                .child(self.tr("取消", "Cancel"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.editing_message_id = None;
                                    this.input_state.update(cx, |i, cx| i.clean(window, cx));
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when_some(
                self.pending_mcp_elicitation.as_ref().map(|e| {
                    (
                        e.server_id.clone(),
                        e.message.clone(),
                        e.schema_preview.clone(),
                    )
                }),
                |dock, (srv, msg, schema)| {
                    dock.child(
                        div()
                            .w(target_width)
                            .max_w_full()
                            .mb(px(8.))
                            .p_3()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(rgb(c.link))
                            .bg(rgb(c.card_bg))
                            .v_flex()
                            .gap(px(6.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(self.ui_text(13.))
                                            .font_semibold()
                                            .child(format!("MCP Elicitation · {srv}")),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgb(c.text_primary))
                                    .child(msg),
                            )
                            .when(!schema.is_empty(), |card| {
                                card.child(
                                    div()
                                        .id("mcp-elicitation-schema-scroll")
                                        .max_h(px(80.))
                                        .overflow_y_scroll()
                                        .p(px(6.))
                                        .rounded(px(6.))
                                        .bg(rgba(c.card_user_bg))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(px(11.))
                                        .child(schema),
                                )
                            })
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(div().flex_1().child(Input::new(&self.mcp_elicitation_input)))
                                    .child(
                                        Button::new("mcp-elicit-accept")
                                            .primary()
                                            .small()
                                            .child(self.tr("提交", "Submit"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.respond_mcp_elicitation_action(
                                                    true, false, window, cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("mcp-elicit-decline")
                                            .ghost()
                                            .small()
                                            .child(self.tr("拒绝", "Decline"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.respond_mcp_elicitation_action(
                                                    false, false, window, cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("mcp-elicit-cancel")
                                            .ghost()
                                            .small()
                                            .child(self.tr("取消", "Cancel"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.respond_mcp_elicitation_action(
                                                    false, true, window, cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                },
            )
            .when_some(
                self.pending_mcp_sampling
                    .as_ref()
                    .map(|s| (s.server_id.clone(), s.prompt_preview.clone())),
                |dock, (srv, preview)| {
                    dock.child(
                        div()
                            .w(target_width)
                            .max_w_full()
                            .mb(px(8.))
                            .p_3()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(rgb(c.link))
                            .bg(rgb(c.card_bg))
                            .v_flex()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_semibold()
                                    .child(format!("MCP Sampling · {srv}")),
                            )
                            .child(
                                div()
                                    .id("mcp-sampling-preview-scroll")
                                    .max_h(px(90.))
                                    .overflow_y_scroll()
                                    .p(px(6.))
                                    .rounded(px(6.))
                                    .bg(rgba(c.card_user_bg))
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(px(11.))
                                    .child(preview),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("mcp-sampling-approve")
                                            .primary()
                                            .small()
                                            .child(self.tr("批准并调用模型", "Approve & Generate"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.respond_mcp_sampling_action(true, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("mcp-sampling-decline")
                                            .ghost()
                                            .small()
                                            .child(self.tr("拒绝", "Decline"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.respond_mcp_sampling_action(false, cx);
                                            })),
                                    ),
                            ),
                    )
                },
            )
            .when(show_plan_approve_bar, |dock| {
                dock.child(
                    div()
                        .w(target_width)
                        .max_w_full()
                        .mb(px(8.))
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgb(c.link))
                        .bg(rgb(c.card_bg))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(8.))
                                .min_w_0()
                                .child(
                                    Icon::new(Glyph::FileText)
                                        .size(px(15.))
                                        .text_color(rgb(c.link)),
                                )
                                .child(
                                    div()
                                        .text_size(self.ui_text(13.))
                                        .font_medium()
                                        .text_color(rgb(c.text_primary))
                                        .truncate()
                                        .child(self.tr(
                                            "只读计划模式：方案分析完成，可批准后自动执行",
                                            "Plan Mode (read-only): ready to approve and execute",
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .flex_shrink_0()
                                .child(
                                    Button::new("plan-revise-btn")
                                        .ghost()
                                        .small()
                                        .child(self.tr("提出修改意见", "Revise Plan"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.focus_composer(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("plan-exit-btn")
                                        .ghost()
                                        .small()
                                        .child(self.tr("退出计划", "Exit Plan"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_plan_mode(false, cx);
                                        })),
                                )
                                .child(
                                    Button::new("plan-approve-btn")
                                        .primary()
                                        .small()
                                        .child(self.tr("批准并执行", "Approve & Execute"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.approve_plan_and_execute(cx);
                                        })),
                                ),
                        ),
                )
            })
            .child(
                composer_column(target_width, empty)
                    .when(
                        !slash_suggestions.is_empty()
                            || !custom_slash_suggestions.is_empty()
                            || !mcp_slash_suggestions.is_empty(),
                        |col| {
                        let is_zh = self.language == Language::Chinese;
                        col.child(
                            div()
                                .id("slash-command-suggestions")
                                .w_full()
                                .mb(px(6.))
                                .p(px(4.))
                                .rounded(px(12.))
                                .border_1()
                                .border_color(rgba(c.settings_border))
                                .bg(rgb(c.card_bg))
                                .shadow_md()
                                .v_flex()
                                .gap(px(2.))
                                .children(slash_suggestions.into_iter().map(|spec| {
                                    let insert_cmd = format!("/{} ", spec.name);
                                    let summary = if is_zh {
                                        spec.summary_zh
                                    } else {
                                        spec.summary_en
                                    };
                                    Button::new(format!("slash-opt-{}", spec.name))
                                        .ghost()
                                        .small()
                                        .h_auto()
                                        .w_full()
                                        .px(px(8.))
                                        .py(px(6.))
                                        .rounded(px(8.))
                                        .justify_start()
                                        .child(
                                            div()
                                                .w_full()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(10.))
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .font_medium()
                                                        .text_size(self.ui_text(13.))
                                                        .text_color(rgb(c.text_primary))
                                                        .child(format!("/{}", spec.name)),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(self.ui_text(12.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(summary),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_size(self.ui_text(11.))
                                                        .text_color(rgba(c.foreground_subtlest))
                                                        .child(spec.usage),
                                                ),
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.input_state.update(cx, |input, cx| {
                                                input.set_value(insert_cmd.clone(), window, cx);
                                                input.focus(window, cx);
                                            });
                                            this.drafts
                                                .insert(this.session.id.clone(), insert_cmd.clone());
                                            cx.notify();
                                        }))
                                }))
                                .children(custom_slash_suggestions.into_iter().map(|tmpl| {
                                    let insert_cmd = format!("/{} ", tmpl.name);
                                    let tmpl_desc = tmpl.localized_description(is_zh).to_string();
                                    Button::new(format!("cslash-opt-{}", tmpl.name))
                                        .ghost()
                                        .small()
                                        .h_auto()
                                        .w_full()
                                        .px(px(8.))
                                        .py(px(6.))
                                        .rounded(px(8.))
                                        .justify_start()
                                        .child(
                                            div()
                                                .w_full()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(10.))
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .font_medium()
                                                        .text_size(self.ui_text(13.))
                                                        .text_color(rgb(c.link))
                                                        .child(format!("/{}", tmpl.name)),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(self.ui_text(12.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(tmpl_desc),
                                                ),
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.input_state.update(cx, |input, cx| {
                                                input.set_value(insert_cmd.clone(), window, cx);
                                                input.focus(window, cx);
                                            });
                                            this.drafts
                                                .insert(this.session.id.clone(), insert_cmd.clone());
                                            cx.notify();
                                        }))
                                }))
                                .children(mcp_slash_suggestions.into_iter().map(|(srv_id, srv_name, p)| {
                                    let cmd = format!("mcp:{srv_id}:{}", p.name);
                                    let insert_cmd = format!("/{cmd} ");
                                    let arg_hint: String = p
                                        .arguments
                                        .iter()
                                        .map(|a| {
                                            if a.required {
                                                format!("{}*=...", a.name)
                                            } else {
                                                format!("[{}=...]", a.name)
                                            }
                                        })
                                        .collect::<Vec<_>>()
                                        .join(" ");
                                    let desc_text = if p.description.trim().is_empty() {
                                        if arg_hint.is_empty() {
                                            p.name.clone()
                                        } else {
                                            arg_hint
                                        }
                                    } else if arg_hint.is_empty() {
                                        p.description.clone()
                                    } else {
                                        format!("{} · {}", p.description, arg_hint)
                                    };
                                    Button::new(format!("mcpslash-opt-{cmd}"))
                                        .ghost()
                                        .small()
                                        .h_auto()
                                        .w_full()
                                        .px(px(8.))
                                        .py(px(6.))
                                        .rounded(px(8.))
                                        .justify_start()
                                        .child(
                                            div()
                                                .w_full()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(10.))
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .font_medium()
                                                        .text_size(self.ui_text(13.))
                                                        .text_color(rgb(c.link))
                                                        .child(format!("/{cmd}")),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px(px(5.))
                                                        .py(px(1.))
                                                        .rounded(px(4.))
                                                        .bg(rgba(c.shortcut_bg))
                                                        .text_size(px(10.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(format!("MCP · {srv_name}")),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(self.ui_text(12.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(desc_text),
                                                ),
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.input_state.update(cx, |input, cx| {
                                                input.set_value(insert_cmd.clone(), window, cx);
                                                input.focus(window, cx);
                                            });
                                            this.drafts
                                                .insert(this.session.id.clone(), insert_cmd.clone());
                                            cx.notify();
                                        }))
                                })),
                        )
                    })
                    .when(!skill_suggestions.is_empty(), |col| {
                        let is_zh = self.language == Language::Chinese;
                        let token_start = skill_mention_token.unwrap_or(0);
                        let cleaned_draft =
                            mentions::strip_active_mention(&draft_text, token_start);
                        col.child(
                            div()
                                .id("skill-mention-suggestions")
                                .w_full()
                                .mb(px(6.))
                                .p(px(4.))
                                .rounded(px(12.))
                                .border_1()
                                .border_color(rgba(c.settings_border))
                                .bg(rgb(c.card_bg))
                                .shadow_md()
                                .v_flex()
                                .gap(px(2.))
                                .children(skill_suggestions.into_iter().map(|skill| {
                                    let skill_id = skill.id.clone();
                                    let name = skill.localized_name(is_zh).to_string();
                                    let desc = skill.localized_description(is_zh).to_string();
                                    let next_text = cleaned_draft.clone();
                                    Button::new(format!("skill-mention-opt-{}", skill.id))
                                        .ghost()
                                        .small()
                                        .h_auto()
                                        .w_full()
                                        .px(px(8.))
                                        .py(px(6.))
                                        .rounded(px(8.))
                                        .justify_start()
                                        .child(
                                            div()
                                                .w_full()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .min_w_0()
                                                .child(
                                                    Icon::new(Glyph::WandSparkles)
                                                        .size(px(14.))
                                                        .flex_shrink_0()
                                                        .text_color(rgba(c.foreground_subtle)),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .font_medium()
                                                        .text_size(self.ui_text(13.))
                                                        .text_color(rgb(c.text_primary))
                                                        .child(format!("${}", skill.id)),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(self.ui_text(12.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(format!("{name} · {desc}")),
                                                ),
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.input_state.update(cx, |input, cx| {
                                                input.set_value(next_text.clone(), window, cx);
                                                input.focus(window, cx);
                                            });
                                            this.drafts
                                                .insert(this.session.id.clone(), next_text.clone());
                                            this.attach_draft_skill_inline(skill_id.clone(), cx);
                                        }))
                                })),
                        )
                    })
                    .when(
                        !virtual_mention_suggestions.is_empty()
                            || !dynamic_at_suggestions.is_empty()
                            || !file_suggestions.is_empty(),
                        |col| {
                        let token_start = file_mention_token.unwrap_or(0);
                        let cleaned_draft =
                            mentions::strip_active_mention(&draft_text, token_start);
                        let is_zh = self.language == Language::Chinese;
                        col.child(
                            div()
                                .id("file-mention-suggestions")
                                .w_full()
                                .mb(px(6.))
                                .p(px(4.))
                                .rounded(px(12.))
                                .border_1()
                                .border_color(rgba(c.settings_border))
                                .bg(rgb(c.card_bg))
                                .shadow_md()
                                .v_flex()
                                .gap(px(2.))
                                .children(virtual_mention_suggestions.into_iter().enumerate().map(|(vidx, spec)| {
                                    let next_text = if cleaned_draft.is_empty() {
                                        format!("{} ", spec.token)
                                    } else {
                                        format!("{cleaned_draft}{} ", spec.token)
                                    };
                                    let lbl = if is_zh { spec.label_zh } else { spec.label_en };
                                    let desc = if is_zh { spec.desc_zh } else { spec.desc_en };
                                    Button::new(format!("v-mention-opt-{vidx}"))
                                        .ghost()
                                        .small()
                                        .h_auto()
                                        .w_full()
                                        .px(px(8.))
                                        .py(px(6.))
                                        .rounded(px(8.))
                                        .justify_start()
                                        .child(
                                            div()
                                                .w_full()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .min_w_0()
                                                .child(
                                                    Icon::new(Glyph::Sparkles)
                                                        .size(px(14.))
                                                        .flex_shrink_0()
                                                        .text_color(rgb(c.link)),
                                                )
                                                .child(
                                                    div()
                                                        .font_medium()
                                                        .text_size(self.ui_text(13.))
                                                        .child(lbl),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .truncate()
                                                        .text_size(self.ui_text(12.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(desc),
                                                ),
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.input_state.update(cx, |input, cx| {
                                                input.set_value(next_text.clone(), window, cx);
                                                input.focus(window, cx);
                                            });
                                            this.drafts.insert(this.session.id.clone(), next_text.clone());
                                            cx.notify();
                                        }))
                                }))
                                .children(dynamic_at_suggestions.into_iter().enumerate().map(|(didx, (tok, desc))| {
                                    let next_text = if cleaned_draft.is_empty() {
                                        format!("{tok} ")
                                    } else {
                                        format!("{cleaned_draft}{tok} ")
                                    };
                                    Button::new(format!("dyn-mention-opt-{didx}"))
                                        .ghost()
                                        .small()
                                        .h_auto()
                                        .w_full()
                                        .px(px(8.))
                                        .py(px(6.))
                                        .rounded(px(8.))
                                        .justify_start()
                                        .child(
                                            div()
                                                .w_full()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .min_w_0()
                                                .child(
                                                    Icon::new(Glyph::Sparkles)
                                                        .size(px(14.))
                                                        .flex_shrink_0()
                                                        .text_color(rgb(c.accent_green)),
                                                )
                                                .child(
                                                    div()
                                                        .font_medium()
                                                        .text_size(self.ui_text(13.))
                                                        .child(tok),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .truncate()
                                                        .text_size(self.ui_text(12.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(desc),
                                                ),
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.input_state.update(cx, |input, cx| {
                                                input.set_value(next_text.clone(), window, cx);
                                                input.focus(window, cx);
                                            });
                                            this.drafts.insert(this.session.id.clone(), next_text.clone());
                                            cx.notify();
                                        }))
                                }))
                                .children(file_suggestions.into_iter().enumerate().map(
                                    |(idx, rel_path)| {
                                        let rel = rel_path.to_string();
                                        let basename = rel_path
                                            .rsplit('/')
                                            .next()
                                            .unwrap_or(rel_path)
                                            .to_string();
                                        let next_text = cleaned_draft.clone();
                                        Button::new(format!("file-mention-opt-{idx}"))
                                            .ghost()
                                            .small()
                                            .h_auto()
                                            .w_full()
                                            .px(px(8.))
                                            .py(px(6.))
                                            .rounded(px(8.))
                                            .justify_start()
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(8.))
                                                    .min_w_0()
                                                    .child(
                                                        Icon::new(Glyph::FileText)
                                                            .size(px(14.))
                                                            .flex_shrink_0()
                                                            .text_color(rgba(c.foreground_subtle)),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .font_medium()
                                                            .text_size(self.ui_text(13.))
                                                            .text_color(rgb(c.text_primary))
                                                            .child(basename),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(self.ui_text(12.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(rel.clone()),
                                                    ),
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.input_state.update(cx, |input, cx| {
                                                    input.set_value(next_text.clone(), window, cx);
                                                    input.focus(window, cx);
                                                });
                                                this.drafts.insert(
                                                    this.session.id.clone(),
                                                    next_text.clone(),
                                                );
                                                this.attach_draft_file(rel.clone(), cx);
                                            }))
                                    },
                                )),
                        )
                    })
                    .rounded(px(16.))
                    .when(empty, |card| {
                        card.bg(if Theme::global(cx).is_dark() {
                            rgb(0x222222)
                        } else {
                            rgba(c.selected)
                        })
                        .shadow_xs()
                        .child(
                            composer_context_header().child(
                                self.project_menu(composer_workspace_button(
                                    projects::project_name(&self.workspace_dir),
                                    self.ui_text(14.), c,
                                )
                                    .custom(
                                        ButtonCustomVariant::new(cx)
                                            .color(rgba(0x00000000).into())
                                            .foreground(rgb(c.text_primary).into())
                                            .hover(rgba(c.workflow_node_hover).into())
                                            .active(rgba(c.workflow_node_hover).into()),
                                    )
                                    .tooltip(self.workspace_dir.display().to_string()), cx),
                            ),
                        )
                    })
                    .child(
                        composer_input_surface(c)
                            .id("composer-shell")
                            .track_focus(&self.input_state.read(cx).focus_handle(cx))
                            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                                let modifiers = event.keystroke.modifiers;
                                let key = event.keystroke.key.as_str();
                                if modifiers.alt && key == "up" {
                                    if this.recall_prompt_history_prev(window, cx) {
                                        cx.stop_propagation();
                                    }
                                    return;
                                }
                                if modifiers.alt && key == "down" {
                                    if this.recall_prompt_history_next(window, cx) {
                                        cx.stop_propagation();
                                    }
                                    return;
                                }
                                if !modifiers.control && !modifiers.platform && !modifiers.shift {
                                    let current = this.input_state.read(cx).value().to_string();
                                    let is_single_line = !current.contains('\n');
                                    let trimmed = current.trim_start();
                                    let popover_open = (trimmed.starts_with('/') && !trimmed.contains(char::is_whitespace))
                                        || current.rfind('@').is_some_and(|idx| !current[idx + 1..].contains(char::is_whitespace));
                                    if is_single_line && !popover_open {
                                        let handled = if key == "up"
                                            && (current.is_empty()
                                                || this.prompt_history_cursor.is_some())
                                        {
                                            this.recall_prompt_history_prev(window, cx)
                                        } else if key == "down"
                                            && this.prompt_history_cursor.is_some()
                                        {
                                            this.recall_prompt_history_next(window, cx)
                                        } else {
                                            false
                                        };
                                        if handled {
                                            cx.stop_propagation();
                                        }
                                    }
                                    if this.preferences.vim_composer_mode {
                                        if key == "escape" {
                                            this.vim_normal_mode = true;
                                            cx.notify();
                                        } else if this.vim_normal_mode {
                                            match key {
                                                "i" | "a" => {
                                                    this.vim_normal_mode = false;
                                                    cx.notify();
                                                    cx.stop_propagation();
                                                }
                                                "u" => {
                                                    let _ = this.undo_composer_draft(window, cx);
                                                    cx.stop_propagation();
                                                }
                                                _ => {}
                                            }
                                        }
                                    }
                                }
                            }))
                            .on_drop::<gpui::ExternalPaths>(cx.listener(
                                |this, paths: &gpui::ExternalPaths, _, cx| {
                                    this.attach_dropped_paths(paths.paths(), cx);
                                },
                            ))
                            .hover(|style| style.border_color(rgba(c.dock_border_active)))
                            .focus(|style| {
                                style
                                    .border_color(rgba(c.dock_border_active))
                                    .bg(rgb(c.dock_bg))
                            })
                            .when(self.prompt_library_open, |surface| {
                                let templates = self.custom_prompts.clone();
                                let selected_idx = self.prompt_selected_idx;
                                let selected_tmpl =
                                    selected_idx.and_then(|i| templates.get(i)).cloned();
                                surface.child(
                                    div()
                                        .w_full()
                                        .p_2()
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgba(c.card_border))
                                        .bg(rgb(c.card_bg))
                                        .v_flex()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .font_semibold()
                                                        .child(self.tr(
                                                            "团队共享提示词库 (.codex/prompts/*.md)",
                                                            "Team Prompt Library (.codex/prompts/*.md)",
                                                        )),
                                                )
                                                .child(
                                                    Button::new("prompt-lib-close")
                                                        .ghost()
                                                        .xsmall()
                                                        .child("×")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.prompt_library_open = false;
                                                            cx.notify();
                                                        })),
                                                ),
                                        )
                                        .when(!self.prompt_notice.is_empty(), |col| {
                                            col.child(
                                                div()
                                                    .text_size(px(10.))
                                                    .text_color(rgb(c.link))
                                                    .child(self.prompt_notice.clone()),
                                            )
                                        })
                                        .child(
                                            div()
                                                .h_flex()
                                                .flex_wrap()
                                                .gap(px(4.))
                                                .when(templates.is_empty(), |row| {
                                                    row.child(
                                                        div()
                                                            .text_size(px(10.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(self.tr(
                                                                "暂无提示词模板；可在下方将当前输入框保存为团队模板。",
                                                                "No templates yet; save the current composer prompt below.",
                                                            )),
                                                    )
                                                })
                                                .children(templates.iter().enumerate().map(
                                                    |(idx, tmpl)| {
                                                        let active = selected_idx == Some(idx);
                                                        let tag = match tmpl.source {
                                                            pi_agent_core::workspace_context::ProfileSource::Project => "Team",
                                                            _ => "User",
                                                        };
                                                        Button::new(format!("prompt-lib-item-{idx}"))
                                                            .ghost()
                                                            .xsmall()
                                                            .selected(active)
                                                            .child(format!("[{tag}] /{}", tmpl.name))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.select_prompt_library_template(
                                                                        idx,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                    },
                                                )),
                                        )
                                        .when_some(selected_tmpl, |col, tmpl| {
                                            col.child(
                                                div()
                                                    .p_2()
                                                    .rounded(px(6.))
                                                    .bg(rgba(c.card_user_bg))
                                                    .v_flex()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .text_size(px(10.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(tmpl.description),
                                                    )
                                                    .children(self.prompt_var_inputs.iter().map(
                                                        |(var_name, input_ent)| {
                                                            div()
                                                                .h_flex()
                                                                .items_center()
                                                                .gap(px(6.))
                                                                .child(
                                                                    div()
                                                                        .w(px(110.))
                                                                        .text_size(px(10.))
                                                                        .child(format!("{{{{{var_name}}}}}")),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .child(Input::new(input_ent).h(px(24.))),
                                                                )
                                                        },
                                                    ))
                                                    .child(
                                                        div().h_flex().justify_end().child(
                                                            Button::new("prompt-lib-insert")
                                                                .primary()
                                                                .xsmall()
                                                                .child(self.tr("插入输入框", "Insert into Composer"))
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.insert_selected_prompt_template(
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        ),
                                                    ),
                                            )
                                        })
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .child(
                                                    div()
                                                        .w(px(120.))
                                                        .child(Input::new(&self.prompt_new_name_input).h(px(24.))),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .child(Input::new(&self.prompt_new_desc_input).h(px(24.))),
                                                )
                                                .child(
                                                    Button::new("prompt-lib-save-team")
                                                        .outline()
                                                        .xsmall()
                                                        .child(self.tr("保存为团队模板", "Save to .codex/prompts"))
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            this.save_composer_as_team_prompt(window, cx);
                                                        })),
                                                ),
                                        ),
                                )
                            })
                            .when(
                                !attached_skills.is_empty()
                                    || !attached_files.is_empty()
                                    || !attached_images.is_empty(),
                                |surface| {
                                surface.child(
                                    div()
                                        .id("composer-attached-skills")
                                        .w_full()
                                        .min_w_0()
                                        .h_flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.))
                                        .children(attached_skills.iter().map(|skill_id| {
                                            let display_name = self.skill_display_name(skill_id);
                                            let inspect_id = skill_id.clone();
                                            let remove_id = skill_id.clone();
                                            let tooltip = format!(
                                                "{display_name} · {composer_inspect_hint}"
                                            );
                                            div()
                                                .id(format!("composer-skill-chip-{skill_id}"))
                                                .h(px(24.))
                                                .max_w(px(260.))
                                                .min_w_0()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .pl(px(8.))
                                                .pr(px(4.))
                                                .rounded_full()
                                                .border_1()
                                                .border_color(rgba(c.dock_border))
                                                .bg(rgba(c.card_user_bg))
                                                .child(
                                                    Button::new(format!(
                                                        "composer-skill-inspect-{skill_id}"
                                                    ))
                                                    .ghost()
                                                    .small()
                                                    .h(px(20.))
                                                    .p_0()
                                                    .min_w_0()
                                                    .tooltip(tooltip)
                                                    .accessibility_label(display_name.clone())
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .min_w_0()
                                                            .child(
                                                                Icon::new(Glyph::WandSparkles)
                                                                    .size(px(12.))
                                                                    .flex_shrink_0()
                                                                    .text_color(rgba(
                                                                        c.foreground_subtle,
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(self.ui_text(12.))
                                                                    .text_color(rgb(c.text_primary))
                                                                    .child(display_name),
                                                            ),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            if let Some(skill) = this
                                                                .skill_registry
                                                                .get(&inspect_id)
                                                                .cloned()
                                                            {
                                                                this.open_skill_detail(
                                                                    &skill, window, cx,
                                                                );
                                                            }
                                                        },
                                                    )),
                                                )
                                                .child(
                                                    Button::new(format!(
                                                        "composer-skill-remove-{skill_id}"
                                                    ))
                                                    .ghost()
                                                    .small()
                                                    .h(px(18.))
                                                    .w(px(18.))
                                                    .p_0()
                                                    .rounded_full()
                                                    .flex_shrink_0()
                                                    .tooltip(composer_remove_label)
                                                    .accessibility_label(composer_remove_label)
                                                    .disabled(composer_busy)
                                                    .child(
                                                        Icon::new(Glyph::X)
                                                            .size(px(12.))
                                                            .text_color(rgba(c.foreground_subtle)),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.detach_draft_skill(&remove_id, cx);
                                                        },
                                                    )),
                                                )
                                        }))
                                        .children(attached_files.iter().enumerate().map(
                                            |(idx, rel_path)| {
                                                let short_name = rel_path
                                                    .rsplit('/')
                                                    .next()
                                                    .unwrap_or(rel_path)
                                                    .to_string();
                                                let remove_path = rel_path.clone();
                                                let tooltip = rel_path.clone();
                                                div()
                                                    .id(format!("composer-file-chip-{idx}"))
                                                    .h(px(24.))
                                                    .max_w(px(260.))
                                                    .min_w_0()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .pl(px(8.))
                                                    .pr(px(4.))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(rgba(c.dock_border))
                                                    .bg(rgba(c.card_user_bg))
                                                    .tooltip(move |window, cx| {
                                                        gpui_kit::component::tooltip::Tooltip::new(
                                                            tooltip.clone(),
                                                        )
                                                        .build(window, cx)
                                                    })
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .min_w_0()
                                                            .child(
                                                                Icon::new(Glyph::FileText)
                                                                    .size(px(12.))
                                                                    .flex_shrink_0()
                                                                    .text_color(rgba(
                                                                        c.foreground_subtle,
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(self.ui_text(12.))
                                                                    .text_color(rgb(c.text_primary))
                                                                    .child(short_name),
                                                            ),
                                                    )
                                                    .child(
                                                        Button::new(format!(
                                                            "composer-file-remove-{idx}"
                                                        ))
                                                        .ghost()
                                                        .small()
                                                        .h(px(18.))
                                                        .w(px(18.))
                                                        .p_0()
                                                        .rounded_full()
                                                        .flex_shrink_0()
                                                        .tooltip(composer_remove_file_label)
                                                        .accessibility_label(
                                                            composer_remove_file_label,
                                                        )
                                                        .disabled(composer_busy)
                                                        .child(
                                                            Icon::new(Glyph::X)
                                                                .size(px(12.))
                                                                .text_color(rgba(
                                                                    c.foreground_subtle,
                                                                )),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.detach_draft_file(
                                                                    &remove_path,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                    )
                                            },
                                        ))
                                        .children(attached_images.iter().enumerate().filter_map(
                                            |(idx, img_att)| {
                                                let key =
                                                    format!("draft-img-{}-{idx}", self.session.id);
                                                let img_res =
                                                    self.cached_tool_image(&key, img_att)?;
                                                Some(
                                                    div()
                                                        .id(format!("composer-image-chip-{idx}"))
                                                        .relative()
                                                        .w(px(44.))
                                                        .h(px(44.))
                                                        .rounded(px(8.))
                                                        .overflow_hidden()
                                                        .border_1()
                                                        .border_color(rgba(c.dock_border))
                                                        .bg(rgb(c.card_bg))
                                                        .child(
                                                            gpui::img(gpui::ImageSource::Image(
                                                                img_res,
                                                            ))
                                                            .w_full()
                                                            .h_full()
                                                            .object_fit(gpui::ObjectFit::Cover),
                                                        )
                                                        .child(
                                                            Button::new(format!(
                                                                "composer-image-remove-{idx}"
                                                            ))
                                                            .ghost()
                                                            .small()
                                                            .w(px(16.))
                                                            .h(px(16.))
                                                            .p_0()
                                                            .rounded_full()
                                                            .bg(rgba(c.root_bg))
                                                            .absolute()
                                                            .top(px(2.))
                                                            .right(px(2.))
                                                            .tooltip(composer_remove_image_label)
                                                            .disabled(composer_busy)
                                                            .child(
                                                                Icon::new(Glyph::X)
                                                                    .size(px(10.))
                                                                    .text_color(rgb(
                                                                        c.text_primary
                                                                    )),
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.detach_draft_image(
                                                                        idx, cx,
                                                                    );
                                                                },
                                                            )),
                                                        ),
                                                )
                                            },
                                        )),
                                )
                            })
                            .child(
                                Textarea::new(&self.input_state)
                                    .appearance(false)
                                    .p_0()
                                    .min_h(px(28.))
                                    .max_h(px(160.))
                                    .text_size(self.ui_text(14.))
                                    .line_height(px(20.)),
                            )
                            .child(
                                composer_toolbar::row()
                                    .child(
                                        composer_toolbar::leading()
                                            .child(composer_toolbar::leading_content()
                                            .child(
                                                composer_toolbar::icon_button("composer-actions", Glyph::Plus)
                                                    .ghost()
                                                    .tooltip(self.tr("更多操作", "More actions"))
                                                    .accessibility_label(self.tr("更多操作", "More actions"))
                                                    .dropdown_menu_with_anchor(Anchor::BottomLeft, {
                                                        let app = cx.entity().downgrade();
                                                        let skills_label = self.tr("技能", "Skills");
                                                        let files_label =
                                                            self.tr("变更文件", "Changed files");
                                                        let compact_label = self.tr(
                                                            "压缩上下文 (/compact)",
                                                            "Compact context (/compact)",
                                                        );
                                                        let fork_label = self.tr(
                                                            "分叉会话 (/fork)",
                                                            "Fork session (/fork)",
                                                        );
                                                        let paste_img_label = self.tr(
                                                            "粘贴剪贴板图片 (⌘⇧V)",
                                                            "Paste image from clipboard",
                                                        );
                                                        let capture_img_label = self.tr(
                                                            "框选屏幕截图",
                                                            "Capture region screenshot",
                                                        );
                                                        let worktree_label = self.tr(
                                                            "新建 Worktree 隔离线程 (/worktree)",
                                                            "New Worktree thread (/worktree)",
                                                        );
                                                        let busy = self.is_executing;
                                                        move |menu, _, _| {
                                                            let skills_app = app.clone();
                                                            let files_app = app.clone();
                                                            let paste_app = app.clone();
                                                            let capture_app = app.clone();
                                                            let wt_app = app.clone();
                                                            let compact_app = app.clone();
                                                            let fork_app = app.clone();
                                                            menu.item(
                                                                PopupMenuItem::new(skills_label).on_click(
                                                                    move |_, _, cx| {
                                                                        let _ = skills_app.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.selected_nav =
                                                                                    "skills";
                                                                                cx.notify();
                                                                            },
                                                                        );
                                                                    },
                                                                ),
                                                            )
                                                            .item(
                                                                PopupMenuItem::new(files_label).on_click(
                                                                    move |_, window, cx| {
                                                                        let _ = files_app.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.toggle_review(window, cx)
                                                                            },
                                                                        );
                                                                    },
                                                                ),
                                                            )
                                                            .item(
                                                                PopupMenuItem::new(paste_img_label)
                                                                    .disabled(busy)
                                                                    .on_click(move |_, _, cx| {
                                                                        let _ = paste_app.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.paste_image_from_clipboard(cx);
                                                                            },
                                                                        );
                                                                    }),
                                                            )
                                                            .item(
                                                                PopupMenuItem::new(capture_img_label)
                                                                    .disabled(busy)
                                                                    .on_click(move |_, _, cx| {
                                                                        let _ = capture_app.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.capture_region_screenshot_to_composer(cx);
                                                                            },
                                                                        );
                                                                    }),
                                                            )
                                                            .item(
                                                                PopupMenuItem::new(worktree_label)
                                                                    .on_click(move |_, window, cx| {
                                                                        let _ = wt_app.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.new_worktree_conversation(window, cx);
                                                                            },
                                                                        );
                                                                    }),
                                                            )
                                                            .item(
                                                                PopupMenuItem::new(compact_label)
                                                                    .disabled(busy)
                                                                    .on_click(move |_, _, cx| {
                                                                        let _ = compact_app.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.compact_active_session(
                                                                                    None, cx,
                                                                                );
                                                                            },
                                                                        );
                                                                    }),
                                                            )
                                                            .item(
                                                                PopupMenuItem::new(fork_label)
                                                                    .disabled(busy)
                                                                    .on_click(
                                                                        move |_, window, cx| {
                                                                            let _ = fork_app.update(
                                                                                cx,
                                                                                |this, cx| {
                                                                                    this.fork_active_conversation(
                                                                                        window, cx,
                                                                                    );
                                                                                },
                                                                            );
                                                                        },
                                                                    ),
                                                            )
                                                        }
                                                    }),
                                            )
                                            .child(
                                                composer_toolbar::icon_button("voice-input", voice_icon)
                                                    .ghost()
                                                    .when(voice_recording, |button| button.secondary())
                                                    .disabled(voice_transcribing || self.audio_transcribing)
                                                    .tooltip(voice_label)
                                                    .accessibility_label(voice_label)
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.toggle_voice_input(window, cx)
                                                        },
                                                    )),
                                            )
                                            .child(
                                                composer_toolbar::button("audio-file-transcribe")
                                                    .ghost()
                                                    .disabled(self.audio_transcribing)
                                                    .tooltip(self.tr(
                                                        "离线转写音频文件 (.wav/.m4a/.mp3)",
                                                        "Transcribe audio file offline (.wav/.m4a/.mp3)",
                                                    ))
                                                    .child(if self.audio_transcribing {
                                                        self.tr("转写中...", "Transcribing...")
                                                    } else {
                                                        self.tr("音频转写", "Audio→Text")
                                                    })
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.transcribe_audio_file_action(
                                                                window, cx,
                                                            )
                                                        },
                                                    )),
                                            )
                                            .child(
                                                composer_toolbar::button("composer-approval")
                                                    .ghost()
                                                    .when(toolbar_fit.mode_compact, |button| {
                                                        button.w(px(28.)).p_0()
                                                    })
                                                    .child(composer_toolbar::mode_content(
                                                        mode_label, toolbar_fit.mode_compact,
                                                        self.ui_text(14.), c,
                                                    ))
                                                    .accessibility_label(mode_label)
                                                    .tooltip(mode_label)
                                                    .disabled(self.is_executing)
                                                    .dropdown_menu_with_anchor(
                                                        Anchor::BottomLeft,
                                                        {
                                                            let app = cx.entity().downgrade();
                                                            let current =
                                                                self.preferences.policy_profile;
                                                            let is_zh =
                                                                self.language == Language::Chinese;
                                                            move |mut menu, _, _| {
                                                                for profile in [
                                                                    pi_agent_core::PolicyProfile::CodexStrict,
                                                                    pi_agent_core::PolicyProfile::PiBalanced,
                                                                    pi_agent_core::PolicyProfile::PiUnrestricted,
                                                                ] {
                                                                    let app = app.clone();
                                                                    let label = policy_mode_label(
                                                                        profile, is_zh,
                                                                    );
                                                                    menu = menu.item(
                                                                        PopupMenuItem::new(label)
                                                                            .checked(
                                                                                current == profile,
                                                                            )
                                                                            .on_click(
                                                                                move |_, _, cx| {
                                                                                    let _ = app
                                                                                        .update(
                                                                                            cx,
                                                                                            |this,
                                                                                             cx| {
                                                                                                this.set_policy_profile(profile, cx);
                                                                                            },
                                                                                        );
                                                                                },
                                                                            ),
                                                                    );
                                                                }
                                                                menu
                                                            }
                                                        },
                                                    ),
                                            )
                                            .child(
                                                composer_toolbar::button("composer-plan-mode")
                                                    .ghost()
                                                    .when(plan_active, |b| {
                                                        b.border_color(rgb(c.link))
                                                            .bg(rgba(c.card_user_bg))
                                                    })
                                                    .tooltip(self.tr(
                                                        "计划模式（只读分析，先出方案再执行）⌘⇧P",
                                                        "Plan Mode (read-only analysis before execution)",
                                                    ))
                                                    .disabled(self.is_executing)
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .text_size(self.ui_text(12.))
                                                            .text_color(if plan_active {
                                                                gpui::Hsla::from(rgb(c.link))
                                                            } else {
                                                                gpui::Hsla::from(rgba(c.foreground_subtle))
                                                            })
                                                            .child(
                                                                Icon::new(Glyph::FileText)
                                                                    .size(px(14.)),
                                                            )
                                                            .when(
                                                                toolbar_mode_extra_fits(
                                                                    surface_width,
                                                                ),
                                                                |d| {
                                                                    d.child(self.tr("计划", "Plan"))
                                                                },
                                                            ),
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_plan_mode(cx);
                                                    })),
                                            )
                                            .child(
                                                composer_toolbar::button("reasoning-effort-picker")
                                                    .ghost()
                                                    .tooltip(self.tr(
                                                        "思考深度 (Reasoning Effort)",
                                                        "Reasoning Effort",
                                                    ))
                                                    .disabled(self.is_executing)
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .text_size(self.ui_text(12.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(
                                                                Icon::new(Glyph::Brain)
                                                                    .size(px(14.)),
                                                            )
                                                            .when(
                                                                toolbar_mode_extra_fits(
                                                                    surface_width,
                                                                ),
                                                                |d| d.child(reasoning_label),
                                                            ),
                                                    )
                                                    .dropdown_menu_with_anchor(
                                                        Anchor::BottomLeft,
                                                        {
                                                            let app = cx.entity().downgrade();
                                                            let current =
                                                                self.preferences.reasoning_effort;
                                                            move |mut menu, _, _| {
                                                                for effort in pi_agent_core::ReasoningEffort::ALL {
                                                                    let app = app.clone();
                                                                    let label = if is_zh {
                                                                        effort.label_zh()
                                                                    } else {
                                                                        effort.label_en()
                                                                    };
                                                                    menu = menu.item(
                                                                        PopupMenuItem::new(label)
                                                                            .checked(
                                                                                current == effort,
                                                                            )
                                                                            .on_click(
                                                                                move |_, _, cx| {
                                                                                    let _ = app.update(cx, |this, cx| {
                                                                                        this.set_reasoning_effort(effort, cx);
                                                                                    });
                                                                                },
                                                                            ),
                                                                    );
                                                                }
                                                                menu
                                                            }
                                                        },
                                                    ),
                                            )
                                            .child({
                                                let eff_sandbox = self.effective_sandbox_config();
                                                let sb_label = if is_zh {
                                                    eff_sandbox.mode.label_zh()
                                                } else {
                                                    eff_sandbox.mode.label_en()
                                                };
                                                let app = cx.entity().downgrade();
                                                let net_lbl = if eff_sandbox.allow_network {
                                                    self.tr("联网: 开", "Net: On")
                                                } else {
                                                    self.tr("联网: 关", "Net: Off")
                                                };
                                                composer_toolbar::button("composer-sandbox-mode")
                                                    .ghost()
                                                    .tooltip(self.tr("沙箱执行策略 (OS Sandbox)", "Execution Sandbox"))
                                                    .disabled(self.is_executing)
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .text_size(self.ui_text(11.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(sb_label),
                                                    )
                                                    .dropdown_menu_with_anchor(
                                                        Anchor::BottomLeft,
                                                        move |mut menu, _, _| {
                                                            for mode in pi_agent_core::SandboxMode::ALL {
                                                                let app = app.clone();
                                                                let lbl = if is_zh {
                                                                    mode.label_zh()
                                                                } else {
                                                                    mode.label_en()
                                                                };
                                                                menu = menu.item(
                                                                    PopupMenuItem::new(lbl)
                                                                        .checked(eff_sandbox.mode == mode)
                                                                        .on_click(move |_, _, cx| {
                                                                            let _ = app.update(cx, |this, cx| {
                                                                                this.set_sandbox_mode(mode, cx);
                                                                            });
                                                                        }),
                                                                );
                                                            }
                                                            let app_net = app.clone();
                                                            let next_net = !eff_sandbox.allow_network;
                                                            menu.item(
                                                                PopupMenuItem::new(net_lbl)
                                                                    .checked(eff_sandbox.allow_network)
                                                                    .on_click(move |_, _, cx| {
                                                                        let _ = app_net.update(cx, |this, cx| {
                                                                            this.set_sandbox_allow_network(next_net, cx);
                                                                        });
                                                                    }),
                                                            )
                                                        },
                                                    )
                                            }))
                                            .child(
                                                composer_toolbar::button("composer-best-of-n")
                                                    .ghost()
                                                    .selected(self.best_of_n > 1)
                                                    .disabled(self.is_executing)
                                                    .tooltip(self.tr(
                                                        "切换 Best-of-N 并行 Worktree 多方案竞技 (1x/2x/3x/4x)",
                                                        "Cycle Best-of-N parallel worktree arena (1x/2x/3x/4x)",
                                                    ))
                                                    .child(format!("×{}", self.best_of_n))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.best_of_n = match this.best_of_n {
                                                            1 => 2,
                                                            2 => 3,
                                                            3 => 4,
                                                            _ => 1,
                                                        };
                                                        cx.notify();
                                                    })),
                                            )
                                            .when(self.best_of_n > 1, |row| {
                                                row.child(
                                                    div().w(px(160.)).child(
                                                        Input::new(&self.arena_models_input).h(px(26.)),
                                                    ),
                                                )
                                            })
                                            .child(
                                                composer_toolbar::button("composer-prompt-library")
                                                    .ghost()
                                                    .selected(self.prompt_library_open)
                                                    .tooltip(self.tr(
                                                        "团队提示词库 (.codex/prompts/*.md) 与 {{var}} 动态填槽",
                                                        "Team Prompt Library (.codex/prompts/*.md) & {{var}} fill",
                                                    ))
                                                    .child(self.tr("模板库", "Prompts"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_prompt_library(cx);
                                                    })),
                                            ),
                                    )
                                    .child(
                                        composer_toolbar::trailing()
                                            .child(
                                                composer_toolbar::button("model-picker")
                                                    .ghost()
                                                    .pl(px(8.))
                                                    .pr(px(6.))
                                                    .when(toolbar_fit.model_compact, |button| {
                                                        button.px(px(6.))
                                                    })
                                                    .accessibility_label(
                                                        self.tr("选择模型", "Select model"),
                                                    )
                                                    .tooltip(model_label.clone())
                                                    .child(composer_toolbar::model_content(
                                                        model_label.clone(), toolbar_fit.model_compact,
                                                        self.ui_text(14.), c,
                                                    ))
                                                    .w(toolbar_fit.model_width)
                                                    .min_w_0()
                                                    .disabled(self.is_executing)
                                                    .dropdown_menu_with_anchor(
                                                        Anchor::BottomCenter,
                                                        {
                                                            let app = cx.entity().downgrade();
                                                            move |mut menu, _, cx| {
                                                                let snapshot = app.upgrade().map(|app| {
                                                                    let read = app.read(cx);
                                                                    let active_key = read
                                                                        .provider_registry
                                                                        .active_model()
                                                                        .map(|m| m.key.clone());
                                                                    let enabled_models = read
                                                                        .provider_registry
                                                                        .enabled_models();
                                                                    let existing_ids: std::collections::HashSet<String> = if !enabled_models.is_empty() {
                                                                        enabled_models
                                                                            .iter()
                                                                            .map(|m| m.model_id.clone())
                                                                            .collect()
                                                                    } else {
                                                                        MODELS
                                                                            .iter()
                                                                            .map(|(_, id)| (*id).to_string())
                                                                            .collect()
                                                                    };
                                                                    let items: Vec<(String, String)> = enabled_models
                                                                        .into_iter()
                                                                        .map(|m| {
                                                                            let src = read
                                                                                .provider_registry
                                                                                .source_label(&m.source);
                                                                            (
                                                                                m.key.clone(),
                                                                                format!("{} · {src}", m.display_name),
                                                                            )
                                                                        })
                                                                        .collect();
                                                                    let catalog_models: Vec<(String, String)> = read
                                                                        .codex_model_catalog
                                                                        .iter()
                                                                        .filter(|m| m.visibility.as_deref() != Some("hide"))
                                                                        .filter(|m| !existing_ids.contains(&m.slug))
                                                                        .take(24)
                                                                        .map(|m| (m.display_name.clone(), m.slug.clone()))
                                                                        .collect();
                                                                    (active_key, read.model_identifier.clone(), items, catalog_models)
                                                                });
                                                                if let Some((active_key, fallback_id, items, catalog_models)) = snapshot {
                                                                    if !items.is_empty() {
                                                                        for (key, label) in items {
                                                                            let app = app.clone();
                                                                            let checked = active_key.as_deref() == Some(key.as_str());
                                                                            menu = menu.item(
                                                                                PopupMenuItem::new(label)
                                                                                    .checked(checked)
                                                                                    .on_click(move |_, window, cx| {
                                                                                        let key = key.clone();
                                                                                        let _ = app.update(cx, |this, cx| {
                                                                                            this.select_managed_model(&key, window, cx);
                                                                                        });
                                                                                    }),
                                                                            );
                                                                        }
                                                                        if !catalog_models.is_empty() {
                                                                            menu = menu.item(PopupMenuItem::separator());
                                                                            for (name, id) in catalog_models {
                                                                                let app = app.clone();
                                                                                let model = id.clone();
                                                                                let display = name.clone();
                                                                                menu = menu.item(
                                                                                    PopupMenuItem::new(format!("{name} · Codex"))
                                                                                        .checked(fallback_id == id)
                                                                                        .on_click(move |_, window, cx| {
                                                                                            let _ = app.update(cx, |this, cx| {
                                                                                                this.select_codex_catalog_model(
                                                                                                    &model,
                                                                                                    &display,
                                                                                                    window,
                                                                                                    cx,
                                                                                                );
                                                                                            });
                                                                                        }),
                                                                                );
                                                                            }
                                                                        }
                                                                    } else {
                                                                        for (name, id) in MODELS {
                                                                            let app = app.clone();
                                                                            let model = id.to_string();
                                                                            menu = menu.item(
                                                                                PopupMenuItem::new(*name)
                                                                                    .checked(fallback_id == *id)
                                                                                    .on_click(move |_, window, cx| {
                                                                                        let _ = app.update(cx, |this, cx| {
                                                                                            if this.is_executing { return; }
                                                                                            this.model_identifier = model.clone();
                                                                                            this.preferences.model = model.clone();
                                                                                            this.persist_active_session();
                                                                                            this.settings_saved = false;
                                                                                            this.settings_model_input.update(cx, |input, cx| {
                                                                                                input.set_value(model.clone(), window, cx);
                                                                                            });
                                                                                            cx.notify();
                                                                                        });
                                                                                    }),
                                                                            );
                                                                        }
                                                                        for (name, id) in catalog_models {
                                                                            let app = app.clone();
                                                                            let model = id.clone();
                                                                            let display = name.clone();
                                                                            menu = menu.item(
                                                                                PopupMenuItem::new(format!("{name} (Codex)"))
                                                                                    .checked(fallback_id == id)
                                                                                    .on_click(move |_, window, cx| {
                                                                                        let _ = app.update(cx, |this, cx| {
                                                                                            this.select_codex_catalog_model(
                                                                                                &model,
                                                                                                &display,
                                                                                                window,
                                                                                                cx,
                                                                                            );
                                                                                        });
                                                                                    }),
                                                                            );
                                                                        }
                                                                    }
                                                                }
                                                                menu
                                                            }
                                                        },
                                                    ),
                                            )
                                            .child({
                                                let eff_model = self.effective_model_id();
                                                let ctx_usage = self.cached_context_usage(&eff_model);
                                                let pct = ctx_usage.usage_pct;
                                                let warn = pct >= 75;
                                                let bar_color = if warn {
                                                    rgb(c.workflow_error)
                                                } else {
                                                    rgb(c.link)
                                                };
                                                let fill_w = px(32. * (f32::from(pct) / 100.0).max(0.05));
                                                let tip = format!(
                                                    "{} / {} tokens ({pct}%) · ~${:.4} ({})",
                                                    compact_token_count(ctx_usage.estimated_tokens),
                                                    compact_token_count(ctx_usage.context_window),
                                                    ctx_usage.estimated_cost_usd,
                                                    self.tr("点击压缩", "Click to compact")
                                                );
                                                let _ = &token_label;
                                                Button::new("composer-context-usage")
                                                    .ghost()
                                                    .small()
                                                    .h(px(24.))
                                                    .px(px(6.))
                                                    .disabled(self.is_executing)
                                                    .tooltip(tip)
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(5.))
                                                            .child(
                                                                div()
                                                                    .w(px(32.))
                                                                    .h(px(5.))
                                                                    .rounded_full()
                                                                    .bg(rgba(c.card_border))
                                                                    .overflow_hidden()
                                                                    .child(
                                                                        div()
                                                                            .w(fill_w)
                                                                            .h_full()
                                                                            .bg(bar_color),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(self.ui_text(11.))
                                                                    .text_color(if warn {
                                                                        gpui::Hsla::from(rgb(c.workflow_error))
                                                                    } else {
                                                                        gpui::Hsla::from(rgba(c.foreground_subtle))
                                                                    })
                                                                    .child(format!("{pct}%")),
                                                            ),
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.compact_active_session(None, cx);
                                                    }))
                                            })
                                            .when(self.is_executing, |row| {
                                                let input_empty = self
                                                    .input_state
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .is_empty();
                                                row.child(
                                                    Button::new("steer-run")
                                                        .ghost()
                                                        .small()
                                                        .h(px(28.))
                                                        .px(px(8.))
                                                        .rounded(px(8.))
                                                        .disabled(input_empty)
                                                        .tooltip(self.tr(
                                                            "中途纠偏：立即注入当前运行循环",
                                                            "Steer: inject instruction into current turn",
                                                        ))
                                                        .child(
                                                            div()
                                                                .h_flex()
                                                                .items_center()
                                                                .gap(px(4.))
                                                                .text_size(self.ui_text(12.))
                                                                .child(Icon::new(Glyph::ArrowUp).size(px(13.)))
                                                                .child(self.tr("纠偏", "Steer")),
                                                        )
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            this.steer_active_run(window, cx);
                                                        })),
                                                )
                                                .child(
                                                    composer_toolbar::icon_button(
                                                        "enqueue",
                                                        Glyph::Plus,
                                                    )
                                                    .ghost()
                                                    .accessibility_label(self.tr("加入队列", "Queue message"))
                                                    .tooltip(self.tr("加入队列", "Queue message"))
                                                    .disabled(input_empty && attached_images.is_empty())
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.enqueue_follow_up_prompt(
                                                                desktop_state::QueuedPromptMode::AfterTurn,
                                                                window,
                                                                cx,
                                                            )
                                                        },
                                                    )),
                                                )
                                            })
                                            .child(if self.is_executing {
                                                composer_toolbar::icon_button("stop", Glyph::Square)
                                                    .secondary()
                                                    .accessibility_label(self.tr("停止", "Stop"))
                                                    .tooltip(self.tr("停止", "Stop"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.stop_run(cx)
                                                    }))
                                            } else {
                                                let dark = Theme::global(cx).is_dark();
                                                let brand_btn = if dark {
                                                    ButtonCustomVariant::new(cx)
                                                        .color(rgb(0xffffff).into())
                                                        .foreground(rgb(0x000000).into())
                                                        .hover(rgba(0xffffffcc).into())
                                                        .active(rgba(0xffffffe6).into())
                                                } else {
                                                    ButtonCustomVariant::new(cx)
                                                        .color(rgb(0x000000).into())
                                                        .foreground(rgb(0xffffff).into())
                                                        .hover(rgba(0x000000cc).into())
                                                        .active(rgba(0x000000e6).into())
                                                };
                                                composer_toolbar::icon_button("send", Glyph::ArrowUp)
                                                    .custom(brand_btn)
                                                    .accessibility_label(self.t().send_btn)
                                                    .tooltip(self.t().send_btn)
                                                    .disabled(
                                                        self.input_state
                                                            .read(cx)
                                                            .value()
                                                            .trim()
                                                            .is_empty()
                                                            && attached_images.is_empty(),
                                                    )
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.trigger_send(window, cx)
                                                        },
                                                    ))
                                            }),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn draft_suggested_prompts(
        &self,
        content_width: Pixels,
        c: &ThemeColors,
        outer_scroll: &ScrollHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.show_quick_actions {
            return None;
        }
        let target_width = content_width.min(px(672.));
        let scroll = window
            .use_keyed_state("draft-prompts-scroll", cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        let actions = DRAFT_SUGGESTED_PROMPTS
            .iter()
            .enumerate()
            .map(|(ordinal, item)| {
                let label = self.tr(item.label_zh, item.label_en);
                let prompt = self.tr(item.prompt_zh, item.prompt_en).to_string();
                let id: SharedString = format!("suggested-prompt-{}", item.id).into();
                draft_prompts::PromptAction {
                    id: id.clone(),
                    button: Button::new(id)
                        .tooltip(prompt.clone())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.input_state.update(cx, |input, cx| {
                                input.set_value(prompt.clone(), window, cx);
                            });
                            this.drafts.insert(this.session.id.clone(), prompt.clone());
                            this.persist_active_session();
                            this.focus_composer(window, cx);
                        })),
                    label,
                    glyph: item.glyph,
                    font_size: self.ui_text(14.),
                    colors: *c,
                    disabled: self.is_executing,
                    reduced_motion: self.preferences.reduced_motion,
                    ordinal,
                    scroll: scroll.clone(),
                    outer_scroll: outer_scroll.clone(),
                }
            });
        Some(
            draft_prompts::wrapper()
                .child(
                    draft_prompts::viewport(target_width)
                        .track_scroll(&scroll)
                        .child(draft_prompts::strip().children(actions)),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn goal_banner(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.task_states.get(&self.session.id)?;
        let goal = state.goal.as_ref()?;
        Some(
            div()
                .id("conversation-goal-banner")
                .w_full()
                .h_flex()
                .items_center()
                .gap_2()
                .px_3()
                .py(px(6.))
                .border_b_1()
                .border_color(rgba(c.dock_border))
                .bg(rgb(c.card_bg))
                .text_size(self.ui_text(12.))
                .child(
                    div()
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.tr("目标", "Goal")),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_color(rgb(c.text_primary))
                        .child(goal.objective.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgba(c.dock_border))
                        .px(px(6.))
                        .py(px(2.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(format!("{} · #{}", goal.status, goal.iteration)),
                )
                .child(
                    icon_button("goal-clear", self.tr("清除目标", "Clear goal"), Glyph::X)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(state) = this.task_states.get_mut(&this.session.id) {
                                state.goal = None;
                            }
                            this.persist_active_session();
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn draft_onboard_banner(
        &self,
        content_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.model_setup_notice(content_width, c, cx)
    }

    pub(crate) fn pending_recovery_banner(
        &self,
        content_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.task_states.get(&self.session.id)?;
        let pending_text = state.pending_recovery.clone()?;
        let empty = !self
            .session
            .messages
            .iter()
            .any(|message| message.role != pi_agent_core::Role::System);
        let retry_text = pending_text.clone();
        Some(
            recovery::wrapper(empty)
                .id("pending-command-recovery-banner")
                .role(Role::Status)
                .child(
                    recovery::column(content_width, empty).child(
                        recovery::surface(self.ui_text(14.), c)
                        .child(
                            recovery::message(self.tr(
                                "CLI 重启前已提交的输入没有进入对话",
                                "A command submitted before the CLI restarted did not enter the conversation.",
                            )),
                        )
                        .child(
                            recovery::resend_button(
                                self.tr("重新发送", "Resend"),
                                self.ui_text(14.),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(state) = this.task_states.get_mut(&this.session.id) {
                                    state.pending_recovery = None;
                                }
                                this.input_state.update(cx, |input, cx| {
                                    input.set_value(retry_text.clone(), window, cx);
                                });
                                this.drafts.insert(this.session.id.clone(), retry_text.clone());
                                this.persist_active_session();
                                this.focus_composer(window, cx);
                            })),
                        )
                        .child(
                            recovery::dismiss_button(
                                self.tr("忽略", "Dismiss"),
                                self.ui_text(14.),
                                c,
                                cx,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(state) = this.task_states.get_mut(&this.session.id) {
                                    state.pending_recovery = None;
                                }
                                this.persist_active_session();
                                cx.notify();
                            })),
                        ),
                    ),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn file_summary_panel(
        &self,
        message_id: &str,
        changes: &crate::task_state::TurnFileChanges,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = crate::file_summary::disclosure_key(&self.session.id, message_id);
        let open = self.expanded_tools.contains(&key);
        let focus = window
            .use_keyed_state(
                ElementId::Name(format!("{key}:focus").into()),
                cx,
                |_, cx| cx.focus_handle().tab_stop(true),
            )
            .read(cx)
            .clone();
        let count = changes.files_count();
        let focus_border: Hsla = rgba(c.dock_border_active).into();
        let focus_surface = rgb(c.card_bg);
        let additions = changes.total_additions();
        let deletions = changes.total_deletions();
        let mid_owned = key.clone();
        let (_, chevron_radians) = disclosure_motion(
            DisclosureMotionOptions {
                id: format!("{key}:chevron").into(),
                revealed: true,
                expanded: open,
                reduced_motion: self.preferences.reduced_motion,
                duration_ms: 150,
                ease: [0.4, 0., 0.2, 1.],
            },
            window,
            cx,
        );

        let count_label = if count == 1 {
            self.tr("1 个文件已修改", "1 file changed").to_string()
        } else {
            format!("{} {}", count, self.tr("个文件已修改", "files changed"))
        };

        div()
            .id(ElementId::Name(
                format!("file-summary-{}", message_id).into(),
            ))
            .w_full()
            .min_w_0()
            .rounded(px(12.))
            .border_1()
            .border_color(rgba(c.settings_border))
            .bg(rgb(c.card_bg))
            .overflow_hidden()
            .child(
                div()
                    .id(ElementId::Name(
                        format!("file-summary-header-{}", message_id).into(),
                    ))
                    .h(px(40.))
                    .px_2()
                    .h_flex()
                    .items_center()
                    .gap_3()
                    .hover(|s| s.bg(rgba(c.selected)))
                    .child(
                        div()
                            .id(ElementId::Name(format!("{key}:trigger").into()))
                            .track_focus(&focus)
                            .role(Role::Button)
                            .aria_label(self.tr("展开或收起文件摘要", "Toggle changed files"))
                            .aria_expanded(open)
                            .h_full()
                            .flex_1()
                            .px_1()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .cursor_pointer()
                            .focus_visible(move |style| {
                                style.bg(focus_surface).shadow(vec![BoxShadow::new(
                                    px(0.),
                                    px(0.),
                                    focus_border,
                                )
                                .blur_radius(px(0.))
                                .spread_radius(px(2.))])
                            })
                            .on_click(cx.listener({
                                let key = key.clone();
                                move |this, _, _, cx| {
                                    this.toggle_tool_expansion(&key);
                                    cx.stop_propagation();
                                    this.notify_transcript(cx);
                                }
                            }))
                            .child(
                                Icon::new(Glyph::ChevronRight)
                                    .size(px(14.))
                                    .flex_shrink_0()
                                    .text_color(rgba(c.foreground_subtlest))
                                    .rotate(gpui::radians(chevron_radians)),
                            )
                            .child(
                                div()
                                    .font_medium()
                                    .min_w_0()
                                    .text_size(self.ui_text(14.))
                                    .line_height(relative(1.5))
                                    .text_color(rgb(c.text_primary))
                                    .truncate()
                                    .child(count_label),
                            )
                            .when_some(
                                additions.zip(deletions),
                                |trigger, (additions, deletions)| {
                                    trigger.child(
                                        crate::file_summary::layout::counts(self.ui_text(14.))
                                            .child(
                                                div()
                                                    .text_color(rgb(c.accent_green))
                                                    .child(format!("+{additions}")),
                                            )
                                            .child(" ")
                                            .child(
                                                div()
                                                    .text_color(rgb(c.workflow_error))
                                                    .child(format!("-{deletions}")),
                                            ),
                                    )
                                },
                            ),
                    )
                    .child(div().h_flex().items_center().gap_2().child({
                        let task_state = self.task_states.get(&self.session.id);
                        let can_rewind = task_state.is_some_and(|s| s.can_rewind_turn(message_id));
                        let rewound = task_state.is_some_and(|s| s.is_turn_rewound(message_id));
                        if can_rewind {
                            let turn_id_for_rewind = message_id.to_string();
                            crate::file_summary::buttons::rewind_button(
                                ElementId::Name(format!("rewind-{}", mid_owned).into()),
                                self.tr("撤销", "Rewind"),
                                self.tr("撤销本轮文件修改", "Rewind file changes from this turn"),
                                self.ui_text(14.),
                                c,
                                self.is_executing,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.rewind_turn_files(&turn_id_for_rewind, cx);
                                },
                            ))
                        } else {
                            let label = if rewound {
                                self.tr("已撤销", "Rewound")
                            } else {
                                self.tr("撤销", "Rewind")
                            };
                            let accessible = if rewound {
                                self.tr("已撤销本轮变更", "Changes already rewound")
                            } else {
                                self.tr("撤销（暂不可用）", "Rewind (unavailable)")
                            };
                            crate::file_summary::buttons::unavailable_rewind_button(
                                ElementId::Name(format!("rewind-{}", mid_owned).into()),
                                label,
                                accessible,
                                self.ui_text(14.),
                                c,
                            )
                        }
                    })),
            )
            .when(open, |panel| {
                let items = changes.items.clone();
                let turn_can_revert_file = self
                    .task_states
                    .get(&self.session.id)
                    .is_some_and(|s| s.can_rewind_turn(message_id));
                panel.child(
                    div()
                        .border_t_1()
                        .border_color(rgba(c.settings_border))
                        .v_flex()
                        .children(items.into_iter().enumerate().map(|(idx, item)| {
                            let open_path = item.path.clone();
                            let revert_path = item.path.clone();
                            let revert_turn_id = message_id.to_string();
                            let p = std::path::Path::new(&item.path);
                            let file_name = p
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or(&item.path)
                                .to_string();
                            let parent_dir = p
                                .parent()
                                .and_then(|s| s.to_str())
                                .unwrap_or("")
                                .to_string();

                            crate::file_summary::layout::file_surface(c).child(
                                crate::file_summary::layout::file_row(self.ui_text(14.), c)
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_2()
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                crate::file_summary::layout::file_label()
                                                    .child(
                                                        Icon::new(Glyph::FileText)
                                                            .size(px(14.))
                                                            .flex_shrink_0()
                                                            .text_color(rgba(
                                                                c.foreground_subtlest,
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_medium()
                                                            .text_size(self.ui_text(14.))
                                                            .text_color(rgb(c.text_primary))
                                                            .min_w_0()
                                                            .truncate()
                                                            .child(file_name),
                                                    )
                                                    .when(!parent_dir.is_empty(), |d| {
                                                        d.child(
                                                            div()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_size(self.ui_text(14.))
                                                                .text_color(rgba(
                                                                    c.foreground_subtlest,
                                                                ))
                                                                .child(parent_dir),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                crate::file_summary::layout::counts(
                                                    self.ui_text(14.),
                                                )
                                                .gap(px(8.))
                                                .when_some(
                                                    item.additions.filter(|count| *count > 0),
                                                    |d, count| {
                                                        d.child(
                                                            div()
                                                                .text_color(rgb(c.accent_green))
                                                                .child(format!("+{count}")),
                                                        )
                                                    },
                                                )
                                                .when_some(
                                                    item.deletions.filter(|count| *count > 0),
                                                    |d, count| {
                                                        d.child(
                                                            div()
                                                                .text_color(rgb(c.workflow_error))
                                                                .child(format!("-{count}")),
                                                        )
                                                    },
                                                ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .when(turn_can_revert_file && !self.is_executing, |row| {
                                                let tid = revert_turn_id.clone();
                                                let fp = revert_path.clone();
                                                row.child(
                                                    Button::new(format!(
                                                        "revert-file-{}-{}",
                                                        mid_owned, idx
                                                    ))
                                                    .ghost()
                                                    .xsmall()
                                                    .tooltip(self.tr("仅回滚此文件", "Revert only this file"))
                                                    .child(self.tr("回滚", "Revert"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.revert_single_checkpoint_file_action(
                                                            tid.clone(),
                                                            fp.clone(),
                                                            cx,
                                                        );
                                                    })),
                                                )
                                            })
                                            .child(
                                                crate::file_summary::buttons::review_button(
                                                    ElementId::Name(
                                                        format!("review-file-{}-{}", mid_owned, idx).into(),
                                                    ),
                                                    self.tr("审查", "Review"),
                                                    self.ui_text(14.),
                                                    c,
                                                )
                                                .accessibility_label(format!(
                                                    "{} {}",
                                                    self.tr("审查", "Review"),
                                                    open_path
                                                ))
                                                .tooltip(open_path.clone())
                                                .on_click(
                                                    cx.listener({
                                                        let target_path = open_path;
                                                        move |this, _, window, cx| {
                                                            this.open_review_file(
                                                                target_path.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        }
                                                    }),
                                                ),
                                            ),
                                    ),
                            )
                        })),
                )
            })
            .into_any_element()
    }
    pub(crate) fn skill_source_label(&self, skill: &pi_agent_core::Skill) -> &'static str {
        let t = self.t();
        if skill.plugin_id.is_some() {
            t.skills_source_plugin
        } else if let Some(path) = &skill.source_path {
            if path.starts_with(self.active_workspace_dir()) {
                t.skills_source_workspace
            } else {
                t.skills_source_global
            }
        } else {
            t.skills_source_builtin
        }
    }

    fn skills(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t();
        let is_zh = self.language == Language::Chinese;
        let query = self
            .skill_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let skills: Vec<_> = self
            .skill_registry
            .all()
            .iter()
            .filter(|skill| {
                self.skill_category
                    .is_none_or(|category| skill.category == category)
            })
            .filter(|skill| {
                format!(
                    "{} {} {} {} {}",
                    skill.id, skill.name, skill.name_en, skill.description, skill.description_en
                )
                .to_lowercase()
                .contains(&query)
            })
            .collect();
        let home_dir = pi_agent_core::workspace_context::user_home_dir();
        let mut disk_skills = pi_agent_core::skills::discover_disk_skill_entries(
            &self.active_workspace_dir(),
            home_dir.as_deref(),
        );
        self.skill_i18n_cache
            .apply_to_disk_entries(&mut disk_skills);
        let untranslated_count = crate::skill_i18n::count_untranslated(
            self.skill_registry.all(),
            &self.skill_i18n_cache,
        );
        let source_pill = |label: &'static str| {
            div()
                .flex_shrink_0()
                .px(px(6.))
                .py(px(1.))
                .rounded(px(6.))
                .bg(rgba(c.card_user_bg))
                .text_size(px(10.))
                .text_color(rgba(c.foreground_subtle))
                .child(label)
        };
        let field_label = |label: &'static str| {
            div()
                .text_size(px(11.))
                .text_color(rgba(c.foreground_subtle))
                .child(label)
        };
        div()
            .id("skills-scroll")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .v_flex()
            .p_6()
            .gap_4()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(heading(t.skills_tools))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap_2()
                            .when(untranslated_count > 0 || self.skill_translate_busy, |row| {
                                let label = if self.skill_translate_busy {
                                    t.skills_translating_btn.to_string()
                                } else {
                                    format!("{} ({untranslated_count})", t.skills_translate_btn)
                                };
                                row.child(
                                    Button::new("translate-skills-btn")
                                        .secondary()
                                        .small()
                                        .disabled(self.skill_translate_busy)
                                        .child(label)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.translate_skills(None, cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("record-skill-toggle-btn")
                                    .secondary()
                                    .small()
                                    .selected(self.skill_record_open)
                                    .child(t.skills_record_btn)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.skill_record_open = !this.skill_record_open;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("new-skill-btn")
                                    .primary()
                                    .small()
                                    .child(t.skills_new_btn)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_new_skill_editor(window, cx);
                                    })),
                            ),
                    ),
            )
            .when(untranslated_count > 0 && !self.skill_translate_busy, |col| {
                col.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgba(c.card_user_bg))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(self.ui_text(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(t.skills_translate_hint),
                        )
                        .child(
                            Button::new("translate-skills-banner-btn")
                                .secondary()
                                .xsmall()
                                .child(format!("{} ({untranslated_count})", t.skills_translate_btn))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.translate_skills(None, cx);
                                })),
                        ),
                )
            })
            .when(self.skill_record_open, |col| {
                let recorded = pi_agent_core::extract_steps_from_session(&self.session);
                col.child(
                    div()
                        .p_4()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.card_bg))
                        .v_flex()
                        .gap_2()
                        .child(
                            div()
                                .text_size(self.ui_text(13.))
                                .font_semibold()
                                .child(format!(
                                    "{} ({} {})",
                                    t.skills_record_title,
                                    recorded.len(),
                                    t.skills_record_steps_unit
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(6.))
                                .child(div().w(px(180.)).child(Input::new(&self.skill_record_name_input)))
                                .child(div().flex_1().child(Input::new(&self.skill_record_desc_input)))
                                .child(
                                    Button::new("save-recorded-skill-btn")
                                        .primary()
                                        .small()
                                        .child(t.skills_record_save_btn)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.save_session_as_skill(window, cx);
                                        })),
                                ),
                        )
                        .children(recorded.into_iter().take(6).map(|st| {
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .truncate()
                                .child(format!("{}. {}", st.index, st.summary))
                        }))
                        .when(!self.skill_record_notice.is_empty(), |box_div| {
                            box_div.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(c.accent_green))
                                    .child(self.skill_record_notice.clone()),
                            )
                        }),
                )
            })
            .child(
                div()
                    .h_flex()
                    .gap(px(6.))
                    .child(div().flex_1().child(Input::new(&self.skill_github_input)))
                    .child(
                        Button::new("install-gh-skill-btn")
                            .secondary()
                            .small()
                            .child(t.skills_github_install_btn)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.install_skill_from_github_input(window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .p_3()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgba(c.card_border))
                    .bg(rgb(c.card_bg))
                    .v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_size(self.ui_text(13.))
                            .font_semibold()
                            .child(self.tr("从 GitHub 仓库发现与安装社区 SKILL.md", "Discover & Install Skills from GitHub Repo")),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(6.))
                            .child(div().flex_1().child(Input::new(&self.github_skill_repo_input)))
                            .child(
                                Button::new("scan-gh-skills-repo-btn")
                                    .primary()
                                    .small()
                                    .disabled(self.github_skill_busy)
                                    .child(if self.github_skill_busy {
                                        self.tr("扫描中...", "Scanning...")
                                    } else {
                                        self.tr("扫描 SKILL.md", "Scan Repo")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.search_github_skills_action(cx);
                                    })),
                            ),
                    )
                    .when(!self.github_skill_notice.is_empty(), |box_div| {
                        box_div.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(c.link))
                                .child(self.github_skill_notice.clone()),
                        )
                    })
                    .when(!self.github_skill_results.is_empty(), |box_div| {
                        box_div.children(self.github_skill_results.iter().take(12).enumerate().map(
                            |(idx, entry)| {
                                let install_entry = entry.clone();
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .px_2()
                                    .py_1()
                                    .rounded(px(6.))
                                    .bg(rgba(c.card_user_bg))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.))
                                            .child(format!("{}  ({})", entry.name, entry.path)),
                                    )
                                    .child(
                                        Button::new(format!("install-community-skill-{idx}"))
                                            .secondary()
                                            .xsmall()
                                            .disabled(self.github_skill_busy)
                                            .child(self.tr("一键安装", "Install"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.install_github_skill_action(
                                                    install_entry.clone(),
                                                    cx,
                                                );
                                            })),
                                    )
                            },
                        ))
                    }),
            )
            .child({
                let market_q = self
                    .marketplace_search_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_lowercase();
                let market_kind = self.marketplace_kind_filter;
                let existing_mcp_ids: std::collections::HashSet<&str> = self
                    .preferences
                    .mcp_servers
                    .iter()
                    .map(|s| s.id.as_str())
                    .collect();
                let existing_prompt_names: std::collections::HashSet<&str> = self
                    .custom_prompts
                    .iter()
                    .map(|p| p.name.as_str())
                    .collect();
                let existing_skill_ids: std::collections::HashSet<&str> = self
                    .skill_registry
                    .all()
                    .iter()
                    .map(|s| s.id.as_str())
                    .collect();
                let market_items: Vec<pi_agent_core::marketplace::MarketplaceItem> = self
                    .marketplace_index
                    .as_ref()
                    .map(|idx| {
                        idx.items
                            .iter()
                            .filter(|item| market_kind.is_none_or(|k| item.kind == k))
                            .filter(|item| {
                                if market_q.is_empty() {
                                    return true;
                                }
                                format!(
                                    "{} {} {} {} {} {} {}",
                                    item.id,
                                    item.name,
                                    item.name_zh,
                                    item.name_en,
                                    item.description_zh,
                                    item.description_en,
                                    item.tags.join(" ")
                                )
                                .to_lowercase()
                                .contains(&market_q)
                            })
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                let kind_tabs = [
                    (None, t.market_kind_all),
                    (
                        Some(pi_agent_core::marketplace::MarketplaceItemKind::Skill),
                        t.market_kind_skill,
                    ),
                    (
                        Some(pi_agent_core::marketplace::MarketplaceItemKind::Mcp),
                        t.market_kind_mcp,
                    ),
                    (
                        Some(pi_agent_core::marketplace::MarketplaceItemKind::Plugin),
                        t.market_kind_plugin,
                    ),
                    (
                        Some(pi_agent_core::marketplace::MarketplaceItemKind::Agent),
                        t.market_kind_agent,
                    ),
                    (
                        Some(pi_agent_core::marketplace::MarketplaceItemKind::Prompt),
                        t.market_kind_prompt,
                    ),
                ];

                div()
                    .p_4()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgba(c.card_border))
                    .bg(rgb(c.card_bg))
                    .v_flex()
                    .gap_2()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_semibold()
                                    .child(t.market_section_title),
                            )
                            .child(
                                Button::new("marketplace-refresh-btn")
                                    .secondary()
                                    .small()
                                    .disabled(self.marketplace_loading)
                                    .child(if self.marketplace_loading {
                                        t.market_refreshing_btn
                                    } else {
                                        t.market_refresh_btn
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_remote_marketplace(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(6.))
                            .child(div().flex_1().child(Input::new(&self.marketplace_repo_input)))
                            .child(div().flex_1().child(Input::new(&self.marketplace_search_input))),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(4.))
                            .children(kind_tabs.into_iter().enumerate().map(|(idx, (kind, label))| {
                                Button::new(format!("market-kind-{idx}"))
                                    .ghost()
                                    .xsmall()
                                    .selected(market_kind == kind)
                                    .child(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.marketplace_kind_filter = kind;
                                        cx.notify();
                                    }))
                            })),
                    )
                    .when(!self.marketplace_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.marketplace_notice.clone()),
                        )
                    })
                    .when(self.marketplace_index.is_none(), |col| {
                        col.child(
                            div()
                                .text_size(self.ui_text(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(t.market_empty_hint),
                        )
                    })
                    .when(!market_items.is_empty(), |col| {
                        col.child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(8.))
                                .children(market_items.into_iter().map(|item| {
                                    let iid = item.id.clone();
                                    let iname = item.localized_name(is_zh).to_string();
                                    let idesc = item.localized_description(is_zh).to_string();
                                    let icat = item.localized_category(is_zh).to_string();
                                    let kind_lbl = match item.kind {
                                        pi_agent_core::marketplace::MarketplaceItemKind::Skill => {
                                            t.market_kind_skill
                                        }
                                        pi_agent_core::marketplace::MarketplaceItemKind::Mcp => {
                                            t.market_kind_mcp
                                        }
                                        pi_agent_core::marketplace::MarketplaceItemKind::Plugin => {
                                            t.market_kind_plugin
                                        }
                                        pi_agent_core::marketplace::MarketplaceItemKind::Agent => {
                                            t.market_kind_agent
                                        }
                                        pi_agent_core::marketplace::MarketplaceItemKind::Prompt => {
                                            t.market_kind_prompt
                                        }
                                    };
                                    let installed = match item.kind {
                                        pi_agent_core::marketplace::MarketplaceItemKind::Mcp => {
                                            existing_mcp_ids.contains(item.id.as_str())
                                        }
                                        pi_agent_core::marketplace::MarketplaceItemKind::Prompt => {
                                            existing_prompt_names.contains(item.id.as_str())
                                        }
                                        pi_agent_core::marketplace::MarketplaceItemKind::Skill => {
                                            let slug_id = format!("workspace-{}", item.id);
                                            existing_skill_ids.contains(slug_id.as_str())
                                        }
                                        _ => false,
                                    };
                                    let installing = self
                                        .marketplace_installing_id
                                        .as_deref()
                                        .is_some_and(|id| id == iid);
                                    let item_install = item.clone();
                                    div()
                                        .w(px(280.))
                                        .p(px(10.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgba(c.settings_border))
                                        .bg(rgba(c.card_user_bg))
                                        .v_flex()
                                        .justify_between()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .v_flex()
                                                .gap(px(3.))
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
                                                                .text_size(self.ui_text(12.))
                                                                .font_semibold()
                                                                .child(iname),
                                                        )
                                                        .child(source_pill(kind_lbl)),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .line_height(px(16.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(idesc),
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
                                                        .text_size(px(10.))
                                                        .text_color(rgba(c.foreground_subtlest))
                                                        .truncate()
                                                        .child(if icat.is_empty() {
                                                            format!("v{}", item.version)
                                                        } else {
                                                            format!("{icat} · v{}", item.version)
                                                        }),
                                                )
                                                .child(
                                                    Button::new(format!("market-install-{iid}"))
                                                        .secondary()
                                                        .xsmall()
                                                        .selected(installed)
                                                        .disabled(
                                                            self.marketplace_installing_id
                                                                .is_some(),
                                                        )
                                                        .child(if installing {
                                                            "..."
                                                        } else if installed {
                                                            t.market_installed_btn
                                                        } else {
                                                            t.market_install_btn
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.install_marketplace_item(
                                                                    item_install.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                ),
                                        )
                                })),
                        )
                    })
            })
            .when(!self.skill_status_notice.is_empty(), |col| {
                col.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded(px(8.))
                        .bg(rgba(c.card_user_bg))
                        .text_size(self.ui_text(12.))
                        .child(self.skill_status_notice.clone()),
                )
            })
            .when(self.skill_editor_open, |col| {
                col.child(
                    div()
                        .p_4()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.card_bg))
                        .v_flex()
                        .gap_2()
                        .child(
                            div()
                                .text_size(self.ui_text(13.))
                                .font_semibold()
                                .child(t.skills_editor_title),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .w(px(160.))
                                        .v_flex()
                                        .gap(px(4.))
                                        .child(field_label(t.skills_editor_slug_label))
                                        .child(Input::new(&self.skill_slug_input)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .v_flex()
                                        .gap(px(4.))
                                        .child(field_label(t.skills_editor_name_label))
                                        .child(Input::new(&self.skill_name_input)),
                                ),
                        )
                        .child(
                            div()
                                .v_flex()
                                .gap(px(4.))
                                .child(field_label(t.skills_editor_name_en_label))
                                .child(Input::new(&self.skill_name_en_input)),
                        )
                        .child(
                            div()
                                .v_flex()
                                .gap(px(4.))
                                .child(field_label(t.skills_editor_desc_label))
                                .child(Input::new(&self.skill_desc_input)),
                        )
                        .child(
                            div()
                                .v_flex()
                                .gap(px(4.))
                                .child(field_label(t.skills_editor_desc_en_label))
                                .child(Input::new(&self.skill_desc_en_input)),
                        )
                        .child(
                            div()
                                .v_flex()
                                .gap(px(4.))
                                .child(field_label(t.skills_editor_body_label))
                                .child(Textarea::new(&self.skill_body_input)),
                        )
                        .child(
                            div()
                                .h_flex()
                                .justify_end()
                                .gap(px(6.))
                                .child(
                                    Button::new("cancel-skill-edit")
                                        .ghost()
                                        .small()
                                        .child(t.skills_editor_cancel)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.skill_editor_open = false;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("save-skill-edit")
                                        .primary()
                                        .small()
                                        .child(t.skills_editor_save)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.save_skill_from_editor(window, cx);
                                        })),
                                ),
                        ),
                )
            })
            .when(!disk_skills.is_empty(), |col| {
                col.child(
                    div()
                        .v_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(self.ui_text(13.))
                                .font_medium()
                                .child(format!("{} ({})", t.skills_disk_section, disk_skills.len())),
                        )
                        .child(
                            skills_list_surface(c).children(disk_skills.into_iter().enumerate().map(
                                |(idx, entry)| {
                                    let entry_edit = entry.clone();
                                    let del_path = entry.file_path.clone();
                                    let disk_name = entry.localized_name(is_zh).to_string();
                                    let disk_desc = entry.localized_description(is_zh).to_string();
                                    let scope_label = match entry.scope {
                                        pi_agent_core::skills::DiskSkillScope::Global => {
                                            t.skills_source_global
                                        }
                                        pi_agent_core::skills::DiskSkillScope::Workspace => {
                                            t.skills_source_workspace
                                        }
                                    };
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .px_4()
                                        .py_2()
                                        .when(idx > 0, |row| {
                                            row.border_t_1().border_color(rgba(c.settings_border))
                                        })
                                        .child(
                                            div()
                                                .v_flex()
                                                .min_w_0()
                                                .flex_1()
                                                .gap(px(2.))
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .truncate()
                                                                .text_size(self.ui_text(13.))
                                                                .font_medium()
                                                                .child(disk_name),
                                                        )
                                                        .child(source_pill(scope_label)),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .truncate()
                                                        .child(disk_desc),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(c.foreground_subtlest))
                                                        .truncate()
                                                        .child(entry.file_path.display().to_string()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .gap(px(4.))
                                                .child(
                                                    Button::new(format!("disk-skill-edit-{idx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .child(t.skills_edit)
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.open_edit_disk_skill(
                                                                    entry_edit.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new(format!("disk-skill-del-{idx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .child(Icon::new(Glyph::Trash).size(px(13.)))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.delete_disk_skill_entry(
                                                                del_path.clone(),
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        )
                                },
                            )),
                        ),
                )
            })
            .child(Input::new(&self.skill_search_input))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .h_flex()
                    .flex_wrap()
                    .gap_2()
                    .children(
                        [
                            (None, t.skills_cat_all),
                            (Some(SkillCategory::Office), t.skills_cat_office),
                            (Some(SkillCategory::Scientific), t.skills_cat_scientific),
                            (Some(SkillCategory::Financial), t.skills_cat_financial),
                            (Some(SkillCategory::General), t.skills_cat_core),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(index, (category, label))| {
                            action(format!("category-{index}"), label, Glyph::File)
                                .selected(self.skill_category == category)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.skill_category = category;
                                    cx.notify();
                                }))
                        }),
                    ),
            )
            .when(skills.is_empty(), |view| {
                view.child(div().child(t.skills_empty_match))
            })
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .h(px(28.))
                    .gap(px(6.))
                    .child(
                        div()
                            .font_medium()
                            .child(t.skills_all_section),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(skills.len().to_string()),
                    ),
            )
            .child(
                skills_list_surface(c).children(skills.into_iter().enumerate().map(
                    |(index, skill)| {
                        let name = skill.localized_name(is_zh).to_string();
                        let description = skill.localized_description(is_zh).to_string();
                        let source_badge = self.skill_source_label(skill);
                        let needs_translate = skill.needs_localization();
                        let attached = self.active_draft_skills().iter().any(|id| id == &skill.id);
                        let skill_id = skill.id.clone();
                        let translate_id = skill.id.clone();
                        let detail = skill.clone();
                        div()
                            .id(format!("skill-row-{}", skill.id))
                            .h_flex()
                            .items_center()
                            .min_w_0()
                            .gap_3()
                            .px_4()
                            .py_3()
                            .when(index > 0, |row| {
                                row.border_t_1()
                                    .border_color(rgba(c.settings_border).alpha(0.05))
                            })
                            .hover(|style| style.bg(rgba(c.hover)))
                            .child(
                                div()
                                    .size(px(36.))
                                    .flex_shrink_0()
                                    .rounded(px(12.))
                                    .bg(rgb(c.root_bg))
                                    .h_flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Icon::new(Glyph::WandSparkles)
                                            .size(px(16.))
                                            .text_color(rgba(c.foreground_subtle)),
                                    ),
                            )
                            .child(
                                Button::new(format!("skill-details-{}", skill.id))
                                    .ghost()
                                    .flex_1()
                                    .min_w_0()
                                    .h_auto()
                                    .p_0()
                                    .justify_start()
                                    .accessibility_label(format!(
                                        "{} · {}",
                                        name,
                                        t.skills_view_details
                                    ))
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .v_flex()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .text_size(px(14.))
                                                            .font_medium()
                                                            .child(name),
                                                    )
                                                    .child(source_pill(source_badge)),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(12.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(description),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_skill_detail(&detail, window, cx);
                                    })),
                            )
                            .when(needs_translate, |row| {
                                row.child(
                                    Button::new(format!("translate-skill-{}", skill.id))
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.skill_translate_busy)
                                        .child(t.skills_translate_single)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.translate_skills(Some(translate_id.clone()), cx);
                                        })),
                                )
                            })
                            .child({
                                let enabled = !self.disabled_skills.contains(&skill.id);
                                let toggle_id = skill.id.clone();
                                Button::new(format!("toggle-skill-enabled-{}", skill.id))
                                    .ghost()
                                    .xsmall()
                                    .selected(enabled)
                                    .child(if enabled {
                                        t.skills_enabled
                                    } else {
                                        t.skills_disabled
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_skill_enabled(&toggle_id, cx);
                                    }))
                            })
                            .child(
                                action(
                                    format!("use-{}", skill.id),
                                    if attached {
                                        t.skills_added
                                    } else {
                                        t.skills_use_in_task
                                    },
                                    if attached { Glyph::Check } else { Glyph::Plus },
                                )
                                .selected(attached)
                                .disabled(self.is_executing)
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        if attached {
                                            this.detach_draft_skill(&skill_id, cx);
                                        } else {
                                            this.attach_draft_skill(skill_id.clone(), window, cx);
                                        }
                                    },
                                )),
                            )
                    },
                )),
            )
            .into_any_element()
    }
    pub(crate) fn open_skill_detail(
        &self,
        skill: &pi_agent_core::skills::Skill,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = self.t();
        let chinese = self.language == Language::Chinese;
        let name = skill.localized_name(chinese).to_string();
        let description = skill.localized_description(chinese).to_string();
        let instructions = skill.localized_instructions(chinese);
        let examples = skill.cli_examples.clone();
        let id = skill.id.clone();
        let source_badge = self.skill_source_label(skill);
        let source_detail = if let Some(plugin_id) = &skill.plugin_id {
            format!("{source_badge} · {plugin_id}")
        } else if let Some(path) = &skill.source_path {
            format!("{source_badge} · {}", path.display())
        } else {
            source_badge.to_string()
        };
        let source_label = t.skills_detail_source;
        let description_label = t.skills_detail_description;
        let instructions_label = t.skills_detail_instructions;
        let examples_label = t.skills_detail_examples;
        // The native dialog has no usable caller-side height cap: its own
        // `max_h(viewport-based max_height)` is applied after the caller's
        // style. Bound the complete header+body frame from inside instead.
        // The 2px subtraction accounts for the native surface's 1px top and
        // bottom borders, so the full outer frame stays within the cap.
        let max_content_height = (window.viewport_size().height * 0.8).min(px(640.)) - px(2.);
        let theme = Theme::global(cx);
        let border = theme.colors.border;
        let subtle = theme.colors.muted_foreground;
        window.open_dialog(cx, move |dialog, window, _| {
            dialog
                .width((window.viewport_size().width - px(32.)).min(px(576.)))
                .p_0()
                .close_button(true)
                .keyboard(true)
                .content({
                    let name = name.clone();
                    let description = description.clone();
                    let instructions = instructions.clone();
                    let examples = examples.clone();
                    let id = id.clone();
                    let source_detail = source_detail.clone();
                    move |content, _, _| {
                        content
                            .max_h(max_content_height)
                            .min_h_0()
                            .gap_0()
                            .p_0()
                            .overflow_hidden()
                            .child(
                                gpui_kit::component::dialog::DialogTitle::new()
                                    .flex_shrink_0()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(16.))
                                    .pt(px(16.))
                                    .pb(px(12.))
                                    .border_b_1()
                                    .border_color(border)
                                    .text_size(px(16.))
                                    .line_height(px(24.))
                                    .font_semibold()
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .pr(px(32.))
                                            .truncate()
                                            .child(name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .id(format!("skill-detail-{id}"))
                                    .w_full()
                                    .flex_1()
                                    .min_h_0()
                                    .v_flex()
                                    .px(px(16.))
                                    .py(px(20.))
                                    .gap_4()
                                    .overflow_y_scroll()
                                    .child(
                                        div()
                                            .v_flex()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_medium()
                                                    .text_color(subtle)
                                                    .child(source_label),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(subtle)
                                                    .child(gpui_kit::base::SelectableText::new(
                                                        format!("skill-source-{id}"),
                                                        source_detail.clone(),
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .v_flex()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(px(14.))
                                                    .line_height(px(20.))
                                                    .font_medium()
                                                    .child(description_label),
                                            )
                                            .child(
                                                div()
                                                    .id(format!("skill-description-scroll-{id}"))
                                                    .max_h(px(160.))
                                                    .overflow_y_scroll()
                                                    .text_size(px(14.))
                                                    .line_height(px(22.75))
                                                    .text_color(subtle)
                                                    .child(gpui_kit::base::SelectableText::new(
                                                        format!("skill-description-{id}"),
                                                        description.clone(),
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .v_flex()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(px(14.))
                                                    .line_height(px(20.))
                                                    .font_medium()
                                                    .child(instructions_label),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(14.))
                                                    .line_height(px(20.))
                                                    .child(gpui_kit::base::SelectableText::new(
                                                        format!("skill-instructions-{id}"),
                                                        instructions.clone(),
                                                    )),
                                            ),
                                    )
                                    .when(!examples.is_empty(), |body| {
                                        body.child(
                                            div()
                                                .v_flex()
                                                .gap_3()
                                                .child(
                                                    div()
                                                        .text_size(px(14.))
                                                        .line_height(px(20.))
                                                        .font_medium()
                                                        .child(examples_label),
                                                )
                                                .children(examples.iter().enumerate().map(
                                                    |(index, example)| {
                                                        let ex_title = example.localized_title(chinese).to_string();
                                                        let ex_desc = example.localized_description(chinese).to_string();
                                                        div()
                                                    .v_flex()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_size(px(14.))
                                                            .line_height(px(20.))
                                                            .font_medium()
                                                            .child(ex_title),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(14.))
                                                            .line_height(px(20.))
                                                            .child(
                                                                gpui_kit::base::SelectableText::new(
                                                                    format!(
                                                                        "skill-example-{id}-{index}"
                                                                    ),
                                                                    example.command.clone(),
                                                                ),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(14.))
                                                            .line_height(px(20.))
                                                            .text_color(subtle)
                                                            .child(ex_desc),
                                                    )
                                                    },
                                                )),
                                        )
                                    }),
                            )
                    }
                })
        });
    }
    fn command_palette_overlay(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items = self.palette_items(cx);
        let selected_idx = if items.is_empty() {
            0
        } else {
            self.palette_selected.min(items.len() - 1)
        };
        div()
            .id("command-palette-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000066))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(80.))
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_command_palette(window, cx);
            }))
            .child(
                div()
                    .id("command-palette-card")
                    .w(px(580.))
                    .max_w(px(640.))
                    .max_h(px(480.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(rgba(c.card_border))
                    .bg(rgb(c.panel_bg))
                    .shadow_xl()
                    .v_flex()
                    .overflow_hidden()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .border_b_1()
                            .border_color(rgba(c.card_border))
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .child(Icon::new(Glyph::Search).size(px(15.)))
                            .child(div().flex_1().child(Input::new(&self.palette_query).h(px(34.))))
                            .child(
                                icon_button("close-palette", "Esc", Glyph::X)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_command_palette(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .id("command-palette-list")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_2()
                            .v_flex()
                            .gap_1()
                            .when(items.is_empty(), |col| {
                                col.child(
                                    div()
                                        .p_4()
                                        .text_size(self.ui_text(13.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(self.tr("没有匹配的结果", "No matching items")),
                                )
                            })
                            .children(items.into_iter().enumerate().map(|(idx, item)| {
                                let chosen = item.clone();
                                let is_sel = idx == selected_idx;
                                Button::new(format!("pal-item-{idx}-{}", item.id))
                                    .ghost()
                                    .small()
                                    .w_full()
                                    .h(px(44.))
                                    .px(px(10.))
                                    .rounded(px(8.))
                                    .selected(is_sel)
                                    .justify_start()
                                    .child(
                                        div()
                                            .w_full()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .v_flex()
                                                    .child(
                                                        div()
                                                            .text_size(self.ui_text(13.))
                                                            .font_medium()
                                                            .truncate()
                                                            .child(item.title),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(self.ui_text(11.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .truncate()
                                                            .child(item.subtitle),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .px(px(6.))
                                                    .py(px(2.))
                                                    .rounded(px(6.))
                                                    .bg(rgba(c.card_user_bg))
                                                    .text_size(px(10.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(item.badge),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_palette_item(chosen.clone(), window, cx);
                                    }))
                            })),
                    ),
            )
            .into_any_element()
    }

    fn automations_view(
        &self,
        window: &Window,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let unread_inbox = self
            .automation_inbox
            .iter()
            .filter(|i| !i.archived && i.unread)
            .count();
        let inbox_items: Vec<_> = self
            .automation_inbox
            .iter()
            .filter(|i| !i.archived)
            .cloned()
            .collect();
        let is_zh = self.language == Language::Chinese;
        let create = action(
            "create-automation",
            self.tr("新建自动化", "New automation"),
            Glyph::Plus,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.automations_tab = 0;
            this.edit_automation(None, window, cx);
        }));
        div()
            .id("automations-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .v_flex()
            .p_6()
            .gap_4()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(heading(self.t().automations))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("auto-tab-schedules")
                                    .ghost()
                                    .small()
                                    .selected(self.automations_tab == 0)
                                    .child(self.tr("定时规则", "Schedules"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.automations_tab = 0;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("auto-tab-inbox")
                                    .ghost()
                                    .small()
                                    .selected(self.automations_tab == 1)
                                    .child(if unread_inbox > 0 {
                                        format!("{} ({unread_inbox})", self.tr("收件箱", "Inbox"))
                                    } else {
                                        self.tr("收件箱", "Inbox").into()
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.automations_tab = 1;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("auto-tab-history")
                                    .ghost()
                                    .small()
                                    .selected(self.automations_tab == 2)
                                    .child(format!(
                                        "{} ({})",
                                        self.tr("运行历史", "History"),
                                        self.automation_runs.len()
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.automations_tab = 2;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("auto-import-codex-btn")
                                    .ghost()
                                    .small()
                                    .child(self.tr("从 ~/.codex 导入", "Import Codex"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.import_codex_automations(cx);
                                    })),
                            )
                            .child(
                                Button::new("auto-gh-secret-btn")
                                    .ghost()
                                    .small()
                                    .child(self.tr("同步 API Key 到 GitHub Secret", "Sync Secret to GitHub"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.push_active_api_secret_to_github(cx);
                                    })),
                            )
                            .child(create),
                    ),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr(
                        "支持间隔 / 每日 / 每周 / Cron 表达式；默认在独立 Git Worktree 后台执行，也可导出为 GitHub Actions YAML 实现关机后按计划运行。",
                        "Supports Interval / Daily / Weekly / Cron schedules; runs in an isolated Git Worktree or exports to GitHub Actions YAML for offline execution.",
                    )),
            )
            .when(!self.automation_gh_notice.is_empty(), |view| {
                view.child(
                    div()
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgba(c.card_user_bg))
                        .text_size(px(12.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.automation_gh_notice.clone()),
                )
            })
            .when(self.automations_tab == 1, |view| {
                if inbox_items.is_empty() {
                    return view.child(
                        div()
                            .h(px(180.))
                            .h_flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(16.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(rgb(c.root_bg))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr("收件箱暂无自动化结果", "Automation Inbox is empty")),
                    );
                }
                view.child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(format!(
                                    "{} · {} unread",
                                    inbox_items.len(),
                                    unread_inbox
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap_2()
                                .child(
                                    Button::new("inbox-mark-all-read")
                                        .ghost()
                                        .small()
                                        .disabled(unread_inbox == 0)
                                        .child(self.tr("全部标为已读", "Mark All Read"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.mark_all_inbox_read(cx);
                                        })),
                                )
                                .child(
                                    Button::new("inbox-archive-read")
                                        .ghost()
                                        .small()
                                        .child(self.tr("归档已读条目", "Archive Read"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.archive_read_inbox_items(cx);
                                        })),
                                ),
                        ),
                )
                .child(div().v_flex().gap_3().children(inbox_items.into_iter().map(|item| {
                    let open_id = item.id.clone();
                    let apply_id = item.id.clone();
                    let archive_id = item.id.clone();
                    let has_wt = item.worktree_path.is_some();
                    div()
                        .p_4()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(if item.unread { rgb(c.link) } else { rgba(c.card_border) })
                        .bg(rgb(c.card_bg))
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
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(div().font_semibold().child(item.automation_name.clone()))
                                        .child(
                                            div()
                                                .px(px(6.))
                                                .py(px(2.))
                                                .rounded_full()
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(11.))
                                                .child(item.status.clone()),
                                        )
                                        .when_some(item.worktree_branch.clone(), |r, br| {
                                            r.child(
                                                div()
                                                    .px(px(6.))
                                                    .py(px(2.))
                                                    .rounded_full()
                                                    .bg(rgba(c.card_user_bg))
                                                    .text_size(px(11.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(br),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap_1()
                                        .child(
                                            Button::new(format!("inbox-open-{}", item.id))
                                                .primary()
                                                .small()
                                                .child(self.tr("查看线程", "Open"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.open_inbox_item(&open_id, window, cx);
                                                })),
                                        )
                                        .when(has_wt, |r| {
                                            r.child(
                                                Button::new(format!("inbox-apply-{}", item.id))
                                                    .ghost()
                                                    .small()
                                                    .child(self.tr("应用变更", "Apply"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.apply_inbox_worktree(&apply_id, cx);
                                                    })),
                                            )
                                        })
                                        .child(
                                            Button::new(format!("inbox-arch-{}", item.id))
                                                .ghost()
                                                .small()
                                                .child(self.tr("归档", "Archive"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.archive_inbox_item(&archive_id, cx);
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .text_size(self.ui_text(13.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(item.summary),
                        )
                })))
            })
            .when(self.automations_tab == 2, |view| {
                if self.automation_runs.is_empty() {
                    return view.child(
                        div()
                            .h(px(180.))
                            .h_flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(16.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(rgb(c.root_bg))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr("暂无自动化执行历史", "No automation run history yet")),
                    );
                }
                view.child(div().v_flex().gap_2().children(self.automation_runs.iter().take(40).map(|rec| {
                    let rerun_id = rec.automation_id.clone();
                    let push_sid = rec.session_id.clone();
                    let has_worktree = self
                        .session_ref(&rec.session_id)
                        .and_then(|s| s.worktree_path.as_ref())
                        .is_some();
                    let ok = rec.status == "completed" || rec.status == "succeeded";
                    div()
                        .p_3()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.card_bg))
                        .v_flex()
                        .gap_1()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(6.))
                                                .bg(if ok {
                                                    rgba(0x16a34a28)
                                                } else {
                                                    rgba(0xe0313128)
                                                })
                                                .text_size(px(11.))
                                                .text_color(if ok {
                                                    rgb(c.accent_green)
                                                } else {
                                                    rgb(c.workflow_error)
                                                })
                                                .child(rec.status.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(self.ui_text(13.))
                                                .font_medium()
                                                .child(rec.automation_name.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(format!(
                                                    "{}s · {}+{}/tok · {}",
                                                    rec.duration_secs,
                                                    rec.input_tokens,
                                                    rec.output_tokens,
                                                    rec.cost_usd
                                                )),
                                        )
                                        .when(ok && has_worktree, |row| {
                                            row.child(
                                                Button::new(format!("push-auto-fix-{}", rec.id))
                                                    .secondary()
                                                    .xsmall()
                                                    .child(self.tr("推送修复分支", "Push Fix"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.push_pr_automation_fix(
                                                            push_sid.clone(),
                                                            cx,
                                                        );
                                                    })),
                                            )
                                        })
                                        .child(
                                            Button::new(format!("rerun-auto-{}", rec.id))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("重跑", "Rerun"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.run_automation_now(&rerun_id, cx);
                                                })),
                                        ),
                                ),
                        )
                        .when(!rec.diff_summary.is_empty(), |card| {
                            card.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtlest))
                                    .child(rec.diff_summary.clone()),
                            )
                        })
                        .when(!rec.summary.is_empty(), |card| {
                            card.child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(rec.summary.clone()),
                            )
                        })
                })))
            })
            .when(self.automations_tab == 0 && self.automation_form, |view| {
                view.child(
                    div()
                        .v_flex()
                        .gap_3()
                        .p_4()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.card_bg))
                        .child(automation_field(self.tr("名称", "Name"), &self.automation_name, c))
                        .child(
                            div().v_flex().gap(px(6.))
                                .child(div().text_size(px(14.)).line_height(px(20.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("任务或 $ 命令", "Task or $ command")))
                                .child(Textarea::new(&self.automation_prompt)
                                    .min_h(px(116.)).max_h(px(156.))
                                    .text_size(px(14.)).line_height(px(20.))
                                    .rounded(px(12.)).bg(rgb(c.dock_bg))
                                    .aria_label(self.tr("任务或 $ 命令", "Task or $ command"))),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .children([
                                    desktop_state::AutomationScheduleKind::Interval,
                                    desktop_state::AutomationScheduleKind::Daily,
                                    desktop_state::AutomationScheduleKind::Weekly,
                                    desktop_state::AutomationScheduleKind::Cron,
                                ].into_iter().map(|kind| {
                                    let lbl = if is_zh { kind.label_zh() } else { kind.label_en() };
                                    Button::new(format!("sched-kind-{kind:?}"))
                                        .ghost()
                                        .small()
                                        .selected(self.automation_schedule_kind == kind)
                                        .child(lbl)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.automation_schedule_kind = kind;
                                            cx.notify();
                                        }))
                                }))
                                .child(
                                    Button::new("auto-wt-toggle")
                                        .ghost()
                                        .small()
                                        .selected(self.automation_use_worktree)
                                        .child(self.tr("Worktree 隔离运行", "Worktree Isolated"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.automation_use_worktree = !this.automation_use_worktree;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("auto-reuse-thread-toggle")
                                        .ghost()
                                        .small()
                                        .selected(self.automation_reuse_thread)
                                        .child(self.tr("复用线程上下文", "Reuse Thread Context"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.automation_reuse_thread = !this.automation_reuse_thread;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .children(desktop_state::AutomationTriggerKind::ALL.into_iter().map(|tk| {
                                    let lbl = if is_zh { tk.label_zh() } else { tk.label_en() };
                                    Button::new(format!("trig-kind-{tk:?}"))
                                        .ghost()
                                        .xsmall()
                                        .selected(self.automation_trigger_kind == tk)
                                        .child(lbl)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.automation_trigger_kind = tk;
                                            cx.notify();
                                        }))
                                })),
                        )
                        .when(
                            self.automation_trigger_kind
                                != desktop_state::AutomationTriggerKind::Schedule,
                            |f| {
                                f.child(automation_field(
                                    self.tr("事件过滤词（分支 / 标签 / 路径）", "Event Filter (branch / label / path)"),
                                    &self.automation_trigger_filter_input,
                                    c,
                                ))
                            },
                        )
                        .when(
                            self.automation_schedule_kind == desktop_state::AutomationScheduleKind::Interval,
                            |f| {
                                f.child(automation_field(
                                    self.tr("间隔（分钟）", "Interval (minutes)"),
                                    &self.automation_minutes,
                                    c,
                                ))
                            },
                        )
                        .when(
                            self.automation_schedule_kind == desktop_state::AutomationScheduleKind::Cron,
                            |f| {
                                f.child(automation_field(
                                    self.tr("Cron 表达式（分 时 日 月 周，UTC）", "Cron (min hour dom mon dow, UTC)"),
                                    &self.automation_cron_input,
                                    c,
                                ))
                            },
                        )
                        .when(!self.automation_error.is_empty(), |view| {
                            view.child(
                                div()
                                    .text_color(rgb(c.workflow_error))
                                    .child(self.automation_error.clone()),
                            )
                        })
                        .child(
                            div()
                                .h_flex()
                                .gap_2()
                                .child(action(
                                    "save-automation",
                                    self.tr("保存", "Save"),
                                    Glyph::Check,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_automation(cx)
                                })))
                                .child(action(
                                    "cancel-automation",
                                    self.tr("取消", "Cancel"),
                                    Glyph::X,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.automation_form = false;
                                    cx.notify();
                                }))),
                        ),
                )
            })
            .when(self.automations_tab == 0 && self.automations.is_empty(), |view| {
                view.child(
                    div()
                        .h(px(226.))
                        .h_flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(16.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.root_bg))
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.tr("还没有自动化任务", "No automations yet")),
                )
            })
            .when(self.automations_tab == 0 && !self.automations.is_empty(), |view| {
                view.child(div().grid().grid_cols(automation_grid_columns(window.viewport_size().width)).gap_4()
                    .children(self.automations.iter().map(|job| {
                        let edit = job.id.clone();
                        let job_id = job.id.clone();
                        let app = cx.entity().downgrade();
                        let enabled = job.enabled;
                        let toggle_label = if enabled { self.tr("暂停", "Pause") } else { self.tr("启用", "Enable") };
                        let edit_label = self.tr("编辑", "Edit");
                        let run_label = self.tr("立即后台运行", "Run in Background");
                        let export_gh_label = self.tr(
                            "导出为 GitHub Actions YAML",
                            "Export GitHub Actions YAML",
                        );
                        let delete_label = self.tr("删除", "Delete");
                        let sched_text = match job.schedule_kind {
                            desktop_state::AutomationScheduleKind::Interval => {
                                automation_schedule_label(job.minutes, is_zh)
                            }
                            desktop_state::AutomationScheduleKind::Cron => {
                                format!("cron: {}", job.cron_expr)
                            }
                            other => if is_zh { other.label_zh() } else { other.label_en() }.into(),
                        };
                        div().relative().h(px(136.)).min_w_0()
                            .child(Button::new(format!("automation-{}", job.id)).custom(
                                gpui_kit::component::button::ButtonCustomVariant::new(cx)
                                    .color(rgb(c.root_bg).into())
                                    .hover(rgba(c.hover).into())
                                    .active(rgba(c.selected).into())
                            )
                                .w_full().h_full().min_w_0().p_3().rounded(px(12.))
                                .border_1().border_color(rgba(c.card_border))
                                .accessibility_label(format!("{} · {}", job.name, edit_label))
                                .child(div().w_full().h_full().min_w_0().v_flex().gap_3()
                                    .child(div().pr(px(48.)).truncate().text_size(px(14.)).line_height(px(20.)).font_medium().child(job.name.clone()))
                                    .child(div().h(px(40.)).min_h(px(40.)).overflow_hidden().whitespace_normal().text_size(px(14.)).line_height(px(20.)).text_color(rgba(c.foreground_subtle)).child(job.prompt.clone()))
                                    .child(div().h(px(24.)).h_flex().gap_2().min_w_0().text_size(px(13.)).text_color(rgba(c.foreground_subtle))
                                        .child(Icon::new(Glyph::Clock).size(px(15.)))
                                        .child(div().flex_1().min_w_0().truncate().child(sched_text))
                                        .when(job.use_worktree, |r| {
                                            r.child(div().rounded(px(5.)).px(px(5.)).py(px(1.)).bg(rgba(c.card_user_bg)).text_size(px(10.)).child("WT"))
                                        })
                                        .child(div().rounded(px(6.)).px(px(6.)).py(px(2.)).bg(rgba(c.card_user_bg)).child(if enabled {self.tr("已启用", "Enabled")} else {self.tr("已暂停", "Paused")}))))
                                .on_click(cx.listener(move |this, _, window, cx| this.edit_automation(Some(edit.clone()), window, cx))))
                            .child(icon_button(format!("automation-menu-{}", job.id), self.tr("任务操作", "Task actions"), Glyph::Ellipsis)
                                .w(px(24.)).h(px(24.)).rounded(px(6.))
                                .absolute().right(px(12.)).top(px(12.))
                                .dropdown_menu(move |menu, _, _| {
                                    let toggle_app=app.clone();let toggle_id=job_id.clone();
                                    let run_app=app.clone();let run_id=job_id.clone();
                                    let gh_app=app.clone();let gh_id=job_id.clone();
                                    let edit_app=app.clone();let edit_id=job_id.clone();
                                    let delete_app=app.clone();let delete_id=job_id.clone();
                                    menu.item(PopupMenuItem::new(toggle_label).on_click(move |_, _, cx| {
                                        let _=toggle_app.update(cx, |this, cx| {
                                            if let Some(job)=this.automations.iter_mut().find(|job|job.id==toggle_id) {
                                                job.enabled = !job.enabled;
                                                job.next_run = job.next_run_after(desktop_state::now());
                                            }
                                            this.persist_active_session();cx.notify();
                                        });
                                    }))
                                    .item(PopupMenuItem::new(run_label).on_click(move |_, _, cx| {
                                        let _=run_app.update(cx, |this, cx| {
                                            this.run_automation_now(&run_id, cx);
                                        });
                                    }))
                                    .item(PopupMenuItem::new(export_gh_label).on_click(move |_, _, cx| {
                                        let _=gh_app.update(cx, |this, cx| {
                                            this.export_automation_to_github_actions(&gh_id, cx);
                                        });
                                    }))
                                    .item(PopupMenuItem::new(edit_label).on_click(move |_, window, cx| {
                                        let _=edit_app.update(cx, |this,cx| this.edit_automation(Some(edit_id.clone()),window,cx));
                                    }))
                                    .item(PopupMenuItem::new(delete_label).on_click(move |_, _, cx| {
                                        let _=delete_app.update(cx, |this,cx| {
                                            this.automations.retain(|job|job.id!=delete_id);
                                            this.persist_active_session();cx.notify();
                                        });
                                    }))
                                }))
                    })))
            })
            .into_any_element()
    }
}

const USER_MESSAGE_BREAKPOINT: Pixels = px(624.);
const USER_MESSAGE_MAX_WIDTH: Pixels = px(576.);
const USER_MESSAGE_COLLAPSED_MAX_HEIGHT: f32 = 120.;
const USER_MESSAGE_OVERFLOW_TOLERANCE: f32 = 1.;
const USER_MESSAGE_HEIGHT_TRANSITION_MS: u64 = 300;
const USER_MESSAGE_HEIGHT_EASE: [f32; 4] = [0., 0., 0.2, 1.];
const USER_MESSAGE_PADDING_X: Pixels = px(16.);
const USER_MESSAGE_PADDING_Y: Pixels = px(12.);
const USER_MESSAGE_BORDER: Pixels = px(1.);

fn user_message_bubble_frame(max_width: Pixels, colors: &ThemeColors) -> Div {
    div()
        .min_w_0()
        .max_w(max_width)
        .px(USER_MESSAGE_PADDING_X)
        .py(USER_MESSAGE_PADDING_Y)
        .rounded(px(12.))
        .rounded_tr(px(2.))
        .border(USER_MESSAGE_BORDER)
        .border_color(rgba(colors.card_border))
        .bg(rgba(colors.card_user_bg))
        .v_flex()
        .gap(px(8.))
}

fn user_message_text_width(bubble_width: Pixels) -> Pixels {
    (bubble_width - (USER_MESSAGE_PADDING_X + USER_MESSAGE_BORDER) * 2.).max(px(1.))
}

fn user_message_disclosure_button(id: impl Into<gpui::ElementId>, expanded: bool) -> Button {
    // Component Button exposes base interactivity but not the stateful ARIA builders.
    struct DisclosureState<'a>(&'a mut gpui::Interactivity);
    impl InteractiveElement for DisclosureState<'_> {
        fn interactivity(&mut self) -> &mut gpui::Interactivity {
            self.0
        }
    }
    impl StatefulInteractiveElement for DisclosureState<'_> {}

    let mut button = Button::new(id)
        .relative()
        // GPUI takes Gaussian sigma; the reference CSS blur radii are twice it.
        .shadow(vec![
            BoxShadow::new(px(0.), px(1.), gpui::hsla(0., 0., 0., 0.1)).blur_radius(px(1.5)),
            BoxShadow::new(px(0.), px(1.), gpui::hsla(0., 0., 0., 0.1))
                .blur_radius(px(1.))
                .spread_radius(px(-1.)),
        ])
        .small()
        .rounded_full()
        .w(px(34.))
        .h(px(24.))
        .px(px(8.))
        .border_1();
    DisclosureState(button.interactivity()).aria_expanded(expanded);
    button
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct UserMessageDisclosurePaint {
    background: Hsla,
    border: Hsla,
}

fn user_message_disclosure_paint(
    colors: &ThemeColors,
    hovered: bool,
    expanded: bool,
) -> UserMessageDisclosurePaint {
    UserMessageDisclosurePaint {
        background: if hovered || expanded {
            rgb(colors.dock_bg).alpha(0.5).into()
        } else {
            rgb(colors.root_bg).into()
        },
        border: rgba(if hovered {
            colors.dock_border_active
        } else {
            colors.card_border
        })
        .into(),
    }
}

fn user_message_disclosure_color_duration(reduced_motion: bool) -> std::time::Duration {
    std::time::Duration::from_millis(if reduced_motion { 0 } else { 150 })
}

fn user_message_disclosure_action_key(id: SharedString, phase: &'static str) -> ElementId {
    (ElementId::from(id), phase).into()
}

#[derive(IntoElement)]
struct UserMessageDisclosure {
    id: SharedString,
    button: Button,
    expanded: bool,
    colors: ThemeColors,
    reduced_motion: bool,
}

impl RenderOnce for UserMessageDisclosure {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_kit::base::{transition, Transition};

        let key = |phase| user_message_disclosure_action_key(self.id.clone(), phase);
        let pointer = window.use_keyed_state(key("pointer"), cx, |_, _| false);
        let target = user_message_disclosure_paint(&self.colors, *pointer.read(cx), self.expanded);
        let policy = Transition::new(user_message_disclosure_color_duration(self.reduced_motion))
            .ease(gpui_kit::base::animation::cubic_bezier(0.4, 0., 0.2, 1.));
        let background = transition(
            key("background"),
            target.background,
            policy.clone(),
            window,
            cx,
        );
        let border = transition(key("border"), target.border, policy, window, cx);
        let button = self
            .button
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(border)
                    .foreground(rgb(self.colors.text_primary).into())
                    .hover(background)
                    .active(background),
            )
            .bg(background)
            .border_color(border);
        // Observe outside the Button so its tooltip and native activation stay intact.
        div()
            .id(key("pointer-observer"))
            .h_flex()
            .flex_shrink_0()
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(move |hovered, window, cx| {
                if pointer.read(cx) != hovered {
                    pointer.update(cx, |state, _| *state = *hovered);
                    window.refresh();
                }
            })
            .child(button)
    }
}

fn user_epilogue_toggle(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    expanded: bool,
    font_size: Pixels,
    colors: &ThemeColors,
) -> gpui_kit::base::Button {
    gpui_kit::base::Button::new(id)
        .accessibility_label(label)
        .aria_expanded(expanded)
        .h_flex()
        .items_center()
        .justify_start()
        .gap(px(4.))
        .p_0()
        .rounded(px(6.))
        .text_size(font_size)
        .font_normal()
        .line_height(relative(1.5))
        .text_color(rgba(colors.foreground_subtlest))
        .hover(|style| style.text_color(rgb(colors.text_primary)))
        .focus_visible(|style| {
            style
                .text_color(rgb(colors.text_primary))
                .bg(rgba(colors.hover))
        })
        .cursor_pointer()
        .child(
            Icon::new(if expanded {
                Glyph::ChevronDown
            } else {
                Glyph::ChevronRight
            })
            .size(px(12.))
            .flex_shrink_0(),
        )
        .child(label)
}

fn user_message_bubble_width(content_width: Pixels) -> Pixels {
    let available = transcript_content_width(content_width);
    if content_width >= USER_MESSAGE_BREAKPOINT {
        available.min(USER_MESSAGE_MAX_WIDTH)
    } else {
        available
    }
}

fn user_message_content_is_expandable(measured_height: Pixels) -> bool {
    measured_height / px(1.) > USER_MESSAGE_COLLAPSED_MAX_HEIGHT + USER_MESSAGE_OVERFLOW_TOLERANCE
}

fn user_message_disclosure_is_visible(expanded: bool, measured_height: Option<Pixels>) -> bool {
    expanded || measured_height.is_some_and(user_message_content_is_expandable)
}

fn user_message_height_target(expanded: bool, measured_height: Option<Pixels>) -> Option<Pixels> {
    measured_height.map(|height| {
        if expanded {
            height.max(px(USER_MESSAGE_COLLAPSED_MAX_HEIGHT))
        } else {
            px(USER_MESSAGE_COLLAPSED_MAX_HEIGHT)
        }
    })
}

fn user_message_height_duration(
    reduced_motion: bool,
    measurement_available: bool,
    previously_measured: &mut bool,
) -> std::time::Duration {
    let animate = !reduced_motion && measurement_available && *previously_measured;
    *previously_measured = measurement_available;
    std::time::Duration::from_millis(if animate {
        USER_MESSAGE_HEIGHT_TRANSITION_MS
    } else {
        0
    })
}

fn user_message_height_motion(
    id: SharedString,
    expanded: bool,
    measured_height: Option<Pixels>,
    reduced_motion: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<Pixels> {
    use gpui_kit::base::{transition, Transition};
    let target = user_message_height_target(expanded, measured_height);
    let measurement = window.use_keyed_state(
        (ElementId::from(id.clone()), "height-measured"),
        cx,
        |_, _| false,
    );
    let duration = measurement.update(cx, |previously_measured, _| {
        user_message_height_duration(reduced_motion, target.is_some(), previously_measured)
    });
    // Keep the channel settled when measurement fails, but leave the text uncapped.
    let height = transition(
        (id, "max-height"),
        target.unwrap_or(px(USER_MESSAGE_COLLAPSED_MAX_HEIGHT)),
        Transition::new(duration).ease(gpui_kit::base::animation::cubic_bezier(
            USER_MESSAGE_HEIGHT_EASE[0],
            USER_MESSAGE_HEIGHT_EASE[1],
            USER_MESSAGE_HEIGHT_EASE[2],
            USER_MESSAGE_HEIGHT_EASE[3],
        )),
        window,
        cx,
    );
    target.map(|_| height)
}

fn user_message_content_frame(font_size: Pixels, max_height: Option<Pixels>) -> Div {
    div()
        .min_w_0()
        .text_size(font_size)
        .line_height(user_message_line_height(font_size))
        .overflow_hidden()
        .when_some(max_height, |body, height| body.max_h(height))
}

fn user_message_fade_height(measured_height: Option<Pixels>, max_height: Option<Pixels>) -> Pixels {
    let cap = max_height.unwrap_or(px(USER_MESSAGE_COLLAPSED_MAX_HEIGHT));
    measured_height.unwrap_or(cap).min(cap) * 0.3
}

fn user_message_line_height(font_size: Pixels) -> Pixels {
    // Ordinary user content inherits Tailwind preflight's unitless leading.
    font_size * 1.5
}

/// Separates the user's prompt text from an engine-injected epilogue (e.g., quality
/// standards, result JSON schema, or engine instructions).
///
/// Matches Pi Desktop `splitUserInputEpilogue`:
/// - If `epilogue_start` is Some, out-of-bounds yields no epilogue; in-bounds splits.
/// - If `epilogue_start` is None, auto-detects the standard engine rule separator `\n\n---\n`.
pub(crate) fn split_user_input_epilogue(
    text: &str,
    epilogue_start: Option<usize>,
) -> (&str, Option<&str>) {
    let start = match epilogue_start {
        Some(pos) => {
            if pos > text.len() {
                return (text, None);
            }
            pos
        }
        None => {
            if let Some(pos) = text.find("\n\n---\nStandard for this result:") {
                pos
            } else if let Some(pos) = text.find("\n\n---\nWorkflow engine instructions") {
                pos
            } else if let Some(pos) = text.find("\n\n---\n") {
                pos
            } else {
                return (text, None);
            }
        }
    };
    let body = &text[..start];
    let epilogue = &text[start..];
    (body, Some(epilogue))
}

/// Trims leading whitespace and the leading `---` separator line from the epilogue,
/// matching Pi Desktop's `trimEpilogueLead`.
pub(crate) fn trim_epilogue_lead(text: &str) -> &str {
    let mut trimmed = text.trim_start();
    if let Some(rest) = trimmed.strip_prefix("---") {
        let rest = rest.trim_start_matches([' ', '\t']);
        if let Some(after_newline) = rest.strip_prefix('\n') {
            trimmed = after_newline;
        } else if let Some(after_crlf) = rest.strip_prefix("\r\n") {
            trimmed = after_crlf;
        }
    }
    trimmed.trim_end()
}

struct ToolOutputChrome {
    pad_x: Pixels,
    pad_y: Pixels,
    radius: Pixels,
    before: Pixels,
    after: Pixels,
    bordered: bool,
}

/// Expanded tool output. Terminal tools use the execute panel; everything else
/// uses the fallback surface. The content shell's 8px top padding is included.
fn tool_output_chrome(name: &str) -> ToolOutputChrome {
    let terminal = matches!(name, "bash" | "execute" | "shell");
    ToolOutputChrome {
        pad_x: px(16.),
        pad_y: px(12.),
        radius: px(12.),
        before: px(if terminal { 8. } else { 12. }),
        after: px(if terminal { 8. } else { 0. }),
        bordered: terminal,
    }
}

fn raw_tool_output_presentation(name: &str) -> (Pixels, Pixels) {
    // Default 14px interface size. Rendered text uses the live interface token.
    let terminal = matches!(name, "bash" | "execute" | "shell");
    (
        raw_tool_output_font_size(name, 14.),
        px(if terminal { 100. } else { 200. }),
    )
}

/// Terminal output is `text-ui-base`. Fallback raw output is `text-ui-xs`.
fn raw_tool_output_font_size(name: &str, interface_px: f32) -> Pixels {
    if matches!(name, "bash" | "execute" | "shell") {
        px(interface_px)
    } else {
        px((interface_px - 4.).max(0.))
    }
}

fn terminal_summary_hides_detail(name: &str, expanded: bool, has_command: bool) -> bool {
    expanded && has_command && matches!(name, "bash" | "execute" | "shell")
}

fn execute_command_key(session_id: &str, tool_id: &str) -> String {
    format!(
        "execute-command:{}:{session_id}:{}:{tool_id}",
        session_id.len(),
        tool_id.len()
    )
}

fn execute_command_text_width(row_width: Pixels, prompt_width: Pixels) -> Pixels {
    // Panel padding and border (34px), then the prompt and its 8px gap.
    (row_width - px(34.) - px(8.) - prompt_width).max(px(1.))
}

const EXECUTE_COMMAND_LINE_PX: f32 = 20.;

/// Collapsed command is `max-h-[3lh]`; the open body is `max-h-[10lh]`.
fn execute_command_limit(expanded: bool) -> Pixels {
    px(EXECUTE_COMMAND_LINE_PX * if expanded { 10. } else { 3. })
}

/// The reference shows the toggle once the collapsed body overflows by more than 1px.
fn execute_command_overflows(measured_height: Pixels) -> bool {
    measured_height.as_f32() > EXECUTE_COMMAND_LINE_PX * 3. + 1.
}

/// `pi-stream-text-in`: 900ms, cubic-bezier(0.16, 1, 0.3, 1). The stylesheet
/// leaves the per-token delay at 0, so one update fades together.
fn assistant_stream_motion() -> gpui_kit::base::TextViewMotion {
    gpui_kit::base::TextViewMotion::default()
        .with_stream_fade(std::time::Duration::from_millis(900))
        .with_stream_fade_easing(
            gpui_kit::base::Easing::cubic_bezier(0.16, 1.0, 0.3, 1.0).expect("stream fade curve"),
        )
}

fn assistant_markdown(
    font_size: f32,
    id: impl Into<gpui::ElementId>,
    markdown: impl Into<SharedString>,
    colors: &ThemeColors,
    fade: bool,
    cx: &gpui::App,
) -> gpui_kit::base::TextView {
    let mut view = gpui_kit::base::TextView::markdown(id, markdown)
        .selectable(true)
        .text_size(px(font_size))
        .line_height(px(font_size * 1.75))
        .style(assistant_text_style(font_size, colors, cx));
    if fade {
        view = view.motion(assistant_stream_motion());
    }
    view
}

/// Pi Desktop `rounded-xl` on markdown tables and fenced code.
const ASSISTANT_TABLE_RADIUS: Pixels = px(12.);
const ASSISTANT_CODE_RADIUS: Pixels = px(12.);
/// Pi Desktop code blocks default to 14px monospace. The renderer otherwise uses 13px.
const ASSISTANT_CODE_FONT: Pixels = px(14.);
/// Pi Desktop `py-2`. Horizontal cell padding stays the renderer's 12px `px-3`.
const ASSISTANT_TABLE_CELL_PADDING_Y: Pixels = px(8.);
/// Streamdown `space-y-4`. One rem is 16px at the default root size.
const ASSISTANT_BLOCK_GAP_REM: f32 = 1.;
/// Added above a heading so the previous 16px block gap plus this padding is `mt-6`.
const ASSISTANT_HEADING_PADDING_TOP: f32 = 8.;
/// Pi Desktop heading `mb-4`.
const ASSISTANT_HEADING_PADDING_BOTTOM: f32 = 16.;

fn assistant_table_frame(colors: &ThemeColors) -> gpui::StyleRefinement {
    let radius = ASSISTANT_TABLE_RADIUS.into();
    let mut table = gpui::StyleRefinement::default().bg(rgb(colors.root_bg));
    table.corner_radii.top_left = Some(radius);
    table.corner_radii.top_right = Some(radius);
    table.corner_radii.bottom_left = Some(radius);
    table.corner_radii.bottom_right = Some(radius);
    // The native scroll layout keeps columns reachable below their width floors.
    table.overflow.x = Some(gpui::Overflow::Scroll);
    table
}

/// Theme-backed rich text, with the reference heading, table, and link colors.
fn assistant_text_style(
    font_size: f32,
    colors: &ThemeColors,
    cx: &gpui::App,
) -> gpui_kit::base::TextViewStyle {
    let theme = Theme::global(cx);
    let code_radius = ASSISTANT_CODE_RADIUS.into();
    let mut code_block = gpui::StyleRefinement::default().text_size(ASSISTANT_CODE_FONT);
    code_block.corner_radii.top_left = Some(code_radius);
    code_block.corner_radii.top_right = Some(code_radius);
    code_block.corner_radii.bottom_left = Some(code_radius);
    code_block.corner_radii.bottom_right = Some(code_radius);
    // The frame and header both start from other surfaces: the frame falls
    // back to the theme surface, and the header is painted with the code
    // background before this refinement. Pin both to the chat surface so the
    // header does not read as a filled band. Fenced code keeps the card fill.
    let surface = rgb(colors.root_bg);
    let table_head = gpui::StyleRefinement::default()
        .bg(surface)
        .text_color(rgba(colors.foreground_subtlest))
        .font_weight(assistant_table_header_weight());
    let table_cell = gpui::StyleRefinement::default()
        .py(ASSISTANT_TABLE_CELL_PADDING_Y)
        .self_start();
    let heading_color = theme.foreground;
    gpui_kit::base::TextViewStyle::default()
        .with_foreground(theme.foreground)
        .with_muted_foreground(theme.muted_foreground)
        .with_link(rgb(colors.link).into())
        .with_selection(theme.selection)
        .with_code_background(rgb(colors.card_bg).into())
        .with_border(theme.border)
        .with_paragraph_gap(gpui::rems(ASSISTANT_BLOCK_GAP_REM))
        .with_code_block(code_block)
        .with_table(assistant_table_frame(colors))
        .with_table_head(table_head)
        .with_table_cell(table_cell)
        .with_inline_code(gpui::HighlightStyle {
            background_color: Some(rgba(colors.inline_code_bg).into()),
            ..Default::default()
        })
        .with_dark(theme.is_dark())
        .with_heading(move |level| {
            gpui::StyleRefinement::default()
                .text_size(px(assistant_heading_size(level, font_size)))
                .font_weight(assistant_heading_weight(level))
                .line_height(gpui::relative(1.75))
                .pt(px(ASSISTANT_HEADING_PADDING_TOP))
                .pb(px(ASSISTANT_HEADING_PADDING_BOTTOM))
                .text_color(heading_color)
        })
}

/// Reference heading tokens add to the interface font. The markdown renderer otherwise scales level 1 by 1.8.
fn assistant_heading_size(level: u8, font_size: f32) -> f32 {
    match level {
        1 => font_size + 4.,
        2 => font_size + 2.,
        _ => font_size,
    }
}

/// Header text is regular. Body cells keep the surrounding text weight.
fn assistant_table_header_weight() -> gpui::FontWeight {
    gpui::FontWeight::NORMAL
}

/// Levels 1–4 are semibold, level 5 is medium, and level 6 is regular.
fn assistant_heading_weight(level: u8) -> gpui::FontWeight {
    match level {
        6 => gpui::FontWeight::NORMAL,
        5 => gpui::FontWeight::MEDIUM,
        _ => gpui::FontWeight::SEMIBOLD,
    }
}

fn assistant_message_is_streaming(
    is_executing: bool,
    is_last_message: bool,
    role: &pi_agent_core::Role,
) -> bool {
    is_executing && is_last_message && *role == pi_agent_core::Role::Assistant
}

// A content edit resets disclosure, and identical message IDs in separate chats
// cannot change each other's expansion state. Hashing avoids storing message text in keys.
fn user_message_disclosure_key(session: &str, message: &str, content: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (session, message, content).hash(&mut hash);
    format!("user-message-expand-{:016x}", hash.finish())
}

/// Local hour bands from the draft empty state. This app has no office-mode override.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GreetingSlot {
    MorningEarly,
    Morning,
    Noon,
    Afternoon,
    Evening,
    LateNight,
}

fn greeting_slot(hour: u32) -> GreetingSlot {
    match hour {
        5..=8 => GreetingSlot::MorningEarly,
        9..=11 => GreetingSlot::Morning,
        12..=13 => GreetingSlot::Noon,
        14..=17 => GreetingSlot::Afternoon,
        18..=22 => GreetingSlot::Evening,
        _ => GreetingSlot::LateNight,
    }
}

fn empty_greeting(hour: u32) -> (&'static str, &'static str) {
    match greeting_slot(hour) {
        GreetingSlot::MorningEarly => ("早上好呀，新的一天开始啦", "Morning, ready when you are"),
        GreetingSlot::Morning => ("上午好呀，有什么想让我帮忙的吗", "Morning, how can I help?"),
        GreetingSlot::Noon => ("中午好呀，要不要先休息一下", "Noon break?"),
        GreetingSlot::Afternoon => (
            "下午好呀，接下来交给我吧",
            "Good afternoon! Leave the rest to me.",
        ),
        GreetingSlot::Evening => ("晚上好呀，今天辛苦啦", "Evening, nice work today"),
        GreetingSlot::LateNight => (
            "夜深啦，别忘了照顾好自己哦",
            "It's late—remember to take care of yourself.",
        ),
    }
}

/// Milliseconds until the next 05:00, 09:00, 12:00, 14:00, 18:00, or 23:00.
fn next_greeting_delay_ms(hour: u32, minute: u32, second: u32, millis: u32) -> u64 {
    const BOUNDARIES_MS: [u32; 6] = [
        5 * 3_600_000,
        9 * 3_600_000,
        12 * 3_600_000,
        14 * 3_600_000,
        18 * 3_600_000,
        23 * 3_600_000,
    ];
    let now = ((hour * 60 + minute) * 60 + second) * 1000 + millis;
    for boundary in BOUNDARIES_MS {
        if boundary > now {
            return u64::from(boundary - now).max(1);
        }
    }
    u64::from((24 + 5) * 3_600_000 - now).max(1)
}

fn draft_greeting_width(content_width: Pixels) -> Pixels {
    (content_width - px(32.)).max(px(0.)).min(px(672.))
}

fn draft_greeting_frame(content_width: Pixels, viewport_width: Pixels) -> Div {
    div()
        .relative()
        .w(draft_greeting_width(content_width))
        .flex_shrink_0()
        .mb(px(if viewport_width < px(640.) { 40. } else { 32. }))
}

fn draft_greeting_text(font_size: f32, colors: &ThemeColors) -> Div {
    div()
        .w_full()
        .px(px(16.))
        .text_center()
        .text_size(px(font_size))
        .line_height(px(font_size * 1.2))
        .font_medium()
        .text_color(rgb(colors.text_primary))
}

/// 30px until the measured line no longer fits, then 1px steps down to 20.
fn resolve_greeting_font_size(available_width: f32, natural_width: f32) -> f32 {
    if !available_width.is_finite()
        || !natural_width.is_finite()
        || available_width <= 0.
        || natural_width <= 0.
        || available_width >= natural_width
    {
        30.
    } else {
        (30. * (available_width / natural_width))
            .floor()
            .clamp(20., 30.)
    }
}

/// Draft suggestion chip from Pi Desktop `ConversationDraftSuggestedPrompts`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DraftSuggestedPrompt {
    pub id: &'static str,
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub prompt_zh: &'static str,
    pub prompt_en: &'static str,
    pub glyph: Glyph,
}

pub const DRAFT_SUGGESTED_PROMPTS: &[DraftSuggestedPrompt] = &[
    DraftSuggestedPrompt {
        id: "weekly-report",
        label_zh: "周报总结",
        label_en: "Weekly report",
        prompt_zh: "帮我总结本周的工作进展，生成结构清晰的周报内容。",
        prompt_en: "Summarize this week's progress and generate a well-structured weekly report.",
        glyph: Glyph::AlarmClock,
    },
    DraftSuggestedPrompt {
        id: "bug-fix",
        label_zh: "报错修复",
        label_en: "Fix errors",
        prompt_zh: "分析当前报错日志或代码异常，指出根因并提供修复方案。",
        prompt_en: "Analyze current error logs or exceptions, identify root causes, and provide fixes.",
        glyph: Glyph::Bug,
    },
    DraftSuggestedPrompt {
        id: "make-ppt",
        label_zh: "PPT 制作",
        label_en: "Make slides",
        prompt_zh: "根据项目主题与核心要点，生成一份结构完整的大纲与 PPT 内容。",
        prompt_en: "Generate a complete presentation outline and slide contents based on the project topic.",
        glyph: Glyph::Presentation,
    },
    DraftSuggestedPrompt {
        id: "idle-tasks",
        label_zh: "闲时任务",
        label_en: "Idle tasks",
        prompt_zh: "利用闲时自动扫描代码坏味道、未使用的依赖和安全漏洞并提出改进意见。",
        prompt_en: "Scan for code smells, unused dependencies, and security vulnerabilities during idle time.",
        glyph: Glyph::Moon,
    },
];

/// Keep local stop semantics distinct inside the reference's neutral error surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ErrorBannerTone {
    Stopped,
    Failure,
}

pub(crate) fn error_banner_tone(stopped: bool) -> ErrorBannerTone {
    if stopped {
        ErrorBannerTone::Stopped
    } else {
        ErrorBannerTone::Failure
    }
}

fn local_clock() -> (u32, u32, u32, u32) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs() as i64;
    let millis = now.subsec_millis();
    let (hour, minute, second) = local_hms(secs).unwrap_or_else(|| {
        let day = secs.rem_euclid(86_400) as u32;
        (day / 3600, (day % 3600) / 60, day % 60)
    });
    (hour, minute, second, millis)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CivilTime {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
}

fn local_hms(secs: i64) -> Option<(u32, u32, u32)> {
    local_civil(secs).map(|time| (time.hour, time.minute, time.second))
}

fn local_civil(secs: i64) -> Option<CivilTime> {
    let timestamp = secs as libc::time_t;
    unsafe {
        let mut parts = std::mem::zeroed::<libc::tm>();
        #[cfg(unix)]
        let converted = !libc::localtime_r(&timestamp, &mut parts).is_null();
        #[cfg(windows)]
        let converted = libc::localtime_s(&mut parts, &timestamp) == 0;
        if !converted {
            return None;
        }
        Some(CivilTime {
            year: parts.tm_year + 1900,
            month: parts.tm_mon as u32 + 1,
            day: parts.tm_mday as u32,
            hour: parts.tm_hour as u32,
            minute: parts.tm_min as u32,
            second: parts.tm_sec as u32,
        })
    }
}

/// Days since Unix epoch. Used to tell yesterday from a same-year date.
fn civil_day_number(time: CivilTime) -> i64 {
    let mut year = time.year;
    let month = time.month;
    if month <= 2 {
        year -= 1;
    }
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = (year - era * 400) as u64;
    let month_prime = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_prime + 2) / 5 + time.day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year as u64;
    era as i64 * 146097 + day_of_era as i64 - 719468
}

fn format_clock(hour: u32, minute: u32, chinese: bool) -> String {
    if chinese {
        return format!("{hour:02}:{minute:02}");
    }
    let period = if hour < 12 { "AM" } else { "PM" };
    let hour12 = match hour % 12 {
        0 => 12,
        hour => hour,
    };
    format!("{hour12:02}:{minute:02} {period}")
}

/// Pi Desktop message time: clock today, yesterday plus clock, otherwise the locale date.
fn format_message_time(message: CivilTime, now: CivilTime, chinese: bool) -> String {
    let clock = format_clock(message.hour, message.minute, chinese);
    let message_day = civil_day_number(message);
    let now_day = civil_day_number(now);
    if message_day == now_day {
        return clock;
    }
    if message_day + 1 == now_day {
        return if chinese {
            format!("昨天 {clock}")
        } else {
            format!("Yesterday {clock}")
        };
    }
    if message.year == now.year {
        return if chinese {
            format!("{}/{} {clock}", message.month, message.day)
        } else {
            format!("{}/{}, {clock}", message.month, message.day)
        };
    }
    if chinese {
        format!("{}/{}/{} {clock}", message.year, message.month, message.day)
    } else {
        format!(
            "{}/{}/{}, {clock}",
            message.month, message.day, message.year
        )
    }
}

/// Pi Desktop keeps the action row in layout at opacity 0, then shows it for row hover
/// or for focus inside the action row (`group-hover` / `focus-within`).
#[allow(dead_code)]
fn message_actions_are_revealed(row_hovered: bool, action_focus_within: bool) -> bool {
    row_hovered || action_focus_within
}

/// Tailwind `transition-opacity`: 150ms and cubic-bezier(0.4, 0, 0.2, 1).
const MESSAGE_ACTION_FADE_MS: u64 = 150;
const MESSAGE_ACTION_FADE_EASE: [f32; 4] = [0.4, 0.0, 0.2, 1.0];

fn message_action_fade_ms(reduced_motion: bool) -> u64 {
    if reduced_motion {
        0
    } else {
        MESSAGE_ACTION_FADE_MS
    }
}

#[allow(dead_code)]
fn message_action_opacity(
    id: SharedString,
    revealed: bool,
    reduced_motion: bool,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    use gpui_kit::base::{transition, Transition};
    transition(
        (id, "opacity"),
        if revealed { 1. } else { 0. },
        Transition::new(std::time::Duration::from_millis(message_action_fade_ms(
            reduced_motion,
        )))
        .ease(gpui_kit::base::animation::cubic_bezier(
            MESSAGE_ACTION_FADE_EASE[0],
            MESSAGE_ACTION_FADE_EASE[1],
            MESSAGE_ACTION_FADE_EASE[2],
            MESSAGE_ACTION_FADE_EASE[3],
        )),
        window,
        cx,
    )
}

/// Pi Desktop hides a disclosure chevron until its trigger is hovered or the body is open.
#[allow(dead_code)]
fn summary_disclosure_is_visible(expanded: bool, hovered: bool) -> bool {
    expanded || hovered
}

struct DisclosureMotionOptions {
    id: SharedString,
    revealed: bool,
    expanded: bool,
    reduced_motion: bool,
    duration_ms: u64,
    ease: [f32; 4],
}

fn disclosure_motion(
    options: DisclosureMotionOptions,
    window: &mut Window,
    cx: &mut App,
) -> (f32, f32) {
    use gpui_kit::base::{transition, Transition};
    let policy = Transition::new(std::time::Duration::from_millis(
        if options.reduced_motion {
            0
        } else {
            options.duration_ms
        },
    ))
    .ease(gpui_kit::base::animation::cubic_bezier(
        options.ease[0],
        options.ease[1],
        options.ease[2],
        options.ease[3],
    ));
    let opacity = transition(
        (options.id.clone(), "opacity"),
        if options.revealed { 1. } else { 0. },
        policy.clone(),
        window,
        cx,
    );
    let radians = transition(
        (options.id, "angle"),
        if options.expanded {
            std::f32::consts::FRAC_PI_2
        } else {
            0.
        },
        policy,
        window,
        cx,
    );
    (opacity, radians)
}

/// The streaming line is only on a collapsed run. An open body already shows the text.
fn reasoning_streaming_summary_is_shown(streaming: bool, expanded: bool) -> bool {
    streaming && !expanded
}

struct ReasoningSummaryLine<'a> {
    index: usize,
    text: &'a str,
}

/// Last non-empty reasoning line. Pi Desktop treats both `\r` and `\n` as breaks, then trims.
fn reasoning_streaming_summary_line(text: &str) -> Option<ReasoningSummaryLine<'_>> {
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut cursor = 0;
    let mut line_index = 0;
    let mut latest = None;
    while cursor < bytes.len() {
        let carriage_return = bytes[cursor] == b'\r';
        if !carriage_return && bytes[cursor] != b'\n' {
            cursor += 1;
            continue;
        }
        if let Some(line) = nonempty_trimmed(&text[start..cursor]) {
            latest = Some(ReasoningSummaryLine {
                index: line_index,
                text: line,
            });
        }
        if carriage_return && bytes.get(cursor + 1) == Some(&b'\n') {
            cursor += 1;
        }
        cursor += 1;
        start = cursor;
        line_index += 1;
    }
    if let Some(line) = nonempty_trimmed(&text[start..]) {
        latest = Some(ReasoningSummaryLine {
            index: line_index,
            text: line,
        });
    }
    latest
}

fn nonempty_trimmed(line: &str) -> Option<&str> {
    let line = line.trim();
    if line.is_empty() {
        None
    } else {
        Some(line)
    }
}

/// Summary viewport is the turn content box: the shared column minus `px-4` or `px-6`.
fn reasoning_summary_row_width(content_width: Pixels) -> Pixels {
    transcript_content_width(content_width)
}

/// 16px brain, 16px chevron, and the four 8px gaps around the label, dot, and summary.
const REASONING_SUMMARY_CHROME: Pixels = px(64.);

fn reasoning_summary_text_budget(
    row_width: Pixels,
    label_width: Pixels,
    dot_width: Pixels,
) -> Pixels {
    (row_width - REASONING_SUMMARY_CHROME - label_width - dot_width).max(px(0.))
}

const REASONING_SUMMARY_OVERFLOW_SLOP: Pixels = px(1.);

/// `scrollWidth > clientWidth + 1`, matching the reference before it applies the mask.
fn reasoning_summary_is_overflowing(scroll_width: Pixels, client_width: Pixels) -> bool {
    let scroll_width = scroll_width.as_f32();
    let client_width = client_width.as_f32();
    scroll_width.is_finite()
        && client_width.is_finite()
        && scroll_width > client_width + REASONING_SUMMARY_OVERFLOW_SLOP.as_f32()
}

/// Browser clamp of `scrollLeft = scrollWidth`. The newest glyph stays on the right edge.
fn reasoning_summary_scroll_left(scroll_width: Pixels, client_width: Pixels) -> Pixels {
    let scroll_width = scroll_width.as_f32();
    let client_width = client_width.as_f32();
    if !scroll_width.is_finite() || !client_width.is_finite() {
        return px(0.);
    }
    px((scroll_width - client_width.max(0.)).max(0.))
}

struct ReasoningSummaryWindow {
    text: String,
    outgoing: Option<String>,
    /// Visible width. Content-sized when the in-flow line fits; otherwise the remaining budget.
    client_width: Pixels,
    scroll_left: Pixels,
    outgoing_scroll_left: Pixels,
    masked: bool,
}

/// Full lines in one nowrap viewport. A line wider than the row is scrolled, not dropped.
fn visible_reasoning_summary(
    incoming: &str,
    outgoing: Option<&str>,
    available: Pixels,
    mut measure: impl FnMut(&str) -> Pixels,
) -> Option<ReasoningSummaryWindow> {
    if incoming.is_empty() {
        return None;
    }
    let available = if available.as_f32().is_finite() {
        available.max(px(0.))
    } else {
        px(0.)
    };
    let incoming_width = measure(incoming).max(px(0.));
    let client_width = incoming_width.min(available);
    let scroll_left = reasoning_summary_scroll_left(incoming_width, client_width);
    let mut masked = reasoning_summary_is_overflowing(incoming_width, client_width);
    let (outgoing, outgoing_scroll_left) = match outgoing {
        Some(line) if !line.is_empty() => {
            let width = measure(line).max(px(0.));
            masked |= reasoning_summary_is_overflowing(width, client_width);
            (
                Some(line.to_owned()),
                reasoning_summary_scroll_left(width, client_width),
            )
        }
        _ => (None, px(0.)),
    };
    Some(ReasoningSummaryWindow {
        text: incoming.to_owned(),
        outgoing,
        client_width,
        scroll_left,
        outgoing_scroll_left,
        masked,
    })
}

const SUMMARY_ROLL_TRANSITION_MS: u64 = 300;
const SUMMARY_ROLL_HOLD_MS: u64 = 500;
const SUMMARY_ROLL_TOTAL_MS: u64 = SUMMARY_ROLL_TRANSITION_MS + SUMMARY_ROLL_HOLD_MS;
const SUMMARY_ROLL_DRIFT_SKIP_MS: u64 = 250;
const SUMMARY_ROLL_MAX_PENDING: usize = 2;

#[derive(Clone)]
struct QueuedReasoningLine {
    line_index: usize,
    text: String,
}

pub(super) struct ReasoningSummaryRoll {
    line_index: usize,
    generation: u64,
    incoming: String,
    outgoing: Option<String>,
    pending: Vec<QueuedReasoningLine>,
    hold_until: Option<std::time::Instant>,
}

fn replace_reasoning_roll(state: &mut ReasoningSummaryRoll, line_index: usize, text: &str) {
    state.pending.clear();
    state.hold_until = None;
    state.outgoing = None;
    if state.line_index == line_index {
        state.incoming = text.to_owned();
        return;
    }
    state.incoming = text.to_owned();
    state.line_index = line_index;
    state.generation = state.generation.saturating_add(1);
}

fn enqueue_reasoning_line(pending: &mut Vec<QueuedReasoningLine>, line_index: usize, text: &str) {
    if let Some(existing) = pending
        .iter_mut()
        .find(|item| item.line_index == line_index)
    {
        existing.text = text.to_owned();
        return;
    }
    if pending.is_empty() {
        pending.push(QueuedReasoningLine {
            line_index,
            text: text.to_owned(),
        });
        return;
    }
    // The next line stays. A newer arrival only replaces the slot after it.
    pending.truncate(1);
    pending.push(QueuedReasoningLine {
        line_index,
        text: text.to_owned(),
    });
    debug_assert!(pending.len() <= SUMMARY_ROLL_MAX_PENDING);
}

fn resolve_queued_summary_playback(
    queued: &[QueuedReasoningLine],
    timer_drift_ms: u64,
) -> Vec<QueuedReasoningLine> {
    if timer_drift_ms > SUMMARY_ROLL_DRIFT_SKIP_MS && queued.len() > 1 {
        queued.last().cloned().into_iter().collect()
    } else {
        queued.to_vec()
    }
}

fn promote_reasoning_line(
    state: &mut ReasoningSummaryRoll,
    line_index: usize,
    text: &str,
    now: std::time::Instant,
) {
    state.outgoing = Some(std::mem::replace(&mut state.incoming, text.to_owned()));
    state.line_index = line_index;
    state.generation = state.generation.saturating_add(1);
    state.hold_until = Some(now + std::time::Duration::from_millis(SUMMARY_ROLL_TOTAL_MS));
}

fn settle_reasoning_roll(state: &mut ReasoningSummaryRoll, now: std::time::Instant) -> bool {
    let Some(until) = state.hold_until else {
        return false;
    };
    if now < until {
        return false;
    }
    let drift_ms =
        u64::try_from(now.saturating_duration_since(until).as_millis()).unwrap_or(u64::MAX);
    let queue = resolve_queued_summary_playback(&state.pending, drift_ms);
    state.pending.clear();
    state.hold_until = None;
    let mut queued = queue.into_iter();
    let Some(next) = queued.next() else {
        state.outgoing = None;
        return false;
    };
    state.pending.extend(queued);
    promote_reasoning_line(state, next.line_index, &next.text, now);
    true
}

fn sync_reasoning_summary_roll(
    state: &mut ReasoningSummaryRoll,
    line_index: usize,
    text: &str,
    now: std::time::Instant,
    animate: bool,
) -> Option<std::time::Instant> {
    if !animate {
        replace_reasoning_roll(state, line_index, text);
        return None;
    }
    let expired = state.hold_until.is_some_and(|until| now >= until);
    if state.line_index == line_index && !expired {
        if state.incoming != text {
            state.incoming = text.to_owned();
        }
        return state.hold_until;
    }
    if expired {
        if state.line_index != line_index {
            enqueue_reasoning_line(&mut state.pending, line_index, text);
        } else if state.incoming != text {
            state.incoming = text.to_owned();
        }
        settle_reasoning_roll(state, now);
        return state.hold_until.filter(|until| *until > now);
    }
    if state.hold_until.is_none() && !state.pending.is_empty() {
        let next = state.pending.remove(0);
        promote_reasoning_line(state, next.line_index, &next.text, now);
        enqueue_reasoning_line(&mut state.pending, line_index, text);
        return state.hold_until;
    }
    if state.hold_until.is_some() {
        enqueue_reasoning_line(&mut state.pending, line_index, text);
        return state.hold_until;
    }
    promote_reasoning_line(state, line_index, text, now);
    state.hold_until
}

fn remember_reasoning_summary(
    rolls: &std::cell::RefCell<std::collections::HashMap<String, ReasoningSummaryRoll>>,
    message_id: &str,
    line_index: usize,
    text: &str,
    now: std::time::Instant,
    animate: bool,
) -> (u64, String, Option<String>, Option<std::time::Instant>) {
    let mut rolls = rolls.borrow_mut();
    let Some(state) = rolls.get_mut(message_id) else {
        rolls.insert(
            message_id.to_owned(),
            ReasoningSummaryRoll {
                line_index,
                generation: 0,
                incoming: text.to_owned(),
                outgoing: None,
                pending: Vec::new(),
                hold_until: None,
            },
        );
        return (0, text.to_owned(), None, None);
    };
    let wake = sync_reasoning_summary_roll(state, line_index, text, now, animate);
    (
        state.generation,
        state.incoming.clone(),
        state.outgoing.clone(),
        wake,
    )
}

const REASONING_ROLL_EM: f32 = 0.8;

fn reasoning_roll_enter(progress: f32) -> (f32, f32) {
    let progress = progress.clamp(0.0, 1.0);
    (REASONING_ROLL_EM * (1.0 - progress), progress)
}

fn reasoning_roll_exit(progress: f32) -> (f32, f32) {
    let progress = progress.clamp(0.0, 1.0);
    (-REASONING_ROLL_EM * progress, 1.0 - progress)
}

fn shift_reasoning_summary(scroll: Pixels) -> Pixels {
    px(-scroll.max(px(0.)).as_f32())
}

fn rolling_reasoning_summary(
    id: SharedString,
    incoming: String,
    outgoing: Option<String>,
    incoming_scroll: Pixels,
    outgoing_scroll: Pixels,
    text_size: Pixels,
    color: Rgba,
) -> AnyElement {
    let Some(outgoing) = outgoing else {
        return summary_roll_line(incoming, px(0.), 1., color)
            .ml(shift_reasoning_summary(incoming_scroll))
            .into_any_element();
    };
    div()
        .relative()
        .overflow_hidden()
        .with_animation(
            id,
            gpui::Animation::new(std::time::Duration::from_millis(SUMMARY_ROLL_TRANSITION_MS))
                .with_easing(gpui_kit::base::animation::cubic_bezier(0.4, 0.0, 0.2, 1.0)),
            move |row, progress| {
                let (exit_em, exit_opacity) = reasoning_roll_exit(progress);
                let (enter_em, enter_opacity) = reasoning_roll_enter(progress);
                row.child(
                    summary_roll_line(outgoing.clone(), text_size * exit_em, exit_opacity, color)
                        .absolute()
                        .left(shift_reasoning_summary(outgoing_scroll)),
                )
                .child(
                    summary_roll_line(incoming.clone(), text_size * enter_em, enter_opacity, color)
                        .relative()
                        .ml(shift_reasoning_summary(incoming_scroll)),
                )
            },
        )
        .into_any_element()
}

fn summary_roll_line(text: String, offset: Pixels, opacity: f32, color: Rgba) -> Div {
    div()
        .top(offset)
        .opacity(opacity)
        .whitespace_nowrap()
        .text_color(color)
        .child(text)
}

enum ReasoningSummaryEdge {
    Leading,
    Trailing,
}

const REASONING_SCROLL_MASK_EDGE: Pixels = px(24.);
const REASONING_SCROLL_MASK_THRESHOLD: f32 = 1.;
const REASONING_BOTTOM_LOCK: f32 = 2.;

/// Top and bottom fades from `scrollMask.ts`. A body that cannot scroll has neither.
fn reasoning_scroll_mask(scroll_top: f32, max_scroll: f32) -> (bool, bool) {
    if !scroll_top.is_finite()
        || !max_scroll.is_finite()
        || max_scroll <= REASONING_SCROLL_MASK_THRESHOLD
    {
        return (false, false);
    }
    let top = scroll_top.clamp(0., max_scroll);
    (
        top > REASONING_SCROLL_MASK_THRESHOLD,
        top < max_scroll - REASONING_SCROLL_MASK_THRESHOLD,
    )
}

fn reasoning_scroll_at_bottom(scroll_top: f32, max_scroll: f32) -> bool {
    if !scroll_top.is_finite() || !max_scroll.is_finite() {
        return true;
    }
    let max_scroll = max_scroll.max(0.);
    let top = scroll_top.clamp(0., max_scroll);
    max_scroll - top <= REASONING_BOTTOM_LOCK
}

/// Positive wheel delta moves toward older text. Stay pinned only inside 2px of the end.
fn reasoning_follow_after_wheel(scroll_top: f32, max_scroll: f32, delta_y: f32) -> bool {
    let max_scroll = max_scroll.max(0.);
    let next = (scroll_top - delta_y).clamp(0., max_scroll);
    reasoning_scroll_at_bottom(next, max_scroll)
}

/// GPUI has no mask image. Paint the 24px edge over the chat surface without a hit target.
fn reasoning_scroll_fade(top: bool, surface: Rgba) -> gpui::Canvas<()> {
    let transparent = surface.opacity(0.);
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let (from, to) = if top {
                (surface, transparent)
            } else {
                (transparent, surface)
            };
            window.paint_quad(gpui::fill(
                bounds,
                gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(from, 0.),
                    gpui::linear_color_stop(to, 1.),
                ),
            ));
        },
    )
    .absolute()
    .left_0()
    .right_0()
    .h(REASONING_SCROLL_MASK_EDGE)
    .when(top, |fade| fade.top(px(12.)))
    .when(!top, |fade| fade.bottom_0())
}

const REASONING_SUMMARY_EDGE: Pixels = px(16.);

/// Flat-surface stand-in for the reference mask: 16px at each end of an overflowing line.
fn reasoning_summary_edge(edge: ReasoningSummaryEdge, surface: Rgba, height: Pixels) -> Div {
    let leading = matches!(edge, ReasoningSummaryEdge::Leading);
    let transparent = surface.opacity(0.);
    let (from, to) = if leading {
        (surface, transparent)
    } else {
        (transparent, surface)
    };
    div()
        .absolute()
        .top_0()
        .h(height)
        .w(REASONING_SUMMARY_EDGE)
        .when(leading, |fade| fade.left_0())
        .when(!leading, |fade| fade.right_0())
        .bg(gpui::linear_gradient(
            90.,
            gpui::linear_color_stop(from, 0.),
            gpui::linear_color_stop(to, 1.),
        ))
}

fn shaped_text_width(
    window: &Window,
    text: &str,
    font_size: Pixels,
    weight: gpui::FontWeight,
) -> Pixels {
    if text.is_empty() {
        return px(0.);
    }
    let mut font = window.text_style().font();
    font.weight = weight;
    let text: SharedString = text.to_owned().into();
    let run = gpui::TextRun {
        len: text.len(),
        font,
        color: rgb(0).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text, font_size, &[run], None)
        .width
}

fn message_time_label(timestamp_ms: i64, chinese: bool) -> Option<String> {
    if timestamp_ms <= 0 {
        return None;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    Some(format_message_time(
        local_civil(timestamp_ms / 1000)?,
        local_civil(now)?,
        chinese,
    ))
}

const LIGHT_EMPTY_LOGO_PATH: &str =
    "M336 62C284 24 220 12 163 26C83 46 34 98 34 160C34 222 83 274 163 294C220 308 284 296 336 258";

fn light_empty_logo_svg(color: u32) -> String {
    let channel_r = (color >> 24) & 0xff;
    let channel_g = (color >> 16) & 0xff;
    let channel_b = (color >> 8) & 0xff;
    let opacity = ((color & 0xff) as f32 / 255.) * 0.7;
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 400 320\" fill=\"none\"><defs><linearGradient id=\"fade\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0%\" stop-color=\"white\"/><stop offset=\"70%\" stop-color=\"white\" stop-opacity=\"0\"/><stop offset=\"100%\" stop-color=\"white\" stop-opacity=\"0\"/></linearGradient><mask id=\"mark\"><rect width=\"400\" height=\"320\" fill=\"url(#fade)\"/></mask></defs><path d=\"{LIGHT_EMPTY_LOGO_PATH}\" stroke=\"rgb({channel_r},{channel_g},{channel_b})\" stroke-width=\"22\" stroke-linecap=\"round\" stroke-opacity=\"{opacity:.4}\" mask=\"url(#mark)\"/></svg>"
    )
}

fn empty_logo_image(dark: bool, subtlest: u32) -> Arc<gpui::Image> {
    if dark {
        static DARK: std::sync::OnceLock<Arc<gpui::Image>> = std::sync::OnceLock::new();
        return DARK
            .get_or_init(|| {
                Arc::new(gpui::Image::from_bytes(
                    gpui::ImageFormat::Svg,
                    include_bytes!("../assets/empty-state-dark.svg").to_vec(),
                ))
            })
            .clone();
    }
    static LIGHT: std::sync::OnceLock<Arc<gpui::Image>> = std::sync::OnceLock::new();
    LIGHT
        .get_or_init(|| {
            Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Svg,
                light_empty_logo_svg(subtlest).into_bytes(),
            ))
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::{
        assistant_heading_size, assistant_heading_weight, assistant_message_is_streaming,
        assistant_stream_motion, assistant_table_frame, assistant_table_header_weight,
        automation_grid_columns, automation_schedule_label, chat_content_width, civil_day_number,
        compact_header_actions_width, compact_header_controls_fit, compact_token_count,
        compute_transcript_window, conversation_composer_width, empty_greeting, error_banner_tone,
        execute_command_key,
        execute_command_limit, execute_command_overflows, execute_command_text_width,
        format_message_time, gradient_glyph_alphas, gradient_text_alpha, greeting_slot,
        header_uses_compact_navigation, message_action_fade_ms, message_actions_are_revealed,
        next_greeting_delay_ms, parse_slash_command, raw_tool_output_font_size,
        raw_tool_output_presentation, reasoning_follow_after_wheel, reasoning_roll_enter,
        reasoning_roll_exit, reasoning_scroll_at_bottom, reasoning_scroll_mask,
        reasoning_streaming_summary_is_shown, reasoning_streaming_summary_line,
        reasoning_summary_is_overflowing, reasoning_summary_is_streaming,
        reasoning_summary_row_width, reasoning_summary_scroll_left, reasoning_summary_text_budget,
        replace_reasoning_roll, resolve_greeting_font_size, resolve_queued_summary_playback,
        settle_reasoning_roll, sidebar_is_visible, skills_list_surface, split_user_input_epilogue,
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
    use gpui_kit::base::LengthExt;
    use gpui_kit::{px, relative, rgb, FlexDirection, Hsla, Overflow, Styled};
    use pi_agent_core::Role;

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
        assert_eq!(chat_content_width(px(1180.), true, true, false), px(532.));
        assert_eq!(chat_content_width(px(1179.), true, true, true), px(911.));
        assert_eq!(chat_content_width(px(819.), true, false, true), px(819.));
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

        let prose = pi_agent_core::Message::assistant("done");
        assert!(!transcript_message_is_work(&prose));
        let mut reasoning = pi_agent_core::Message::assistant("");
        reasoning.reasoning = Some("thinking".into());
        assert!(transcript_message_is_work(&reasoning));
        let mut blank = pi_agent_core::Message::assistant("  ");
        blank.reasoning = Some("  ".into());
        assert!(!transcript_message_is_work(&blank));
        assert!(transcript_message_is_work(
            &pi_agent_core::Message::tool_result("1", "bash", "ok", false)
        ));
        assert!(!transcript_message_is_work(&pi_agent_core::Message::user(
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
        assert_eq!(DRAFT_SUGGESTED_PROMPTS[0].id, "weekly-report");
        assert_eq!(DRAFT_SUGGESTED_PROMPTS[0].label_zh, "周报总结");
        assert_eq!(DRAFT_SUGGESTED_PROMPTS[0].label_en, "Weekly report");
        assert_eq!(DRAFT_SUGGESTED_PROMPTS[1].id, "bug-fix");
        assert_eq!(DRAFT_SUGGESTED_PROMPTS[1].label_zh, "报错修复");
        assert_eq!(DRAFT_SUGGESTED_PROMPTS[2].id, "make-ppt");
        assert_eq!(DRAFT_SUGGESTED_PROMPTS[3].id, "idle-tasks");
        for prompt in DRAFT_SUGGESTED_PROMPTS {
            assert!(!prompt.prompt_zh.is_empty());
            assert!(!prompt.prompt_en.is_empty());
        }
    }

    #[test]
    fn error_banner_distinguishes_stopped_and_failure() {
        assert_eq!(error_banner_tone(true), ErrorBannerTone::Stopped);
        assert_eq!(error_banner_tone(false), ErrorBannerTone::Failure);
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
            pi_agent_core::Message::user("hi"),
            pi_agent_core::Message::assistant("ok"),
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

        let err_msgs = vec![pi_agent_core::Message::tool_result(
            "1", "bash", "err", true,
        )];
        assert!(super::task_matches_filter(
            super::TaskFilter::WithErrors,
            None,
            &err_msgs
        ));
    }

    #[test]
    fn policy_mode_labels_localize_all_profiles() {
        assert_eq!(
            super::policy_mode_label(pi_agent_core::PolicyProfile::CodexStrict, false),
            "Confirm before edit"
        );
        assert_eq!(
            super::policy_mode_label(pi_agent_core::PolicyProfile::PiBalanced, true),
            "均衡模式"
        );
        assert_eq!(
            super::policy_mode_label(pi_agent_core::PolicyProfile::PiUnrestricted, false),
            "Unrestricted"
        );
    }

    #[test]
    fn transcript_render_index_resolves_cross_window_tool_calls_and_results() {
        let mut call_before = pi_agent_core::Message::assistant("");
        call_before.tool_calls = Some(vec![pi_agent_core::ToolCall {
            id: "call-1".into(),
            name: "bash".into(),
            arguments: serde_json::json!({ "command": "echo old" }),
        }]);
        let mut res_inside = pi_agent_core::Message::tool_result("call-1", "bash", "old", false);
        res_inside.id = "res-1".into();

        let mut call_inside = pi_agent_core::Message::assistant("");
        call_inside.tool_calls = Some(vec![pi_agent_core::ToolCall {
            id: "call-2".into(),
            name: "read_file".into(),
            arguments: serde_json::json!({ "path": "Cargo.toml" }),
        }]);
        let res_after = pi_agent_core::Message::tool_result("call-2", "read_file", "ok", false);

        let mut call_pending = pi_agent_core::Message::assistant("");
        call_pending.id = "pending-msg".into();
        call_pending.tool_calls = Some(vec![pi_agent_core::ToolCall {
            id: "call-3".into(),
            name: "bash".into(),
            arguments: serde_json::json!({ "command": "sleep 1" }),
        }]);

        let all = vec![&call_before, &res_inside, &call_inside, &res_after, &call_pending];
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
}
