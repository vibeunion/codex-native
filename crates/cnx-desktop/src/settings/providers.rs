use super::*;
use cnx_runtime::auth::{AuthProvider, CredentialStore};
use cnx_runtime::ccswitch::CcswitchWarning;
use cnx_runtime::provider_registry::{
    wire_api_display_label, wire_api_endpoint_preview, ModelSource, WireApi, CHANNEL_PRESETS,
};
use cnx_runtime::{format_token_count_badge, ModelProbeErrorKind};

fn wire_api_short_badge(wire_api: WireApi) -> &'static str {
    match wire_api {
        WireApi::ChatCompletions => "Chat",
        WireApi::Responses => "Responses",
        WireApi::AnthropicMessages => "Anthropic",
        WireApi::GeminiNative => "Gemini",
    }
}

fn is_local_endpoint_url(base_url: &str) -> bool {
    let lower = base_url.trim().to_ascii_lowercase();
    lower.contains("://localhost")
        || lower.contains("://127.0.0.1")
        || lower.contains("://[::1]")
        || lower.contains(":11434")
        || lower.contains(":1234")
}

fn preset_api_key_url_for_channel(name: &str, base_url: &str) -> Option<&'static str> {
    let clean_base = cnx_runtime::provider_registry::normalize_base_url(base_url);
    CHANNEL_PRESETS
        .iter()
        .find(|p| {
            cnx_runtime::provider_registry::normalize_base_url(p.base_url) == clean_base
                || p.name.eq_ignore_ascii_case(name.trim())
        })
        .and_then(|p| p.api_key_url)
}

fn vendor_group_for_model_id(model_id: &str, owned_by: Option<&str>) -> Option<String> {
    if let Some((prefix, _)) = model_id.trim().split_once('/') {
        let clean = prefix.trim().to_ascii_lowercase();
        if !clean.is_empty() {
            return Some(clean);
        }
    }
    owned_by
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "system" && s != "custom")
}

fn badge_pill(label: impl Into<SharedString>, font_size: Pixels, bg: Rgba, fg: Rgba) -> Div {
    div()
        .px(px(6.))
        .py(px(2.))
        .rounded(px(5.))
        .bg(bg)
        .text_size(font_size)
        .font_features(crate::theme::tabular_nums())
        .text_color(fg)
        .whitespace_nowrap()
        .child(label.into())
}

fn probe_badge_label(probe: &cnx_runtime::ModelProbeResult, is_zh: bool) -> String {
    if probe.ok {
        format!("✓ {}ms", probe.latency_ms)
    } else {
        match (probe.error_kind, is_zh) {
            (Some(ModelProbeErrorKind::AuthFailed), true) => "✕ 密钥无效".into(),
            (Some(ModelProbeErrorKind::AuthFailed), false) => "✕ Auth failed".into(),
            (Some(ModelProbeErrorKind::ModelNotFound), true) => "✕ 模型不存在".into(),
            (Some(ModelProbeErrorKind::ModelNotFound), false) => "✕ Not found".into(),
            (Some(ModelProbeErrorKind::QuotaExceeded), true) => "✕ 配额受限".into(),
            (Some(ModelProbeErrorKind::QuotaExceeded), false) => "✕ Quota/429".into(),
            (Some(ModelProbeErrorKind::ProtocolMismatch), true) => "✕ 协议不符".into(),
            (Some(ModelProbeErrorKind::ProtocolMismatch), false) => "✕ Bad protocol".into(),
            (Some(ModelProbeErrorKind::EndpointUnreachable), true) => "✕ 无法连接".into(),
            (Some(ModelProbeErrorKind::EndpointUnreachable), false) => "✕ Unreachable".into(),
            (_, true) => "✕ 测试失败".into(),
            (_, false) => "✕ Failed".into(),
        }
    }
}

impl PiDesktopApp {
    fn resolved_provider_nav_selection(&self) -> ProviderNavSelection {
        match &self.provider_ui.selected_node {
            ProviderNavSelection::Channel(cid) => {
                if self
                    .provider_ui
                    .provider_registry
                    .channels
                    .iter()
                    .any(|c| c.id == *cid)
                {
                    ProviderNavSelection::Channel(cid.clone())
                } else {
                    self.default_fallback_nav_selection()
                }
            }
            ProviderNavSelection::OAuthPool(prov) => {
                if self
                    .provider_ui
                    .provider_registry
                    .accounts
                    .iter()
                    .any(|a| a.provider == *prov)
                {
                    ProviderNavSelection::OAuthPool(*prov)
                } else {
                    self.default_fallback_nav_selection()
                }
            }
            other => other.clone(),
        }
    }

    fn default_fallback_nav_selection(&self) -> ProviderNavSelection {
        self.provider_ui
            .provider_registry
            .channels
            .first()
            .map(|c| ProviderNavSelection::Channel(c.id.clone()))
            .or_else(|| {
                self.provider_ui
                    .provider_registry
                    .accounts
                    .first()
                    .map(|a| ProviderNavSelection::OAuthPool(a.provider))
            })
            .unwrap_or(ProviderNavSelection::AddTemplatePicker)
    }

