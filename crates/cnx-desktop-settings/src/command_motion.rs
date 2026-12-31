//! Settings command button color/padding-box motion, native switch wrapper,
//! and shared settings card, row, field, and keycap layout primitives.

use crate::field_motion::SettingsField;
use cnx_desktop_kernel::theme::ThemeColors;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::base::{transition, Switch as BaseSwitch, SwitchThumb, SwitchTrack, Transition};
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{
    ActiveTheme, Disableable, FocusableExt, Icon, Sizable, StyledExt, ThemeStyled,
};
use gpui_kit::gpui::{self, AnyElement, Entity, Hsla, TextAlign};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    div, px, relative, rems, rgb, rgba, App, Div, ElementId, HoverListenerMode, InteractiveElement,
    IntoElement, ParentElement, Pixels, RenderOnce, SharedString, StatefulInteractiveElement,
    StyleRefinement, Styled, Window,
};
use std::time::Duration;

const COLOR_TRAVEL: Duration = Duration::from_millis(150);

pub const INTERFACE_FONT_FIELD_WIDTH: Pixels = px(112.);
pub const INTERFACE_FONT_FIELD_HEIGHT: Pixels = px(28.);

#[derive(Clone, Copy)]
pub enum CommandKind {
    Primary,
    Neutral,
    Navigation { selected: bool },
    Back,
}

struct Paint {
    background: Hsla,
    foreground: Hsla,
}

impl CommandKind {
    fn paint(self, colors: &ThemeColors, dark: bool, hovered: bool, disabled: bool) -> Paint {
        let hovered = hovered && !disabled;
        match self {
            Self::Primary => {
                let mut background = rgb(if dark { 0xffffff } else { 0x000000 });
                background.a = if hovered { 0.8 } else { 1. };
                Paint {
                    background: background.into(),
                    foreground: rgb(if dark { 0x000000 } else { 0xffffff }).into(),
                }
            }
            Self::Neutral => {
                let mut background = rgba(colors.hover);
                if !hovered {
                    background.a = 0.;
                }
                Paint {
                    background: background.into(),
                    foreground: rgb(colors.text_primary).into(),
                }
            }
            Self::Navigation { selected } => {
                let mut background = rgba(colors.selected);
                if !selected && !hovered {
                    background.a = 0.;
                }
                Paint {
                    background: background.into(),
                    foreground: rgb(colors.text_primary).into(),
                }
            }
            Self::Back => Paint {
                background: rgba(if hovered {
                    colors.selected
                } else {
                    colors.card_user_bg
                })
                .into(),
                foreground: rgb(if hovered {
                    colors.text_primary
                } else {
                    colors.remote_foreground_muted
                })
                .into(),
            },
        }
    }
}

fn duration(reduced_motion: bool, disabled: bool) -> Duration {
    if reduced_motion || disabled {
        Duration::ZERO
    } else {
        COLOR_TRAVEL
    }
}

fn command_frame(button: Button, paint: &Paint, disabled: bool) -> Button {
    // Instance colors also win over the component's selected/disabled palette.
    button
        .bg(paint.background)
        .text_color(paint.foreground)
        .opacity(if disabled { 0.5 } else { 1. })
        // native desktop clears focus outlines/shadows globally; keep native focus handling.
        .focus_ring(false)
}

fn padding_box_background(
    style: &StyleRefinement,
    background: Hsla,
    rem_size: Pixels,
) -> Option<Div> {
    let border = style.border_widths.top?;
    if border.to_pixels(rem_size) <= Pixels::ZERO
        || [
            style.border_widths.right,
            style.border_widths.bottom,
            style.border_widths.left,
        ]
        .iter()
        .any(|width| *width != Some(border))
    {
        return None;
    }
    let inset = border.to_pixels(rem_size);
    let radius =
        |value: gpui_kit::AbsoluteLength| (value.to_pixels(rem_size) - inset).max(Pixels::ZERO);
    // CSS bg-clip-padding leaves the transparent border outside the fill.
    Some(
        div()
            .absolute()
            .top(inset)
            .right(inset)
            .bottom(inset)
            .left(inset)
            .rounded_tl(radius(style.corner_radii.top_left?))
            .rounded_tr(radius(style.corner_radii.top_right?))
            .rounded_br(radius(style.corner_radii.bottom_right?))
            .rounded_bl(radius(style.corner_radii.bottom_left?))
            .bg(background),
    )
}

