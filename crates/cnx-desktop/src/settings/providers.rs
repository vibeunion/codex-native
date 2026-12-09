use super::*;
use cnx_runtime::auth::{AuthProvider, CredentialStore};
use cnx_runtime::provider_registry::{ModelSource, WireApi, CHANNEL_PRESETS};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum ProviderTab {
    #[default]
    Accounts,
    #[allow(dead_code)]
    Channels,
    Models,
    CodexSync,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) enum ModelFilter {
    #[default]
    All,
    EnabledOnly,
    DisabledOnly,
    Source(String),
}

pub(crate) fn oauth_only_provider_labels(language: Language) -> Vec<SharedString> {
    match language {
        Language::Chinese => vec![
            "ChatGPT OAuth".into(),
            "DeepSeek OAuth".into(),
            ACCOUNT_OAUTH_LABEL.into(),
            "Native OAuth".into(),
            "自定义 OAuth".into(),
        ],
        Language::English => vec![
            "ChatGPT OAuth".into(),
            "DeepSeek OAuth".into(),
            ACCOUNT_OAUTH_LABEL.into(),
            "Native OAuth".into(),
            "Custom OAuth".into(),
        ],
    }
}

pub(crate) fn provider_display_name(provider: AuthProvider) -> &'static str {
    match provider {
        AuthProvider::ChatGpt => "ChatGPT",
        AuthProvider::DeepSeek => "DeepSeek",
        AuthProvider::Anthropic => "Anthropic",
        AuthProvider::Gemini => "Gemini",
        AuthProvider::AzureOpenAi => "Azure OpenAI",
        AuthProvider::AwsBedrock => "AWS Bedrock",
        AuthProvider::Provider => "Provider",
        AuthProvider::Pi => "Native OAuth",
        AuthProvider::Custom => "Custom OAuth",
    }
}

fn source_tag(source: &ModelSource) -> String {
    match source {
        ModelSource::Channel { channel_id } => format!("ch:{channel_id}"),
        ModelSource::Account { account_id } => format!("acct:{account_id}"),
        ModelSource::ProviderPool { provider } => format!("pool:{}", provider.as_str()),
    }
}

fn badge_pill(label: impl Into<SharedString>, font_size: Pixels, bg: Rgba, fg: Rgba) -> Div {
    div()
        .px(px(6.))
        .py(px(2.))
        .rounded(px(5.))
        .bg(bg)
        .text_size(font_size)
        .text_color(fg)
        .whitespace_nowrap()
        .child(label.into())
}

