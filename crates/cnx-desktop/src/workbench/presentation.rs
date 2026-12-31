use super::*;

pub(super) const USER_MESSAGE_BREAKPOINT: Pixels = px(624.);
pub(super) const USER_MESSAGE_MAX_WIDTH: Pixels = px(576.);
pub(super) const USER_MESSAGE_COLLAPSED_MAX_HEIGHT: f32 = 120.;
pub(super) const USER_MESSAGE_OVERFLOW_TOLERANCE: f32 = 1.;
pub(super) const USER_MESSAGE_HEIGHT_TRANSITION_MS: u64 = 300;
pub(super) const USER_MESSAGE_HEIGHT_EASE: [f32; 4] = [0., 0., 0.2, 1.];
pub(super) const USER_MESSAGE_PADDING_X: Pixels = px(16.);
pub(super) const USER_MESSAGE_PADDING_Y: Pixels = px(12.);
pub(super) const USER_MESSAGE_BORDER: Pixels = px(1.);

pub(super) fn user_message_bubble_frame(max_width: Pixels, colors: &ThemeColors) -> Div {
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

pub(super) fn user_message_text_width(bubble_width: Pixels) -> Pixels {
    (bubble_width - (USER_MESSAGE_PADDING_X + USER_MESSAGE_BORDER) * 2.).max(px(1.))
}

pub(super) fn user_message_disclosure_button(
    id: impl Into<gpui::ElementId>,
    expanded: bool,
) -> Button {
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
pub(super) struct UserMessageDisclosurePaint {
    pub(super) background: Hsla,
    pub(super) border: Hsla,
}

pub(super) fn user_message_disclosure_paint(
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

pub(super) fn user_message_disclosure_color_duration(reduced_motion: bool) -> std::time::Duration {
    std::time::Duration::from_millis(if reduced_motion { 0 } else { 150 })
}

pub(super) fn user_message_disclosure_action_key(
    id: SharedString,
    phase: &'static str,
) -> ElementId {
    (ElementId::from(id), phase).into()
}

#[derive(IntoElement)]
pub(super) struct UserMessageDisclosure {
    pub(super) id: SharedString,
    pub(super) button: Button,
    pub(super) expanded: bool,
    pub(super) colors: ThemeColors,
    pub(super) reduced_motion: bool,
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

pub(super) fn user_epilogue_toggle(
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

pub(super) fn user_message_bubble_width(content_width: Pixels) -> Pixels {
    let available = transcript_content_width(content_width);
    if content_width >= USER_MESSAGE_BREAKPOINT {
        available.min(USER_MESSAGE_MAX_WIDTH)
    } else {
        available
    }
}

pub(super) fn user_message_content_is_expandable(measured_height: Pixels) -> bool {
    measured_height / px(1.) > USER_MESSAGE_COLLAPSED_MAX_HEIGHT + USER_MESSAGE_OVERFLOW_TOLERANCE
}

pub(super) fn user_message_disclosure_is_visible(
    expanded: bool,
    measured_height: Option<Pixels>,
) -> bool {
    expanded || measured_height.is_some_and(user_message_content_is_expandable)
}

pub(super) fn user_message_height_target(
    expanded: bool,
    measured_height: Option<Pixels>,
) -> Option<Pixels> {
    measured_height.map(|height| {
        if expanded {
            height.max(px(USER_MESSAGE_COLLAPSED_MAX_HEIGHT))
        } else {
            px(USER_MESSAGE_COLLAPSED_MAX_HEIGHT)
        }
    })
}

pub(super) fn user_message_height_duration(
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

pub(super) fn user_message_height_motion(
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

pub(super) fn user_message_content_frame(font_size: Pixels, max_height: Option<Pixels>) -> Div {
    div()
        .min_w_0()
        .text_size(font_size)
        .line_height(user_message_line_height(font_size))
        .overflow_hidden()
        .when_some(max_height, |body, height| body.max_h(height))
}

pub(super) fn user_message_fade_height(
    measured_height: Option<Pixels>,
    max_height: Option<Pixels>,
) -> Pixels {
    let cap = max_height.unwrap_or(px(USER_MESSAGE_COLLAPSED_MAX_HEIGHT));
    measured_height.unwrap_or(cap).min(cap) * 0.3
}

pub(super) fn user_message_line_height(font_size: Pixels) -> Pixels {
    // Ordinary user content inherits Tailwind preflight's unitless leading.
    font_size * 1.5
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UserInlineAttachment {
    pub kind: String,
    pub title: String,
    pub meta: String,
    pub content: String,
}

/// Splits composer-pasted/attached file blocks (`[Attached file: ...]`, `[Pasted text: ...]`,
/// `[Context: ...]`) out of a user message body so the chat bubble can render the user's
/// typed command first and show attachment contents as collapsed chips instead of inline text.
pub(crate) fn split_user_inline_attachments(text: &str) -> (String, Vec<UserInlineAttachment>) {
    let lines: Vec<&str> = text.lines().collect();
    let mut body_lines: Vec<&str> = Vec::new();
    let mut attachments: Vec<UserInlineAttachment> = Vec::new();
    let mut idx = 0usize;
    while idx < lines.len() {
        let line = lines[idx];
        let trimmed = line.trim();
        let header = ["[Attached file: ", "[Pasted text: ", "[Context: "]
            .into_iter()
            .find_map(|prefix| {
                trimmed
                    .strip_prefix(prefix)
                    .and_then(|rest| rest.strip_suffix(']'))
                    .map(|inner| (prefix, inner))
            });
        if let Some((_, inner)) = header {
            // Header parts are joined by " · ": title · N lines · M bytes
            let parts: Vec<&str> = inner.split(" · ").collect();
            let has_fence = lines
                .get(idx + 1)
                .is_some_and(|l| l.trim_start().starts_with("```"));
            if has_fence {
                let mut end_idx = None;
                for j in (idx + 2)..lines.len() {
                    if lines[j].trim() == "```" {
                        end_idx = Some(j);
                        break;
                    }
                }
                if let Some(end) = end_idx {
                    let content = lines[(idx + 2)..end].join("\n");
                    let kind = if trimmed.starts_with("[Attached file: ") {
                        "附件"
                    } else if trimmed.starts_with("[Context: ") {
                        "上下文"
                    } else {
                        "粘贴文本"
                    };
                    let title = parts.first().copied().unwrap_or("").to_string();
                    let meta = if parts.len() > 1 {
                        parts[1..].join(" · ")
                    } else {
                        String::new()
                    };
                    attachments.push(UserInlineAttachment {
                        kind: kind.to_string(),
                        title,
                        meta,
                        content,
                    });
                    idx = end + 1;
                    continue;
                }
            }
        }
        body_lines.push(line);
        idx += 1;
    }
    let body = body_lines.join("\n").trim().to_string();
    (body, attachments)
}

/// Separates the user's prompt text from an engine-injected epilogue (e.g., quality
/// standards, result JSON schema, or engine instructions).
///
/// Matches native desktop `splitUserInputEpilogue`:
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
/// matching native desktop's `trimEpilogueLead`.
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

pub(super) struct ToolOutputChrome {
    pub(super) pad_x: Pixels,
    pub(super) pad_y: Pixels,
    pub(super) radius: Pixels,
    pub(super) before: Pixels,
    pub(super) after: Pixels,
    pub(super) bordered: bool,
}

/// Expanded tool output. Terminal tools use the execute panel; everything else
/// uses the fallback surface. The content shell's 8px top padding is included.
pub(super) fn tool_output_chrome(name: &str) -> ToolOutputChrome {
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

pub(super) fn raw_tool_output_presentation(name: &str) -> (Pixels, Pixels) {
    // Default 14px interface size. Rendered text uses the live interface token.
    let terminal = matches!(name, "bash" | "execute" | "shell");
    (
        raw_tool_output_font_size(name, 14.),
        px(if terminal { 100. } else { 200. }),
    )
}

/// Terminal output is `text-ui-base`. Fallback raw output is `text-ui-xs`.
pub(super) fn raw_tool_output_font_size(name: &str, interface_px: f32) -> Pixels {
    if matches!(name, "bash" | "execute" | "shell") {
        px(interface_px)
    } else {
        px((interface_px - 4.).max(0.))
    }
}

pub(super) fn terminal_summary_hides_detail(name: &str, expanded: bool, has_command: bool) -> bool {
    expanded && has_command && matches!(name, "bash" | "execute" | "shell")
}

pub(super) fn execute_command_key(session_id: &str, tool_id: &str) -> String {
    format!(
        "execute-command:{}:{session_id}:{}:{tool_id}",
        session_id.len(),
        tool_id.len()
    )
}

pub(super) fn execute_command_text_width(row_width: Pixels, prompt_width: Pixels) -> Pixels {
    // Panel padding and border (34px), then the prompt and its 8px gap.
    (row_width - px(34.) - px(8.) - prompt_width).max(px(1.))
}

pub(super) const EXECUTE_COMMAND_LINE_PX: f32 = 20.;

/// Collapsed command is `max-h-[3lh]`; the open body is `max-h-[10lh]`.
pub(super) fn execute_command_limit(expanded: bool) -> Pixels {
    px(EXECUTE_COMMAND_LINE_PX * if expanded { 10. } else { 3. })
}

/// The reference shows the toggle once the collapsed body overflows by more than 1px.
pub(super) fn execute_command_overflows(measured_height: Pixels) -> bool {
    measured_height.as_f32() > EXECUTE_COMMAND_LINE_PX * 3. + 1.
}

/// `pi-stream-text-in`: 900ms, cubic-bezier(0.16, 1, 0.3, 1). The stylesheet
/// leaves the per-token delay at 0, so one update fades together.
pub(super) fn assistant_stream_motion() -> gpui_kit::base::TextViewMotion {
    gpui_kit::base::TextViewMotion::default()
        .with_stream_fade(std::time::Duration::from_millis(900))
        .with_stream_fade_easing(
            gpui_kit::base::Easing::cubic_bezier(0.16, 1.0, 0.3, 1.0).expect("stream fade curve"),
        )
}

pub(crate) fn escape_single_tilde_markdown(raw: &str) -> String {
    if !raw.contains('~') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len() + 16);
    let mut in_fence = false;
    let mut fence_marker = '\0';
    let mut fence_len = 0usize;
    for (line_idx, line) in raw.split('\n').enumerate() {
        if line_idx > 0 {
            out.push('\n');
        }
        let trimmed = line.trim_start();
        let first_ch = trimmed.chars().next().unwrap_or('\0');
        if matches!(first_ch, '`' | '~') {
            let run = trimmed.chars().take_while(|&c| c == first_ch).count();
            if run >= 3 {
                if !in_fence {
                    in_fence = true;
                    fence_marker = first_ch;
                    fence_len = run;
                    out.push_str(line);
                    continue;
                } else if first_ch == fence_marker
                    && run >= fence_len
                    && trimmed[run..].trim().is_empty()
                {
                    in_fence = false;
                    out.push_str(line);
                    continue;
                }
            }
        }
        if in_fence {
            out.push_str(line);
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0usize;
        let mut inline_tick_len = 0usize;
        while i < chars.len() {
            let ch = chars[i];
            if ch == '`' {
                let mut tick_run = 1usize;
                while i + tick_run < chars.len() && chars[i + tick_run] == '`' {
                    tick_run += 1;
                }
                for _ in 0..tick_run {
                    out.push('`');
                }
                if inline_tick_len == 0 {
                    inline_tick_len = tick_run;
                } else if inline_tick_len == tick_run {
                    inline_tick_len = 0;
                }
                i += tick_run;
                continue;
            }
            if inline_tick_len == 0 && ch == '~' {
                let mut tilde_run = 1usize;
                while i + tilde_run < chars.len() && chars[i + tilde_run] == '~' {
                    tilde_run += 1;
                }
                let prev_escaped = i > 0 && chars[i - 1] == '\\';
                if tilde_run == 1 && !prev_escaped {
                    out.push('\\');
                    out.push('~');
                } else {
                    for _ in 0..tilde_run {
                        out.push('~');
                    }
                }
                i += tilde_run;
                continue;
            }
            out.push(ch);
            i += 1;
        }
    }
    out
}

pub(super) fn assistant_markdown(
    font_size: f32,
    id: impl Into<gpui::ElementId>,
    markdown: impl Into<SharedString>,
    colors: &ThemeColors,
    fade: bool,
    cx: &gpui::App,
) -> gpui_kit::base::TextView {
    let md_shared: SharedString = markdown.into();
    let safe_md: SharedString = if md_shared.contains('~') {
        escape_single_tilde_markdown(md_shared.as_ref()).into()
    } else {
        md_shared
    };
    let mut view = gpui_kit::base::TextView::markdown(id, safe_md)
        .selectable(true)
        .text_size(px(font_size))
        .line_height(px(font_size * 1.75))
        .style(assistant_text_style(font_size, colors, cx));
    if fade {
        view = view.motion(assistant_stream_motion());
    }
    view
}

/// native desktop `rounded-xl` on markdown tables and fenced code.
pub(super) const ASSISTANT_TABLE_RADIUS: Pixels = px(12.);
pub(super) const ASSISTANT_CODE_RADIUS: Pixels = px(12.);
/// native desktop code blocks default to 14px monospace. The renderer otherwise uses 13px.
pub(super) const ASSISTANT_CODE_FONT: Pixels = px(14.);
/// native desktop `py-2`. Horizontal cell padding stays the renderer's 12px `px-3`.
pub(super) const ASSISTANT_TABLE_CELL_PADDING_Y: Pixels = px(8.);
/// Streamdown `space-y-4`. One rem is 16px at the default root size.
pub(super) const ASSISTANT_BLOCK_GAP_REM: f32 = 1.;
/// Added above a heading so the previous 16px block gap plus this padding is `mt-6`.
pub(super) const ASSISTANT_HEADING_PADDING_TOP: f32 = 8.;
/// native desktop heading `mb-4`.
pub(super) const ASSISTANT_HEADING_PADDING_BOTTOM: f32 = 16.;

pub(super) fn assistant_table_frame(colors: &ThemeColors) -> gpui::StyleRefinement {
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
pub(super) fn assistant_text_style(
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
pub(super) fn assistant_heading_size(level: u8, font_size: f32) -> f32 {
    match level {
        1 => font_size + 4.,
        2 => font_size + 2.,
        _ => font_size,
    }
}

/// Header text is regular. Body cells keep the surrounding text weight.
pub(super) fn assistant_table_header_weight() -> gpui::FontWeight {
    gpui::FontWeight::NORMAL
}

/// Levels 1–4 are semibold, level 5 is medium, and level 6 is regular.
pub(super) fn assistant_heading_weight(level: u8) -> gpui::FontWeight {
    match level {
        6 => gpui::FontWeight::NORMAL,
        5 => gpui::FontWeight::MEDIUM,
        _ => gpui::FontWeight::SEMIBOLD,
    }
}

/// Assistant prose messages that belong to the currently running turn but are
/// not the live streaming tail (interim step output).
pub(super) fn interim_assistant_ids_for_run(
    visible_messages: &[&Message],
    session_executing: bool,
) -> std::collections::HashSet<String> {
    let mut ids = std::collections::HashSet::new();
    if !session_executing {
        return ids;
    }
    let Some(last_user_idx) = visible_messages
        .iter()
        .rposition(|m| m.role == cnx_runtime::Role::User)
    else {
        return ids;
    };
    let last_visible_idx = visible_messages.len().saturating_sub(1);
    for (idx, msg) in visible_messages.iter().enumerate().skip(last_user_idx + 1) {
        if msg.role != cnx_runtime::Role::Assistant || msg.content.trim().is_empty() {
            continue;
        }
        let has_tool_calls = msg
            .tool_calls
            .as_ref()
            .is_some_and(|calls| !calls.is_empty());
        if has_tool_calls || idx < last_visible_idx {
            ids.insert(msg.id.clone());
        }
    }
    ids
}

pub(super) fn assistant_message_is_streaming(
    is_executing: bool,
    is_last_message: bool,
    role: &cnx_runtime::Role,
) -> bool {
    is_executing && is_last_message && *role == cnx_runtime::Role::Assistant
}

// A content edit resets disclosure, and identical message IDs in separate chats
// cannot change each other's expansion state. Hashing avoids storing message text in keys.
pub(super) fn user_message_disclosure_key(session: &str, message: &str, content: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (session, message, content).hash(&mut hash);
    format!("user-message-expand-{:016x}", hash.finish())
}

/// Local hour bands from the draft empty state. This app has no office-mode override.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GreetingSlot {
    MorningEarly,
    Morning,
    Noon,
    Afternoon,
    Evening,
    LateNight,
}

pub(super) fn greeting_slot(hour: u32) -> GreetingSlot {
    match hour {
        5..=8 => GreetingSlot::MorningEarly,
        9..=11 => GreetingSlot::Morning,
        12..=13 => GreetingSlot::Noon,
        14..=17 => GreetingSlot::Afternoon,
        18..=22 => GreetingSlot::Evening,
        _ => GreetingSlot::LateNight,
    }
}

pub(super) fn empty_greeting(hour: u32) -> (&'static str, &'static str) {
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
pub(super) fn next_greeting_delay_ms(hour: u32, minute: u32, second: u32, millis: u32) -> u64 {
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

pub(super) fn draft_greeting_width(content_width: Pixels) -> Pixels {
    (content_width - px(32.)).max(px(0.)).min(px(672.))
}

pub(super) fn draft_greeting_frame(content_width: Pixels, viewport_width: Pixels) -> Div {
    div()
        .relative()
        .w(draft_greeting_width(content_width))
        .flex_shrink_0()
        .mb(px(if viewport_width < px(640.) { 40. } else { 32. }))
}

pub(super) fn draft_greeting_text(font_size: f32, colors: &ThemeColors) -> Div {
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
pub(super) fn resolve_greeting_font_size(available_width: f32, natural_width: f32) -> f32 {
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

pub(super) fn local_clock() -> (u32, u32, u32, u32) {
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
pub(super) struct CivilTime {
    pub(super) year: i32,
    pub(super) month: u32,
    pub(super) day: u32,
    pub(super) hour: u32,
    pub(super) minute: u32,
    pub(super) second: u32,
}

pub(super) fn local_hms(secs: i64) -> Option<(u32, u32, u32)> {
    local_civil(secs).map(|time| (time.hour, time.minute, time.second))
}

pub(super) fn local_civil(secs: i64) -> Option<CivilTime> {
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
pub(super) fn civil_day_number(time: CivilTime) -> i64 {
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

pub(super) fn format_clock(hour: u32, minute: u32, chinese: bool) -> String {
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

/// native desktop message time: clock today, yesterday plus clock, otherwise the locale date.
pub(super) fn format_message_time(message: CivilTime, now: CivilTime, chinese: bool) -> String {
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

/// native desktop keeps the action row in layout at opacity 0, then shows it for row hover
/// or for focus inside the action row (`group-hover` / `focus-within`).
#[allow(dead_code)]
pub(super) fn message_actions_are_revealed(row_hovered: bool, action_focus_within: bool) -> bool {
    row_hovered || action_focus_within
}

/// Tailwind `transition-opacity`: 150ms and cubic-bezier(0.4, 0, 0.2, 1).
pub(super) const MESSAGE_ACTION_FADE_MS: u64 = 150;
pub(super) const MESSAGE_ACTION_FADE_EASE: [f32; 4] = [0.4, 0.0, 0.2, 1.0];

pub(super) fn message_action_fade_ms(reduced_motion: bool) -> u64 {
    if reduced_motion {
        0
    } else {
        MESSAGE_ACTION_FADE_MS
    }
}

#[allow(dead_code)]
pub(super) fn message_action_opacity(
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

/// native desktop hides a disclosure chevron until its trigger is hovered or the body is open.
#[allow(dead_code)]
pub(super) fn summary_disclosure_is_visible(expanded: bool, hovered: bool) -> bool {
    expanded || hovered
}

pub(super) struct DisclosureMotionOptions {
    pub(super) id: SharedString,
    pub(super) revealed: bool,
    pub(super) expanded: bool,
    pub(super) reduced_motion: bool,
    pub(super) duration_ms: u64,
    pub(super) ease: [f32; 4],
}

pub(super) fn disclosure_motion(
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
pub(super) fn reasoning_streaming_summary_is_shown(streaming: bool, expanded: bool) -> bool {
    streaming && !expanded
}

pub(super) struct ReasoningSummaryLine<'a> {
    pub(super) index: usize,
    pub(super) text: &'a str,
}

/// Last non-empty reasoning line. native desktop treats both `\r` and `\n` as breaks, then trims.
pub(super) fn reasoning_streaming_summary_line(text: &str) -> Option<ReasoningSummaryLine<'_>> {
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

pub(super) fn nonempty_trimmed(line: &str) -> Option<&str> {
    let line = line.trim();
    if line.is_empty() {
        None
    } else {
        Some(line)
    }
}

/// Summary viewport is the turn content box: the shared column minus `px-4` or `px-6`.
pub(super) fn reasoning_summary_row_width(content_width: Pixels) -> Pixels {
    transcript_content_width(content_width)
}

/// 16px brain, 16px chevron, and the four 8px gaps around the label, dot, and summary.
pub(super) const REASONING_SUMMARY_CHROME: Pixels = px(64.);

pub(super) fn reasoning_summary_text_budget(
    row_width: Pixels,
    label_width: Pixels,
    dot_width: Pixels,
) -> Pixels {
    (row_width - REASONING_SUMMARY_CHROME - label_width - dot_width).max(px(0.))
}

pub(super) const REASONING_SUMMARY_OVERFLOW_SLOP: Pixels = px(1.);

/// `scrollWidth > clientWidth + 1`, matching the reference before it applies the mask.
pub(super) fn reasoning_summary_is_overflowing(scroll_width: Pixels, client_width: Pixels) -> bool {
    let scroll_width = scroll_width.as_f32();
    let client_width = client_width.as_f32();
    scroll_width.is_finite()
        && client_width.is_finite()
        && scroll_width > client_width + REASONING_SUMMARY_OVERFLOW_SLOP.as_f32()
}

/// Browser clamp of `scrollLeft = scrollWidth`. The newest glyph stays on the right edge.
pub(super) fn reasoning_summary_scroll_left(scroll_width: Pixels, client_width: Pixels) -> Pixels {
    let scroll_width = scroll_width.as_f32();
    let client_width = client_width.as_f32();
    if !scroll_width.is_finite() || !client_width.is_finite() {
        return px(0.);
    }
    px((scroll_width - client_width.max(0.)).max(0.))
}

pub(super) struct ReasoningSummaryWindow {
    pub(super) text: String,
    pub(super) outgoing: Option<String>,
    /// Visible width. Content-sized when the in-flow line fits; otherwise the remaining budget.
    pub(super) client_width: Pixels,
    pub(super) scroll_left: Pixels,
    pub(super) outgoing_scroll_left: Pixels,
    pub(super) masked: bool,
}

/// Full lines in one nowrap viewport. A line wider than the row is scrolled, not dropped.
pub(super) fn visible_reasoning_summary(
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

pub(super) const SUMMARY_ROLL_TRANSITION_MS: u64 = 300;
pub(super) const SUMMARY_ROLL_HOLD_MS: u64 = 500;
pub(super) const SUMMARY_ROLL_TOTAL_MS: u64 = SUMMARY_ROLL_TRANSITION_MS + SUMMARY_ROLL_HOLD_MS;
pub(super) const SUMMARY_ROLL_DRIFT_SKIP_MS: u64 = 250;
pub(super) const SUMMARY_ROLL_MAX_PENDING: usize = 2;

#[derive(Clone)]
pub(super) struct QueuedReasoningLine {
    pub(super) line_index: usize,
    pub(super) text: String,
}

pub(crate) struct ReasoningSummaryRoll {
    pub(super) line_index: usize,
    pub(super) generation: u64,
    pub(super) incoming: String,
    pub(super) outgoing: Option<String>,
    pub(super) pending: Vec<QueuedReasoningLine>,
    pub(super) hold_until: Option<std::time::Instant>,
}

pub(super) fn replace_reasoning_roll(
    state: &mut ReasoningSummaryRoll,
    line_index: usize,
    text: &str,
) {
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

pub(super) fn enqueue_reasoning_line(
    pending: &mut Vec<QueuedReasoningLine>,
    line_index: usize,
    text: &str,
) {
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

pub(super) fn resolve_queued_summary_playback(
    queued: &[QueuedReasoningLine],
    timer_drift_ms: u64,
) -> Vec<QueuedReasoningLine> {
    if timer_drift_ms > SUMMARY_ROLL_DRIFT_SKIP_MS && queued.len() > 1 {
        queued.last().cloned().into_iter().collect()
    } else {
        queued.to_vec()
    }
}

pub(super) fn promote_reasoning_line(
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

pub(super) fn settle_reasoning_roll(
    state: &mut ReasoningSummaryRoll,
    now: std::time::Instant,
) -> bool {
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

pub(super) fn sync_reasoning_summary_roll(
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

pub(super) fn remember_reasoning_summary(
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

pub(super) const REASONING_ROLL_EM: f32 = 0.8;

pub(super) fn reasoning_roll_enter(progress: f32) -> (f32, f32) {
    let progress = progress.clamp(0.0, 1.0);
    (REASONING_ROLL_EM * (1.0 - progress), progress)
}

pub(super) fn reasoning_roll_exit(progress: f32) -> (f32, f32) {
    let progress = progress.clamp(0.0, 1.0);
    (-REASONING_ROLL_EM * progress, 1.0 - progress)
}

pub(super) fn shift_reasoning_summary(scroll: Pixels) -> Pixels {
    px(-scroll.max(px(0.)).as_f32())
}

pub(super) fn rolling_reasoning_summary(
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

pub(super) fn summary_roll_line(text: String, offset: Pixels, opacity: f32, color: Rgba) -> Div {
    div()
        .top(offset)
        .opacity(opacity)
        .whitespace_nowrap()
        .text_color(color)
        .child(text)
}

pub(super) enum ReasoningSummaryEdge {
    Leading,
    Trailing,
}

pub(super) const REASONING_SCROLL_MASK_EDGE: Pixels = px(24.);
pub(super) const REASONING_SCROLL_MASK_THRESHOLD: f32 = 1.;
pub(super) const REASONING_BOTTOM_LOCK: f32 = 2.;

/// Top and bottom fades from `scrollMask.ts`. A body that cannot scroll has neither.
pub(super) fn reasoning_scroll_mask(scroll_top: f32, max_scroll: f32) -> (bool, bool) {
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

pub(super) fn reasoning_scroll_at_bottom(scroll_top: f32, max_scroll: f32) -> bool {
    if !scroll_top.is_finite() || !max_scroll.is_finite() {
        return true;
    }
    let max_scroll = max_scroll.max(0.);
    let top = scroll_top.clamp(0., max_scroll);
    max_scroll - top <= REASONING_BOTTOM_LOCK
}

/// Positive wheel delta moves toward older text. Stay pinned only inside 2px of the end.
pub(super) fn reasoning_follow_after_wheel(scroll_top: f32, max_scroll: f32, delta_y: f32) -> bool {
    let max_scroll = max_scroll.max(0.);
    let next = (scroll_top - delta_y).clamp(0., max_scroll);
    reasoning_scroll_at_bottom(next, max_scroll)
}

/// GPUI has no mask image. Paint the 24px edge over the chat surface without a hit target.
pub(super) fn reasoning_scroll_fade(top: bool, surface: Rgba) -> gpui::Canvas<()> {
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

pub(super) const REASONING_SUMMARY_EDGE: Pixels = px(16.);

/// Flat-surface stand-in for the reference mask: 16px at each end of an overflowing line.
pub(super) fn reasoning_summary_edge(
    edge: ReasoningSummaryEdge,
    surface: Rgba,
    height: Pixels,
) -> Div {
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

pub(super) fn format_reasoning_duration(ms: Option<u64>, chinese: bool) -> String {
    transcript_ux::format_optional_reasoning_duration(ms, chinese).unwrap_or_default()
}

pub(super) fn clean_reasoning_line(line: &str) -> String {
    let mut s = line.trim();
    if s.starts_with('#') {
        s = s.trim_start_matches('#').trim_start();
    }
    for prefix in ["- ", "* ", "• "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim_start();
            break;
        }
    }
    let mut cleaned = s.replace("**", "").replace("__", "").replace('`', "");
    cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    cleaned
}

fn truncate_with_ellipsis(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let prefix: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{prefix}…")
}

pub(super) fn extract_reasoning_digest(reasoning: &str, max_chars: usize) -> Option<String> {
    let mut last_heading: Option<String> = None;
    let mut first_meaningful: Option<String> = None;
    for raw in reasoning.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let is_heading = trimmed.starts_with('#')
            || (trimmed.starts_with("**") && trimmed.ends_with("**") && trimmed.len() > 4);
        let cleaned = clean_reasoning_line(trimmed);
        if cleaned.is_empty() {
            continue;
        }
        if first_meaningful.is_none() {
            first_meaningful = Some(cleaned.clone());
        }
        if is_heading {
            last_heading = Some(cleaned);
        }
    }
    last_heading
        .or(first_meaningful)
        .map(|s| truncate_with_ellipsis(&s, max_chars))
}

pub(super) fn extract_live_reasoning_preview(reasoning: &str, max_lines: usize) -> String {
    if max_lines == 0 {
        return String::new();
    }
    let lines: Vec<String> = reasoning
        .lines()
        .map(clean_reasoning_line)
        .filter(|l| !l.is_empty())
        .collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

const MAX_TEXT_WIDTH_CACHE_ENTRIES: usize = 512;
const MAX_CACHED_TEXT_WIDTH_BYTES: usize = 256;

struct TextWidthCacheEntry {
    family: SharedString,
    font_size_bits: u32,
    weight_bits: u32,
    style: gpui::FontStyle,
    scale_bits: u32,
    text: String,
    width: Pixels,
}

#[derive(Default)]
struct TextWidthCache {
    entries: HashMap<u64, TextWidthCacheEntry>,
}

impl TextWidthCache {
    fn hash_key(
        family: &str,
        font_size_bits: u32,
        weight_bits: u32,
        style: gpui::FontStyle,
        scale_bits: u32,
        text: &str,
    ) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        family.hash(&mut hasher);
        font_size_bits.hash(&mut hasher);
        weight_bits.hash(&mut hasher);
        style.hash(&mut hasher);
        scale_bits.hash(&mut hasher);
        text.hash(&mut hasher);
        hasher.finish()
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "cache key lookup keeps explicit font attributes unbundled"
    )]
    fn get(
        &self,
        hash: u64,
        family: &str,
        font_size_bits: u32,
        weight_bits: u32,
        style: gpui::FontStyle,
        scale_bits: u32,
        text: &str,
    ) -> Option<Pixels> {
        self.entries.get(&hash).and_then(|e| {
            (e.family.as_ref() == family
                && e.font_size_bits == font_size_bits
                && e.weight_bits == weight_bits
                && e.style == style
                && e.scale_bits == scale_bits
                && e.text == text)
                .then_some(e.width)
        })
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "cache insertion keeps explicit font attributes unbundled"
    )]
    fn insert(
        &mut self,
        hash: u64,
        family: SharedString,
        font_size_bits: u32,
        weight_bits: u32,
        style: gpui::FontStyle,
        scale_bits: u32,
        text: &str,
        width: Pixels,
    ) {
        if self.entries.len() >= MAX_TEXT_WIDTH_CACHE_ENTRIES {
            self.entries.clear();
        }
        self.entries.insert(
            hash,
            TextWidthCacheEntry {
                family,
                font_size_bits,
                weight_bits,
                style,
                scale_bits,
                text: text.to_owned(),
                width,
            },
        );
    }
}

thread_local! {
    static SHAPED_TEXT_WIDTH_CACHE: std::cell::RefCell<TextWidthCache> =
        std::cell::RefCell::new(TextWidthCache::default());
}

pub(super) fn shaped_text_width(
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
    let font_size_bits = font_size.as_f32().to_bits();
    let weight_bits = font.weight.0.to_bits();
    let style = font.style;
    let scale_bits = window.scale_factor().to_bits();
    let cache_hash = if text.len() <= MAX_CACHED_TEXT_WIDTH_BYTES {
        let h = TextWidthCache::hash_key(
            font.family.as_ref(),
            font_size_bits,
            weight_bits,
            style,
            scale_bits,
            text,
        );
        if let Some(hit) = SHAPED_TEXT_WIDTH_CACHE.with(|c| {
            c.borrow().get(
                h,
                font.family.as_ref(),
                font_size_bits,
                weight_bits,
                style,
                scale_bits,
                text,
            )
        }) {
            return hit;
        }
        Some(h)
    } else {
        None
    };

    let family = font.family.clone();
    let shared_text: SharedString = text.to_owned().into();
    let run = gpui::TextRun {
        len: shared_text.len(),
        font,
        color: rgb(0).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let width = window
        .text_system()
        .shape_line(shared_text, font_size, &[run], None)
        .width;
    if let Some(h) = cache_hash {
        SHAPED_TEXT_WIDTH_CACHE.with(|c| {
            c.borrow_mut().insert(
                h,
                family,
                font_size_bits,
                weight_bits,
                style,
                scale_bits,
                text,
                width,
            );
        });
    }
    width
}

pub(super) fn message_time_label(timestamp_ms: i64, chinese: bool) -> Option<String> {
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

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ContextHeavyItem {
    pub message_id: String,
    pub label: String,
    pub tokens: usize,
    pub pct: f32,
    pub preview: String,
    pub can_fold_tool: bool,
}

pub(crate) fn compute_context_heavy_items(
    messages: &[cnx_runtime::Message],
    limit: usize,
) -> Vec<ContextHeavyItem> {
    let mut raw_items: Vec<(String, String, usize, String, bool)> = Vec::new();
    let mut total_tokens = 0usize;
    for msg in messages {
        if let Some(tr) = msg.tool_result.as_ref() {
            let chars = tr.output.chars().count();
            let tok = (chars / 4).max(1);
            total_tokens = total_tokens.saturating_add(tok);
            let preview: String = tr
                .output
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .trim()
                .chars()
                .take(48)
                .collect();
            let err_tag = if tr.is_error { " [err]" } else { "" };
            raw_items.push((
                msg.id.clone(),
                format!("Tool:{}{}", tr.name, err_tag),
                tok,
                preview,
                tr.output.len() > 240,
            ));
        } else {
            let mut chars = msg.content.chars().count();
            if let Some(r) = msg.reasoning.as_ref() {
                chars = chars.saturating_add(r.chars().count());
            }
            if chars == 0 {
                continue;
            }
            let tok = (chars / 4).max(1);
            total_tokens = total_tokens.saturating_add(tok);
            let role_lbl = match msg.role {
                cnx_runtime::Role::User => "User",
                cnx_runtime::Role::Assistant => "Assistant",
                cnx_runtime::Role::System => "System",
                cnx_runtime::Role::Tool => "Tool",
            };
            let preview: String = msg
                .content
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .trim()
                .chars()
                .take(48)
                .collect();
            raw_items.push((msg.id.clone(), role_lbl.to_string(), tok, preview, false));
        }
    }
    raw_items.sort_by_key(|a| std::cmp::Reverse(a.2));
    raw_items.truncate(limit.max(1));
    let denom = total_tokens.max(1) as f32;
    raw_items
        .into_iter()
        .map(
            |(message_id, label, tokens, preview, can_fold_tool)| ContextHeavyItem {
                message_id,
                label,
                tokens,
                pct: (tokens as f32 / denom) * 100.0,
                preview,
                can_fold_tool,
            },
        )
        .collect()
}

pub(super) fn medium_label(text: SharedString, color: Rgba) -> AnyElement {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(color)
        .child(text)
        .into_any_element()
}

pub(super) fn sweeping_medium_label(
    id: SharedString,
    text: SharedString,
    strong: Rgba,
) -> AnyElement {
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

pub(super) fn gradient_styled_text(text: &str, progress: f32, strong: Rgba) -> gpui::StyledText {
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
pub(super) fn gradient_text_strong(colors: &ThemeColors) -> Rgba {
    if colors.root_bg == ThemeColors::dark().root_bg {
        rgba(0xffffffff)
    } else {
        rgba(0x0d0d0dff)
    }
}

pub(super) const GRADIENT_TEXT_SOFT: f32 = 0.22;

pub(super) fn gradient_text_alpha(progress: f32, glyph_center: f32) -> f32 {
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

pub(super) fn clip_tooltip(value: &str) -> String {
    let mut chars = value.chars();
    let clipped: String = chars.by_ref().take(280).collect();
    if chars.next().is_some() {
        format!("{clipped}...")
    } else {
        clipped
    }
}

pub(super) fn summary_label(kind: &str, detail: &str, status: &str) -> String {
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

pub(super) fn skills_list_surface(c: &ThemeColors) -> Div {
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

pub(super) fn composer_dock(empty: bool) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .when(empty, |dock| dock.px(px(16.)))
        .when(!empty, |dock| dock.pb(px(16.)))
        .v_flex()
        .items_center()
}

pub(super) fn composer_column(width: Pixels, empty: bool) -> Div {
    div()
        .w_full()
        .max_w(width)
        .min_w_0()
        .flex_shrink_0()
        .when(!empty, |column| column.px(px(16.)))
        .v_flex()
}

pub(super) fn draft_bottom_dock() -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .mt(px(12.))
        .v_flex()
        .items_center()
}

pub(super) fn composer_context_header() -> Div {
    div()
        .min_w_0()
        .p(px(6.))
        .h_flex()
        .flex_wrap()
        .items_center()
        .gap(px(0.))
}

pub(super) fn composer_workspace_content(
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

pub(super) fn composer_workspace_button(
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

pub(super) fn composer_input_surface(colors: &ThemeColors) -> Div {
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

/// palette as the application-owned GPUI surfaces. Without this projection,
/// those controls silently retain gpui-kit defaults even when the surrounding
/// page has switched theme.
pub(super) fn sync_component_theme(
    colors: &ThemeColors,
    font_size: Pixels,
    cx: &mut Context<PiDesktopApp>,
) {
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
    palette.accent = rgba(colors.menu_hover).into();
    palette.accent_foreground = palette.foreground;
    palette.list_hover = rgba(colors.hover).into();
    palette.list_active = palette.list_hover;
    if Theme::global(cx).colors == palette && Theme::global(cx).font_size == font_size {
        return;
    }
    // update reconciles component tokens and the Base theme, unlike global_mut.
    Theme::update(cx, |theme| {
        theme.colors = palette;
        theme.font_size = font_size;
        theme.font_family = crate::theme::UI_FONT_FAMILY.into();
        theme.mono_font_family = crate::theme::MONO_FONT_FAMILY.into();
    });
}

pub(super) fn compute_auto_recovered_tool_ids(
    messages: &[&Message],
) -> std::collections::HashSet<String> {
    let mut recovered = std::collections::HashSet::new();
    let mut i = 0usize;
    while i < messages.len() {
        let turn_end = messages[i + 1..]
            .iter()
            .position(|m| m.role == cnx_runtime::Role::User)
            .map(|rel| i + 1 + rel)
            .unwrap_or(messages.len());
        for idx in i..turn_end {
            if let Some(ref tr) = messages[idx].tool_result {
                let is_err = tr.is_error
                    || super::transcript_ux::looks_like_unflagged_tool_error(&tr.output);
                if is_err {
                    let succeeded_later = messages[idx + 1..turn_end].iter().any(|later| {
                        if let Some(ref ltr) = later.tool_result {
                            !ltr.is_error
                                && !super::transcript_ux::looks_like_unflagged_tool_error(
                                    &ltr.output,
                                )
                        } else {
                            later.role == cnx_runtime::Role::Assistant
                                && !later.content.trim().is_empty()
                                && later.tool_calls.as_ref().is_none_or(Vec::is_empty)
                        }
                    });
                    if succeeded_later {
                        recovered.insert(tr.tool_call_id.clone());
                    }
                }
            }
        }
        i = turn_end;
    }
    recovered
}

#[cfg(test)]
mod tests {
    use super::{px, SharedString, TextWidthCache, MAX_TEXT_WIDTH_CACHE_ENTRIES};

    #[test]
    fn text_width_cache_hits_checks_exact_key_and_evicts_at_cap() {
        let mut cache = TextWidthCache::default();
        let fam: SharedString = "Inter".into();
        let fs = 14.0f32.to_bits();
        let wt = 400.0f32.to_bits();
        let st = gpui_kit::gpui::FontStyle::Normal;
        let sc = 2.0f32.to_bits();
        let h = TextWidthCache::hash_key("Inter", fs, wt, st, sc, "Manage Models");
        cache.insert(h, fam.clone(), fs, wt, st, sc, "Manage Models", px(92.5));
        assert_eq!(
            cache.get(h, "Inter", fs, wt, st, sc, "Manage Models"),
            Some(px(92.5))
        );
        assert_eq!(cache.get(h, "Inter", fs, wt, st, sc, "Other"), None);

        for i in 0..MAX_TEXT_WIDTH_CACHE_ENTRIES {
            let label = format!("item-{i}");
            let lh = TextWidthCache::hash_key("Inter", fs, wt, st, sc, &label);
            cache.insert(lh, fam.clone(), fs, wt, st, sc, &label, px(i as f32));
        }
        assert!(cache.entries.len() <= MAX_TEXT_WIDTH_CACHE_ENTRIES);
    }
}