fn command_observer(button: &mut Button) -> Div {
    let mut observer = div().relative().cursor_pointer().h_flex().flex_shrink_0();
    let outer = observer.style();
    let inner = button.style();
    // Parent-facing layout belongs to the shell; paint and activation stay native.
    outer.size.width = inner.size.width.take();
    outer.min_size.width = inner.min_size.width.take();
    outer.max_size.width = inner.max_size.width.take();
    outer.margin = std::mem::take(&mut inner.margin);
    outer.position = inner.position.take();
    outer.inset = std::mem::take(&mut inner.inset);
    outer.align_self = inner.align_self.take();
    outer.flex_basis = inner.flex_basis.take();
    outer.flex_grow = inner.flex_grow.take();
    outer.flex_shrink = inner.flex_shrink.take().or(outer.flex_shrink);
    if outer.size.width.is_some() {
        inner.size.width = Some(relative(1.).into());
    }
    observer
}

#[derive(IntoElement)]
pub struct SettingsCommand {
    id: SharedString,
    button: Button,
    kind: CommandKind,
    colors: ThemeColors,
    reduced_motion: bool,
    disabled: bool,
}

impl SettingsCommand {
    pub fn new(
        id: impl Into<SharedString>,
        button: Button,
        kind: CommandKind,
        colors: &ThemeColors,
        reduced_motion: bool,
    ) -> Self {
        Self {
            id: id.into(),
            button,
            kind,
            colors: *colors,
            reduced_motion,
            disabled: false,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for SettingsCommand {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pointer = window.use_keyed_state(
            (ElementId::Name(self.id.clone()), "settings-command-pointer"),
            cx,
            |_, _| false,
        );
        let paint = self.kind.paint(
            &self.colors,
            cx.theme().is_dark(),
            *pointer.read(cx),
            self.disabled,
        );
        let policy = Transition::new(duration(self.reduced_motion, self.disabled))
            .ease(gpui_kit::base::animation::cubic_bezier(0.4, 0., 0.2, 1.));
        let background = transition(
            (self.id.clone(), "settings-command-background"),
            paint.background,
            policy.clone(),
            window,
            cx,
        );
        let foreground = transition(
            (self.id.clone(), "settings-command-foreground"),
            paint.foreground,
            policy,
            window,
            cx,
        );
        let mut button = self.button.disabled(self.disabled);
        let background_layer =
            padding_box_background(button.style(), background, window.rem_size());
        let clipped = background_layer.is_some();
        let button_background = if clipped {
            rgba(0x00000000).into()
        } else {
            background
        };
        let mut button = command_frame(
            button.custom(
                ButtonCustomVariant::new(cx)
                    // The library reuses this color for hover/active borders.
                    .color(rgba(0x00000000).into())
                    .foreground(foreground)
                    .hover(button_background)
                    .active(button_background),
            ),
            &Paint {
                background: button_background,
                foreground,
            },
            self.disabled && !clipped,
        );
        // A listener-only shell keeps hover accurate during a held native press.
        command_observer(&mut button)
            .id((ElementId::Name(self.id), "settings-command-observer"))
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(move |hovered, window, cx| {
                if pointer.read(cx) != hovered {
                    pointer.update(cx, |state, _| *state = *hovered);
                    window.refresh();
                }
            })
            .opacity(if self.disabled && clipped { 0.5 } else { 1. })
            .children(background_layer)
            .child(button)
    }
}

/// Application-owned geometry with the library's native switch semantics.
type SwitchChangeHandler = Box<dyn Fn(&bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct SettingsSwitch {
    id: ElementId,
    checked: bool,
    reduced_motion: bool,
    label: SharedString,
    on_change: SwitchChangeHandler,
}

impl SettingsSwitch {
    pub fn new(
        id: impl Into<ElementId>,
        checked: bool,
        reduced_motion: bool,
        label: SharedString,
        on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            checked,
            reduced_motion,
            label,
            on_change: Box::new(on_change),
        }
    }
}

impl RenderOnce for SettingsSwitch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let focus = window
            .use_keyed_state((id.clone(), "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let focused = focus.is_focused(window);
        let policy = Transition::new(Duration::from_millis(if self.reduced_motion {
            0
        } else {
            150
        }))
        .ease(gpui_kit::base::animation::cubic_bezier(0.4, 0., 0.2, 1.));
        let offset = transition(
            (id.clone(), "thumb-offset"),
            if self.checked { px(14.) } else { px(0.) },
            policy.clone(),
            window,
            cx,
        );
        let track_color = transition(
            (id.clone(), "track-color"),
            if self.checked {
                cx.theme().primary
            } else {
                cx.theme().switch
            },
            policy,
            window,
            cx,
        );
        BaseSwitch::new(id.clone())
            .checked(self.checked)
            .accessibility_label(self.label)
            .track_focus(&focus)
            .on_change(move |next, _, window, cx| (self.on_change)(&next, window, cx))
            .relative()
            .w(px(32.))
            .h(px(18.))
            .flex_shrink_0()
            .cursor_pointer()
            // Expanded pointer target without changing the row's layout size.
            .child(
                div()
                    .absolute()
                    .left(px(-12.))
                    .top(px(-8.))
                    .w(px(56.))
                    .h(px(34.)),
            )
            .child(
                SwitchTrack::new((id, "track"))
                    .checked(self.checked)
                    .w(px(32.))
                    .h(px(18.))
                    .p(px(1.))
                    .rounded_full()
                    .bg(track_color)
                    .when(focused, |track| track.focus_ring_style(window, cx))
                    .child(
                        SwitchThumb::new(self.checked)
                            .size(px(16.))
                            .rounded_full()
                            .left(offset)
                            .bg(cx.theme().switch_thumb),
                    ),
            )
    }
}

pub fn interface_font_frame() -> Div {
    div()
        .relative()
        .w(INTERFACE_FONT_FIELD_WIDTH)
        .h(INTERFACE_FONT_FIELD_HEIGHT)
        .flex_shrink_0()
}

pub fn interface_font_input<T: Styled>(control: T, font_size: Pixels, c: &ThemeColors) -> T {
    settings_input(control, INTERFACE_FONT_FIELD_HEIGHT, font_size, c)
        .w_full()
        .rounded(px(6.))
        .pl(px(8.))
        .pr(px(32.))
        .text_align(TextAlign::Right)
}

pub fn interface_font_unit(font_size: Pixels, c: &ThemeColors) -> Div {
    div()
        .absolute()
        .top_0()
        .right(px(8.))
        .h_full()
        .h_flex()
        .items_center()
        .text_size(font_size + px(2.))
        .text_color(rgba(c.foreground_subtle))
        .child("px")
}

pub fn settings_title(label: &'static str, compact: bool, font_size: Pixels) -> Div {
    // native desktop title tokens add a fixed offset; they do not multiply the UI scale.
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .text_size(font_size + px(if compact { 10. } else { 16. }))
        .line_height(relative(if compact { 4. / 3. } else { 1.2 }))
        .font_semibold()
        .child(label)
}

pub fn settings_group_label(label: &'static str, font_size: Pixels, c: &ThemeColors) -> Div {
    div()
        .min_w_0()
        .px(px(10.))
        .pb(px(4.))
        .text_size(font_size - px(2.))
        .line_height(relative(1.5))
        .text_color(rgb(c.remote_foreground_muted))
        .font_medium()
        .child(label)
}

pub fn settings_caption(label: impl Into<SharedString>, font_size: Pixels, c: &ThemeColors) -> Div {
    div()
        .text_size(font_size - px(2.))
        .text_color(rgba(c.foreground_subtle))
        .child(label.into())
}

pub fn settings_frame(font_size: Pixels, c: &ThemeColors) -> Div {
    div()
        .h_flex()
        .flex_1()
        .size_full()
        .min_w_0()
        .min_h_0()
        .bg(rgb(c.sidebar_bg))
        .text_size(font_size)
        .line_height(relative(1.5))
}

pub fn settings_save_row() -> Div {
    div()
        .w_full()
        .min_w_0()
        .min_h(px(32.))
        .flex_shrink_0()
        .pt(px(4.))
        .h_flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(12.))
        .gap_y(px(8.))
}

pub fn settings_save_feedback(label: &'static str, font_size: Pixels, c: &ThemeColors) -> Div {
    div()
        .min_w_0()
        .max_w_full()
        .text_size(font_size)
        .line_height(relative(1.5))
        .text_color(rgb(c.accent_green))
        .child(label)
}

pub fn card(c: &ThemeColors) -> Div {
    div()
        .v_flex()
        .flex_shrink_0()
        .min_w_0()
        .gap_0()
        .p_0()
        .w_full()
        .overflow_hidden()
        .rounded(px(12.))
        .border_1()
        .border_color(rgba(c.settings_border))
        .bg(rgb(c.card_bg))
}

pub fn provider_field_label(label: &'static str, label_size: Pixels, c: &ThemeColors) -> Div {
    div()
        .text_size(label_size)
        .line_height(relative(1.5))
        .text_color(rgba(c.foreground_subtle))
        .child(label)
}

pub fn provider_field(
    label: &'static str,
    label_size: Pixels,
    control: impl IntoElement,
    c: &ThemeColors,
) -> Div {
    div()
        .v_flex()
        .gap(px(4.))
        .child(provider_field_label(label, label_size, c))
        .child(control)
}

pub fn labeled_input(
    label: &'static str,
    input: &Entity<InputState>,
    font_size: Pixels,
    label_size: Pixels,
    c: &ThemeColors,
    reduced_motion: bool,
) -> Div {
    provider_field(
        label,
        label_size,
        SettingsField::new(
            input,
            settings_input(Input::new(input), px(32.), font_size, c)
                .w_full()
                .aria_label(label),
            c,
            reduced_motion,
        ),
        c,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn collapsible_card(
    id: &'static str,
    title: impl Into<SharedString>,
    summary: impl Into<SharedString>,
    badge: Option<(SharedString, bool)>,
    expanded: bool,
    on_toggle: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    body: impl FnOnce() -> AnyElement,
    font_size: Pixels,
    small_size: Pixels,
    c: &ThemeColors,
) -> AnyElement {
    let chevron = if expanded {
        Glyph::ChevronDown
    } else {
        Glyph::ChevronRight
    };
    card(c)
        .child(
            Button::new(id)
                .ghost()
                .w_full()
                .h_auto()
                .px(px(16.))
                .py(px(12.))
                .rounded_none()
                .justify_between()
                .on_click(on_toggle)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .v_flex()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(font_size)
                                        .font_medium()
                                        .text_color(rgb(c.text_primary))
                                        .truncate()
                                        .child(title.into()),
                                )
                                .child(
                                    div()
                                        .text_size(small_size)
                                        .text_color(rgba(c.foreground_subtle))
                                        .truncate()
                                        .child(summary.into()),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(8.))
                                .when_some(badge, |row, (label, active)| {
                                    row.child(
                                        div()
                                            .px(px(8.))
                                            .py(px(2.))
                                            .rounded(px(6.))
                                            .bg(rgba(if active {
                                                c.selected
                                            } else {
                                                c.card_user_bg
                                            }))
                                            .text_size(px(11.))
                                            .text_color(if active {
                                                rgb(c.accent_green)
                                            } else {
                                                rgba(c.foreground_subtle)
                                            })
                                            .child(label),
                                    )
                                })
                                .child(
                                    Icon::new(chevron)
                                        .size(px(14.))
                                        .text_color(rgba(c.foreground_subtle)),
                                ),
                        ),
                ),
        )
        .when(expanded, |col| {
            col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                .child(div().p(px(16.)).v_flex().gap(px(12.)).child(body()))
        })
        .into_any_element()
}

