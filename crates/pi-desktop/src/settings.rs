use super::*;
use crate::workbench::compact_token_count;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::base::{Switch as BaseSwitch, SwitchThumb, SwitchTrack};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::select::Select;
use gpui_kit::component::WindowExt;
use gpui_kit::prelude::FluentBuilder;
mod agentconfig;
mod buttons;
mod command_motion;
mod field_motion;
mod providers;
mod select_motion;
pub(super) use providers::{
    oauth_only_provider_labels, provider_display_name, ModelFilter, ProviderTab,
};
#[cfg(test)]
use buttons::nav_button as settings_nav_button;
use buttons::{
    api_key_visibility_button, back_button as settings_back_button,
    nav_content as settings_nav_content, secondary_button as settings_secondary_button,
    section_button as settings_section_button,
};
use buttons::save_button as settings_save_button;
use command_motion::{CommandKind, SettingsCommand};
use field_motion::SettingsField;
use select_motion::SettingsSelect;
pub(super) use select_motion::{settings_choices, SettingsChoices};

struct SettingsPowerShellCopyNotice;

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
        Language::Chinese => "内置 Codex 兼容引擎（默认 · 无需安装 Codex）".into(),
        Language::English => "Built-in Codex Engine (default · no Codex install needed)".into(),
    });
    #[cfg(feature = "pi-native")]
    labels.push(match language {
        Language::Chinese => "Pi 自由模式".into(),
        Language::English => "Pi native".into(),
    });
    labels
}

pub(super) fn engine_switch_available() -> bool {
    cfg!(all(feature = "codex-harness", feature = "pi-native"))
}

