use super::{error_banner_tone, ErrorBannerTone};
use crate::i18n::Language;
use crate::theme::ThemeColors;
use crate::PiDesktopApp;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::base::{transition, Transition};
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable, Icon, Sizable, StyledExt, WindowExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    div, px, relative, rgb, rgba, AnyElement, App, ClipboardItem, Context, Div, ElementId,
    HoverListenerMode, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels, RenderOnce,
    Role, Stateful, StatefulInteractiveElement, Styled, Window,
};
use std::time::Duration;

struct CopyErrorNotice;

fn column(width: Pixels, empty: bool) -> Div {
    div()
        .w_full()
        .max_w(width)
        .min_w_0()
        .flex_shrink_0()
        .mb(px(24.))
        .when(!empty, |column| column.px(px(16.)))
}

fn surface(font_size: Pixels, colors: &ThemeColors) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .h_flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(12.))
        .border_1()
        .border_color(rgba(colors.settings_border))
        .bg(rgba(colors.card_user_bg))
        .text_size(font_size)
        .line_height(relative(1.5))
        .text_color(rgb(colors.text_primary))
}

fn message_label(text: String) -> Div {
    div()
        .min_w_0()
        .flex_1()
        .font_medium()
        .child(message_summary(&text))
}

fn message_summary(text: &str) -> String {
    // GPUI nowrap keeps hard line breaks; CSS nowrap collapses them in the reference.
    text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

fn message_glyph(tone: ErrorBannerTone) -> Glyph {
    match tone {
        ErrorBannerTone::Stopped => Glyph::Square,
        ErrorBannerTone::Failure => Glyph::Info,
    }
}

fn message(tone: ErrorBannerTone, text: String, colors: &ThemeColors) -> Stateful<Div> {
    message_with_tooltip(tone, text.clone(), text, colors)
}

fn message_with_tooltip(
    tone: ErrorBannerTone,
    text: String,
    tooltip_text: String,
    colors: &ThemeColors,
) -> Stateful<Div> {
    div()
        .id("run-notice-message")
        .h_flex()
        .items_center()
        .flex_1()
        .min_w_0()
        .gap(px(8.))
        .text_color(match tone {
            ErrorBannerTone::Stopped => rgba(colors.foreground_subtle),
            ErrorBannerTone::Failure => rgb(colors.text_primary),
        })
        .tooltip(move |window, cx| Tooltip::new(tooltip_text.clone()).build(window, cx))
        .child(Icon::new(message_glyph(tone)).size(px(16.)).flex_shrink_0())
        .child(message_label(text))
}

fn action_label(label: &'static str, font_size: Pixels) -> Div {
    div()
        .text_size(font_size)
        .line_height(relative(1.625))
        .font_normal()
        .whitespace_nowrap()
        .child(label)
}

fn outline_button(id: &'static str, disabled: bool, colors: &ThemeColors) -> Button {
    Styled::rounded(Button::new(id).small(), px(6.))
        .h(px(24.))
        .border_1()
        .border_color(rgba(colors.settings_border))
        .bg(rgba(0x00000000))
        .text_color(rgb(colors.text_primary))
        .flex_shrink_0()
        .disabled(disabled)
        .when(disabled, |button| button.opacity(0.5))
}

fn retry_button(
    label: &'static str,
    font_size: Pixels,
    disabled: bool,
    colors: &ThemeColors,
) -> Button {
    outline_button("retry-run", disabled, colors)
        .px(px(8.))
        .accessibility_label(label)
        .child(action_label(label, font_size))
}

fn copy_button(label: &'static str, font_size: Pixels, colors: &ThemeColors) -> Button {
    outline_button("copy-run-error", false, colors)
        .px(px(8.))
        .accessibility_label(label)
        .child(icon_action_content(Glyph::Copy, label, font_size))
}

fn icon_action_content(glyph: Glyph, label: &'static str, font_size: Pixels) -> Div {
    div()
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .gap(px(6.))
        .child(Icon::new(glyph).size(px(14.)).flex_shrink_0())
        .child(action_label(label, font_size))
}

fn error_copy_text(error: &str, language: Language) -> String {
    let (heading, summary) = match language {
        Language::Chinese => ("Pi 报错信息", "报错摘要"),
        Language::English => ("Pi Error Info", "Error Summary"),
    };
    // The native error is already the full payload; do not invent detail or trace fields.
    format!("{heading}\n\n{summary}\n{error}\n")
}

pub(crate) fn localize_retry_reason(reason: &str, is_zh: bool) -> String {
    let trimmed = reason.trim();
    if !is_zh || trimmed.is_empty() {
        return trimmed.chars().take(120).collect();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("response headers timed out") || lower.contains("headers timed out") {
        return "等待模型服务响应超时，正在切换新连接重试".into();
    }
    if lower.starts_with("transient connection error")
        || lower.contains("error sending request")
        || lower.contains("connection closed")
        || lower.contains("connection reset")
        || lower.contains("broken pipe")
    {
        return "网络连接中断或波动，正在重建连接重试".into();
    }
    if lower.starts_with("http 429") {
        return "模型接口限流 (HTTP 429)，正在退避重试".into();
    }
    if lower.starts_with("http 5") {
        return format!("模型服务暂时繁忙 ({trimmed})，正在重试");
    }
    if let Some(rest) = trimmed.strip_prefix("Account failover -> ") {
        return format!("正在自动切换备用账号：{rest}");
    }
    if let Some(rest) = trimmed.strip_prefix("Failover -> ") {
        return format!("正在自动切换备用模型：{rest}");
    }
    trimmed.chars().take(120).collect()
}

pub(crate) fn parse_reasoning_effort_mismatch(
    raw: &str,
    current: cnx_runtime::ReasoningEffort,
) -> Option<cnx_runtime::ReasoningEffort> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    let is_bad_request = lower.contains("400")
        || lower.contains("bad request")
        || lower.contains("invalid_request")
        || lower.contains("invalid_value")
        || lower.contains("unsupported_value");
    if !is_bad_request {
        return None;
    }
    let mentions_reasoning = lower.contains("reasoning_effort")
        || lower.contains("reasoning.effort")
        || lower.contains("reasoning effort")
        || lower.contains("deepseek v4")
        || lower.contains("deepseek-v4")
        || (lower.contains("reasoning")
            && (lower.contains("effort")
                || lower.contains("medium")
                || lower.contains("xhigh")
                || lower.contains("unsupported")
                || lower.contains("invalid")));
    if !mentions_reasoning {
        return None;
    }
    if (lower.contains("deepseek v4") || lower.contains("deepseek-v4") || lower.contains("high"))
        && current != cnx_runtime::ReasoningEffort::High
    {
        return Some(cnx_runtime::ReasoningEffort::High);
    }
    if lower.contains("medium")
        && !lower.contains("deepseek v4")
        && !lower.contains("deepseek-v4")
        && current != cnx_runtime::ReasoningEffort::Medium
    {
        return Some(cnx_runtime::ReasoningEffort::Medium);
    }
    if current != cnx_runtime::ReasoningEffort::Low {
        return Some(cnx_runtime::ReasoningEffort::Low);
    }
    Some(cnx_runtime::ReasoningEffort::High)
}

pub(crate) fn format_reasoning_effort_mismatch_notice(
    current: cnx_runtime::ReasoningEffort,
    recommended: cnx_runtime::ReasoningEffort,
    language: Language,
) -> String {
    match language {
        Language::Chinese => {
            if current == cnx_runtime::ReasoningEffort::Default {
                format!(
                    "当前模型与所选推理强度参数不兼容，请切换为「{}」后重试。",
                    recommended.label_zh()
                )
            } else if recommended != cnx_runtime::ReasoningEffort::Low {
                format!(
                    "当前模型不支持「{}」推理强度，请切换为「{}」或「低」后重试。",
                    current.label_zh(),
                    recommended.label_zh()
                )
            } else {
                format!(
                    "当前模型不支持「{}」推理强度，请切换为「{}」后重试。",
                    current.label_zh(),
                    recommended.label_zh()
                )
            }
        }
        Language::English => format!(
            "Current model does not support \"{}\" reasoning effort. Switch to \"{}\" and retry.",
            current.label_en(),
            recommended.label_en()
        ),
    }
}

fn fix_effort_retry_button_label(
    recommended: cnx_runtime::ReasoningEffort,
    language: Language,
) -> &'static str {
    match (recommended, language) {
        (cnx_runtime::ReasoningEffort::High, Language::Chinese) => "切换为高并重试",
        (cnx_runtime::ReasoningEffort::Low, Language::Chinese) => "切换为低并重试",
        (cnx_runtime::ReasoningEffort::Medium, Language::Chinese) => "切换为中并重试",
        (cnx_runtime::ReasoningEffort::XHigh, Language::Chinese) => "切换为超高并重试",
        (cnx_runtime::ReasoningEffort::Default, Language::Chinese) => "恢复默认并重试",
        (cnx_runtime::ReasoningEffort::High, Language::English) => "Switch to High & Retry",
        (cnx_runtime::ReasoningEffort::Low, Language::English) => "Switch to Low & Retry",
        (cnx_runtime::ReasoningEffort::Medium, Language::English) => "Switch to Medium & Retry",
        (cnx_runtime::ReasoningEffort::XHigh, Language::English) => "Switch to Extra High & Retry",
        (cnx_runtime::ReasoningEffort::Default, Language::English) => "Reset Effort & Retry",
    }
}

