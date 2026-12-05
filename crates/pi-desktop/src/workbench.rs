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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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

fn tool_call_arguments<'a>(
    messages: &'a [Message],
    tool_call_id: &str,
) -> Option<&'a serde_json::Value> {
    messages.iter().find_map(|message| {
        message.tool_calls.as_ref().and_then(|calls| {
            calls
                .iter()
                .find(|call| call.id == tool_call_id)
                .map(|call| &call.arguments)
        })
    })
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
            row.child(
                Icon::new(Glyph::ChevronRight)
                    .size(px(16.))
                    .flex_shrink_0()
                    .text_color(muted)
                    .opacity(summary.chevron_opacity)
                    .rotate(gpui::radians(summary.chevron_radians)),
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
fn compact_token_count(tokens: usize) -> String {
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
        sync_component_theme(&colors, self.ui_text(14.), cx);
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
                self.review_view(&colors, cx)
            } else {
                match self.selected_nav {
                    "skills" => self.skills(&colors, cx),
                    "automations" => self.automations_view(window, &colors, cx),
                    "review" => self.review_view(&colors, cx),
                    _ => self.chat(window, &colors, cx),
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
                this.search_open = true;
                this.search_input
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx);
                cx.notify();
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
            .on_action(cx.listener(|this, _: &EmergencyStop, _, cx| {
                if this.is_executing {
                    this.stop_run(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| {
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
            .bg(rgb(colors.root_bg))
            .text_color(rgb(colors.text_primary))
            .text_size(px(14.))
            .when(sidebar, |root| root.child(self.sidebar(&colors, cx)))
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
                                            .child(self.review_view(&colors, cx)),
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
                                            .child(self.artifact_pane_view(&colors, cx)),
                                    )
                                },
                            ),
                    )
                    .when(self.terminal_visible && !self.show_settings, |root| {
                        root.child(self.terminal_drawer(
                            &colors,
                            crate::panels::command_drawer_height(window.viewport_size().height),
                            cx,
                        ))
                    }),
            )
            .when(self.search_open, |root| {
                root.child(self.search_modal(&colors, cx))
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
    fn sidebar(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let query = self.search_input.read(cx).value().to_lowercase();
        let visible_conversations: Vec<_> = self
            .conversations
            .iter()
            .filter(|entry| {
                let (has_history, messages) = if entry.id == self.session.id {
                    (
                        !self.session.messages.is_empty(),
                        self.session.messages.as_slice(),
                    )
                } else if let Some(s) = self.session_history.get(&entry.id) {
                    (!s.messages.is_empty(), s.messages.as_slice())
                } else {
                    (false, &[][..])
                };
                let state = self.task_states.get(&entry.id);
                has_history
                    && (query.is_empty() || entry.title.to_lowercase().contains(&query))
                    && task_matches_filter(self.task_filter, state, messages)
            })
            .collect();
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
                                                                cx.notify();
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
                        sidebar_action("skills-nav", self.tr("插件市场", "Plugins"), Glyph::Blocks)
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
                                    .disabled(
                                        self.any_session_executing() || self.project_selecting,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            this.select_project(None, window, cx);
                                        },
                                    )),
                                ),
                        )
                        .when(!visible_conversations.is_empty(), |list| {
                            list.child(
                                Button::new("sidebar-workspace")
                                    .ghost()
                                    .small()
                                    .h(SIDEBAR_NAV_ROW_HEIGHT)
                                    .rounded(SIDEBAR_NAV_RADIUS)
                                    .justify_start()
                                    .px(px(8.))
                                    .w_full()
                                    .disabled(
                                        self.any_session_executing() || self.project_selecting,
                                    )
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
                        })
                        .child(
                            div()
                                .px_2()
                                .pt(px(16.))
                                .pb_1()
                                .text_size(px(12.))
                                .font_medium()
                                .text_color(rgba(c.foreground_subtlest))
                                .child(self.tr("任务", "Tasks")),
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
                            let fork_id = entry.id.clone();
                            let delete_id = entry.id.clone();
                            let app = cx.entity().downgrade();
                            let fork_label = self.tr("分叉会话", "Fork session");
                            let delete_label = self.tr("删除会话", "Delete session");
                            let row_executing = self.is_session_executing(&entry.id);
                            let row_needs_approval = self.session_needs_approval(&entry.id);
                            let row_unread = self.unread_completed_sessions.contains(&entry.id);
                            let row_has_error = self
                                .task_states
                                .get(&entry.id)
                                .and_then(|s| s.error.as_ref())
                                .is_some();
                            div()
                                .w_full()
                                .h_flex()
                                .items_center()
                                .gap(px(2.))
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
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .flex_1()
                                                        .truncate()
                                                        .text_size(px(14.))
                                                        .child(entry.title.clone()),
                                                ),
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
                                                let fork_app = app.clone();
                                                let del_app = app.clone();
                                                let fork_target = fork_id.clone();
                                                let del_target = delete_id.clone();
                                                menu.item(PopupMenuItem::new(fork_label).on_click(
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
                        })),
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
                                                    .bg(rgba(c.foreground_subtle)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_normal()
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr("连接使用", "Connect")),
                                    ),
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
    fn workspace_name(&self) -> String {
        self.workspace_dir
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.workspace_dir.display().to_string())
    }
    fn search_modal(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let query = self.search_input.read(cx).value().trim().to_lowercase();
        let has_query = !query.is_empty();

        let matching_conversations: Vec<_> = self
            .conversations
            .iter()
            .filter(|entry| {
                let has_history = if entry.id == self.session.id {
                    !self.session.messages.is_empty()
                } else {
                    self.session_history
                        .get(&entry.id)
                        .map(|s| !s.messages.is_empty())
                        .unwrap_or(false)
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
                            .when(matching_conversations.is_empty(), |list| {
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
                            })),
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
                            title_row
                                .child(
                                    Button::new("header-workspace-folder")
                                        .ghost()
                                        .small()
                                        .h(px(28.))
                                        .w(px(28.))
                                        .rounded(px(8.))
                                        .icon(Glyph::Folder)
                                        .tooltip(self.workspace_dir.display().to_string())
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
                        },
                    ),
            )
            .child(icon_button(
                "header-help",
                self.tr("帮助", "Help"),
                Glyph::CircleQuestionMark,
            ))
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

    fn chat(&self, window: &mut Window, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let content_width = chat_content_width(
            window.viewport_size().width,
            self.sidebar_visible,
            self.review_visible || self.workflow_pane_active(),
            crate::panels::review_uses_single_column(window.viewport_size().width),
        );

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
                                .child(self.composer(content_width, c, window, cx))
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
            self.scroll.scroll_to_bottom();
        }
        div()
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .children(self.goal_banner(c, cx))
            .child(
                div()
                    .id("transcript")
                    .track_focus(&self.transcript_focus)
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                        let modifiers = event.keystroke.modifiers;
                        if !this.transcript_focus.is_focused(window)
                            || modifiers.control
                            || modifiers.platform
                            || modifiers.alt
                        {
                            return;
                        }
                        let offset = this.scroll.offset();
                        if let Some((top, pinned)) = crate::transcript_scroll::keyboard_target(
                            &event.keystroke.key,
                            modifiers.shift,
                            -offset.y / px(1.),
                            this.scroll.max_offset().y / px(1.),
                            this.scroll.bounds().size.height / px(1.),
                        ) {
                            this.scroll_pinned = pinned;
                            this.scroll.set_offset(point(offset.x, px(-top)));
                            if pinned {
                                this.scroll.scroll_to_bottom();
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
                    .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, window, cx| {
                        let delta_y = event.delta.pixel_delta(window.line_height()).y;
                        let current = this.scroll.offset();
                        let max = this.scroll.max_offset();
                        let distance_to_bottom = (max.y + current.y).max(px(0.));
                        this.scroll_pinned = crate::transcript_scroll::after_wheel(
                            this.scroll_pinned,
                            delta_y / px(1.),
                            distance_to_bottom / px(1.),
                            max.y > px(0.),
                        );
                        cx.notify();
                    }))
                    .v_flex()
                    .items_center()
                    .pb(px(20.))
                    .children({
                        let visible_messages: Vec<_> = self
                            .session
                            .messages
                            .iter()
                            .filter(|message| message.role != pi_agent_core::Role::System)
                            .collect();
                        let file_summaries = crate::file_summary::by_row(
                            &visible_messages,
                            self.task_states.get(&self.session.id),
                        );
                        // Build the rows before the temporary message list drops.
                        // A lazy iterator would borrow that list past the block.
                        let mut rows = Vec::with_capacity(visible_messages.len());
                        for (index, message) in visible_messages.iter().enumerate() {
                            let continues_work = index > 0
                                && transcript_message_is_work(visible_messages[index - 1])
                                && transcript_message_is_work(message);
                            let mut row = div()
                                .w_full()
                                .max_w(conversation_composer_width(content_width))
                                .min_w_0()
                                .px(transcript_turn_padding(content_width))
                                .v_flex()
                                .items_stretch()
                                .gap(px(20.))
                                .pt(transcript_row_top(
                                    index,
                                    message.role == pi_agent_core::Role::User,
                                    continues_work,
                                ))
                                .child(self.message(message, content_width, c, window, cx));
                            if let Some(state) = self.task_states.get(&self.session.id) {
                                for workflow in state
                                    .workflows
                                    .iter()
                                    .filter(|w| w.parent_message_id == message.id)
                                {
                                    row = row.child(self.workflow_card(workflow, c, cx));
                                }
                            }
                            if let Some(summary) = file_summaries.get(&index) {
                                row = row.child(self.file_summary_panel(
                                    &summary.turn_id,
                                    &summary.changes,
                                    c,
                                    window,
                                    cx,
                                ));
                            }
                            rows.push(row);
                        }
                        rows
                    }),
            )
            .children(self.pending_recovery_banner(content_width, c, cx))
            .children(self.powershell_upgrade_notice(content_width, false, c, cx))
            .children(self.codex_import_notice(content_width, false, c, cx))
            .child(self.queue_view(content_width, c, cx))
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(self.composer(content_width, c, window, cx))
                    .when(
                        !self.scroll_pinned && self.scroll.max_offset().y > px(0.),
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
                                        this.scroll.scroll_to_bottom();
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
            emphasis,
        };
        (summary, label)
    }
    fn track_message_hover(
        &self,
        id: String,
        row: Div,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let hover_id = id.clone();
        row.id(SharedString::from(format!("message-hover-{id}")))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    if this.hovered_message.as_deref() != Some(hover_id.as_str()) {
                        this.hovered_message = Some(hover_id.clone());
                        cx.notify();
                    }
                } else if this.hovered_message.as_deref() == Some(hover_id.as_str()) {
                    this.hovered_message = None;
                    cx.notify();
                }
            }))
    }

    fn arm_copy_reset(&self, id: String, cx: &mut Context<Self>) {
        *self.copy_reset.borrow_mut() = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1200))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.copied_message.as_deref() == Some(id.as_str()) {
                    this.copied_message = None;
                    cx.notify();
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
                cx.notify();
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

    fn render_assistant_content(
        &self,
        message_id: &str,
        text: &str,
        c: &ThemeColors,
        fade: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let segments =
            crate::generative_ui::parse_message_segments_with_workspace(text, &self.workspace_dir);
        let font_size = f32::from(self.preferences.ui_font_size_px);
        let is_dark = Theme::global(cx).is_dark();
        let mut elements = Vec::new();

        for (idx, segment) in segments.into_iter().enumerate() {
            match segment {
                crate::generative_ui::ContentSegment::Markdown(md) => {
                    if !md.is_empty() {
                        elements.push(
                            assistant_markdown(
                                font_size,
                                format!("assistant-{message_id}-{idx}"),
                                md,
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
        // Opacity on this row hides every descendant, including a focused button,
        // so the row itself has to become opaque for focus-within.
        let revealed = message_actions_are_revealed(
            self.hovered_message.as_deref() == Some(message_id),
            focus.contains_focused(window, cx),
        );
        let opacity = message_action_opacity(
            format!("message-actions-{message_id}").into(),
            revealed,
            self.preferences.reduced_motion,
            window,
            cx,
        );
        let copied = self.copied_message.as_deref() == Some(message_id);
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
            .opacity(opacity)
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
                        cx.notify();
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
                            cx.notify();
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
                            cx.notify();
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
        } else {
            row = row.child(
                Button::new(format!("edit-{message_id}"))
                    .ghost()
                    .w(px(24.))
                    .h(px(24.))
                    .p_0()
                    .rounded(px(6.))
                    .tooltip(edit_label)
                    .accessibility_label(edit_label)
                    .child(
                        Icon::new(Glyph::Pencil)
                            .size(px(14.))
                            .text_color(rgba(c.foreground_subtle)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.input_state.update(cx, |input, cx| {
                            input.set_value(edit_text.clone(), window, cx);
                        });
                        this.drafts
                            .insert(this.session.id.clone(), edit_text.clone());
                        this.persist_active_session();
                        this.focus_composer(window, cx);
                        cx.notify();
                    })),
            );
        }

        row
    }

    fn message(
        &self,
        message: &Message,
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
            if body.trim().is_empty()
                && epilogue.is_none()
                && attached_skills.is_empty()
                && attached_files.is_empty()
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

            if !body.trim().is_empty() {
                let text: SharedString = body.to_string().into();
                let run = gpui::TextRun {
                    len: text.len(),
                    font: window.text_style().font(),
                    color: rgb(c.text_primary).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let text_height = window
                    .text_system()
                    .shape_text(
                        text.clone(),
                        self.ui_text(14.),
                        &[run],
                        Some(user_message_text_width(bubble_width)),
                        None,
                    )
                    .ok()
                    .map(|lines| {
                        lines
                            .iter()
                            .map(|line| {
                                line.size(user_message_line_height(self.ui_text(14.)))
                                    .height
                            })
                            .sum::<Pixels>()
                    });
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
                                        cx.notify();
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
                                cx.notify();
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
            let arguments = tool_call_arguments(&self.session.messages, &id).cloned();
            let command_text = argument_text(arguments.as_ref(), "command")
                .filter(|_| matches!(tool.name.as_str(), "bash" | "execute" | "shell"))
                .map(str::to_owned);
            let mut copy = tool_summary_copy(
                &tool.name,
                arguments.as_ref(),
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
            let revealed = summary_disclosure_is_visible(
                expanded,
                self.hovered_tool.as_deref() == Some(id.as_str()),
            );
            let (opacity, radians) = disclosure_motion(
                DisclosureMotionOptions {
                    id: format!("tool-chevron-{id}").into(),
                    revealed,
                    expanded,
                    reduced_motion: self.preferences.reduced_motion,
                    duration_ms: 200,
                    ease: [0.0, 0.0, 0.2, 1.0],
                },
                window,
                cx,
            );
            summary.chevron_opacity = opacity;
            summary.chevron_radians = radians;
            let tooltip = if tool.is_error && !tool.output.trim().is_empty() {
                clip_tooltip(tool.output.trim())
            } else {
                label.clone()
            };
            return view
                .gap(px(0.))
                .child(
                    div()
                        .id(format!("tool-hover-{id}"))
                        .max_w_full()
                        .self_start()
                        .on_hover(cx.listener({
                            let hover_id = id.clone();
                            move |this, hovered: &bool, _, cx| {
                                if *hovered {
                                    if this.hovered_tool.as_deref() != Some(hover_id.as_str()) {
                                        this.hovered_tool = Some(hover_id.clone());
                                        cx.notify();
                                    }
                                } else if this.hovered_tool.as_deref() == Some(hover_id.as_str()) {
                                    this.hovered_tool = None;
                                    cx.notify();
                                }
                            }
                        }))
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
                                        cx.notify();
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
                                argument_text(arguments.as_ref(), "action").unwrap_or("screenshot");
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
        let last_message_id = self
            .session
            .messages
            .iter()
            .rev()
            .find(|message| message.role != pi_agent_core::Role::System)
            .map(|message| message.id.as_str());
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
            let reasoning_revealed = summary_disclosure_is_visible(
                expanded,
                self.hovered_reasoning.as_deref() == Some(id.as_str()),
            );
            let (reasoning_opacity, reasoning_radians) = disclosure_motion(
                DisclosureMotionOptions {
                    id: format!("reasoning-chevron-{}", message.id).into(),
                    revealed: reasoning_revealed,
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
                        .id(format!("reasoning-hover-{id}"))
                        .max_w_full()
                        .self_start()
                        .on_hover(cx.listener({
                            let hover_id = id.clone();
                            move |this, hovered: &bool, _, cx| {
                                if *hovered {
                                    if this.hovered_reasoning.as_deref() != Some(hover_id.as_str())
                                    {
                                        this.hovered_reasoning = Some(hover_id.clone());
                                        cx.notify();
                                    }
                                } else if this.hovered_reasoning.as_deref()
                                    == Some(hover_id.as_str())
                                {
                                    this.hovered_reasoning = None;
                                    cx.notify();
                                }
                            }
                        }))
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
                                            div().flex_shrink_0().opacity(reasoning_opacity).child(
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
                let finished = self.session.messages.iter().any(|m| {
                    m.tool_result
                        .as_ref()
                        .is_some_and(|r| r.tool_call_id == call.id)
                });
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
                calls.iter().any(|call| {
                    !self.session.messages.iter().any(|candidate| {
                        candidate
                            .tool_result
                            .as_ref()
                            .is_some_and(|result| result.tool_call_id == call.id)
                    })
                })
            });
        // The work cluster uses the 16px flex gap. Prose after it is a separate
        // flow item, so add the remaining 4px to reach the 20px turn gap.
        let rendered = view.when(!copy_text.is_empty(), |view| {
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
                                cx.notify();
                            })),
                    ),
                )
            })
    }

    fn composer(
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
        let slash_suggestions: Vec<&'static slash_commands::SlashCommandSpec> = if self.is_executing
        {
            Vec::new()
        } else {
            extract_active_slash_query(&draft_text)
                .map(|query| filter_slash_commands(query).into_iter().take(6).collect())
                .unwrap_or_default()
        };
        let (skill_mention_token, skill_suggestions, file_mention_token, file_suggestions) =
            if !self.is_executing && slash_suggestions.is_empty() {
                match mentions::extract_active_mention(&draft_text) {
                    Some(mentions::ActiveMention::Skill { token_start, query }) => (
                        Some(token_start),
                        mentions::filter_skills(self.skill_registry.all(), query),
                        None,
                        Vec::new(),
                    ),
                    Some(mentions::ActiveMention::File { token_start, query }) => (
                        None,
                        Vec::new(),
                        Some(token_start),
                        mentions::filter_workspace_files(&self.workspace_files, query),
                    ),
                    None => (None, Vec::new(), None, Vec::new()),
                }
            } else {
                (None, Vec::new(), None, Vec::new())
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
        let toolbar_fit = composer_toolbar::fit(
            (surface_width - px(26.)).max(px(0.)),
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
        let composer_inspect_hint = self.tr("点击查看说明", "Click to view instructions");
        let composer_remove_label = self.tr("移除技能", "Remove skill");
        let composer_remove_file_label = self.tr("移除文件", "Remove file");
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
        composer_dock(empty)
            .children(self.approval_card(target_width, empty, c, cx))
            .children(self.run_notice(target_width, empty, c, cx))
            .child(
                composer_column(target_width, empty)
                    .when(!slash_suggestions.is_empty(), |col| {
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
                                    let name = if is_zh {
                                        skill.name.clone()
                                    } else {
                                        skill.name_en.clone()
                                    };
                                    let desc = if is_zh {
                                        skill.description.clone()
                                    } else {
                                        skill.description_en.clone()
                                    };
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
                    .when(!file_suggestions.is_empty(), |col| {
                        let token_start = file_mention_token.unwrap_or(0);
                        let cleaned_draft =
                            mentions::strip_active_mention(&draft_text, token_start);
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
                            .hover(|style| style.border_color(rgba(c.dock_border_active)))
                            .focus(|style| {
                                style
                                    .border_color(rgba(c.dock_border_active))
                                    .bg(rgb(c.dock_bg))
                            })
                            .when(!attached_skills.is_empty() || !attached_files.is_empty(), |surface| {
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
                                                        let busy = self.is_executing;
                                                        move |menu, _, _| {
                                                            let skills_app = app.clone();
                                                            let files_app = app.clone();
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
                                                    .disabled(voice_transcribing)
                                                    .tooltip(voice_label)
                                                    .accessibility_label(voice_label)
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.toggle_voice_input(window, cx)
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
                                            )),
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
                                                                let selected = app
                                                                    .upgrade()
                                                                    .map(|app| {
                                                                        app.read(cx)
                                                                            .model_identifier
                                                                            .clone()
                                                                    });
                                                                for (name, id) in MODELS {
                                                                    let app = app.clone();
                                                                    let model = id.to_string();
                                                                    menu = menu.item(
                                                                        PopupMenuItem::new(*name)
                                                                            .checked(
                                                                                selected.as_deref()
                                                                                    == Some(*id),
                                                                            )
                                                                            .on_click(
                                                                                move |_,
                                                                                      window,
                                                                                      cx| {
                                                                                    let _ = app.update(
                                                                                        cx,
                                                                                        |this, cx| {
                                                                                            if this.is_executing { return; }
                                                                                            this.model_identifier = model.clone();
                                                                                            this.preferences.model = model.clone();
                                                                                            this.persist_active_session();
                                                                                            this.settings_saved = false;
                                                                                            this.settings_model_input.update(cx, |input, cx| {
                                                                                                input.set_value(model.clone(), window, cx);
                                                                                            });
                                                                                            cx.notify();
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
                                            .when(self.tokens_used > 0, |row| {
                                                row.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_size(self.ui_text(12.))
                                                        .line_height(relative(1.5))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(token_label),
                                                )
                                            })
                                            .when(self.is_executing, |row| {
                                                row.child(
                                                    composer_toolbar::icon_button(
                                                        "enqueue",
                                                        Glyph::Plus,
                                                    )
                                                    .ghost()
                                                    .accessibility_label(self.tr("加入队列", "Queue message"))
                                                    .tooltip(self.tr("加入队列", "Queue message"))
                                                    .disabled(
                                                        self.input_state
                                                            .read(cx)
                                                            .value()
                                                            .trim()
                                                            .is_empty(),
                                                    )
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.trigger_send(window, cx)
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
                                                            .is_empty(),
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
                                    cx.notify();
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
                panel.child(
                    div()
                        .border_t_1()
                        .border_color(rgba(c.settings_border))
                        .v_flex()
                        .children(items.into_iter().enumerate().map(|(idx, item)| {
                            let open_path = item.path.clone();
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
                            )
                        })),
                )
            })
            .into_any_element()
    }
    fn skills(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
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
                    "{} {} {} {}",
                    skill.name, skill.name_en, skill.description, skill.description_en
                )
                .to_lowercase()
                .contains(&query)
            })
            .collect();
        div()
            .id("skills-scroll")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .v_flex()
            .p_6()
            .gap_4()
            .child(heading(self.t().skills_tools))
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
                            (None, self.t().skills_cat_all),
                            (Some(SkillCategory::Office), self.t().skills_cat_office),
                            (
                                Some(SkillCategory::Scientific),
                                self.t().skills_cat_scientific,
                            ),
                            (
                                Some(SkillCategory::Financial),
                                self.t().skills_cat_financial,
                            ),
                            (Some(SkillCategory::General), self.t().skills_cat_core),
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
                view.child(div().child(self.tr("没有匹配的技能", "No matching skills")))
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
                            .child(self.tr("内置技能", "Built-in skills")),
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
                        let name = if self.language == Language::Chinese {
                            skill.name.clone()
                        } else {
                            skill.name_en.clone()
                        };
                        let description = if self.language == Language::Chinese {
                            skill.description.clone()
                        } else {
                            skill.description_en.clone()
                        };
                        let attached = self.active_draft_skills().iter().any(|id| id == &skill.id);
                        let skill_id = skill.id.clone();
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
                                        self.tr("查看详情", "View details")
                                    ))
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .v_flex()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(14.))
                                                    .font_medium()
                                                    .child(name),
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
                            .child(
                                action(
                                    format!("use-{}", skill.id),
                                    if attached {
                                        self.tr("已添加", "Added")
                                    } else {
                                        self.tr("用于任务", "Use in task")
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
        let chinese = self.language == Language::Chinese;
        let name = if chinese { &skill.name } else { &skill.name_en }.clone();
        let description = if chinese {
            &skill.description
        } else {
            &skill.description_en
        }
        .clone();
        let instructions = skill.system_prompt_snippet.clone();
        let examples = skill.cli_examples.clone();
        let id = skill.id.clone();
        let description_label = self.tr("描述", "Description");
        let instructions_label = self.tr("技能指令", "Instructions");
        let examples_label = self.tr("命令示例", "Command examples");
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
                                                        div()
                                                    .v_flex()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_size(px(14.))
                                                            .line_height(px(20.))
                                                            .font_medium()
                                                            .child(example.title.clone()),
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
                                                            .child(example.description.clone()),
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
    fn automations_view(
        &self,
        window: &Window,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let create = action(
            "create-automation",
            self.tr("新建自动化", "New automation"),
            Glyph::Plus,
        )
        .on_click(cx.listener(|this, _, window, cx| this.edit_automation(None, window, cx)));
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
                    .child(create),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr(
                        "应用打开时按间隔运行；关闭期间跳过。保存后默认暂停，启用后执行。",
                        "Runs at intervals while the app is open. Missed runs are skipped. New schedules start paused.",
                    )),
            )
            .when(self.automation_form, |view| {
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
                        .child(automation_field(
                            self.tr("间隔（分钟）", "Interval (minutes)"),
                            &self.automation_minutes,
                            c,
                        ))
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
            .when(self.automations.is_empty(), |view| {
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
            .when(!self.automations.is_empty(), |view| {
                view.child(div().grid().grid_cols(automation_grid_columns(window.viewport_size().width)).gap_4()
                    .children(self.automations.iter().map(|job| {
                        let edit = job.id.clone();
                        let job_id = job.id.clone();
                        let app = cx.entity().downgrade();
                        let enabled = job.enabled;
                        let busy = self.is_executing;
                        let toggle_label = if enabled { self.tr("暂停", "Pause") } else { self.tr("启用", "Enable") };
                        let edit_label = self.tr("编辑", "Edit");
                        let run_label = self.tr("立即运行", "Run now");
                        let delete_label = self.tr("删除", "Delete");
                        div().relative().h(px(132.)).min_w_0()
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
                                    .child(div().h(px(24.)).h_flex().gap_2().min_w_0().text_size(px(14.)).text_color(rgba(c.foreground_subtle))
                                        .child(Icon::new(Glyph::Clock).size(px(16.)))
                                        .child(div().flex_1().min_w_0().truncate().child(automation_schedule_label(job.minutes, self.language == Language::Chinese)))
                                        .child(div().rounded(px(6.)).px(px(6.)).py(px(2.)).bg(rgba(c.card_user_bg)).child(if enabled {self.tr("已启用", "Enabled")} else {self.tr("已暂停", "Paused")}))))
                                .on_click(cx.listener(move |this, _, window, cx| this.edit_automation(Some(edit.clone()), window, cx))))
                            .child(icon_button(format!("automation-menu-{}", job.id), self.tr("任务操作", "Task actions"), Glyph::Ellipsis)
                                .w(px(24.)).h(px(24.)).rounded(px(6.))
                                .absolute().right(px(12.)).top(px(12.))
                                .dropdown_menu(move |menu, _, _| {
                                    let toggle_app=app.clone();let toggle_id=job_id.clone();
                                    let run_app=app.clone();let run_id=job_id.clone();
                                    let edit_app=app.clone();let edit_id=job_id.clone();
                                    let delete_app=app.clone();let delete_id=job_id.clone();
                                    menu.item(PopupMenuItem::new(toggle_label).on_click(move |_, _, cx| {
                                        let _=toggle_app.update(cx, |this, cx| {
                                            if let Some(job)=this.automations.iter_mut().find(|job|job.id==toggle_id) {
                                                job.enabled = !job.enabled;
                                                job.next_run=desktop_state::now()+u64::from(job.minutes)*60;
                                            }
                                            this.persist_active_session();cx.notify();
                                        });
                                    }))
                                    .item(PopupMenuItem::new(run_label).disabled(busy).on_click(move |_, window, cx| {
                                        let _=run_app.update(cx, |this, cx| {
                                            if this.is_executing {return;}
                                            if let Some(prompt)=this.automations.iter().find(|job|job.id==run_id).map(|job|job.prompt.clone()) {
                                                this.new_conversation(window,cx);this.submit_prompt(prompt,cx);
                                            }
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
        conversation_composer_width, empty_greeting, error_banner_tone, execute_command_key,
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
}