pub(super) fn engine_index(engine: pi_agent_core::EngineKind) -> usize {
    match engine {
        pi_agent_core::EngineKind::CodexCompatible => 0,
        pi_agent_core::EngineKind::PiNative => {
            usize::from(cfg!(all(feature = "codex-harness", feature = "pi-native")))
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

pub(super) fn auth_provider_index(provider: Option<pi_agent_core::auth::AuthProvider>) -> usize {
    match provider {
        None => 0,
        Some(pi_agent_core::auth::AuthProvider::ChatGpt) => 1,
        Some(pi_agent_core::auth::AuthProvider::DeepSeek) => 2,
        Some(pi_agent_core::auth::AuthProvider::Provider) => 3,
        Some(pi_agent_core::auth::AuthProvider::Pi) => 4,
        Some(pi_agent_core::auth::AuthProvider::Custom) => 5,
        Some(
            pi_agent_core::auth::AuthProvider::Anthropic
            | pi_agent_core::auth::AuthProvider::Gemini
            | pi_agent_core::auth::AuthProvider::AzureOpenAi
            | pi_agent_core::auth::AuthProvider::AwsBedrock,
        ) => 0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum Section {
    #[default]
    General,
    Appearance,
    Providers,
    AgentConfig,
    AgentCapabilities,
    Subagents,
    Skills,
    Shortcuts,
    Activity,
}

impl Section {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Providers => "providers",
            Self::AgentConfig => "agentconfig",
            Self::AgentCapabilities => "agent-capabilities",
            Self::Subagents => "subagents",
            Self::Skills => "skills",
            Self::Shortcuts => "shortcuts",
            Self::Activity => "activity",
        }
    }

    fn label(self, language: Language) -> &'static str {
        match (self, language) {
            (Self::General, Language::Chinese) => "常规",
            (Self::Appearance, Language::Chinese) => "外观",
            (Self::Providers, Language::Chinese) => "模型服务",
            (Self::AgentConfig, Language::Chinese) => "高级与同步",
            (Self::AgentCapabilities, Language::Chinese) => "扩展与规则",
            (Self::Subagents, Language::Chinese) => "子代理与指令",
            (Self::Skills, Language::Chinese) => "技能",
            (Self::Shortcuts, Language::Chinese) => "快捷键",
            (Self::Activity, Language::Chinese) => "用量",
            (Self::General, _) => "General",
            (Self::Appearance, _) => "Appearance",
            (Self::Providers, _) => "Model providers",
            (Self::AgentConfig, _) => "Advanced & Sync",
            (Self::AgentCapabilities, _) => "Extensions & Rules",
            (Self::Subagents, _) => "Subagents & Prompts",
            (Self::Skills, _) => "Skills",
            (Self::Shortcuts, _) => "Shortcuts",
            (Self::Activity, _) => "Usage",
        }
    }

    fn icon(self) -> Glyph {
        match self {
            Self::General => Glyph::Settings2,
            Self::Appearance => Glyph::Palette,
            Self::Providers => Glyph::Package,
            Self::AgentConfig => Glyph::FileKey,
            Self::AgentCapabilities => Glyph::Package,
            Self::Subagents => Glyph::Bot,
            Self::Skills => Glyph::WandSparkles,
            Self::Shortcuts => Glyph::Keyboard,
            Self::Activity => Glyph::ChartColumn,
        }
    }
}

/// Settings navigation grouped by user mental model.
pub(super) fn settings_nav_groups() -> [(&'static str, &'static [Section]); 3] {
    [
        (
            "basics",
            &[
                Section::General,
                Section::Appearance,
                Section::Providers,
                Section::Shortcuts,
            ],
        ),
        (
            "agent-capabilities",
            &[Section::AgentCapabilities, Section::Subagents],
        ),
        ("data-and-stats", &[Section::AgentConfig, Section::Activity]),
    ]
}

pub(super) fn section_from_key(key: Option<&str>) -> Section {
    match key {
        Some("appearance") => Section::Appearance,
        Some("providers") => Section::Providers,
        Some("agentconfig") => Section::AgentConfig,
        Some("agent-capabilities") => Section::AgentCapabilities,
        Some("subagents") => Section::Subagents,
        Some("skills") => Section::Skills,
        // Automations is a primary workbench surface in native desktop, not a settings tab.
        // Migrate older persisted selections to the capabilities landing page.
        Some("automations") => Section::AgentCapabilities,
        Some("shortcuts") => Section::Shortcuts,
        Some("activity") => Section::Activity,
        _ => Section::General,
    }
}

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
                .when(!stacked, |text| text.flex_1())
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
    Button::new(id)
        .ghost()
        .small()
        .h(px(28.))
        .px(px(10.))
        .rounded(px(7.))
        .border_1()
        .border_color(if active {
            primary
        } else {
            rgba(c.settings_border).into()
        })
        .bg(if active {
            rgba(c.selected)
        } else {
            rgba(0x00000000)
        })
        .child(
            div()
                .text_size(font_size)
                .font_medium()
                .text_color(rgb(c.text_primary))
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

impl PiDesktopApp {
    pub(super) fn settings_view(
        &self,
        window: &Window,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = window.viewport_size().width < px(1024.);
        let narrow = window.viewport_size().width < px(640.);
        let mut navigation = div()
            .v_flex()
            .w(px(if compact { 68. } else { 268. }))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(c.sidebar_bg))
            .child(div().h(px(48.)))
            .child(
                div()
                    .px(px(8.))
                    .pt(px(12.))
                    .pb(px(12.))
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
                            this.show_settings = false;
                            this.focus_composer(window, cx);
                            cx.notify();
                        })),
                        CommandKind::Back,
                        c,
                        self.preferences.reduced_motion,
                    )),
            );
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
            for section in sections {
                let section = *section;
                let item_index = index;
                index += 1;
                let label = section.label(self.language);
                let selected = self.settings_section == section;
                let id = format!("settings-section-{item_index}");
                let button = settings_section_button(
                    id.clone(),
                    label,
                    compact,
                    settings_nav_content(label, section.icon(), compact, self.ui_text(14.)),
                    selected,
                    c,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings_section = section;
                    this.preferences.settings_section = Some(section.key().into());
                    this.settings_error.clear();
                    this.settings_saved = false;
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
            nav_items = nav_items.child(group_view);
        }
        navigation = navigation.child(nav_items);
        if !compact {
            navigation = navigation.child(self.settings_footer(c));
        }
        let content_inset = if cfg!(target_os = "windows") { 6. } else { 4. };
        let content = match self.settings_section {
            Section::General => self.general_settings(c, cx),
            Section::Appearance => self.appearance_settings(c, cx),
            Section::Providers => self.provider_settings_v2(c, cx),
            Section::AgentConfig => self.advanced_and_sync_settings(c, cx),
            Section::Shortcuts => self.shortcut_settings(window, c, cx),
            Section::AgentCapabilities => self.agent_capabilities_settings(narrow, c, cx),
            Section::Subagents => self.subagents_settings(narrow, c, cx),
            Section::Skills => self.skills_settings(c, cx),
            Section::Activity => self.activity_settings(c, cx),
        };
        let root = settings_frame(self.ui_text(14.), c)
            .child(navigation)
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pr(px(content_inset))
                    .pb(px(content_inset))
                    .pt(px(content_inset))
                    .when(compact && cfg!(target_os = "macos"), |pane| {
                        pane.pt(px(64.))
                    })
                    .child(
                        div()
                            .v_flex()
                            .size_full()
                            .min_h_0()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(rgba(c.settings_border))
                            .bg(rgb(c.root_bg))
                            .child(div().h(px(48.)).flex_shrink_0())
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
                                            .px(px(if compact { 16. } else { 32. }))
                                            .pb(px(if compact { 32. } else { 40. }))
                                            .gap(px(28.))
                                            .child(settings_title(
                                                self.settings_section.label(self.language),
                                                compact,
                                                self.ui_text(14.),
                                            ))
                                            .child(content)
                                            .when(!self.settings_error.is_empty(), |view| {
                                                view.child(
                                                    div()
                                                        .text_color(rgb(c.workflow_error))
                                                        .child(self.settings_error.clone()),
                                                )
                                            }),
                                    ),
                            ),
                    ),
            );
        root.into_any_element()
    }

    fn toggle_settings_card(&mut self, id: &'static str, cx: &mut Context<Self>) {
        if !self.settings_expanded_cards.remove(id) {
            self.settings_expanded_cards.insert(id);
        }
        cx.notify();
    }

    fn general_settings(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let instructions =
            pi_agent_core::workspace_context::discover_instructions(&self.workspace_dir);
        let ignore_rules = pi_agent_core::workspace_context::load_ignore_rules(&self.workspace_dir);
        let context_summary = {
            let mut parts: Vec<String> = instructions.into_iter().map(|i| i.label).collect();
            if !ignore_rules.is_empty() {
                parts.push(".cnxignore".into());
            }
            if parts.is_empty() {
                self.tr(
                    "未检测到（可运行 /init 生成）",
                    "None (run /init to create)",
                )
                .to_string()
            } else {
                parts.join(", ")
            }
        };
        let general_card = card(c)
            .child(setting_row(
                self.tr("界面语言", "Interface language"),
                self.tr(
                    "选择应用 UI 的显示语言。",
                    "Choose the display language for the app UI.",
                ),
                SettingsSelect::new(
                    "settings-general-language",
                    settings_select(
                        Select::new(&self.settings_general_language),
                        self.ui_text(14.),
                        c,
                    )
                    .w_full()
                    .focus_ring(false)
                    .accessibility_label(self.tr("界面语言", "Interface language")),
                    c,
                    self.preferences.reduced_motion,
                )
                .w_full()
                .into_any_element(),
                // The reference default row retains its 192px column below sm.
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("系统桌面通知", "Desktop notifications"),
                self.tr(
                    "后台任务完成或等待工具审批时发送系统通知。",
                    "Send OS notifications when a task completes or requests approval.",
                ),
                SettingsSwitch::new(
                    "desktop-notifications",
                    self.preferences.desktop_notifications_enabled,
                    self.preferences.reduced_motion,
                    self.tr("系统桌面通知", "Desktop notifications").into(),
                    cx.listener(|this, checked: &bool, _, cx| {
                        this.preferences.desktop_notifications_enabled = *checked;
                        this.persist_active_session();
                        cx.notify();
                    }),
                )
                .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("原生联网搜索", "Built-in Web Search"),
                self.tr(
                    "在 OpenAI Responses 请求中启用内置网页搜索。",
                    "Attach built-in web search on supported Responses requests.",
                ),
                SettingsSwitch::new(
                    "web-search-enabled",
                    self.preferences.web_search_enabled,
                    self.preferences.reduced_motion,
                    self.tr("原生联网搜索", "Built-in Web Search").into(),
                    cx.listener(|this, checked: &bool, _, cx| {
                        this.preferences.web_search_enabled = *checked;
                        this.persist_active_session();
                        cx.notify();
                    }),
                )
                .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("上下文超 80% 自动压缩", "Auto-compact context at 80%"),
                self.tr(
                    "当上下文估计用量达到模型窗口 80% 时自动折叠旧轮次。",
                    "Automatically compact older turns when estimated context reaches 80%.",
                ),
                SettingsSwitch::new(
                    "auto-compact-enabled",
                    self.preferences.auto_compact_enabled,
                    self.preferences.reduced_motion,
                    self.tr("自动压缩上下文", "Auto-compact context").into(),
                    cx.listener(|this, checked: &bool, _, cx| {
                        this.preferences.auto_compact_enabled = *checked;
                        this.persist_active_session();
                        cx.notify();
                    }),
                )
                .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("工作区上下文", "Workspace context"),
                self.tr(
                    "自动发现根目录 AGENTS.md / CLAUDE.md 指令与 .cnxignore 搜索忽略规则。",
                    "Auto-discovers AGENTS.md / CLAUDE.md instructions and .cnxignore search rules.",
                ),
                div()
                    .text_size(self.ui_text(13.))
                    .text_color(rgba(c.foreground_subtle))
                    .truncate()
                    .child(context_summary)
                    .into_any_element(),
                false,
                c,
            ))
            .when(cfg!(target_os = "windows"), |view| {
                let installed_dir = {
                    let mut cache = self.install_info_cache.borrow_mut();
                    let now = std::time::Instant::now();
                    if let Some((ts, dir_opt)) = cache.as_ref() {
                        if now.duration_since(*ts) < std::time::Duration::from_secs(10) {
                            dir_opt.clone()
                        } else {
                            let placeholder = dir_opt.clone();
                            *cache = Some((now, placeholder.clone()));
                            drop(cache);
                            cx.spawn(async move |this, cx| {
                                let res = cx
                                    .background_executor()
                                    .spawn(async move {
                                        installer::InstallInfo::new()
                                            .ok()
                                            .filter(|info| info.executable_path.exists())
                                            .map(|info| info.install_dir)
                                    })
                                    .await;
                                let _ = this.update(cx, |this, cx| {
                                    let mut cache = this.install_info_cache.borrow_mut();
                                    let changed = cache
                                        .as_ref()
                                        .is_none_or(|(_, prev)| prev != &res);
                                    *cache = Some((std::time::Instant::now(), res));
                                    if changed {
                                        cx.notify();
                                    }
                                });
                            })
                            .detach();
                            placeholder
                        }
                    } else {
                        *cache = Some((now, None));
                        drop(cache);
                        cx.spawn(async move |this, cx| {
                            let res = cx
                                .background_executor()
                                .spawn(async move {
                                    installer::InstallInfo::new()
                                        .ok()
                                        .filter(|info| info.executable_path.exists())
                                        .map(|info| info.install_dir)
                                })
                                .await;
                            let _ = this.update(cx, |this, cx| {
                                let mut cache = this.install_info_cache.borrow_mut();
                                let changed = cache
                                    .as_ref()
                                    .is_none_or(|(_, prev)| prev != &res);
                                *cache = Some((std::time::Instant::now(), res));
                                if changed {
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                        None
                    }
                };
                let install_desc = match installed_dir {
                    Some(dir) => format!(
                        "{}: {}",
                        self.tr("已安装至", "Installed at"),
                        dir.display()
                    ),
                    None => self
                        .tr(
                            "当前以便携模式运行，可通过安装程序或下方按钮修复快捷方式与 PATH。",
                            "Running in portable mode. Repair shortcuts and PATH integration below.",
                        )
                        .to_string(),
                };
                view.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        self.tr("Windows 安装与系统集成", "Windows installation"),
                        install_desc,
                        SettingsCommand::new(
                            "install",
                            settings_secondary_button(
                                "install",
                                self.tr("安装或修复快捷方式", "Install or repair shortcuts"),
                                Glyph::Download,
                                self.ui_text(14.),
                            )
                            .on_click(cx.listener(|_this, _, _, cx| {
                                let task = cx
                                    .background_executor()
                                    .spawn(async move { installer::install(true) });
                                cx.spawn(async move |this, cx| {
                                    let result = task.await;
                                    let _ = this.update(cx, |this, cx| {
                                        match result {
                                            Ok(()) => {
                                                this.settings_error.clear();
                                                this.coreutils_status = installer::InstallInfo::new()
                                                    .ok()
                                                    .map(|info| {
                                                        installer::windows_tools::detect_coreutils_status(
                                                            &info.install_dir,
                                                        )
                                                    })
                                                    .unwrap_or(
                                                        installer::windows_tools::CoreutilsStatus::NotInstalled,
                                                    );
                                                this.status_message = this
                                                    .tr(
                                                        "Windows 安装与快捷方式已修复",
                                                        "Windows installation and shortcuts repaired",
                                                    )
                                                    .to_string();
                                            }
                                            Err(error) => {
                                                this.settings_error = error.to_string();
                                            }
                                        }
                                        cx.notify();
                                    });
                                })
                                .detach();
                            })),
                            CommandKind::Neutral,
                            c,
                            self.preferences.reduced_motion,
                        )
                        .into_any_element(),
                        false,
                        c,
                    ))
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        "Coreutils (microsoft/coreutils)",
                        self.coreutils_status.status_summary(self.language),
                        SettingsCommand::new(
                            "open-coreutils-repo",
                            settings_secondary_button(
                                "open-coreutils-repo",
                                self.tr("项目主页", "Repository"),
                                Glyph::ExternalLink,
                                self.ui_text(14.),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Err(err) = crate::execution::open_external_url(
                                    installer::windows_tools::COREUTILS_REPO_URL,
                                ) {
                                    this.settings_error = err.to_string();
                                    cx.notify();
                                }
                            })),
                            CommandKind::Neutral,
                            c,
                            self.preferences.reduced_motion,
                        )
                        .into_any_element(),
                        false,
                        c,
                    ))
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        "PowerShell",
                        self.powershell_info.status_summary(self.language),
                        div()
                            .h_flex()
                            .items_center()
                            .justify_end()
                            .gap(px(8.))
                            .when(self.powershell_info.needs_upgrade_notice(), |controls| {
                                let upgrade_cmd = self.powershell_info.upgrade_command();
                                controls.child(SettingsCommand::new(
                                    "settings-copy-pwsh-upgrade",
                                    settings_secondary_button(
                                        "settings-copy-pwsh-upgrade",
                                        self.tr("复制升级命令", "Copy upgrade cmd"),
                                        Glyph::Copy,
                                        self.ui_text(14.),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            upgrade_cmd.to_string(),
                                        ));
                                        window.push_notification(
                                            Notification::new()
                                                .id::<SettingsPowerShellCopyNotice>()
                                                .message(this.tr(
                                                    "已复制 PowerShell 升级命令",
                                                    "PowerShell upgrade command copied",
                                                )),
                                            cx,
                                        );
                                    })),
                                    CommandKind::Neutral,
                                    c,
                                    self.preferences.reduced_motion,
                                ))
                            })
                            .child(SettingsCommand::new(
                                "settings-open-pwsh-download",
                                settings_secondary_button(
                                    "settings-open-pwsh-download",
                                    if self.powershell_info.needs_upgrade_notice() {
                                        self.tr("升级 PowerShell 7", "Get PowerShell 7")
                                    } else {
                                        self.tr("下载页", "Releases")
                                    },
                                    Glyph::ExternalLink,
                                    self.ui_text(14.),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Err(err) = crate::execution::open_external_url(
                                        installer::windows_tools::PWSH_DOWNLOAD_URL,
                                    ) {
                                        this.settings_error = err.to_string();
                                        cx.notify();
                                    }
                                })),
                                CommandKind::Neutral,
                                c,
                                self.preferences.reduced_motion,
                            ))
                            .into_any_element(),
                        false,
                        c,
                    ))
            });
        let security_card = card(c)
            .child(setting_row(
                self.tr("OS 级执行沙箱", "OS Execution Sandbox"),
                self.tr(
                    "通过 macOS Seatbelt / Linux Bubblewrap 限制 shell 命令的文件写入边界。",
                    "Enforce OS-level write boundaries (macOS Seatbelt / Linux Bubblewrap) on shell commands.",
                ),
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(pi_agent_core::SandboxMode::ALL.into_iter().map(|mode| {
                        let lbl = if self.language == Language::Chinese {
                            mode.label_zh()
                        } else {
                            mode.label_en()
                        };
                        let active = self.preferences.sandbox_mode == mode;
                        Button::new(format!("settings-sandbox-{mode:?}"))
                            .ghost()
                            .small()
                            .selected(active)
                            .child(lbl)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_sandbox_mode(mode, cx);
                            }))
                    }))
                    .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("沙箱允许联网", "Sandbox network access"),
                self.tr(
                    "关闭后将在沙箱内禁用外网连接（只读/工作区可写模式生效）。",
                    "Disable outbound network access inside Read-Only / Workspace-Write sandboxes.",
                ),
                SettingsSwitch::new(
                    "sandbox-allow-network",
                    self.preferences.sandbox_allow_network,
                    self.preferences.reduced_motion,
                    self.tr("沙箱允许联网", "Sandbox network access").into(),
                    cx.listener(|this, checked: &bool, _, cx| {
                        this.set_sandbox_allow_network(*checked, cx);
                    }),
                )
                .into_any_element(),
                false,
                c,
            ))
            .when(self.preferences.sandbox_allow_network, |col| {
                col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        self.tr("沙箱出站域名白名单", "Sandbox domain allowlist"),
                        self.tr(
                            "留空允许全部联网；填写后通过本地代理拦截非白名单域名（如 github.com, *.npmjs.org）。",
                            "Leave empty to allow all domains, or enter comma-separated allowlist rules enforced via local filter proxy.",
                        ),
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .w(px(280.))
                            .child(div().flex_1().child(Input::new(&self.sandbox_domains_input)))
                            .child(
                                Button::new("apply-sandbox-domains")
                                    .ghost()
                                    .small()
                                    .child(self.tr("应用", "Apply"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.apply_sandbox_allowed_domains(cx);
                                    })),
                            )
                            .into_any_element(),
                        false,
                        c,
                    ))
            })
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("沙箱执行后端", "Sandbox Backend"),
                self.tr(
                    "选择本地 OS 隔离（Seatbelt/bwrap/Landlock）或零守护进程一次性容器（docker/podman run --rm）。",
                    "Choose local OS enforcement or daemonless ephemeral container isolation (docker/podman --rm).",
                ),
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(pi_agent_core::SandboxBackend::ALL.into_iter().map(|backend| {
                        let lbl = if self.language == Language::Chinese {
                            backend.label_zh()
                        } else {
                            backend.label_en()
                        };
                        let active = self.preferences.sandbox_backend == backend;
                        Button::new(format!("settings-sb-backend-{backend:?}"))
                            .ghost()
                            .small()
                            .selected(active)
                            .child(lbl)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_sandbox_backend(backend, cx);
                            }))
                    }))
                    .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child({
                let sb_cfg = self.effective_sandbox_config();
                let degraded = pi_agent_core::is_sandbox_degraded(sb_cfg.clone());
                let summary = pi_agent_core::sandbox_status_summary(
                    sb_cfg,
                    self.language == Language::Chinese,
                );
                setting_row(
                    self.tr("当前隔离后端状态", "Active Enforcement Backend"),
                    self.tr(
                        "展示当前操作系统实际生效的沙箱机制与降级检测状态。",
                        "Live OS-level sandbox enforcement and degradation status.",
                    ),
                    div()
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .bg(rgba(if degraded {
                            c.destructive_surface
                        } else {
                            c.card_user_bg
                        }))
                        .text_size(self.ui_text(12.))
                        .text_color(rgb(if degraded {
                            c.workflow_error
                        } else {
                            c.accent_green
                        }))
                        .child(summary)
                        .into_any_element(),
                    false,
                    c,
                )
            });
        let overrides_card = card(c)
            .child(
                div()
                    .px_4()
                    .py_3()
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(self.ui_text(14.))
                            .font_semibold()
                            .text_color(rgb(c.text_primary))
                            .child(format!(
                                "{} · {}",
                                self.tr("当前项目覆写", "Project Overrides"),
                                self.workspace_name()
                            )),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr(
                                "仅对当前仓库生效；选「继承全局」将回退到默认设置。",
                                "Scoped only to this workspace repository; choose Inherit to use global defaults.",
                            )),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("项目默认思考深度", "Project reasoning effort"),
                self.tr("覆写当前项目的 Reasoning Effort。", "Override reasoning effort for this project."),
                {
                    let app = cx.entity().downgrade();
                    let is_zh = self.language == Language::Chinese;
                    let current = self.project_overrides.reasoning_effort;
                    let lbl = match current {
                        None => self.tr("继承全局", "Inherit").to_string(),
                        Some(e) => if is_zh { e.label_zh() } else { e.label_en() }.to_string(),
                    };
                    Button::new("proj-override-effort")
                        .ghost()
                        .small()
                        .child(lbl)
                        .dropdown_menu(move |mut menu, _, _| {
                            let app_inherit = app.clone();
                            menu = menu.item(
                                PopupMenuItem::new(if is_zh { "继承全局" } else { "Inherit" })
                                    .checked(current.is_none())
                                    .on_click(move |_, _, cx| {
                                        let _ = app_inherit.update(cx, |this, cx| {
                                            this.project_overrides.reasoning_effort = None;
                                            this.persist_active_session();
                                            cx.notify();
                                        });
                                    }),
                            );
                            for effort in pi_agent_core::ReasoningEffort::ALL {
                                let app = app.clone();
                                let elbl = if is_zh { effort.label_zh() } else { effort.label_en() };
                                menu = menu.item(
                                    PopupMenuItem::new(elbl)
                                        .checked(current == Some(effort))
                                        .on_click(move |_, _, cx| {
                                            let _ = app.update(cx, |this, cx| {
                                                this.project_overrides.reasoning_effort = Some(effort);
                                                this.persist_active_session();
                                                cx.notify();
                                            });
                                        }),
                                );
                            }
                            menu
                        })
                        .into_any_element()
                },
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("项目默认沙箱模式", "Project sandbox mode"),
                self.tr("覆写当前项目的 OS 沙箱级别。", "Override sandbox mode for this project."),
                {
                    let app = cx.entity().downgrade();
                    let is_zh = self.language == Language::Chinese;
                    let current = self.project_overrides.sandbox_mode;
                    let lbl = match current {
                        None => self.tr("继承全局", "Inherit").to_string(),
                        Some(m) => if is_zh { m.label_zh() } else { m.label_en() }.to_string(),
                    };
                    Button::new("proj-override-sandbox")
                        .ghost()
                        .small()
                        .child(lbl)
                        .dropdown_menu(move |mut menu, _, _| {
                            let app_inherit = app.clone();
                            menu = menu.item(
                                PopupMenuItem::new(if is_zh { "继承全局" } else { "Inherit" })
                                    .checked(current.is_none())
                                    .on_click(move |_, _, cx| {
                                        let _ = app_inherit.update(cx, |this, cx| {
                                            this.project_overrides.sandbox_mode = None;
                                            this.persist_active_session();
                                            cx.notify();
                                        });
                                    }),
                            );
                            for mode in pi_agent_core::SandboxMode::ALL {
                                let app = app.clone();
                                let mlbl = if is_zh { mode.label_zh() } else { mode.label_en() };
                                menu = menu.item(
                                    PopupMenuItem::new(mlbl)
                                        .checked(current == Some(mode))
                                        .on_click(move |_, _, cx| {
                                            let _ = app.update(cx, |this, cx| {
                                                this.project_overrides.sandbox_mode = Some(mode);
                                                this.persist_active_session();
                                                cx.notify();
                                            });
                                        }),
                                );
                            }
                            menu
                        })
                        .into_any_element()
                },
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("项目专属模型", "Project pinned model"),
                self.tr("覆写当前项目的默认模型 Key/ID。", "Override model key/ID for this project."),
                {
                    let app = cx.entity().downgrade();
                    let is_zh = self.language == Language::Chinese;
                    let current = self.project_overrides.model.clone();
                    let enabled = self.provider_registry.enabled_models();
                    let models: Vec<(String, String)> = enabled
                        .into_iter()
                        .map(|m| (m.key.clone(), m.display_name.clone()))
                        .collect();
                    let lbl = current
                        .clone()
                        .unwrap_or_else(|| self.tr("继承全局", "Inherit").to_string());
                    Button::new("proj-override-model")
                        .ghost()
                        .small()
                        .child(lbl)
                        .dropdown_menu(move |mut menu, _, _| {
                            let app_inherit = app.clone();
                            menu = menu.item(
                                PopupMenuItem::new(if is_zh { "继承全局" } else { "Inherit" })
                                    .checked(current.is_none())
                                    .on_click(move |_, _, cx| {
                                        let _ = app_inherit.update(cx, |this, cx| {
                                            this.project_overrides.model = None;
                                            this.persist_active_session();
                                            cx.notify();
                                        });
                                    }),
                            );
                            for (key, display) in &models {
                                let k = key.clone();
                                let app = app.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(display.clone())
                                        .checked(current.as_deref() == Some(k.as_str()))
                                        .on_click(move |_, _, cx| {
                                            let k = k.clone();
                                            let _ = app.update(cx, |this, cx| {
                                                this.project_overrides.model = Some(k);
                                                this.persist_active_session();
                                                cx.notify();
                                            });
                                        }),
                                );
                            }
                            menu
                        })
                        .into_any_element()
                },
                false,
                c,
            ));
        div()
            .v_flex()
            .gap(px(16.))
            .child(general_card)
            .child(security_card)
            .child(self.permissions_settings_card(c, cx))
            .child(overrides_card)
            .into_any_element()
    }

    fn advanced_and_sync_settings(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let font_size = self.ui_text(14.);
        let small_size = self.ui_text(12.);
        let is_zh = self.language == Language::Chinese;

        let proxy_active = !self.preferences.proxy.is_empty();
        let sync_active = self.preferences.gist_sync.enabled;
        let bundle_count = self.agentconfig_configurations.len();
        let sync_expanded = self.agentconfig_pending_preview.is_some()
            || self.settings_expanded_cards.contains("advanced-sync");
        let remote_active = self.preferences.direct_remote.enabled
            || self
                .preferences
                .installed_plugins
                .iter()
                .any(|p| p.id == pi_agent_core::REMOTE_SANDBOX_PLUGIN_ID && p.enabled);
        let docs_pins_count =
            self.cached_docs.len() + self.project_overrides.pinned_files.len();
        let tts_active = self.preferences.tts_on_completion;
        let has_update = self.update_info.as_ref().is_some_and(|i| i.has_update);
        let current_ver = env!("CARGO_PKG_VERSION");

        div()
            .v_flex()
            .gap(px(12.))
            .child(
                div()
                    .text_size(small_size)
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr(
                        "低频系统配置、云端同步与远程环境已折叠收纳，点击任意卡片展开修改。",
                        "Infrequent network, sync, remote, and system tools are collapsed below. Click any card to configure.",
                    )),
            )
            .child(collapsible_card(
                "advanced-proxy",
                self.tr("网络与 GitHub 代理", "Network & GitHub Proxy"),
                self.tr(
                    "HTTP/HTTPS/SOCKS5 代理、GitHub 克隆加速与 API 反代。",
                    "HTTP/SOCKS5 proxy, gh-proxy clone mirror & GitHub API proxy.",
                ),
                Some((
                    if proxy_active {
                        self.tr("已生效", "Active").into()
                    } else {
                        self.tr("未配置", "Off").into()
                    },
                    proxy_active,
                )),
                self.settings_expanded_cards.contains("advanced-proxy"),
                cx.listener(|this, _, _, cx| this.toggle_settings_card("advanced-proxy", cx)),
                || self.proxy_settings_card(c, cx),
                font_size,
                small_size,
                c,
            ))
            .child(collapsible_card(
                "advanced-sync",
                self.tr("配置包与云同步", "Config Bundles & Cloud Sync"),
                self.tr(
                    "GitHub Gist 跨设备加密同步，以及配置包导入、分享与备份。",
                    "Encrypted GitHub Gist session sync, plus config bundle import, sharing & backup.",
                ),
                Some((
                    if sync_active {
                        self.tr("Gist 同步已开", "Gist Sync On").into()
                    } else if bundle_count > 0 {
                        if is_zh {
                            format!("{bundle_count} 个配置源").into()
                        } else {
                            format!("{bundle_count} bundles").into()
                        }
                    } else {
                        self.tr("未启用", "Off").into()
                    },
                    sync_active || bundle_count > 0,
                )),
                sync_expanded,
                cx.listener(|this, _, _, cx| this.toggle_settings_card("advanced-sync", cx)),
                || {
                    div()
                        .v_flex()
                        .gap(px(16.))
                        .child(self.gist_sync_settings_card(c, cx))
                        .child(self.agentconfig_settings(c, cx))
                        .into_any_element()
                },
                font_size,
                small_size,
                c,
            ))
            .child(collapsible_card(
                "advanced-remote",
                self.tr("远程执行环境 (SSH / 容器沙箱)", "Remote Execution (SSH / Docker / Sandbox)"),
                self.tr(
                    "SSH / DevContainer 轻量化直连，以及自托管远程容器沙箱扩展。",
                    "Direct SSH / docker exec bridge and optional self-hosted remote sandbox plugin.",
                ),
                Some((
                    if remote_active {
                        self.tr("已启用", "Active").into()
                    } else {
                        self.tr("本地模式", "Local").into()
                    },
                    remote_active,
                )),
                self.settings_expanded_cards.contains("advanced-remote"),
                cx.listener(|this, _, _, cx| this.toggle_settings_card("advanced-remote", cx)),
                || {
                    div()
                        .v_flex()
                        .gap(px(16.))
                        .child(self.direct_remote_bridge_card(c, cx))
                        .child(self.optional_plugins_and_remote_sandbox_card(c, cx))
                        .into_any_element()
                },
                font_size,
                small_size,
                c,
            ))
            .child(collapsible_card(
                "advanced-browser-docs",
                self.tr("浏览器会话桥接与文档缓存", "Browser Bridge & Local Docs"),
                self.tr(
                    "Chrome CDP 已登录状态复用、@docs 技术文档抓取与工作区固定文件。",
                    "Chrome CDP session bridge, local @docs cache & pinned workspace context files.",
                ),
                (docs_pins_count > 0).then(|| {
                    (
                        if is_zh {
                            format!("{docs_pins_count} 项已缓存")
                        } else {
                            format!("{docs_pins_count} items")
                        }
                        .into(),
                        true,
                    )
                }),
                self.settings_expanded_cards.contains("advanced-browser-docs"),
                cx.listener(|this, _, _, cx| this.toggle_settings_card("advanced-browser-docs", cx)),
                || {
                    div()
                        .v_flex()
                        .gap(px(16.))
                        .child(self.chrome_cdp_bridge_card(c, cx))
                        .child(self.doc_cache_and_pins_card(c, cx))
                        .into_any_element()
                },
                font_size,
                small_size,
                c,
            ))
            .child(collapsible_card(
                "advanced-voice",
                self.tr("语音输入与完成播报", "Voice Input & TTS"),
                self.tr(
                    "本地 Whisper 离线语音识别模型与任务完成语音播报。",
                    "Local Whisper GGML speech-to-text models and OS completion TTS.",
                ),
                Some((
                    if tts_active {
                        self.tr("播报已开", "TTS On").into()
                    } else {
                        self.tr("按需使用", "Manual").into()
                    },
                    tts_active,
                )),
                self.settings_expanded_cards.contains("advanced-voice"),
                cx.listener(|this, _, _, cx| this.toggle_settings_card("advanced-voice", cx)),
                || self.voice_and_tts_card(c, cx),
                font_size,
                small_size,
                c,
            ))
            .child(collapsible_card(
                "advanced-system",
                self.tr("多仓库协同、更新与运行引擎", "Multi-Root, App Updates & Engine"),
                self.tr(
                    "关联多个 Git 仓库、检查新版本以及切换底层运行时引擎。",
                    "Link multiple Git repositories, check app updates & switch agent engine.",
                ),
                Some((
                    if has_update {
                        self.tr("有新版本", "Update available").into()
                    } else {
                        format!("v{current_ver}").into()
                    },
                    has_update,
                )),
                self.settings_expanded_cards.contains("advanced-system"),
                cx.listener(|this, _, _, cx| this.toggle_settings_card("advanced-system", cx)),
                || {
                    div()
                        .v_flex()
                        .gap(px(16.))
                        .when(engine_switch_available(), |col| {
                            col.child(card(c).child(setting_row(
                                self.tr("运行引擎", "Agent engine"),
                                self.tr(
                                    "内置纯 Rust Codex 兼容引擎（无需安装 Codex Desktop 或 Codex CLI）；Pi 自由模式提供更开放的工具和策略。",
                                    "Built-in pure Rust Codex-compatible engine (no Codex Desktop or CLI required); Pi mode exposes a more open runtime.",
                                ),
                                SettingsSelect::new(
                                    "settings-engine",
                                    settings_select(
                                        Select::new(&self.settings_engine),
                                        self.ui_text(14.),
                                        c,
                                    )
                                    .w_full()
                                    .focus_ring(false)
                                    .accessibility_label(self.tr("运行引擎", "Agent engine")),
                                    c,
                                    self.preferences.reduced_motion,
                                )
                                .w_full()
                                .into_any_element(),
                                false,
                                c,
                            )))
                        })
                        .child(self.app_updates_card(c, cx))
                        .child(self.multi_root_workspaces_card(c, cx))
                        .into_any_element()
                },
                font_size,
                small_size,
                c,
            ))
            .into_any_element()
    }

    fn multi_root_workspaces_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.multi_root_busy;
        let extra = self.project_overrides.additional_workspaces.clone();
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "多仓库协同工作区 (Multi-Root)",
                                        "Coordinated Multi-Root Workspaces",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "为当前工作区关联多个本地 Git 仓库，自动注入分支状态至 Agent 上下文并支持右侧一键批量提交。",
                                        "Link extra local Git repositories to inject branch/dirty status into Agent context and batch-commit.",
                                    )),
                            ),
                    )
                    .child(
                        Button::new("mr-settings-refresh")
                            .secondary()
                            .small()
                            .disabled(busy)
                            .child(self.tr("刷新状态", "Refresh"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_multi_root_statuses(cx);
                            })),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .gap(px(8.))
                            .child(div().flex_1().child(Input::new(&self.extra_repo_input)))
                            .child(
                                Button::new("mr-add-btn")
                                    .primary()
                                    .small()
                                    .child(self.tr("添加关联仓库", "Link Repo"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.add_additional_workspace_from_input(window, cx);
                                    })),
                            ),
                    )
                    .children(extra.into_iter().map(|path| {
                        let status = self
                            .multi_root_statuses
                            .iter()
                            .find(|s| s.root.to_string_lossy() == path.as_str());
                        let subtitle = match status {
                            Some(st) => format!(
                                "{} · [{}] · {} changed",
                                st.name,
                                st.branch,
                                st.changed_files.len()
                            ),
                            None => path.clone(),
                        };
                        let rm_path = path.clone();
                        div()
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgba(c.settings_border))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .v_flex()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(c.text_primary))
                                            .truncate()
                                            .child(subtitle),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .truncate()
                                            .child(path),
                                    ),
                            )
                            .child(
                                Button::new(format!("mr-rm-{rm_path}"))
                                    .ghost()
                                    .small()
                                    .child(self.tr("移除", "Remove"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_additional_workspace(&rm_path, cx);
                                    })),
                            )
                    }))
                    .when(!self.multi_root_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.multi_root_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn app_updates_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let current_ver = env!("CARGO_PKG_VERSION");
        let checking = self.update_checking;
        let downloading = self.update_downloading;
        let auto_check = self.preferences.auto_check_updates;
        let has_update = self.update_info.as_ref().is_some_and(|i| i.has_update);
        let release_url = self
            .update_info
            .as_ref()
            .map(|i| i.release_url.clone())
            .unwrap_or_default();
        let asset_name = self
            .update_info
            .as_ref()
            .and_then(|i| i.matched_asset.as_ref().map(|a| a.name.clone()));

        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(format!(
                                        "{} (v{current_ver})",
                                        self.tr("应用更新 (GitHub Releases)", "App Updates (GitHub Releases)")
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "通过 GitHub Releases API 检查新版本并自动匹配当前平台安装包（经由代理/gh-proxy 加速下载 + SHA-256 校验）。",
                                        "Check GitHub Releases API and download platform installer via Proxy/gh-proxy with SHA-256 check.",
                                    )),
                            ),
                    )
                    .child(
                        SettingsSwitch::new(
                            "update-auto-toggle",
                            auto_check,
                            self.preferences.reduced_motion,
                            self.tr("自动检查更新", "Auto check updates").into(),
                            cx.listener(|this, _, _, cx| {
                                this.toggle_auto_check_updates(cx);
                            }),
                        ),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("update-repo-toggle")
                                    .ghost()
                                    .small()
                                    .child(if self.update_repo_editor_open {
                                        self.tr("收起发布仓库 ▾", "Hide Custom Repo ▾")
                                    } else {
                                        self.tr("自定义发布仓库 ▸", "Custom Repo ▸")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.update_repo_editor_open = !this.update_repo_editor_open;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("update-check-btn")
                                    .primary()
                                    .small()
                                    .disabled(checking)
                                    .child(self.tr("立即检查更新", "Check Updates"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.check_for_updates_now(cx);
                                    })),
                            ),
                    )
                    .when(self.update_repo_editor_open, |col| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(8.))
                                .items_end()
                                .child(
                                    div().flex_1().child(labeled_input(
                                        self.tr("GitHub 发布仓库 (owner/repo)", "GitHub Release Repo (owner/repo)"),
                                        &self.update_repo_input,
                                        self.ui_text(14.),
                                        self.ui_text(12.),
                                        c,
                                        self.preferences.reduced_motion,
                                    )),
                                )
                                .child(
                                    Button::new("update-save-repo-btn")
                                        .secondary()
                                        .small()
                                        .h(px(32.))
                                        .child(self.tr("保存仓库", "Save Repo"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_update_repo(cx);
                                        })),
                                ),
                        )
                    })
                    .when(has_update, |col| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(8.))
                                .items_center()
                                .child(
                                    Button::new("update-download-btn")
                                        .primary()
                                        .small()
                                        .disabled(downloading)
                                        .child(match &asset_name {
                                            Some(name) => format!(
                                                "{} ({name})",
                                                self.tr("下载安装包", "Download")
                                            ),
                                            None => self.tr("前往发布页", "Open Release").into(),
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.download_available_update(cx);
                                        })),
                                )
                                .when(!release_url.is_empty(), |r| {
                                    let url_open = release_url.clone();
                                    r.child(
                                        Button::new("update-open-url")
                                            .ghost()
                                            .small()
                                            .child(self.tr("查看 Release Notes", "Release Notes"))
                                            .on_click(move |_, _, _| {
                                                let _ = crate::execution::open_external_url(&url_open);
                                            }),
                                    )
                                }),
                        )
                    })
                    .when_some(self.update_downloaded_path.clone(), |col, _| {
                        col.child(
                            Button::new("update-open-installer")
                                .secondary()
                                .small()
                                .child(self.tr("打开已下载安装包", "Open Downloaded Installer"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_downloaded_update(cx);
                                })),
                        )
                    })
                    .when(!self.update_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.update_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn proxy_settings_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let configured = !self.preferences.proxy.is_empty();
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr("网络与 GitHub 代理", "Network & GitHub Proxy")),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "统一注入 gh CLI、技能/插件 GitHub 克隆、API 反代与 Gist 同步连接。",
                                        "Applies HTTP/SOCKS5, gh-proxy clone mirror & GitHub API proxy to CLI, downloads & Gist sync.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(6.))
                            .when(configured, |r| {
                                r.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(6.))
                                        .bg(rgba(c.card_user_bg))
                                        .text_size(px(11.))
                                        .text_color(rgb(c.accent_green))
                                        .child(self.tr("已生效", "Active")),
                                )
                            })
                            .child(
                                Button::new("proxy-clear-btn")
                                    .ghost()
                                    .small()
                                    .child(self.tr("清空", "Clear"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.clear_proxy_settings(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .gap(px(8.))
                            .child(div().flex_1().child(labeled_input(
                                "HTTP Proxy",
                                &self.proxy_http_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(div().flex_1().child(labeled_input(
                                "HTTPS Proxy",
                                &self.proxy_https_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            ))),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(8.))
                            .child(div().flex_1().child(labeled_input(
                                "ALL / SOCKS5 Proxy",
                                &self.proxy_all_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(div().flex_1().child(labeled_input(
                                self.tr("GitHub 克隆加速", "GitHub Clone Mirror"),
                                &self.proxy_gh_clone_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            ))),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(8.))
                            .items_end()
                            .child(div().flex_1().child(labeled_input(
                                self.tr("GitHub API 反代", "GitHub API Proxy"),
                                &self.proxy_gh_api_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(
                                Button::new("proxy-save-btn")
                                    .primary()
                                    .small()
                                    .h(px(32.))
                                    .child(self.tr("保存代理配置", "Save Proxy"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_proxy_settings(cx);
                                    })),
                            ),
                    )
                    .when(!self.proxy_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.proxy_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn gist_sync_settings_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let enabled = self.preferences.gist_sync.enabled;
        let auto_sync = self.preferences.gist_sync.auto_sync;
        let busy = self.gist_sync_busy;
        let last_sync = self
            .preferences
            .gist_sync
            .last_synced_at
            .map(|ts| format!("Last sync: {ts}"))
            .unwrap_or_default();
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "GitHub Gist 跨设备加密同步",
                                        "Private GitHub Gist Session Sync",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "使用 PBKDF2 + AES-256-GCM 端到端加密后同步至自有私有 Gist（口令不上传 GitHub）。",
                                        "End-to-end encrypted (PBKDF2 + AES-256-GCM) session sync to your private GitHub Gist.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr("自动", "Auto")),
                                    )
                                    .child(SettingsSwitch::new(
                                        "gist-auto-toggle",
                                        auto_sync,
                                        self.preferences.reduced_motion,
                                        self.tr("自动轮询同步", "Auto Gist sync").into(),
                                        cx.listener(|this, _, _, cx| {
                                            this.toggle_gist_auto_sync(cx);
                                        }),
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr("启用", "Enable")),
                                    )
                                    .child(SettingsSwitch::new(
                                        "gist-enable-toggle",
                                        enabled,
                                        self.preferences.reduced_motion,
                                        self.tr("启用 Gist 同步", "Enable Gist sync").into(),
                                        cx.listener(|this, _, _, cx| {
                                            this.toggle_gist_sync_enabled(cx);
                                        }),
                                    )),
                            ),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .gap(px(8.))
                            .child(div().flex_1().child(labeled_input(
                                "Gist ID",
                                &self.gist_id_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(div().flex_1().child(labeled_input(
                                self.tr("加密口令", "Encryption Passphrase"),
                                &self.gist_passphrase_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            ))),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(8.))
                            .items_end()
                            .child(div().flex_1().child(labeled_input(
                                "GitHub Token",
                                &self.gist_token_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(
                                Button::new("gist-save-btn")
                                    .secondary()
                                    .small()
                                    .h(px(32.))
                                    .child(self.tr("保存配置", "Save"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_gist_sync_settings(cx);
                                    })),
                            )
                            .child(
                                Button::new("gist-push-btn")
                                    .primary()
                                    .small()
                                    .h(px(32.))
                                    .disabled(busy)
                                    .child(self.tr("立即上传", "Push Now"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gist_sync_push_now(cx);
                                    })),
                            )
                            .child(
                                Button::new("gist-pull-btn")
                                    .secondary()
                                    .small()
                                    .h(px(32.))
                                    .disabled(busy)
                                    .child(self.tr("立即拉取", "Pull Now"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gist_sync_pull_now(cx);
                                    })),
                            ),
                    )
                    .when(!self.gist_sync_status.is_empty() || !last_sync.is_empty(), |col| {
                        let status_line = if !self.gist_sync_status.is_empty() {
                            self.gist_sync_status.clone()
                        } else {
                            last_sync
                        };
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(status_line),
                        )
                    }),
            )
            .into_any_element()
    }

    fn settings_footer(&self, c: &ThemeColors) -> AnyElement {
        let current_ver = env!("CARGO_PKG_VERSION");
        div()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgba(c.settings_border))
            .px(px(16.))
            .py(px(12.))
            .h_flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(self.ui_text(12.))
                    .text_color(rgba(c.foreground_subtle))
                    .child(format!("Codex Native v{current_ver}")),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(c.accent_green))
                    .child(self.tr("自动保存", "Auto-save")),
            )
            .into_any_element()
    }

    fn codex_import_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let font_size = self.ui_text(14.);
        let small_text = self.ui_text(12.);
        let busy = self.codex_import_scanning || self.codex_import_running || self.is_executing;
        let selected_count = self.codex_import_selected_projects.len();
        let primary = cx.theme().primary;

        let toggle_chip = |id: &'static str, active: bool, label: &'static str| {
            Button::new(id)
                .ghost()
                .small()
                .h(px(26.))
                .px(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(if active {
                    primary
                } else {
                    rgba(c.settings_border).into()
                })
                .bg(if active {
                    rgba(c.selected)
                } else {
                    rgba(0x00000000)
                })
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(small_text)
                        .text_color(rgb(c.text_primary))
                        .when(active, |row| {
                            row.child(Icon::new(Glyph::Check).size(px(12.)).flex_shrink_0())
                        })
                        .child(label),
                )
        };

        let mut panel = card(c)
            .p(px(16.))
            .gap(px(12.))
            .child(
                div()
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(font_size)
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(self.tr(
                                "从本机 Codex 导入项目与会话",
                                "Import projects & sessions from local Codex",
                            )),
                    )
                    .child(
                        settings_caption(
                            self.tr(
                                "导入采用本地托管拷贝，写入 Codex Native 自有目录；导入完成后可直接卸载 Codex Desktop 并清理 ~/.codex/ 而不丢数据。",
                                "Imports are copied into Codex Native's self-managed local storage; after migration you can safely uninstall Codex Desktop and delete ~/.codex/ without losing data.",
                            ),
                            font_size,
                            c,
                        )
                        .line_height(relative(1.5)),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        settings_secondary_button(
                            "codex-scan-default",
                            if self.codex_import_scanning {
                                self.tr("扫描中...", "Scanning...")
                            } else {
                                self.tr("扫描 ~/.codex", "Scan ~/.codex")
                            },
                            Glyph::RefreshCw,
                            font_size,
                        )
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.scan_codex_home(None, window, cx);
                        })),
                    )
                    .child(
                        settings_secondary_button(
                            "codex-pick-dir",
                            self.tr("选择目录...", "Choose folder..."),
                            Glyph::Folder,
                            font_size,
                        )
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.pick_codex_home_dir(window, cx);
                        })),
                    ),
            );

        if let Some(ref discovery) = self.codex_import_discovery {
            let include_archived = self.codex_import_include_archived;
            let mut list = div()
                .id("codex-import-project-list")
                .v_flex()
                .w_full()
                .max_h(px(260.))
                .overflow_y_scroll()
                .gap(px(4.))
                .p(px(4.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgba(c.settings_border));

            if discovery.projects.is_empty() {
                list = list.child(
                    div()
                        .px(px(8.))
                        .py(px(10.))
                        .text_size(small_text)
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.tr(
                            "未发现任何 Codex 项目。",
                            "No Codex projects found in this directory.",
                        )),
                );
            } else {
                for (idx, project) in discovery.projects.iter().enumerate() {
                    let is_selected = self
                        .codex_import_selected_projects
                        .contains(&project.root_path);
                    let root_path = project.root_path.clone();
                    let count_label = if include_archived && project.archived_session_count > 0 {
                        match self.language {
                            Language::Chinese => format!(
                                "{} 活跃 · {} 归档",
                                project.active_session_count, project.archived_session_count
                            ),
                            Language::English => format!(
                                "{} active · {} archived",
                                project.active_session_count, project.archived_session_count
                            ),
                        }
                    } else {
                        match self.language {
                            Language::Chinese => format!("{} 条会话", project.active_session_count),
                            Language::English => {
                                format!("{} sessions", project.active_session_count)
                            }
                        }
                    };
                    let relocated_to = self.codex_import_relocations.get(&project.root_path).cloned();
                    let relocate_root = project.root_path.clone();
                    let status_badge = if let Some(ref target) = relocated_to {
                        Some((
                            match self.language {
                                Language::Chinese => format!("已重定位 → {}", target.display()),
                                Language::English => format!("Relocated → {}", target.display()),
                            },
                            rgb(c.accent_green),
                        ))
                    } else if !project.exists_on_disk {
                        Some((
                            self.tr("离线归档", "Offline archive").to_string(),
                            rgba(c.foreground_subtle),
                        ))
                    } else {
                        None
                    };

                    list = list.child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Button::new(("codex-proj", idx))
                                    .ghost()
                                    .flex_1()
                                    .min_w_0()
                                    .h_auto()
                                    .px(px(8.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_codex_import_project(root_path.clone(), cx);
                                    }))
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .gap(px(10.))
                                            .child(
                                                div()
                                                    .size(px(16.))
                                                    .flex_shrink_0()
                                                    .rounded(px(4.))
                                                    .border_1()
                                                    .border_color(if is_selected {
                                                        primary
                                                    } else {
                                                        rgba(c.settings_border).into()
                                                    })
                                                    .bg(if is_selected {
                                                        primary
                                                    } else {
                                                        rgba(0x00000000).into()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .when(is_selected, |box_el| {
                                                        box_el.child(
                                                            Icon::new(Glyph::Check)
                                                                .size(px(12.))
                                                                .text_color(rgb(0xffffff)),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(2.))
                                                    .child(
                                                        div()
                                                            .text_size(font_size)
                                                            .text_color(rgb(c.text_primary))
                                                            .truncate()
                                                            .child(project.name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(small_text)
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .truncate()
                                                            .child(project.root_path.display().to_string()),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .when_some(status_badge, |row, (tag, color)| {
                                                        row.child(
                                                            div()
                                                                .max_w(px(180.))
                                                                .truncate()
                                                                .text_size(small_text)
                                                                .text_color(color)
                                                                .child(tag),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .text_size(small_text)
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(count_label),
                                                    ),
                                            ),
                                    ),
                            )
                            .when(!project.exists_on_disk, |row| {
                                row.child(
                                    settings_secondary_button(
                                        ("codex-proj-relocate", idx),
                                        self.tr("重新定位", "Relocate"),
                                        Glyph::Folder,
                                        small_text,
                                    )
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.relocate_codex_import_project(
                                            relocate_root.clone(),
                                            window,
                                            cx,
                                        );
                                    })),
                                )
                            }),
                    );
                }
            }

            let import_label = if self.codex_import_running {
                self.tr("正在导入...", "Importing...")
            } else {
                self.tr("导入所选项目", "Import selected")
            };

            panel = panel
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    toggle_chip(
                                        "codex-toggle-archived",
                                        self.codex_import_include_archived,
                                        self.tr("包含已归档会话", "Include archived"),
                                    )
                                    .disabled(busy)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.codex_import_include_archived =
                                                !this.codex_import_include_archived;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    toggle_chip(
                                        "codex-toggle-update",
                                        self.codex_import_update_existing,
                                        self.tr("更新较新会话", "Update newer"),
                                    )
                                    .disabled(busy)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.codex_import_update_existing =
                                                !this.codex_import_update_existing;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    toggle_chip(
                                        "codex-toggle-exec",
                                        self.codex_import_include_exec,
                                        self.tr("包含 codex exec 记录", "Include codex exec"),
                                    )
                                    .disabled(busy)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.codex_import_include_exec =
                                                !this.codex_import_include_exec;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    toggle_chip(
                                        "codex-toggle-full-migration",
                                        self.codex_import_full_migration,
                                        self.tr(
                                            "完整独立迁移（插件/Rules/记忆/Skills/Prompts/环境）",
                                            "Full standalone migration (Plugins/Rules/Memories/Skills/Prompts/Env)",
                                        ),
                                    )
                                    .disabled(busy)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.codex_import_full_migration =
                                                !this.codex_import_full_migration;
                                            cx.notify();
                                        },
                                    )),
                                ),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    settings_secondary_button(
                                        "codex-select-all",
                                        self.tr("全选", "Select all"),
                                        Glyph::Check,
                                        small_text,
                                    )
                                    .disabled(busy)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.select_all_codex_import_projects(cx);
                                        },
                                    )),
                                )
                                .child(
                                    settings_secondary_button(
                                        "codex-select-clear",
                                        self.tr("清空", "Clear"),
                                        Glyph::X,
                                        small_text,
                                    )
                                    .disabled(busy)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.clear_codex_import_projects(cx);
                                        },
                                    )),
                                ),
                        ),
                )
                .child(list)
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            Button::new("codex-import-confirm")
                                .primary()
                                .small()
                                .h(px(30.))
                                .px(px(12.))
                                .rounded(px(8.))
                                .disabled(busy || selected_count == 0)
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .text_size(font_size)
                                        .child(Icon::new(Glyph::Download).size(px(14.)))
                                        .child(format!("{import_label} ({selected_count})")),
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.run_codex_bulk_import(window, cx);
                                })),
                        )
                        .child(
                            settings_secondary_button(
                                "codex-import-close",
                                self.tr("收起", "Close"),
                                Glyph::X,
                                font_size,
                            )
                            .disabled(self.codex_import_running)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_codex_import_preview(cx);
                            })),
                        ),
                );
        }

        if !self.codex_import_status.is_empty() {
            panel = panel.child(
                settings_caption(self.codex_import_status.clone(), font_size, c)
                    .line_height(relative(1.5)),
            );
        }
        if !self.codex_import_error.is_empty() {
            panel = panel.child(
                div()
                    .text_size(small_text)
                    .line_height(relative(1.5))
                    .text_color(cx.theme().danger)
                    .child(self.codex_import_error.clone()),
            );
        }

        panel.into_any_element()
    }

    fn appearance_settings(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        div()
            .v_flex()
            .gap(px(12.))
            .child(
                div()
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(self.ui_text(14.) + px(2.))
                            .font_semibold()
                            .child(self.tr("界面", "Interface")),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(14.))
                            .line_height(px(24.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr(
                                "调整主题和界面文字大小。图标、间距和固定的工作流尺寸保持不变。",
                                "Adjust the theme and interface text size. Icons, spacing, and fixed workflow geometry stay unchanged.",
                            )),
                    ),
            )
            .child(
                card(c)
                    .child(setting_row(
                        self.tr("主题", "Theme"),
                        self.tr(
                            "选择明亮、暗黑或跟随系统主题",
                            "Choose light, dark, or system theme",
                        ),
                        SettingsSelect::new(
                            "settings-appearance-theme",
                            settings_select(
                                Select::new(&self.settings_appearance_theme),
                                self.ui_text(14.),
                                c,
                            )
                            .w_full()
                            .focus_ring(false)
                            .accessibility_label(self.tr("主题", "Theme")),
                            c,
                            self.preferences.reduced_motion,
                        )
                        .w_full()
                        .into_any_element(),
                        false,
                        c,
                    ))
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        self.tr("界面字号", "Interface text size"),
                        self.tr(
                            "12–20 px，默认 14。按 Enter 或离开输入框后生效。",
                            "12–20 px. The default is 14. Apply with Enter or by leaving the field.",
                        ),
                        interface_font_frame()
                            .child(
                                SettingsField::new(
                                    &self.settings_font_input,
                                    interface_font_input(
                                        Input::new(&self.settings_font_input),
                                        self.ui_text(14.),
                                        c,
                                    )
                                    .aria_label(self.tr("界面字号", "Interface text size")),
                                    c,
                                    self.preferences.reduced_motion,
                                ),
                            )
                            .child(interface_font_unit(self.ui_text(14.), c))
                            .into_any_element(),
                        false,
                        c,
                    ))
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        self.tr("减少动态效果", "Reduce motion"),
                        self.tr(
                            "减少界面过渡和流式输出动画",
                            "Reduce transitions and streaming motion",
                        ),
                        SettingsSwitch::new(
                            "reduced-motion",
                            self.preferences.reduced_motion,
                            self.preferences.reduced_motion,
                            self.tr("减少动态效果", "Reduce motion").into(),
                            cx.listener(|this, checked: &bool, _, cx| {
                                this.preferences.reduced_motion = *checked;
                                this.settings_saved = true;
                                this.persist_active_session();
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                        false,
                        c,
                    )),
            )
            .into_any_element()
    }

    fn agent_capabilities_settings(
        &self,
        narrow: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let font_size = self.ui_text(14.);
        let small_text = self.ui_text(12.);
        let primary = cx.theme().primary;
        let ws_hooks = pi_agent_core::hooks::load_workspace_hooks(&self.active_workspace_dir());

        let rules_card = {
            let mut combined: Vec<(pi_agent_core::ApprovalRuleScope, pi_agent_core::ApprovalRule)> =
                self.project_approval_rules
                    .iter()
                    .cloned()
                    .map(|r| (pi_agent_core::ApprovalRuleScope::Project, r))
                    .collect();
            combined.extend(
                self.approval_rules
                    .iter()
                    .cloned()
                    .map(|r| (pi_agent_core::ApprovalRuleScope::Global, r)),
            );

            card(c)
                .child(setting_row(
                    self.tr("审批信任规则 (Allowlist / Denylist)", "Approval Rules (Allowlist / Denylist)"),
                    self.tr(
                        "支持前缀（cargo test *）与正则（re:...）；Denylist 黑名单优先级最高。",
                        "Supports prefix (cargo test *) and regex (re:...); Denylist always overrides Allowlist.",
                    ),
                    div()
                        .h_flex()
                        .gap(px(6.))
                        .child(
                            Button::new("toggle-rule-form-btn")
                                .secondary()
                                .small()
                                .child(if self.rule_form_open {
                                    self.tr("收起", "Close")
                                } else {
                                    self.tr("+ 添加规则", "+ Add Rule")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.rule_form_open = !this.rule_form_open;
                                    cx.notify();
                                })),
                        )
                        .into_any_element(),
                    narrow,
                    c,
                ))
                .when(self.rule_form_open, |col| {
                    col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                        .child(
                            div()
                                .px(px(16.))
                                .py(px(12.))
                                .v_flex()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(6.))
                                        .child(
                                            chip_button(
                                                "rule-act-toggle",
                                                self.rule_action == pi_agent_core::ApprovalRuleAction::Allow,
                                                match self.rule_action {
                                                    pi_agent_core::ApprovalRuleAction::Allow => {
                                                        self.tr("允许 Allow", "Allow")
                                                    }
                                                    pi_agent_core::ApprovalRuleAction::Deny => {
                                                        self.tr("拦截 Deny", "Deny")
                                                    }
                                                },
                                                small_text,
                                                primary,
                                                c,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.rule_action = match this.rule_action {
                                                    pi_agent_core::ApprovalRuleAction::Allow => {
                                                        pi_agent_core::ApprovalRuleAction::Deny
                                                    }
                                                    pi_agent_core::ApprovalRuleAction::Deny => {
                                                        pi_agent_core::ApprovalRuleAction::Allow
                                                    }
                                                };
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            chip_button(
                                                "rule-scope-toggle",
                                                self.rule_scope == pi_agent_core::ApprovalRuleScope::Project,
                                                match self.rule_scope {
                                                    pi_agent_core::ApprovalRuleScope::Project => {
                                                        self.tr("作用域: 项目", "Scope: Project")
                                                    }
                                                    pi_agent_core::ApprovalRuleScope::Global => {
                                                        self.tr("作用域: 全局", "Scope: Global")
                                                    }
                                                },
                                                small_text,
                                                primary,
                                                c,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.rule_scope = match this.rule_scope {
                                                    pi_agent_core::ApprovalRuleScope::Project => {
                                                        pi_agent_core::ApprovalRuleScope::Global
                                                    }
                                                    pi_agent_core::ApprovalRuleScope::Global => {
                                                        pi_agent_core::ApprovalRuleScope::Project
                                                    }
                                                };
                                                cx.notify();
                                            })),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(8.))
                                        .items_end()
                                        .child(div().w(px(140.)).child(labeled_input(
                                            self.tr("工具名", "Tool"),
                                            &self.rule_tool_input,
                                            font_size,
                                            small_text,
                                            c,
                                            self.preferences.reduced_motion,
                                        )))
                                        .child(div().flex_1().child(labeled_input(
                                            self.tr("命令匹配模式", "Pattern"),
                                            &self.rule_pattern_input,
                                            font_size,
                                            small_text,
                                            c,
                                            self.preferences.reduced_motion,
                                        )))
                                        .child(
                                            Button::new("add-approval-rule-btn")
                                                .primary()
                                                .small()
                                                .h(px(32.))
                                                .child(self.tr("保存规则", "Save Rule"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.add_approval_rule_from_form(window, cx);
                                                })),
                                        ),
                                ),
                        )
                })
                .when(!combined.is_empty(), |col| {
                    col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                        .child(
                            div()
                                .px(px(16.))
                                .py(px(10.))
                                .v_flex()
                                .gap(px(6.))
                                .children(combined.into_iter().map(|(scope, rule)| {
                                    let rid = rule.id.clone();
                                    let rid_del = rule.id.clone();
                                    let is_deny =
                                        rule.action == pi_agent_core::ApprovalRuleAction::Deny;
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .px(px(10.))
                                        .py(px(6.))
                                        .rounded(px(8.))
                                        .bg(rgba(c.card_user_bg))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded(px(6.))
                                                        .bg(rgba(if is_deny {
                                                            c.destructive_surface
                                                        } else {
                                                            c.card_bg
                                                        }))
                                                        .text_size(px(10.))
                                                        .text_color(rgb(if is_deny {
                                                            c.workflow_error
                                                        } else {
                                                            c.accent_green
                                                        }))
                                                        .child(if is_deny { "DENY" } else { "ALLOW" }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(match scope {
                                                            pi_agent_core::ApprovalRuleScope::Project => "Project",
                                                            pi_agent_core::ApprovalRuleScope::Global => "Global",
                                                        }),
                                                )
                                                .when(
                                                    rule.source
                                                        == pi_agent_core::ApprovalRuleSource::CodexImported,
                                                    |row| {
                                                        row.child(
                                                            div()
                                                                .px(px(6.))
                                                                .py(px(1.))
                                                                .rounded(px(6.))
                                                                .bg(rgba(c.card_bg))
                                                                .text_size(px(10.))
                                                                .text_color(rgb(c.accent_green))
                                                                .child(if is_zh {
                                                                    "已本地托管 · Codex"
                                                                } else {
                                                                    "Managed · Codex"
                                                                }),
                                                        )
                                                    },
                                                )
                                                .child(
                                                    div()
                                                        .text_size(self.ui_text(12.))
                                                        .truncate()
                                                        .child(format!("{}: {}", rule.tool, rule.pattern)),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(SettingsSwitch::new(
                                                    format!("toggle-rule-{}", rule.id),
                                                    rule.enabled,
                                                    self.preferences.reduced_motion,
                                                    rule.pattern.clone().into(),
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.toggle_approval_rule(scope, &rid, cx);
                                                    }),
                                                ))
                                                .child(
                                                    Button::new(format!("del-rule-{}", rule.id))
                                                        .ghost()
                                                        .small()
                                                        .child(Icon::new(Glyph::Trash).size(px(13.)))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.remove_approval_rule(scope, &rid_del, cx);
                                                        })),
                                                ),
                                        )
                                })),
                        )
                })
        };

        let hooks_card = card(c)
            .child(setting_row(
                self.tr("生命周期钩子 (Lifecycle Hooks)", "Lifecycle Hooks (.codex/hooks.json)"),
                self.tr(
                    "支持 PreToolUse / PostToolUse / Stop 自动验证钩子（Stop 失败时可自动驱动修复）。",
                    "Run shell hooks on PreToolUse, PostToolUse, or Stop; blocking Stop hooks auto-feed failures to Agent.",
                ),
                div()
                    .h_flex()
                    .gap(px(6.))
                    .child(
                        Button::new("hook-save-ws")
                            .ghost()
                            .small()
                            .child(self.tr("写入 .codex/hooks.json", "Export JSON"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_hooks_to_workspace_file(cx);
                            })),
                    )
                    .child(
                        Button::new("toggle-hook-form-btn")
                            .secondary()
                            .small()
                            .child(if self.hook_form_open {
                                self.tr("收起", "Close")
                            } else {
                                self.tr("+ 添加钩子", "+ Add Hook")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.hook_form_open = !this.hook_form_open;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
                narrow,
                c,
            ))
            .when(self.hook_form_open, |col| {
                let app = cx.entity().downgrade();
                let current_event_label = if is_zh {
                    self.hook_event.label_zh()
                } else {
                    self.hook_event.label_en()
                };
                col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .v_flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        Button::new("hook-event-select")
                                            .secondary()
                                            .small()
                                            .child(format!(
                                                "{}: {current_event_label}",
                                                self.tr("触发时机", "Event")
                                            ))
                                            .dropdown_menu(move |mut menu, _, _| {
                                                for ev in [
                                                    pi_agent_core::HookEvent::PreToolUse,
                                                    pi_agent_core::HookEvent::PostToolUse,
                                                    pi_agent_core::HookEvent::Stop,
                                                    pi_agent_core::HookEvent::WorktreeCreate,
                                                ] {
                                                    let app = app.clone();
                                                    let lbl = if is_zh {
                                                        ev.label_zh()
                                                    } else {
                                                        ev.label_en()
                                                    };
                                                    menu = menu.item(
                                                        PopupMenuItem::new(lbl).on_click(
                                                            move |_, _, cx| {
                                                                let _ = app.update(cx, |this, cx| {
                                                                    this.hook_event = ev;
                                                                    cx.notify();
                                                                });
                                                            },
                                                        ),
                                                    );
                                                }
                                                menu
                                            }),
                                    )
                                    .child(
                                        chip_button(
                                            "hook-block-toggle",
                                            self.hook_block_on_failure,
                                            self.tr("失败阻断", "Blocking"),
                                            small_text,
                                            primary,
                                            c,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.hook_block_on_failure = !this.hook_block_on_failure;
                                            cx.notify();
                                        })),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_end()
                                    .gap(px(8.))
                                    .child(div().w(px(130.)).child(labeled_input(
                                        self.tr("名称", "Name"),
                                        &self.hook_name_input,
                                        font_size,
                                        small_text,
                                        c,
                                        self.preferences.reduced_motion,
                                    )))
                                    .child(div().w(px(130.)).child(labeled_input(
                                        self.tr("匹配工具", "Matcher"),
                                        &self.hook_matcher_input,
                                        font_size,
                                        small_text,
                                        c,
                                        self.preferences.reduced_motion,
                                    )))
                                    .child(div().flex_1().min_w(px(180.)).child(labeled_input(
                                        self.tr("执行命令", "Command"),
                                        &self.hook_command_input,
                                        font_size,
                                        small_text,
                                        c,
                                        self.preferences.reduced_motion,
                                    )))
                                    .child(
                                        Button::new("add-hook-btn")
                                            .primary()
                                            .small()
                                            .h(px(32.))
                                            .child(self.tr("保存钩子", "Save Hook"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.add_lifecycle_hook_from_form(window, cx);
                                            })),
                                    ),
                            ),
                    )
            })
            .when(!self.lifecycle_hooks.is_empty() || !ws_hooks.is_empty(), |col| {
                col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(10.))
                            .v_flex()
                            .gap(px(6.))
                            .children(self.lifecycle_hooks.iter().map(|h| {
                                let hid = h.id.clone();
                                let hid_del = h.id.clone();
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(8.))
                                    .bg(rgba(c.card_user_bg))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .v_flex()
                                            .child(
                                                div()
                                                    .text_size(self.ui_text(12.))
                                                    .font_medium()
                                                    .child(format!(
                                                        "[{}] {} {}",
                                                        h.event.as_str(),
                                                        h.name,
                                                        if h.block_on_failure { "• blocking" } else { "" }
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .truncate()
                                                    .child(format!(
                                                        "{}  ({})",
                                                        h.command,
                                                        h.tool_matcher.as_deref().unwrap_or("*")
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(SettingsSwitch::new(
                                                format!("toggle-hook-{}", h.id),
                                                h.enabled,
                                                self.preferences.reduced_motion,
                                                h.name.clone().into(),
                                                cx.listener(move |this, _, _, cx| {
                                                    this.toggle_lifecycle_hook(&hid, cx);
                                                }),
                                            ))
                                            .child(
                                                Button::new(format!("del-hook-{}", h.id))
                                                    .ghost()
                                                    .small()
                                                    .child(Icon::new(Glyph::Trash).size(px(13.)))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.remove_lifecycle_hook(&hid_del, cx);
                                                    })),
                                            ),
                                    )
                            }))
                            .when(!ws_hooks.is_empty(), |inner| {
                                inner.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(format!(
                                            "{}: {}",
                                            self.tr("已从工作区 .codex/hooks.json 发现", "Detected in .codex/hooks.json"),
                                            ws_hooks.len()
                                        )),
                                )
                            }),
                    )
            });

        let tabs = [
            (0usize, "ext-tab-mcp", self.tr("MCP 与插件", "MCP & Plugins")),
            (1usize, "ext-tab-rules", self.tr("规则与钩子", "Rules & Hooks")),
            (2usize, "ext-tab-memory", self.tr("记忆与个性", "Memory & Style")),
        ];
        let tab_bar = h_flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .children(tabs.into_iter().map(|(tab_idx, id, label)| {
                chip_button(id, self.extensions_tab == tab_idx, label, font_size, primary, c)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.extensions_tab = tab_idx;
                        cx.notify();
                    }))
            }));

        let plugin_count = self
            .codex_plugins
            .as_ref()
            .map(|s| s.plugins.len())
            .unwrap_or(0);
        let body = match self.extensions_tab {
            1 => div()
                .v_flex()
                .gap(px(16.))
                .child(self.dangerous_command_guard_card(c, cx))
                .child(rules_card)
                .child(hooks_card)
                .child(self.local_git_hooks_card(c, cx))
                .into_any_element(),
            2 => div()
                .v_flex()
                .gap(px(16.))
                .child(self.personality_card(c, cx))
                .child(self.local_memory_card(c, cx))
                .child(self.local_llm_discovery_card(c, cx))
                .child(self.cross_tool_import_card(c, cx))
                .child(self.team_config_card(c, cx))
                .into_any_element(),
            _ => div()
                .v_flex()
                .gap(px(16.))
                .child(self.mcp_extensions_card(c, cx))
                .child(self.ide_bridge_card(c, cx))
                .child(collapsible_card(
                    "ext-codex-plugins",
                    self.tr("Codex 插件与生态兼容", "Codex Plugins & Ecosystem"),
                    self.tr(
                        "同步 ~/.codex 插件源、Shell 环境、Rules 与记忆摘要。",
                        "Sync ~/.codex marketplaces, shell env, rules & memory rollouts.",
                    ),
                    Some((
                        if plugin_count > 0 {
                            if is_zh {
                                format!("{plugin_count} 个插件")
                            } else {
                                format!("{plugin_count} plugins")
                            }
                            .into()
                        } else {
                            self.tr("按需展开", "Expand").into()
                        },
                        plugin_count > 0,
                    )),
                    self.settings_expanded_cards.contains("ext-codex-plugins"),
                    cx.listener(|this, _, _, cx| this.toggle_settings_card("ext-codex-plugins", cx)),
                    || self.codex_plugins_and_ecosystem_card(c, cx),
                    font_size,
                    small_text,
                    c,
                ))
                .into_any_element(),
        };

        div()
            .v_flex()
            .gap(px(16.))
            .child(tab_bar)
            .child(body)
            .into_any_element()
    }

    fn dangerous_command_guard_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "高危命令强制安全拦截器 (rm -rf / git push --force / reset --hard)",
                                        "Destructive Command Guardrail (rm -rf / git push --force / reset --hard)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "即使开启 Allow-All 或前缀信任规则，不可逆破坏命令仍强制弹窗确认并记录审计台账。",
                                        "Even with Allow-All or prefix allowlists, destructive shell commands always prompt for confirmation.",
                                    )),
                            ),
                    )
                    .child(SettingsSwitch::new(
                        "dangerous-cmd-guard-switch",
                        self.preferences.enforce_dangerous_command_guard,
                        self.preferences.reduced_motion,
                        "Dangerous command guardrail".into(),
                        cx.listener(|this, _, _, cx| {
                            this.preferences.enforce_dangerous_command_guard =
                                !this.preferences.enforce_dangerous_command_guard;
                            this.persist_active_session();
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .p_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(c.card_border))
                    .bg(rgb(c.card_bg))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "出站密钥与敏感信息脱敏护栏 (Outbound DLP Guard)",
                                        "Outbound Secret / PII DLP Guard",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "发送给外部模型前自动扫描并脱敏 API Key、JWT、PEM 私钥、数据库密码和 Bearer Token。",
                                        "Automatically masks API keys, JWTs, PEM private keys, DB passwords, and bearer tokens before sending to LLMs.",
                                    )),
                            ),
                    )
                    .child(SettingsSwitch::new(
                        "dlp-guard-switch",
                        self.preferences.dlp_guard_enabled,
                        self.preferences.reduced_motion,
                        "Outbound secret DLP guard".into(),
                        cx.listener(|this, _, _, cx| {
                            this.preferences.dlp_guard_enabled =
                                !this.preferences.dlp_guard_enabled;
                            this.persist_active_session();
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element()
    }

    fn team_config_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let ws = self.active_workspace_dir();
        let has_file = {
            let mut cache = self.team_config_exists_cache.borrow_mut();
            let now = std::time::Instant::now();
            if let Some((cached_ws, ts, exists)) = cache.as_ref() {
                if *cached_ws == ws && now.duration_since(*ts) < std::time::Duration::from_secs(5) {
                    *exists
                } else {
                    let prev = *exists;
                    *cache = Some((ws.clone(), now, prev));
                    drop(cache);
                    let ws_bg = ws.clone();
                    cx.spawn(async move |this, cx| {
                        let res = cx
                            .background_executor()
                            .spawn(async move {
                                (
                                    ws_bg.clone(),
                                    pi_agent_core::team_config::team_config_path(&ws_bg).is_file(),
                                )
                            })
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            let (ws_done, exists_now) = res;
                            let mut cache = this.team_config_exists_cache.borrow_mut();
                            let changed = cache
                                .as_ref()
                                .is_none_or(|(_, _, old)| *old != exists_now);
                            *cache = Some((ws_done, std::time::Instant::now(), exists_now));
                            if changed {
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                    prev
                }
            } else {
                *cache = Some((ws.clone(), now, false));
                drop(cache);
                let ws_bg = ws.clone();
                cx.spawn(async move |this, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            (
                                ws_bg.clone(),
                                pi_agent_core::team_config::team_config_path(&ws_bg).is_file(),
                            )
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        let (ws_done, exists_now) = res;
                        let mut cache = this.team_config_exists_cache.borrow_mut();
                        let changed = cache
                            .as_ref()
                            .is_none_or(|(_, _, old)| *old != exists_now);
                        *cache = Some((ws_done, std::time::Instant::now(), exists_now));
                        if changed {
                            cx.notify();
                        }
                    });
                })
                .detach();
                false
            }
        };
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr(
                                                "团队共享仓库配置 (.codex-native/team.toml)",
                                                "Team Shared Workspace Config (.codex-native/team.toml)",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(if has_file {
                                                self.tr(
                                                    "检测到仓库团队配置（推荐模型 / MCP / 白名单 / Worktree 脚本），提交 Git 时自动剥离密钥。",
                                                    "Detected repo team config (model, MCP, allowlist, setup script). Secrets are stripped on export.",
                                                )
                                            } else {
                                                self.tr(
                                                    "将当前项目的模型、沙箱、白名单与脱敏 MCP 导出到 .codex-native/team.toml 与团队共享。",
                                                    "Export sanitized model, sandbox, allowlist & MCP setup to .codex-native/team.toml.",
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("apply-team-cfg-btn")
                                            .secondary()
                                            .small()
                                            .disabled(!has_file)
                                            .child(self.tr("应用团队配置", "Apply"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.apply_team_config_action(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("export-team-cfg-btn")
                                            .primary()
                                            .small()
                                            .child(self.tr("导出 team.toml", "Export"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.export_team_config_action(cx);
                                            })),
                                    ),
                            ),
                    )
                    .when(!self.team_config_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(c.link))
                                .child(self.team_config_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn ide_bridge_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let snap_summary = match &self.ide_context {
            Some(ctx) => format!(
                "{} · {} · {} diagnostics",
                if ctx.editor.trim().is_empty() {
                    "IDE"
                } else {
                    ctx.editor.as_str()
                },
                ctx.active_file.as_deref().unwrap_or("(no active file)"),
                ctx.diagnostics.len()
            ),
            None => self
                .tr(
                    "尚未收到 IDE 上下文（可通过 `ide/context` JSON-RPC 或 ~/.codex-native/ide_context.json 推送）",
                    "Waiting for IDE context via `ide/context` JSON-RPC or ~/.codex-native/ide_context.json",
                )
                .to_string(),
        };
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr(
                                                "本地 IDE 实时上下文桥接 (VS Code / Cursor / JetBrains)",
                                                "Local IDE Live Context Bridge (VS Code / Cursor / JetBrains)",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(snap_summary),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap(px(6.))
                                    .children(self.ide_ext_statuses.iter().enumerate().map(|(idx, st)| {
                                        let t = st.target;
                                        let installed = st.installed;
                                        Button::new(format!("ide-ext-toggle-{idx}"))
                                            .primary()
                                            .small()
                                            .child(if installed {
                                                format!("✓ {} ({})", t.label(), self.tr("点击卸载", "Uninstall"))
                                            } else {
                                                format!("+ {} {}", self.tr("安装", "Install"), t.label())
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if installed {
                                                    this.uninstall_ide_extension_action(t, cx);
                                                } else {
                                                    this.install_ide_extension_action(t, cx);
                                                }
                                            }))
                                    }))
                                    .child(
                                        Button::new("copy-jetbrains-bridge-btn")
                                            .secondary()
                                            .small()
                                            .child("JetBrains")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.copy_jetbrains_bridge_action(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("copy-ide-bridge-btn")
                                            .ghost()
                                            .small()
                                            .child(self.tr("复制桥接模板", "Snippet"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.copy_ide_bridge_snippet(cx);
                                            })),
                                    ),
                            ),
                    )
                    .when(!self.ide_bridge_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(c.link))
                                .child(self.ide_bridge_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn cross_tool_import_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let ws = self.active_workspace_dir();
        let rules_status = {
            let mut cache = self.cross_tool_rules_cache.borrow_mut();
            let now = std::time::Instant::now();
            if let Some((cached_ws, ts, status)) = cache.as_ref() {
                if *cached_ws == ws && now.duration_since(*ts) < std::time::Duration::from_secs(5)
                {
                    status.clone()
                } else {
                    let placeholder = status.clone();
                    *cache = Some((ws.clone(), now, placeholder.clone()));
                    drop(cache);
                    let ws_bg = ws.clone();
                    cx.spawn(async move |this, cx| {
                        let computed = cx
                            .background_executor()
                            .spawn(async move {
                                let has_cursorrules = ws_bg.join(".cursorrules").is_file();
                                let has_windsurfrules = ws_bg.join(".windsurfrules").is_file();
                                let cursor_rules_dir = ws_bg.join(".cursor").join("rules");
                                let mdc_count = std::fs::read_dir(&cursor_rules_dir)
                                    .map(|rd| {
                                        rd.flatten()
                                            .filter(|e| {
                                                e.path()
                                                    .extension()
                                                    .and_then(|s| s.to_str())
                                                    .is_some_and(|ext| ext == "mdc" || ext == "md")
                                            })
                                            .count()
                                    })
                                    .unwrap_or(0);
                                (
                                    ws_bg,
                                    format!(
                                        ".cursorrules: {} · .windsurfrules: {} · .cursor/rules: {}",
                                        if has_cursorrules { "yes" } else { "no" },
                                        if has_windsurfrules { "yes" } else { "no" },
                                        mdc_count
                                    ),
                                )
                            })
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            let (ws_done, new_status) = computed;
                            let mut cache = this.cross_tool_rules_cache.borrow_mut();
                            let changed = cache
                                .as_ref()
                                .is_none_or(|(_, _, prev)| prev != &new_status);
                            *cache = Some((ws_done, std::time::Instant::now(), new_status));
                            if changed {
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                    placeholder
                }
            } else {
                let placeholder = match self.language {
                    Language::Chinese => "正在检查跨工具规则…".to_string(),
                    Language::English => "Checking cross-tool rules...".to_string(),
                };
                *cache = Some((ws.clone(), now, placeholder.clone()));
                drop(cache);
                let ws_bg = ws.clone();
                cx.spawn(async move |this, cx| {
                    let computed = cx
                        .background_executor()
                        .spawn(async move {
                            let has_cursorrules = ws_bg.join(".cursorrules").is_file();
                            let has_windsurfrules = ws_bg.join(".windsurfrules").is_file();
                            let cursor_rules_dir = ws_bg.join(".cursor").join("rules");
                            let mdc_count = std::fs::read_dir(&cursor_rules_dir)
                                .map(|rd| {
                                    rd.flatten()
                                        .filter(|e| {
                                            e.path()
                                                .extension()
                                                .and_then(|s| s.to_str())
                                                .is_some_and(|ext| ext == "mdc" || ext == "md")
                                        })
                                        .count()
                                })
                                .unwrap_or(0);
                            (
                                ws_bg,
                                format!(
                                    ".cursorrules: {} · .windsurfrules: {} · .cursor/rules: {}",
                                    if has_cursorrules { "yes" } else { "no" },
                                    if has_windsurfrules { "yes" } else { "no" },
                                    mdc_count
                                ),
                            )
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        let (ws_done, new_status) = computed;
                        let mut cache = this.cross_tool_rules_cache.borrow_mut();
                        let changed = cache
                            .as_ref()
                            .is_none_or(|(_, _, prev)| prev != &new_status);
                        *cache = Some((ws_done, std::time::Instant::now(), new_status));
                        if changed {
                            cx.notify();
                        }
                    });
                })
                .detach();
                placeholder
            }
        };
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr(
                                                "跨工具规则与会话迁移 (Claude Code / Cursor / Windsurf)",
                                                "Cross-Tool Importer (Claude Code / Cursor / Windsurf)",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(rules_status),
                                    ),
                            )
                            .child(
                                Button::new("run-cross-tool-import-btn")
                                    .primary()
                                    .small()
                                    .disabled(self.cross_import_busy)
                                    .child(if self.cross_import_busy {
                                        self.tr("导入中...", "Importing...")
                                    } else {
                                        self.tr("一键迁移会话与 MCP", "Import Sessions & MCP")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.import_claude_code_and_cursor_action(cx);
                                    })),
                            ),
                    )
                    .when(!self.cross_import_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(c.link))
                                .child(self.cross_import_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn personality_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let current = self.preferences.personality;
        let presets = [
            pi_agent_core::AgentPersonality::Pragmatic,
            pi_agent_core::AgentPersonality::Friendly,
            pi_agent_core::AgentPersonality::Concise,
            pi_agent_core::AgentPersonality::Detailed,
            pi_agent_core::AgentPersonality::None,
        ];
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(self.ui_text(14.))
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(self.tr(
                                "Agent 个性与沟通风格 (/personality)",
                                "Agent Personality & Communication Style (/personality)",
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .children(presets.into_iter().map(|preset| {
                                let label = if is_zh {
                                    preset.label_zh()
                                } else {
                                    preset.label_en()
                                };
                                Button::new(format!("personality-{preset:?}"))
                                    .ghost()
                                    .small()
                                    .selected(current == preset)
                                    .child(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_personality(preset, cx);
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.personality_note_input)),
                            )
                            .child(
                                Button::new("personality-note-save")
                                    .outline()
                                    .small()
                                    .child(self.tr("保存补充风格", "Save Note"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_personality_note(cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn local_memory_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let use_enabled = self.preferences.use_local_memories;
        let gen_enabled = self.preferences.generate_local_memories;
        let scope_ws = self.memory_scope_workspace;
        let mut body = card(c).child(
            div()
                .px(px(16.))
                .py(px(12.))
                .v_flex()
                .gap(px(8.))
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(self.ui_text(14.))
                                .font_medium()
                                .text_color(rgb(c.text_primary))
                                .child(self.tr(
                                    "跨会话本地记忆 (/memory · MEMORY.md)",
                                    "Cross-Session Local Memory (/memory · MEMORY.md)",
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(4.))
                                .child(
                                    Button::new("mem-use-toggle")
                                        .ghost()
                                        .xsmall()
                                        .selected(use_enabled)
                                        .child(self.tr("自动注入记忆", "Use Memories"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_use_local_memories(cx);
                                        })),
                                )
                                .child(
                                    Button::new("mem-gen-toggle")
                                        .ghost()
                                        .xsmall()
                                        .selected(gen_enabled)
                                        .child(self.tr("自动提炼新记忆", "Auto Distill"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_generate_local_memories(cx);
                                        })),
                                )
                                .child(
                                    Button::new("mem-distill-now")
                                        .outline()
                                        .xsmall()
                                        .child(self.tr("提炼当前会话", "Distill Session"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.distill_active_session_memories(cx);
                                        })),
                                )
                                .child(
                                    Button::new("mem-export-md")
                                        .outline()
                                        .xsmall()
                                        .child(self.tr("导出 MEMORY.md", "Export MEMORY.md"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.export_workspace_memory_md_action(cx);
                                        })),
                                ),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            Button::new("mem-scope-toggle")
                                .ghost()
                                .small()
                                .selected(scope_ws)
                                .child(if scope_ws {
                                    self.tr("作用域: 工作区", "Scope: Workspace")
                                } else {
                                    self.tr("作用域: 全局", "Scope: Global")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_memory_scope_workspace(cx);
                                })),
                        )
                        .child(
                            div()
                                .w(px(160.))
                                .child(Input::new(&self.memory_title_input)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(180.))
                                .child(Input::new(&self.memory_content_input)),
                        )
                        .child(
                            Button::new("mem-add-btn")
                                .primary()
                                .small()
                                .child(self.tr("添加记忆", "Add"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.add_local_memory_from_inputs(window, cx);
                                })),
                        ),
                )
                .when(!self.memory_notice.is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(c.link))
                            .child(self.memory_notice.clone()),
                    )
                }),
        );
        if !self.local_memories.is_empty() {
            let q = self
                .memory_search_input
                .read(cx)
                .value()
                .trim()
                .to_ascii_lowercase();
            let mut filtered: Vec<pi_agent_core::MemoryItem> = self
                .local_memories
                .iter()
                .filter(|m| {
                    q.is_empty()
                        || m.title.to_ascii_lowercase().contains(&q)
                        || m.content.to_ascii_lowercase().contains(&q)
                })
                .cloned()
                .collect();
            filtered.sort_by(|a, b| {
                b.pinned
                    .cmp(&a.pinned)
                    .then_with(|| b.updated_at.cmp(&a.updated_at))
            });
            body = body
                .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                .child(
                    div()
                        .px(px(16.))
                        .py(px(10.))
                        .v_flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .w(px(240.))
                                        .child(Input::new(&self.memory_search_input).h(px(28.))),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(format!(
                                            "{} / {}",
                                            filtered.len(),
                                            self.local_memories.len()
                                        )),
                                ),
                        )
                        .children(filtered.into_iter().take(24).map(|item| {
                            let is_editing = self.memory_editing_id.as_deref() == Some(item.id.as_str());
                            let pin_id = item.id.clone();
                            let scope_id = item.id.clone();
                            let edit_id = item.id.clone();
                            let del_id = item.id.clone();
                            let scope_tag = match item.scope {
                                pi_agent_core::MemoryScope::Workspace => {
                                    if is_zh { "工作区" } else { "workspace" }
                                }
                                pi_agent_core::MemoryScope::Global => {
                                    if is_zh { "全局" } else { "global" }
                                }
                            };
                            if is_editing {
                                return div()
                                    .p(px(8.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgba(c.settings_border))
                                    .bg(rgba(c.card_user_bg))
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .w(px(150.))
                                            .child(Input::new(&self.memory_edit_title_input)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .child(Input::new(&self.memory_edit_content_input)),
                                    )
                                    .child(
                                        Button::new("mem-edit-save-btn")
                                            .primary()
                                            .xsmall()
                                            .child(self.tr("保存", "Save"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_edit_local_memory(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("mem-edit-cancel-btn")
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("取消", "Cancel"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.cancel_edit_local_memory(cx);
                                            })),
                                    )
                                    .into_any_element();
                            }
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .v_flex()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .when(item.pinned, |row| {
                                                    row.child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .text_color(rgb(c.link))
                                                            .child("📌"),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .font_medium()
                                                        .text_color(rgb(c.text_primary))
                                                        .child(format!("[{scope_tag}] {}", item.title)),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .truncate()
                                                .child(item.content.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            Button::new(format!("mem-pin-{}", item.id))
                                                .ghost()
                                                .xsmall()
                                                .selected(item.pinned)
                                                .child("📌")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_local_memory_pin(&pin_id, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("mem-scope-{}", item.id))
                                                .ghost()
                                                .xsmall()
                                                .child(scope_tag)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_local_memory_scope(&scope_id, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("mem-edit-{}", item.id))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("编辑", "Edit"))
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.start_edit_local_memory(
                                                            &edit_id, window, cx,
                                                        );
                                                    },
                                                )),
                                        )
                                        .child(
                                            Button::new(format!("mem-del-{}", item.id))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("删除", "Delete"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.delete_local_memory(&del_id, cx);
                                                })),
                                        ),
                                )
                                .into_any_element()
                        })),
                );
        }
        body.into_any_element()
    }

    pub(super) fn local_llm_discovery_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let mut body = card(c).child(
            div()
                .px(px(16.))
                .py(px(12.))
                .v_flex()
                .gap(px(8.))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .v_flex()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(self.ui_text(14.))
                                        .font_medium()
                                        .text_color(rgb(c.text_primary))
                                        .child(self.tr(
                                            "本地 LLM 服务自动发现 (Ollama / LM Studio / llama.cpp / vLLM)",
                                            "Local LLM Auto-Discovery (Ollama / LM Studio / llama.cpp / vLLM)",
                                        )),
                                )
                                .when(!self.local_llm_notice.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgb(c.link))
                                            .child(self.local_llm_notice.clone()),
                                    )
                                }),
                        )
                        .child(
                            Button::new("scan-local-llm-btn")
                                .outline()
                                .small()
                                .disabled(self.local_llm_scanning)
                                .child(if self.local_llm_scanning {
                                    self.tr("扫描中...", "Scanning...")
                                } else {
                                    self.tr("扫描本地模型", "Scan Local LLMs")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.scan_local_llm_providers(cx);
                                })),
                        ),
                ),
        );
        if !self.local_llm_providers.is_empty() {
            body = body
                .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                .child(
                    div()
                        .px(px(16.))
                        .py(px(10.))
                        .v_flex()
                        .gap(px(8.))
                        .children(self.local_llm_providers.iter().map(|provider| {
                            let prov_clone = provider.clone();
                            div()
                                .v_flex()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_medium()
                                        .text_color(rgb(c.text_primary))
                                        .child(format!(
                                            "{} · {} ({} models)",
                                            provider.name,
                                            provider.base_url,
                                            provider.models.len()
                                        )),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .gap(px(4.))
                                        .children(provider.models.iter().take(10).map(|model| {
                                            let p = prov_clone.clone();
                                            let m = model.clone();
                                            let active = self.model_identifier == model.id
                                                && self.api_base == provider.base_url;
                                            let caps = [
                                                m.likely_supports_tools.then_some("tools"),
                                                m.likely_supports_vision.then_some("vision"),
                                                m.size_hint.as_deref(),
                                            ]
                                            .into_iter()
                                            .flatten()
                                            .collect::<Vec<_>>()
                                            .join(" · ");
                                            let lbl = if caps.is_empty() {
                                                m.id.clone()
                                            } else {
                                                format!("{} [{caps}]", m.id)
                                            };
                                            Button::new(format!(
                                                "use-local-llm-{}-{}",
                                                provider.name, model.id
                                            ))
                                            .outline()
                                            .xsmall()
                                            .selected(active)
                                            .child(lbl)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.activate_local_llm_model(&p, &m, window, cx);
                                            }))
                                        })),
                                )
                        })),
                );
        }
        body.into_any_element()
    }

    fn local_git_hooks_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let status = &self.git_hook_status;
        let status_line = if !status.is_git_repo {
            self.tr("当前工作区不是 Git 仓库", "Current workspace is not a Git repository")
                .to_string()
        } else if status.pre_commit_managed {
            self.tr(
                "pre-commit 已启用并由 Codex Native 托管",
                "pre-commit installed and managed by Codex Native",
            )
            .to_string()
        } else if status.pre_commit_installed {
            self.tr(
                "检测到外部 pre-commit 钩子（安装前会保留备份提示）",
                "Existing external pre-commit hook detected",
            )
            .to_string()
        } else {
            self.tr("尚未安装 pre-commit 钩子", "No pre-commit hook installed yet")
                .to_string()
        };
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr(
                                                "本地 Git pre-commit 守护向导",
                                                "Local Git pre-commit Hook Wizard",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(status_line),
                                    ),
                            )
                            .child(
                                Button::new("git-hook-refresh")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("刷新状态", "Refresh"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_git_hook_status(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(200.))
                                    .child(Input::new(&self.git_hook_cmd_input)),
                            )
                            .child(
                                Button::new("git-hook-secrets-toggle")
                                    .ghost()
                                    .small()
                                    .selected(self.git_hook_secrets)
                                    .child(self.tr("密钥泄露拦截", "Secret Scan"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_git_hook_secrets(cx);
                                    })),
                            )
                            .child(
                                Button::new("git-hook-install")
                                    .primary()
                                    .small()
                                    .disabled(!status.is_git_repo)
                                    .child(self.tr("安装 pre-commit", "Install"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.install_managed_pre_commit_hook(cx);
                                    })),
                            )
                            .child(
                                Button::new("git-hook-uninstall")
                                    .outline()
                                    .small()
                                    .disabled(!status.pre_commit_managed)
                                    .child(self.tr("卸载", "Uninstall"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.uninstall_managed_pre_commit_hook(cx);
                                    })),
                            ),
                    )
                    .when(!self.git_hook_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(c.link))
                                .child(self.git_hook_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn codex_plugins_and_ecosystem_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let auto_sync = self.preferences.codex_auto_sync_enabled;
        let rules_enabled = self.preferences.codex_rules_enabled;
        let memories_enabled = self.preferences.codex_memories_enabled;
        let imported_rules_count = self
            .approval_rules
            .iter()
            .filter(|r| r.source == pi_agent_core::ApprovalRuleSource::CodexImported)
            .count();
        let external_rules_count = self.codex_approval_rules.len();
        let rules_count = imported_rules_count + external_rules_count;
        let shell_env_count = self.codex_shell_env_policy.set.len();
        let shell_env_policy_summary = {
            let mut extras = Vec::new();
            if let Some(ref inherit) = self.codex_shell_env_policy.inherit {
                extras.push(format!("inherit={inherit}"));
            }
            if !self.codex_shell_env_policy.exclude.is_empty() {
                extras.push(format!("exclude={}", self.codex_shell_env_policy.exclude.len()));
            }
            if !self.codex_shell_env_policy.include_only.is_empty() {
                extras.push(format!(
                    "include_only={}",
                    self.codex_shell_env_policy.include_only.len()
                ));
            }
            if extras.is_empty() {
                format!("{shell_env_count}")
            } else {
                format!("{shell_env_count}, {}", extras.join(", "))
            }
        };
        let shell_env_tag = if self.codex_shell_env_from_managed {
            if is_zh { "本地" } else { "local" }
        } else {
            if is_zh { "外部" } else { "ext" }
        };
        let catalog_count = self.codex_model_catalog.len();
        let catalog_tag = if self.codex_model_catalog_from_managed {
            if is_zh { "本地" } else { "local" }
        } else {
            if is_zh { "外部" } else { "ext" }
        };
        let memory_rollout_count = self
            .codex_memory_overview
            .as_ref()
            .map(|m| m.rollout_summary_count)
            .unwrap_or(0);
        let memory_tag = match self.codex_memory_overview.as_ref().map(|m| m.source) {
            Some(pi_agent_core::CodexMemorySource::ManagedLocal) => {
                if is_zh { "已本地托管" } else { "managed" }
            }
            Some(pi_agent_core::CodexMemorySource::ExternalCodexLive) => {
                if is_zh { "外部引用" } else { "external" }
            }
            None => {
                if is_zh { "无" } else { "none" }
            }
        };
        let has_external_codex_dir = self.has_external_codex_dir;
        let has_external_plugins = self.codex_plugins.as_ref().is_some_and(|s| {
            s.plugins
                .iter()
                .any(|p| p.source == pi_agent_core::CodexPluginSource::ExternalCodexHome)
        });
        let can_migrate_external = has_external_codex_dir || has_external_plugins;
        let busy = self.codex_plugin_busy;
        let snap_opt = self.codex_plugins.as_ref();
        let plugin_untranslated_count = snap_opt
            .map(|s| self.skill_i18n_cache.collect_plugin_targets(&s.plugins).len())
            .unwrap_or(0);

        let mut body = card(c).child(
            div()
                .px(px(16.))
                .py(px(12.))
                .v_flex()
                .gap(px(8.))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(self.ui_text(14.))
                                .font_medium()
                                .text_color(rgb(c.text_primary))
                                .child(self.tr(
                                    "Codex 插件与生态兼容 (Plugins / Marketplaces / Rules)",
                                    "Codex Plugins & Ecosystem Compatibility",
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .when(
                                    plugin_untranslated_count > 0 || self.skill_translate_busy,
                                    |row| {
                                        let lbl = if self.skill_translate_busy {
                                            self.t().skills_translating_btn.to_string()
                                        } else if is_zh {
                                            format!("翻译插件说明 ({plugin_untranslated_count})")
                                        } else {
                                            format!(
                                                "Translate Descriptions ({plugin_untranslated_count})"
                                            )
                                        };
                                        row.child(
                                            Button::new("codex-plug-translate-btn")
                                                .secondary()
                                                .small()
                                                .disabled(self.skill_translate_busy)
                                                .child(lbl)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.translate_codex_plugins(cx);
                                                })),
                                        )
                                    },
                                )
                                .child(
                                    Button::new("codex-eco-autosync-toggle")
                                        .ghost()
                                        .small()
                                        .selected(auto_sync)
                                        .child(if auto_sync {
                                            self.tr("自动同步: 开", "Auto-Sync: On")
                                        } else {
                                            self.tr("自动同步: 关", "Auto-Sync: Off")
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_codex_auto_sync(cx);
                                        })),
                                )
                                .child(
                                    Button::new("codex-eco-rules-toggle")
                                        .ghost()
                                        .small()
                                        .selected(rules_enabled)
                                        .child(if is_zh {
                                            format!("Rules ({rules_count} 条)")
                                        } else {
                                            format!("Rules ({rules_count})")
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_codex_rules(cx);
                                        })),
                                )
                                .child(
                                    Button::new("codex-eco-memories-toggle")
                                        .ghost()
                                        .small()
                                        .selected(memories_enabled)
                                        .child(if is_zh {
                                            format!("记忆检索 ({memory_rollout_count})")
                                        } else {
                                            format!("Memories ({memory_rollout_count})")
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_codex_memories(cx);
                                        })),
                                )
                                .child(
                                    Button::new("codex-eco-import-automations")
                                        .ghost()
                                        .small()
                                        .child(self.tr("导入 Codex 自动化", "Import Automations"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.import_codex_automations(cx);
                                        })),
                                )
                                .when(can_migrate_external, |row| {
                                    row.child(
                                        Button::new("codex-eco-migrate-local")
                                            .primary()
                                            .small()
                                            .disabled(busy)
                                            .child(self.tr(
                                                "一键迁移到本地托管",
                                                "Migrate All to Local",
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.migrate_all_codex_ecosystem_to_local(cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("codex-eco-refresh")
                                        .secondary()
                                        .small()
                                        .disabled(busy)
                                        .child(self.tr("刷新", "Refresh"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_codex_ecosystem(cx);
                                        })),
                                ),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(if is_zh {
                            format!(
                                "Shell Env ({shell_env_policy_summary} · {shell_env_tag}) · Model Catalog ({catalog_count} · {catalog_tag}) · Rules (本地托管 {imported_rules_count} / 外部 {external_rules_count}) · 记忆 ({memory_rollout_count} 篇 · {memory_tag})；无 ~/.codex 时所有新安装项均保存在本地托管目录。"
                            )
                        } else {
                            format!(
                                "Shell Env ({shell_env_policy_summary}, {shell_env_tag}) · Model Catalog ({catalog_count}, {catalog_tag}) · Rules (managed {imported_rules_count} / external {external_rules_count}) · Memories ({memory_rollout_count}, {memory_tag}). New installs always stay in local managed storage."
                            )
                        }),
                )
                .when(!self.codex_plugin_notice.is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(c.link))
                            .child(self.codex_plugin_notice.clone()),
                    )
                }),
        );

        if let Some(snap) = snap_opt {
            if !snap.plugins.is_empty() {
                body = body
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(10.))
                            .v_flex()
                            .gap(px(6.))
                            .children(snap.plugins.iter().map(|plugin| {
                                let pid = plugin.id.clone();
                                let pid_for_migrate = pid.clone();
                                let display = plugin
                                    .manifest
                                    .interface
                                    .as_ref()
                                    .and_then(|i| i.display_name.clone())
                                    .unwrap_or_else(|| plugin.name.clone());
                                let raw_desc = plugin
                                    .manifest
                                    .interface
                                    .as_ref()
                                    .and_then(|i| i.short_description.as_deref())
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or(&plugin.manifest.description)
                                    .trim()
                                    .to_string();
                                let cache_key = format!("plugin:{}", plugin.id);
                                let (loc_name, loc_desc) = if raw_desc.is_empty() {
                                    (display.clone(), String::new())
                                } else {
                                    let (n, d) = self.skill_i18n_cache.lookup_or_fallback(
                                        &cache_key,
                                        &display,
                                        &raw_desc,
                                        is_zh,
                                    );
                                    (n.to_string(), d.to_string())
                                };
                                let summary = format!(
                                    "{} · v{} · {} Skills · {} MCP · {} Hooks",
                                    plugin.id,
                                    plugin.version,
                                    plugin.skills.len(),
                                    plugin.mcp_servers.len(),
                                    plugin.hooks.len()
                                );
                                let is_enabled = snap.is_plugin_effectively_enabled(
                                    plugin,
                                    &self.preferences.codex_plugin_overrides,
                                );

                                let action_el = match &plugin.compatibility {
                                    pi_agent_core::CodexPluginCompatibility::HostPrivateReplaced {
                                        native_alternative,
                                        ..
                                    } => div()
                                        .px(px(8.))
                                        .py(px(3.))
                                        .rounded(px(6.))
                                        .bg(rgba(c.shortcut_bg))
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(if is_zh {
                                            format!("原生替代: {native_alternative}")
                                        } else {
                                            format!("Native: {native_alternative}")
                                        })
                                        .into_any_element(),
                                    pi_agent_core::CodexPluginCompatibility::PartialConnectorFallback {
                                        ..
                                    } => div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .px(px(6.))
                                                .py(px(2.))
                                                .rounded(px(6.))
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(self.tr("MCP/Skills 可用", "MCP/Skills Ready")),
                                        )
                                        .child(
                                            Button::new(format!("codex-plug-toggle-{}", pid))
                                                .secondary()
                                                .small()
                                                .child(if is_enabled {
                                                    self.tr("已启用", "Enabled")
                                                } else {
                                                    self.tr("已停用", "Disabled")
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_codex_plugin(&pid, cx);
                                                })),
                                        )
                                        .into_any_element(),
                                    pi_agent_core::CodexPluginCompatibility::Native => {
                                        Button::new(format!("codex-plug-toggle-{}", pid))
                                            .secondary()
                                            .small()
                                            .child(if is_enabled {
                                                self.tr("已启用", "Enabled")
                                            } else {
                                                self.tr("已停用", "Disabled")
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_codex_plugin(&pid, cx);
                                            }))
                                            .into_any_element()
                                    }
                                };

                                let is_managed_local = plugin.source
                                    == pi_agent_core::CodexPluginSource::ManagedLocal;
                                let is_private_host = matches!(
                                    plugin.compatibility,
                                    pi_agent_core::CodexPluginCompatibility::HostPrivateReplaced { .. }
                                );
                                let source_badge = div()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(6.))
                                    .bg(rgba(if is_managed_local {
                                        c.card_bg
                                    } else {
                                        c.shortcut_bg
                                    }))
                                    .text_size(px(10.))
                                    .text_color(if is_managed_local {
                                        rgb(c.accent_green)
                                    } else {
                                        rgba(c.foreground_subtle)
                                    })
                                    .child(if is_managed_local {
                                        self.tr("已本地托管", "Managed Local")
                                    } else {
                                        self.tr("来自 ~/.codex（外部引用）", "External (~/.codex)")
                                    });

                                div()
                                    .p(px(8.))
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(rgba(c.settings_border))
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .v_flex()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(
                                                        div()
                                                            .text_size(self.ui_text(13.))
                                                            .font_medium()
                                                            .text_color(rgb(c.text_primary))
                                                            .child(loc_name),
                                                    )
                                                    .child(source_badge),
                                            )
                                            .when(!loc_desc.is_empty(), |col| {
                                                col.child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .truncate()
                                                        .child(loc_desc),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(rgba(c.foreground_subtlest))
                                                    .truncate()
                                                    .child(summary),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .when(!is_managed_local && !is_private_host, |row| {
                                                row.child(
                                                    Button::new(format!(
                                                        "codex-plug-migrate-{}",
                                                        pid_for_migrate
                                                    ))
                                                    .ghost()
                                                    .small()
                                                    .disabled(busy)
                                                    .child(self.tr("托管到本地", "Copy Local"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.migrate_single_codex_plugin_to_local(
                                                            &pid_for_migrate,
                                                            cx,
                                                        );
                                                    })),
                                                )
                                            })
                                            .child(action_el),
                                    )
                            })),
                    );
            }

            if !snap.marketplaces.is_empty() {
                body = body
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(10.))
                            .v_flex()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr("已配置的 Codex 插件源 (Marketplaces)", "Configured Codex Marketplaces")),
                            )
                            .children(snap.marketplaces.iter().map(|mp| {
                                let mp_name = mp.name.clone();
                                let is_git = mp.source_type
                                    == pi_agent_core::CodexMarketplaceSourceType::Git;
                                let mp_origin_tag = if mp.source_origin
                                    == pi_agent_core::CodexPluginSource::ManagedLocal
                                {
                                    self.tr("本地托管", "Local")
                                } else {
                                    self.tr("外部 ~/.codex", "External ~/.codex")
                                };
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(11.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .truncate()
                                            .child(format!(
                                                "{} ({mp_origin_tag}) — {}",
                                                mp.name, mp.source
                                            )),
                                    )
                                    .when(is_git, |row| {
                                        row.child(
                                            Button::new(format!("codex-mp-sync-{}", mp_name))
                                                .ghost()
                                                .small()
                                                .disabled(busy)
                                                .child(self.tr("同步更新", "Sync"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.sync_codex_marketplace(&mp_name, cx);
                                                })),
                                        )
                                    })
                            })),
                    );
            }
        }

        body.child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .h_flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.codex_marketplace_url_input)),
                    )
                    .child(
                        Button::new("codex-mp-install-url")
                            .primary()
                            .small()
                            .disabled(busy)
                            .child(self.tr("安装 Git 插件源", "Install Git Marketplace"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.install_codex_marketplace_from_input(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn doc_cache_and_pins_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.doc_cache_busy;
        let docs = self.cached_docs.clone();
        let pins = self.project_overrides.pinned_files.clone();
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(self.ui_text(14.))
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(self.tr(
                                "本地文档缓存 (@docs / @doc:<slug>) 与固定上下文文件",
                                "Local Web Docs Cache (@docs) & Pinned Context Files",
                            )),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr(
                                "抓取并清洗官方技术文档缓存在本地，发送消息时通过 @docs 或 @doc:<slug> 直接注入上下文；固定文件会在每次对话时自动附带。",
                                "Fetch and cache technical docs locally for @docs / @doc:<slug> mentions; pinned workspace files are always included in prompts.",
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(8.))
                            .items_center()
                            .child(div().flex_1().child(Input::new(&self.doc_url_input)))
                            .child(div().w(px(140.)).child(Input::new(&self.doc_slug_input)))
                            .child(
                                Button::new("fetch-doc-cache-btn")
                                    .primary()
                                    .small()
                                    .disabled(busy)
                                    .child(self.tr("抓取并缓存", "Fetch & Cache"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.fetch_and_cache_doc_from_input(window, cx);
                                    })),
                            ),
                    )
                    .children(docs.into_iter().map(|doc| {
                        let del_slug = doc.slug.clone();
                        div()
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgba(c.settings_border))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .v_flex()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(c.text_primary))
                                            .truncate()
                                            .child(format!(
                                                "@doc:{} · {} ({} chars)",
                                                doc.slug, doc.title, doc.char_count
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .truncate()
                                            .child(doc.url),
                                    ),
                            )
                            .child(
                                Button::new(format!("del-doc-{}", doc.slug))
                                    .ghost()
                                    .small()
                                    .child(self.tr("删除", "Delete"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_cached_doc_entry(&del_slug, cx);
                                    })),
                            )
                    }))
                    .when(!pins.is_empty(), |col| {
                        col.child(
                            div()
                                .pt(px(6.))
                                .v_flex()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_medium()
                                        .text_color(rgb(c.text_primary))
                                        .child(format!(
                                            "{} ({})",
                                            self.tr("已固定的工作区上下文文件", "Pinned Workspace Files"),
                                            pins.len()
                                        )),
                                )
                                .children(pins.into_iter().map(|rel| {
                                    let unpin = rel.clone();
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .px(px(8.))
                                        .py(px(4.))
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(rgba(c.settings_border))
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(rel),
                                        )
                                        .child(
                                            Button::new(format!("unpin-cfg-{unpin}"))
                                                .ghost()
                                                .small()
                                                .child(self.tr("取消固定", "Unpin"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_pin_workspace_file(
                                                        unpin.clone(),
                                                        cx,
                                                    );
                                                })),
                                        )
                                })),
                        )
                    })
                    .when(!self.doc_cache_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.doc_cache_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn chrome_cdp_bridge_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let launch_hint = pi_agent_core::chrome_debug_launch_command(9222);
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr(
                                                "Chrome 已登录会话桥接 (本地 CDP & 伴侣扩展)",
                                                "Chrome Logged-In Session Bridge (Local CDP & Extension)",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr(
                                                "复用你已登录状态与 Cookies 的 Chrome Profile；可点击启动专用调试实例，或在 chrome://extensions 加载 plugins/chrome-session-bridge。",
                                                "Reuse an authenticated Chrome profile via localhost CDP, or load plugins/chrome-session-bridge in chrome://extensions.",
                                            )),
                                    ),
                            )
                            .child(
                                Button::new("chrome-cdp-launch-btn")
                                    .primary()
                                    .small()
                                    .child(self.tr("启动调试 Chrome (:9222)", "Launch Chrome (:9222)"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.launch_chrome_cdp_browser(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(6.))
                            .items_center()
                            .child(div().flex_1().child(Input::new(&self.browser_cdp_url_input)))
                            .child(
                                Button::new("chrome-cdp-save-btn")
                                    .secondary()
                                    .small()
                                    .child(self.tr("保存", "Save"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_browser_cdp_url(cx);
                                    })),
                            )
                            .child(
                                Button::new("chrome-cdp-probe-btn")
                                    .ghost()
                                    .small()
                                    .child(self.tr("探测标签页", "Probe Tabs"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.test_chrome_cdp_bridge(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgba(c.foreground_subtlest))
                            .truncate()
                            .child(format!("CLI: {launch_hint}")),
                    )
                    .when(!self.browser_cdp_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.browser_cdp_notice.clone()),
                        )
                    })
                    .when_some(self.browser_cdp_probe.as_ref(), |col, probe| {
                        col.children(probe.tabs.iter().take(6).map(|tab| {
                            div()
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .bg(rgba(c.card_user_bg))
                                .text_size(px(11.))
                                .truncate()
                                .child(format!("{} — {}", tab.title, tab.url))
                        }))
                    }),
            )
            .into_any_element()
    }

    fn direct_remote_bridge_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let enabled = self.preferences.direct_remote.enabled;
        let mode_label = self.preferences.direct_remote.mode.label();
        let busy = self.direct_remote_busy;
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "SSH / DevContainer 轻量化直连（免装服务端）",
                                        "Direct SSH / Docker DevContainer Bridge",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "无需部署 daemon，直接复用系统 `ssh` 或运行中的 `docker exec` 容器执行命令与读写代码。",
                                        "Reuse local `ssh` or `docker exec` directly without deploying any daemon server.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                Button::new("direct-remote-mode-btn")
                                    .ghost()
                                    .small()
                                    .child(mode_label)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_direct_remote_mode(cx);
                                    })),
                            )
                            .child(SettingsSwitch::new(
                                "direct-remote-enable-btn",
                                enabled,
                                self.preferences.reduced_motion,
                                self.tr("启用远程直连", "Enable direct remote").into(),
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_direct_remote_enabled(cx);
                                }),
                            )),
                    ),
            )
            .when_some(self.detected_devcontainer.clone(), |card, spec| {
                let title = spec.name.clone().unwrap_or_else(|| "DevContainer".into());
                let source = spec
                    .image
                    .clone()
                    .or_else(|| spec.dockerfile.clone())
                    .unwrap_or_else(|| "default image".into());
                let dc_busy = self.devcontainer_busy;
                card.child(div().h(px(1.)).bg(rgba(c.settings_border))).child(
                    div()
                        .px(px(16.))
                        .py(px(10.))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(self.ui_text(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(format!(
                                    "{}: {title} ({source} -> {})",
                                    self.tr("检测到 DevContainer", "Detected DevContainer"),
                                    spec.workspace_folder
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .child(
                                    Button::new("settings-dc-start")
                                        .primary()
                                        .xsmall()
                                        .disabled(dc_busy)
                                        .child(self.tr("启动并挂载", "Start & Attach"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_devcontainer_action(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("settings-dc-stop")
                                        .ghost()
                                        .xsmall()
                                        .disabled(dc_busy)
                                        .child(self.tr("停止", "Stop"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.stop_devcontainer_action(cx);
                                        })),
                                ),
                        ),
                )
            })
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .gap(px(8.))
                            .child(div().flex_1().child(labeled_input(
                                self.tr("主机或容器名", "Host / Container"),
                                &self.direct_remote_target_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(div().flex_1().child(labeled_input(
                                self.tr("远程工作目录", "Remote Directory"),
                                &self.direct_remote_dir_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            ))),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(8.))
                            .items_end()
                            .child(div().w(px(90.)).child(labeled_input(
                                self.tr("端口", "Port"),
                                &self.direct_remote_port_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(div().flex_1().child(labeled_input(
                                self.tr("SSH 密钥路径", "SSH Key Path"),
                                &self.direct_remote_key_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(
                                Button::new("direct-remote-save-btn")
                                    .secondary()
                                    .small()
                                    .h(px(32.))
                                    .child(self.tr("保存", "Save"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_direct_remote_settings(cx);
                                    })),
                            )
                            .child(
                                Button::new("direct-remote-test-btn")
                                    .primary()
                                    .small()
                                    .h(px(32.))
                                    .disabled(busy)
                                    .child(self.tr("测试连通性", "Test Connection"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.test_direct_remote_action(cx);
                                    })),
                            ),
                    )
                    .when(!self.direct_remote_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.direct_remote_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn optional_plugins_and_remote_sandbox_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let catalog = pi_agent_core::builtin_plugin_catalog();
        let plugin_installed = self
            .preferences
            .installed_plugins
            .iter()
            .find(|p| p.id == pi_agent_core::REMOTE_SANDBOX_PLUGIN_ID)
            .cloned();
        let plugin_enabled = plugin_installed.as_ref().is_some_and(|p| p.enabled);
        let allow_net = self.preferences.remote_sandbox.allow_network;
        let busy = self.remote_busy;

        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(self.ui_text(14.))
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(self.tr(
                                "可选插件扩展（按需下载安装）",
                                "Optional Extension Plugins (On-Demand Install)",
                            )),
                    )
                    .children(catalog.into_iter().map(|item| {
                        let pid_install = item.id.clone();
                        let pid_toggle = item.id.clone();
                        let pid_remove = item.id.clone();
                        let installed = self
                            .preferences
                            .installed_plugins
                            .iter()
                            .find(|p| p.id == item.id)
                            .cloned();
                        let title = if is_zh { item.name_zh } else { item.name };
                        let desc = if is_zh {
                            item.description_zh
                        } else {
                            item.description
                        };
                        div()
                            .p(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(c.settings_border))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(13.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(format!("{title} (v{})", item.version)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(desc),
                                    ),
                            )
                            .child(match installed {
                                None => Button::new(format!("install-plugin-{}", item.id))
                                    .primary()
                                    .small()
                                    .disabled(busy)
                                    .child(self.tr("下载并安装", "Install"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.install_optional_plugin(&pid_install, cx);
                                    }))
                                    .into_any_element(),
                                Some(st) => div()
                                    .h_flex()
                                    .gap(px(6.))
                                    .child(
                                        Button::new(format!("toggle-plugin-{}", item.id))
                                            .secondary()
                                            .small()
                                            .child(if st.enabled {
                                                self.tr("已启用", "Enabled")
                                            } else {
                                                self.tr("已停用", "Disabled")
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_optional_plugin(&pid_toggle, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("uninstall-plugin-{}", item.id))
                                            .ghost()
                                            .small()
                                            .child(self.tr("卸载", "Uninstall"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.uninstall_optional_plugin(&pid_remove, cx);
                                            })),
                                    )
                                    .into_any_element(),
                            })
                    })),
            )
            .when(plugin_enabled, |col| {
                col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .v_flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "自托管远程容器服务端配置 (codex-sandbox-daemon)",
                                        "Self-Hosted Remote Sandbox Server (codex-sandbox-daemon)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "服务端运行示例：docker compose -f crates/codex-sandbox-daemon/docker-compose.yml up -d 或 cargo run -p codex-sandbox-daemon",
                                        "Start server with: docker compose -f crates/codex-sandbox-daemon/docker-compose.yml up -d or cargo run -p codex-sandbox-daemon",
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(8.))
                                    .child(div().flex_1().child(labeled_input(
                                        self.tr("服务端地址", "Daemon Endpoint"),
                                        &self.remote_endpoint_input,
                                        self.ui_text(14.),
                                        self.ui_text(12.),
                                        c,
                                        self.preferences.reduced_motion,
                                    )))
                                    .child(div().flex_1().child(labeled_input(
                                        self.tr("访问令牌", "Bearer Token"),
                                        &self.remote_token_input,
                                        self.ui_text(14.),
                                        self.ui_text(12.),
                                        c,
                                        self.preferences.reduced_motion,
                                    ))),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(8.))
                                    .child(div().flex_1().child(labeled_input(
                                        self.tr("容器镜像", "Container Image"),
                                        &self.remote_image_input,
                                        self.ui_text(14.),
                                        self.ui_text(12.),
                                        c,
                                        self.preferences.reduced_motion,
                                    )))
                                    .child(div().flex_1().child(labeled_input(
                                        self.tr("代码仓库地址", "Git Repository URL"),
                                        &self.remote_repo_input,
                                        self.ui_text(14.),
                                        self.ui_text(12.),
                                        c,
                                        self.preferences.reduced_motion,
                                    ))),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(self.ui_text(12.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(self.tr("容器联网", "Container Net")),
                                            )
                                            .child(SettingsSwitch::new(
                                                "remote-net-toggle",
                                                allow_net,
                                                self.preferences.reduced_motion,
                                                self.tr("容器联网", "Container Network").into(),
                                                cx.listener(|this, _, _, cx| {
                                                    this.toggle_remote_sandbox_network(cx);
                                                }),
                                            )),
                                    )
                                    .child(
                                        Button::new("remote-save-btn")
                                            .secondary()
                                            .small()
                                            .child(self.tr("保存配置", "Save"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_remote_sandbox_settings(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("remote-test-btn")
                                            .secondary()
                                            .small()
                                            .disabled(busy)
                                            .child(self.tr("测试连接 / 刷新", "Test & Refresh"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.test_remote_sandbox_connection(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("remote-launch-btn")
                                            .primary()
                                            .small()
                                            .disabled(busy)
                                            .child(self.tr("新建远程沙箱会话", "New Remote Thread"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.new_remote_sandbox_conversation(
                                                    None,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .when(!self.remote_sandboxes.is_empty(), |box_col| {
                                box_col.child(
                                    div()
                                        .v_flex()
                                        .gap(px(4.))
                                        .children(self.remote_sandboxes.iter().map(|sb| {
                                            let destroy_id = sb.id.clone();
                                            div()
                                                .px(px(8.))
                                                .py(px(6.))
                                                .rounded(px(6.))
                                                .border_1()
                                                .border_color(rgba(c.settings_border))
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(format!(
                                                            "{} · {} ({}) [{}]",
                                                            sb.id, sb.image, sb.runtime, sb.status
                                                        )),
                                                )
                                                .child(
                                                    Button::new(format!("destroy-sb-{}", sb.id))
                                                        .ghost()
                                                        .small()
                                                        .child(self.tr("销毁", "Destroy"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.destroy_remote_sandbox_entry(
                                                                destroy_id.clone(),
                                                                cx,
                                                            );
                                                        })),
                                                )
                                        })),
                                )
                            }),
                    )
            })
            .when(!self.remote_notice.is_empty(), |col| {
                col.child(
                    div()
                        .px(px(16.))
                        .pb(px(10.))
                        .text_size(px(11.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.remote_notice.clone()),
                )
            })
            .into_any_element()
    }

    fn custom_prompts_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let prompts = self.custom_prompts.clone();
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "自定义斜杠命令模板 (.codex/prompts/*.md)",
                                        "Custom Slash Prompt Templates (.codex/prompts/*.md)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "在输入框中输入 `/命令名 参数` 自动展开执行（支持 $ARGUMENTS）。",
                                        "Invoke `/name args` directly in composer ($ARGUMENTS supported).",
                                    )),
                            ),
                    )
                    .child(
                        Button::new("toggle-custom-prompt-form-btn")
                            .secondary()
                            .small()
                            .child(if self.custom_prompt_form_open {
                                self.tr("收起", "Close")
                            } else {
                                self.tr("+ 新建模板", "+ New Template")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.custom_prompt_form_open = !this.custom_prompt_form_open;
                                cx.notify();
                            })),
                    ),
            )
            .when(self.custom_prompt_form_open, |col| {
                col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .v_flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(8.))
                                    .child(div().w(px(160.)).child(labeled_input(
                                        self.tr("命令名", "Command Name"),
                                        &self.prompt_name_input,
                                        self.ui_text(14.),
                                        self.ui_text(12.),
                                        c,
                                        self.preferences.reduced_motion,
                                    )))
                                    .child(div().flex_1().child(labeled_input(
                                        self.tr("简短描述", "Description"),
                                        &self.prompt_desc_input,
                                        self.ui_text(14.),
                                        self.ui_text(12.),
                                        c,
                                        self.preferences.reduced_motion,
                                    ))),
                            )
                            .child(Textarea::new(&self.prompt_body_input))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        Button::new("save-custom-prompt-btn")
                                            .primary()
                                            .small()
                                            .child(self.tr("保存命令模板", "Save Prompt"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.save_custom_prompt_from_form(window, cx);
                                            })),
                                    )
                                    .when(!self.prompt_notice.is_empty(), |r| {
                                        r.child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(self.prompt_notice.clone()),
                                        )
                                    }),
                            ),
                    )
            })
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(if prompts.is_empty() {
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .text_size(self.ui_text(12.))
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr(
                        "暂无自定义斜杠命令模板，点击右上角「+ 新建模板」添加。",
                        "No custom slash templates yet. Click + New Template above to add one.",
                    ))
            } else {
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .v_flex()
                    .gap(px(6.))
                    .children(prompts.into_iter().map(|tmpl| {
                        let p_del = tmpl.path.clone();
                        div()
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgba(c.settings_border))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .v_flex()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(format!(
                                                "/{} · {}",
                                                tmpl.name,
                                                tmpl.localized_description(is_zh)
                                            )),
                                    ),
                            )
                            .child(
                                Button::new(format!("del-prompt-{}", tmpl.name))
                                    .ghost()
                                    .small()
                                    .child(self.tr("删除", "Delete"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_custom_prompt_entry(p_del.clone(), cx);
                                    })),
                            )
                    }))
            })
            .into_any_element()
    }

    fn voice_and_tts_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let tts = self.preferences.tts_on_completion;
        let downloading = self.voice_download_busy;
        let presets = pi_agent_core::voice_models::builtin_whisper_presets();
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "本地语音识别 (Whisper) 与任务完成语音播报",
                                        "Local Whisper Voice & OS Completion TTS",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "支持配置 whisper-cli / 模型路径、下载 GGML 模型以及开启系统完成播报。",
                                        "Configure whisper-cli/model paths, download GGML models, and toggle OS TTS summary.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("完成播报", "TTS")),
                            )
                            .child(SettingsSwitch::new(
                                "tts-completion-toggle",
                                tts,
                                self.preferences.reduced_motion,
                                self.tr("任务完成语音播报", "TTS on completion").into(),
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_tts_on_completion(cx);
                                }),
                            )),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("轻量提示音", "Chime Sound")),
                            )
                            .child(SettingsSwitch::new(
                                "chime-sound-toggle",
                                self.preferences.sound_chime_enabled,
                                self.preferences.reduced_motion,
                                self.tr("完成/审批轻量提示音", "Notification chimes").into(),
                                cx.listener(|this, checked: &bool, _, cx| {
                                    this.preferences.sound_chime_enabled = *checked;
                                    this.schedule_save(cx);
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("Quick Ask 全局热键 (⌘⇧Space)", "Quick Ask Hotkey")),
                            )
                            .child(SettingsSwitch::new(
                                "quick-ask-hotkey-toggle",
                                self.preferences.quick_ask_hotkey_enabled,
                                self.preferences.reduced_motion,
                                self.tr("Quick Ask 快捷键", "Quick Ask hotkey").into(),
                                cx.listener(|this, checked: &bool, _, cx| {
                                    this.preferences.quick_ask_hotkey_enabled = *checked;
                                    this.schedule_save(cx);
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("语音按住说话 (⌥⇧V)", "Voice Push-to-Talk")),
                            )
                            .child(SettingsSwitch::new(
                                "voice-ptt-hotkey-toggle",
                                self.preferences.voice_ptt_hotkey_enabled,
                                self.preferences.reduced_motion,
                                self.tr("语音 PTT 热键", "Voice PTT hotkey").into(),
                                cx.listener(|this, checked: &bool, _, cx| {
                                    this.preferences.voice_ptt_hotkey_enabled = *checked;
                                    this.schedule_save(cx);
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("系统菜单栏托盘图标", "Native Menu Bar Tray")),
                            )
                            .child(SettingsSwitch::new(
                                "native-tray-toggle",
                                self.preferences.native_tray_enabled,
                                self.preferences.reduced_motion,
                                self.tr("系统菜单栏常驻托盘", "Native Menu Bar Tray").into(),
                                cx.listener(|this, checked: &bool, _, cx| {
                                    this.toggle_native_tray_action(*checked, cx);
                                }),
                            )),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .gap(px(8.))
                            .child(div().flex_1().child(labeled_input(
                                "whisper-cli Path",
                                &self.voice_cli_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(div().w(px(120.)).child(labeled_input(
                                self.tr("语言", "Language"),
                                &self.voice_lang_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            ))),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(8.))
                            .items_end()
                            .child(div().flex_1().child(labeled_input(
                                self.tr("GGML 模型路径", "GGML Model Path"),
                                &self.voice_model_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(
                                Button::new("voice-save-btn")
                                    .primary()
                                    .small()
                                    .h(px(32.))
                                    .child(self.tr("保存语音设置", "Save Voice"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_voice_settings(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .children(presets.into_iter().map(|preset| {
                                Button::new(format!("dl-whisper-{}", preset.id))
                                    .ghost()
                                    .small()
                                    .disabled(downloading)
                                    .child(format!("↓ {} ({})", preset.id, preset.size_hint))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.download_whisper_model_preset(preset.id, window, cx);
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded(px(6.))
                                    .bg(rgba(if self.whisper_status.found {
                                        c.card_user_bg
                                    } else {
                                        c.destructive_surface
                                    }))
                                    .text_size(px(11.))
                                    .text_color(rgb(if self.whisper_status.found {
                                        c.accent_green
                                    } else {
                                        c.workflow_error
                                    }))
                                    .child(if let Some(p) = &self.whisper_status.resolved_path {
                                        format!("whisper-cli Ready: {}", p.display())
                                    } else {
                                        format!(
                                            "whisper-cli Missing — {}",
                                            self.whisper_status.install_hint
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(4.))
                                    .child(
                                        Button::new("whisper-redetect-btn")
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("重新检测", "Re-detect"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.refresh_whisper_status_action(cx);
                                            })),
                                    )
                                    .when(
                                        !self.whisper_status.found
                                            && self.whisper_status.brew_available,
                                        |row| {
                                            row.child(
                                                Button::new("whisper-brew-install-btn")
                                                    .primary()
                                                    .xsmall()
                                                    .child("Homebrew Install")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.install_whisper_cli_brew_action(cx);
                                                    })),
                                            )
                                        },
                                    ),
                            ),
                    )
                    .when(!self.voice_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.voice_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn subagents_settings(&self, _narrow: bool, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let home = pi_agent_core::workspace_context::user_home_dir();
        let extra_agent_dirs = self.active_plugin_agent_dirs();
        let (profiles, diagnostics) =
            pi_agent_core::workspace_context::discover_subagent_profiles_with_extra_dirs(
                &self.workspace_dir,
                home.as_deref(),
                &extra_agent_dirs,
            );
        div()
            .v_flex()
            .gap(px(16.))
            .child(
                div()
                    .text_size(self.ui_text(13.))
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr(
                        "子代理支持工作区内并行只读检查（90 秒时限）。在输入框输入 `@agent:角色名` 即可定向加载。",
                        "Subagents inspect the workspace in parallel (90s limit). Mention `@agent:<name>` in composer to invoke.",
                    )),
            )
            .child(
                card(c)
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .child(format!(
                                        "{} ({})",
                                        self.tr("子代理配置 (.agents/agents/*.md)", "Subagent Profiles (.agents/agents/*.md)"),
                                        profiles.len()
                                    )),
                            )
                            .child(
                                Button::new("toggle-subagent-form-btn")
                                    .secondary()
                                    .small()
                                    .child(if self.subagent_form_open {
                                        self.tr("收起", "Close")
                                    } else {
                                        self.tr("+ 新建子代理", "+ New Subagent")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.subagent_form_open = !this.subagent_form_open;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(self.subagent_form_open, |col| {
                        col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                            .child(
                                div()
                                    .px(px(16.))
                                    .py(px(12.))
                                    .v_flex()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .flex_wrap()
                                            .gap(px(8.))
                                            .child(div().w(px(150.)).child(labeled_input(
                                                self.tr("角色名", "Name"),
                                                &self.subagent_name_input,
                                                self.ui_text(14.),
                                                self.ui_text(12.),
                                                c,
                                                self.preferences.reduced_motion,
                                            )))
                                            .child(div().flex_1().min_w(px(160.)).child(labeled_input(
                                                self.tr("职责描述", "Description"),
                                                &self.subagent_desc_input,
                                                self.ui_text(14.),
                                                self.ui_text(12.),
                                                c,
                                                self.preferences.reduced_motion,
                                            )))
                                            .child(div().w(px(180.)).child(labeled_input(
                                                self.tr("允许工具 (逗号分隔)", "Allowed Tools"),
                                                &self.subagent_tools_input,
                                                self.ui_text(14.),
                                                self.ui_text(12.),
                                                c,
                                                self.preferences.reduced_motion,
                                            ))),
                                    )
                                    .child(Textarea::new(&self.subagent_prompt_input))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                Button::new("save-subagent-profile-btn")
                                                    .primary()
                                                    .small()
                                                    .child(self.tr("保存子代理配置", "Save Subagent"))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.save_subagent_profile_from_form(window, cx);
                                                    })),
                                            )
                                            .when(!self.subagent_notice.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(self.subagent_notice.clone()),
                                                )
                                            }),
                                    ),
                            )
                    })
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(if profiles.is_empty() {
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr(
                                "未发现自定义子代理配置，点击右上角「+ 新建子代理」添加。",
                                "No custom subagent profiles yet. Click + New Subagent above to create one.",
                            ))
                            .into_any_element()
                    } else {
                        div()
                            .v_flex()
                            .children(profiles.into_iter().enumerate().map(|(idx, profile)| {
                                let scope = match profile.source {
                                    pi_agent_core::workspace_context::ProfileSource::Project => {
                                        self.tr("项目", "Project")
                                    }
                                    pi_agent_core::workspace_context::ProfileSource::User => {
                                        self.tr("用户", "User")
                                    }
                                };
                                div()
                                    .v_flex()
                                    .px(px(16.))
                                    .py(px(12.))
                                    .gap(px(4.))
                                    .when(idx > 0, |row| {
                                        row.border_t_1().border_color(rgba(c.settings_border))
                                    })
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .text_size(self.ui_text(14.))
                                                    .font_medium()
                                                    .child(profile.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .gap(px(6.))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(self.ui_text(12.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(format!("@agent:{} · {scope}", profile.name)),
                                                    )
                                                    .when_some(profile.path.clone(), |r, path_del| {
                                                        r.child(
                                                            Button::new(format!("del-subagent-{idx}"))
                                                                .ghost()
                                                                .xsmall()
                                                                .child(self.tr("删除", "Delete"))
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.delete_subagent_profile_entry(
                                                                        path_del.clone(),
                                                                        cx,
                                                                    );
                                                                })),
                                                        )
                                                    }),
                                            ),
                                    )
                                    .child(settings_caption(
                                        profile
                                            .localized_description(
                                                self.language == Language::Chinese,
                                            )
                                            .to_string(),
                                        self.ui_text(14.),
                                        c,
                                    ))
                            }))
                            .into_any_element()
                    })
                    .when(!diagnostics.is_empty(), |col| {
                        col.child(
                            div()
                                .px(px(16.))
                                .pb(px(10.))
                                .text_size(self.ui_text(12.))
                                .text_color(rgb(c.workflow_error))
                                .child(
                                    diagnostics
                                        .into_iter()
                                        .map(|d| d.message)
                                        .collect::<Vec<_>>()
                                        .join(" · "),
                                ),
                        )
                    }),
            )
            .child(self.custom_prompts_card(c, cx))
            .into_any_element()
    }

    fn skills_settings(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t();
        let chinese = self.language == Language::Chinese;
        let skills: Vec<_> = self.skill_registry.all().to_vec();
        let count = skills.len();
        let untranslated_count = crate::skill_i18n::count_untranslated(&skills, &self.skill_i18n_cache);
        div()
            .v_flex()
            .gap(px(16.))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .h(px(28.))
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .child(t.skills_all_section),
                            )
                            .child(
                                settings_caption(count.to_string(), self.ui_text(14.), c),
                            ),
                    )
                    .when(untranslated_count > 0 || self.skill_translate_busy, |row| {
                        let label = if self.skill_translate_busy {
                            t.skills_translating_btn.to_string()
                        } else {
                            format!("{} ({untranslated_count})", t.skills_translate_btn)
                        };
                        row.child(
                            Button::new("settings-translate-skills-btn")
                                .secondary()
                                .small()
                                .disabled(self.skill_translate_busy)
                                .child(label)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.translate_skills(None, cx);
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(self.ui_text(14.))
                    .line_height(px(24.))
                    .text_color(rgba(c.foreground_subtle))
                    .child(t.skills_settings_desc),
            )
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
            .child(
                div()
                    .v_flex()
                    .rounded(px(12.))
                    .overflow_hidden()
                    .bg(rgba(c.card_user_bg))
                    .children(skills.into_iter().enumerate().map(|(index, skill)| {
                        let name = skill.localized_name(chinese).to_string();
                        let description = skill.localized_description(chinese).to_string();
                        let source_badge = self.skill_source_label(&skill);
                        let prompt = format!(
                            "{}\n\n{}",
                            skill.localized_instructions(chinese),
                            t.skills_task_prompt_prefix
                        );
                        let detail = skill.clone();
                        div()
                            .h_flex()
                            .items_center()
                            .min_w_0()
                            .gap(px(12.))
                            .px(px(16.))
                            .py(px(12.))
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
                                Button::new(format!("settings-skill-{}", skill.id))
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
                                                            .text_size(self.ui_text(14.))
                                                            .font_medium()
                                                            .child(name),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .px(px(6.))
                                                            .py(px(1.))
                                                            .rounded(px(6.))
                                                            .bg(rgba(c.shortcut_bg))
                                                            .text_size(px(10.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(source_badge),
                                                    ),
                                            )
                                            .child(
                                                settings_caption(
                                                    description,
                                                    self.ui_text(14.),
                                                    c,
                                                )
                                                .truncate(),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_skill_detail(&detail, window, cx);
                                    })),
                            )
                                .child(
                                    SettingsCommand::new(
                                        format!("settings-use-{}", skill.id),
                                        settings_secondary_button(
                                            format!("settings-use-{}", skill.id),
                                            t.skills_use_in_task,
                                            Glyph::Plus,
                                            self.ui_text(14.),
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let prompt = prompt.clone();
                                            this.show_settings = false;
                                            this.selected_nav = "chat";
                                            this.input_state.update(cx, |input, cx| {
                                                input.set_value(prompt.clone(), window, cx)
                                            });
                                            this.drafts.insert(this.session.id.clone(), prompt);
                                            this.persist_active_session();
                                            this.focus_composer(window, cx);
                                        })),
                                        CommandKind::Neutral,
                                        c,
                                        self.preferences.reduced_motion,
                                    )
                                    .disabled(self.is_executing),
                                )
                                .child({
                                    let eval_id = skill.id.clone();
                                    let active_eval = self.skill_eval_target_id == eval_id;
                                    Button::new(format!("settings-eval-sel-{}", skill.id))
                                        .ghost()
                                        .xsmall()
                                        .selected(active_eval)
                                        .child("Eval")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.select_skill_eval_target_action(
                                                eval_id.clone(),
                                                cx,
                                            );
                                        }))
                                })
                    })),
            )
            .child({
                let target_id = self.skill_eval_target_id.clone();
                let report = self.skill_eval_report.clone();
                card(c).child(
                    div()
                        .p(px(16.))
                        .v_flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(self.ui_text(14.))
                                        .font_semibold()
                                        .child(format!(
                                            "{} ({})",
                                            self.tr("Skill 触发评测工坊", "Skill Eval Playground"),
                                            if target_id.is_empty() {
                                                "none"
                                            } else {
                                                target_id.as_str()
                                            }
                                        )),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .child(
                                            Button::new("skill-eval-run-trigger")
                                                .primary()
                                                .xsmall()
                                                .disabled(target_id.is_empty())
                                                .child(self.tr("运行触发测试", "Run Trigger Eval"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.run_skill_trigger_eval_action(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("skill-eval-run-ab")
                                                .secondary()
                                                .xsmall()
                                                .disabled(target_id.is_empty() || self.is_executing)
                                                .child(self.tr("实战 A/B 评测", "Run Live A/B"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.run_skill_ab_eval_action(cx);
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            div().h(px(88.)).child(
                                gpui_kit::component::input::Textarea::new(&self.skill_eval_input)
                                    .h_full(),
                            ),
                        )
                        .when_some(report, |col, rep| {
                            col.child(
                                div()
                                    .text_size(px(11.))
                                    .font_medium()
                                    .text_color(rgb(c.link))
                                    .child(format!(
                                        "{}: {}/{} passed · Precision {:.0}% · Recall {:.0}%",
                                        rep.skill_id,
                                        rep.passed,
                                        rep.total,
                                        rep.precision * 100.0,
                                        rep.recall * 100.0
                                    )),
                            )
                            .children(rep.cases.into_iter().take(10).map(|case| {
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(px(11.))
                                    .child(
                                        div()
                                            .font_semibold()
                                            .text_color(if case.passed {
                                                rgb(c.accent_green)
                                            } else {
                                                rgb(c.workflow_error)
                                            })
                                            .child(if case.passed { "PASS" } else { "FAIL" }),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .child(format!(
                                                "{} (exp={} got={} {:.2} · {})",
                                                case.prompt,
                                                case.expect_triggered,
                                                case.actual_triggered,
                                                case.score,
                                                case.reason
                                            )),
                                    )
                            }))
                        }),
                )
            })
            .into_any_element()
    }

    fn activity_settings(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let usage_sig = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            self.usage_ledger.len().hash(&mut h);
            if let Some(last) = self.usage_ledger.last() {
                last.date.hash(&mut h);
                last.model.hash(&mut h);
                last.input_tokens.hash(&mut h);
                last.output_tokens.hash(&mut h);
            }
            self.session.id.hash(&mut h);
            self.session.messages.len().hash(&mut h);
            self.tokens_used.hash(&mut h);
            self.session_history.len().hash(&mut h);
            self.task_states.len().hash(&mut h);
            h.finish()
        };
        let (usage, total_cost, by_day, by_model, by_project) = {
            let mut cache = self.activity_usage_cache.borrow_mut();
            if let Some((csig, u, cost, d, m, p)) = cache.as_ref().filter(|(sig, ..)| *sig == usage_sig) {
                let _ = csig;
                (u.clone(), *cost, d.clone(), m.clone(), p.clone())
            } else {
                let usage = local_usage(
                    &self.session_history,
                    &self.session,
                    self.task_states
                        .iter()
                        .map(|(id, state)| (id.as_str(), state.tokens)),
                    self.tokens_used,
                );
                let total_cost: f64 = self.usage_ledger.iter().map(|e| e.cost_usd).sum();
                let by_day = desktop_state::summarize_usage_by_day(&self.usage_ledger);
                let by_model = desktop_state::summarize_usage_by_model(&self.usage_ledger);
                let by_project = desktop_state::summarize_usage_by_project(&self.usage_ledger);
                *cache = Some((
                    usage_sig,
                    usage.clone(),
                    total_cost,
                    by_day.clone(),
                    by_model.clone(),
                    by_project.clone(),
                ));
                (usage, total_cost, by_day, by_model, by_project)
            }
        };
        let cost_label = format!("${total_cost:.4}");
        let items = [
            (
                self.tr("累计 Token 数", "Total tokens"),
                usage.tokens.to_string(),
            ),
            (
                self.tr("预估总费用", "Estimated cost"),
                cost_label.as_str().to_string(),
            ),
            (
                self.tr("工具调用", "Tool calls"),
                usage.tool_calls.to_string(),
            ),
            (self.tr("会话", "Sessions"), usage.sessions.to_string()),
        ];

        let render_bucket_card =
            |title: &str, rows: Vec<desktop_state::UsageBucketSummary>| -> AnyElement {
                card(c)
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(10.))
                            .border_b_1()
                            .border_color(rgba(c.settings_border))
                            .text_size(self.ui_text(13.))
                            .font_medium()
                            .child(title.to_string()),
                    )
                    .when(rows.is_empty(), |col| {
                        col.child(
                            div()
                                .px(px(16.))
                                .py(px(10.))
                                .text_size(self.ui_text(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.tr("暂无消费明细记录", "No recorded turns yet")),
                        )
                    })
                    .children(rows.into_iter().take(8).map(|r| {
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .px(px(16.))
                            .py(px(8.))
                            .border_t_1()
                            .border_color(rgba(c.settings_border))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .truncate()
                                    .child(r.label),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(12.))
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(format!(
                                        "{} in / {} out",
                                        compact_token_count(r.input_tokens as usize),
                                        compact_token_count(r.output_tokens as usize)
                                    ))
                                    .child(
                                        div()
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(format!("${:.4}", r.cost_usd)),
                                    ),
                            )
                    }))
                    .into_any_element()
            };

        let primary = cx.theme().primary;
        let font_size = self.ui_text(14.);
        let small_text = self.ui_text(12.);
        let usage_tabs = [
            (0usize, "usage-tab-model", self.tr("按模型", "By Model")),
            (1usize, "usage-tab-project", self.tr("按项目", "By Project")),
            (2usize, "usage-tab-day", self.tr("按日期", "By Day")),
        ];
        let active_bucket = match self.usage_tab {
            1 => render_bucket_card(self.tr("按项目统计", "Usage by Project"), by_project),
            2 => render_bucket_card(self.tr("按日期统计", "Usage by Day"), by_day),
            _ => render_bucket_card(self.tr("按模型统计", "Usage by Model"), by_model),
        };

        div()
            .v_flex()
            .gap(px(16.))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(font_size)
                            .line_height(px(24.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr(
                                "来自本机保存的会话与用量账本。不连接任何私有云端账单接口。",
                                "Computed from local sessions and usage ledger on this machine.",
                            )),
                    )
                    .when(!self.usage_ledger.is_empty(), |row| {
                        row.child(
                            Button::new("reset-usage-ledger")
                                .ghost()
                                .small()
                                .child(self.tr("清空统计账本", "Reset ledger"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.usage_ledger.clear();
                                    this.persist_active_session();
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(usage_strip(
                &items,
                font_size + px(2.),
                font_size,
                c,
            ))
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .children(usage_tabs.into_iter().map(|(idx, id, label)| {
                        chip_button(id, self.usage_tab == idx, label, small_text, primary, c)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.usage_tab = idx;
                                cx.notify();
                            }))
                    })),
            )
            .child(active_bucket)
            .child(self.provider_telemetry_and_search_card(c, cx))
            .child(self.budget_and_model_routing_card(c, cx))
            .child(self.audit_log_card(c, cx))
            .into_any_element()
    }

    fn provider_telemetry_and_search_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tel = self.last_provider_telemetry.clone().unwrap_or_default();
        let req_text = tel
            .requests_remaining
            .map(|r| {
                if let Some(lim) = tel.requests_limit {
                    format!("{r}/{lim}")
                } else {
                    r.to_string()
                }
            })
            .unwrap_or_else(|| "--".into());
        let tok_text = tel
            .tokens_remaining
            .map(|r| {
                if let Some(lim) = tel.tokens_limit {
                    format!("{r}/{lim}")
                } else {
                    r.to_string()
                }
            })
            .unwrap_or_else(|| "--".into());
        let cache_text = match (tel.cached_input_tokens, tel.cache_hit_ratio()) {
            (Some(cached), Some(pct)) => format!("{cached} ({pct:.1}%)"),
            (Some(cached), None) => format!("{cached}"),
            _ => "--".into(),
        };

        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgba(c.settings_border))
                    .text_size(self.ui_text(13.))
                    .font_semibold()
                    .child(self.tr(
                        "上游限流配额、Prompt Cache 与联网搜索后端",
                        "Provider Quotas, Prompt Cache & Web Search Backend",
                    )),
            )
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .h_flex()
                    .flex_wrap()
                    .gap(px(12.))
                    .text_size(px(12.))
                    .child(format!(
                        "{}: {req_text}",
                        self.tr("剩余请求配额", "Req Remaining")
                    ))
                    .child(format!(
                        "{}: {tok_text}",
                        self.tr("剩余 Token 配额", "Token Remaining")
                    ))
                    .child(format!(
                        "{}: {cache_text}",
                        self.tr("Cache 命中", "Prompt Cache Hit")
                    ))
                    .when_some(tel.requests_reset, |row, reset| {
                        row.child(format!("Reset: {reset}"))
                    }),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child("Prompt Cache Retention:"),
                    )
                    .children([("", "Default"), ("in_memory", "in_memory"), ("24h", "24h")].into_iter().map(
                        |(val, lbl)| {
                            let active = self.preferences.prompt_cache_retention == val;
                            let next_val = val.to_string();
                            Button::new(format!("cache-ret-{lbl}"))
                                .ghost()
                                .xsmall()
                                .selected(active)
                                .child(lbl)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.preferences.prompt_cache_retention = next_val.clone();
                                    this.schedule_save(cx);
                                    cx.notify();
                                }))
                        },
                    )),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("web_search 引擎:", "web_search backend:")),
                            )
                            .children(pi_agent_core::WebSearchBackend::ALL.into_iter().map(|b| {
                                let lbl = if self.language == Language::Chinese {
                                    b.label_zh()
                                } else {
                                    b.label_en()
                                };
                                let active = self.preferences.web_search_config.backend == b;
                                Button::new(format!("ws-backend-{b:?}"))
                                    .ghost()
                                    .xsmall()
                                    .selected(active)
                                    .child(lbl)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.preferences.web_search_config.backend = b;
                                        this.schedule_save(cx);
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(6.))
                            .items_end()
                            .child(div().flex_1().child(labeled_input(
                                "SearXNG URL",
                                &self.web_search_searxng_input,
                                self.ui_text(13.),
                                self.ui_text(11.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(div().flex_1().child(labeled_input(
                                "Brave API Key",
                                &self.web_search_brave_input,
                                self.ui_text(13.),
                                self.ui_text(11.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(div().flex_1().child(labeled_input(
                                "Tavily API Key",
                                &self.web_search_tavily_input,
                                self.ui_text(13.),
                                self.ui_text(11.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(
                                Button::new("ws-backend-save")
                                    .secondary()
                                    .small()
                                    .h(px(30.))
                                    .child(self.tr("保存搜索源", "Save"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_web_search_settings(cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn audit_log_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let query = self
            .audit_filter_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let filtered: Vec<_> = self
            .audit_entries
            .iter()
            .filter(|e| {
                if query.is_empty() {
                    true
                } else {
                    e.tool_name.to_lowercase().contains(&query)
                        || e.args_summary.to_lowercase().contains(&query)
                        || e.decision.to_lowercase().contains(&query)
                }
            })
            .take(25)
            .cloned()
            .collect();
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(format!(
                                        "{} ({})",
                                        self.tr("本地工具调用安全审计日志", "Local Tool Execution Audit Log"),
                                        self.audit_entries.len()
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("audit-refresh-btn")
                                            .ghost()
                                            .small()
                                            .child(self.tr("刷新", "Refresh"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.refresh_audit_log_action(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("audit-export-csv-btn")
                                            .secondary()
                                            .small()
                                            .child(self.tr("导出 CSV", "Export CSV"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.export_audit_log_csv_action(cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(Input::new(&self.audit_filter_input).h(px(30.)))
                    .when(!self.audit_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(c.link))
                                .child(self.audit_notice.clone()),
                        )
                    })
                    .when(filtered.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.tr("暂无匹配审计记录", "No matching audit entries")),
                        )
                    })
                    .children(filtered.into_iter().map(|e| {
                        div()
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .bg(rgba(c.card_user_bg))
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_medium()
                                            .text_color(if e.is_error {
                                                rgb(c.workflow_error)
                                            } else {
                                                rgb(c.text_primary)
                                            })
                                            .child(format!(
                                                "{} [{}] · {}ms",
                                                e.tool_name, e.decision, e.duration_ms
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(format!("{} · {}", e.sandbox_mode, e.model)),
                                    ),
                            )
                            .when(!e.args_summary.is_empty(), |row| {
                                row.child(
                                    div()
                                        .text_size(px(11.))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_color(rgba(c.foreground_subtle))
                                        .truncate()
                                        .child(e.args_summary),
                                )
                            })
                    })),
            )
            .into_any_element()
    }

    fn budget_and_model_routing_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let small = self.ui_text(12.);
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(10.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr(
                                                "费用预算护栏与分层模型路由",
                                                "Cost Caps & Tiered Model Routing",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(small)
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr(
                                                "0 或留空表示不限制；可分别为 Subagent、/compact 压缩与摘要路由独立模型。",
                                                "0 or blank disables cap; configure optional dedicated models for Subagents, /compact, and summaries.",
                                            )),
                                    ),
                            )
                            .child(
                                Button::new("save-budget-routing-btn")
                                    .primary()
                                    .small()
                                    .child(self.tr("保存配置", "Save"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_budget_and_routing_settings(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(120.))
                                    .v_flex()
                                    .gap(px(4.))
                                    .child(div().text_size(px(11.)).text_color(rgba(c.foreground_subtle)).child(self.tr("每日上限 (USD)", "Daily Cap (USD)")))
                                    .child(Input::new(&self.budget_daily_input).h(px(30.))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(120.))
                                    .v_flex()
                                    .gap(px(4.))
                                    .child(div().text_size(px(11.)).text_color(rgba(c.foreground_subtle)).child(self.tr("单会话上限 (USD)", "Session Cap (USD)")))
                                    .child(Input::new(&self.budget_session_input).h(px(30.))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(120.))
                                    .v_flex()
                                    .gap(px(4.))
                                    .child(div().text_size(px(11.)).text_color(rgba(c.foreground_subtle)).child(self.tr("自动化上限 (USD)", "Automation Cap (USD)")))
                                    .child(Input::new(&self.budget_auto_input).h(px(30.))),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(small)
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "触发预算上限时自动暂停后台自动化任务",
                                        "Auto-pause background automations when cap is reached",
                                    )),
                            )
                            .child(SettingsSwitch::new(
                                "budget-pause-auto-switch",
                                self.preferences.budget.pause_automations_on_limit,
                                self.preferences.reduced_motion,
                                "Auto pause automations".into(),
                                cx.listener(|this, _, _, cx| {
                                    this.preferences.budget.pause_automations_on_limit =
                                        !this.preferences.budget.pause_automations_on_limit;
                                    this.persist_active_session();
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(140.))
                                    .v_flex()
                                    .gap(px(4.))
                                    .child(div().text_size(px(11.)).text_color(rgba(c.foreground_subtle)).child(self.tr("Subagent 模型", "Subagent Model")))
                                    .child(Input::new(&self.route_subagent_input).h(px(30.))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(140.))
                                    .v_flex()
                                    .gap(px(4.))
                                    .child(div().text_size(px(11.)).text_color(rgba(c.foreground_subtle)).child(self.tr("/compact 模型", "/compact Model")))
                                    .child(Input::new(&self.route_compact_input).h(px(30.))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(140.))
                                    .v_flex()
                                    .gap(px(4.))
                                    .child(div().text_size(px(11.)).text_color(rgba(c.foreground_subtle)).child(self.tr("摘要 / Commit 模型", "Summary Model")))
                                    .child(Input::new(&self.route_summary_input).h(px(30.))),
                            ),
                    )
                    .child(
                        div()
                            .v_flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "跨模型 / 跨通道熔断回退链（逗号分隔，主模型限流/529时自动切换）",
                                        "Cross-Model / Cross-Channel Fallback Chain (comma-separated, used on 429/529/5xx)",
                                    )),
                            )
                            .child(Input::new(&self.route_fallback_input).h(px(30.))),
                    )
                    .when(!self.budget_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(c.link))
                                .child(self.budget_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn shortcut_settings(
        &self,
        window: &Window,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mono = cx.theme().mono_font_family.clone();
        let apple = cfg!(target_os = "macos");
        let narrow = window.viewport_size().width < px(640.);
        let font_size = self.ui_text(14.);
        let small_text = self.ui_text(12.);
        let query = self
            .shortcut_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let all_rows = [
            (Some("new_task"), self.tr("新任务", "New task"), Shortcut::Primary("N")),
            (
                Some("toggle_sidebar"),
                self.tr("显示或隐藏侧栏", "Toggle sidebar"),
                Shortcut::Primary("B"),
            ),
            (
                Some("toggle_search"),
                self.tr("搜索任务", "Search tasks"),
                Shortcut::Primary("K"),
            ),
            (
                Some("settings"),
                self.tr("设置", "Settings"),
                Shortcut::Primary(","),
            ),
            (
                Some("focus_composer"),
                self.tr("聚焦输入框", "Focus composer"),
                Shortcut::Primary("L"),
            ),
            (
                Some("toggle_terminal"),
                self.tr("命令输出", "Command output"),
                Shortcut::Primary("J"),
            ),
            (
                Some("toggle_review"),
                self.tr("审查更改", "Review changes"),
                Shortcut::PrimaryShift("D"),
            ),
            (
                None,
                self.tr("紧急停止自动化", "Emergency stop automation"),
                Shortcut::EmergencyAbort,
            ),
            (None, self.tr("返回", "Back"), Shortcut::Escape),
        ];
        let resolved_rows: Vec<(&'static str, Vec<String>)> = all_rows
            .into_iter()
            .map(|(action_key, label, default_key)| {
                let parts = action_key
                    .and_then(|k| self.preferences.keybinding_overrides.get(k))
                    .map(|raw| raw.trim())
                    .filter(|raw| !raw.is_empty())
                    .map(|raw| {
                        raw.split(['-', '+'])
                            .map(str::trim)
                            .filter(|p| !p.is_empty())
                            .map(|p| p.to_uppercase())
                            .collect::<Vec<_>>()
                    })
                    .filter(|parts| !parts.is_empty())
                    .unwrap_or_else(|| {
                        default_key
                            .parts(apple)
                            .into_iter()
                            .map(str::to_string)
                            .collect()
                    });
                (label, parts)
            })
            .filter(|(label, parts)| {
                if query.is_empty() {
                    return true;
                }
                let keys_text = parts.join("+").to_lowercase();
                label.to_lowercase().contains(&query) || keys_text.contains(&query)
            })
            .collect();
        let is_zh = self.language == Language::Chinese;
        let selected_action_label = crate::interactions::shortcut_action_choices(is_zh)
            .into_iter()
            .find(|(k, _)| *k == self.shortcut_action_selected)
            .map(|(_, lbl)| lbl)
            .unwrap_or(if is_zh { "新任务" } else { "New Task" });
        let app_weak = cx.entity().downgrade();
        div()
            .v_flex()
            .gap(px(12.))
            .child(
                card(c).child(setting_row(
                    self.tr("输入框 Vim 模式", "Composer Vim mode"),
                    self.tr(
                        "支持历史回溯 (Alt+↑/↓) 与 Esc 浏览 / u 撤销 / i 编辑。",
                        "Prompt history (Alt+↑/↓) plus optional Vim navigation (Esc / u / i).",
                    ),
                    SettingsSwitch::new(
                        "composer-vim-mode-toggle",
                        self.preferences.vim_composer_mode,
                        self.preferences.reduced_motion,
                        self.tr("输入框 Vim 模式", "Composer Vim mode").into(),
                        cx.listener(|this, checked: &bool, _, cx| {
                            this.preferences.vim_composer_mode = *checked;
                            this.vim_normal_mode = false;
                            this.schedule_save(cx);
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
                    false,
                    c,
                )),
            )
            .child(collapsible_card(
                "shortcut-custom-editor",
                self.tr("自定义快捷键绑定", "Customize Keybindings"),
                self.tr(
                    "覆盖常用操作的默认按键组合（例如 cmd-shift-k）。",
                    "Override default key combinations for common actions (e.g. cmd-shift-k).",
                ),
                (!self.preferences.keybinding_overrides.is_empty()).then(|| {
                    (
                        format!(
                            "{} {}",
                            self.preferences.keybinding_overrides.len(),
                            self.tr("项已自定义", "custom")
                        )
                        .into(),
                        true,
                    )
                }),
                self.shortcut_editor_open,
                cx.listener(|this, _, _, cx| {
                    this.shortcut_editor_open = !this.shortcut_editor_open;
                    cx.notify();
                }),
                || {
                    div()
                        .v_flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(8.))
                                .items_end()
                                .child(
                                    Button::new("shortcut-action-select")
                                        .ghost()
                                        .small()
                                        .h(px(32.))
                                        .px(px(10.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgba(c.settings_border))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .text_size(small_text)
                                                .child(selected_action_label)
                                                .child(Icon::new(Glyph::ChevronDown).size(px(12.))),
                                        )
                                        .dropdown_menu_with_anchor(
                                            Anchor::BottomLeft,
                                            {
                                                let selected_action =
                                                    self.shortcut_action_selected.clone();
                                                move |mut menu, _, _| {
                                                    for (key, lbl) in
                                                        crate::interactions::shortcut_action_choices(is_zh)
                                                    {
                                                        let app = app_weak.clone();
                                                        menu = menu.item(
                                                            PopupMenuItem::new(lbl)
                                                                .checked(key == selected_action)
                                                                .on_click(move |_, _, cx| {
                                                                    let _ = app.update(cx, |this, cx| {
                                                                        this.shortcut_action_selected =
                                                                            key.to_string();
                                                                        cx.notify();
                                                                    });
                                                                }),
                                                        );
                                                    }
                                                    menu
                                                }
                                            },
                                        ),
                                )
                                .child(div().flex_1().min_w(px(160.)).child(labeled_input(
                                    self.tr("按键组合", "Key Combo"),
                                    &self.shortcut_key_input,
                                    font_size,
                                    small_text,
                                    c,
                                    self.preferences.reduced_motion,
                                )))
                                .child(
                                    Button::new("shortcut-bind-save")
                                        .primary()
                                        .small()
                                        .h(px(32.))
                                        .child(self.tr("绑定快捷键", "Bind Key"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_shortcut_override(cx);
                                        })),
                                )
                                .child(
                                    Button::new("shortcut-bind-reset")
                                        .ghost()
                                        .small()
                                        .h(px(32.))
                                        .child(self.tr("重置", "Reset"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.reset_shortcut_overrides(window, cx);
                                        })),
                                ),
                        )
                        .when(!self.shortcut_notice.is_empty(), |col| {
                            col.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.shortcut_notice.clone()),
                            )
                        })
                        .into_any_element()
                },
                font_size,
                small_text,
                c,
            ))
            .child(SettingsField::new(
                &self.shortcut_search_input,
                settings_input(
                    Input::new(&self.shortcut_search_input),
                    px(32.),
                    self.ui_text(14.),
                    c,
                )
                .aria_label(self.tr("搜索快捷键", "Search shortcuts")),
                c,
                self.preferences.reduced_motion,
            ))
            .child(if resolved_rows.is_empty() {
                card(c).child(
                    div()
                        .px(px(16.))
                        .py(px(12.))
                        .text_size(self.ui_text(14.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.tr("没有匹配的快捷键", "No matching shortcuts")),
                )
            } else {
                card(c).children(resolved_rows.into_iter().enumerate().map(|(index, (label, parts))| {
                    shortcut_row_frame(narrow)
                        .when(index > 0, |row| {
                            row.border_t_1().border_color(rgba(c.settings_border))
                        })
                        .child(
                            div()
                                .min_w_0()
                                .when(!narrow, |label| label.flex_1())
                                .text_size(self.ui_text(14.))
                                .child(label),
                        )
                        .child(
                            shortcut_key_group().children(parts.into_iter().map(|part| {
                                shortcut_keycap(part, self.ui_text(14.), apple, mono.clone(), c)
                            })),
                        )
                }))
            })
            .into_any_element()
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
        setting_row_frame, settings_caption, settings_frame, settings_group_label, settings_input,
        settings_nav_button, settings_nav_content, settings_nav_groups, settings_save_button,
        settings_save_feedback, settings_save_row, settings_select, settings_title,
        shortcut_key_group, shortcut_keycap, shortcut_row_frame, theme_index, theme_labels, Glyph,
        Language, Message, Section, Session, SharedString, Shortcut, ThemeColors, ThemePreference,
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
        let expected =
            usize::from(cfg!(feature = "codex-harness")) + usize::from(cfg!(feature = "pi-native"));
        assert_eq!(labels.len(), expected);
        assert_eq!(
            engine_switch_available(),
            cfg!(all(feature = "codex-harness", feature = "pi-native"))
        );
        assert_eq!(engine_index(pi_agent_core::EngineKind::CodexCompatible), 0);
        assert_eq!(
            engine_index(pi_agent_core::EngineKind::PiNative),
            usize::from(cfg!(all(feature = "codex-harness", feature = "pi-native")))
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
                &[
                    Section::General,
                    Section::Appearance,
                    Section::Providers,
                    Section::Shortcuts,
                ][..]
            )
        );
        assert_eq!(
            groups[1],
            (
                "agent-capabilities",
                &[Section::AgentCapabilities, Section::Subagents][..]
            )
        );
        assert_eq!(
            groups[2],
            ("data-and-stats", &[Section::AgentConfig, Section::Activity][..])
        );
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
        finished.tool_calls = Some(vec![pi_agent_core::ToolCall {
            id: "call-1".into(),
            name: "bash".into(),
            arguments: serde_json::Value::Null,
        }]);
        active.messages.push(finished);
        active
            .messages
            .push(Message::tool_result("call-1", "bash", "ok", false));
        let mut pending = Message::assistant("pending");
        pending.tool_calls = Some(vec![pi_agent_core::ToolCall {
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
}