pub fn setting_row_frame(stacked: bool) -> Div {
    // Reference spacing stays fixed; GPUI rem spacing follows the UI font size.
    div()
        .h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .px(px(16.))
        .py(px(12.))
        .when(!stacked, |row| row.flex_wrap())
        .when(stacked, |row| row.v_flex().items_start())
}

pub fn setting_control_frame(stacked: bool) -> Div {
    div()
        .min_w_0()
        .flex_shrink_0()
        .h_flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .when(stacked, |control| control.w_full().justify_start())
        .when(!stacked, |control| control.max_w_full().justify_end())
}

pub fn setting_row(
    label: impl Into<SharedString>,
    description: impl Into<SharedString>,
    control: AnyElement,
    stacked: bool,
    c: &ThemeColors,
) -> Div {
    setting_row_frame(stacked)
        .child(
            div()
                .v_flex()
                .gap(px(3.))
                .min_w_0()
                .when(stacked, |text| text.w_full())
                .when(!stacked, |text| text.flex_1().min_w(px(200.)))
                .child(
                    div()
                        .text_size(rems(1.))
                        .line_height(relative(1.4))
                        .font_medium()
                        .text_color(rgb(c.text_primary))
                        .child(label.into()),
                )
                .child(
                    div()
                        .text_size(rems(0.875))
                        .line_height(relative(1.45))
                        .text_color(rgba(c.muted_foreground))
                        .child(description.into()),
                ),
        )
        .child(setting_control_frame(stacked).child(control))
}