pub(crate) fn is_output_length_limit_error(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.contains("provider did not complete the response: length")
        || lower.contains("finish_reason: length")
        || lower.contains("max_output_tokens")
        || lower.contains("output token limit")
}

pub(crate) fn format_localized_run_error(raw: &str, language: Language) -> String {
    let trimmed = raw.trim();
    if language != Language::Chinese || trimmed.is_empty() {
        return trimmed.to_string();
    }
    if let Some(rec) =
        parse_reasoning_effort_mismatch(trimmed, cnx_runtime::ReasoningEffort::Medium)
    {
        return format_reasoning_effort_mismatch_notice(
            cnx_runtime::ReasoningEffort::Medium,
            rec,
            language,
        );
    }
    if is_output_length_limit_error(trimmed) {
        return "模型单次输出长度已达上限，当前已完成进度已保留；点击「继续执行」即可从断点分段续写完成剩余任务。".into();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("git repository has no commits yet")
        || (lower.contains("worktree")
            && (lower.contains("no commits")
                || (lower.contains("head") && lower.contains("unknown revision"))))
    {
        return "当前 Git 仓库尚无提交记录，请先完成首次提交，再创建独立 Worktree。".into();
    }
    if lower.contains("dns error")
        || lower.contains("failed to lookup address")
        || lower.contains("nodename nor servname")
        || lower.contains("no such host")
    {
        return "无法解析模型服务器域名（DNS 异常），请检查网络连接、代理设置或网关地址后点击「重试」。".into();
    }
    if lower.contains("certificate")
        || lower.contains("tls")
        || lower.contains("ssl")
        || lower.contains("handshake")
    {
        return "与模型服务器建立安全连接（TLS/证书）失败，请检查系统代理或企业证书配置后点击「重试」。".into();
    }
    if lower.contains("response headers timed out")
        || lower.contains("exceeded its deadline")
        || lower.contains("timed out")
    {
        return "模型服务响应超时（已自动重试仍未恢复），请检查网络或代理状态后点击「重试」。"
            .into();
    }
    if lower.contains("connection refused") {
        return "模型服务端点拒绝连接，请确认本地网关 / 代理服务已启动或检查 Base URL 配置后点击「重试」。".into();
    }
    if lower.contains("failed to receive llm response")
        || lower.contains("error sending request")
        || lower.contains("connection closed before message completed")
        || lower.contains("connection reset")
        || lower.contains("broken pipe")
    {
        return "模型服务连接中断（已自动重连 3 次仍未成功），请检查网络连接或代理设置后点击「重试」。".into();
    }
    trimmed.to_string()
}

fn dismiss_button(
    id: &'static str,
    label: &'static str,
    disabled: bool,
    colors: &ThemeColors,
) -> Button {
    let mut button = outline_button(id, disabled, colors)
        .w(px(24.))
        .p_0()
        .accessibility_label(label)
        .child(Icon::new(Glyph::X).size(px(16.)).flex_shrink_0());
    button
        .interactivity()
        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx));
    button
}

fn setup_notice_visible(show: bool, api_key: &str) -> bool {
    show && api_key.trim().is_empty()
}

fn setup_wrapper() -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .px(px(16.))
        .h_flex()
        .justify_center()
}

fn setup_message(language: Language, engine: cnx_runtime::EngineKind) -> &'static str {
    match (engine, language) {
        (cnx_runtime::EngineKind::CodexCompatible, Language::Chinese) => {
            "双擎主备运行时已就绪（优先官方 Codex App-Server，未安装或切第三方模型自动回退内置内核）。请配置模型或登录账号。"
        }
        (cnx_runtime::EngineKind::CodexCompatible, Language::English) => {
            "Dual-engine runtime is ready (prefers official Codex App-Server, auto-falls back to built-in Pi runtime). Configure a model or sign in."
        }
        (cnx_runtime::EngineKind::PiNative, Language::Chinese) => {
            "内置 Pi 原生引擎已就绪。请配置模型或登录账号。"
        }
        (cnx_runtime::EngineKind::PiNative, Language::English) => {
            "Built-in Pi native engine is ready. Configure a model or sign in."
        }
    }
}

