use super::*;
use crate::ui_primitives::compact_token_count;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::base::{Switch as BaseSwitch, SwitchThumb, SwitchTrack};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::select::Select;
use gpui_kit::prelude::FluentBuilder;
mod activity;
mod agentconfig;
mod buttons;
mod capabilities;
mod command_motion;
mod deployment;
mod field_motion;
mod general;
mod integrations;
mod providers;
mod remote_card;
mod search_index;
mod select_motion;
mod usage_dashboard;
#[cfg(test)]
use activity::suggest_approval_prefix_from_audit;
#[cfg(test)]
use buttons::nav_button as settings_nav_button;
use buttons::save_button as settings_save_button;
use buttons::{
    api_key_visibility_button, back_button as settings_back_button,
    nav_content as settings_nav_content, secondary_button as settings_secondary_button,
    section_button as settings_section_button,
};
use command_motion::{CommandKind, SettingsCommand};
use field_motion::SettingsField;
pub(super) use providers::{
    oauth_only_provider_labels, provider_display_name, ModelStatusFilter, ProviderNavSelection,
};
use select_motion::SettingsSelect;
pub(super) use select_motion::{settings_choices, SettingsChoices};

/// Application-owned geometry with the library's native switch semantics.
type SwitchChangeHandler = Box<dyn Fn(&bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(super) struct SettingsSwitch {
    id: ElementId,
    checked: bool,
    reduced_motion: bool,
    label: SharedString,
    on_change: SwitchChangeHandler,
}

impl SettingsSwitch {
    pub(super) fn new(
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
        use gpui_kit::base::{transition, Transition};
        let id = self.id;
        let focus = window
            .use_keyed_state((id.clone(), "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let focused = focus.is_focused(window);
        let policy = Transition::new(std::time::Duration::from_millis(if self.reduced_motion {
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

pub(super) fn theme_labels(language: Language) -> Vec<SharedString> {
    let text = language.text();
    vec![
        text.theme_light.into(),
        text.theme_dark.into(),
        text.theme_auto.into(),
    ]
}
pub(super) fn theme_index(theme: ThemePreference) -> usize {
    match theme {
        ThemePreference::Light => 0,
        ThemePreference::Dark => 1,
        ThemePreference::Auto => 2,
    }
}

#[allow(clippy::vec_init_then_push)]
pub(super) fn engine_labels(language: Language) -> Vec<SharedString> {
    let mut labels = Vec::with_capacity(2);
    #[cfg(feature = "codex-harness")]
    labels.push(match language {
        Language::Chinese => {
            "Codex 双擎主备（默认 · 优先官方 App-Server，自动回退内置内核）".into()
        }
        Language::English => {
            "Codex Dual-Engine (default · Official App-Server + Built-in fallback)".into()
        }
    });
    #[cfg(feature = "cnx-native")]
    labels.push(match language {
        Language::Chinese => "Pi 自由模式（纯内置原生内核）".into(),
        Language::English => "Pi native (built-in runtime)".into(),
    });
    labels
}

pub(super) fn engine_switch_available() -> bool {
    cfg!(all(feature = "codex-harness", feature = "cnx-native"))
}

pub(super) fn engine_index(engine: cnx_runtime::EngineKind) -> usize {
    match engine {
        cnx_runtime::EngineKind::CodexCompatible => 0,
        cnx_runtime::EngineKind::PiNative => {
            usize::from(cfg!(all(feature = "codex-harness", feature = "cnx-native")))
        }
    }
}

pub(super) const ACCOUNT_OAUTH_LABEL: &str = "Provider OAuth";

pub(super) fn auth_provider_labels(language: Language) -> Vec<SharedString> {
    match language {
        Language::Chinese => vec![
            "API Key".into(),
            "ChatGPT OAuth".into(),
            "DeepSeek OAuth".into(),
            ACCOUNT_OAUTH_LABEL.into(),
            "Native OAuth".into(),
            "自定义 OAuth".into(),
        ],
        Language::English => vec![
            "API key".into(),
            "ChatGPT OAuth".into(),
            "DeepSeek OAuth".into(),
            ACCOUNT_OAUTH_LABEL.into(),
            "Native OAuth".into(),
            "Custom OAuth".into(),
        ],
    }
}

pub(super) fn auth_provider_index(provider: Option<cnx_runtime::auth::AuthProvider>) -> usize {
    match provider {
        None => 0,
        Some(cnx_runtime::auth::AuthProvider::ChatGpt) => 1,
        Some(cnx_runtime::auth::AuthProvider::DeepSeek) => 2,
        Some(cnx_runtime::auth::AuthProvider::Provider) => 3,
        Some(cnx_runtime::auth::AuthProvider::Pi) => 4,
        Some(cnx_runtime::auth::AuthProvider::Custom) => 5,
        Some(
            cnx_runtime::auth::AuthProvider::Anthropic
            | cnx_runtime::auth::AuthProvider::Gemini
            | cnx_runtime::auth::AuthProvider::AzureOpenAi
            | cnx_runtime::auth::AuthProvider::AwsBedrock,
        ) => 0,
    }
}

pub(super) use crate::ui_primitives::{
    section_from_key, settings_nav_groups, SettingsSection as Section,
};

/// native desktop `w-28`: the px suffix sits inside the field, and the value is right-aligned.
const INTERFACE_FONT_FIELD_WIDTH: Pixels = px(112.);
const INTERFACE_FONT_FIELD_HEIGHT: Pixels = px(28.);

fn interface_font_frame() -> Div {
    div()
        .relative()
        .w(INTERFACE_FONT_FIELD_WIDTH)
        .h(INTERFACE_FONT_FIELD_HEIGHT)
        .flex_shrink_0()
}

fn interface_font_input<T: Styled>(control: T, font_size: Pixels, c: &ThemeColors) -> T {
    settings_input(control, INTERFACE_FONT_FIELD_HEIGHT, font_size, c)
        .w_full()
        .rounded(px(6.))
        .pl(px(8.))
        .pr(px(32.))
        .text_align(gpui::TextAlign::Right)
}

fn interface_font_unit(font_size: Pixels, c: &ThemeColors) -> Div {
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

fn settings_title(label: &'static str, compact: bool, font_size: Pixels) -> Div {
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

fn settings_group_label(label: &'static str, font_size: Pixels, c: &ThemeColors) -> Div {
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

fn settings_caption(label: impl Into<SharedString>, font_size: Pixels, c: &ThemeColors) -> Div {
    div()
        .text_size(font_size - px(2.))
        .text_color(rgba(c.foreground_subtle))
        .child(label.into())
}

fn settings_frame(font_size: Pixels, c: &ThemeColors) -> Div {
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

#[cfg_attr(not(test), allow(dead_code))]
fn settings_save_row() -> Div {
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

#[cfg_attr(not(test), allow(dead_code))]
fn settings_save_feedback(label: &'static str, font_size: Pixels, c: &ThemeColors) -> Div {
    div()
        .min_w_0()
        .max_w_full()
        .text_size(font_size)
        .line_height(relative(1.5))
        .text_color(rgb(c.accent_green))
        .child(label)
}

fn card(c: &ThemeColors) -> Div {
    div()
        .v_flex()
        .gap_0()
        .p_0()
        .w_full()
        .overflow_hidden()
        .rounded(px(12.))
        .border_1()
        .border_color(rgba(c.settings_border))
        .bg(rgb(c.card_bg))
}

#[allow(dead_code)]
fn labeled_input(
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

#[allow(dead_code, clippy::too_many_arguments)]
fn collapsible_card(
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

fn setting_row_frame(stacked: bool) -> Div {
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

fn setting_control_frame(stacked: bool) -> Div {
    div()
        .min_w_0()
        .flex_shrink_0()
        .h_flex()
        .items_center()
        .justify_end()
        .when(stacked, |control| control.w_full())
        .when(!stacked, |control| control.w(px(192.)))
}

fn setting_row(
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
                .gap(px(4.))
                .min_w_0()
                .when(stacked, |text| text.w_full())
                .when(!stacked, |text| text.flex_1().min_w(px(160.)))
                .child(div().font_medium().child(label.into()))
                .child(
                    div()
                        .line_height(px(24.))
                        .text_color(rgba(c.muted_foreground))
                        .child(description.into()),
                ),
        )
        .child(setting_control_frame(stacked).child(control))
}

fn settings_input<T: Styled>(control: T, height: Pixels, font_size: Pixels, c: &ThemeColors) -> T {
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

fn settings_select<T: Styled>(control: T, font_size: Pixels, c: &ThemeColors) -> T {
    settings_input(control, px(32.), font_size, c).pr(px(8.))
}

#[derive(Clone, Copy)]
enum Shortcut {
    Primary(&'static str),
    PrimaryShift(&'static str),
    PrimaryAlt(&'static str),
    PrimaryAltShift(&'static str),
    EmergencyAbort,
    Escape,
}

impl Shortcut {
    fn parts(self, apple: bool) -> Vec<&'static str> {
        match (self, apple) {
            (Self::Primary(key), true) => vec!["⌘", key],
            (Self::Primary(key), false) => vec!["Ctrl", key],
            (Self::PrimaryShift(key), true) => vec!["⇧", "⌘", key],
            (Self::PrimaryShift(key), false) => vec!["Ctrl", "Shift", key],
            (Self::PrimaryAlt(key), true) => vec!["⌥", "⌘", key],
            (Self::PrimaryAlt(key), false) => vec!["Ctrl", "Alt", key],
            (Self::PrimaryAltShift(key), true) => vec!["⌥", "⇧", "⌘", key],
            (Self::PrimaryAltShift(key), false) => vec!["Ctrl", "Alt", "Shift", key],
            (Self::EmergencyAbort, true) => vec!["⇧", "⌘", "Esc"],
            (Self::EmergencyAbort, false) => vec!["Ctrl", "Alt", "Esc"],
            (Self::Escape, _) => vec!["Esc"],
        }
    }
}

fn shortcut_keycap(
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

fn shortcut_row_frame(narrow: bool) -> Div {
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

fn shortcut_key_group() -> Div {
    div()
        .h_flex()
        .items_center()
        .flex_wrap()
        .min_w_0()
        .max_w_full()
        .gap(px(4.))
}

fn provider_field_label(label: &'static str, label_size: Pixels, c: &ThemeColors) -> Div {
    div()
        .text_size(label_size)
        .line_height(relative(1.5))
        .text_color(rgba(c.foreground_subtle))
        .child(label)
}

#[allow(dead_code)]
pub(super) fn chip_button(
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
                .when(active, |d| d.font_semibold())
                .when(!active, |d| d.font_medium())
                .text_color(text_col)
                .child(label.into()),
        )
}

fn provider_field(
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

pub(super) fn settings_uses_stacked_top_rail(viewport_width: Pixels) -> bool {
    viewport_width < px(560.)
}

pub(super) const fn settings_compact_rail_width(is_macos: bool) -> f32 {
    if is_macos {
        80.
    } else {
        68.
    }
}

impl PiDesktopApp {
    pub(super) fn settings_view(
        &self,
        window: &Window,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let viewport_w = window.viewport_size().width;
        let compact = viewport_w < px(1024.);
        let narrow = viewport_w < px(640.);
        let stacked_top_rail = settings_uses_stacked_top_rail(viewport_w);
        let search_query = self
            .settings_ui
            .settings_search_input
            .read(cx)
            .value()
            .to_string();
        let search_active = !search_query.trim().is_empty();
        let search_hits = if search_active {
            search_index::filter_settings_search(&search_query)
        } else {
            Vec::new()
        };
        let section_hit_counts = if search_active {
            search_index::section_search_match_counts(&search_hits)
        } else {
            HashMap::new()
        };
        let compact_rail_w = settings_compact_rail_width(cfg!(target_os = "macos"));
        let mut navigation = div()
            .v_flex()
            .w(px(if compact { compact_rail_w } else { 268. }))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(c.sidebar_bg))
            .child(
                div()
                    .id("settings-nav-titlebar-drag")
                    .h(px(48.))
                    .w_full()
                    .window_control_area(gpui::WindowControlArea::Drag),
            )
            .child(
                div()
                    .px(px(8.))
                    .pt(px(12.))
                    .pb(px(8.))
                    .child(SettingsCommand::new(
                        "settings-back",
                        settings_back_button(
                            self.tr("返回", "Back"),
                            compact,
                            self.ui_text(14.),
                            c,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.settings_ui.show_settings = false;
                            this.focus_composer(window, cx);
                            cx.notify();
                        })),
                        CommandKind::Back,
                        c,
                        self.preferences.reduced_motion,
                    )),
            )
            .when(!compact, |nav| {
                let expert_mode = self.preferences.settings_expert_mode;
                nav.child(
                    div()
                        .px(px(12.))
                        .pb(px(10.))
                        .v_flex()
                        .gap(px(8.))
                        .child(SettingsField::new(
                            &self.settings_ui.settings_search_input,
                            settings_input(
                                Input::new(&self.settings_ui.settings_search_input),
                                px(32.),
                                self.ui_text(13.),
                                c,
                            )
                            .w_full()
                            .aria_label(self.tr("搜索所有设置项", "Search settings")),
                            c,
                            self.preferences.reduced_motion,
                        ))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .p(px(2.))
                                .gap(px(2.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgba(c.settings_border))
                                .bg(rgba(c.card_user_bg))
                                .child(
                                    Button::new("settings-mode-essential")
                                        .ghost()
                                        .xsmall()
                                        .flex_1()
                                        .selected(!expert_mode)
                                        .tooltip(self.tr(
                                            "仅展示日常核心设置；所有高级项仍可通过上方搜索框直接命中",
                                            "Show core daily settings; all expert options remain 100% searchable",
                                        ))
                                        .child(self.tr("精简视图", "Essential"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.preferences.settings_expert_mode = false;
                                            this.persist_active_session();
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("settings-mode-expert")
                                        .ghost()
                                        .xsmall()
                                        .flex_1()
                                        .selected(expert_mode)
                                        .child(self.tr("专家视图", "Expert"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.preferences.settings_expert_mode = true;
                                            this.persist_active_session();
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
            });
        let mut nav_items = div()
            .id("settings-nav")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(8.))
            .pb(px(12.))
            .gap(px(16.));
        let groups = settings_nav_groups();
        let mut index = 0usize;
        for (group_index, (group_id, sections)) in groups.into_iter().enumerate() {
            let group_label = match group_id {
                "basics" => self.tr("基础设置", "Basics"),
                "agent-capabilities" => self.tr("智能体与扩展", "Agent & Extensions"),
                _ => self.tr("系统与数据", "System & Data"),
            };
            let mut group_view =
                div()
                    .v_flex()
                    .gap(px(4.))
                    .when(compact && group_index > 0, |group| {
                        group
                            .border_t(px(1.))
                            .border_color(rgba(c.settings_border))
                            .pt(px(12.))
                    });
            if !compact {
                group_view =
                    group_view.child(settings_group_label(group_label, self.ui_text(14.), c));
            }
            let mut rendered_in_group = 0usize;
            for section in sections {
                let section = *section;
                let is_essential = matches!(
                    section,
                    Section::General
                        | Section::Appearance
                        | Section::Providers
                        | Section::Shortcuts
                        | Section::Skills
                );
                let currently_active = self.settings_ui.settings_section == section;
                if !self.preferences.settings_expert_mode
                    && !search_active
                    && !is_essential
                    && !currently_active
                {
                    continue;
                }
                rendered_in_group += 1;
                let item_index = index;
                index += 1;
                let label = section.label(self.language);
                let hit_badge = section_hit_counts.get(&section).copied().unwrap_or(0);
                let selected = !search_active
                    && (self.settings_ui.settings_section == section
                        || (section == Section::General
                            && self.settings_ui.settings_section == Section::Appearance)
                        || (section == Section::Activity
                            && self.settings_ui.settings_section == Section::AgentConfig));
                let id = format!("settings-section-{item_index}");
                let nav_inner = if !compact && hit_badge > 0 {
                    settings_nav_content(label, section.icon(), false, self.ui_text(14.))
                        .justify_between()
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(px(5.))
                                .bg(rgba(c.selected))
                                .text_size(px(10.5))
                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                .font_features(crate::theme::tabular_nums())
                                .text_color(rgb(c.link))
                                .child(hit_badge.to_string()),
                        )
                } else {
                    settings_nav_content(label, section.icon(), compact, self.ui_text(14.))
                };
                let button =
                    settings_section_button(id.clone(), label, compact, nav_inner, selected, c, cx)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if !this
                                .settings_ui
                                .settings_search_input
                                .read(cx)
                                .value()
                                .is_empty()
                            {
                                this.settings_ui
                                    .settings_search_input
                                    .update(cx, |inp, cx| {
                                        inp.set_value(String::new(), window, cx);
                                    });
                            }
                            this.settings_ui.settings_section = section;
                            this.preferences.settings_section = Some(section.key().into());
                            this.settings_ui.settings_error.clear();
                            this.settings_ui.settings_saved = false;
                            this.persist_active_session();
                            cx.notify();
                        }));
                group_view = group_view.child(SettingsCommand::new(
                    id,
                    button,
                    CommandKind::Navigation { selected },
                    c,
                    self.preferences.reduced_motion,
                ));
            }
            if rendered_in_group > 0 {
                nav_items = nav_items.child(group_view);
            }
        }
        if !self.preferences.settings_expert_mode && !search_active && !compact {
            nav_items = nav_items.child(
                div().px(px(4.)).child(
                    Button::new("settings-expand-expert-pill")
                        .ghost()
                        .xsmall()
                        .w_full()
                        .child(self.tr(
                            "展开专家设置（策略护栏 / 子智能体 / 审计统计）",
                            "Show Expert Sections (Guardrails / Subagents / Analytics)",
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.preferences.settings_expert_mode = true;
                            this.persist_active_session();
                            cx.notify();
                        })),
                ),
            );
        }
        navigation = navigation.child(nav_items);
        if !compact {
            navigation = navigation.child(self.settings_footer(c));
        }
        let content_inset = if cfg!(target_os = "windows") { 6. } else { 4. };
        let page_title = if search_active {
            self.tr("搜索设置", "Search Settings")
        } else {
            self.settings_ui.settings_section.label(self.language)
        };
        let content = if search_active {
            self.render_settings_search_results(&search_query, &search_hits, c, cx)
        } else {
            match self.settings_ui.settings_section {
                Section::General => self.general_settings(c, cx),
                Section::Appearance => self.appearance_settings(c, cx),
                Section::Providers => self.provider_settings_v2(c, cx),
                Section::AgentConfig => self.advanced_and_sync_settings(c, cx),
                Section::Shortcuts => self.shortcut_settings(window, c, cx),
                Section::AgentCapabilities => self.agent_capabilities_settings(narrow, c, cx),
                Section::Subagents => self.subagents_settings(narrow, c, cx),
                Section::Skills => self.skills_settings(c, cx),
                Section::Activity => self.activity_settings(c, cx),
            }
        };
        let effective_inset = if stacked_top_rail { 0. } else { content_inset };
        let body_px = if stacked_top_rail {
            12.
        } else if compact {
            16.
        } else {
            32.
        };
        let top_header = if stacked_top_rail {
            self.render_ultra_narrow_settings_top_rail(
                search_active,
                &section_hit_counts,
                window,
                c,
                cx,
            )
        } else {
            div()
                .h(px(48.))
                .w_full()
                .flex_shrink_0()
                .h_flex()
                .items_center()
                .child(
                    div()
                        .id("settings-content-titlebar-drag")
                        .h_full()
                        .flex_1()
                        .window_control_area(gpui::WindowControlArea::Drag),
                )
                .child(self.window_caption_controls(window, c))
                .into_any_element()
        };
        let root = settings_frame(self.ui_text(14.), c)
            .when(!stacked_top_rail, |frame| frame.child(navigation))
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pr(px(effective_inset))
                    .pb(px(effective_inset))
                    .pt(px(effective_inset))
                    .child(
                        div()
                            .v_flex()
                            .size_full()
                            .min_h_0()
                            .when(!stacked_top_rail, |panel| {
                                panel
                                    .rounded(px(12.))
                                    .border_1()
                                    .border_color(rgba(c.settings_border))
                            })
                            .bg(rgb(c.root_bg))
                            .child(top_header)
                            .child(
                                div()
                                    .id("settings-scroll")
                                    .overflow_y_scroll()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .child(
                                        div()
                                            .v_flex()
                                            .mx_auto()
                                            .w_full()
                                            .max_w(px(896.))
                                            .px(px(body_px))
                                            .pb(px(if compact { 32. } else { 40. }))
                                            .gap(px(28.))
                                            .when(compact, |col| {
                                                col.child(SettingsField::new(
                                                    &self.settings_ui.settings_search_input,
                                                    settings_input(
                                                        Input::new(
                                                            &self.settings_ui.settings_search_input,
                                                        ),
                                                        px(32.),
                                                        self.ui_text(13.),
                                                        c,
                                                    )
                                                    .w_full()
                                                    .aria_label(
                                                        self.tr(
                                                            "搜索所有设置项",
                                                            "Search settings",
                                                        ),
                                                    ),
                                                    c,
                                                    self.preferences.reduced_motion,
                                                ))
                                            })
                                            .child(settings_title(
                                                page_title,
                                                compact,
                                                self.ui_text(14.),
                                            ))
                                            .child(content)
                                            .when(
                                                !self.settings_ui.settings_error.is_empty(),
                                                |view| {
                                                    view.child(
                                                        div()
                                                            .text_color(rgb(c.workflow_error))
                                                            .child(
                                                                self.settings_ui
                                                                    .settings_error
                                                                    .clone(),
                                                            ),
                                                    )
                                                },
                                            ),
                                    ),
                            ),
                    ),
            );
        root.into_any_element()
    }

    fn toggle_settings_card(&mut self, id: &'static str, cx: &mut Context<Self>) {
        if !self.settings_ui.settings_expanded_cards.remove(id) {
            self.settings_ui.settings_expanded_cards.insert(id);
        }
        cx.notify();
    }
}

#[derive(Clone)]
pub(crate) struct LocalUsage {
    tokens: usize,
    tool_calls: usize,
    sessions: usize,
}

fn session_tool_calls(messages: &[Message]) -> usize {
    let mut finished = HashSet::new();
    let mut count = 0usize;
    for message in messages {
        if let Some(result) = &message.tool_result {
            finished.insert(result.tool_call_id.clone());
            count += 1;
        }
    }
    for message in messages {
        if let Some(calls) = &message.tool_calls {
            count += calls
                .iter()
                .filter(|call| !finished.contains(&call.id))
                .count();
        }
    }
    count
}

fn local_usage<'a>(
    sessions: &HashMap<String, Session>,
    active: &Session,
    stored_tokens: impl IntoIterator<Item = (&'a str, usize)>,
    active_tokens: usize,
) -> LocalUsage {
    let mut tokens = active_tokens;
    for (id, count) in stored_tokens {
        if id != active.id {
            tokens = tokens.saturating_add(count);
        }
    }
    let mut tool_calls = session_tool_calls(&active.messages);
    let mut session_count = 1usize;
    for (id, session) in sessions {
        if id == &active.id {
            continue;
        }
        session_count += 1;
        tool_calls += session_tool_calls(&session.messages);
    }
    LocalUsage {
        tokens,
        tool_calls,
        sessions: session_count,
    }
}

fn usage_strip(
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
        card, engine_index, engine_labels, engine_switch_available, interface_font_frame,
        interface_font_input, interface_font_unit, local_usage, provider_field,
        provider_field_label, section_from_key, session_tool_calls, setting_control_frame,
        setting_row_frame, settings_caption, settings_compact_rail_width, settings_frame,
        settings_group_label, settings_input, settings_nav_button, settings_nav_content,
        settings_nav_groups, settings_save_button, settings_save_feedback, settings_save_row,
        settings_select, settings_title, settings_uses_stacked_top_rail,
        shortcut_key_group, shortcut_keycap, shortcut_row_frame,
        suggest_approval_prefix_from_audit, theme_index, theme_labels, Glyph, Language, Message,
        Section, Session, SharedString, Shortcut, ThemeColors, ThemePreference,
        INTERFACE_FONT_FIELD_HEIGHT, INTERFACE_FONT_FIELD_WIDTH,
    };
    use gpui_kit::{
        px, relative, rgb, rgba, AlignItems, AlignSelf, FlexDirection, FlexWrap, FontWeight,
        JustifyContent, Overflow, Position, Styled, TextAlign, WhiteSpace,
    };
    use std::collections::HashMap;

    #[test]
    fn engine_options_follow_the_compiled_runtime_set() {
        let labels = engine_labels(Language::English);
        let expected = usize::from(cfg!(feature = "codex-harness"))
            + usize::from(cfg!(feature = "cnx-native"));
        assert_eq!(labels.len(), expected);
        assert_eq!(
            engine_switch_available(),
            cfg!(all(feature = "codex-harness", feature = "cnx-native"))
        );
        assert_eq!(engine_index(cnx_runtime::EngineKind::CodexCompatible), 0);
        assert_eq!(
            engine_index(cnx_runtime::EngineKind::PiNative),
            usize::from(cfg!(all(feature = "codex-harness", feature = "cnx-native")))
        );
    }

    #[test]
    fn save_feedback_row_wraps_without_stretching_or_framing_the_action() {
        let mut row = settings_save_row();
        let style = row.style();
        assert_eq!(style.flex_direction, Some(FlexDirection::Row));
        assert_eq!(style.flex_wrap, Some(FlexWrap::Wrap));
        assert_eq!(style.align_items, Some(AlignItems::Center));
        assert_eq!(style.size.width, Some(relative(1.).into()));
        assert_eq!(style.min_size.width, Some(px(0.).into()));
        assert_eq!(style.min_size.height, Some(px(32.).into()));
        assert!(style.size.height.is_none());
        assert_eq!(style.padding.top, Some(px(4.).into()));
        assert_eq!(style.gap.width, Some(px(12.).into()));
        assert_eq!(style.gap.height, Some(px(8.).into()));
        assert!(style.background.is_none());
        assert!(style.padding.left.is_none());
        assert!(style.padding.right.is_none());
        assert!(style.overflow.x.is_none());
        assert!(style.overflow.y.is_none());
    }

    #[test]
    fn save_feedback_keeps_localized_text_readable_at_each_interface_size() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for language in [Language::Chinese, Language::English] {
                for font_size in [12., 14., 20.] {
                    let mut feedback = settings_save_feedback(
                        language.text().save_success,
                        px(font_size),
                        &colors,
                    );
                    let style = feedback.style();
                    assert_eq!(style.min_size.width, Some(px(0.).into()));
                    assert_eq!(style.max_size.width, Some(relative(1.).into()));
                    assert!(style.size.height.is_none());
                    assert_eq!(style.text.font_size, Some(px(font_size).into()));
                    assert_eq!(style.text.line_height, Some(relative(1.5)));
                    assert_eq!(style.text.color, Some(rgb(colors.accent_green).into()));
                    assert!(style.text.white_space.is_none());
                    assert!(style.background.is_none());
                }
            }
        }
    }

    #[test]
    fn settings_rows_stack_only_when_explicitly_requested_without_a_fixed_height() {
        for stacked in [false, true] {
            let mut row = setting_row_frame(stacked);
            let style = row.style();
            assert_eq!(
                style.flex_direction,
                Some(if stacked {
                    FlexDirection::Column
                } else {
                    FlexDirection::Row
                })
            );
            assert_eq!(
                style.align_items,
                Some(if stacked {
                    AlignItems::FlexStart
                } else {
                    AlignItems::Center
                })
            );
            assert_eq!(style.size.width, Some(relative(1.).into()));
            assert_eq!(style.min_size.width, Some(px(0.).into()));
            assert!(style.size.height.is_none());
            assert_eq!(style.gap.width, Some(px(16.).into()));
            assert_eq!(style.gap.height, Some(px(16.).into()));
            assert_eq!(style.padding.left, Some(px(16.).into()));
            assert_eq!(style.padding.right, Some(px(16.).into()));
            assert_eq!(style.padding.top, Some(px(12.).into()));
            assert_eq!(style.padding.bottom, Some(px(12.).into()));
        }
    }

    #[test]
    fn settings_spacing_resolves_to_fixed_pixels_at_every_interface_size() {
        for font_size in 12..=20 {
            let rem_size = px(font_size as f32);
            for colors in [ThemeColors::light(), ThemeColors::dark()] {
                for (mut frame, horizontal, vertical, padding) in [
                    (setting_row_frame(false), 16., 16., Some((16., 12.))),
                    (setting_row_frame(true), 16., 16., Some((16., 12.))),
                    (shortcut_row_frame(false), 12., 12., Some((16., 12.))),
                    (shortcut_row_frame(true), 8., 8., Some((16., 12.))),
                    (settings_save_row(), 12., 8., None),
                    (
                        provider_field("Base URL", rem_size, gpui_kit::div(), &colors),
                        4.,
                        4.,
                        None,
                    ),
                ] {
                    let style = frame.style();
                    let resolve = |length: Option<gpui_kit::DefiniteLength>| {
                        length.unwrap().to_pixels(px(800.).into(), rem_size)
                    };
                    assert_eq!(resolve(style.gap.width), px(horizontal));
                    assert_eq!(resolve(style.gap.height), px(vertical));
                    if let Some((inline, block)) = padding {
                        assert_eq!(resolve(style.padding.left), px(inline));
                        assert_eq!(resolve(style.padding.right), px(inline));
                        assert_eq!(resolve(style.padding.top), px(block));
                        assert_eq!(resolve(style.padding.bottom), px(block));
                    }
                }
                let mut label = settings_group_label("Basics", rem_size, &colors);
                assert_eq!(
                    label
                        .style()
                        .padding
                        .bottom
                        .unwrap()
                        .to_pixels(px(800.).into(), rem_size),
                    px(4.)
                );
            }
        }
    }

    #[test]
    fn settings_controls_keep_the_reference_column_unless_explicitly_stacked() {
        for stacked in [false, true] {
            let mut control = setting_control_frame(stacked);
            let style = control.style();
            assert_eq!(
                style.size.width,
                Some(if stacked {
                    relative(1.).into()
                } else {
                    px(192.).into()
                })
            );
            assert_eq!(style.min_size.width, Some(px(0.).into()));
            assert_eq!(style.flex_shrink, Some(0.));
            assert_eq!(style.align_items, Some(AlignItems::Center));
            assert_eq!(style.justify_content, Some(JustifyContent::End));
            assert!(style.size.height.is_none());
        }
    }

    #[test]
    fn settings_cards_constrain_overflow_and_keep_the_reference_frame() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            let mut card = card(&colors);
            let style = card.style();
            assert_eq!(style.overflow.x, Some(Overflow::Hidden));
            assert_eq!(style.overflow.y, Some(Overflow::Hidden));
            assert_eq!(style.size.width, Some(relative(1.).into()));
            assert!(style.size.height.is_none());
            assert_eq!(style.padding.left, Some(px(0.).into()));
            assert_eq!(style.padding.right, Some(px(0.).into()));
            assert_eq!(style.padding.top, Some(px(0.).into()));
            assert_eq!(style.padding.bottom, Some(px(0.).into()));
            assert_eq!(style.corner_radii.top_left, Some(px(12.).into()));
            assert_eq!(style.corner_radii.top_right, Some(px(12.).into()));
            assert_eq!(style.corner_radii.bottom_left, Some(px(12.).into()));
            assert_eq!(style.corner_radii.bottom_right, Some(px(12.).into()));
            assert_eq!(style.background, Some(rgb(colors.card_bg).into()));
            assert_eq!(
                style.border_color,
                Some(rgba(colors.settings_border).into())
            );
        }
    }

    #[test]
    fn shortcut_parts_use_platform_modifier_names_and_order() {
        for key in ["N", "B", "K", ",", "L", "J"] {
            assert_eq!(Shortcut::Primary(key).parts(true), vec!["⌘", key]);
            assert_eq!(Shortcut::Primary(key).parts(false), vec!["Ctrl", key]);
        }
        assert_eq!(Shortcut::PrimaryShift("D").parts(true), vec!["⇧", "⌘", "D"]);
        assert_eq!(
            Shortcut::PrimaryShift("D").parts(false),
            vec!["Ctrl", "Shift", "D"]
        );
        for apple in [false, true] {
            assert_eq!(Shortcut::Escape.parts(apple), vec!["Esc"]);
        }
    }

    #[test]
    fn shortcut_keycaps_keep_reference_geometry_palette_and_platform_font() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for font_size in [12., 14., 20.] {
                for apple in [false, true] {
                    let mono = SharedString::from("Test Mono");
                    let mut keycap =
                        shortcut_keycap("K", px(font_size), apple, mono.clone(), &colors);
                    let style = keycap.style();
                    assert_eq!(style.size.height, Some(px(16.).into()));
                    assert!(style.size.width.is_none());
                    assert_eq!(style.min_size.width, Some(px(16.).into()));
                    assert_eq!(style.flex_shrink, Some(0.));
                    assert_eq!(style.padding.left, Some(px(6.).into()));
                    assert_eq!(style.padding.right, Some(px(6.).into()));
                    assert_eq!(style.corner_radii.top_left, Some(px(6.).into()));
                    assert_eq!(style.corner_radii.top_right, Some(px(6.).into()));
                    assert_eq!(style.corner_radii.bottom_left, Some(px(6.).into()));
                    assert_eq!(style.corner_radii.bottom_right, Some(px(6.).into()));
                    assert_eq!(style.align_items, Some(AlignItems::Center));
                    assert_eq!(style.justify_content, Some(JustifyContent::Center));
                    assert_eq!(style.background, Some(rgb(colors.shortcut_bg).into()));
                    assert_eq!(
                        style.text.color,
                        Some(rgb(colors.shortcut_foreground).into())
                    );
                    assert_eq!(style.text.font_size, Some(px(font_size - 4.).into()));
                    assert_eq!(style.text.font_weight, Some(FontWeight::MEDIUM));
                    assert_eq!(
                        style.text.font_family,
                        Some(if apple { ".SystemUIFont".into() } else { mono })
                    );
                    assert_eq!(style.text.white_space, Some(WhiteSpace::Nowrap));
                }
            }
        }
    }

    #[test]
    fn shortcut_rows_stack_on_narrow_layouts_without_fixing_the_height() {
        for narrow in [false, true] {
            let mut row = shortcut_row_frame(narrow);
            let style = row.style();
            assert_eq!(
                style.flex_direction,
                Some(if narrow {
                    FlexDirection::Column
                } else {
                    FlexDirection::Row
                })
            );
            assert_eq!(
                style.align_items,
                Some(if narrow {
                    AlignItems::FlexStart
                } else {
                    AlignItems::Center
                })
            );
            assert_eq!(style.justify_content, Some(JustifyContent::SpaceBetween));
            assert_eq!(style.min_size.width, Some(px(0.).into()));
            assert!(style.size.height.is_none());
            assert_eq!(style.padding.left, Some(px(16.).into()));
            assert_eq!(style.padding.right, Some(px(16.).into()));
            assert_eq!(style.padding.top, Some(px(12.).into()));
            assert_eq!(style.padding.bottom, Some(px(12.).into()));
            let gap = Some(px(if narrow { 8. } else { 12. }).into());
            assert_eq!(style.gap.width, gap);
            assert_eq!(style.gap.height, gap);
        }
    }

    #[test]
    fn shortcut_groups_wrap_between_keys_within_the_available_width() {
        let mut group = shortcut_key_group();
        let style = group.style();
        assert_eq!(style.flex_direction, Some(FlexDirection::Row));
        assert_eq!(style.flex_wrap, Some(FlexWrap::Wrap));
        assert_eq!(style.align_items, Some(AlignItems::Center));
        assert_eq!(style.min_size.width, Some(px(0.).into()));
        assert_eq!(style.max_size.width, Some(relative(1.).into()));
        assert_eq!(style.gap.width, Some(px(4.).into()));
        assert_eq!(style.gap.height, Some(px(4.).into()));
        assert!(style.size.height.is_none());
    }

    #[test]
    fn settings_selects_keep_reference_insets_without_squeezing_the_text_row() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for font_size in 12..=20 {
                let font_size = font_size as f32;
                let mut control = settings_select(gpui_kit::div(), px(font_size), &colors);
                let style = control.style();
                assert_eq!(style.size.height, Some(px(32.).into()));
                assert!(style.size.width.is_none());
                assert_eq!(style.min_size.width, Some(px(0.).into()));
                assert_eq!(style.padding.left, Some(px(12.).into()));
                assert_eq!(style.padding.right, Some(px(8.).into()));
                assert_eq!(style.padding.top, Some(px(0.).into()));
                assert_eq!(style.padding.bottom, Some(px(0.).into()));
                assert_eq!(style.text.font_size, Some(px(font_size).into()));
                assert_eq!(style.text.line_height, Some(relative(1.5)));
                assert_eq!(style.background, Some(rgb(colors.dock_bg).into()));
                assert_eq!(
                    style.border_color,
                    Some(rgba(colors.settings_border).into())
                );
            }
        }
    }

    #[test]
    fn single_line_settings_inputs_store_height_in_the_rendered_style() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for height in [32., 36.] {
                for font_size in 12..=20 {
                    let font_size = font_size as f32;
                    let mut control =
                        settings_input(gpui_kit::div(), px(height), px(font_size), &colors);
                    let style = control.style();
                    assert_eq!(style.size.height, Some(px(height).into()));
                    assert_eq!(style.min_size.width, Some(px(0.).into()));
                    assert_eq!(style.padding.left, Some(px(12.).into()));
                    assert_eq!(style.padding.right, Some(px(12.).into()));
                    assert_eq!(style.padding.top, Some(px(0.).into()));
                    assert_eq!(style.padding.bottom, Some(px(0.).into()));
                    assert_eq!(style.text.font_size, Some(px(font_size).into()));
                    assert_eq!(style.text.line_height, Some(relative(1.5)));
                    assert_eq!(style.background, Some(rgb(colors.dock_bg).into()));
                    assert_eq!(
                        style.border_color,
                        Some(rgba(colors.settings_border).into())
                    );
                }
            }
        }
    }

    #[test]
    fn provider_labels_follow_interface_line_height_without_fixing_their_frame() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for font_size in 12..=20 {
                for label in ["Base URL", "API Key", "模型", "Model"] {
                    let font_size = px(font_size as f32);
                    let mut label = provider_field_label(label, font_size, &colors);
                    let style = label.style();
                    assert_eq!(style.text.font_size, Some(font_size.into()));
                    assert_eq!(style.text.line_height, Some(relative(1.5)));
                    assert_eq!(
                        style.text.color,
                        Some(rgba(colors.foreground_subtle).into())
                    );
                    assert!(style.size.width.is_none());
                    assert!(style.size.height.is_none());
                    assert!(style.text.white_space.is_none());
                }
            }
        }
    }

    #[test]
    fn settings_frame_scopes_reference_font_and_line_height_to_its_own_surface() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for font_size in 12..=20 {
                let font_size = font_size as f32;
                let mut frame = settings_frame(px(font_size), &colors);
                let style = frame.style();
                assert_eq!(style.text.font_size, Some(px(font_size).into()));
                assert_eq!(style.text.line_height, Some(relative(1.5)));
                assert_eq!(style.background, Some(rgb(colors.sidebar_bg).into()));
                assert_eq!(style.size.width, Some(relative(1.).into()));
                assert_eq!(style.size.height, Some(relative(1.).into()));
                assert_eq!(style.min_size.width, Some(px(0.).into()));
                assert_eq!(style.min_size.height, Some(px(0.).into()));
            }
        }
    }

    #[test]
    fn settings_captions_use_additive_small_text_without_fixing_their_height() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for font_size in [12., 14., 20.] {
                let mut caption = settings_caption("Caption", px(font_size), &colors);
                let style = caption.style();
                assert_eq!(style.text.font_size, Some(px(font_size - 2.).into()));
                assert_eq!(
                    style.text.color,
                    Some(rgba(colors.foreground_subtle).into())
                );
                assert!(style.size.height.is_none());
            }
        }
    }

    #[test]
    fn settings_titles_follow_additive_reference_font_tokens_and_allow_wrapping() {
        for language in [Language::Chinese, Language::English] {
            for font_size in [12., 14., 20.] {
                for compact in [false, true] {
                    for section in [
                        Section::General,
                        Section::Appearance,
                        Section::Providers,
                        Section::AgentCapabilities,
                        Section::Subagents,
                        Section::Skills,
                        Section::Shortcuts,
                        Section::Activity,
                    ] {
                        let mut title =
                            settings_title(section.label(language), compact, px(font_size));
                        let style = title.style();
                        assert_eq!(
                            style.text.font_size,
                            Some(px(font_size + if compact { 10. } else { 16. }).into())
                        );
                        assert_eq!(
                            style.text.line_height,
                            Some(relative(if compact { 4. / 3. } else { 1.2 }))
                        );
                        assert_eq!(style.text.font_weight, Some(FontWeight::SEMIBOLD));
                        assert_eq!(style.size.width, Some(relative(1.).into()));
                        assert_eq!(style.min_size.width, Some(px(0.).into()));
                        assert!(style.size.height.is_none());
                        assert!(style.text.white_space.is_none());
                    }
                }
            }
        }
    }

    #[test]
    fn settings_group_labels_follow_small_font_and_opaque_muted_color() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for label in [
                "基础设置",
                "Basics",
                "智能体能力",
                "Agent capabilities",
                "Data & stats",
            ] {
                for font_size in [12., 14., 20.] {
                    let mut label = settings_group_label(label, px(font_size), &colors);
                    let style = label.style();
                    assert_eq!(style.text.font_size, Some(px(font_size - 2.).into()));
                    assert_eq!(style.text.line_height, Some(relative(1.5)));
                    assert_eq!(
                        style.text.color,
                        Some(rgb(colors.remote_foreground_muted).into())
                    );
                    assert_eq!(style.text.font_weight, Some(FontWeight::MEDIUM));
                    assert_eq!(style.padding.left, Some(px(10.).into()));
                    assert_eq!(style.padding.right, Some(px(10.).into()));
                    assert_eq!(style.padding.bottom, Some(px(4.).into()));
                    assert!(style.size.height.is_none());
                }
            }
        }
    }

    #[test]
    fn interface_font_field_is_112px() {
        assert_eq!(INTERFACE_FONT_FIELD_WIDTH, px(112.));
        assert_eq!(INTERFACE_FONT_FIELD_HEIGHT, px(28.));
        let mut frame = interface_font_frame();
        let style = frame.style();
        assert_eq!(style.position, Some(Position::Relative));
        assert_eq!(style.size.width, Some(px(112.).into()));
        assert_eq!(style.size.height, Some(px(28.).into()));
        assert_eq!(style.flex_shrink, Some(0.));
    }

    #[test]
    fn interface_font_input_reserves_a_fixed_unit_slot_in_both_themes() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for font_size in [12., 14., 20.] {
                let mut input = interface_font_input(gpui_kit::div(), px(font_size), &colors);
                let style = input.style();
                assert_eq!(style.size.height, Some(px(28.).into()));
                assert_eq!(style.size.width, Some(relative(1.).into()));
                assert_eq!(style.padding.left, Some(px(8.).into()));
                assert_eq!(style.padding.right, Some(px(32.).into()));
                assert_eq!(style.corner_radii.top_left, Some(px(6.).into()));
                assert_eq!(style.text.text_align, Some(TextAlign::Right));
                assert_eq!(style.text.font_size, Some(px(font_size).into()));
                assert_eq!(style.background, Some(rgb(colors.dock_bg).into()));

                let mut unit = interface_font_unit(px(font_size), &colors);
                let style = unit.style();
                assert_eq!(style.position, Some(Position::Absolute));
                assert_eq!(style.inset.right, Some(px(8.).into()));
                assert_eq!(style.inset.top, Some(px(0.).into()));
                assert_eq!(style.size.height, Some(relative(1.).into()));
                assert_eq!(style.align_items, Some(AlignItems::Center));
                assert_eq!(style.text.font_size, Some(px(font_size + 2.).into()));
                assert_eq!(
                    style.text.color,
                    Some(rgba(colors.foreground_subtle).into())
                );
            }
        }
    }

    #[test]
    fn save_action_keeps_compact_height_without_fixing_localized_content_width() {
        for language in [Language::Chinese, Language::English] {
            for font_size in [12., 14., 20.] {
                let mut button = settings_save_button(language.text().save_btn, px(font_size));
                let style = button.style();
                assert_eq!(style.size.height, Some(px(32.).into()));
                assert!(style.size.width.is_none());
                assert_eq!(style.align_self, Some(AlignSelf::Start));
                assert_eq!(style.padding.left, Some(px(10.).into()));
                assert_eq!(style.padding.right, Some(px(10.).into()));
            }
        }
    }

    #[test]
    fn settings_navigation_keeps_wide_rows_and_centered_compact_targets() {
        for language in [Language::Chinese, Language::English] {
            for font_size in [12., 14., 20.] {
                for compact in [false, true] {
                    let label = Section::Providers.label(language);
                    let mut content =
                        settings_nav_content(label, Glyph::Package, compact, px(font_size));
                    let style = content.style();
                    assert_eq!(style.text.font_size, Some(px(font_size).into()));
                    assert_eq!(style.text.line_height, Some(px(20.).into()));
                    assert_eq!(
                        style.justify_content,
                        if compact {
                            Some(JustifyContent::Center)
                        } else {
                            None
                        }
                    );
                    assert_eq!(
                        style.gap.width,
                        if compact { None } else { Some(px(8.).into()) }
                    );
                    let mut button = settings_nav_button("nav-test", label, compact, content);
                    let style = button.style();
                    assert_eq!(
                        style.size.width,
                        Some(if compact {
                            px(40.).into()
                        } else {
                            relative(1.).into()
                        })
                    );
                    assert_eq!(
                        style.size.height,
                        Some(px(if compact { 40. } else { 32. }).into())
                    );
                    let padding = Some(px(if compact { 0. } else { 10. }).into());
                    assert_eq!(style.padding.left, padding);
                    assert_eq!(style.padding.right, padding);
                }
            }
        }
    }

    #[test]
    fn theme_options_keep_light_dark_auto_order() {
        assert_eq!(
            theme_labels(Language::English),
            vec![
                SharedString::from("Light"),
                SharedString::from("Dark"),
                SharedString::from("System"),
            ]
        );
        assert_eq!(theme_index(ThemePreference::Light), 0);
        assert_eq!(theme_index(ThemePreference::Dark), 1);
        assert_eq!(theme_index(ThemePreference::Auto), 2);
    }

    #[test]
    fn settings_navigation_follows_the_reference_group_order() {
        let groups = settings_nav_groups();
        assert_eq!(
            groups[0],
            (
                "basics",
                &[Section::General, Section::Providers, Section::Shortcuts][..]
            )
        );
        assert_eq!(
            groups[1],
            (
                "agent-capabilities",
                &[Section::AgentCapabilities, Section::Subagents][..]
            )
        );
        assert_eq!(groups[2], ("data-and-stats", &[Section::Activity][..]));
        let total_nav_items: usize = groups.iter().map(|(_, s)| s.len()).sum();
        assert_eq!(total_nav_items, 6);
        assert!(groups
            .iter()
            .any(|(_, sections)| sections.contains(&Section::AgentCapabilities)));
    }

    #[test]
    fn settings_sections_round_trip_and_unknown_values_fall_back() {
        let sections = [
            Section::General,
            Section::Appearance,
            Section::Providers,
            Section::AgentCapabilities,
            Section::Subagents,
            Section::Skills,
            Section::Shortcuts,
            Section::Activity,
        ];
        for section in sections {
            assert_eq!(section_from_key(Some(section.key())), section);
        }
        assert_eq!(section_from_key(None), Section::General);
        assert_eq!(section_from_key(Some("removed-section")), Section::General);
        assert_eq!(
            section_from_key(Some("automations")),
            Section::AgentCapabilities
        );
    }

    #[test]
    fn local_usage_uses_live_tokens_and_does_not_double_count_finished_tools() {
        let mut active = Session::new("active", "Active");
        let mut finished = Message::assistant("run");
        finished.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: "call-1".into(),
            name: "bash".into(),
            arguments: serde_json::Value::Null,
        }]);
        active.messages.push(finished);
        active
            .messages
            .push(Message::tool_result("call-1", "bash", "ok", false));
        let mut pending = Message::assistant("pending");
        pending.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: "call-2".into(),
            name: "read".into(),
            arguments: serde_json::Value::Null,
        }]);
        active.messages.push(pending);

        let mut other = Session::new("other", "Other");
        other
            .messages
            .push(Message::tool_result("call-9", "bash", "done", false));

        let mut sessions = HashMap::new();
        sessions.insert(other.id.clone(), other);
        let mut stored = HashMap::new();
        stored.insert("active".to_string(), 10usize);
        stored.insert("other".to_string(), 5usize);

        let usage = local_usage(
            &sessions,
            &active,
            stored.iter().map(|(id, tokens)| (id.as_str(), *tokens)),
            40,
        );
        assert_eq!(usage.tokens, 45);
        assert_eq!(usage.sessions, 2);
        assert_eq!(usage.tool_calls, 3);
        assert_eq!(session_tool_calls(&active.messages), 2);

        let only_active = local_usage(&HashMap::new(), &active, std::iter::empty(), 0);
        assert_eq!(only_active.sessions, 1);
        assert_eq!(only_active.tokens, 0);
        assert_eq!(only_active.tool_calls, 2);
    }

    #[test]
    fn suggest_approval_prefix_extracts_safe_prefixes_and_blocks_destructive_cmds() {
        let make = |tool: &str, args: &str| cnx_runtime::AuditLogEntry {
            timestamp: 0,
            session_id: String::new(),
            workspace: String::new(),
            tool_name: tool.into(),
            args_summary: args.into(),
            decision: "allow".into(),
            sandbox_mode: "workspace-write".into(),
            model: "test".into(),
            duration_ms: 12,
            is_error: false,
        };
        assert_eq!(
            suggest_approval_prefix_from_audit(&make(
                "bash",
                r#"{"command":"cargo test -p cnx-app"}"#
            )),
            Some("cargo test".to_string())
        );
        assert_eq!(
            suggest_approval_prefix_from_audit(&make("shell", "git status && echo ok")),
            Some("git status".to_string())
        );
        assert_eq!(
            suggest_approval_prefix_from_audit(&make("bash", r#"{"command":"rm -rf /tmp/foo"}"#)),
            None
        );
        assert_eq!(
            suggest_approval_prefix_from_audit(&make("bash", r#"{"command":"git push --force"}"#)),
            None
        );
        assert_eq!(
            suggest_approval_prefix_from_audit(&make("read", "src/main.rs")),
            None
        );
    }

    #[test]
    fn settings_responsive_rail_clamps_down_to_480x600_and_clears_macos_traffic_lights() {
        assert!(settings_uses_stacked_top_rail(px(480.)));
        assert!(settings_uses_stacked_top_rail(px(559.)));
        assert!(!settings_uses_stacked_top_rail(px(560.)));
        assert!(settings_compact_rail_width(true) >= 78.0);
        assert_eq!(settings_compact_rail_width(false), 68.0);
    }
}