pub fn settings_text_field(
    input: &Entity<InputState>,
    font_size: Pixels,
    c: &ThemeColors,
    reduced_motion: bool,
) -> SettingsField {
    SettingsField::new(
        input,
        settings_input(Input::new(input), px(32.), font_size, c).w_full(),
        c,
        reduced_motion,
    )
}

pub fn settings_section_header(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    font_size: Pixels,
    small_size: Pixels,
    c: &ThemeColors,
) -> Div {
    div()
        .v_flex()
        .w_full()
        .min_w_0()
        .px(px(2.))
        .gap(px(2.))
        .child(
            div()
                .text_size(font_size)
                .line_height(relative(1.4))
                .font_semibold()
                .text_color(rgb(c.text_primary))
                .child(title.into()),
        )
        .when_some(subtitle, |col, sub| {
            col.child(
                div()
                    .text_size(small_size)
                    .line_height(relative(1.45))
                    .text_color(rgba(c.muted_foreground))
                    .child(sub),
            )
        })
}

pub fn settings_segmented_tabs(c: &ThemeColors) -> Div {
    div()
        .h_flex()
        .flex_wrap()
        .items_center()
        .p(px(3.))
        .gap(px(3.))
        .rounded(px(9.))
        .border_1()
        .border_color(rgba(c.settings_border))
        .bg(rgba(c.card_user_bg))
}