#[cfg(feature = "codex-harness")]
fn codex_engine_missing_notice_visible(
    engine: cnx_runtime::EngineKind,
    probed: bool,
    status: &cnx_runtime::CodexEngineStatus,
    dismissed: bool,
    installing: bool,
    has_error: bool,
) -> bool {
    if engine != cnx_runtime::EngineKind::CodexCompatible || !probed {
        return false;
    }
    if status.installed {
        // Includes the bundled `codex-harness` fallback: the engine is local
        // and ready, so no download prompt or error banner should appear.
        return false;
    }
    installing || has_error || !dismissed
}

#[cfg(feature = "codex-harness")]
fn codex_engine_install_button(
    label: &'static str,
    font_size: Pixels,
    disabled: bool,
    colors: &ThemeColors,
) -> Button {
    outline_button("install-codex-engine-btn", disabled, colors)
        .px(px(8.))
        .accessibility_label(label)
        .child(icon_action_content(Glyph::Download, label, font_size))
}

#[cfg(feature = "codex-harness")]
fn codex_engine_switch_pi_button(
    label: &'static str,
    font_size: Pixels,
    disabled: bool,
    colors: &ThemeColors,
) -> Button {
    outline_button("switch-pi-engine-btn", disabled, colors)
        .px(px(8.))
        .accessibility_label(label)
        .child(icon_action_content(Glyph::Sparkles, label, font_size))
}

fn configure_button(label: &'static str, font_size: Pixels, colors: &ThemeColors) -> Button {
    outline_button("onboard-settings", false, colors)
        .px(px(8.))
        .accessibility_label(label)
        .child(icon_action_content(Glyph::Settings, label, font_size))
}

fn codex_import_notice_visible(
    show: bool,
    api_key: &str,
    dismissed: bool,
    has_candidate: bool,
) -> bool {
    show && api_key.trim().is_empty() && !dismissed && has_candidate
}

fn codex_import_message(
    language: Language,
    candidate: &cnx_runtime::codex_config::CodexImportedConfig,
) -> String {
    match (language, candidate.endpoint_host()) {
        (Language::Chinese, Some(host)) => {
            format!("检测到本地 Codex 配置（{host}），可一键导入。")
        }
        (Language::Chinese, None) => "检测到本地 Codex 配置（~/.codex），可一键导入。".into(),
        (Language::English, Some(host)) => {
            format!("Local Codex config detected ({host}). Import URL and key?")
        }
        (Language::English, None) => {
            "Local Codex config detected (~/.codex). Import URL and key?".into()
        }
    }
}

fn codex_import_tooltip(
    language: Language,
    candidate: &cnx_runtime::codex_config::CodexImportedConfig,
) -> String {
    let mut parts = Vec::new();
    if let Some(base_url) = candidate.base_url.as_deref() {
        parts.push(format!("Base URL: {base_url}"));
    }
    if let Some(model) = candidate.model.as_deref() {
        parts.push(match language {
            Language::Chinese => format!("模型: {model}"),
            Language::English => format!("Model: {model}"),
        });
    }
    if candidate.api_key.is_some() {
        parts.push(match language {
            Language::Chinese => "API Key: 已检测到".into(),
            Language::English => "API Key: detected".into(),
        });
    }
    if parts.is_empty() {
        codex_import_message(language, candidate)
    } else {
        parts.join("\n")
    }
}

fn codex_import_button(label: &'static str, font_size: Pixels, colors: &ThemeColors) -> Button {
    outline_button("onboard-import-codex", false, colors)
        .px(px(8.))
        .accessibility_label(label)
        .child(icon_action_content(Glyph::Download, label, font_size))
}

