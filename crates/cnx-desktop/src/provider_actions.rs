use super::*;
use cnx_runtime::auth::{parse_codex_auth_json, AuthProvider, CredentialStore, StoredApiKey};
use cnx_runtime::provider_registry::{
    normalize_base_url, ChannelPreset, ChannelProfile, ChannelSource, ModelSource, WireApi,
};

impl PiDesktopApp {
    pub(crate) fn has_active_model_credential(&self) -> bool {
        let creds = CredentialStore::new(CredentialStore::default_path());
        self.provider_ui
            .provider_registry
            .has_any_credential(&creds, &self.api_key)
    }

    pub(crate) fn sync_active_target_to_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let creds = CredentialStore::new(CredentialStore::default_path());
        let env_fallback = (!self.api_key.trim().is_empty()).then_some(self.api_key.as_str());
        if let Some(target) = self
            .provider_ui
            .provider_registry
            .resolve_active_target(&creds, env_fallback)
        {
            self.model_identifier = target.model_id.clone();
            self.preferences.model = target.model_id.clone();
            self.api_base = target.base_url.clone();
            self.preferences.api_base = Some(target.base_url.clone());
            if let Some(token) = target.bearer_token.filter(|t| !t.trim().is_empty()) {
                self.api_key = token;
            }
            self.settings_ui
                .settings_base_input
                .update(cx, |input, cx| {
                    input.set_value(self.api_base.clone(), window, cx);
                });
            self.settings_ui
                .settings_model_input
                .update(cx, |input, cx| {
                    input.set_value(self.model_identifier.clone(), window, cx);
                });
        }
    }

    pub(crate) fn save_provider_registry(&mut self) {
        if let Err(err) = self
            .provider_ui
            .provider_registry_store
            .save(&self.provider_ui.provider_registry)
        {
            self.settings_ui.settings_error =
                format!("{}: {err:#}", self.tr("保存配置失败", "Save failed"));
        }
    }

    pub(crate) fn select_managed_model(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        if self
            .provider_ui
            .provider_registry
            .set_active_model_by_key(key)
        {
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
            let effective = self.effective_model_id();
            self.apply_reasoning_effort_for_model(&effective);
            self.persist_active_session();
            cx.notify();
        }
    }

    pub(crate) fn select_codex_catalog_model(
        &mut self,
        slug: &str,
        display_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        if self
            .provider_ui
            .provider_registry
            .ensure_and_activate_catalog_model(slug, display_name)
            .is_some()
        {
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
        } else {
            self.model_identifier = slug.to_string();
            self.preferences.model = slug.to_string();
            self.settings_ui.settings_saved = false;
            let model_owned = slug.to_string();
            self.settings_ui
                .settings_model_input
                .update(cx, |input, cx| {
                    input.set_value(model_owned, window, cx);
                });
        }
        let effective = self.effective_model_id();
        self.apply_reasoning_effort_for_model(&effective);
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn model_capabilities_for(
        &self,
        model_id: &str,
        managed: Option<&cnx_runtime::provider_registry::ManagedModel>,
    ) -> cnx_runtime::ModelCapabilities {
        let catalog_entry = self
            .codex_eco
            .codex_model_catalog
            .iter()
            .find(|e| e.slug.eq_ignore_ascii_case(model_id.trim()));
        cnx_runtime::resolve_model_capabilities(
            model_id,
            managed.and_then(|m| m.supports_vision),
            managed.and_then(|m| m.detected_vision),
            catalog_entry,
        )
    }

    pub(crate) fn active_model_capabilities(&self) -> cnx_runtime::ModelCapabilities {
        let effective = self.effective_model_id();
        let active_managed = self
            .provider_ui
            .provider_registry
            .active_model()
            .filter(|m| m.model_id.eq_ignore_ascii_case(effective.trim()));
        self.model_capabilities_for(&effective, active_managed)
    }

    pub(crate) fn apply_reasoning_effort_for_model(&mut self, model_id: &str) {
        let managed = self
            .provider_ui
            .provider_registry
            .active_model()
            .filter(|m| m.model_id.eq_ignore_ascii_case(model_id.trim()));
        let caps = self.model_capabilities_for(model_id, managed);
        if !caps.supports_reasoning() {
            self.preferences.reasoning_effort = cnx_runtime::ReasoningEffort::Default;
            return;
        }
        if let Some(&remembered) = self.preferences.model_reasoning_efforts.get(model_id) {
            self.preferences.reasoning_effort = caps.clamp_effort(remembered);
        } else if let Some(default_effort) = caps.default_reasoning_effort {
            self.preferences.reasoning_effort = default_effort;
        } else {
            self.preferences.reasoning_effort =
                caps.clamp_effort(self.preferences.reasoning_effort);
        }
    }

    pub(crate) fn cycle_managed_model_vision_override(
        &mut self,
        key: &str,
        cx: &mut Context<Self>,
    ) {
        let current = self
            .provider_ui
            .provider_registry
            .models
            .iter()
            .find(|m| m.key == key)
            .and_then(|m| m.supports_vision);
        let next = match current {
            None => Some(true),
            Some(true) => Some(false),
            Some(false) => None,
        };
        if self
            .provider_ui
            .provider_registry
            .set_model_vision_override(key, next)
        {
            self.save_provider_registry();
            self.status_message = match next {
                Some(true) => self
                    .tr("已标记该模型支持视觉输入", "Marked model as vision-capable")
                    .into(),
                Some(false) => self
                    .tr("已标记该模型仅支持文本", "Marked model as text-only")
                    .into(),
                None => self
                    .tr(
                        "已恢复模型视觉能力自动识别",
                        "Reset model vision detection to Auto",
                    )
                    .into(),
            };
            cx.notify();
        }
    }

    pub(crate) fn first_enabled_vision_model_key(&self) -> Option<(String, String)> {
        self.provider_ui
            .provider_registry
            .enabled_models()
            .into_iter()
            .find(|m| {
                self.model_capabilities_for(&m.model_id, Some(m))
                    .vision
                    .is_supported()
            })
            .map(|m| (m.key.clone(), m.display_name.clone()))
    }

    pub(crate) fn selected_oauth_provider_for_add(&self, cx: &App) -> Option<AuthProvider> {
        let idx = self
            .provider_ui
            .account_oauth_provider
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(0);
        Some(match idx {
            0 => AuthProvider::ChatGpt,
            1 => AuthProvider::DeepSeek,
            2 => AuthProvider::Provider,
            3 => AuthProvider::Pi,
            _ => AuthProvider::Custom,
        })
    }

    pub(crate) fn toggle_account_enabled(
        &mut self,
        account_id: &str,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .provider_ui
            .provider_registry
            .toggle_account(account_id, enabled)
        {
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn set_default_account_profile(
        &mut self,
        account_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .provider_ui
            .provider_registry
            .set_default_account(account_id)
        {
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn remove_account_profile(
        &mut self,
        account_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .provider_ui
            .provider_registry
            .remove_account(account_id)
        {
            let store = CredentialStore::new(CredentialStore::default_path());
            let _ = store.remove_account_token(account_id);
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn import_codex_auth_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(
                self.tr(
                    "选择一个或多个 Codex 账号 JSON 文件",
                    "Select one or more Codex account JSON files",
                )
                .into(),
            ),
        });
        cx.spawn_in(window, async move |this, cx| {
            let paths = receiver
                .await
                .ok()
                .and_then(|res| res.ok())
                .flatten()
                .unwrap_or_default();
            if paths.is_empty() {
                return;
            }
            let parsed_items = cx
                .background_executor()
                .spawn(async move {
                    let mut out = Vec::new();
                    for path in paths {
                        let file_label = path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .map(str::to_string);
                        match crate::execution::read_file_utf8_bounded(&path, 1024 * 1024) {
                            Ok(raw) => match parse_codex_auth_json(&raw) {
                                Ok(parsed) => out.push(Ok((file_label, parsed))),
                                Err(err) => out.push(Err(format!("{}: {err}", path.display()))),
                            },
                            Err(err) => out.push(Err(format!("{}: {err}", path.display()))),
                        }
                    }
                    out
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let creds = CredentialStore::new(CredentialStore::default_path());
                let mut added = 0usize;
                let mut updated = 0usize;
                let mut errors = Vec::new();
                for item in parsed_items {
                    match item {
                        Ok((file_label, parsed)) => {
                            if parsed.access_token.is_some() {
                                match this.provider_ui.provider_registry.upsert_codex_account(
                                    &parsed,
                                    file_label.as_deref(),
                                    &creds,
                                ) {
                                    Ok((_, true)) => added += 1,
                                    Ok((_, false)) => updated += 1,
                                    Err(err) => errors.push(err.to_string()),
                                }
                            } else if let Some(key) = parsed.api_key {
                                let (ch_id, is_new) =
                                    this.provider_ui.provider_registry.upsert_channel(
                                        ChannelProfile {
                                            id: String::new(),
                                            name: file_label.unwrap_or_else(|| "Codex Key".into()),
                                            base_url: "https://api.openai.com/v1".into(),
                                            wire_api: WireApi::Responses,
                                            enabled: true,
                                            source: ChannelSource::CodexConfig,
                                            created_at: desktop_state::now(),
                                        },
                                        &[
                                            ("GPT-5.4", "gpt-5.4"),
                                            ("GPT-5.3 Codex", "gpt-5.3-codex"),
                                        ],
                                    );
                                let _ = creds.save_channel_key(
                                    &ch_id,
                                    StoredApiKey {
                                        api_key: key,
                                        api_base: Some("https://api.openai.com/v1".into()),
                                    },
                                );
                                if is_new {
                                    added += 1;
                                } else {
                                    updated += 1;
                                }
                            } else {
                                errors.push(
                                    this.tr(
                                        "文件中未找到 access_token 或 OPENAI_API_KEY",
                                        "No access_token or OPENAI_API_KEY found in file",
                                    )
                                    .into(),
                                );
                            }
                        }
                        Err(err) => errors.push(err),
                    }
                }
                this.save_provider_registry();
                this.sync_active_target_to_fields(window, cx);
                if added > 0 || updated > 0 {
                    this.native_ui.show_onboard_banner = false;
                    this.status_message = match this.language {
                        Language::Chinese => {
                            format!("已导入账号：新增 {added} 个，更新 {updated} 个")
                        }
                        Language::English => {
                            format!("Imported accounts: {added} added, {updated} updated")
                        }
                    };
                }
                if !errors.is_empty() {
                    this.settings_ui.settings_error = errors.join(" | ");
                } else {
                    this.settings_ui.settings_error.clear();
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn import_default_codex_auth_account(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(codex_dir) = cnx_runtime::codex_config::default_codex_dir() else {
            self.settings_ui.settings_error = self
                .tr("未找到 ~/.codex 目录。", "Could not locate ~/.codex.")
                .into();
            cx.notify();
            return;
        };
        let auth_path = codex_dir.join("auth.json");
        cx.spawn_in(window, async move |this, cx| {
            let parsed_res = cx
                .background_executor()
                .spawn(async move {
                    let raw = crate::execution::read_file_utf8_bounded(&auth_path, 1024 * 1024)
                        .map_err(|_| None)?;
                    parse_codex_auth_json(&raw).map_err(|err| Some(format!("{err:#}")))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let parsed = match parsed_res {
                    Ok(p) => p,
                    Err(None) => {
                        this.settings_ui.settings_error = this
                            .tr(
                                "未找到 ~/.codex/auth.json。",
                                "Could not read ~/.codex/auth.json.",
                            )
                            .into();
                        cx.notify();
                        return;
                    }
                    Err(Some(err_msg)) => {
                        this.settings_ui.settings_error = err_msg;
                        cx.notify();
                        return;
                    }
                };
                if parsed.access_token.is_none() {
                    this.settings_ui.settings_error = this
                        .tr(
                            "~/.codex/auth.json 中未包含 OAuth access_token，请尝试使用渠道导入。",
                            "~/.codex/auth.json does not contain an OAuth access_token; try importing channels instead.",
                        )
                        .into();
                    cx.notify();
                    return;
                }
                let creds = CredentialStore::new(CredentialStore::default_path());
                match this
                    .provider_ui.provider_registry
                    .upsert_codex_account(&parsed, None, &creds)
                {
                    Ok((_, is_new)) => {
                        this.save_provider_registry();
                        this.sync_active_target_to_fields(window, cx);
                        this.native_ui.show_onboard_banner = false;
                        this.settings_ui.settings_error.clear();
                        this.status_message = if is_new {
                            this.tr(
                                "已从 ~/.codex/auth.json 添加账号",
                                "Added account from ~/.codex/auth.json",
                            )
                        } else {
                            this.tr(
                                "已更新 ~/.codex/auth.json 账号",
                                "Updated account from ~/.codex/auth.json",
                            )
                        }
                        .into();
                    }
                    Err(err) => {
                        this.settings_ui.settings_error = format!("{err:#}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn open_new_channel_form(
        &mut self,
        preset: Option<&ChannelPreset>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.provider_ui.channel_form_open = true;
        self.provider_ui.channel_editing_id = preset.and_then(|p| {
            self.provider_ui
                .provider_registry
                .find_matching_channel_id(p.name, p.base_url, p.wire_api)
        });
        self.settings_ui.channel_advanced_open = preset.is_none();
        self.settings_ui.oauth_panel_open = false;
        self.settings_ui.settings_error.clear();
        if let Some(preset) = preset {
            self.provider_ui.channel_name_input.update(cx, |input, cx| {
                input.set_value(preset.name, window, cx);
            });
            self.provider_ui.channel_base_input.update(cx, |input, cx| {
                input.set_value(preset.base_url, window, cx);
            });
            self.provider_ui.channel_wire_api = preset.wire_api;
            let models_csv = preset
                .default_models
                .iter()
                .map(|(_, id)| *id)
                .collect::<Vec<_>>()
                .join(", ");
            self.provider_ui
                .channel_models_input
                .update(cx, |input, cx| {
                    input.set_value(models_csv, window, cx);
                });
        } else {
            self.provider_ui
                .channel_name_input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.provider_ui
                .channel_base_input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.provider_ui
                .channel_models_input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.provider_ui.channel_wire_api = WireApi::ChatCompletions;
        }
        self.provider_ui
            .channel_key_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    pub(crate) fn open_edit_channel_form(
        &mut self,
        channel_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(channel) = self
            .provider_ui
            .provider_registry
            .channels
            .iter()
            .find(|c| c.id == channel_id)
            .cloned()
        else {
            return;
        };
        self.provider_ui.channel_form_open = true;
        self.provider_ui.channel_editing_id = Some(channel.id);
        self.settings_ui.channel_advanced_open = true;
        self.settings_ui.oauth_panel_open = false;
        self.provider_ui.channel_wire_api = channel.wire_api;
        self.provider_ui.channel_name_input.update(cx, |input, cx| {
            input.set_value(channel.name, window, cx);
        });
        self.provider_ui.channel_base_input.update(cx, |input, cx| {
            input.set_value(channel.base_url, window, cx);
        });
        self.provider_ui
            .channel_key_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.provider_ui
            .channel_models_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.settings_ui.settings_error.clear();
        cx.notify();
    }

    pub(crate) fn close_channel_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.provider_ui.channel_form_open = false;
        self.provider_ui.channel_editing_id = None;
        self.settings_ui.channel_advanced_open = false;
        self.provider_ui
            .channel_name_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.provider_ui
            .channel_base_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.provider_ui
            .channel_models_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.provider_ui
            .channel_key_input
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    pub(crate) fn save_channel_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.provider_ui.channel_form_open {
            return;
        }
        let name = self
            .provider_ui
            .channel_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let base_url = normalize_base_url(&self.provider_ui.channel_base_input.read(cx).value());
        let api_key = self
            .provider_ui
            .channel_key_input
            .read(cx)
            .unmask_value()
            .trim()
            .to_string();
        let models_raw = self
            .provider_ui
            .channel_models_input
            .read(cx)
            .value()
            .to_string();

        if name.is_empty() || !desktop_state::validate_endpoint(&base_url) {
            self.settings_ui.settings_error = self
                .tr(
                    "请输入渠道名称与有效的 HTTP(S) Base URL。",
                    "Enter a channel name and a valid HTTP(S) Base URL.",
                )
                .into();
            cx.notify();
            return;
        }

        let creds = CredentialStore::new(CredentialStore::default_path());
        let was_editing = self.provider_ui.channel_editing_id.is_some();
        let (channel_id, created_new_channel) =
            if let Some(editing_id) = self.provider_ui.channel_editing_id.clone() {
                self.provider_ui.provider_registry.update_channel(
                    &editing_id,
                    name,
                    base_url.clone(),
                    self.provider_ui.channel_wire_api,
                );
                (editing_id, false)
            } else {
                let model_ids: Vec<(String, String)> = models_raw
                    .split([',', '\n', '，'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|id| (id.to_string(), id.to_string()))
                    .collect();
                let model_refs: Vec<(&str, &str)> = model_ids
                    .iter()
                    .map(|(a, b)| (a.as_str(), b.as_str()))
                    .collect();
                self.provider_ui.provider_registry.upsert_channel(
                    ChannelProfile {
                        id: String::new(),
                        name,
                        base_url: base_url.clone(),
                        wire_api: self.provider_ui.channel_wire_api,
                        enabled: true,
                        source: ChannelSource::Manual,
                        created_at: desktop_state::now(),
                    },
                    &model_refs,
                )
            };

        if !api_key.is_empty() {
            if let Err(err) = creds.save_channel_key(
                &channel_id,
                StoredApiKey {
                    api_key: api_key.clone(),
                    api_base: Some(base_url),
                },
            ) {
                if created_new_channel {
                    self.provider_ui
                        .provider_registry
                        .remove_channel(&channel_id);
                }
                self.settings_ui.settings_error = format!("{err:#}");
                cx.notify();
                return;
            }
            self.native_ui.show_onboard_banner = false;
        }

        let extra_models: Vec<String> = models_raw
            .split([',', '\n', '，'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if !extra_models.is_empty() && (was_editing || !created_new_channel) {
            self.provider_ui.provider_registry.merge_fetched_models(
                ModelSource::Channel {
                    channel_id: channel_id.clone(),
                },
                &extra_models,
                true,
            );
        }

        if (created_new_channel || !api_key.is_empty())
            && (self.provider_ui.provider_registry.active_model().is_none()
                || !self.has_active_model_credential())
        {
            if let Some(first_key) = self
                .provider_ui.provider_registry
                .models
                .iter()
                .find(|m| {
                    m.enabled
                        && matches!(&m.source, ModelSource::Channel { channel_id: cid } if cid == &channel_id)
                })
                .map(|m| m.key.clone())
            {
                let _ = self.provider_ui.provider_registry.set_active_model_by_key(&first_key);
            }
        }
        if self.provider_ui.custom_model_target.is_none() {
            self.provider_ui.custom_model_target = Some(ModelSource::Channel { channel_id });
        }
        self.save_provider_registry();
        self.sync_active_target_to_fields(window, cx);
        self.persist_active_session();
        self.close_channel_form(window, cx);
        self.settings_ui.settings_error.clear();
        self.status_message = self.tr("渠道已保存", "Channel saved").into();
        cx.notify();
    }

    pub(crate) fn toggle_channel_enabled(
        &mut self,
        channel_id: &str,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .provider_ui
            .provider_registry
            .toggle_channel(channel_id, enabled)
        {
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn remove_channel_profile(
        &mut self,
        channel_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .provider_ui
            .provider_registry
            .remove_channel(channel_id)
        {
            let creds = CredentialStore::new(CredentialStore::default_path());
            let _ = creds.remove_channel_key(channel_id);
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn fetch_channel_models(
        &mut self,
        channel_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.provider_ui.channel_fetching_id.is_some() {
            return;
        }
        let Some(channel) = self
            .provider_ui
            .provider_registry
            .channels
            .iter()
            .find(|c| c.id == channel_id)
            .cloned()
        else {
            return;
        };
        let creds = CredentialStore::new(CredentialStore::default_path());
        let key = creds
            .get_channel_key(&channel.id)
            .ok()
            .flatten()
            .map(|k| k.api_key);
        self.provider_ui.channel_fetching_id = Some(channel_id.clone());
        self.settings_ui.settings_error.clear();
        cx.notify();

        let worker = self.runtime.spawn(async move {
            cnx_runtime::LlmClient::new()
                .fetch_models_with_metadata(&channel.base_url, key.as_deref())
                .await
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = worker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.provider_ui.channel_fetching_id = None;
                match result {
                    Ok(Ok(models)) => {
                        let total = models.len();
                        let added = this
                            .provider_ui
                            .provider_registry
                            .merge_fetched_models_with_metadata(
                                ModelSource::Channel {
                                    channel_id: channel_id.clone(),
                                },
                                &models,
                                true,
                            );
                        this.save_provider_registry();
                        this.sync_active_target_to_fields(window, cx);
                        this.status_message = match this.language {
                            Language::Chinese => {
                                format!("拉取到 {total} 个模型（新增 {added} 个）")
                            }
                            Language::English => {
                                format!("Fetched {total} model(s) ({added} new)")
                            }
                        };
                    }
                    Ok(Err(err)) => {
                        this.settings_ui.settings_error = format!(
                            "{}: {err:#}",
                            this.tr("拉取模型列表失败", "Failed to fetch models")
                        );
                    }
                    Err(err) => {
                        this.settings_ui.settings_error = format!("Model fetch task failed: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn toggle_managed_model(
        &mut self,
        key: &str,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .provider_ui
            .provider_registry
            .set_model_enabled(key, enabled)
        {
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn bulk_toggle_filtered_models(
        &mut self,
        keys: Vec<String>,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .provider_ui
            .provider_registry
            .set_models_enabled_by_keys(&keys, enabled)
            > 0
        {
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn add_custom_managed_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let model_id = self
            .provider_ui
            .custom_model_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if model_id.is_empty() {
            return;
        }
        let target = self
            .provider_ui
            .custom_model_target
            .clone()
            .or_else(|| {
                self.provider_ui
                    .provider_registry
                    .channels
                    .first()
                    .map(|c| ModelSource::Channel {
                        channel_id: c.id.clone(),
                    })
            })
            .or_else(|| {
                self.provider_ui
                    .provider_registry
                    .accounts
                    .first()
                    .map(|a| ModelSource::ProviderPool {
                        provider: a.provider,
                    })
            });
        let Some(source) = target else {
            self.settings_ui.settings_error = self
                .tr(
                    "请先添加一个账户或渠道，再添加模型。",
                    "Add an account or channel before adding custom models.",
                )
                .into();
            cx.notify();
            return;
        };
        if let Some(key) = self
            .provider_ui
            .provider_registry
            .add_custom_model(source, &model_id, None)
        {
            self.provider_ui
                .provider_registry
                .set_active_model_by_key(&key);
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
            self.provider_ui
                .custom_model_input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.settings_ui.settings_error.clear();
            cx.notify();
        }
    }

    pub(crate) fn scan_external_cli_credentials_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let discovered = cnx_runtime::auth::discover_external_cli_credentials();
        if discovered.is_empty() {
            self.codex_eco.local_llm_notice = self
                .tr(
                    "未检测到 ANTHROPIC/GEMINI/AZURE/BEDROCK 环境变量或 ~/.claude / ~/.gemini 本地凭证。",
                    "No local Anthropic/Gemini/Azure/Bedrock env vars or ~/.claude / ~/.gemini credentials found.",
                )
                .into();
            cx.notify();
            return;
        }
        let store = CredentialStore::new(CredentialStore::default_path());
        let mut imported = 0usize;
        for cred in &discovered {
            let Some(secret) = cred.api_key_or_token.as_deref() else {
                continue;
            };
            let (default_url, default_wire) =
                cnx_runtime::provider_registry::default_endpoint_for_provider(cred.provider);
            let resolved_base = cred
                .base_url
                .clone()
                .unwrap_or_else(|| default_url.to_string());
            let existing = self
                .provider_ui
                .provider_registry
                .channels
                .iter()
                .find(|c| c.name == cred.label)
                .map(|c| c.id.clone());
            let ch_id = if let Some(id) = existing {
                id
            } else {
                let model_refs =
                    cnx_runtime::provider_registry::default_models_for_provider(cred.provider);
                self.provider_ui.provider_registry.add_channel(
                    ChannelProfile {
                        id: String::new(),
                        name: cred.label.clone(),
                        base_url: resolved_base.clone(),
                        wire_api: cred.wire_api,
                        enabled: true,
                        source: cnx_runtime::provider_registry::ChannelSource::CodexConfig,
                        created_at: desktop_state::now(),
                    },
                    model_refs,
                )
            };
            let _ = store.save_channel_key(
                &ch_id,
                cnx_runtime::auth::StoredApiKey {
                    api_key: secret.to_string(),
                    api_base: Some(resolved_base),
                },
            );
            let _ = default_wire;
            imported += 1;
        }
        self.save_provider_registry();
        self.sync_active_target_to_fields(window, cx);
        self.codex_eco.local_llm_notice = if self.language == Language::Chinese {
            format!("已发现并导入 {imported} 个本地 CLI/环境变量提供商渠道")
        } else {
            format!("Discovered & imported {imported} local CLI/env provider channel(s)")
        };
        cx.notify();
    }

    pub(crate) fn remove_managed_model(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.provider_ui.provider_registry.remove_model(key) {
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn codex_workspace_alias_roots(&self) -> Vec<PathBuf> {
        self.project_overrides
            .codex_source_roots
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect()
    }

    fn existing_codex_session_ids(&self) -> HashSet<String> {
        self.session_summaries
            .values()
            .filter_map(|s| s.codex_thread_id.clone().or_else(|| Some(s.id.clone())))
            .collect()
    }

    fn apply_codex_workspace_sync_sessions(
        &mut self,
        incoming: Vec<cnx_runtime::Session>,
        policy: codex_import::ConflictPolicy,
    ) -> codex_import::MergeStats {
        if self.persistence.storage_read_failed || incoming.is_empty() {
            return codex_import::MergeStats::default();
        }
        let stats =
            codex_import::merge_sessions_into_map(&mut self.session_history, incoming, policy);
        if stats.imported > 0 || stats.updated > 0 {
            if !self.is_executing {
                if let Some(updated_active) = self.session_history.get(&self.session.id) {
                    self.session = updated_active.clone();
                }
            }
            for s in self.session_history.values() {
                self.session_summaries
                    .insert(s.id.clone(), desktop_state::SessionSummary::from_session(s));
            }
            let mut restored: Vec<&desktop_state::SessionSummary> =
                self.session_summaries.values().collect();
            restored.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
            self.conversations = restored
                .into_iter()
                .map(|entry| ConversationItem {
                    is_active: entry.id == self.session.id,
                    id: entry.id.clone(),
                    title: entry.title.clone(),
                })
                .collect();
            self.persist_active_session();
        }
        stats
    }

    pub(crate) fn start_codex_auto_discovery(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.workspace_dir.clone();
        let alias_roots = self.codex_workspace_alias_roots();
        let existing_ids = self.existing_codex_session_ids();
        let auto_sync = self.provider_ui.provider_registry.auto_sync_codex_sessions;

        cx.spawn_in(window, async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let summary = cnx_runtime::codex_import::discover_for_workspace_with_aliases(
                        &workspace,
                        &alias_roots,
                        &existing_ids,
                    )?;
                    let fp = cnx_runtime::codex_import::codex_home_fingerprint(&summary.codex_home);
                    let auto_imported = if auto_sync && summary.workspace_total_active > 0 {
                        let mut selected = HashSet::new();
                        selected.insert(workspace.clone());
                        let mut alias_set = HashSet::new();
                        for alias in &alias_roots {
                            selected.insert(alias.clone());
                            alias_set.insert(alias.clone());
                        }
                        let opts = cnx_runtime::codex_import::CodexImportOptions {
                            include_archived: false,
                            include_subagents: false,
                            include_exec: false,
                            max_sessions_per_project: Some(50),
                            keep_raw_events: false,
                        };
                        Some(codex_import::run_codex_import_background_with_aliases(
                            summary.discovery.clone(),
                            selected,
                            alias_set,
                            opts,
                            codex_import::ConflictPolicy::UpdateIfNewer,
                            workspace,
                        ))
                    } else {
                        None
                    };
                    Some((fp, summary, auto_imported))
                })
                .await;

            let Some((fp, summary, auto_imported)) = outcome else {
                return;
            };

            let _ = this.update_in(cx, |this, _, cx| {
                this.codex_eco.codex_last_fingerprint = fp;
                this.codex_eco.codex_candidate_homes = summary.candidate_homes;
                this.codex_eco.codex_workspace_unimported = summary.workspace_unimported_active;

                let mut selected = HashSet::new();
                let mut auto_registry_entries: Vec<(
                    PathBuf,
                    Option<String>,
                    Option<String>,
                    bool,
                )> = Vec::new();
                let workspace_parent = this
                    .workspace_dir
                    .parent()
                    .map(std::path::Path::to_path_buf);
                for project in &summary.discovery.projects {
                    if project.active_session_count == 0 && project.archived_session_count == 0 {
                        continue;
                    }
                    if project.exists_on_disk {
                        selected.insert(project.root_path.clone());
                        auto_registry_entries.push((
                            project.root_path.clone(),
                            Some(project.name.clone()),
                            project.codex_project_id.clone(),
                            false,
                        ));
                    } else if let Some(ref parent) = workspace_parent {
                        if let Some(sibling) =
                            cnx_runtime::codex_import::find_moved_sibling_workspace(
                                &project.root_path,
                                parent,
                            )
                        {
                            auto_registry_entries.push((
                                sibling,
                                Some(project.name.clone()),
                                project.codex_project_id.clone(),
                                false,
                            ));
                        }
                    }
                }
                if this.codex_import.codex_import_discovery.is_none() {
                    this.codex_import.codex_import_selected_projects = selected;
                    this.codex_import.codex_import_status = match this.language {
                        Language::Chinese => format!(
                            "在 {} 中发现 {} 个项目、{} 条活跃会话。",
                            summary.codex_home.display(),
                            summary.total_projects,
                            summary.total_active_threads
                        ),
                        Language::English => format!(
                            "Found {} projects and {} active sessions in {}.",
                            summary.total_projects,
                            summary.total_active_threads,
                            summary.codex_home.display()
                        ),
                    };
                    this.codex_import.codex_import_discovery = Some(summary.discovery);
                }
                if !auto_registry_entries.is_empty() {
                    cx.emit(projects::ProjectEvent::SyncRoots(auto_registry_entries));
                }

                if let Some(imported) = auto_imported {
                    let stats = this.apply_codex_workspace_sync_sessions(
                        imported.current_workspace_sessions,
                        codex_import::ConflictPolicy::UpdateIfNewer,
                    );
                    this.codex_eco.codex_last_sync_at = Some(desktop_state::now());
                    if stats.imported > 0 || stats.updated > 0 {
                        this.codex_eco.codex_workspace_unimported = this
                            .codex_eco
                            .codex_workspace_unimported
                            .saturating_sub(stats.imported);
                        this.status_message = match this.language {
                            Language::Chinese => {
                                format!(
                                    "已自动同步 Codex 会话（新增 {}，更新 {}）",
                                    stats.imported, stats.updated
                                )
                            }
                            Language::English => {
                                format!(
                                    "Auto-synced Codex sessions ({} imported, {} updated)",
                                    stats.imported, stats.updated
                                )
                            }
                        };
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn sync_current_workspace_codex_sessions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.codex_import.codex_import_running || self.is_executing {
            return;
        }
        let current_workspace = self.workspace_dir.clone();
        let alias_roots = self.codex_workspace_alias_roots();
        let existing_ids = self.existing_codex_session_ids();
        let options = cnx_runtime::codex_import::CodexImportOptions {
            include_archived: self.codex_import.codex_import_include_archived,
            include_subagents: false,
            include_exec: self.codex_import.codex_import_include_exec,
            max_sessions_per_project: None,
            keep_raw_events: false,
        };
        self.codex_import.codex_import_running = true;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let summary = cnx_runtime::codex_import::discover_for_workspace_with_aliases(
                        &current_workspace,
                        &alias_roots,
                        &existing_ids,
                    )?;
                    let fp = cnx_runtime::codex_import::codex_home_fingerprint(&summary.codex_home);
                    let mut selected = HashSet::new();
                    selected.insert(current_workspace.clone());
                    let mut alias_set = HashSet::new();
                    for alias in &alias_roots {
                        selected.insert(alias.clone());
                        alias_set.insert(alias.clone());
                    }
                    let outcome = codex_import::run_codex_import_background_with_aliases(
                        summary.discovery.clone(),
                        selected,
                        alias_set,
                        options,
                        codex_import::ConflictPolicy::UpdateIfNewer,
                        current_workspace,
                    );
                    Some((fp, summary, outcome))
                })
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.codex_import.codex_import_running = false;
                if let Some((fp, summary, outcome)) = result {
                    this.codex_eco.codex_last_fingerprint = fp;
                    this.codex_eco.codex_candidate_homes = summary.candidate_homes;
                    this.codex_import.codex_import_discovery = Some(summary.discovery);
                    let stats = this.apply_codex_workspace_sync_sessions(
                        outcome.current_workspace_sessions,
                        codex_import::ConflictPolicy::UpdateIfNewer,
                    );
                    this.codex_eco.codex_last_sync_at = Some(desktop_state::now());
                    this.codex_eco.codex_workspace_unimported = 0;
                    this.codex_eco.codex_auto_sync_dismissed = true;
                    this.status_message = match this.language {
                        Language::Chinese => format!(
                            "当前项目已同步：新增 {} 条，更新 {} 条，跳过 {} 条。",
                            stats.imported, stats.updated, stats.skipped
                        ),
                        Language::English => format!(
                            "Synced current project: {} imported, {} updated, {} skipped.",
                            stats.imported, stats.updated, stats.skipped
                        ),
                    };
                } else {
                    this.status_message = this
                        .tr(
                            "未发现可用的 ~/.codex 数据目录",
                            "No ~/.codex directory found",
                        )
                        .into();
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn suggested_codex_workspace_aliases(&self) -> Vec<(PathBuf, usize)> {
        let Some(discovery) = self.codex_import.codex_import_discovery.as_ref() else {
            return Vec::new();
        };
        let current_key = cnx_runtime::codex_import::normalize_project_key(&self.workspace_dir);
        let Some(current_basename) = self
            .workspace_dir
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_lowercase)
        else {
            return Vec::new();
        };
        let bound_keys: HashSet<PathBuf> = self
            .project_overrides
            .codex_source_roots
            .iter()
            .map(|p| cnx_runtime::codex_import::normalize_project_key(std::path::Path::new(p)))
            .collect();
        discovery
            .projects
            .iter()
            .filter_map(|p| {
                let count = if p.active_session_count > 0 {
                    p.active_session_count
                } else if p.archived_session_count > 0 {
                    p.archived_session_count
                } else {
                    return None;
                };
                let key = cnx_runtime::codex_import::normalize_project_key(&p.root_path);
                if key == current_key || bound_keys.contains(&key) {
                    return None;
                }
                let same_name = p
                    .root_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_lowercase)
                    .is_some_and(|name| name == current_basename);
                if same_name {
                    Some((p.root_path.clone(), count))
                } else {
                    None
                }
            })
            .collect()
    }

    pub(crate) fn bind_codex_aliases_and_sync(
        &mut self,
        alias_roots: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut added = false;
        for alias_root in alias_roots {
            let key = cnx_runtime::codex_import::normalize_project_key(&alias_root);
            let already_bound = self
                .project_overrides
                .codex_source_roots
                .iter()
                .any(|existing| {
                    cnx_runtime::codex_import::normalize_project_key(std::path::Path::new(existing))
                        == key
                });
            if !already_bound {
                self.project_overrides
                    .codex_source_roots
                    .push(alias_root.to_string_lossy().into_owned());
                added = true;
            }
        }
        if added {
            self.persist_active_session();
        }
        self.sync_current_workspace_codex_sessions(window, cx);
    }

    pub(crate) fn bind_codex_alias_and_sync(
        &mut self,
        alias_root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.bind_codex_aliases_and_sync(vec![alias_root], window, cx);
    }

    pub(crate) fn unbind_codex_alias(&mut self, alias_root: &str, cx: &mut Context<Self>) {
        let target_key =
            cnx_runtime::codex_import::normalize_project_key(std::path::Path::new(alias_root));
        let before = self.project_overrides.codex_source_roots.len();
        self.project_overrides
            .codex_source_roots
            .retain(|existing| {
                cnx_runtime::codex_import::normalize_project_key(std::path::Path::new(existing))
                    != target_key
            });
        if self.project_overrides.codex_source_roots.len() != before {
            self.persist_active_session();
            cx.notify();
        }
    }

    pub(crate) fn start_codex_live_sync_watcher(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.codex_eco._codex_sync_watcher = Some(cx.spawn_in(window, async move |this, cx| {
            let mut tick: u32 = 0;
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(4))
                    .await;
                tick = tick.wrapping_add(1);
                if tick.is_multiple_of(30) {
                    let keep_going = this
                        .update_in(cx, |this, _window, cx| {
                            if this.preferences.codex_auto_sync_enabled {
                                this.refresh_codex_ecosystem(cx);
                            }
                        })
                        .is_ok();
                    if !keep_going {
                        break;
                    }
                }

                let snapshot = match this.read_with(cx, |this, _| {
                    if !this.provider_ui.provider_registry.auto_sync_codex_sessions
                        || this.codex_import.codex_import_running
                        || this.is_executing
                        || this.persistence.storage_read_failed
                    {
                        return None;
                    }
                    Some((
                        this.workspace_dir.clone(),
                        this.codex_workspace_alias_roots(),
                        this.existing_codex_session_ids(),
                        this.codex_eco.codex_last_fingerprint,
                        this.codex_import
                            .codex_import_discovery
                            .as_ref()
                            .map(|d| d.codex_home.clone()),
                    ))
                }) {
                    Ok(snap) => snap,
                    Err(_) => break,
                };
                let Some((workspace, alias_roots, existing_ids, last_fp, known_home)) = snapshot
                else {
                    continue;
                };

                let update = cx
                    .background_executor()
                    .spawn(async move {
                        let home = known_home.or_else(|| {
                            cnx_runtime::codex_import::discover_candidate_codex_homes()
                                .into_iter()
                                .next()
                        })?;
                        let fp = cnx_runtime::codex_import::codex_home_fingerprint(&home);
                        if last_fp != 0 && fp == last_fp {
                            return None;
                        }
                        let summary =
                            cnx_runtime::codex_import::discover_for_workspace_with_aliases(
                                &workspace,
                                &alias_roots,
                                &existing_ids,
                            )?;
                        let actual_fp =
                            cnx_runtime::codex_import::codex_home_fingerprint(&summary.codex_home);
                        let outcome = if summary.workspace_total_active > 0 {
                            let mut selected = HashSet::new();
                            selected.insert(workspace.clone());
                            let mut alias_set = HashSet::new();
                            for alias in &alias_roots {
                                selected.insert(alias.clone());
                                alias_set.insert(alias.clone());
                            }
                            let opts = cnx_runtime::codex_import::CodexImportOptions {
                                include_archived: false,
                                include_subagents: false,
                                include_exec: false,
                                max_sessions_per_project: Some(50),
                                keep_raw_events: false,
                            };
                            Some(codex_import::run_codex_import_background_with_aliases(
                                summary.discovery.clone(),
                                selected,
                                alias_set,
                                opts,
                                codex_import::ConflictPolicy::UpdateIfNewer,
                                workspace,
                            ))
                        } else {
                            None
                        };
                        Some((actual_fp, summary, outcome))
                    })
                    .await;

                let Some((fp, summary, outcome)) = update else {
                    continue;
                };
                if this
                    .update_in(cx, |this, _, cx| {
                        if this.codex_import.codex_import_running
                            || this.is_executing
                            || this.persistence.storage_read_failed
                        {
                            return;
                        }
                        this.codex_eco.codex_last_fingerprint = fp;
                        this.codex_eco.codex_candidate_homes = summary.candidate_homes;
                        this.codex_import.codex_import_discovery = Some(summary.discovery);
                        this.codex_eco.codex_workspace_unimported =
                            summary.workspace_unimported_active;
                        if let Some(imported) = outcome {
                            let stats = this.apply_codex_workspace_sync_sessions(
                                imported.current_workspace_sessions,
                                codex_import::ConflictPolicy::UpdateIfNewer,
                            );
                            this.codex_eco.codex_last_sync_at = Some(desktop_state::now());
                            this.codex_eco.codex_workspace_unimported = this
                                .codex_eco
                                .codex_workspace_unimported
                                .saturating_sub(stats.imported);
                            if stats.imported > 0 || stats.updated > 0 {
                                this.status_message = match this.language {
                                    Language::Chinese => format!(
                                        "Codex 增量同步：新增 {}，更新 {}",
                                        stats.imported, stats.updated
                                    ),
                                    Language::English => format!(
                                        "Codex live sync: {} imported, {} updated",
                                        stats.imported, stats.updated
                                    ),
                                };
                                cx.notify();
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
}