pub fn settings_input<T: Styled>(
    control: T,
    height: Pixels,
    font_size: Pixels,
    c: &ThemeColors,
) -> T {
    // Use Styled::h: Input's inherent h() only affects multiline editors.
    control
        .h(height)
        .min_w_0()
        .px(px(12.))
        .py_0()
        .rounded(px(8.))
        .border_1()
        .border_color(rgba(c.settings_border))
        .bg(rgb(c.dock_bg))
        .text_size(font_size)
        .line_height(relative(1.5))
}

pub fn settings_select<T: Styled>(control: T, font_size: Pixels, c: &ThemeColors) -> T {
    settings_input(control, px(32.), font_size, c).pr(px(8.))
}

pub fn shortcut_keycap(
    key: impl Into<SharedString>,
    font_size: Pixels,
    apple: bool,
    mono: SharedString,
    c: &ThemeColors,
) -> Div {
    div()
        .h_flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .h(px(16.))
        .min_w(px(16.))
        .px(px(6.))
        .rounded(px(6.))
        .bg(rgb(c.shortcut_bg))
        .text_color(rgb(c.shortcut_foreground))
        .text_size(font_size - px(4.))
        .font_medium()
        .font_family(if apple { ".SystemUIFont".into() } else { mono })
        .whitespace_nowrap()
        .child(key.into())
}

pub fn shortcut_row_frame(narrow: bool) -> Div {
    div()
        .h_flex()
        .items_center()
        .justify_between()
        .min_w_0()
        .gap(px(12.))
        .px(px(16.))
        .py(px(12.))
        .when(narrow, |row| row.v_flex().items_start().gap(px(8.)))
}

pub fn shortcut_key_group() -> Div {
    div()
        .h_flex()
        .items_center()
        .flex_wrap()
        .min_w_0()
        .max_w_full()
        .gap(px(4.))
}

pub fn chip_button(
    id: impl Into<ElementId>,
    active: bool,
    label: impl Into<SharedString>,
    font_size: Pixels,
    primary: Hsla,
    c: &ThemeColors,
) -> Button {
    let _ = primary;
    let border_col = if active {
        rgba(c.dock_border_active)
    } else {
        rgba(c.settings_border)
    };
    let text_col: Hsla = if active {
        rgb(c.text_primary).into()
    } else {
        rgba(c.foreground_subtle).into()
    };
    Button::new(id)
        .ghost()
        .small()
        .h(px(28.))
        .px(px(10.))
        .rounded(px(7.))
        .border_1()
        .border_color(border_col)
        .bg(if active {
            rgba(c.selected)
        } else {
            rgba(0x00000000)
        })
        .child(
            div()
                .text_size(font_size)
                .line_height(relative(1.3))
                .whitespace_nowrap()
                .when(active, |d| d.font_semibold())
                .when(!active, |d| d.font_medium())
                .text_color(text_col)
                .child(label.into()),
        )
}