fn dismiss_error(error: &mut Option<String>, executing: bool) -> bool {
    // Completion still needs the error to classify the run and hold queued prompts.
    !executing && error.take().is_some()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct OutlinePaint {
    background: Hsla,
    border: Hsla,
}

fn outline_paint(colors: &ThemeColors, hovered: bool, disabled: bool) -> OutlinePaint {
    let hovered = hovered && !disabled;
    OutlinePaint {
        background: rgb(colors.dock_bg)
            .alpha(if hovered { 0.5 } else { 0. })
            .into(),
        border: rgba(if hovered {
            colors.dock_border_active
        } else {
            colors.settings_border
        })
        .into(),
    }
}

fn outline_transition_duration(reduced_motion: bool, disabled: bool) -> Duration {
    if reduced_motion || disabled {
        Duration::ZERO
    } else {
        Duration::from_millis(150)
    }
}

fn action_observer() -> Div {
    div().h_flex().flex_shrink_0()
}

fn action_key(id: &'static str, phase: &'static str) -> ElementId {
    (ElementId::from(id), phase).into()
}

#[derive(IntoElement)]
struct NoticeAction {
    id: &'static str,
    button: Button,
    colors: ThemeColors,
    disabled: bool,
    reduced_motion: bool,
}

impl RenderOnce for NoticeAction {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pointer = window.use_keyed_state(action_key(self.id, "pointer"), cx, |_, _| false);
        let target = outline_paint(&self.colors, *pointer.read(cx), self.disabled);
        let policy = Transition::new(outline_transition_duration(
            self.reduced_motion,
            self.disabled,
        ))
        .ease(gpui_kit::base::animation::cubic_bezier(0.4, 0., 0.2, 1.));
        let background = transition(
            action_key(self.id, "background"),
            target.background,
            policy.clone(),
            window,
            cx,
        );
        let border = transition(
            action_key(self.id, "border"),
            target.border,
            policy,
            window,
            cx,
        );
        // Custom's color also supplies its hover border; instance fill stays separate.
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
        // The observer has no click listener, so a held press does not clear hover.
        action_observer()
            .id(action_key(self.id, "pointer-observer"))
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

fn notice_role(tone: ErrorBannerTone) -> Role {
    match tone {
        ErrorBannerTone::Stopped => Role::Status,
        ErrorBannerTone::Failure => Role::Alert,
    }
}

pub(crate) fn parse_iteration_limit_error(err: &str) -> Option<usize> {
    let trimmed = err.trim();
    if let Some(rest) = trimmed.strip_prefix("Reached maximum iteration limit of ") {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        return digits.parse::<usize>().ok();
    }
    None
}

impl PiDesktopApp {
    pub(super) fn codex_import_notice(
        &self,
        width: Pixels,
        empty: bool,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let candidate = self.codex_import.codex_import_candidate.as_ref()?;
        if !codex_import_notice_visible(
            self.native_ui.show_onboard_banner,
            &self.api_key,
            self.preferences.codex_import_prompt_dismissed,
            true,
        ) {
            return None;
        }
        let wrapper = if empty {
            setup_wrapper()
        } else {
            div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .h_flex()
                .justify_center()
        };
        Some(
            wrapper
                .child(
                    column(width.min(px(672.)), empty)
                        .id("codex-import-onboard-notice")
                        .role(Role::Alert)
                        .child(
                            surface(self.ui_text(14.), colors)
                                .child(message_with_tooltip(
                                    ErrorBannerTone::Failure,
                                    codex_import_message(self.language, candidate),
                                    codex_import_tooltip(self.language, candidate),
                                    colors,
                                ))
                                .child(NoticeAction {
                                    id: "onboard-import-codex",
                                    button: codex_import_button(
                                        self.tr("导入 Codex", "Import Codex"),
                                        self.ui_text(14.),
                                        colors,
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.import_codex_config(window, cx);
                                    })),
                                    colors: *colors,
                                    disabled: false,
                                    reduced_motion: self.preferences.reduced_motion,
                                })
                                .child(NoticeAction {
                                    id: "onboard-settings",
                                    button: configure_button(
                                        self.tr("配置", "Set"),
                                        self.ui_text(14.),
                                        colors,
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.settings_ui.show_settings = true;
                                        this.settings_ui.settings_section =
                                            crate::ui_primitives::SettingsSection::Providers;
                                        this.preferences.settings_section = Some(
                                            crate::ui_primitives::SettingsSection::Providers
                                                .key()
                                                .into(),
                                        );
                                        this.settings_ui.settings_error.clear();
                                        this.settings_ui.settings_saved = false;
                                        this.scroll_ui.root_focus.focus(window, cx);
                                        this.persist_active_session();
                                        cx.notify();
                                    })),
                                    colors: *colors,
                                    disabled: false,
                                    reduced_motion: self.preferences.reduced_motion,
                                })
                                .child(NoticeAction {
                                    id: "onboard-codex-dismiss",
                                    button: dismiss_button(
                                        "onboard-codex-dismiss",
                                        self.tr("不再提醒", "Don't ask again"),
                                        false,
                                        colors,
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.dismiss_codex_import_prompt(window, cx);
                                    })),
                                    colors: *colors,
                                    disabled: false,
                                    reduced_motion: self.preferences.reduced_motion,
                                }),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn model_setup_notice(
        &self,
        width: Pixels,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if let Some(banner) = self.codex_import_notice(width, true, colors, cx) {
            return Some(banner);
        }
        if !setup_notice_visible(self.native_ui.show_onboard_banner, &self.api_key) {
            return None;
        }
        Some(
            setup_wrapper()
                .child(
                    column(width.min(px(672.)), true)
                        .id("draft-onboard-notice")
                        .role(Role::Alert)
                        .child(
                            surface(self.ui_text(14.), colors)
                                .child(message(
                                    ErrorBannerTone::Failure,
                                    setup_message(self.language, self.session.engine).into(),
                                    colors,
                                ))
                                .child(NoticeAction {
                                    id: "onboard-settings",
                                    button: configure_button(
                                        self.tr("配置", "Set"),
                                        self.ui_text(14.),
                                        colors,
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.settings_ui.show_settings = true;
                                        this.settings_ui.settings_section =
                                            crate::ui_primitives::SettingsSection::Providers;
                                        this.preferences.settings_section = Some(
                                            crate::ui_primitives::SettingsSection::Providers
                                                .key()
                                                .into(),
                                        );
                                        this.settings_ui.settings_error.clear();
                                        this.settings_ui.settings_saved = false;
                                        this.scroll_ui.root_focus.focus(window, cx);
                                        this.persist_active_session();
                                        cx.notify();
                                    })),
                                    colors: *colors,
                                    disabled: false,
                                    reduced_motion: self.preferences.reduced_motion,
                                })
                                .child(NoticeAction {
                                    id: "onboard-dismiss",
                                    button: dismiss_button(
                                        "onboard-dismiss",
                                        self.tr("关闭错误提示", "Dismiss error"),
                                        false,
                                        colors,
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.native_ui.show_onboard_banner = false;
                                        this.scroll_ui.root_focus.focus(window, cx);
                                        cx.notify();
                                    })),
                                    colors: *colors,
                                    disabled: false,
                                    reduced_motion: self.preferences.reduced_motion,
                                }),
                        ),
                )
                .into_any_element(),
        )
    }

    #[cfg(not(feature = "codex-harness"))]
    pub(super) fn codex_engine_missing_notice(
        &self,
        _width: Pixels,
        _empty: bool,
        _colors: &ThemeColors,
        _cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        None
    }

    #[cfg(feature = "codex-harness")]
    pub(super) fn codex_engine_missing_notice(
        &self,
        width: Pixels,
        empty: bool,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !codex_engine_missing_notice_visible(
            self.session.engine,
            self.native_ui.codex_engine_probed,
            &self.native_ui.codex_engine_status,
            self.preferences.codex_engine_prompt_dismissed,
            self.native_ui.codex_engine_installing,
            self.native_ui.codex_engine_notice_error.is_some(),
        ) {
            return None;
        }
        let installing = self.native_ui.codex_engine_installing;
        let text = if installing {
            self.tr(
                "正在通过插件商店 + gh-proxy 多镜像加速安装官方 Codex 内核（当前会话可继续由内置内核无感运行）…",
                "Installing official Codex engine via Marketplace + gh-proxy mirrors (built-in runtime stays active meanwhile)…",
            )
            .to_string()
        } else if let Some(ref err) = self.native_ui.codex_engine_notice_error {
            if self.language == Language::Chinese {
                format!("Codex 内核安装失败：{err}（当前已自动回退内置 cnx-runtime 运行）")
            } else {
                format!(
                    "Codex engine install failed: {err} (auto-falling back to built-in runtime)"
                )
            }
        } else {
            self.tr(
                "未检测到官方 Codex App-Server（当前已自动回退内置 cnx-runtime 运行）。可经插件商店 / gh-proxy 一键安装，或切换到内置 Pi 内核。",
                "Official Codex App-Server not found (auto-falling back to built-in cnx-runtime). Install via Marketplace / gh-proxy or switch to Pi Native.",
            )
            .to_string()
        };
        let wrapper = if empty {
            setup_wrapper()
        } else {
            div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .h_flex()
                .justify_center()
        };
        let install_lbl = if installing {
            self.tr("安装中…", "Installing…")
        } else if self.native_ui.codex_engine_notice_error.is_some() {
            self.tr("重试安装 Codex", "Retry Install")
        } else {
            self.tr("一键安装 Codex 内核", "Install Codex Engine")
        };
        Some(
            wrapper
                .child(
                    column(width.min(px(672.)), empty)
                        .id("codex-engine-missing-notice")
                        .role(Role::Status)
                        .child(
                            surface(self.ui_text(14.), colors)
                                .child(message(ErrorBannerTone::Failure, text, colors))
                                .child(NoticeAction {
                                    id: "install-codex-engine-btn",
                                    button: codex_engine_install_button(
                                        install_lbl,
                                        self.ui_text(14.),
                                        installing,
                                        colors,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.install_codex_engine_action(cx);
                                    })),
                                    colors: *colors,
                                    disabled: installing,
                                    reduced_motion: self.preferences.reduced_motion,
                                })
                                .when(cfg!(feature = "cnx-native"), |bar| {
                                    bar.child(NoticeAction {
                                        id: "switch-pi-engine-btn",
                                        button: codex_engine_switch_pi_button(
                                            self.tr("切换到 Pi 内核", "Switch to Pi Native"),
                                            self.ui_text(14.),
                                            self.is_executing,
                                            colors,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.switch_to_pi_native_engine_action(window, cx);
                                            }),
                                        ),
                                        colors: *colors,
                                        disabled: self.is_executing,
                                        reduced_motion: self.preferences.reduced_motion,
                                    })
                                })
                                .child(NoticeAction {
                                    id: "dismiss-codex-engine-notice",
                                    button: dismiss_button(
                                        "dismiss-codex-engine-notice",
                                        self.tr("不再提示（保持自动回退）", "Don't ask again"),
                                        installing,
                                        colors,
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.dismiss_codex_engine_prompt(window, cx);
                                    })),
                                    colors: *colors,
                                    disabled: installing,
                                    reduced_motion: self.preferences.reduced_motion,
                                }),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn run_notice(
        &self,
        width: Pixels,
        empty: bool,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let raw_text = self.run_error.clone()?;
        let iter_limit = parse_iteration_limit_error(&raw_text);
        let length_limit = is_output_length_limit_error(&raw_text);
        let effort_fix =
            parse_reasoning_effort_mismatch(&raw_text, self.preferences.reasoning_effort);
        let (text, tooltip_text, tone, retry_label) = if length_limit {
            let msg = if self.language == Language::Chinese {
                "模型单次输出长度已达上限，当前已完成进度已保留；点击「继续执行」即可从断点分段续写完成剩余任务。".to_string()
            } else {
                "Single-turn output length limit reached. Completed progress is preserved; click Continue to resume incrementally.".to_string()
            };
            (
                msg.clone(),
                raw_text,
                error_banner_tone(true),
                self.tr("继续执行", "Continue"),
            )
        } else if let Some(limit) = iter_limit {
            let msg = if self.language == Language::Chinese {
                format!("已达到单轮工具步数上限（{limit} 步），点击“继续”可接着当前进度执行")
            } else {
                format!("Reached tool iteration limit ({limit} steps). Click Continue to resume.")
            };
            (
                msg.clone(),
                msg,
                error_banner_tone(true),
                self.tr("继续", "Continue"),
            )
        } else if let Some(recommended) = effort_fix {
            let display = format_reasoning_effort_mismatch_notice(
                self.preferences.reasoning_effort,
                recommended,
                self.language,
            );
            (
                display,
                raw_text,
                error_banner_tone(self.run_stopped),
                self.tr("重试", "Retry"),
            )
        } else {
            let display = format_localized_run_error(&raw_text, self.language);
            (
                display,
                raw_text,
                error_banner_tone(self.run_stopped),
                self.tr("重试", "Retry"),
            )
        };
        Some(
            column(width, empty)
                .id("run-notice")
                .role(notice_role(tone))
                .child(
                    surface(self.ui_text(14.), colors)
                        .child(message_with_tooltip(tone, text, tooltip_text, colors))
                        .child(NoticeAction {
                            id: "copy-run-error",
                            button: copy_button(self.tr("复制", "Copy"), self.ui_text(14.), colors)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let Some(error) = this.run_error.as_deref() else {
                                        return;
                                    };
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        error_copy_text(error, this.language),
                                    ));
                                    window.push_notification(
                                        Notification::new().id::<CopyErrorNotice>().message(
                                            this.tr(
                                                "已复制完整报错信息",
                                                "Full error details copied",
                                            ),
                                        ),
                                        cx,
                                    );
                                })),
                            colors: *colors,
                            disabled: false,
                            reduced_motion: self.preferences.reduced_motion,
                        })
                        .when_some(effort_fix, |bar, recommended| {
                            let fix_lbl = fix_effort_retry_button_label(recommended, self.language);
                            bar.child(NoticeAction {
                                id: "fix-effort-retry-run",
                                button: outline_button(
                                    "fix-effort-retry-run",
                                    self.is_executing,
                                    colors,
                                )
                                .px(px(8.))
                                .accessibility_label(fix_lbl)
                                .child(action_label(fix_lbl, self.ui_text(14.)))
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.set_reasoning_effort(recommended, cx);
                                        this.retry_run(cx);
                                        this.focus_composer(window, cx);
                                    },
                                )),
                                colors: *colors,
                                disabled: self.is_executing,
                                reduced_motion: self.preferences.reduced_motion,
                            })
                        })
                        .child(NoticeAction {
                            id: "retry-run",
                            button: retry_button(
                                retry_label,
                                self.ui_text(14.),
                                self.is_executing,
                                colors,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.retry_run(cx);
                                    this.focus_composer(window, cx);
                                },
                            )),
                            colors: *colors,
                            disabled: self.is_executing,
                            reduced_motion: self.preferences.reduced_motion,
                        })
                        .child(NoticeAction {
                            id: "dismiss-run-notice",
                            button: dismiss_button(
                                "dismiss-run-notice",
                                self.tr("关闭错误提示", "Dismiss error"),
                                self.is_executing,
                                colors,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    if dismiss_error(&mut this.run_error, this.is_executing) {
                                        if let Some(ts) = this.task_states.get_mut(&this.session.id)
                                        {
                                            ts.error = None;
                                        }
                                        this.notify_sidebar(cx);
                                        this.focus_composer(window, cx);
                                        cx.notify();
                                    }
                                },
                            )),
                            colors: *colors,
                            disabled: self.is_executing,
                            reduced_motion: self.preferences.reduced_motion,
                        }),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{FontWeight, WhiteSpace};

    #[test]
    fn notice_column_uses_the_composer_inset_and_reference_bottom_gap() {
        for empty in [false, true] {
            let mut column = column(px(672.), empty);
            let style = column.style();
            assert_eq!(style.size.width, Some(relative(1.).into()));
            assert_eq!(style.max_size.width, Some(px(672.).into()));
            assert_eq!(style.min_size.width, Some(px(0.).into()));
            assert_eq!(style.margin.bottom, Some(px(24.).into()));
            assert_eq!(style.padding.left, (!empty).then(|| px(16.).into()));
            assert_eq!(style.padding.right, (!empty).then(|| px(16.).into()));
            assert_eq!(style.flex_shrink, Some(0.));
        }
    }

    #[test]
    fn failure_surface_is_neutral_and_wraps_its_separate_actions() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for size in 12..=20 {
                let font_size = px(size as f32);
                let mut surface = surface(font_size, &colors);
                let style = surface.style();
                assert_eq!(style.background, Some(rgba(colors.card_user_bg).into()));
                assert_eq!(
                    style.border_color,
                    Some(rgba(colors.settings_border).into())
                );
                assert_eq!(style.corner_radii.top_left, Some(px(12.).into()));
                assert_eq!(style.padding.left, Some(px(12.).into()));
                assert_eq!(style.padding.top, Some(px(8.).into()));
                assert_eq!(style.gap.width, Some(px(8.).into()));
                assert_eq!(style.flex_wrap, Some(gpui_kit::FlexWrap::Wrap));
                assert_eq!(style.text.font_size, Some(font_size.into()));
                assert_eq!(style.text.line_height, Some(relative(1.5)));
                assert_eq!(style.text.color, Some(rgb(colors.text_primary).into()));
                assert_eq!(style.flex_shrink, Some(0.));
                assert!(style.size.height.is_none());
                assert!(style.box_shadow.is_none());
            }
        }
    }

    #[test]
    fn stopped_and_failed_runs_keep_distinct_glyphs_and_announcements() {
        assert_eq!(message_glyph(ErrorBannerTone::Stopped), Glyph::Square);
        assert_eq!(message_glyph(ErrorBannerTone::Failure), Glyph::Info);
        assert_eq!(notice_role(ErrorBannerTone::Stopped), Role::Status);
        assert_eq!(notice_role(ErrorBannerTone::Failure), Role::Alert);
        for text in ["模型请求失败", "The model request failed"] {
            let mut label = message_label(text.into());
            let style = label.style();
            assert_eq!(style.min_size.width, Some(px(0.).into()));
            assert_eq!(style.text.font_weight, Some(FontWeight::MEDIUM));
            assert_eq!(style.flex_grow, Some(1.));
            assert!(style.text.white_space.is_none());
            assert!(style.size.height.is_none());
        }
    }

    #[test]
    fn summary_collapses_hard_breaks_without_altering_nonbreaking_or_cjk_text() {
        assert_eq!(
            message_summary("  请求失败。\r\n第二行：\t完整详情。 \n "),
            "请求失败。 第二行： 完整详情。"
        );
        assert_eq!(message_summary("Keep\u{a0}together"), "Keep\u{a0}together");
        assert_eq!(message_summary(" \t\r\n"), "");
    }

    #[test]
    fn retry_is_a_small_text_only_action_at_every_interface_size() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for size in 12..=20 {
                let font_size = px(size as f32);
                for label in ["重试", "Retry"] {
                    for disabled in [false, true] {
                        let mut button = retry_button(label, font_size, disabled, &colors);
                        let style = button.style();
                        assert_eq!(style.size.height, Some(px(24.).into()));
                        assert_eq!(style.padding.left, Some(px(8.).into()));
                        assert_eq!(style.padding.right, Some(px(8.).into()));
                        assert_eq!(style.corner_radii.top_left, Some(px(6.).into()));
                        assert_eq!(style.border_widths.top, Some(px(1.).into()));
                        assert_eq!(style.background, Some(rgba(0x00000000).into()));
                        assert_eq!(style.text.color, Some(rgb(colors.text_primary).into()));
                        assert_eq!(style.opacity, disabled.then_some(0.5));
                        assert!(style.size.width.is_none());
                    }
                    let mut label = action_label(label, font_size);
                    let style = label.style();
                    assert_eq!(style.text.font_size, Some(font_size.into()));
                    assert_eq!(style.text.line_height, Some(relative(1.625)));
                    assert_eq!(style.text.font_weight, Some(FontWeight::NORMAL));
                    assert_eq!(style.text.white_space, Some(WhiteSpace::Nowrap));
                    assert!(style.size.height.is_none());
                    assert!(style.size.width.is_none());
                }
            }
        }
    }

    #[test]
    fn retry_hover_uses_half_input_fill_and_the_reference_border() {
        for (colors, input, border, hover_border) in [
            (ThemeColors::light(), 0xffffff, 0x0d0d0d1a, 0x0d0d0d26),
            (ThemeColors::dark(), 0x2b2b2b, 0xffffff1a, 0xffffff26),
        ] {
            let idle = outline_paint(&colors, false, false);
            let hovered = outline_paint(&colors, true, false);
            assert_eq!(idle.background, Hsla::from(rgb(input).alpha(0.)));
            assert_eq!(hovered.background, Hsla::from(rgb(input).alpha(0.5)));
            assert_eq!(idle.border, Hsla::from(rgba(border)));
            assert_eq!(hovered.border, Hsla::from(rgba(hover_border)));
            assert_ne!(hovered.background, Hsla::from(rgba(colors.hover)));
        }
    }

    #[test]
    fn disabled_retry_stays_idle_even_with_the_pointer_inside() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            let idle = outline_paint(&colors, false, false);
            assert_eq!(outline_paint(&colors, false, true), idle);
            assert_eq!(outline_paint(&colors, true, true), idle);
        }
    }

    #[test]
    fn retry_color_motion_snaps_when_reduced_or_disabled() {
        assert_eq!(
            outline_transition_duration(false, false),
            Duration::from_millis(150)
        );
        for (reduced, disabled) in [(true, false), (false, true), (true, true)] {
            assert_eq!(
                outline_transition_duration(reduced, disabled),
                Duration::ZERO
            );
        }
    }

    #[test]
    fn retry_pointer_observer_has_no_second_frame_or_fixed_dimensions() {
        let mut observer = action_observer();
        let style = observer.style();
        assert_eq!(style.flex_shrink, Some(0.));
        assert!(style.size.width.is_none());
        assert!(style.size.height.is_none());
        assert!(style.background.is_none());
        assert!(style.border_color.is_none());
        assert!(style.padding.left.is_none());
        assert!(style.padding.top.is_none());
        assert!(style.margin.bottom.is_none());
    }

    #[test]
    fn notice_actions_keep_distinct_typed_state_and_transition_keys() {
        let phases = ["pointer", "pointer-observer", "background", "border"];
        let keys: std::collections::HashSet<_> = [
            "copy-run-error",
            "retry-run",
            "dismiss-run-notice",
            "onboard-settings",
            "onboard-dismiss",
        ]
        .into_iter()
        .flat_map(|id| phases.into_iter().map(move |phase| action_key(id, phase)))
        .collect();
        assert_eq!(keys.len(), 20);
        assert_eq!(
            action_key("retry-run", "pointer"),
            action_key("retry-run", "pointer")
        );
    }

    #[test]
    fn copy_keeps_reference_geometry_without_disabled_styling() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for size in 12..=20 {
                for label in ["复制", "Copy"] {
                    let mut button = copy_button(label, px(size as f32), &colors);
                    let style = button.style();
                    assert_eq!(style.size.height, Some(px(24.).into()));
                    assert_eq!(style.padding.left, Some(px(8.).into()));
                    assert_eq!(style.padding.right, Some(px(8.).into()));
                    assert_eq!(style.corner_radii.top_left, Some(px(6.).into()));
                    assert_eq!(style.border_widths.top, Some(px(1.).into()));
                    assert_eq!(
                        style.border_color,
                        Some(rgba(colors.settings_border).into())
                    );
                    assert_eq!(style.background, Some(rgba(0x00000000).into()));
                    assert_eq!(style.text.color, Some(rgb(colors.text_primary).into()));
                    assert_eq!(style.flex_shrink, Some(0.));
                    assert!(style.opacity.is_none());
                    assert!(style.size.width.is_none());
                    let mut content = icon_action_content(Glyph::Copy, label, px(size as f32));
                    let style = content.style();
                    assert_eq!(style.gap.width, Some(px(6.).into()));
                    assert_eq!(style.align_items, Some(gpui_kit::AlignItems::Center));
                    assert_eq!(style.flex_shrink, Some(0.));
                    assert!(style.size.width.is_none());
                    assert!(style.size.height.is_none());
                }
            }
        }
    }

    #[test]
    fn copied_error_uses_the_reference_template_without_fabricated_diagnostics() {
        assert_eq!(
            error_copy_text("模型请求失败", Language::Chinese),
            "Pi 报错信息\n\n报错摘要\n模型请求失败\n"
        );
        assert_eq!(
            error_copy_text("The model request failed", Language::English),
            "Pi Error Info\n\nError Summary\nThe model request failed\n"
        );
    }

    #[test]
    fn copied_error_preserves_multiline_unicode_and_long_untruncated_payloads() {
        let error = format!("  请求失败：测试\r\n{}\n\n", "detail: ".repeat(1024));
        for language in [Language::Chinese, Language::English] {
            let copy = error_copy_text(&error, language);
            assert!(copy.ends_with(&format!("{error}\n")));
            assert_eq!(copy.matches(&error).count(), 1);
        }
    }

    #[test]
    fn model_setup_notice_does_not_warn_after_configuration_or_dismissal() {
        for api_key in ["", " ", "\t\r\n"] {
            assert!(setup_notice_visible(true, api_key));
            assert!(!setup_notice_visible(false, api_key));
        }
        for show in [true, false] {
            assert!(!setup_notice_visible(show, "configured-in-memory"));
        }
        assert_eq!(
            setup_message(Language::Chinese, cnx_runtime::EngineKind::CodexCompatible),
            "双擎主备运行时已就绪（优先官方 Codex App-Server，未安装或切第三方模型自动回退内置内核）。请配置模型或登录账号。"
        );
        assert_eq!(
            setup_message(Language::English, cnx_runtime::EngineKind::CodexCompatible),
            "Dual-engine runtime is ready (prefers official Codex App-Server, auto-falls back to built-in Pi runtime). Configure a model or sign in."
        );
        assert_eq!(
            setup_message(Language::Chinese, cnx_runtime::EngineKind::PiNative),
            "内置 Pi 原生引擎已就绪。请配置模型或登录账号。"
        );
        assert_eq!(
            setup_message(Language::English, cnx_runtime::EngineKind::PiNative),
            "Built-in Pi native engine is ready. Configure a model or sign in."
        );
    }

    #[cfg(feature = "codex-harness")]
    #[test]
    fn codex_engine_missing_notice_visibility_respects_probe_install_and_dismissal() {
        let missing = cnx_runtime::CodexEngineStatus::default();
        let ready = cnx_runtime::CodexEngineStatus {
            installed: true,
            binary_path: Some(std::path::PathBuf::from("/usr/local/bin/codex")),
            source: Some(cnx_runtime::CodexBinarySource::SystemPath),
            version: Some("codex-cli 0.118.0".into()),
            app_server_supported: true,
        };
        assert!(!codex_engine_missing_notice_visible(
            cnx_runtime::EngineKind::CodexCompatible,
            false,
            &missing,
            false,
            false,
            false,
        ));
        assert!(codex_engine_missing_notice_visible(
            cnx_runtime::EngineKind::CodexCompatible,
            true,
            &missing,
            false,
            false,
            false,
        ));
        assert!(!codex_engine_missing_notice_visible(
            cnx_runtime::EngineKind::CodexCompatible,
            true,
            &missing,
            true,
            false,
            false,
        ));
        assert!(codex_engine_missing_notice_visible(
            cnx_runtime::EngineKind::CodexCompatible,
            true,
            &missing,
            true,
            true,
            false,
        ));
        assert!(!codex_engine_missing_notice_visible(
            cnx_runtime::EngineKind::CodexCompatible,
            true,
            &ready,
            false,
            false,
            false,
        ));
        let bundled_harness = cnx_runtime::CodexEngineStatus {
            installed: true,
            binary_path: Some(std::path::PathBuf::from("/opt/app/codex-harness.zst")),
            source: Some(cnx_runtime::CodexBinarySource::BundledHarness),
            version: Some("codex-harness 0.39.2".into()),
            app_server_supported: false,
        };
        assert!(!codex_engine_missing_notice_visible(
            cnx_runtime::EngineKind::CodexCompatible,
            true,
            &bundled_harness,
            false,
            false,
            false,
        ));
        assert!(!codex_engine_missing_notice_visible(
            cnx_runtime::EngineKind::PiNative,
            true,
            &missing,
            false,
            false,
            false,
        ));
    }

    #[test]
    fn model_setup_notice_uses_the_same_draft_gutters_as_the_composer() {
        let mut wrapper = setup_wrapper();
        assert_eq!(wrapper.style().padding.left, Some(px(16.).into()));
        assert_eq!(wrapper.style().padding.right, Some(px(16.).into()));
        assert_eq!(wrapper.style().size.width, Some(relative(1.).into()));
        assert_eq!(wrapper.style().min_size.width, Some(px(0.).into()));
        assert_eq!(wrapper.style().flex_shrink, Some(0.));
    }

    #[test]
    fn model_configuration_action_keeps_reference_outline_and_content_geometry() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for size in 12..=20 {
                for label in ["配置", "Set"] {
                    let font_size = px(size as f32);
                    let mut button = configure_button(label, font_size, &colors);
                    let style = button.style();
                    assert_eq!(style.size.height, Some(px(24.).into()));
                    assert_eq!(style.padding.left, Some(px(8.).into()));
                    assert_eq!(style.padding.right, Some(px(8.).into()));
                    assert_eq!(style.corner_radii.top_left, Some(px(6.).into()));
                    assert_eq!(style.border_widths.top, Some(px(1.).into()));
                    assert_eq!(style.background, Some(rgba(0x00000000).into()));
                    assert_eq!(
                        style.border_color,
                        Some(rgba(colors.settings_border).into())
                    );
                    assert_eq!(style.flex_shrink, Some(0.));
                    assert!(style.size.width.is_none());
                    assert!(style.opacity.is_none());
                    let mut content = icon_action_content(Glyph::Settings, label, font_size);
                    assert_eq!(content.style().gap.width, Some(px(6.).into()));
                }
            }
        }
    }

    #[test]
    fn dismiss_keeps_reference_icon_geometry_in_both_themes_and_disabled_states() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for label in ["关闭错误提示", "Dismiss error"] {
                for disabled in [false, true] {
                    let mut button = dismiss_button("dismiss-run-notice", label, disabled, &colors);
                    let style = button.style();
                    assert_eq!(style.size.width, Some(px(24.).into()));
                    assert_eq!(style.size.height, Some(px(24.).into()));
                    assert_eq!(style.padding.left, Some(px(0.).into()));
                    assert_eq!(style.padding.right, Some(px(0.).into()));
                    assert_eq!(style.padding.top, Some(px(0.).into()));
                    assert_eq!(style.padding.bottom, Some(px(0.).into()));
                    assert_eq!(style.corner_radii.top_left, Some(px(6.).into()));
                    assert_eq!(style.border_widths.top, Some(px(1.).into()));
                    assert_eq!(
                        style.border_color,
                        Some(rgba(colors.settings_border).into())
                    );
                    assert_eq!(style.background, Some(rgba(0x00000000).into()));
                    assert_eq!(style.text.color, Some(rgb(colors.text_primary).into()));
                    assert_eq!(style.flex_shrink, Some(0.));
                    assert_eq!(style.opacity, disabled.then_some(0.5));
                }
            }
        }
    }

    #[test]
    fn dismiss_cannot_clear_an_error_before_completion_or_cancellation_cleanup() {
        let mut error = Some("Run failed".into());
        assert!(!dismiss_error(&mut error, true));
        assert_eq!(error.as_deref(), Some("Run failed"));
        assert!(dismiss_error(&mut error, false));
        assert!(error.is_none());
        assert!(!dismiss_error(&mut error, false));
    }

    #[test]
    fn dismiss_does_not_resume_an_interrupted_queue_or_change_a_failed_goal() {
        let mut state = crate::task_state::TaskState::default();
        state.enqueue("Keep this pending".into());
        state.set_goal("Preserve the failed goal".into());
        state.goal.as_mut().unwrap().status = "failed".into();
        state.interrupted("Run failed".into());
        let mut error = state.error.clone();

        assert!(dismiss_error(&mut error, false));
        // Subsequent session capture may copy the dismissed error back to task state.
        state.error = error;
        assert!(state.queue_paused);
        assert!(state.next_prompt().is_none());
        assert_eq!(
            state.queue.front().map(String::as_str),
            Some("Keep this pending")
        );
        let goal = state.goal.as_ref().unwrap();
        assert_eq!(goal.objective, "Preserve the failed goal");
        assert_eq!(goal.status, "failed");
        assert_eq!(goal.iteration, 1);
    }

    #[test]
    fn codex_import_notice_visibility_and_redaction_protect_api_keys() {
        assert!(codex_import_notice_visible(true, "", false, true));
        assert!(!codex_import_notice_visible(false, "", false, true));
        assert!(!codex_import_notice_visible(true, "sk-set", false, true));
        assert!(!codex_import_notice_visible(true, "", true, true));
        assert!(!codex_import_notice_visible(true, "", false, false));

        let secret = "sk-raw-secret-must-not-leak";
        let candidate = cnx_runtime::codex_config::CodexImportedConfig {
            provider_id: Some("custom".into()),
            base_url: Some("https://relay.example.com/v1".into()),
            api_key: Some(secret.into()),
            model: Some("gpt-6.2-astra".into()),
            wire_api: Some("responses".into()),
            source_dir: std::path::PathBuf::from("/tmp/.codex"),
        };

        for language in [Language::Chinese, Language::English] {
            let msg = codex_import_message(language, &candidate);
            let tooltip = codex_import_tooltip(language, &candidate);
            assert!(msg.contains("relay.example.com"));
            assert!(!msg.contains(secret));
            assert!(tooltip.contains("https://relay.example.com/v1"));
            assert!(tooltip.contains("gpt-6.2-astra"));
            assert!(!tooltip.contains(secret));
        }
    }

    #[test]
    fn codex_import_button_keeps_reference_outline_geometry() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for size in 12..=20 {
                for label in ["导入 Codex", "Import Codex"] {
                    let font_size = px(size as f32);
                    let mut button = codex_import_button(label, font_size, &colors);
                    let style = button.style();
                    assert_eq!(style.size.height, Some(px(24.).into()));
                    assert_eq!(style.padding.left, Some(px(8.).into()));
                    assert_eq!(style.padding.right, Some(px(8.).into()));
                    assert_eq!(style.corner_radii.top_left, Some(px(6.).into()));
                    assert_eq!(style.border_widths.top, Some(px(1.).into()));
                    assert_eq!(style.background, Some(rgba(0x00000000).into()));
                    assert_eq!(
                        style.border_color,
                        Some(rgba(colors.settings_border).into())
                    );
                }
            }
        }
    }

    #[test]
    fn localizes_raw_transport_errors_and_retry_reasons_for_chinese_ui() {
        let raw = "Failed to receive LLM response: error sending request: connection closed before message completed";
        let zh = super::format_localized_run_error(raw, Language::Chinese);
        assert!(zh.contains("模型服务连接中断"), "got: {zh}");
        assert!(zh.contains("重试"), "got: {zh}");
        assert_eq!(
            super::format_localized_run_error(raw, Language::English),
            raw
        );

        let retry_zh =
            super::localize_retry_reason("Transient connection error: error sending request", true);
        assert!(retry_zh.contains("重建连接"), "got: {retry_zh}");

        let copied = super::error_copy_text(raw, Language::Chinese);
        assert!(
            copied.contains(raw),
            "copy payload must keep raw error: {copied}"
        );
    }

    #[test]
    fn detects_http_400_reasoning_effort_mismatch_and_recommends_compatible_effort() {
        let ds_400 = r#"LLM API returned error 400 Bad Request: {"error":{"code":"400","message":"DeepSeek V4.1 reasoning_effort only supports low, high, xhigh, max; got medium"}}"#;
        let rec =
            super::parse_reasoning_effort_mismatch(ds_400, cnx_runtime::ReasoningEffort::Medium);
        assert_eq!(rec, Some(cnx_runtime::ReasoningEffort::High));
        let notice = super::format_reasoning_effort_mismatch_notice(
            cnx_runtime::ReasoningEffort::Medium,
            cnx_runtime::ReasoningEffort::High,
            Language::Chinese,
        );
        assert_eq!(
            notice,
            "当前模型不支持「中」推理强度，请切换为「高」或「低」后重试。"
        );
        assert_eq!(
            super::format_localized_run_error(ds_400, Language::Chinese),
            notice
        );
    }
}