    pub(super) fn provider_settings_v2(
        &self,
        stack_master_rail: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = self.type_scale();
        let _ = (scale.caption, scale.title, scale.heading);
        let font_size = scale.body;
        let small_text = scale.meta;
        let selected_node = self.resolved_provider_nav_selection();

        let active_model = self.provider_ui.provider_registry.active_model().cloned();
        let enabled_models: Vec<(String, String, String)> = self
            .provider_ui
            .provider_registry
            .enabled_models()
            .into_iter()
            .map(|m| {
                (
                    m.key.clone(),
                    m.display_name.clone(),
                    self.provider_ui.provider_registry.source_label(&m.source),
                )
            })
            .collect();

        let active_caps = active_model
            .as_ref()
            .map(|m| self.model_capabilities_for(&m.model_id, Some(m)));
        let active_ctx_badge = active_caps
            .as_ref()
            .and_then(|caps| caps.context_window)
            .map(format_token_count_badge)
            .filter(|s| !s.is_empty());
        let active_vision = active_caps
            .as_ref()
            .is_some_and(|caps| caps.vision.is_supported());

        let active_bar = {
            let active_key = active_model.as_ref().map(|m| m.key.clone());
            let has_cred = self.has_active_model_credential();
            let title_text = match &active_model {
                Some(m) => m.display_name.clone(),
                None => self
                    .tr("尚未选择默认模型", "No active model selected")
                    .to_string(),
            };
            let sub_text = match &active_model {
                Some(m) => {
                    let src = self.provider_ui.provider_registry.source_label(&m.source);
                    if has_cred {
                        format!("{} · {}", m.model_id, src)
                    } else {
                        format!(
                            "{} · {} ({})",
                            m.model_id,
                            src,
                            self.tr("待配置凭据", "Missing credential")
                        )
                    }
                }
                None => self
                    .tr(
                        "在下方选择预设模板填入 API Key，将自动保存并拉取可用模型。",
                        "Pick a provider template below and enter an API key to auto-discover models.",
                    )
                    .to_string(),
            };

            let is_dark_top = Theme::global(cx).is_dark();
            let active_brand = match &active_model {
                Some(m) => match &m.source {
                    ModelSource::Channel { channel_id } => self
                        .provider_ui
                        .provider_registry
                        .channels
                        .iter()
                        .find(|ch| &ch.id == channel_id)
                        .map(|ch| crate::brand_icons::infer_provider_brand(&ch.name, &ch.base_url))
                        .unwrap_or_else(|| {
                            crate::brand_icons::infer_provider_brand(&m.model_id, &self.api_base)
                        }),
                    ModelSource::Account { account_id } => self
                        .provider_ui
                        .provider_registry
                        .accounts
                        .iter()
                        .find(|a| &a.id == account_id)
                        .map(|a| crate::brand_icons::infer_oauth_brand(a.provider))
                        .unwrap_or(crate::brand_icons::ProviderBrand::OpenAi),
                    ModelSource::ProviderPool { provider } => {
                        crate::brand_icons::infer_oauth_brand(*provider)
                    }
                },
                None => {
                    crate::brand_icons::infer_provider_brand(&self.model_identifier, &self.api_base)
                }
            };

            let picker_open =
                self.provider_ui.active_model_picker_open && !enabled_models.is_empty();
            let picker_cursor = if enabled_models.is_empty() {
                0
            } else {
                self.provider_ui
                    .active_model_picker_cursor
                    .min(enabled_models.len() - 1)
            };
            let enabled_models_for_keys = enabled_models.clone();
            let enabled_models_for_list = enabled_models.clone();
            let active_key_for_btn = active_key.clone();
            let active_key_for_list = active_key.clone();

            card(c).child(
                div()
                    .v_flex()
                    .w_full()
                    .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                        if !this.provider_ui.active_model_picker_open
                            || enabled_models_for_keys.is_empty()
                        {
                            return;
                        }
                        let len = enabled_models_for_keys.len();
                        match ev.keystroke.key.as_str() {
                            "down" | "arrowdown" => {
                                this.provider_ui.active_model_picker_cursor =
                                    (this.provider_ui.active_model_picker_cursor + 1) % len;
                                cx.stop_propagation();
                                cx.notify();
                            }
                            "up" | "arrowup" => {
                                this.provider_ui.active_model_picker_cursor =
                                    if this.provider_ui.active_model_picker_cursor == 0 {
                                        len - 1
                                    } else {
                                        this.provider_ui.active_model_picker_cursor - 1
                                    };
                                cx.stop_propagation();
                                cx.notify();
                            }
                            "enter" | "return" => {
                                let idx = this.provider_ui.active_model_picker_cursor.min(len - 1);
                                let key = enabled_models_for_keys[idx].0.clone();
                                this.provider_ui.active_model_picker_open = false;
                                this.select_managed_model(&key, window, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }
                            "escape" => {
                                this.provider_ui.active_model_picker_open = false;
                                cx.stop_propagation();
                                cx.notify();
                            }
                            _ => {}
                        }
                    }))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                    .child(
                        div()
                            .h_flex()
                            .flex_1()
                            .min_w(px(220.))
                            .items_center()
                            .gap(px(10.))
                            .child(crate::brand_icons::provider_brand_badge(
                                active_brand,
                                26.,
                                is_dark_top,
                            ))
                            .child(div().size(px(8.)).rounded_full().flex_shrink_0().bg(
                                if active_model.is_some() && has_cred {
                                    rgb(c.accent_green)
                                } else {
                                    rgba(c.foreground_subtle)
                                },
                            ))
                            .child(
                                div()
                                    .v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(small_text)
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(self.tr("当前模型:", "Active model:")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(font_size)
                                                    .font_semibold()
                                                    .text_color(rgb(c.text_primary))
                                                    .truncate()
                                                    .child(title_text),
                                            )
                                            .when_some(active_ctx_badge, |row, ctx_lbl| {
                                                row.child(badge_pill(
                                                    ctx_lbl,
                                                    px(11.),
                                                    rgba(c.card_user_bg),
                                                    rgba(c.foreground_subtle),
                                                ))
                                            })
                                            .when(active_vision, |row| {
                                                row.child(
                                                    crate::brand_icons::vector_capability_pill(
                                                        Glyph::Eye,
                                                        self.tr("视觉", "Vision"),
                                                        Some(c.accent_green),
                                                        c,
                                                    ),
                                                )
                                            }),
                                    )
                                    .child(settings_caption(sub_text, font_size, c)),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(8.))
                            .when(!enabled_models.is_empty(), |row| {
                                let initial_cursor = enabled_models
                                    .iter()
                                    .position(|(k, _, _)| {
                                        active_key_for_btn.as_deref() == Some(k.as_str())
                                    })
                                    .unwrap_or(0);
                                row.child(
                                    Button::new("active-model-switcher")
                                        .secondary()
                                        .small()
                                        .selected(picker_open)
                                        .h(px(30.))
                                        .px(px(10.))
                                        .accessibility_label(self.tr(
                                            "切换当前活动模型（方向键选择，回车确认）",
                                            "Switch active model (use arrow keys and Enter)",
                                        ))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .text_size(small_text)
                                                .child(self.tr("切换模型", "Switch model"))
                                                .child(
                                                    Icon::new(if picker_open {
                                                        Glyph::ChevronUp
                                                    } else {
                                                        Glyph::ChevronDown
                                                    })
                                                    .size(px(12.)),
                                                ),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.provider_ui.active_model_picker_open =
                                                !this.provider_ui.active_model_picker_open;
                                            if this.provider_ui.active_model_picker_open {
                                                this.provider_ui.active_model_picker_cursor =
                                                    initial_cursor;
                                            }
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                Button::new("header-add-provider-btn")
                                    .primary()
                                    .small()
                                    .h(px(30.))
                                    .px(px(12.))
                                    .rounded(px(8.))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .text_size(small_text)
                                            .child(Icon::new(Glyph::Plus).size(px(13.)))
                                            .child(self.tr("添加供应商", "Add Provider")),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.select_provider_nav_node(
                                            ProviderNavSelection::AddTemplatePicker,
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    ),
                    )
                    .when(picker_open, |panel| {
                        panel.child(
                            div()
                                .id("active-model-picker-listbox")
                                .border_t_1()
                                .border_color(rgba(c.settings_border))
                                .px(px(12.))
                                .py(px(8.))
                                .max_h(px(240.))
                                .overflow_y_scroll()
                                .on_scroll(|_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .v_flex()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .px(px(6.))
                                        .pb(px(2.))
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(self.tr(
                                            "已启用模型列表（支持 ↑ / ↓ 方向键、回车切换、Esc 关闭）",
                                            "Enabled models (Up/Down arrows, Enter to select, Esc to close)",
                                        )),
                                )
                                .children(
                                    enabled_models_for_list.into_iter().enumerate().map(
                                        |(idx, (key, display, src))| {
                                            let is_current = active_key_for_list.as_deref()
                                                == Some(key.as_str());
                                            let is_cursor = idx == picker_cursor;
                                            let opt_label = format!("{display} · {src}");
                                            let a11y_label = if is_current {
                                                format!(
                                                    "{opt_label} ({})",
                                                    self.tr("当前已选", "Current")
                                                )
                                            } else {
                                                opt_label.clone()
                                            };
                                            let key_click = key.clone();
                                            Button::new(("active-model-opt", idx))
                                                .ghost()
                                                .small()
                                                .selected(is_current || is_cursor)
                                                .w_full()
                                                .justify_start()
                                                .accessibility_label(a11y_label)
                                                .child(
                                                    h_flex()
                                                        .w_full()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(8.))
                                                        .child(
                                                            h_flex()
                                                                .items_center()
                                                                .gap(px(6.))
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .w(px(14.))
                                                                        .h_flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .when(is_current, |d| {
                                                                            d.child(
                                                                                Icon::new(
                                                                                    Glyph::Check,
                                                                                )
                                                                                .size(px(12.))
                                                                                .text_color(rgb(
                                                                                    c.accent_green,
                                                                                )),
                                                                            )
                                                                        }),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .truncate()
                                                                        .text_size(small_text)
                                                                        .font_medium()
                                                                        .child(display),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
                                                                .text_color(rgba(
                                                                    c.foreground_subtle,
                                                                ))
                                                                .child(src),
                                                        ),
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.provider_ui.active_model_picker_open =
                                                        false;
                                                    this.provider_ui.active_model_picker_cursor =
                                                        idx;
                                                    this.select_managed_model(
                                                        &key_click, window, cx,
                                                    );
                                                }))
                                        },
                                    ),
                                ),
                        )
                    }),
            )
        };

        let left_rail = self.render_provider_master_rail(&selected_node, stack_master_rail, c, cx);
        let right_detail = match &selected_node {
            ProviderNavSelection::AddTemplatePicker => self.render_template_picker_pane(c, cx),
            ProviderNavSelection::Channel(cid) => self.render_channel_unified_pane(cid, c, cx),
            ProviderNavSelection::OAuthPool(provider) => {
                self.render_oauth_pool_unified_pane(*provider, c, cx)
            }
            ProviderNavSelection::LocalDiscovery => self.render_local_discovery_pane(c, cx),
            ProviderNavSelection::CodexSync => self.codex_sync_tab_view(c, cx),
        };

        let split_card = card(c).child(
            div()
                .w_full()
                .when(!stack_master_rail, |d| {
                    d.min_h(px(520.)).h_flex().items_stretch()
                })
                .when(stack_master_rail, |d| d.v_flex())
                .child(left_rail)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .p(px(18.))
                        .v_flex()
                        .gap(px(16.))
                        .child(right_detail),
                ),
        );

        let is_generic_turn_status = matches!(
            self.status_message.trim(),
            "执行失败"
                | "Failed"
                | "就绪"
                | "Ready"
                | "已停止"
                | "Stopped"
                | "正在思考..."
                | "Thinking..."
        );
        let mut root = div().v_flex().gap(px(12.)).child(active_bar);
        if !self.status_message.is_empty() && !is_generic_turn_status {
            root = root.child(
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(rgba(c.selected))
                    .text_size(small_text)
                    .text_color(rgb(c.text_primary))
                    .child(self.status_message.clone()),
            );
        }
        root.child(split_card).into_any_element()
    }

    fn render_provider_master_rail(
        &self,
        selected_node: &ProviderNavSelection,
        stacked: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let small_text = self.ui_text(12.);
        let font_size = self.ui_text(13.);
        let is_dark_rail = Theme::global(cx).is_dark();
        let creds = CredentialStore::new(CredentialStore::default_path());
        let channel_keys = creds.load_channel_keys().unwrap_or_default();
        let account_tokens = creds.load_account_tokens().unwrap_or_default();

        let (_, _, en_ch, tot_ch, _, _) = self.provider_ui.provider_registry.enabled_counts();

        let nav_row = |id: ElementId,
                       is_selected: bool,
                       brand: Option<crate::brand_icons::ProviderBrand>,
                       dot_color: Option<Rgba>,
                       title: SharedString,
                       badge: Option<SharedString>| {
            Button::new(id)
                .ghost()
                .small()
                .w_full()
                .h(px(36.))
                .px(px(8.))
                .rounded(px(8.))
                .border_1()
                .border_color(if is_selected {
                    rgba(c.dock_border_active)
                } else {
                    rgba(0x00000000)
                })
                .bg(if is_selected {
                    Hsla::from(rgb(c.card_bg))
                } else {
                    Hsla::from(rgba(0x00000000))
                })
                .justify_between()
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap(px(6.))
                                .when(is_selected, |row| {
                                    row.child(
                                        div()
                                            .w(px(2.5))
                                            .h(px(15.))
                                            .rounded_full()
                                            .flex_shrink_0()
                                            .bg(rgb(c.link)),
                                    )
                                })
                                .when_some(brand, |row, b| {
                                    row.child(crate::brand_icons::provider_brand_badge(
                                        b,
                                        18.,
                                        is_dark_rail,
                                    ))
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(font_size)
                                        .when(is_selected, |d| d.font_semibold())
                                        .when(!is_selected, |d| d.font_medium())
                                        .text_color(rgb(c.text_primary))
                                        .child(title),
                                )
                                .when_some(dot_color, |row, col| {
                                    row.child(
                                        div().size(px(6.)).rounded_full().flex_shrink_0().bg(col),
                                    )
                                }),
                        )
                        .when_some(badge, |row, b| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(5.))
                                    .bg(rgba(c.selected))
                                    .text_size(px(11.))
                                    .font_features(crate::theme::tabular_nums())
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(b),
                            )
                        }),
                )
        };

        let mut api_group = div().v_flex().gap(px(3.)).child(
            div()
                .px(px(8.))
                .pb(px(2.))
                .text_size(px(11.))
                .font_medium()
                .text_color(rgba(c.foreground_subtle))
                .child(match self.language {
                    Language::Chinese => format!("API 供应商 ({en_ch}/{tot_ch})"),
                    Language::English => format!("API Providers ({en_ch}/{tot_ch})"),
                }),
        );

        if self.provider_ui.provider_registry.channels.is_empty() {
            api_group = api_group.child(
                div()
                    .px(px(10.))
                    .py(px(6.))
                    .text_size(small_text)
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr("暂无已配置渠道", "No channels yet")),
            );
        } else {
            for (idx, ch) in self
                .provider_ui
                .provider_registry
                .channels
                .iter()
                .enumerate()
            {
                let cid = ch.id.clone();
                let is_sel =
                    matches!(selected_node, ProviderNavSelection::Channel(id) if id == &ch.id);
                let has_key = channel_keys
                    .get(&ch.id)
                    .is_some_and(|k| !k.api_key.trim().is_empty())
                    || is_local_endpoint_url(&ch.base_url);
                let dot = if ch.enabled && has_key {
                    rgb(c.accent_green)
                } else {
                    rgba(c.foreground_subtle)
                };
                let en_cnt = self
                    .provider_ui
                    .provider_registry
                    .models
                    .iter()
                    .filter(|m| {
                        m.enabled
                            && matches!(&m.source, ModelSource::Channel { channel_id } if channel_id == &ch.id)
                    })
                    .count();
                let tot_cnt = self
                    .provider_ui
                    .provider_registry
                    .models
                    .iter()
                    .filter(|m| {
                        matches!(&m.source, ModelSource::Channel { channel_id } if channel_id == &ch.id)
                    })
                    .count();

                let ch_brand = crate::brand_icons::infer_provider_brand(&ch.name, &ch.base_url);
                api_group = api_group.child(
                    nav_row(
                        ("nav-channel", idx).into(),
                        is_sel,
                        Some(ch_brand),
                        Some(dot),
                        ch.name.clone().into(),
                        Some(format!("{en_cnt}/{tot_cnt}").into()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_provider_nav_node(
                            ProviderNavSelection::Channel(cid.clone()),
                            window,
                            cx,
                        );
                    })),
                );
            }
        }

        let mut seen_oauth = Vec::<AuthProvider>::new();
        for acct in &self.provider_ui.provider_registry.accounts {
            if !seen_oauth.contains(&acct.provider) {
                seen_oauth.push(acct.provider);
            }
        }

        let mut rail = div()
            .flex_shrink_0()
            .when(!stacked, |d| d.w(px(216.)).border_r_1())
            .when(stacked, |d| d.w_full().border_b_1())
            .border_color(rgba(c.settings_border))
            .bg(rgba(c.card_user_bg))
            .p(px(10.))
            .v_flex()
            .justify_between()
            .gap(px(14.));

        let mut top_groups = div().v_flex().gap(px(14.)).child(api_group);

        if !seen_oauth.is_empty() {
            let mut oauth_group = div().v_flex().gap(px(3.)).child(
                div()
                    .px(px(8.))
                    .pb(px(2.))
                    .text_size(px(11.))
                    .font_medium()
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr("OAuth 账号池", "OAuth Accounts")),
            );
            for (idx, prov) in seen_oauth.into_iter().enumerate() {
                let is_sel =
                    matches!(selected_node, ProviderNavSelection::OAuthPool(p) if *p == prov);
                let acct_cnt = self
                    .provider_ui
                    .provider_registry
                    .accounts
                    .iter()
                    .filter(|a| a.provider == prov)
                    .count();
                let any_ready =
                    self.provider_ui.provider_registry.accounts.iter().any(|a| {
                        a.provider == prov && a.enabled && account_tokens.contains_key(&a.id)
                    });
                let dot = if any_ready {
                    rgb(c.accent_green)
                } else {
                    rgba(c.foreground_subtle)
                };
                let oauth_brand = crate::brand_icons::infer_oauth_brand(prov);
                oauth_group = oauth_group.child(
                    nav_row(
                        ("nav-oauth-pool", idx).into(),
                        is_sel,
                        Some(oauth_brand),
                        Some(dot),
                        format!("{} OAuth", provider_display_name(prov)).into(),
                        Some(format!("{acct_cnt}").into()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_provider_nav_node(
                            ProviderNavSelection::OAuthPool(prov),
                            window,
                            cx,
                        );
                    })),
                );
            }
            top_groups = top_groups.child(oauth_group);
        }

        let local_cnt = self.codex_eco.local_llm_providers.len();
        let codex_unimported = self.codex_eco.codex_workspace_unimported;
        let tools_group = div()
            .v_flex()
            .gap(px(3.))
            .pt(px(8.))
            .border_t_1()
            .border_color(rgba(c.settings_border))
            .child(
                div()
                    .px(px(8.))
                    .pb(px(2.))
                    .text_size(px(11.))
                    .font_medium()
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr("接入与生态发现", "Discovery & Sync")),
            )
            .child(
                nav_row(
                    "nav-add-template".into(),
                    matches!(selected_node, ProviderNavSelection::AddTemplatePicker),
                    None,
                    None,
                    self.tr("+ 添加供应商模板", "+ Provider Templates").into(),
                    None,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_provider_nav_node(
                        ProviderNavSelection::AddTemplatePicker,
                        window,
                        cx,
                    );
                })),
            )
            .child(
                nav_row(
                    "nav-local-llm".into(),
                    matches!(selected_node, ProviderNavSelection::LocalDiscovery),
                    Some(crate::brand_icons::ProviderBrand::Ollama),
                    None,
                    self.tr("本地服务 (Ollama)", "Local (Ollama / vLLM)").into(),
                    (local_cnt > 0).then(|| format!("{local_cnt}").into()),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_provider_nav_node(ProviderNavSelection::LocalDiscovery, window, cx);
                })),
            )
            .child(
                nav_row(
                    "nav-codex-sync".into(),
                    matches!(selected_node, ProviderNavSelection::CodexSync),
                    Some(crate::brand_icons::ProviderBrand::Codex),
                    None,
                    self.tr("Codex 迁移与同步", "Codex Sync").into(),
                    (codex_unimported > 0).then(|| format!("{codex_unimported}").into()),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_provider_nav_node(ProviderNavSelection::CodexSync, window, cx);
                })),
            );

        rail = rail.child(top_groups).child(tools_group);
        rail
    }

    fn render_template_picker_pane(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let font_size = self.ui_text(14.);
        let small_text = self.ui_text(12.);

        let header = div()
            .v_flex()
            .gap(px(4.))
            .child(
                div()
                    .text_size(font_size + px(2.))
                    .font_semibold()
                    .text_color(rgb(c.text_primary))
                    .child(self.tr("选择模型供应商模板", "Choose a Provider Template")),
            )
            .child(settings_caption(
                self.tr(
                    "点选任一预设即可在右侧详情卡中直接填入 API Key，系统将自动保存并探测远端可用模型。",
                    "Click a preset to open its detail card. Paste your API key to auto-save and discover remote models.",
                ),
                font_size,
                c,
            ));

        let is_dark_tpl = Theme::global(cx).is_dark();
        let preset_grid = div().h_flex().flex_wrap().gap(px(8.)).children(
            CHANNEL_PRESETS.iter().enumerate().map(|(idx, preset)| {
                let already_added = self
                    .provider_ui
                    .provider_registry
                    .find_matching_channel_id(preset.name, preset.base_url, preset.wire_api)
                    .is_some();
                let tpl_brand =
                    crate::brand_icons::infer_provider_brand(preset.name, preset.base_url);
                Button::new(("tpl-preset-card", idx))
                    .ghost()
                    .w(px(184.))
                    .h_auto()
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgba(c.settings_border))
                    .bg(rgba(c.card_user_bg))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.create_provider_from_preset(Some(preset), window, cx);
                    }))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .v_flex()
                            .items_start()
                            .gap(px(5.))
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_center()
                                            .gap(px(7.))
                                            .child(crate::brand_icons::provider_brand_badge(
                                                tpl_brand,
                                                20.,
                                                is_dark_tpl,
                                            ))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(font_size)
                                                    .font_medium()
                                                    .text_color(rgb(c.text_primary))
                                                    .child(preset.name),
                                            ),
                                    )
                                    .child(badge_pill(
                                        if already_added {
                                            self.tr("已添加", "Added")
                                        } else {
                                            wire_api_short_badge(preset.wire_api)
                                        },
                                        px(10.),
                                        rgba(c.selected),
                                        if already_added {
                                            rgb(c.accent_green)
                                        } else {
                                            rgba(c.foreground_subtle)
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(preset.base_url),
                            ),
                    )
            }),
        );

        let custom_and_scan_row = h_flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(
                Button::new("tpl-create-custom-provider")
                    .primary()
                    .small()
                    .h(px(32.))
                    .px(px(12.))
                    .rounded(px(8.))
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(small_text)
                            .child(Icon::new(Glyph::Plus).size(px(13.)))
                            .child(self.tr(
                                "自定义 API 网关 (OpenAI / Anthropic / Gemini / 中转)",
                                "Custom API Gateway (OpenAI / Anthropic / Gemini)",
                            )),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.create_provider_from_preset(None, window, cx);
                    })),
            )
            .child(
                settings_secondary_button(
                    "tpl-scan-local-cli-creds",
                    self.tr("扫描本机 CLI / 环境变量凭证", "Scan Local CLI / Env Creds"),
                    Glyph::RefreshCw,
                    small_text,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.scan_external_cli_credentials_action(window, cx);
                })),
            )
            .child(
                settings_secondary_button(
                    "tpl-import-codex-cfg",
                    self.tr("从 ~/.codex 一键导入渠道", "Import ~/.codex Config"),
                    Glyph::Download,
                    small_text,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.import_codex_config(window, cx);
                })),
            );

        let ccswitch_error = self.provider_ui.ccswitch_error.clone();
        let ccswitch_preview = self.provider_ui.ccswitch_preview.clone();
        let ccswitch_masked = self
            .provider_ui
            .ccswitch_link_input
            .read(cx)
            .presentation()
            .is_masked();
        let ccswitch_row = |label: &'static str, value: SharedString| {
            div()
                .h_flex()
                .items_start()
                .gap(px(8.))
                .child(
                    div()
                        .w(px(92.))
                        .flex_shrink_0()
                        .text_size(small_text)
                        .text_color(rgba(c.foreground_subtle))
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(small_text)
                        .text_color(rgb(c.text_primary))
                        .child(value),
                )
        };

        let mut ccswitch_card = div()
            .v_flex()
            .gap(px(8.))
            .p(px(14.))
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(c.settings_border))
            .bg(rgba(c.card_user_bg))
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(180.))
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(font_size)
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "从 ccswitch 链接导入",
                                        "Import from ccswitch Link",
                                    )),
                            )
                            .child(settings_caption(
                                self.tr(
                                    "支持 ccswitch://v1/import?resource=provider&app=codex 链接；先解析预览，再确认导入。",
                                    "Supports ccswitch://v1/import?resource=provider&app=codex links; parse to preview, then confirm.",
                                ),
                                font_size,
                                c,
                            )),
                    )
                    .child(
                        settings_secondary_button(
                            "ccswitch-read-clipboard-btn",
                            self.tr("读取剪贴板", "Read Clipboard"),
                            Glyph::Download,
                            small_text,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.read_ccswitch_link_from_clipboard_action(window, cx);
                        })),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div().flex_1().min_w(px(180.)).child(
                            div()
                                .relative()
                                .w_full()
                                .h(px(32.))
                                .child(SettingsField::new(
                                    &self.provider_ui.ccswitch_link_input,
                                    settings_input(
                                        Input::new(&self.provider_ui.ccswitch_link_input),
                                        px(32.),
                                        font_size,
                                        c,
                                    )
                                    .w_full()
                                    .pr(px(40.)),
                                    c,
                                    self.preferences.reduced_motion,
                                ))
                                .child(
                                    api_key_visibility_button(ccswitch_masked, self.language)
                                        .absolute()
                                        .right(px(5.))
                                        .top(px(4.))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.provider_ui.ccswitch_link_input.update(
                                                cx,
                                                |state, cx| {
                                                    state.toggle_masked(window, cx);
                                                },
                                            );
                                            cx.notify();
                                        })),
                                ),
                        ),
                    )
                    .child(
                        Button::new("ccswitch-parse-btn")
                            .secondary()
                            .small()
                            .h(px(32.))
                            .px(px(12.))
                            .rounded(px(8.))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_size(small_text)
                                    .child(Icon::new(Glyph::Download).size(px(13.)))
                                    .child(self.tr("解析链接", "Parse Link")),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.parse_ccswitch_link_action(cx);
                            })),
                    ),
            );
        if !ccswitch_error.is_empty() {
            ccswitch_card = ccswitch_card.child(
                div()
                    .text_size(small_text)
                    .text_color(rgb(c.workflow_error))
                    .child(ccswitch_error),
            );
        }
        if let Some(preview) = ccswitch_preview {
            let models_text: SharedString = if preview.models.is_empty() {
                self.tr("（未指定模型）", "(no model specified)").into()
            } else {
                preview.models.join(", ").into()
            };
            let activate_label = if self.provider_ui.ccswitch_activate {
                self.tr("导入后立即切换：开", "Activate after import: On")
            } else {
                self.tr("导入后立即切换：关", "Activate after import: Off")
            };
            let mut preview_card = div()
                .v_flex()
                .gap(px(6.))
                .p(px(12.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgba(c.settings_border))
                .bg(rgba(c.card_bg))
                .child(ccswitch_row(
                    self.tr("供应商名称", "Provider"),
                    preview.name.clone().into(),
                ))
                .child(ccswitch_row("Base URL", preview.base_url.clone().into()))
                .child(ccswitch_row(
                    self.tr("接口协议", "API Format"),
                    wire_api_display_label(preview.wire_api).into(),
                ))
                .child(ccswitch_row("API Key", preview.masked_api_key().into()))
                .child(ccswitch_row(self.tr("模型", "Model"), models_text));
            for warning in &preview.warnings {
                let warning_text = match warning {
                    CcswitchWarning::IgnoredUsageFields => self.tr(
                        "已忽略用量查询字段（不会执行链接中的脚本）。",
                        "Ignored usage query fields (scripts in links are never executed).",
                    ),
                    CcswitchWarning::IgnoredIconUrl => self.tr(
                        "已忽略 iconUrl（不会自动下载远程图标）。",
                        "Ignored iconUrl (remote icons are not downloaded).",
                    ),
                    CcswitchWarning::MultipleEndpoints => self.tr(
                        "链接包含多个 endpoint，当前仅导入第一个。",
                        "Link contains multiple endpoints; only the first one is imported.",
                    ),
                    CcswitchWarning::InsecureHttpEndpoint => self.tr(
                        "端点使用 HTTP 而非 HTTPS，请仅在可信网络中使用。",
                        "Endpoint uses HTTP instead of HTTPS; use it only on trusted networks.",
                    ),
                    CcswitchWarning::LocalOrPrivateEndpoint => self.tr(
                        "端点指向本机或内网地址，请确认你信任该服务。",
                        "Endpoint points to localhost or a private network address; import it only if you trust it.",
                    ),
                    CcswitchWarning::MissingModel => self.tr(
                        "链接未指定模型；导入后需手动添加模型。",
                        "No model in the link; add one to the provider after import.",
                    ),
                };
                preview_card = preview_card.child(
                    div()
                        .text_size(small_text)
                        .text_color(rgb(c.workflow_error))
                        .child(format!("⚠ {warning_text}")),
                );
            }
            preview_card = preview_card.child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        Button::new("ccswitch-confirm-import-btn")
                            .primary()
                            .small()
                            .h(px(30.))
                            .px(px(12.))
                            .rounded(px(8.))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_size(small_text)
                                    .child(Icon::new(Glyph::Check).size(px(13.)))
                                    .child(self.tr("确认导入", "Import")),
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm_ccswitch_import_action(window, cx);
                            })),
                    )
                    .child(
                        settings_secondary_button(
                            "ccswitch-toggle-activate-btn",
                            activate_label,
                            Glyph::Check,
                            small_text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_ccswitch_activate_action(cx);
                        })),
                    )
                    .child(
                        Button::new("ccswitch-cancel-btn")
                            .ghost()
                            .small()
                            .h(px(30.))
                            .px(px(10.))
                            .rounded(px(8.))
                            .text_size(small_text)
                            .child(self.tr("取消", "Cancel"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.cancel_ccswitch_import_action(window, cx);
                            })),
                    ),
            );
            ccswitch_card = ccswitch_card.child(preview_card);
        }

        let oauth_box = div()
            .p(px(14.))
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(c.settings_border))
            .bg(rgba(c.card_user_bg))
            .v_flex()
            .gap(px(10.))
            .child(
                div()
                    .text_size(font_size)
                    .font_medium()
                    .text_color(rgb(c.text_primary))
                    .child(self.tr(
                        "OAuth 浏览器登录与多账号导入",
                        "OAuth Sign-In & Account Import",
                    )),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div().w(px(172.)).child(
                            SettingsSelect::new(
                                "account-oauth-provider",
                                settings_select(
                                    Select::new(&self.provider_ui.account_oauth_provider),
                                    font_size,
                                    c,
                                )
                                .w_full()
                                .focus_ring(false),
                                c,
                                self.preferences.reduced_motion,
                            )
                            .w_full(),
                        ),
                    )
                    .child(
                        div().flex_1().min_w(px(150.)).child(SettingsField::new(
                            &self.provider_ui.account_label_input,
                            settings_input(
                                Input::new(&self.provider_ui.account_label_input),
                                px(32.),
                                font_size,
                                c,
                            )
                            .w_full(),
                            c,
                            self.preferences.reduced_motion,
                        )),
                    )
                    .child(
                        Button::new("add-oauth-account-btn")
                            .primary()
                            .small()
                            .h(px(32.))
                            .px(px(12.))
                            .rounded(px(8.))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(small_text)
                                    .child(Icon::new(Glyph::LogIn).size(px(13.)))
                                    .child(self.tr("浏览器登录", "Browser Login")),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_oauth_login(cx);
                            })),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        settings_secondary_button(
                            "import-codex-default-auth",
                            self.tr("导入 ~/.codex/auth.json", "Import ~/.codex/auth.json"),
                            Glyph::Download,
                            small_text,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.import_default_codex_auth_account(window, cx);
                        })),
                    )
                    .child(
                        settings_secondary_button(
                            "import-codex-multi-auth",
                            self.tr("从 JSON 批量导入账号...", "Import Account JSON..."),
                            Glyph::FolderPlus,
                            small_text,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.import_codex_auth_files(window, cx);
                        })),
                    ),
            );

        div()
            .v_flex()
            .gap(px(14.))
            .child(header)
            .child(preset_grid)
            .child(custom_and_scan_row)
            .child(ccswitch_card)
            .child(oauth_box)
            .into_any_element()
    }

    fn render_channel_unified_pane(
        &self,
        channel_id: &str,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let font_size = self.ui_text(14.);
        let small_text = self.ui_text(12.);
        let primary = cx.theme().primary;
        let mono_font = cx.theme().mono_font_family.clone();

        let Some(channel) = self
            .provider_ui
            .provider_registry
            .channels
            .iter()
            .find(|ch| ch.id == channel_id)
            .cloned()
        else {
            return self.render_template_picker_pane(c, cx);
        };

        let ch_pos = self
            .provider_ui
            .provider_registry
            .channels
            .iter()
            .position(|ch| ch.id == channel.id)
            .unwrap_or(0);
        let total_channels = self.provider_ui.provider_registry.channels.len();

        let creds = CredentialStore::new(CredentialStore::default_path());
        let has_saved_key = creds
            .get_channel_key(&channel.id)
            .ok()
            .flatten()
            .is_some_and(|k| !k.api_key.trim().is_empty());
        let is_local = is_local_endpoint_url(&channel.base_url);
        let key_masked = self
            .provider_ui
            .channel_key_input
            .read(cx)
            .presentation()
            .is_masked();
        let is_fetching =
            self.provider_ui.channel_fetching_id.as_deref() == Some(channel.id.as_str());
        let is_probing = self.provider_ui.probing_model_key.is_some();

        let ch_id_toggle = channel.id.clone();
        let ch_id_del = channel.id.clone();
        let ch_id_copy_ccswitch = channel.id.clone();
        let ch_id_probe = channel.id.clone();
        let ch_id_up = channel.id.clone();
        let ch_id_down = channel.id.clone();

        let status_badge = if !channel.enabled {
            badge_pill(
                self.tr("已停用", "Disabled"),
                small_text,
                rgba(c.card_user_bg),
                rgba(c.foreground_subtle),
            )
        } else if has_saved_key {
            badge_pill(
                self.tr("密钥已配置", "Key saved"),
                small_text,
                rgba(c.selected),
                rgb(c.accent_green),
            )
        } else if is_local {
            badge_pill(
                self.tr("本地免密直连", "Local endpoint"),
                small_text,
                rgba(c.selected),
                rgb(c.accent_green),
            )
        } else {
            badge_pill(
                self.tr("待填写 API Key", "API key needed"),
                small_text,
                rgba(c.card_user_bg),
                rgba(c.foreground_subtle),
            )
        };

        let ch_detail_brand =
            crate::brand_icons::infer_provider_brand(&channel.name, &channel.base_url);
        let is_dark_detail = Theme::global(cx).is_dark();
        let header_row = h_flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(180.))
                    .items_center()
                    .gap(px(9.))
                    .child(crate::brand_icons::provider_brand_badge(
                        ch_detail_brand,
                        24.,
                        is_dark_detail,
                    ))
                    .child(
                        div()
                            .text_size(font_size + px(3.))
                            .font_semibold()
                            .text_color(rgb(c.text_primary))
                            .truncate()
                            .child(channel.name.clone()),
                    )
                    .child(status_badge),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(6.))
                    .when(total_channels > 1, |row| {
                        row.child(
                            Button::new("ch-move-up")
                                .ghost()
                                .xsmall()
                                .h(px(26.))
                                .px(px(6.))
                                .disabled(ch_pos == 0)
                                .tooltip(self.tr("上移该供应商", "Move provider up"))
                                .child("↑")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.move_channel_order(&ch_id_up, -1, cx);
                                })),
                        )
                        .child(
                            Button::new("ch-move-down")
                                .ghost()
                                .xsmall()
                                .h(px(26.))
                                .px(px(6.))
                                .disabled(ch_pos + 1 >= total_channels)
                                .tooltip(self.tr("下移该供应商", "Move provider down"))
                                .child("↓")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.move_channel_order(&ch_id_down, 1, cx);
                                })),
                        )
                    })
                    .child(
                        settings_secondary_button(
                            "ch-copy-ccswitch-btn",
                            self.tr("复制 CC Switch", "Copy CC Switch"),
                            Glyph::Copy,
                            small_text,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_channel_ccswitch_link(&ch_id_copy_ccswitch, cx);
                        })),
                    )
                    .child(
                        settings_secondary_button(
                            "ch-quick-probe-btn",
                            if is_probing {
                                self.tr("测试中...", "Testing...")
                            } else {
                                self.tr("测试连接", "Test")
                            },
                            Glyph::Check,
                            small_text,
                        )
                        .disabled(is_probing || !channel.enabled)
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.probe_channel_quick(&ch_id_probe, window, cx);
                            },
                        )),
                    )
                    .child(SettingsSwitch::new(
                        "ch-detail-enable-switch",
                        channel.enabled,
                        self.preferences.reduced_motion,
                        channel.name.clone().into(),
                        cx.listener(move |this, checked: &bool, window, cx| {
                            this.toggle_channel_enabled(&ch_id_toggle, *checked, window, cx);
                        }),
                    ))
                    .child(
                        Button::new("ch-detail-delete-btn")
                            .ghost()
                            .small()
                            .w(px(28.))
                            .h(px(28.))
                            .p_0()
                            .tooltip(self.tr("删除该供应商", "Delete provider"))
                            .icon(Glyph::X)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.remove_channel_profile(&ch_id_del, window, cx);
                            })),
                    ),
            );

        let live_base = self
            .provider_ui
            .channel_base_input
            .read(cx)
            .value()
            .to_string();
        let active_wire = self.provider_ui.channel_wire_api;
        let endpoint_preview = wire_api_endpoint_preview(&live_base, active_wire);
        let official_key_url = preset_api_key_url_for_channel(&channel.name, &live_base);

        let protocol_options = [
            WireApi::ChatCompletions,
            WireApi::Responses,
            WireApi::AnthropicMessages,
            WireApi::GeminiNative,
        ];

        let connection_section = div()
            .v_flex()
            .gap(px(12.))
            .p(px(14.))
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(c.settings_border))
            .bg(rgba(c.card_user_bg))
            .child(
                h_flex()
                    .flex_wrap()
                    .items_start()
                    .gap(px(10.))
                    .child(
                        div().flex_1().min_w(px(180.)).child(provider_field(
                            self.tr("供应商名称", "Provider Name"),
                            small_text,
                            SettingsField::new(
                                &self.provider_ui.channel_name_input,
                                settings_input(
                                    Input::new(&self.provider_ui.channel_name_input),
                                    px(32.),
                                    font_size,
                                    c,
                                )
                                .w_full(),
                                c,
                                self.preferences.reduced_motion,
                            ),
                            c,
                        )),
                    )
                    .child(
                        div().flex_1().min_w(px(240.)).child(provider_field(
                            "Base URL",
                            small_text,
                            SettingsField::new(
                                &self.provider_ui.channel_base_input,
                                settings_input(
                                    Input::new(&self.provider_ui.channel_base_input),
                                    px(32.),
                                    font_size,
                                    c,
                                )
                                .w_full(),
                                c,
                                self.preferences.reduced_motion,
                            ),
                            c,
                        )),
                    ),
            )
            .child(
                div()
                    .v_flex()
                    .gap(px(6.))
                    .child(provider_field_label(
                        self.tr("接口协议格式 (API Format)", "API Format"),
                        small_text,
                        c,
                    ))
                    .child(
                        h_flex().flex_wrap().items_center().gap(px(6.)).children(
                            protocol_options.into_iter().enumerate().map(|(i, wire)| {
                                chip_button(
                                    ("wire-format-opt", i),
                                    active_wire == wire,
                                    wire_api_display_label(wire),
                                    px(11.5),
                                    primary,
                                    c,
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.set_selected_channel_wire_api(wire, window, cx);
                                }))
                            }),
                        ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_family(mono_font)
                            .text_color(rgba(c.foreground_subtle))
                            .truncate()
                            .child(format!(
                                "{} {endpoint_preview}",
                                self.tr("请求端点预览:", "Resolved endpoint:")
                            )),
                    ),
            )
            .child(
                div()
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(provider_field_label("API Key", small_text, c))
                            .when_some(official_key_url, |row, url| {
                                let open_target = url.to_string();
                                row.child(
                                    Button::new("open-official-api-key-url")
                                        .ghost()
                                        .xsmall()
                                        .h(px(22.))
                                        .px(px(6.))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .text_size(px(11.))
                                                .text_color(rgb(c.text_primary))
                                                .child(self.tr("获取 API Key", "Get API Key"))
                                                .child(
                                                    Icon::new(Glyph::ExternalLink).size(px(11.)),
                                                ),
                                        )
                                        .on_click(move |_, _, _| {
                                            let _ = crate::open_external::open_external_url(
                                                &open_target,
                                            );
                                        }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(34.))
                            .child(SettingsField::new(
                                &self.provider_ui.channel_key_input,
                                settings_input(
                                    Input::new(&self.provider_ui.channel_key_input),
                                    px(32.),
                                    font_size,
                                    c,
                                )
                                .w_full()
                                .pr(px(40.)),
                                c,
                                self.preferences.reduced_motion,
                            ))
                            .child(
                                api_key_visibility_button(key_masked, self.language)
                                    .absolute()
                                    .right(px(5.))
                                    .top(px(5.))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.provider_ui.channel_key_input.update(
                                            cx,
                                            |state, cx| {
                                                state.toggle_masked(window, cx);
                                            },
                                        );
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(settings_caption(
                        self.tr(
                            "失焦或按回车自动保存；首次填入密钥将自动拉取远端模型列表。",
                            "Auto-saves on blur or Enter; entering a key automatically fetches remote models.",
                        ),
                        font_size,
                        c,
                    )),
            );

        let models_section = self.render_scoped_models_section(
            ModelSource::Channel {
                channel_id: channel.id.clone(),
            },
            Some((&channel.id, is_fetching)),
            c,
            cx,
        );

        div()
            .v_flex()
            .gap(px(14.))
            .child(header_row)
            .child(connection_section)
            .child(models_section)
            .into_any_element()
    }

    fn render_oauth_pool_unified_pane(
        &self,
        provider: AuthProvider,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let font_size = self.ui_text(14.);
        let small_text = self.ui_text(12.);
        let creds = CredentialStore::new(CredentialStore::default_path());
        let account_tokens = creds.load_account_tokens().unwrap_or_default();

        let pool_accounts: Vec<_> = self
            .provider_ui
            .provider_registry
            .accounts
            .iter()
            .filter(|a| a.provider == provider)
            .cloned()
            .collect();
        let has_failover = pool_accounts.len() >= 2;

        let header = h_flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(font_size + px(3.))
                            .font_semibold()
                            .text_color(rgb(c.text_primary))
                            .child(format!("{} OAuth", provider_display_name(provider))),
                    )
                    .when(has_failover, |row| {
                        row.child(badge_pill(
                            self.tr("多账号自动故障转移", "Multi-account failover"),
                            px(11.),
                            rgba(c.selected),
                            rgb(c.accent_green),
                        ))
                    }),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        settings_secondary_button(
                            "oauth-pool-import-default",
                            self.tr("导入 ~/.codex/auth.json", "Import auth.json"),
                            Glyph::Download,
                            small_text,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.import_default_codex_auth_account(window, cx);
                        })),
                    )
                    .child(
                        settings_secondary_button(
                            "oauth-pool-add-more",
                            self.tr("添加账号", "Add Account"),
                            Glyph::Plus,
                            small_text,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.select_provider_nav_node(
                                ProviderNavSelection::AddTemplatePicker,
                                window,
                                cx,
                            );
                        })),
                    ),
            );

        let mut acct_box = div()
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(c.settings_border))
            .bg(rgba(c.card_user_bg))
            .v_flex();

        for (idx, account) in pool_accounts.iter().enumerate() {
            let acct_id = account.id.clone();
            let acct_id_default = account.id.clone();
            let acct_id_del = account.id.clone();
            let has_token = account_tokens.contains_key(&account.id);
            let mut meta_parts = vec![provider_display_name(account.provider).to_string()];
            if let Some(ref email) = account.email {
                meta_parts.push(email.clone());
            }
            if let Some(ref plan) = account.plan {
                meta_parts.push(plan.to_uppercase());
            }
            if !has_token {
                meta_parts.push(self.tr("缺少令牌", "No token").to_string());
            }

            acct_box = acct_box.child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .px(px(14.))
                    .py(px(10.))
                    .when(idx > 0, |r| {
                        r.border_t_1().border_color(rgba(c.settings_border))
                    })
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(font_size)
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .truncate()
                                            .child(account.label.clone()),
                                    )
                                    .when(account.is_default, |r| {
                                        r.child(badge_pill(
                                            self.tr("默认主账号", "Primary"),
                                            px(11.),
                                            rgba(c.selected),
                                            rgb(c.accent_green),
                                        ))
                                    }),
                            )
                            .child(settings_caption(meta_parts.join(" · "), font_size, c)),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(8.))
                            .when(!account.is_default, |r| {
                                r.child(
                                    settings_secondary_button(
                                        ("pool-acct-default", idx),
                                        self.tr("设为主账号", "Set primary"),
                                        Glyph::Check,
                                        small_text,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            this.set_default_account_profile(
                                                &acct_id_default,
                                                window,
                                                cx,
                                            );
                                        },
                                    )),
                                )
                            })
                            .child(SettingsSwitch::new(
                                ("pool-acct-toggle", idx),
                                account.enabled,
                                self.preferences.reduced_motion,
                                account.label.clone().into(),
                                cx.listener(move |this, checked: &bool, window, cx| {
                                    this.toggle_account_enabled(&acct_id, *checked, window, cx);
                                }),
                            ))
                            .child(
                                Button::new(("pool-acct-del", idx))
                                    .ghost()
                                    .small()
                                    .w(px(26.))
                                    .h(px(26.))
                                    .p_0()
                                    .icon(Glyph::X)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.remove_account_profile(&acct_id_del, window, cx);
                                    })),
                            ),
                    ),
            );
        }

        let models_section =
            self.render_scoped_models_section(ModelSource::ProviderPool { provider }, None, c, cx);

        div()
            .v_flex()
            .gap(px(14.))
            .child(header)
            .child(acct_box)
            .child(models_section)
            .into_any_element()
    }

    fn render_local_discovery_pane(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let font_size = self.ui_text(14.);
        div()
            .v_flex()
            .gap(px(12.))
            .child(
                div()
                    .v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(font_size + px(2.))
                            .font_semibold()
                            .text_color(rgb(c.text_primary))
                            .child(self.tr(
                                "本地模型服务自动发现 (Ollama / LM Studio / vLLM)",
                                "Local Model Service Discovery (Ollama / LM Studio / vLLM)",
                            )),
                    )
                    .child(settings_caption(
                        self.tr(
                            "探测本机运行中的本地推理端口，一键接入为标准供应商渠道并同步模型列表。",
                            "Scan running local inference servers and import them as managed provider channels.",
                        ),
                        font_size,
                        c,
                    )),
            )
            .child(self.local_llm_discovery_card(c, cx))
            .into_any_element()
    }

    fn render_scoped_models_section(
        &self,
        source: ModelSource,
        channel_fetch_ctx: Option<(&str, bool)>,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let font_size = self.ui_text(14.);
        let small_text = self.ui_text(12.);
        let primary = cx.theme().primary;
        let mono_font = cx.theme().mono_font_family.clone();

        let source_enabled = self
            .provider_ui
            .provider_registry
            .is_source_enabled(&source);
        let active_key = self
            .provider_ui
            .provider_registry
            .active_model()
            .map(|m| m.key.clone());

        let scoped_models: Vec<_> = self
            .provider_ui
            .provider_registry
            .models
            .iter()
            .filter(|m| m.source == source)
            .collect();
        let total_scoped = scoped_models.len();
        let enabled_scoped = scoped_models.iter().filter(|m| m.enabled).count();

        let query = self
            .provider_ui
            .model_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();

        let filtered_models: Vec<_> = scoped_models
            .iter()
            .copied()
            .filter(|m| {
                let status_ok = match self.provider_ui.model_status_filter {
                    ModelStatusFilter::All => true,
                    ModelStatusFilter::EnabledOnly => m.enabled,
                    ModelStatusFilter::DisabledOnly => !m.enabled,
                };
                if !status_ok {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                cnx_protocol::util::contains_ignore_case(&m.model_id, &query)
                    || cnx_protocol::util::contains_ignore_case(&m.display_name, &query)
            })
            .collect();

        let filtered_keys: Vec<String> = filtered_models.iter().map(|m| m.key.clone()).collect();
        let keys_enable = filtered_keys.clone();
        let keys_disable = filtered_keys.clone();

        let has_cached_discovery = channel_fetch_ctx.is_some_and(|(cid, _)| {
            self.provider_ui.discovery_channel_id.as_deref() == Some(cid)
                && !self.provider_ui.discovered_models.is_empty()
        });
        let cached_discovery_total = self.provider_ui.discovered_models.len();

        let section_header = h_flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                h_flex().items_center().gap(px(6.)).child(
                    div()
                        .text_size(font_size)
                        .font_semibold()
                        .text_color(rgb(c.text_primary))
                        .child(match self.language {
                            Language::Chinese => {
                                format!("模型列表 ({enabled_scoped}/{total_scoped})")
                            }
                            Language::English => {
                                format!("Models ({enabled_scoped}/{total_scoped})")
                            }
                        }),
                ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .when(
                        has_cached_discovery && !self.provider_ui.discovery_open,
                        |row| {
                            let pick_lbl = match self.language {
                                Language::Chinese => {
                                    format!("从远端列表挑选 ({cached_discovery_total})")
                                }
                                Language::English => {
                                    format!("Pick Remote ({cached_discovery_total})")
                                }
                            };
                            row.child(
                                Button::new("reopen-discovery-picker")
                                    .secondary()
                                    .small()
                                    .h(px(28.))
                                    .px(px(10.))
                                    .rounded(px(7.))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .text_size(small_text)
                                            .child(Icon::new(Glyph::Plus).size(px(12.)))
                                            .child(pick_lbl),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.provider_ui.discovery_open = true;
                                        cx.notify();
                                    })),
                            )
                        },
                    )
                    .when_some(channel_fetch_ctx, |row, (cid, is_fetching)| {
                        let cid_owned = cid.to_string();
                        row.child(
                            Button::new("ch-auto-fetch-models-btn")
                                .primary()
                                .small()
                                .h(px(28.))
                                .px(px(10.))
                                .rounded(px(7.))
                                .disabled(is_fetching)
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .text_size(small_text)
                                        .child(Icon::new(Glyph::RefreshCw).size(px(12.)))
                                        .child(if is_fetching {
                                            self.tr("正在自动获取...", "Fetching...")
                                        } else {
                                            self.tr("自动获取模型", "Auto-Fetch Models")
                                        }),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.fetch_channel_models(cid_owned.clone(), false, window, cx);
                                })),
                        )
                    }),
            );

        let mut container = div().v_flex().gap(px(10.)).child(section_header);

        if self.provider_ui.discovery_open && has_cached_discovery {
            container = container.child(self.render_remote_discovery_picker(&scoped_models, c, cx));
        }

        // Quick manual add + search/filter toolbar
        let add_and_filter_bar = div()
            .v_flex()
            .gap(px(8.))
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div().flex_1().min_w(px(180.)).child(SettingsField::new(
                            &self.provider_ui.custom_model_input,
                            settings_input(
                                Input::new(&self.provider_ui.custom_model_input),
                                px(32.),
                                small_text,
                                c,
                            )
                            .w_full(),
                            c,
                            self.preferences.reduced_motion,
                        )),
                    )
                    .child(
                        settings_secondary_button(
                            "scoped-add-custom-model",
                            self.tr("手动添加", "Add ID"),
                            Glyph::Plus,
                            small_text,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.add_custom_managed_model(window, cx);
                        })),
                    ),
            )
            .when(total_scoped > 0, |bar| {
                bar.child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w(px(160.))
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div().flex_1().min_w(px(120.)).child(SettingsField::new(
                                        &self.provider_ui.model_search_input,
                                        settings_input(
                                            Input::new(&self.provider_ui.model_search_input),
                                            px(32.),
                                            small_text,
                                            c,
                                        )
                                        .w_full(),
                                        c,
                                        self.preferences.reduced_motion,
                                    )),
                                )
                                .child(
                                    chip_button(
                                        "msf-all",
                                        self.provider_ui.model_status_filter
                                            == ModelStatusFilter::All,
                                        self.tr("全部", "All"),
                                        px(11.),
                                        primary,
                                        c,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.provider_ui.model_status_filter =
                                                ModelStatusFilter::All;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    chip_button(
                                        "msf-on",
                                        self.provider_ui.model_status_filter
                                            == ModelStatusFilter::EnabledOnly,
                                        self.tr("已开启", "On"),
                                        px(11.),
                                        primary,
                                        c,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.provider_ui.model_status_filter =
                                                ModelStatusFilter::EnabledOnly;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    chip_button(
                                        "msf-off",
                                        self.provider_ui.model_status_filter
                                            == ModelStatusFilter::DisabledOnly,
                                        self.tr("已关闭", "Off"),
                                        px(11.),
                                        primary,
                                        c,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.provider_ui.model_status_filter =
                                                ModelStatusFilter::DisabledOnly;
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
                                        "scoped-enable-all",
                                        self.tr("全开", "Enable All"),
                                        Glyph::Check,
                                        px(11.),
                                    )
                                    .disabled(filtered_keys.is_empty())
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            this.bulk_toggle_filtered_models(
                                                keys_enable.clone(),
                                                true,
                                                window,
                                                cx,
                                            );
                                        },
                                    )),
                                )
                                .child(
                                    settings_secondary_button(
                                        "scoped-disable-all",
                                        self.tr("全关", "Disable All"),
                                        Glyph::X,
                                        px(11.),
                                    )
                                    .disabled(filtered_keys.is_empty())
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            this.bulk_toggle_filtered_models(
                                                keys_disable.clone(),
                                                false,
                                                window,
                                                cx,
                                            );
                                        },
                                    )),
                                ),
                        ),
                )
            });

        container = container.child(add_and_filter_bar);

        if let Some(ref edit_key) = self.provider_ui.editing_metadata_model_key {
            if let Some(editing_model) = scoped_models.iter().copied().find(|m| &m.key == edit_key)
            {
                container =
                    container.child(self.render_inline_model_metadata_editor(editing_model, c, cx));
            }
        }

        if filtered_models.is_empty() {
            container = container.child(
                div()
                    .px(px(14.))
                    .py(px(14.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgba(c.settings_border))
                    .text_size(small_text)
                    .text_color(rgba(c.foreground_subtle))
                    .child(if total_scoped == 0 {
                        self.tr(
                            "当前供应商暂无模型。点击右上角「自动获取模型」或输入模型 ID 添加。",
                            "No models configured yet. Click \"Auto-Fetch Models\" or enter a model ID above.",
                        )
                    } else {
                        self.tr("没有匹配筛选条件的模型。", "No models match the current filter.")
                    }),
            );
            return container;
        }

        struct ScopedModelRow {
            key: String,
            display_name: String,
            model_id: String,
            enabled: bool,
            is_active: bool,
            has_overrides: bool,
            is_editing_meta: bool,
            is_probing: bool,
            ctx_badge: Option<String>,
            vision: cnx_runtime::VisionSupport,
            vision_override: Option<bool>,
            probe_result: Option<cnx_runtime::ModelProbeResult>,
        }

        let editing_key_ref = self.provider_ui.editing_metadata_model_key.as_deref();
        let probing_key_ref = self.provider_ui.probing_model_key.as_deref();
        let any_probing = probing_key_ref.is_some();

        let rows: Arc<Vec<ScopedModelRow>> = Arc::new(
            filtered_models
                .iter()
                .map(|model| {
                    let caps = self.model_capabilities_for(&model.model_id, Some(model));
                    let ctx_badge = caps
                        .context_window
                        .map(format_token_count_badge)
                        .filter(|s| !s.is_empty());
                    ScopedModelRow {
                        key: model.key.clone(),
                        display_name: model.display_name.clone(),
                        model_id: model.model_id.clone(),
                        enabled: model.enabled,
                        is_active: active_key.as_deref() == Some(model.key.as_str()),
                        has_overrides: model.has_personal_overrides(),
                        is_editing_meta: editing_key_ref == Some(model.key.as_str()),
                        is_probing: probing_key_ref == Some(model.key.as_str()),
                        ctx_badge,
                        vision: caps.vision,
                        vision_override: model.supports_vision,
                        probe_result: self
                            .provider_ui
                            .model_probe_results
                            .get(&model.key)
                            .cloned(),
                    }
                })
                .collect(),
        );

        let total_rows = rows.len();
        let list_height = px((total_rows.min(7) as f32) * 60.0);
        let colors_copy = *c;
        let app_entity = cx.entity();
        let reduced_motion = self.preferences.reduced_motion;
        let is_zh = self.language == Language::Chinese;
        let danger_color: Rgba = cx.theme().danger.into();
        let active_lbl: SharedString = self.tr("默认", "Active").into();
        let override_lbl: SharedString = self.tr("个人覆盖", "Custom").into();
        let use_lbl: &'static str = self.tr("使用", "Use");
        let test_lbl: &'static str = self.tr("测试", "Ping");
        let testing_lbl: &'static str = self.tr("测试中", "...");
        let vision_tip: &'static str = self.tr(
            "点击切换视觉能力：自动 → 强制视觉 → 仅文本",
            "Click to cycle vision: Auto → Vision → Text-only",
        );
        let can_reorder_models = query.is_empty()
            && self.provider_ui.model_status_filter == ModelStatusFilter::All
            && total_rows > 1;
        let meta_tip: &'static str = self.tr(
            "编辑上下文窗口、最大输出与智能配置覆盖",
            "Edit context window, max output, and capability overrides",
        );

        let list_box = div()
            .w_full()
            .h(list_height)
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(c.settings_border))
            .bg(rgb(c.card_bg))
            .overflow_hidden()
            .child(
                gpui::uniform_list(
                    "scoped-provider-models-list",
                    total_rows,
                    move |range, _window, _cx| {
                        range
                            .map(|idx| {
                                let model = &rows[idx];
                                let key_select = model.key.clone();
                                let key_vision = model.key.clone();
                                let key_probe = model.key.clone();
                                let key_meta = model.key.clone();
                                let key_up = model.key.clone();
                                let key_down = model.key.clone();
                                let key_toggle = model.key.clone();
                                let key_del = model.key.clone();
                                let app_use = app_entity.clone();
                                let app_vision = app_entity.clone();
                                let app_probe = app_entity.clone();
                                let app_meta = app_entity.clone();
                                let app_up = app_entity.clone();
                                let app_down = app_entity.clone();
                                let app_toggle = app_entity.clone();
                                let app_del = app_entity.clone();

                                let vision_badge_lbl = match (model.vision_override, model.vision) {
                                    (Some(true), _) => {
                                        if is_zh { "视觉*" } else { "Vision*" }
                                    }
                                    (Some(false), _) => {
                                        if is_zh { "仅文本*" } else { "Text*" }
                                    }
                                    (None, cnx_runtime::VisionSupport::Supported) => {
                                        if is_zh { "视觉" } else { "Vision" }
                                    }
                                    (None, cnx_runtime::VisionSupport::Unsupported) => {
                                        if is_zh { "仅文本" } else { "Text" }
                                    }
                                    (None, cnx_runtime::VisionSupport::Unknown) => {
                                        if is_zh { "自动" } else { "Auto" }
                                    }
                                };

                                div()
                                    .h(px(60.))
                                    .w_full()
                                    .overflow_hidden()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.))
                                    .px(px(14.))
                                    .when(idx > 0, |r| {
                                        r.border_t_1()
                                            .border_color(rgba(colors_copy.settings_border))
                                    })
                                    .child(
                                        div()
                                            .v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .gap(px(2.))
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .flex_shrink(1.)
                                                            .text_size(font_size)
                                                            .font_medium()
                                                            .text_color(
                                                                if model.enabled && source_enabled {
                                                                    rgb(colors_copy.text_primary)
                                                                } else {
                                                                    rgba(
                                                                        colors_copy
                                                                            .foreground_subtle,
                                                                    )
                                                                },
                                                            )
                                                            .truncate()
                                                            .child(model.display_name.clone()),
                                                    )
                                                    .when_some(
                                                        model.ctx_badge.clone(),
                                                        |r, ctx_lbl| {
                                                            r.child(badge_pill(
                                                                ctx_lbl,
                                                                px(10.5),
                                                                rgba(colors_copy.card_user_bg),
                                                                rgba(colors_copy.foreground_subtle),
                                                            ))
                                                        },
                                                    )
                                                    .when(model.is_active, |r| {
                                                        r.child(badge_pill(
                                                            active_lbl.clone(),
                                                            px(10.5),
                                                            rgba(colors_copy.selected),
                                                            rgb(colors_copy.accent_green),
                                                        ))
                                                    })
                                                    .when(model.has_overrides, |r| {
                                                        r.child(badge_pill(
                                                            override_lbl.clone(),
                                                            px(10.5),
                                                            rgba(colors_copy.selected),
                                                            rgb(colors_copy.text_primary),
                                                        ))
                                                    })
                                                    .when_some(
                                                        model.probe_result.as_ref(),
                                                        |r, probe| {
                                                            let lbl =
                                                                probe_badge_label(probe, is_zh);
                                                            r.child(badge_pill(
                                                                lbl,
                                                                px(10.5),
                                                                rgba(colors_copy.card_user_bg),
                                                                if probe.ok {
                                                                    rgb(colors_copy.accent_green)
                                                                } else {
                                                                    danger_color
                                                                },
                                                            ))
                                                        },
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_family(mono_font.clone())
                                                    .text_color(rgba(colors_copy.foreground_subtle))
                                                    .truncate()
                                                    .child(model.model_id.clone()),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .flex_shrink_0()
                                            .items_center()
                                            .gap(px(6.))
                                            .when(can_reorder_models, |r| {
                                                r.child(
                                                    Button::new(("row-move-up", idx))
                                                        .ghost()
                                                        .xsmall()
                                                        .h(px(22.))
                                                        .px(px(4.))
                                                        .disabled(idx == 0)
                                                        .child("↑")
                                                        .on_click(move |_, _, cx| {
                                                            app_up.update(cx, |this, cx| {
                                                                this.move_managed_model_order(
                                                                    &key_up, -1, cx,
                                                                );
                                                            });
                                                        }),
                                                )
                                                .child(
                                                    Button::new(("row-move-down", idx))
                                                        .ghost()
                                                        .xsmall()
                                                        .h(px(22.))
                                                        .px(px(4.))
                                                        .disabled(idx + 1 >= total_rows)
                                                        .child("↓")
                                                        .on_click(move |_, _, cx| {
                                                            app_down.update(cx, |this, cx| {
                                                                this.move_managed_model_order(
                                                                    &key_down, 1, cx,
                                                                );
                                                            });
                                                        }),
                                                )
                                            })
                                            .child(
                                                Button::new(("row-vision", idx))
                                                    .ghost()
                                                    .xsmall()
                                                    .h(px(24.))
                                                    .px(px(6.))
                                                    .rounded(px(6.))
                                                    .border_1()
                                                    .border_color(rgba(colors_copy.settings_border))
                                                    .tooltip(vision_tip)
                                                    .child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .text_color(
                                                                if model.vision.is_supported() {
                                                                    rgb(colors_copy.accent_green)
                                                                } else {
                                                                    rgba(
                                                                        colors_copy
                                                                            .foreground_subtle,
                                                                    )
                                                                },
                                                            )
                                                            .child(vision_badge_lbl),
                                                    )
                                                    .on_click(move |_, _, cx| {
                                                        app_vision.update(cx, |this, cx| {
                                                            this.cycle_managed_model_vision_override(
                                                                &key_vision,
                                                                cx,
                                                            );
                                                        });
                                                    }),
                                            )
                                            .child(
                                                Button::new(("row-probe", idx))
                                                    .ghost()
                                                    .xsmall()
                                                    .h(px(24.))
                                                    .px(px(7.))
                                                    .rounded(px(6.))
                                                    .border_1()
                                                    .border_color(rgba(colors_copy.settings_border))
                                                    .disabled(any_probing || !source_enabled)
                                                    .child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .text_color(rgb(
                                                                colors_copy.text_primary,
                                                            ))
                                                            .child(if model.is_probing {
                                                                testing_lbl
                                                            } else {
                                                                test_lbl
                                                            }),
                                                    )
                                                    .on_click(move |_, window, cx| {
                                                        app_probe.update(cx, |this, cx| {
                                                            this.probe_managed_model(
                                                                key_probe.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        });
                                                    }),
                                            )
                                            .child(
                                                Button::new(("row-meta-edit", idx))
                                                    .ghost()
                                                    .small()
                                                    .selected(model.is_editing_meta)
                                                    .w(px(26.))
                                                    .h(px(26.))
                                                    .p_0()
                                                    .tooltip(meta_tip)
                                                    .icon(Glyph::Settings2)
                                                    .on_click(move |_, window, cx| {
                                                        app_meta.update(cx, |this, cx| {
                                                            this.open_model_metadata_editor(
                                                                &key_meta, window, cx,
                                                            );
                                                        });
                                                    }),
                                            )
                                            .when(
                                                !model.is_active
                                                    && model.enabled
                                                    && source_enabled,
                                                |r| {
                                                    r.child(
                                                        settings_secondary_button(
                                                            ("row-use", idx),
                                                            use_lbl,
                                                            Glyph::Check,
                                                            px(11.),
                                                        )
                                                        .on_click(move |_, window, cx| {
                                                            app_use.update(cx, |this, cx| {
                                                                this.select_managed_model(
                                                                    &key_select,
                                                                    window,
                                                                    cx,
                                                                );
                                                            });
                                                        }),
                                                    )
                                                },
                                            )
                                            .child(SettingsSwitch::new(
                                                ("row-toggle", idx),
                                                model.enabled,
                                                reduced_motion,
                                                model.display_name.clone().into(),
                                                move |checked: &bool, window, cx| {
                                                    let checked = *checked;
                                                    app_toggle.update(cx, |this, cx| {
                                                        this.toggle_managed_model(
                                                            &key_toggle,
                                                            checked,
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                },
                                            ))
                                            .child(
                                                Button::new(("row-del", idx))
                                                    .ghost()
                                                    .small()
                                                    .w(px(24.))
                                                    .h(px(24.))
                                                    .p_0()
                                                    .icon(Glyph::X)
                                                    .on_click(move |_, window, cx| {
                                                        app_del.update(cx, |this, cx| {
                                                            this.remove_managed_model(
                                                                &key_del, window, cx,
                                                            );
                                                        });
                                                    }),
                                            ),
                                    )
                            })
                            .collect()
                    },
                )
                .size_full(),
            );

        container.child(list_box)
    }

    fn render_remote_discovery_picker(
        &self,
        existing_scoped: &[&cnx_runtime::provider_registry::ManagedModel],
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let font_size = self.ui_text(13.);
        let small_text = self.ui_text(12.);
        let primary = cx.theme().primary;
        let mono_font = cx.theme().mono_font_family.clone();

        let existing_ids: HashSet<&str> = existing_scoped
            .iter()
            .map(|m| m.model_id.as_str())
            .collect();
        let search_q = self
            .provider_ui
            .discovery_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();

        // Collect top vendor prefixes (up to 6) for instant one-click filtering on aggregators like OpenRouter/NewAPI.
        let mut vendor_counts = std::collections::HashMap::<String, usize>::new();
        for info in &self.provider_ui.discovered_models {
            if let Some(v) = vendor_group_for_model_id(&info.id, info.owned_by.as_deref()) {
                *vendor_counts.entry(v).or_insert(0) += 1;
            }
        }
        let mut top_vendors: Vec<(String, usize)> = vendor_counts.into_iter().collect();
        top_vendors.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        top_vendors.truncate(6);

        let active_vendor = self.provider_ui.discovery_vendor_filter.clone();
        let unadded_only = self.provider_ui.discovery_unadded_only;
        let hide_legacy = self.provider_ui.discovery_hide_legacy;
        let all_discovered_ids: Vec<&str> = self
            .provider_ui
            .discovered_models
            .iter()
            .map(|m| m.id.as_str())
            .collect();

        let filtered: Vec<&cnx_runtime::FetchedModelInfo> = self
            .provider_ui
            .discovered_models
            .iter()
            .filter(|info| {
                let is_added = existing_ids.contains(info.id.as_str());
                if unadded_only && is_added {
                    return false;
                }
                if hide_legacy
                    && cnx_runtime::is_superseded_gateway_model(&info.id, &all_discovered_ids)
                {
                    return false;
                }
                if let Some(ref vf) = active_vendor {
                    if vendor_group_for_model_id(&info.id, info.owned_by.as_deref()).as_deref()
                        != Some(vf.as_str())
                    {
                        return false;
                    }
                }
                if search_q.is_empty() {
                    return true;
                }
                cnx_protocol::util::contains_ignore_case(&info.id, &search_q)
                    || info
                        .display_name
                        .as_deref()
                        .is_some_and(|d| cnx_protocol::util::contains_ignore_case(d, &search_q))
                    || info
                        .owned_by
                        .as_deref()
                        .is_some_and(|o| cnx_protocol::util::contains_ignore_case(o, &search_q))
            })
            .collect();

        let selectable_filtered_ids: Vec<String> = filtered
            .iter()
            .filter(|info| !existing_ids.contains(info.id.as_str()))
            .map(|info| info.id.clone())
            .collect();

        let selected_total = self.provider_ui.discovery_selected_ids.len();
        let discovered_total = self.provider_ui.discovered_models.len();

        struct DiscoveredRow {
            id: String,
            display_name: Option<String>,
            already_added: bool,
            checked: bool,
            ctx_badge: Option<String>,
            vision: bool,
        }

        let rows: Arc<Vec<DiscoveredRow>> = Arc::new(
            filtered
                .iter()
                .map(|info| {
                    let fallback_caps = cnx_runtime::builtin_model_capabilities(&info.id);
                    let ctx_tokens = info.context_window.or(fallback_caps.context_window);
                    let vision = info
                        .supports_vision
                        .unwrap_or_else(|| fallback_caps.vision.is_supported());
                    DiscoveredRow {
                        id: info.id.clone(),
                        display_name: info.display_name.clone(),
                        already_added: existing_ids.contains(info.id.as_str()),
                        checked: self.provider_ui.discovery_selected_ids.contains(&info.id),
                        ctx_badge: ctx_tokens
                            .map(format_token_count_badge)
                            .filter(|s| !s.is_empty()),
                        vision,
                    }
                })
                .collect(),
        );

        let row_count = rows.len();
        let list_h = px((row_count.clamp(1, 6) as f32) * 40.0);
        let colors_copy = *c;
        let app_entity = cx.entity();
        let added_lbl: SharedString = self.tr("已添加", "Added").into();
        let vision_lbl: SharedString = self.tr("视觉", "Vision").into();

        div()
            .p(px(12.))
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(c.dock_border_active))
            .bg(rgba(c.card_user_bg))
            .v_flex()
            .gap(px(10.))
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(font_size)
                            .font_semibold()
                            .text_color(rgb(c.text_primary))
                            .child(match self.language {
                                Language::Chinese => format!(
                                    "挑选远端模型（共发现 {discovered_total} 个，已勾选 {selected_total} 个）"
                                ),
                                Language::English => format!(
                                    "Pick Remote Models ({discovered_total} found, {selected_total} selected)"
                                ),
                            }),
                    )
                    .child(
                        Button::new("close-discovery-picker")
                            .ghost()
                            .xsmall()
                            .h(px(24.))
                            .px(px(6.))
                            .icon(Glyph::X)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.provider_ui.discovery_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div().flex_1().min_w(px(180.)).child(SettingsField::new(
                            &self.provider_ui.discovery_search_input,
                            settings_input(
                                Input::new(&self.provider_ui.discovery_search_input),
                                px(32.),
                                small_text,
                                c,
                            )
                            .w_full(),
                            c,
                            self.preferences.reduced_motion,
                        )),
                    )
                    .child(
                        chip_button(
                            "disc-hide-legacy-toggle",
                            hide_legacy,
                            self.tr("隐藏旧版", "Hide legacy"),
                            px(11.),
                            primary,
                            c,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.provider_ui.discovery_hide_legacy =
                                !this.provider_ui.discovery_hide_legacy;
                            cx.notify();
                        })),
                    )
                    .child(
                        chip_button(
                            "disc-unadded-toggle",
                            unadded_only,
                            self.tr("仅未添加", "Unadded only"),
                            px(11.),
                            primary,
                            c,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.provider_ui.discovery_unadded_only =
                                !this.provider_ui.discovery_unadded_only;
                            cx.notify();
                        })),
                    ),
            )
            .when(top_vendors.len() > 1, |panel| {
                panel.child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            chip_button(
                                "disc-vendor-all",
                                active_vendor.is_none(),
                                self.tr("全部厂商", "All vendors"),
                                px(11.),
                                primary,
                                c,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.provider_ui.discovery_vendor_filter = None;
                                cx.notify();
                            })),
                        )
                        .children(top_vendors.into_iter().enumerate().map(|(i, (v, cnt))| {
                            let is_act = active_vendor.as_deref() == Some(v.as_str());
                            let v_click = v.clone();
                            chip_button(
                                ("disc-vendor-chip", i),
                                is_act,
                                format!("{v} ({cnt})"),
                                px(11.),
                                primary,
                                c,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.provider_ui.discovery_vendor_filter.as_deref()
                                    == Some(v_click.as_str())
                                {
                                    this.provider_ui.discovery_vendor_filter = None;
                                } else {
                                    this.provider_ui.discovery_vendor_filter =
                                        Some(v_click.clone());
                                }
                                cx.notify();
                            }))
                        })),
                )
            })
            .child(if row_count == 0 {
                div()
                    .px(px(12.))
                    .py(px(10.))
                    .text_size(small_text)
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr("没有匹配的远端模型。", "No matching remote models."))
            } else {
                div()
                    .w_full()
                    .h(list_h)
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(c.settings_border))
                    .bg(rgb(c.card_bg))
                    .overflow_hidden()
                    .child(
                        gpui::uniform_list(
                            "remote-discovered-models-list",
                            row_count,
                            move |range, _window, _cx| {
                                range
                                    .map(|idx| {
                                        let item = &rows[idx];
                                        let id_click = item.id.clone();
                                        let app_click = app_entity.clone();
                                        let already = item.already_added;
                                        let checked = item.checked;

                                        Button::new(("disc-row", idx))
                                            .ghost()
                                            .w_full()
                                            .h(px(40.))
                                            .px(px(12.))
                                            .rounded_none()
                                            .disabled(already)
                                            .justify_between()
                                            .on_click(move |_, _, cx| {
                                                app_click.update(cx, |this, cx| {
                                                    this.toggle_discovered_model_selection(
                                                        &id_click, cx,
                                                    );
                                                });
                                            })
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.))
                                                    .child(
                                                        h_flex()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .items_center()
                                                            .gap(px(8.))
                                                            .child(
                                                                div()
                                                                    .text_size(small_text)
                                                                    .font_family(mono_font.clone())
                                                                    .text_color(if checked || already {
                                                                        rgb(colors_copy.accent_green)
                                                                    } else {
                                                                        rgba(
                                                                            colors_copy
                                                                                .foreground_subtle,
                                                                        )
                                                                    })
                                                                    .child(if already || checked {
                                                                        "[✓]"
                                                                    } else {
                                                                        "[ ]"
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(small_text)
                                                                    .font_family(mono_font.clone())
                                                                    .text_color(rgb(
                                                                        colors_copy.text_primary,
                                                                    ))
                                                                    .child(match &item.display_name {
                                                                        Some(d) => format!(
                                                                            "{} ({d})",
                                                                            item.id
                                                                        ),
                                                                        None => item.id.clone(),
                                                                    }),
                                                            ),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .flex_shrink_0()
                                                            .items_center()
                                                            .gap(px(5.))
                                                            .when_some(
                                                                item.ctx_badge.clone(),
                                                                |r, ctx_b| {
                                                                    r.child(badge_pill(
                                                                        ctx_b,
                                                                        px(10.),
                                                                        rgba(
                                                                            colors_copy
                                                                                .card_user_bg,
                                                                        ),
                                                                        rgba(
                                                                            colors_copy
                                                                                .foreground_subtle,
                                                                        ),
                                                                    ))
                                                                },
                                                            )
                                                            .when(item.vision, |r| {
                                                                r.child(badge_pill(
                                                                    vision_lbl.clone(),
                                                                    px(10.),
                                                                    rgba(colors_copy.selected),
                                                                    rgb(colors_copy.accent_green),
                                                                ))
                                                            })
                                                            .when(already, |r| {
                                                                r.child(badge_pill(
                                                                    added_lbl.clone(),
                                                                    px(10.),
                                                                    rgba(colors_copy.card_user_bg),
                                                                    rgba(
                                                                        colors_copy
                                                                            .foreground_subtle,
                                                                    ),
                                                                ))
                                                            }),
                                                    ),
                                            )
                                    })
                                    .collect()
                            },
                        )
                        .size_full(),
                    )
            })
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child({
                                let select_filtered_lbl = match self.language {
                                    Language::Chinese => {
                                        format!("全选当前结果 ({})", selectable_filtered_ids.len())
                                    }
                                    Language::English => {
                                        format!("Select Filtered ({})", selectable_filtered_ids.len())
                                    }
                                };
                                Button::new("disc-select-filtered")
                                    .secondary()
                                    .small()
                                    .h(px(26.))
                                    .px(px(9.))
                                    .rounded(px(6.))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .text_size(px(11.))
                                            .child(Icon::new(Glyph::Check).size(px(11.)))
                                            .child(select_filtered_lbl),
                                    )
                                .disabled(selectable_filtered_ids.is_empty())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_all_filtered_discovered_models(
                                        selectable_filtered_ids.clone(),
                                        cx,
                                    );
                                }))
                            })
                            .child(
                                settings_secondary_button(
                                    "disc-clear-selection",
                                    self.tr("清空勾选", "Clear"),
                                    Glyph::X,
                                    px(11.),
                                )
                                .disabled(selected_total == 0)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clear_discovered_model_selection(cx);
                                })),
                            ),
                    )
                    .child(
                        Button::new("disc-import-selected-btn")
                            .primary()
                            .small()
                            .h(px(30.))
                            .px(px(12.))
                            .rounded(px(8.))
                            .disabled(selected_total == 0)
                            .child(match self.language {
                                Language::Chinese => format!("导入并启用所选 ({selected_total})"),
                                Language::English => format!("Import Selected ({selected_total})"),
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.import_selected_discovered_models(window, cx);
                            })),
                    ),
            )
    }

    fn render_inline_model_metadata_editor(
        &self,
        model: &cnx_runtime::provider_registry::ManagedModel,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let font_size = self.ui_text(13.);
        let small_text = self.ui_text(12.);
        let primary = cx.theme().primary;

        let inherited_layer = cnx_runtime::ModelMetadataLayer {
            manual_vision: None,
            detected_vision: model.detected_vision,
            manual_context_window: None,
            detected_context_window: model.detected_context_window,
            manual_max_output_tokens: None,
            detected_max_output_tokens: model.detected_max_output_tokens,
        };
        let catalog_entry = self
            .codex_eco
            .codex_model_catalog
            .iter()
            .find(|e| e.slug.eq_ignore_ascii_case(model.model_id.trim()));
        let inherited_caps = cnx_runtime::resolve_model_capabilities_with_layer(
            &model.model_id,
            inherited_layer,
            catalog_entry,
        );

        let rec_ctx_hint = inherited_caps
            .context_window
            .map(|n| format!("{} ({n})", format_token_count_badge(n)))
            .unwrap_or_else(|| self.tr("自动", "Auto").to_string());
        let rec_out_hint = inherited_caps
            .max_output_tokens
            .map(|n| format!("{} ({n})", format_token_count_badge(n)))
            .unwrap_or_else(|| self.tr("自动", "Auto").to_string());

        let cur_vision = self.provider_ui.meta_vision_override;

        div()
            .p(px(12.))
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(c.dock_border_active))
            .bg(rgba(c.card_user_bg))
            .v_flex()
            .gap(px(10.))
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(font_size)
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(format!(
                                        "{} · {}",
                                        self.tr("模型参数与能力配置", "Model Metadata"),
                                        model.model_id
                                    )),
                            )
                            .child(badge_pill(
                                if model.has_personal_overrides() {
                                    self.tr("个人覆盖已生效", "Personal Override")
                                } else {
                                    self.tr("智能推荐生效中", "Smart Recommended")
                                },
                                px(10.5),
                                rgba(c.selected),
                                rgb(c.accent_green),
                            )),
                    )
                    .child(
                        Button::new("close-meta-editor")
                            .ghost()
                            .xsmall()
                            .h(px(22.))
                            .px(px(6.))
                            .icon(Glyph::X)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.provider_ui.editing_metadata_model_key = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(150.))
                            .v_flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "显示别名（留空使用模型 ID）",
                                        "Display Name (blank = model ID)",
                                    )),
                            )
                            .child(SettingsField::new(
                                &self.provider_ui.meta_display_name_input,
                                settings_input(
                                    Input::new(&self.provider_ui.meta_display_name_input),
                                    px(32.),
                                    small_text,
                                    c,
                                )
                                .w_full(),
                                c,
                                self.preferences.reduced_motion,
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .v_flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(match self.language {
                                        Language::Chinese => {
                                            format!("上下文窗口（推荐: {rec_ctx_hint}）")
                                        }
                                        Language::English => {
                                            format!("Context Window (rec: {rec_ctx_hint})")
                                        }
                                    }),
                            )
                            .child(SettingsField::new(
                                &self.provider_ui.meta_context_window_input,
                                settings_input(
                                    Input::new(&self.provider_ui.meta_context_window_input),
                                    px(32.),
                                    small_text,
                                    c,
                                )
                                .w_full(),
                                c,
                                self.preferences.reduced_motion,
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .v_flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(match self.language {
                                        Language::Chinese => {
                                            format!("最大输出（推荐: {rec_out_hint}）")
                                        }
                                        Language::English => {
                                            format!("Max Output (rec: {rec_out_hint})")
                                        }
                                    }),
                            )
                            .child(SettingsField::new(
                                &self.provider_ui.meta_max_output_input,
                                settings_input(
                                    Input::new(&self.provider_ui.meta_max_output_input),
                                    px(32.),
                                    small_text,
                                    c,
                                )
                                .w_full(),
                                c,
                                self.preferences.reduced_motion,
                            )),
                    ),
            )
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
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("输入模态:", "Input Modality:")),
                            )
                            .child(
                                chip_button(
                                    "meta-vis-auto",
                                    cur_vision.is_none(),
                                    self.tr("智能推断", "Smart Auto"),
                                    px(11.),
                                    primary,
                                    c,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.provider_ui.meta_vision_override = None;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                chip_button(
                                    "meta-vis-on",
                                    cur_vision == Some(true),
                                    self.tr("支持图像/视觉", "Vision"),
                                    px(11.),
                                    primary,
                                    c,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.provider_ui.meta_vision_override = Some(true);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                chip_button(
                                    "meta-vis-off",
                                    cur_vision == Some(false),
                                    self.tr("仅纯文本", "Text Only"),
                                    px(11.),
                                    primary,
                                    c,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.provider_ui.meta_vision_override = Some(false);
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                settings_secondary_button(
                                    "meta-restore-smart",
                                    self.tr("恢复智能推荐", "Restore Recommended"),
                                    Glyph::RefreshCw,
                                    px(11.),
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.restore_editing_model_smart_defaults(window, cx);
                                    },
                                )),
                            )
                            .child(
                                Button::new("meta-apply-btn")
                                    .primary()
                                    .small()
                                    .h(px(28.))
                                    .px(px(12.))
                                    .rounded(px(7.))
                                    .child(self.tr("应用", "Apply"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.commit_editing_model_metadata(window, cx);
                                    })),
                            ),
                    ),
            )
    }

    fn codex_sync_tab_view(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let font_size = self.ui_text(14.);
        let small_text = self.ui_text(12.);
        let primary = cx.theme().primary;

        let bound_aliases = self.project_overrides.codex_source_roots.clone();
        let suggested_aliases = self.suggested_codex_workspace_aliases();

        let sync_label = match (self.language, self.codex_eco.codex_workspace_unimported) {
            (Language::Chinese, n) if n > 0 => format!("立即同步当前项目 ({n})"),
            (Language::Chinese, _) => "立即同步当前项目".to_string(),
            (Language::English, n) if n > 0 => format!("Sync Current Project ({n})"),
            (Language::English, _) => "Sync Current Project".to_string(),
        };
        let last_sync_caption = self.codex_eco.codex_last_sync_at.map(|ts| {
            let ago = desktop_state::now().saturating_sub(ts);
            match self.language {
                Language::Chinese => {
                    if ago < 60 {
                        format!("上次同步：{} 秒前", ago.max(1))
                    } else {
                        format!("上次同步：{} 分钟前", ago / 60)
                    }
                }
                Language::English => {
                    if ago < 60 {
                        format!("Last synced {}s ago", ago.max(1))
                    } else {
                        format!("Last synced {}m ago", ago / 60)
                    }
                }
            }
        });

        let auto_card = card(c)
            .child(setting_row(
                self.tr("实时增量同步当前项目的 Codex 会话", "Live incremental Codex sync"),
                self.tr(
                    "启动与后台自动监听 ~/.codex 变化，增量同步新会话、新消息与标题修改（默认过滤 codex exec 后台调用）。",
                    "Watches ~/.codex for new sessions, messages, and renamed titles (codex exec filtered by default).",
                ),
                SettingsSwitch::new(
                    "codex-auto-sync-toggle",
                    self.provider_ui.provider_registry.auto_sync_codex_sessions,
                    self.preferences.reduced_motion,
                    self.tr("自动同步 Codex 会话", "Auto-sync Codex sessions").into(),
                    cx.listener(|this, checked: &bool, window, cx| {
                        this.provider_ui.provider_registry.auto_sync_codex_sessions = *checked;
                        this.save_provider_registry();
                        if *checked {
                            this.sync_current_workspace_codex_sessions(window, cx);
                        } else {
                            cx.notify();
                        }
                    }),
                )
                .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        Button::new("codex-sync-current-btn")
                            .primary()
                            .small()
                            .h(px(28.))
                            .px(px(10.))
                            .rounded(px(7.))
                            .disabled(self.codex_import.codex_import_running || self.is_executing)
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(small_text)
                                    .child(Icon::new(Glyph::RefreshCw).size(px(13.)))
                                    .child(sync_label),
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.sync_current_workspace_codex_sessions(window, cx);
                            })),
                    )
                    .child(
                        settings_secondary_button(
                            "codex-sync-import-config",
                            self.tr("从 Codex 导入渠道与账号", "Import Codex Channels & Accounts"),
                            Glyph::Download,
                            small_text,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.import_codex_config(window, cx);
                        })),
                    )
                    .when_some(last_sync_caption, |row, caption| {
                        row.child(settings_caption(caption, font_size, c))
                    }),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .v_flex()
                    .gap(px(6.))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(settings_caption(
                                self.tr(
                                    "Codex 命名 Profile（一键切换 / 显式写回 ~/.codex/config.toml）：",
                                    "Codex Named Profiles (switch locally or sync back to ~/.codex/config.toml):",
                                ),
                                font_size,
                                c,
                            ))
                            .child(
                                settings_secondary_button(
                                    "sync-profile-to-codex-toml",
                                    self.tr("写回 ~/.codex/config.toml", "Sync to config.toml"),
                                    Glyph::Check,
                                    small_text,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.sync_active_profile_to_codex_toml(cx);
                                })),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .when(self.codex_eco.codex_profiles.is_empty(), |row| {
                                row.child(settings_caption(
                                    self.tr(
                                        "尚未在 ~/.codex/config.toml 检测到 `[profiles.*]`；可用 `/profile` 或点击右侧按钮创建当前激活配置。",
                                        "No `[profiles.*]` found in ~/.codex/config.toml; click Sync to save current preset.",
                                    ),
                                    font_size,
                                    c,
                                ))
                            })
                            .children(self.codex_eco.codex_profiles.iter().enumerate().map(|(idx, prof)| {
                                let name_click = prof.name.clone();
                                let active =
                                    self.codex_eco.active_codex_profile.as_deref() == Some(prof.name.as_str());
                                let desc = prof.model.as_deref().unwrap_or("default");
                                Button::new(("codex-profile-chip", idx))
                                    .ghost()
                                    .small()
                                    .selected(active)
                                    .child(format!("{} ({})", prof.name, desc))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.apply_codex_profile(&name_click, window, cx);
                                    }))
                            })),
                    ),
            )
            .when(!bound_aliases.is_empty(), |panel| {
                panel
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(10.))
                            .v_flex()
                            .gap(px(6.))
                            .child(settings_caption(
                                self.tr("已关联的历史项目路径：", "Linked historical workspace paths:"),
                                font_size,
                                c,
                            ))
                            .child(
                                h_flex()
                                    .flex_wrap()
                                    .gap(px(6.))
                                    .children(bound_aliases.into_iter().enumerate().map(
                                        |(i, alias)| {
                                            let alias_remove = alias.clone();
                                            Button::new(("codex-alias-unbind", i))
                                                .secondary()
                                                .small()
                                                .h(px(24.))
                                                .px(px(8.))
                                                .rounded(px(6.))
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .gap(px(4.))
                                                        .text_size(small_text)
                                                        .child(alias)
                                                        .child(Icon::new(Glyph::X).size(px(11.))),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.unbind_codex_alias(&alias_remove, cx);
                                                }))
                                        },
                                    )),
                            ),
                    )
            })
            .when(!suggested_aliases.is_empty(), |panel| {
                panel
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(10.))
                            .v_flex()
                            .gap(px(6.))
                            .child(settings_caption(
                                self.tr(
                                    "发现同名历史项目路径（可一键关联并同步旧会话）：",
                                    "Detected historical Codex paths with the same folder name:",
                                ),
                                font_size,
                                c,
                            ))
                            .children(suggested_aliases.into_iter().enumerate().map(
                                |(i, (path, count))| {
                                    let bind_path = path.clone();
                                    let bind_label = match self.language {
                                        Language::Chinese => format!("关联并同步 ({count})"),
                                        Language::English => format!("Link & Sync ({count})"),
                                    };
                                    h_flex()
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(small_text)
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(path.display().to_string()),
                                        )
                                        .child(
                                            Button::new(("codex-alias-bind", i))
                                                .secondary()
                                                .small()
                                                .h(px(24.))
                                                .px(px(8.))
                                                .rounded(px(6.))
                                                .disabled(
                                                    self.codex_import.codex_import_running || self.is_executing,
                                                )
                                                .child(div().text_size(small_text).child(bind_label))
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.bind_codex_alias_and_sync(
                                                            bind_path.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                )),
                                        )
                                },
                            )),
                    )
            })
            .when(!self.codex_eco.codex_candidate_homes.is_empty(), |panel| {
                panel
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(10.))
                            .v_flex()
                            .gap(px(6.))
                            .child(settings_caption(
                                self.tr("已自动发现的 Codex 数据目录：", "Auto-detected Codex directories:"),
                                font_size,
                                c,
                            ))
                            .child(
                                h_flex()
                                    .flex_wrap()
                                    .gap(px(6.))
                                    .children(self.codex_eco.codex_candidate_homes.iter().enumerate().map(|(i, path)| {
                                        let active = self
                                            .codex_import.codex_import_discovery
                                            .as_ref()
                                            .is_some_and(|d| d.codex_home == *path);
                                        let path_clone = path.clone();
                                        chip_button(
                                            ("codex-home-cand", i),
                                            active,
                                            path.display().to_string(),
                                            small_text,
                                            primary,
                                            c,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.scan_codex_home(Some(path_clone.clone()), window, cx);
                                        }))
                                    })),
                            ),
                    )
            });

        let manual_io_card = card(c).child(setting_row(
            self.tr(
                "单个会话 JSON 导入 / 导出",
                "Single Session JSON Import / Export",
            ),
            self.tr(
                "手动导入单个 Codex 会话 JSON 文件，或把当前会话导出为兼容 JSON。",
                "Import a single Codex session JSON file or export the active session.",
            ),
            div()
                .h_flex()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .child(
                    settings_secondary_button(
                        "import-codex-session",
                        self.tr("导入", "Import"),
                        Glyph::Upload,
                        font_size,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.import_codex_session(window, cx);
                    })),
                )
                .child(
                    settings_secondary_button(
                        "export-codex-session",
                        self.tr("导出", "Export"),
                        Glyph::Download,
                        font_size,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.export_codex_session(window, cx);
                    })),
                )
                .into_any_element(),
            false,
            c,
        ));

        div()
            .v_flex()
            .gap(px(12.))
            .child(auto_card)
            .child(self.codex_import_card(c, cx))
            .child(manual_io_card)
            .into_any_element()
    }
}