pub fn usage_strip(
    items: &[(&'static str, String)],
    value_size: Pixels,
    label_size: Pixels,
    c: &ThemeColors,
) -> Div {
    div()
        .h_flex()
        .items_center()
        .overflow_hidden()
        .rounded(px(12.))
        .bg(rgba(c.card_user_bg))
        .children(items.iter().enumerate().map(|(index, (label, value))| {
            div()
                .flex_1()
                .min_w_0()
                .h_flex()
                .items_center()
                .when(index > 0, |cell| {
                    cell.child(
                        div()
                            .w(px(1.))
                            .h(px(28.))
                            .flex_shrink_0()
                            .bg(rgba(c.settings_border)),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(px(16.))
                        .py(px(12.))
                        .v_flex()
                        .items_center()
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_center()
                                .text_size(value_size)
                                .font_medium()
                                .child(value.clone()),
                        )
                        .child(
                            div()
                                .w_full()
                                .mt(px(4.))
                                .truncate()
                                .text_center()
                                .text_size(label_size)
                                .text_color(rgba(c.foreground_subtle))
                                .child(*label),
                        ),
                )
        }))
}

#[cfg(test)]
mod tests {
    use super::{
        command_frame, command_observer, duration, interface_font_frame, interface_font_input,
        interface_font_unit, padding_box_background, provider_field, provider_field_label,
        setting_row_frame, settings_caption, settings_frame, settings_group_label, settings_input,
        settings_save_feedback, settings_save_row, settings_select, settings_title,
        shortcut_row_frame, CommandKind, COLOR_TRAVEL, INTERFACE_FONT_FIELD_HEIGHT,
        INTERFACE_FONT_FIELD_WIDTH,
    };
    use crate::buttons::{api_key_visibility_button, save_button, secondary_button};
    use crate::navigation::SettingsSection as Section;
    use cnx_app::i18n::Language;
    use cnx_desktop_kernel::theme::ThemeColors;
    use gpui_kit::assets::IconName as Glyph;
    use gpui_kit::base::Interpolate;
    use gpui_kit::component::button::Button;
    use gpui_kit::component::FocusableExt;
    use gpui_kit::gpui::TextAlign;
    use gpui_kit::{
        div, px, relative, rgb, rgba, AlignItems, Element, FlexDirection, FlexWrap, FontWeight,
        Hsla, Position, Styled,
    };
    use std::time::Duration;

    const KINDS: [CommandKind; 5] = [
        CommandKind::Primary,
        CommandKind::Neutral,
        CommandKind::Navigation { selected: false },
        CommandKind::Navigation { selected: true },
        CommandKind::Back,
    ];

    #[test]
    fn command_focus_paint_does_not_add_a_library_ring_or_change_geometry() {
        for (colors, dark) in [(ThemeColors::light(), false), (ThemeColors::dark(), true)] {
            for kind in KINDS {
                for disabled in [false, true] {
                    let mut button = save_button("Save Preferences", px(14.));
                    assert!(button.is_focus_ring_enabled());
                    let before = button.style().clone();
                    let mut button = command_frame(
                        button,
                        &kind.paint(&colors, dark, false, disabled),
                        disabled,
                    );
                    assert!(!button.is_focus_ring_enabled());
                    let after = button.style();
                    assert_eq!(after.size, before.size);
                    assert_eq!(after.padding, before.padding);
                    assert_eq!(after.margin, before.margin);
                    assert_eq!(after.border_widths, before.border_widths);
                    assert_eq!(after.corner_radii, before.corner_radii);
                }
            }
        }
    }

    #[test]
    fn action_fill_uses_the_padding_box_without_changing_the_button_frame() {
        for language in [Language::Chinese, Language::English] {
            for font_size in 12..=20 {
                for (mut button, radius) in [
                    (
                        save_button(language.text().save_btn, px(font_size as f32)),
                        7.,
                    ),
                    (
                        secondary_button(
                            "padding-box-secondary",
                            "Use in task",
                            Glyph::Plus,
                            px(font_size as f32),
                        ),
                        5.,
                    ),
                    (api_key_visibility_button(true, language), 5.),
                    (api_key_visibility_button(false, language), 5.),
                ] {
                    let before = button.style().clone();
                    let color = Hsla::from(rgba(0xffffffcc));
                    let mut layer =
                        padding_box_background(button.style(), color, px(font_size as f32))
                            .unwrap();
                    assert_eq!(layer.a11y_role(), None);
                    let style = layer.style();
                    assert_eq!(style.position, Some(Position::Absolute));
                    for inset in [
                        style.inset.top,
                        style.inset.right,
                        style.inset.bottom,
                        style.inset.left,
                    ] {
                        assert_eq!(inset, Some(px(1.).into()));
                    }
                    for corner in [
                        style.corner_radii.top_left,
                        style.corner_radii.top_right,
                        style.corner_radii.bottom_right,
                        style.corner_radii.bottom_left,
                    ] {
                        assert_eq!(corner, Some(px(radius).into()));
                    }
                    assert_eq!(style.background, Some(color.into()));
                    assert!(style.size.width.is_none());
                    assert!(style.size.height.is_none());
                    assert!(style.border_widths.top.is_none());
                    assert!(style.padding.left.is_none());
                    assert_eq!(button.style(), &before);
                }
            }
        }
    }

    #[test]
    fn padding_box_leaves_borderless_or_incomplete_frames_on_the_native_path() {
        let color = rgb(0xffffff).into();
        for mut button in [
            Button::new("borderless"),
            Button::new("missing-radius").border_1(),
            Button::new("zero").border_0(),
            Button::new("asymmetric").border_1().border_l_2(),
        ] {
            assert!(padding_box_background(button.style(), color, px(14.)).is_none());
        }
        let mut frame = div().border_1().rounded(px(0.5));
        let mut layer = padding_box_background(frame.style(), color, px(14.)).unwrap();
        assert_eq!(layer.style().corner_radii.top_left, Some(px(0.).into()));
    }

    #[test]
    fn pointer_shell_keeps_save_content_sized_and_leaves_its_frame_on_the_button() {
        for language in [Language::Chinese, Language::English] {
            for font_size in [12., 14., 20.] {
                let mut button = save_button(language.text().save_btn, px(font_size));
                let before = button.style().clone();
                let mut observer = command_observer(&mut button);
                let outer = observer.style();
                assert!(outer.size.width.is_none());
                assert!(outer.size.height.is_none());
                assert_eq!(outer.align_self, before.align_self);
                assert_eq!(outer.flex_shrink, Some(0.));
                assert!(outer.background.is_none());
                assert!(outer.border_widths.top.is_none());
                assert!(outer.padding.left.is_none());
                let inner = button.style();
                assert_eq!(inner.size, before.size);
                assert_eq!(inner.padding, before.padding);
                assert_eq!(inner.border_widths, before.border_widths);
                assert_eq!(inner.corner_radii, before.corner_radii);
                assert!(inner.align_self.is_none());
            }
        }
    }

    #[test]
    fn pointer_shell_preserves_navigation_widths_and_back_margins() {
        for mut button in [
            Button::new("wide").w_full().h(px(32.)),
            Button::new("compact").w(px(40.)).h(px(40.)).mx_auto(),
            Button::new("back").w(px(244.)).h(px(32.)).m(px(4.)),
        ] {
            let before = button.style().clone();
            let mut observer = command_observer(&mut button);
            assert_eq!(observer.style().size.width, before.size.width);
            assert_eq!(observer.style().margin, before.margin);
            assert_eq!(button.style().size.width, Some(relative(1.).into()));
            assert_eq!(button.style().size.height, before.size.height);
            assert!(button.style().margin.top.is_none());
            assert!(button.style().margin.left.is_none());
        }
    }

    #[test]
    fn primary_keeps_black_white_ink_and_fades_only_the_fill_on_hover() {
        for (colors, dark, background, foreground) in [
            (ThemeColors::light(), false, 0x000000, 0xffffff),
            (ThemeColors::dark(), true, 0xffffff, 0x000000),
        ] {
            let idle = CommandKind::Primary.paint(&colors, dark, false, false);
            let hovered = CommandKind::Primary.paint(&colors, dark, true, false);
            assert_eq!(idle.background, Hsla::from(rgb(background)));
            assert_eq!(hovered.background, Hsla::from(rgb(background).alpha(0.8)));
            assert_eq!(idle.foreground, Hsla::from(rgb(foreground)));
            assert_eq!(hovered.foreground, idle.foreground);
        }
    }

    #[test]
    fn reference_timing_snaps_when_reduced_or_disabled_and_alpha_stays_bounded() {
        assert_eq!(COLOR_TRAVEL, Duration::from_millis(150));
        assert_eq!(duration(false, false), COLOR_TRAVEL);
        assert_eq!(duration(true, false), Duration::ZERO);
        assert_eq!(duration(false, true), Duration::ZERO);
        assert_eq!(duration(true, true), Duration::ZERO);
        for (colors, dark) in [(ThemeColors::light(), false), (ThemeColors::dark(), true)] {
            for kind in KINDS {
                let from = kind.paint(&colors, dark, false, false).background;
                let to = kind.paint(&colors, dark, true, false).background;
                let halfway = from.interpolate(&to, 0.5);
                assert!(halfway.a >= from.a.min(to.a));
                assert!(halfway.a <= from.a.max(to.a));
                assert!((halfway.a - (from.a + to.a) / 2.).abs() < 0.0001);
            }
        }
    }

    #[test]
    fn save_feedback_row_and_spacing_preserve_fixed_pixel_geometry() {
        let mut row = settings_save_row();
        let style = row.style();
        assert_eq!(style.flex_direction, Some(FlexDirection::Row));
        assert_eq!(style.flex_wrap, Some(FlexWrap::Wrap));
        assert_eq!(style.align_items, Some(AlignItems::Center));
        assert_eq!(style.min_size.height, Some(px(32.).into()));

        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            let mut feedback = settings_save_feedback("Saved", px(14.), &colors);
            assert_eq!(
                feedback.style().text.color,
                Some(rgb(colors.accent_green).into())
            );
            let mut frame = settings_frame(px(14.), &colors);
            assert_eq!(
                frame.style().background,
                Some(rgb(colors.sidebar_bg).into())
            );
            let mut inp = settings_input(gpui_kit::div(), px(32.), px(14.), &colors);
            assert_eq!(inp.style().size.height, Some(px(32.).into()));
            let mut sel = settings_select(gpui_kit::div(), px(14.), &colors);
            assert_eq!(sel.style().padding.right, Some(px(8.).into()));
            let mut cap = settings_caption("Caption", px(14.), &colors);
            assert_eq!(cap.style().text.font_size, Some(px(12.).into()));
            let mut grp = settings_group_label("Basics", px(14.), &colors);
            assert_eq!(grp.style().text.font_weight, Some(FontWeight::MEDIUM));
            let mut lbl = provider_field_label("Model", px(13.), &colors);
            assert_eq!(lbl.style().text.font_size, Some(px(13.).into()));
            let mut pf = provider_field("Base URL", px(13.), gpui_kit::div(), &colors);
            assert_eq!(pf.style().gap.height, Some(px(4.).into()));
        }

        for stacked in [false, true] {
            let mut sr = setting_row_frame(stacked);
            assert_eq!(sr.style().padding.left, Some(px(16.).into()));
        }
        let mut srf = shortcut_row_frame(true);
        assert_eq!(srf.style().gap.height, Some(px(8.).into()));
    }

    #[test]
    fn interface_font_and_titles_follow_reference_tokens() {
        assert_eq!(INTERFACE_FONT_FIELD_WIDTH, px(112.));
        assert_eq!(INTERFACE_FONT_FIELD_HEIGHT, px(28.));
        let mut frame = interface_font_frame();
        assert_eq!(frame.style().size.width, Some(px(112.).into()));
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            let mut input = interface_font_input(gpui_kit::div(), px(14.), &colors);
            assert_eq!(input.style().text.text_align, Some(TextAlign::Right));
            let mut unit = interface_font_unit(px(14.), &colors);
            assert_eq!(unit.style().position, Some(Position::Absolute));
        }
        let mut title = settings_title(Section::General.label(Language::English), false, px(14.));
        assert_eq!(title.style().text.font_size, Some(px(30.).into()));
    }
}