impl PiDesktopApp {
    pub(super) fn provider_settings_v2(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let font_size = self.ui_text(14.);
        let small_text = self.ui_text(12.);
        let primary = cx.theme().primary;
        let (en_acct, tot_acct, en_ch, tot_ch, en_mod, tot_mod) =
            self.provider_ui.provider_registry.enabled_counts();
        let en_conn = en_acct + en_ch;
        let tot_conn = tot_acct + tot_ch;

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
        let active_bar = {
            let app = cx.entity().downgrade();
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
                            self.tr("缺少凭据", "Missing credential")
                        )
                    }
                }
                None => self
                    .tr(
                        "在下方选择服务商填写 API Key 或登录账户即可开始使用。",
                        "Pick a provider below to add an API key or sign in.",
                    )
                    .to_string(),
            };
            card(c).child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(10.))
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
                                            ),
                                    )
                                    .child(settings_caption(sub_text, font_size, c)),
                            ),
                    )
                    .when(!enabled_models.is_empty(), |row| {
                        row.child(
                            Button::new("active-model-switcher")
                                .secondary()
                                .small()
                                .h(px(30.))
                                .px(px(10.))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .text_size(small_text)
                                        .child(self.tr("切换模型", "Switch model"))
                                        .child(Icon::new(Glyph::ChevronDown).size(px(12.))),
                                )
                                .dropdown_menu_with_anchor(
                                    Anchor::BottomRight,
                                    move |mut menu, _, _| {
                                        for (key, display, src) in &enabled_models {
                                            let app = app.clone();
                                            let key_clone = key.clone();
                                            menu = menu.item(
                                                PopupMenuItem::new(format!("{display} · {src}"))
                                                    .checked(
                                                        active_key.as_deref() == Some(key.as_str()),
                                                    )
                                                    .on_click(move |_, window, cx| {
                                                        let _ = app.update(cx, |this, cx| {
                                                            this.select_managed_model(
                                                                &key_clone, window, cx,
                                                            );
                                                        });
                                                    }),
                                            );
                                        }
                                        menu
                                    },
                                ),
                        )
                    }),
            )
        };

        let is_connections = !matches!(self.provider_ui.provider_tab, ProviderTab::Models);
        let tabs = [
            (
                ProviderTab::Accounts,
                "tab-connections",
                is_connections,
                match self.language {
                    Language::Chinese => format!("服务接入 ({en_conn}/{tot_conn})"),
                    Language::English => format!("Connections ({en_conn}/{tot_conn})"),
                },
            ),
            (
                ProviderTab::Models,
                "tab-models",
                !is_connections,
                match self.language {
                    Language::Chinese => format!("模型列表 ({en_mod}/{tot_mod})"),
                    Language::English => format!("Models ({en_mod}/{tot_mod})"),
                },
            ),
        ];

        let mut root = div().v_flex().gap(px(14.)).child(active_bar).child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .children(tabs.into_iter().map(|(tab, id, active, label)| {
                    chip_button(id, active, label, font_size, primary, c).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.provider_ui.provider_tab = tab;
                            this.settings_ui.settings_error.clear();
                            cx.notify();
                        },
                    ))
                })),
        );

        if !self.status_message.is_empty() {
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

        let body = match self.provider_ui.provider_tab {
            ProviderTab::Models => self.models_tab_view(c, cx),
            ProviderTab::Accounts | ProviderTab::Channels | ProviderTab::CodexSync => {
                self.connections_tab_view(c, cx)
            }
        };

        root.child(body).into_any_element()
    }

    fn connections_tab_view(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let font_size = self.ui_text(14.);
        let small_text = self.ui_text(12.);
        let primary = cx.theme().primary;
        let creds = CredentialStore::new(CredentialStore::default_path());
        let channel_keys = creds.load_channel_keys().unwrap_or_default();
        let account_tokens = creds.load_account_tokens().unwrap_or_default();

        let mut provider_counts = std::collections::HashMap::<AuthProvider, usize>::new();
        for acct in &self.provider_ui.provider_registry.accounts {
            *provider_counts.entry(acct.provider).or_insert(0) += 1;
        }
        let has_multi_account_pool = provider_counts.values().any(|&cnt| cnt >= 2);

        let quick_connect_card = card(c)
            .p(px(16.))
            .gap(px(12.))
            .child(
                div()
                    .v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(font_size)
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(self.tr("快速添加模型服务", "Quick Add Provider")),
                    )
                    .child(settings_caption(
                        self.tr(
                            "选择常见服务商只需填写 API Key 即可使用，或使用浏览器 OAuth 登录。",
                            "Pick a preset to connect with just an API key, or sign in via browser OAuth.",
                        ),
                        font_size,
                        c,
                    )),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .children(CHANNEL_PRESETS.iter().enumerate().map(|(i, preset)| {
                        chip_button(
                            ("quick-preset", i),
                            false,
                            preset.name,
                            small_text,
                            primary,
                            c,
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_new_channel_form(Some(preset), window, cx);
                        }))
                    }))
                    .child(
                        chip_button(
                            "quick-custom-api",
                            self.provider_ui.channel_form_open && self.settings_ui.channel_advanced_open && self.provider_ui.channel_editing_id.is_none(),
                            self.tr("自定义 API", "Custom API"),
                            small_text,
                            primary,
                            c,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_new_channel_form(None, window, cx);
                        })),
                    )
                    .child(
                        chip_button(
                            "quick-scan-cli-creds",
                            false,
                            self.tr("扫描本地 CLI 凭证", "Scan Local CLI Creds"),
                            small_text,
                            primary,
                            c,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.scan_external_cli_credentials_action(window, cx);
                        })),
                    )
                    .child(
                        chip_button(
                            "quick-oauth-login",
                            self.settings_ui.oauth_panel_open,
                            self.tr("OAuth 账号登录", "OAuth Login"),
                            small_text,
                            primary,
                            c,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings_ui.oauth_panel_open = !this.settings_ui.oauth_panel_open;
                            if this.settings_ui.oauth_panel_open {
                                this.provider_ui.channel_form_open = false;
                            }
                            cx.notify();
                        })),
                    ),
            );

        let mut root = div().v_flex().gap(px(12.)).child(quick_connect_card);

        if self.provider_ui.channel_form_open {
            let key_masked = self
                .provider_ui
                .channel_key_input
                .read(cx)
                .presentation()
                .is_masked();
            let preset_name = self
                .provider_ui
                .channel_name_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            let form_title = if self.provider_ui.channel_editing_id.is_some() {
                if !preset_name.is_empty() {
                    format!(
                        "{} · {preset_name}",
                        self.tr("编辑 API 渠道", "Edit API Channel")
                    )
                } else {
                    self.tr("编辑 API 渠道", "Edit API Channel").to_string()
                }
            } else if !preset_name.is_empty() {
                format!("{} · {preset_name}", self.tr("接入", "Connect"))
            } else {
                self.tr("接入自定义 API", "Connect Custom API").to_string()
            };

            let form_card = card(c)
                .p(px(16.))
                .gap(px(12.))
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(font_size)
                                .font_medium()
                                .text_color(rgb(c.text_primary))
                                .child(form_title),
                        )
                        .child(
                            Button::new("toggle-channel-advanced")
                                .ghost()
                                .small()
                                .child(if self.settings_ui.channel_advanced_open {
                                    self.tr("收起高级选项 ▾", "Hide Advanced ▾")
                                } else {
                                    self.tr("自定义地址与高级选项 ▸", "Custom URL & Advanced ▸")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings_ui.channel_advanced_open =
                                        !this.settings_ui.channel_advanced_open;
                                    cx.notify();
                                })),
                        ),
                )
                .child(provider_field(
                    "API Key",
                    font_size,
                    div()
                        .relative()
                        .w_full()
                        .h(px(34.))
                        .child(SettingsField::new(
                            &self.provider_ui.channel_key_input,
                            settings_input(
                                Input::new(&self.provider_ui.channel_key_input),
                                px(34.),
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
                                    this.provider_ui.channel_key_input.update(cx, |state, cx| {
                                        state.toggle_masked(window, cx);
                                    });
                                    cx.notify();
                                })),
                        ),
                    c,
                ))
                .when(self.settings_ui.channel_advanced_open, |panel| {
                    panel
                        .child(provider_field(
                            self.tr("渠道名称", "Channel Name"),
                            font_size,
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
                        ))
                        .child(provider_field(
                            "Base URL",
                            font_size,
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
                        ))
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.))
                                .child(provider_field_label(
                                    self.tr("接口协议", "Wire API"),
                                    font_size,
                                    c,
                                ))
                                .child(
                                    chip_button(
                                        "wire-chat",
                                        self.provider_ui.channel_wire_api
                                            == WireApi::ChatCompletions,
                                        "Chat Completions",
                                        small_text,
                                        primary,
                                        c,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.provider_ui.channel_wire_api =
                                                WireApi::ChatCompletions;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    chip_button(
                                        "wire-responses",
                                        self.provider_ui.channel_wire_api == WireApi::Responses,
                                        "Responses",
                                        small_text,
                                        primary,
                                        c,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.provider_ui.channel_wire_api = WireApi::Responses;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    chip_button(
                                        "wire-anthropic",
                                        self.provider_ui.channel_wire_api
                                            == WireApi::AnthropicMessages,
                                        "Anthropic",
                                        small_text,
                                        primary,
                                        c,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.provider_ui.channel_wire_api =
                                                WireApi::AnthropicMessages;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    chip_button(
                                        "wire-gemini",
                                        self.provider_ui.channel_wire_api == WireApi::GeminiNative,
                                        "Gemini",
                                        small_text,
                                        primary,
                                        c,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.provider_ui.channel_wire_api =
                                                WireApi::GeminiNative;
                                            cx.notify();
                                        },
                                    )),
                                ),
                        )
                        .child(provider_field(
                            self.tr(
                                "初始模型 ID（可选，逗号分隔）",
                                "Initial Model IDs (optional, comma-separated)",
                            ),
                            font_size,
                            SettingsField::new(
                                &self.provider_ui.channel_models_input,
                                settings_input(
                                    Input::new(&self.provider_ui.channel_models_input),
                                    px(32.),
                                    font_size,
                                    c,
                                )
                                .w_full(),
                                c,
                                self.preferences.reduced_motion,
                            ),
                            c,
                        ))
                })
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            Button::new("save-channel-btn")
                                .primary()
                                .small()
                                .h(px(30.))
                                .px(px(12.))
                                .rounded(px(8.))
                                .child(self.tr("保存并启用", "Save & Connect"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_channel_form(window, cx);
                                })),
                        )
                        .child(
                            settings_secondary_button(
                                "cancel-channel-btn",
                                self.tr("取消", "Cancel"),
                                Glyph::X,
                                font_size,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.close_channel_form(window, cx);
                                    cx.notify();
                                },
                            )),
                        ),
                );
            root = root.child(form_card);
        }

        if self.settings_ui.oauth_panel_open {
            let oauth_card = card(c)
                .p(px(16.))
                .gap(px(12.))
                .child(
                    div()
                        .text_size(font_size)
                        .font_medium()
                        .text_color(rgb(c.text_primary))
                        .child(self.tr("OAuth 账号授权", "OAuth Account Sign-In")),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div().w(px(180.)).child(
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
                            div().flex_1().min_w(px(180.)).child(SettingsField::new(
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
                                        .text_size(font_size)
                                        .child(Icon::new(Glyph::LogIn).size(px(14.)))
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
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.import_default_codex_auth_account(window, cx);
                                },
                            )),
                        )
                        .child(
                            settings_secondary_button(
                                "import-codex-multi-auth",
                                self.tr("从 JSON 批量导入...", "Import Account JSON..."),
                                Glyph::FolderPlus,
                                small_text,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.import_codex_auth_files(window, cx);
                                },
                            )),
                        ),
                );
            root = root.child(oauth_card);
        }

        if self.provider_ui.provider_registry.channels.is_empty()
            && self.provider_ui.provider_registry.accounts.is_empty()
        {
            root = root.child(
                card(c).child(
                    div()
                        .px(px(16.))
                        .py(px(16.))
                        .text_size(small_text)
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.tr(
                            "尚未配置任何 API 渠道或登录账户。点击上方服务商即可一步完成接入。",
                            "No API channels or accounts configured yet. Pick a provider above to get started.",
                        )),
                ),
            );
        }

        if !self.provider_ui.provider_registry.channels.is_empty() {
            let mut list_card = card(c).child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgba(c.settings_border))
                    .text_size(small_text)
                    .font_medium()
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr("API 渠道", "API Channels")),
            );
            for (idx, channel) in self
                .provider_ui
                .provider_registry
                .channels
                .iter()
                .enumerate()
            {
                let ch_id = channel.id.clone();
                let ch_id_fetch = channel.id.clone();
                let ch_id_edit = channel.id.clone();
                let ch_id_del = channel.id.clone();
                let has_key = channel_keys.contains_key(&channel.id);
                let is_fetching =
                    self.provider_ui.channel_fetching_id.as_deref() == Some(channel.id.as_str());
                let ch_models_total = self
                    .provider_ui.provider_registry
                    .models
                    .iter()
                    .filter(|m| matches!(&m.source, ModelSource::Channel { channel_id } if channel_id == &channel.id))
                    .count();
                let ch_models_enabled = self
                    .provider_ui.provider_registry
                    .models
                    .iter()
                    .filter(|m| m.enabled && matches!(&m.source, ModelSource::Channel { channel_id } if channel_id == &channel.id))
                    .count();

                let row = div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(16.))
                    .py(px(12.))
                    .when(idx > 0, |r| {
                        r.border_t_1().border_color(rgba(c.settings_border))
                    })
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .child(
                                h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(font_size)
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(channel.name.clone()),
                                    )
                                    .child(badge_pill(
                                        if has_key {
                                            self.tr("已连接", "Key saved")
                                        } else {
                                            self.tr("未设密钥", "No key")
                                        },
                                        small_text,
                                        rgba(c.card_user_bg),
                                        if has_key {
                                            rgb(c.accent_green)
                                        } else {
                                            rgba(c.foreground_subtle)
                                        },
                                    )),
                            )
                            .child(settings_caption(
                                format!(
                                    "{} · {}/{} {}",
                                    channel.base_url,
                                    ch_models_enabled,
                                    ch_models_total,
                                    self.tr("模型已开启", "models enabled")
                                ),
                                font_size,
                                c,
                            )),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                settings_secondary_button(
                                    ("ch-fetch", idx),
                                    if is_fetching {
                                        self.tr("拉取中...", "Fetching...")
                                    } else {
                                        self.tr("拉取模型", "Fetch")
                                    },
                                    Glyph::RefreshCw,
                                    small_text,
                                )
                                .disabled(is_fetching)
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.fetch_channel_models(ch_id_fetch.clone(), window, cx);
                                    },
                                )),
                            )
                            .child(
                                settings_secondary_button(
                                    ("ch-edit", idx),
                                    self.tr("编辑", "Edit"),
                                    Glyph::Settings2,
                                    small_text,
                                )
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.open_edit_channel_form(&ch_id_edit, window, cx);
                                    },
                                )),
                            )
                            .child(SettingsSwitch::new(
                                ("ch-toggle", idx),
                                channel.enabled,
                                self.preferences.reduced_motion,
                                channel.name.clone().into(),
                                cx.listener(move |this, checked: &bool, window, cx| {
                                    this.toggle_channel_enabled(&ch_id, *checked, window, cx);
                                }),
                            ))
                            .child(
                                Button::new(("ch-del", idx))
                                    .ghost()
                                    .small()
                                    .w(px(28.))
                                    .h(px(28.))
                                    .p_0()
                                    .icon(Glyph::X)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.remove_channel_profile(&ch_id_del, window, cx);
                                    })),
                            ),
                    );
                list_card = list_card.child(row);
            }
            root = root.child(list_card);
        }

        if !self.provider_ui.provider_registry.accounts.is_empty() {
            let mut list_card = card(c).child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgba(c.settings_border))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(small_text)
                            .font_medium()
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr("已登录账户", "Signed-in Accounts")),
                    )
                    .when(has_multi_account_pool, |hdr| {
                        hdr.child(badge_pill(
                            self.tr("多账号自动故障转移", "Multi-account failover"),
                            px(11.),
                            rgba(c.selected),
                            rgb(c.accent_green),
                        ))
                    }),
            );
            for (idx, account) in self
                .provider_ui
                .provider_registry
                .accounts
                .iter()
                .enumerate()
            {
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

                let row = div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(16.))
                    .py(px(12.))
                    .when(idx > 0, |r| {
                        r.border_t_1().border_color(rgba(c.settings_border))
                    })
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(8.))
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
                                            self.tr("默认", "Default"),
                                            small_text,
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
                                        ("acct-default", idx),
                                        self.tr("设为默认", "Set default"),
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
                                ("acct-toggle", idx),
                                account.enabled,
                                self.preferences.reduced_motion,
                                account.label.clone().into(),
                                cx.listener(move |this, checked: &bool, window, cx| {
                                    this.toggle_account_enabled(&acct_id, *checked, window, cx);
                                }),
                            ))
                            .child(
                                Button::new(("acct-del", idx))
                                    .ghost()
                                    .small()
                                    .w(px(28.))
                                    .h(px(28.))
                                    .p_0()
                                    .icon(Glyph::X)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.remove_account_profile(&acct_id_del, window, cx);
                                    })),
                            ),
                    );
                list_card = list_card.child(row);
            }
            root = root.child(list_card);
        }

        let local_count = self.codex_eco.local_llm_providers.len();
        root = root.child(collapsible_card(
            "providers-local-llm",
            self.tr("本地模型服务发现 (Ollama / LM Studio)", "Local Model Discovery (Ollama / LM Studio)"),
            self.tr(
                "自动探测本机运行的 Ollama、LM Studio、llama.cpp 或 vLLM 实例并一键启用。",
                "Scan local Ollama, LM Studio, llama.cpp, or vLLM endpoints and activate with one click.",
            ),
            (local_count > 0).then(|| {
                (
                    if self.language == Language::Chinese {
                        format!("{local_count} 个本地服务")
                    } else {
                        format!("{local_count} local")
                    }
                    .into(),
                    true,
                )
            }),
            self.settings_ui.settings_expanded_cards.contains("providers-local-llm"),
            cx.listener(|this, _, _, cx| this.toggle_settings_card("providers-local-llm", cx)),
            || self.local_llm_discovery_card(c, cx),
            font_size,
            small_text,
            c,
        ));

        let codex_open = self.settings_ui.codex_sync_drawer_open
            || self.provider_ui.provider_tab == ProviderTab::CodexSync;
        let suggested_aliases_bar = self.suggested_codex_workspace_aliases();
        let alias_total: usize = suggested_aliases_bar.iter().map(|(_, n)| *n).sum();
        let alias_paths_bar: Vec<PathBuf> = suggested_aliases_bar
            .iter()
            .map(|(p, _)| p.clone())
            .collect();
        let first_alias_path = suggested_aliases_bar
            .first()
            .map(|(p, _)| p.display().to_string())
            .unwrap_or_default();
        let codex_strip = card(c).child(
            div()
                .px(px(16.))
                .py(px(12.))
                .h_flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .v_flex()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(font_size)
                                .font_medium()
                                .text_color(rgb(c.text_primary))
                                .child(self.tr("从本机 Codex 迁移 / 导入", "Import from Local Codex")),
                        )
                        .child(settings_caption(
                            if self.codex_eco.codex_workspace_unimported > 0 {
                                match self.language {
                                    Language::Chinese => format!(
                                        "发现 {} 个当前项目的未导入会话，支持同步配置与账号。",
                                        self.codex_eco.codex_workspace_unimported
                                    ),
                                    Language::English => format!(
                                        "Found {} unimported sessions for this workspace.",
                                        self.codex_eco.codex_workspace_unimported
                                    ),
                                }
                            } else if alias_total > 0 {
                                match self.language {
                                    Language::Chinese => format!(
                                        "发现同名历史路径下的 {alias_total} 个 Codex 会话（{first_alias_path}）。"
                                    ),
                                    Language::English => format!(
                                        "Found {alias_total} Codex sessions under historical path ({first_alias_path})."
                                    ),
                                }
                            } else {
                                self.tr(
                                    "从 ~/.codex 导入已有 API 渠道、账号或历史会话。",
                                    "Import channels, accounts, or historical sessions from ~/.codex.",
                                )
                                .to_string()
                            },
                            font_size,
                            c,
                        )),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(6.))
                        .when(self.codex_eco.codex_workspace_unimported == 0 && alias_total > 0, |row| {
                            row.child(
                                Button::new("quick-bind-codex-aliases")
                                    .primary()
                                    .small()
                                    .disabled(self.codex_import.codex_import_running || self.is_executing)
                                    .child(self.tr("关联并导入", "Link & Import"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.bind_codex_aliases_and_sync(
                                            alias_paths_bar.clone(),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                        })
                        .child(
                            settings_secondary_button(
                                "quick-import-codex-cfg",
                                self.tr("导入配置", "Import Config"),
                                Glyph::Download,
                                small_text,
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.import_codex_config(window, cx);
                            })),
                        )
                        .child(
                            Button::new("toggle-codex-sync-drawer")
                                .secondary()
                                .small()
                                .child(if codex_open {
                                    self.tr("收起导入面板 ▾", "Hide Import ▾")
                                } else if self.codex_eco.codex_workspace_unimported > 0 || alias_total > 0 {
                                    self.tr("管理会话同步 ▸", "Sync Sessions ▸")
                                } else {
                                    self.tr("展开导入面板 ▸", "Manage Import ▸")
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let next = !(this.settings_ui.codex_sync_drawer_open
                                        || this.provider_ui.provider_tab == ProviderTab::CodexSync);
                                    this.settings_ui.codex_sync_drawer_open = next;
                                    if !next && this.provider_ui.provider_tab == ProviderTab::CodexSync {
                                        this.provider_ui.provider_tab = ProviderTab::Accounts;
                                    }
                                    if next
                                        && this.codex_import.codex_import_discovery.is_none()
                                        && !this.codex_import.codex_import_scanning
                                    {
                                        this.scan_codex_home(None, window, cx);
                                    } else {
                                        cx.notify();
                                    }
                                })),
                        ),
                ),
        );

        root = root.child(codex_strip);
        if codex_open {
            root = root.child(self.codex_sync_tab_view(c, cx));
        }

        root.into_any_element()
    }

    fn models_tab_view(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let font_size = self.ui_text(14.);
        let small_text = self.ui_text(12.);
        let primary = cx.theme().primary;
        let query = self
            .provider_ui
            .model_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let active_key = self
            .provider_ui
            .provider_registry
            .active_model()
            .map(|m| m.key.clone());

        let mut source_filters: Vec<(String, String)> = Vec::new();
        for ch in &self.provider_ui.provider_registry.channels {
            source_filters.push((format!("ch:{}", ch.id), ch.name.clone()));
        }
        let mut seen_pools = std::collections::HashSet::new();
        for acct in &self.provider_ui.provider_registry.accounts {
            if seen_pools.insert(acct.provider) {
                source_filters.push((
                    format!("pool:{}", acct.provider.as_str()),
                    format!("{} Pool", provider_display_name(acct.provider)),
                ));
            }
        }

        let filtered_models: Vec<_> = self
            .provider_ui
            .provider_registry
            .models
            .iter()
            .filter(|m| {
                let effective_enabled = m.enabled
                    && self
                        .provider_ui
                        .provider_registry
                        .is_source_enabled(&m.source);
                let passes_filter = match &self.provider_ui.model_filter_source {
                    ModelFilter::All => true,
                    ModelFilter::EnabledOnly => effective_enabled,
                    ModelFilter::DisabledOnly => !m.enabled,
                    ModelFilter::Source(tag) => source_tag(&m.source) == *tag,
                };
                if !passes_filter {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                cnx_protocol::util::contains_ignore_case(&m.model_id, &query)
                    || cnx_protocol::util::contains_ignore_case(&m.display_name, &query)
                    || cnx_protocol::util::contains_ignore_case(
                        &self.provider_ui.provider_registry.source_label(&m.source),
                        &query,
                    )
            })
            .collect();

        let filtered_keys: Arc<Vec<String>> =
            Arc::new(filtered_models.iter().map(|m| m.key.clone()).collect());
        let keys_enable = Arc::clone(&filtered_keys);
        let keys_disable = Arc::clone(&filtered_keys);

        let mut available_targets: Vec<(ModelSource, String)> = self
            .provider_ui
            .provider_registry
            .channels
            .iter()
            .map(|ch| {
                (
                    ModelSource::Channel {
                        channel_id: ch.id.clone(),
                    },
                    ch.name.clone(),
                )
            })
            .collect();
        let mut seen_pool_targets = std::collections::HashSet::new();
        for acct in &self.provider_ui.provider_registry.accounts {
            if acct.provider.supplies_model_credential() && seen_pool_targets.insert(acct.provider)
            {
                available_targets.push((
                    ModelSource::ProviderPool {
                        provider: acct.provider,
                    },
                    format!("{} Pool", provider_display_name(acct.provider)),
                ));
            }
        }
        let current_target_label = self
            .provider_ui
            .custom_model_target
            .as_ref()
            .map(|s| self.provider_ui.provider_registry.source_label(s))
            .or_else(|| available_targets.first().map(|(_, l)| l.clone()))
            .unwrap_or_else(|| self.tr("选择目标来源", "Select target").to_string());

        let controls_card =
            card(c)
                .p(px(14.))
                .gap(px(10.))
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div().flex_1().min_w(px(200.)).child(SettingsField::new(
                                &self.provider_ui.model_search_input,
                                settings_input(
                                    Input::new(&self.provider_ui.model_search_input),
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
                            settings_secondary_button(
                                "models-enable-all",
                                self.tr("全部开启", "Enable All"),
                                Glyph::Check,
                                small_text,
                            )
                            .disabled(filtered_keys.is_empty())
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.bulk_toggle_filtered_models(
                                        (*keys_enable).clone(),
                                        true,
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        )
                        .child(
                            settings_secondary_button(
                                "models-disable-all",
                                self.tr("全部关闭", "Disable All"),
                                Glyph::X,
                                small_text,
                            )
                            .disabled(filtered_keys.is_empty())
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.bulk_toggle_filtered_models(
                                        (*keys_disable).clone(),
                                        false,
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        ),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            chip_button(
                                "mf-all",
                                self.provider_ui.model_filter_source == ModelFilter::All,
                                self.tr("全部", "All"),
                                small_text,
                                primary,
                                c,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.provider_ui.model_filter_source = ModelFilter::All;
                                cx.notify();
                            })),
                        )
                        .child(
                            chip_button(
                                "mf-on",
                                self.provider_ui.model_filter_source == ModelFilter::EnabledOnly,
                                self.tr("已开启", "Enabled"),
                                small_text,
                                primary,
                                c,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.provider_ui.model_filter_source = ModelFilter::EnabledOnly;
                                cx.notify();
                            })),
                        )
                        .child(
                            chip_button(
                                "mf-off",
                                self.provider_ui.model_filter_source == ModelFilter::DisabledOnly,
                                self.tr("已关闭", "Disabled"),
                                small_text,
                                primary,
                                c,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.provider_ui.model_filter_source = ModelFilter::DisabledOnly;
                                cx.notify();
                            })),
                        )
                        .children(source_filters.into_iter().enumerate().map(
                            |(i, (tag, label))| {
                                let active = self.provider_ui.model_filter_source
                                    == ModelFilter::Source(tag.clone());
                                chip_button(("mf-src", i), active, label, small_text, primary, c)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.provider_ui.model_filter_source =
                                            ModelFilter::Source(tag.clone());
                                        cx.notify();
                                    }))
                            },
                        )),
                )
                .when(!available_targets.is_empty(), |panel| {
                    let targets_for_menu = available_targets.clone();
                    let app_weak = cx.entity().downgrade();
                    panel.child(
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                Button::new("custom-model-target")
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
                                            .child(current_target_label)
                                            .child(Icon::new(Glyph::ChevronDown).size(px(12.))),
                                    )
                                    .dropdown_menu_with_anchor(
                                        Anchor::BottomLeft,
                                        move |mut menu, _, _| {
                                            for (src, label) in &targets_for_menu {
                                                let app = app_weak.clone();
                                                let src = src.clone();
                                                menu = menu.item(
                                                    PopupMenuItem::new(label.clone()).on_click(
                                                        move |_, _, cx| {
                                                            let _ = app.update(cx, |this, cx| {
                                                                this.provider_ui
                                                                    .custom_model_target =
                                                                    Some(src.clone());
                                                                cx.notify();
                                                            });
                                                        },
                                                    ),
                                                );
                                            }
                                            menu
                                        },
                                    ),
                            )
                            .child(
                                div().flex_1().min_w(px(180.)).child(SettingsField::new(
                                    &self.provider_ui.custom_model_input,
                                    settings_input(
                                        Input::new(&self.provider_ui.custom_model_input),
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
                                settings_secondary_button(
                                    "add-custom-model-btn",
                                    self.tr("添加模型", "Add Model"),
                                    Glyph::Plus,
                                    small_text,
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.add_custom_managed_model(window, cx);
                                    },
                                )),
                            ),
                    )
                });

        struct ManagedModelRow {
            key: String,
            display_name: String,
            model_id: String,
            source_name: String,
            enabled: bool,
            source_enabled: bool,
            is_active: bool,
            vision: cnx_runtime::VisionSupport,
            vision_override: Option<bool>,
        }

        let list_card = if filtered_models.is_empty() {
            card(c).child(
                div()
                    .px(px(16.))
                    .py(px(14.))
                    .text_size(small_text)
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr("没有匹配的模型。", "No matching models.")),
            )
        } else {
            let rows: std::sync::Arc<Vec<ManagedModelRow>> = std::sync::Arc::new(
                filtered_models
                    .iter()
                    .map(|model| {
                        let caps = self.model_capabilities_for(&model.model_id, Some(model));
                        ManagedModelRow {
                            key: model.key.clone(),
                            display_name: model.display_name.clone(),
                            model_id: model.model_id.clone(),
                            source_name: self
                                .provider_ui
                                .provider_registry
                                .source_label(&model.source),
                            enabled: model.enabled,
                            source_enabled: self
                                .provider_ui
                                .provider_registry
                                .is_source_enabled(&model.source),
                            is_active: active_key.as_deref() == Some(model.key.as_str()),
                            vision: caps.vision,
                            vision_override: model.supports_vision,
                        }
                    })
                    .collect(),
            );
            let total_rows = rows.len();
            let list_height = px((total_rows.min(8) as f32) * 56.0);
            let colors_copy = *c;
            let app_entity = cx.entity();
            let reduced_motion = self.preferences.reduced_motion;
            let is_zh = self.language == Language::Chinese;
            let mono_font = cx.theme().mono_font_family.clone();
            let danger_color: gpui::Rgba = cx.theme().danger.into();
            let source_disabled_lbl: SharedString = self.tr("来源已停用", "Source disabled").into();
            let active_lbl: SharedString = self.tr("当前使用", "Active").into();
            let use_lbl: &'static str = self.tr("使用", "Use");
            let vision_tip: &'static str = self.tr(
                "点击切换视觉输入能力：自动 → 强制视觉 → 仅文本",
                "Click to cycle vision support: Auto → Vision → Text-only",
            );

            card(c).child(
                div().w_full().h(list_height).child(
                    gpui::uniform_list(
                        "provider-models-list",
                        total_rows,
                        move |range, _window, _cx| {
                            range
                                .map(|idx| {
                                    let model = &rows[idx];
                                    let key_select = model.key.clone();
                                    let key_vision = model.key.clone();
                                    let key_toggle = model.key.clone();
                                    let key_del = model.key.clone();
                                    let app_use = app_entity.clone();
                                    let app_vision = app_entity.clone();
                                    let app_toggle = app_entity.clone();
                                    let app_del = app_entity.clone();
                                    let source_disabled_text = source_disabled_lbl.clone();
                                    let active_text = active_lbl.clone();
                                    let use_text = use_lbl;
                                    let vision_badge_lbl = match (model.vision_override, model.vision) {
                                        (Some(true), _) => {
                                            if is_zh { "👁 视觉*" } else { "👁 Vision*" }
                                        }
                                        (Some(false), _) => {
                                            if is_zh { "仅文本*" } else { "Text*" }
                                        }
                                        (None, cnx_runtime::VisionSupport::Supported) => {
                                            if is_zh { "👁 视觉" } else { "👁 Vision" }
                                        }
                                        (None, cnx_runtime::VisionSupport::Unsupported) => {
                                            if is_zh { "仅文本" } else { "Text" }
                                        }
                                        (None, cnx_runtime::VisionSupport::Unknown) => {
                                            if is_zh { "自动" } else { "Auto" }
                                        }
                                    };

                                    div()
                                        .h(px(56.))
                                        .w_full()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(12.))
                                        .px(px(16.))
                                        .when(idx > 0, |r| {
                                            r.border_t_1()
                                                .border_color(rgba(colors_copy.settings_border))
                                        })
                                        .child(
                                            div()
                                                .v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(2.))
                                                .child(
                                                    h_flex()
                                                        .flex_wrap()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .child(
                                                            div()
                                                                .text_size(font_size)
                                                                .font_medium()
                                                                .text_color(
                                                                    if model.enabled
                                                                        && model.source_enabled
                                                                    {
                                                                        rgb(colors_copy
                                                                            .text_primary)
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
                                                        .child(badge_pill(
                                                            model.source_name.clone(),
                                                            small_text,
                                                            rgba(colors_copy.selected),
                                                            rgba(colors_copy.foreground_subtle),
                                                        ))
                                                        .when(!model.source_enabled, |r| {
                                                            r.child(badge_pill(
                                                                source_disabled_text.clone(),
                                                                small_text,
                                                                rgba(colors_copy.card_user_bg),
                                                                danger_color,
                                                            ))
                                                        })
                                                        .when(model.is_active, |r| {
                                                            r.child(badge_pill(
                                                                active_text.clone(),
                                                                small_text,
                                                                rgba(colors_copy.selected),
                                                                rgb(colors_copy.accent_green),
                                                            ))
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(small_text)
                                                        .font_family(mono_font.clone())
                                                        .text_color(rgba(
                                                            colors_copy.foreground_subtle,
                                                        ))
                                                        .truncate()
                                                        .child(model.model_id.clone()),
                                                ),
                                        )
                                        .child(
                                            h_flex()
                                                .flex_shrink_0()
                                                .items_center()
                                                .gap(px(8.))
                                                .child(
                                                    Button::new(("model-vision", idx))
                                                        .ghost()
                                                        .xsmall()
                                                        .h(px(24.))
                                                        .px(px(8.))
                                                        .rounded(px(6.))
                                                        .border_1()
                                                        .border_color(rgba(colors_copy.settings_border))
                                                        .tooltip(vision_tip)
                                                        .child(
                                                            div()
                                                                .text_size(small_text)
                                                                .text_color(if model.vision.is_supported() {
                                                                    rgb(colors_copy.accent_green)
                                                                } else {
                                                                    rgba(colors_copy.foreground_subtle)
                                                                })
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
                                                .when(
                                                    !model.is_active
                                                        && model.enabled
                                                        && model.source_enabled,
                                                    |r| {
                                                        r.child(
                                                            settings_secondary_button(
                                                                ("model-use", idx),
                                                                use_text,
                                                                Glyph::Check,
                                                                small_text,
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
                                                    ("model-toggle", idx),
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
                                                    Button::new(("model-del", idx))
                                                        .ghost()
                                                        .small()
                                                        .w(px(26.))
                                                        .h(px(26.))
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
                ),
            )
        };

        div()
            .v_flex()
            .gap(px(12.))
            .child(controls_card)
            .child(list_card)
            .into_any_element()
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
