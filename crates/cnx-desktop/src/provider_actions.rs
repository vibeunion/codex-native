use super::*;
use cnx_runtime::auth::{parse_codex_auth_json, AuthProvider, CredentialStore, StoredApiKey};
use cnx_runtime::provider_registry::{
    model_key_for, normalize_base_url, ChannelPreset, ChannelProfile, ChannelSource, ModelOrigin,
    ModelSource, WireApi,
};

const AUTO_IMPORT_REMOTE_MODELS_THRESHOLD: usize = 12;

fn is_local_keyless_endpoint(base_url: &str) -> bool {
    let lower = base_url.trim().to_ascii_lowercase();
    lower.contains("://localhost")
        || lower.contains("://127.0.0.1")
        || lower.contains("://[::1]")
        || lower.contains(":11434")
        || lower.contains(":1234")
}

fn fallback_preset_models_for_base_url(base_url: &str) -> &'static [(&'static str, &'static str)] {
    let clean = normalize_base_url(base_url);
    cnx_runtime::provider_registry::CHANNEL_PRESETS
        .iter()
        .find(|p| normalize_base_url(p.base_url) == clean)
        .map(|p| p.default_models)
        .unwrap_or(&[])
}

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
        let env_fallback = self.legacy_fallback.as_ref();
        if let Some(target) = self
            .provider_ui
            .provider_registry
            .resolve_active_target(&creds, env_fallback)
        {
            self.model_identifier = target.model_id.clone();
            self.preferences.model = target.model_id.clone();
            self.api_base = target.base_url.clone();
            self.preferences.api_base = Some(target.base_url.clone());
            self.api_key = target.bearer_token.unwrap_or_default();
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

    pub(crate) fn save_provider_registry(&mut self) -> bool {
        match self
            .provider_ui
            .provider_registry_store
            .save(&self.provider_ui.provider_registry)
        {
            Ok(()) => true,
            Err(err) => {
                self.settings_ui.settings_error =
                    format!("{}: {err:#}", self.tr("保存配置失败", "Save failed"));
                false
            }
        }
    }

    pub(crate) fn parse_ccswitch_link_action(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.settings_error.clear();
        let raw = self
            .provider_ui
            .ccswitch_link_input
            .read(cx)
            .unmask_value()
            .to_string();
        match cnx_runtime::ccswitch::parse_ccswitch_codex_link(&raw) {
            Ok(provider) => {
                self.provider_ui.ccswitch_activate = provider.activate;
                self.provider_ui.ccswitch_preview = Some(provider);
                self.provider_ui.ccswitch_error.clear();
            }
            Err(err) => {
                self.provider_ui.ccswitch_preview = None;
                self.provider_ui.ccswitch_activate = false;
                self.provider_ui.ccswitch_error = format!(
                    "{}: {err}",
                    self.tr("无法解析 ccswitch 链接", "Invalid ccswitch link")
                );
            }
        }
        cx.notify();
    }

    pub(crate) fn read_ccswitch_link_from_clipboard_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            self.provider_ui.ccswitch_preview = None;
            self.provider_ui.ccswitch_error = self
                .tr("剪贴板中没有文本内容", "Clipboard does not contain text")
                .to_string();
            cx.notify();
            return;
        };
        self.provider_ui
            .ccswitch_link_input
            .update(cx, |input, cx| {
                input.set_value(text.trim().to_string(), window, cx);
            });
        self.parse_ccswitch_link_action(cx);
    }

    pub(crate) fn toggle_ccswitch_activate_action(&mut self, cx: &mut Context<Self>) {
        self.provider_ui.ccswitch_activate = !self.provider_ui.ccswitch_activate;
        cx.notify();
    }

    pub(crate) fn cancel_ccswitch_import_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.provider_ui.ccswitch_preview = None;
        self.provider_ui.ccswitch_activate = false;
        self.provider_ui.ccswitch_error.clear();
        self.provider_ui
            .ccswitch_link_input
            .update(cx, |input, cx| {
                input.set_value(String::new(), window, cx);
            });
        cx.notify();
    }

    pub(crate) fn confirm_ccswitch_import_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(provider) = self.provider_ui.ccswitch_preview.clone() else {
            return;
        };
        self.settings_ui.settings_error.clear();
        let current_raw = self
            .provider_ui
            .ccswitch_link_input
            .read(cx)
            .unmask_value()
            .to_string();
        match cnx_runtime::ccswitch::parse_ccswitch_codex_link(&current_raw) {
            Ok(current) if current == provider => {}
            Ok(_) => {
                self.provider_ui.ccswitch_preview = None;
                self.provider_ui.ccswitch_error = self
                    .tr(
                        "链接已修改，请重新解析后再确认导入。",
                        "The link changed; parse it again before importing.",
                    )
                    .to_string();
                cx.notify();
                return;
            }
            Err(err) => {
                self.provider_ui.ccswitch_preview = None;
                self.provider_ui.ccswitch_error = format!(
                    "{}: {err}",
                    self.tr("无法解析 ccswitch 链接", "Invalid ccswitch link")
                );
                cx.notify();
                return;
            }
        }
        if !desktop_state::validate_endpoint(&provider.base_url) {
            self.provider_ui.ccswitch_error = self
                .tr(
                    "端点 URL 无效，请检查链接中的 endpoint。",
                    "Invalid endpoint URL in the ccswitch link.",
                )
                .to_string();
            cx.notify();
            return;
        }
        let activate = self.provider_ui.ccswitch_activate;
        let creds = CredentialStore::new(CredentialStore::default_path());
        let previous_channel_id = self.provider_ui.provider_registry.find_matching_channel_id(
            &provider.name,
            &provider.base_url,
            provider.wire_api,
        );
        let previous_key = previous_channel_id
            .as_ref()
            .and_then(|id| creds.get_channel_key(id).ok().flatten());
        let previous_registry = self.provider_ui.provider_registry.clone();
        match self
            .provider_ui
            .provider_registry
            .import_ccswitch_codex_provider(&provider, &creds, activate)
        {
            Ok(outcome) => {
                if !self.save_provider_registry() {
                    self.provider_ui.provider_registry = previous_registry;
                    match (previous_channel_id.as_ref(), previous_key) {
                        (Some(id), Some(key)) => {
                            let _ = creds.save_channel_key(id, key);
                        }
                        _ => {
                            let _ = creds.remove_channel_key(&outcome.channel_id);
                        }
                    }
                    self.provider_ui.ccswitch_error = format!(
                        "{}: {}",
                        self.tr("保存配置失败", "Save failed"),
                        self.settings_ui.settings_error
                    );
                    cx.notify();
                    return;
                }
                self.sync_active_target_to_fields(window, cx);
                self.provider_ui.selected_node =
                    settings::ProviderNavSelection::Channel(outcome.channel_id.clone());
                self.load_channel_into_editor(&outcome.channel_id, window, cx);
                self.provider_ui.ccswitch_preview = None;
                self.provider_ui.ccswitch_activate = false;
                self.provider_ui.ccswitch_error.clear();
                self.provider_ui
                    .ccswitch_link_input
                    .update(cx, |input, cx| {
                        input.set_value(String::new(), window, cx);
                    });
                let mut status = match (self.language, outcome.channel_created) {
                    (Language::Chinese, true) => {
                        format!("已从 ccswitch 链接导入供应商「{}」", provider.name)
                    }
                    (Language::Chinese, false) => {
                        format!("已从 ccswitch 链接更新供应商「{}」", provider.name)
                    }
                    (Language::English, true) => {
                        format!("Imported provider \"{}\" from ccswitch link", provider.name)
                    }
                    (Language::English, false) => {
                        format!("Updated provider \"{}\" from ccswitch link", provider.name)
                    }
                };
                if outcome.activated {
                    status.push_str(self.tr("，并已切换到该模型", ", activated its model"));
                }
                let should_probe_gateway = (!provider.api_key.trim().is_empty()
                    || is_local_keyless_endpoint(&provider.base_url))
                    && !provider.base_url.contains("YOUR-RESOURCE");
                if provider.models.is_empty() {
                    if should_probe_gateway {
                        status.push_str(self.tr(
                            "；正在从网关同步可用模型…",
                            "; syncing active models from gateway...",
                        ));
                    } else {
                        status.push_str(self.tr(
                            "；链接未指定模型，请手动添加模型。",
                            "; no model in link, add one manually.",
                        ));
                    }
                }
                self.status_message = status;
                if should_probe_gateway {
                    self.fetch_channel_models(outcome.channel_id.clone(), true, window, cx);
                    return;
                }
                cx.notify();
            }
            Err(err) => {
                self.provider_ui.ccswitch_error = format!(
                    "{}: {err:#}",
                    self.tr(
                        "导入 ccswitch 供应商失败",
                        "Failed to import ccswitch provider"
                    )
                );
                cx.notify();
            }
        }
    }

    pub(crate) fn copy_channel_ccswitch_link(&mut self, channel_id: &str, cx: &mut Context<Self>) {
        let Some(channel) = self
            .provider_ui
            .provider_registry
            .channels
            .iter()
            .find(|channel| channel.id == channel_id)
            .cloned()
        else {
            return;
        };
        let creds = CredentialStore::new(CredentialStore::default_path());
        let api_key = creds
            .get_channel_key(&channel.id)
            .ok()
            .flatten()
            .map(|key| key.api_key)
            .unwrap_or_default();
        let registry = &self.provider_ui.provider_registry;
        let model = registry
            .models
            .iter()
            .find(|model| {
                model.enabled
                    && matches!(
                        &model.source,
                        ModelSource::Channel { channel_id: cid } if cid == &channel.id
                    )
            })
            .or_else(|| {
                registry.models.iter().find(|model| {
                    matches!(
                        &model.source,
                        ModelSource::Channel { channel_id: cid } if cid == &channel.id
                    )
                })
            })
            .map(|model| model.model_id.clone());
        let activate = registry.active_model().is_some_and(|active| {
            matches!(
                &active.source,
                ModelSource::Channel { channel_id: cid } if cid == &channel.id
            )
        });
        let provider = cnx_runtime::ccswitch::CcswitchCodexProvider {
            name: channel.name.clone(),
            base_url: channel.base_url.clone(),
            wire_api: channel.wire_api,
            api_key,
            models: model.into_iter().collect(),
            activate,
            warnings: Vec::new(),
        };
        match cnx_runtime::ccswitch::build_ccswitch_codex_link(&provider) {
            Ok(link) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(link));
                self.settings_ui.settings_error.clear();
                self.status_message = self
                    .tr(
                        "CC Switch 链接已复制（含 API Key，请勿公开分享）",
                        "CC Switch link copied with API key (do not share publicly)",
                    )
                    .into();
            }
            Err(error) => {
                self.settings_ui.settings_error = format!(
                    "{}: {error}",
                    self.tr("生成 CC Switch 链接失败", "Failed to build CC Switch link")
                );
            }
        }
        cx.notify();
    }

    pub(crate) fn load_channel_into_editor(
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
            self.provider_ui.loaded_channel_id = None;
            return;
        };
        let creds = CredentialStore::new(CredentialStore::default_path());
        let saved_key = creds
            .get_channel_key(&channel.id)
            .ok()
            .flatten()
            .map(|k| k.api_key)
            .unwrap_or_default();

        self.provider_ui.loaded_channel_id = Some(channel.id);
        self.provider_ui.channel_wire_api = channel.wire_api;
        self.provider_ui.channel_name_input.update(cx, |input, cx| {
            input.set_value(channel.name, window, cx);
        });
        self.provider_ui.channel_base_input.update(cx, |input, cx| {
            input.set_value(channel.base_url, window, cx);
        });
        self.provider_ui.channel_key_input.update(cx, |input, cx| {
            input.set_value(saved_key, window, cx);
        });
    }

    pub(crate) fn select_provider_nav_node(
        &mut self,
        node: settings::ProviderNavSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.provider_ui.selected_node == node {
            if let settings::ProviderNavSelection::Channel(ref cid) = node {
                if self.provider_ui.loaded_channel_id.as_deref() != Some(cid.as_str()) {
                    let cid_owned = cid.clone();
                    self.load_channel_into_editor(&cid_owned, window, cx);
                }
            }
            return;
        }
        // Commit any pending inline edits on the previous channel before switching away.
        if self.provider_ui.loaded_channel_id.is_some() {
            self.commit_selected_channel_inline(window, cx);
        }
        self.provider_ui.editing_metadata_model_key = None;
        self.settings_ui.settings_error.clear();

        if let settings::ProviderNavSelection::Channel(ref cid) = node {
            if self.provider_ui.discovery_channel_id.as_deref() != Some(cid.as_str()) {
                self.provider_ui.discovery_open = false;
            }
            let cid_owned = cid.clone();
            self.provider_ui.selected_node = node;
            self.load_channel_into_editor(&cid_owned, window, cx);
        } else {
            self.provider_ui.discovery_open = false;
            self.provider_ui.loaded_channel_id = None;
            if matches!(node, settings::ProviderNavSelection::CodexSync)
                && self.codex_import.codex_import_discovery.is_none()
                && !self.codex_import.codex_import_scanning
            {
                self.provider_ui.selected_node = node;
                self.scan_codex_home(None, window, cx);
                return;
            }
            self.provider_ui.selected_node = node;
        }
        cx.notify();
    }

    fn fallback_provider_nav_node(&self) -> settings::ProviderNavSelection {
        self.provider_ui
            .provider_registry
            .channels
            .first()
            .map(|c| settings::ProviderNavSelection::Channel(c.id.clone()))
            .or_else(|| {
                self.provider_ui
                    .provider_registry
                    .accounts
                    .first()
                    .map(|a| settings::ProviderNavSelection::OAuthPool(a.provider))
            })
            .unwrap_or(settings::ProviderNavSelection::AddTemplatePicker)
    }

    pub(crate) fn create_provider_from_preset(
        &mut self,
        preset: Option<&ChannelPreset>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.provider_ui.loaded_channel_id.is_some() {
            self.commit_selected_channel_inline(window, cx);
        }
        self.settings_ui.settings_error.clear();
        self.provider_ui.editing_metadata_model_key = None;
        self.provider_ui.discovery_open = false;

        let channel_id = if let Some(p) = preset {
            if let Some(existing_id) = self
                .provider_ui
                .provider_registry
                .find_matching_channel_id(p.name, p.base_url, p.wire_api)
            {
                existing_id
            } else {
                // Seed static placeholders only for unconfigured template URLs (`YOUR-RESOURCE`);
                // live gateways populate their active model list via `/models` once a key is saved.
                let initial_models = if p.base_url.contains("YOUR-RESOURCE") {
                    p.default_models
                } else {
                    &[]
                };
                self.provider_ui.provider_registry.add_channel(
                    ChannelProfile {
                        id: String::new(),
                        name: p.name.to_string(),
                        base_url: p.base_url.to_string(),
                        wire_api: p.wire_api,
                        enabled: true,
                        source: ChannelSource::Preset,
                        created_at: desktop_state::now(),
                    },
                    initial_models,
                )
            }
        } else {
            let idx = self.provider_ui.provider_registry.channels.len() + 1;
            let default_name = match self.language {
                Language::Chinese => format!("自定义供应商 {idx}"),
                Language::English => format!("Custom Provider {idx}"),
            };
            self.provider_ui.provider_registry.add_channel(
                ChannelProfile {
                    id: String::new(),
                    name: default_name,
                    base_url: "https://api.openai.com/v1".into(),
                    wire_api: WireApi::ChatCompletions,
                    enabled: true,
                    source: ChannelSource::Manual,
                    created_at: desktop_state::now(),
                },
                &[],
            )
        };

        self.save_provider_registry();
        self.sync_active_target_to_fields(window, cx);
        self.provider_ui.selected_node =
            settings::ProviderNavSelection::Channel(channel_id.clone());
        self.load_channel_into_editor(&channel_id, window, cx);

        if preset.is_some() {
            self.provider_ui
                .channel_key_input
                .update(cx, |inp, cx| inp.focus(window, cx));
            if preset.is_some_and(|p| is_local_keyless_endpoint(p.base_url)) {
                self.fetch_channel_models(channel_id, true, window, cx);
                return;
            }
        } else {
            self.provider_ui
                .channel_name_input
                .update(cx, |inp, cx| inp.focus(window, cx));
        }
        cx.notify();
    }

    pub(crate) fn commit_selected_channel_inline(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(channel_id) = self.provider_ui.loaded_channel_id.clone() else {
            return;
        };
        let Some(prev_channel) = self
            .provider_ui
            .provider_registry
            .channels
            .iter()
            .find(|c| c.id == channel_id)
            .cloned()
        else {
            return;
        };

        let raw_name = self
            .provider_ui
            .channel_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let name = if raw_name.is_empty() {
            prev_channel.name.clone()
        } else {
            raw_name
        };
        let raw_base = self
            .provider_ui
            .channel_base_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let base_url = if raw_base.is_empty() {
            prev_channel.base_url.clone()
        } else {
            normalize_base_url(&raw_base)
        };
        if !desktop_state::validate_endpoint(&base_url) {
            self.settings_ui.settings_error = self
                .tr(
                    "请输入有效的 HTTP(S) Base URL（如 https://api.example.com/v1）。",
                    "Enter a valid HTTP(S) Base URL (e.g. https://api.example.com/v1).",
                )
                .into();
            cx.notify();
            return;
        }
        let wire_api = self.provider_ui.channel_wire_api;
        let api_key = self
            .provider_ui
            .channel_key_input
            .read(cx)
            .unmask_value()
            .trim()
            .to_string();

        let creds = CredentialStore::new(CredentialStore::default_path());
        let prev_key = creds
            .get_channel_key(&channel_id)
            .ok()
            .flatten()
            .map(|k| k.api_key)
            .unwrap_or_default();

        let endpoint_changed =
            prev_channel.base_url != base_url || prev_channel.wire_api != wire_api;
        let metadata_changed = prev_channel.name != name || endpoint_changed;
        let key_changed = prev_key != api_key;
        if !metadata_changed && !key_changed {
            return;
        }

        if endpoint_changed {
            self.provider_ui
                .provider_registry
                .clear_channel_auto_models(&channel_id);
        }
        self.provider_ui.provider_registry.update_channel(
            &channel_id,
            name.clone(),
            base_url.clone(),
            wire_api,
        );
        if base_url != raw_base {
            self.provider_ui.channel_base_input.update(cx, |inp, cx| {
                inp.set_value(base_url.clone(), window, cx);
            });
        }

        if key_changed {
            if api_key.is_empty() {
                let _ = creds.remove_channel_key(&channel_id);
            } else if let Err(err) = creds.save_channel_key(
                &channel_id,
                StoredApiKey {
                    api_key: api_key.clone(),
                    api_base: Some(base_url.clone()),
                },
            ) {
                self.settings_ui.settings_error = format!("{err:#}");
                cx.notify();
                return;
            } else {
                self.native_ui.show_onboard_banner = false;
            }
        }

        if (!api_key.is_empty() || is_local_keyless_endpoint(&base_url))
            && (self.provider_ui.provider_registry.active_model().is_none()
                || !self.has_active_model_credential())
        {
            if let Some(first_key) = self
                .provider_ui
                .provider_registry
                .models
                .iter()
                .find(|m| {
                    m.enabled
                        && matches!(&m.source, ModelSource::Channel { channel_id: cid } if cid == &channel_id)
                })
                .map(|m| m.key.clone())
            {
                let _ = self
                    .provider_ui
                    .provider_registry
                    .set_active_model_by_key(&first_key);
            }
        }

        self.save_provider_registry();
        self.sync_active_target_to_fields(window, cx);
        self.persist_active_session();
        self.settings_ui.settings_error.clear();
        self.status_message = match self.language {
            Language::Chinese => format!("已自动保存「{name}」配置"),
            Language::English => format!("Auto-saved \"{name}\""),
        };

        // Automatically sync active models from the gateway whenever credentials or endpoint change,
        // or when the channel has not yet synced any models from the gateway.
        let has_fetched_models = self.provider_ui.provider_registry.models.iter().any(|m| {
            m.origin == ModelOrigin::Fetched
                && matches!(&m.source, ModelSource::Channel { channel_id: cid } if cid == &channel_id)
        });
        let can_auto_probe = !base_url.contains("YOUR-RESOURCE")
            && ((!api_key.is_empty() && (key_changed || endpoint_changed || !has_fetched_models))
                || (is_local_keyless_endpoint(&base_url)
                    && (endpoint_changed || !has_fetched_models)));
        if can_auto_probe {
            self.fetch_channel_models(channel_id, true, window, cx);
            return;
        }
        cx.notify();
    }

    pub(crate) fn set_selected_channel_wire_api(
        &mut self,
        wire_api: WireApi,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.provider_ui.channel_wire_api == wire_api {
            return;
        }
        self.provider_ui.channel_wire_api = wire_api;
        self.commit_selected_channel_inline(window, cx);
        cx.notify();
    }

    pub(crate) fn move_channel_order(
        &mut self,
        channel_id: &str,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        if self
            .provider_ui
            .provider_registry
            .move_channel(channel_id, delta)
        {
            self.save_provider_registry();
            cx.notify();
        }
    }

    pub(crate) fn move_managed_model_order(
        &mut self,
        key: &str,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        if self
            .provider_ui
            .provider_registry
            .move_model_within_source(key, delta)
        {
            self.save_provider_registry();
            cx.notify();
        }
    }

    pub(crate) fn sync_active_session_to_global_model(&mut self, active_key: Option<String>) {
        self.session.model = None;
        self.session.model_provider = active_key.clone();
        if let Some(hist) = self.session_history.get_mut(&self.session.id) {
            hist.model = None;
            hist.model_provider = active_key;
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
            self.sync_active_session_to_global_model(Some(key.to_string()));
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
        if let Some(activated_key) = self
            .provider_ui
            .provider_registry
            .ensure_and_activate_catalog_model(slug, display_name)
        {
            self.sync_active_session_to_global_model(Some(activated_key));
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
        } else {
            self.sync_active_session_to_global_model(None);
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
        cnx_runtime::resolve_model_capabilities_with_layer(
            model_id,
            managed.map(|m| m.metadata_layer()).unwrap_or_default(),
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
        let prev = self.preferences.reasoning_effort;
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
        let candidate =
            if let Some(&remembered) = self.preferences.model_reasoning_efforts.get(model_id) {
                remembered
            } else if prev != cnx_runtime::ReasoningEffort::Default {
                prev
            } else if let Some(default_effort) = caps.default_reasoning_effort {
                default_effort
            } else {
                prev
            };
        let next = caps.clamp_effort(candidate);
        self.preferences.reasoning_effort = next;
        if candidate != cnx_runtime::ReasoningEffort::Default
            && !caps.supported_reasoning_efforts.contains(&candidate)
            && next != candidate
        {
            self.status_message = if self.language == Language::Chinese {
                format!(
                    "当前模型不支持「{}」推理强度，已自动调整为「{}」",
                    candidate.label_zh(),
                    next.label_zh()
                )
            } else {
                format!(
                    "Model does not support '{}' reasoning effort; adjusted to '{}'",
                    candidate.label_en(),
                    next.label_en()
                )
            };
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

    pub(crate) fn open_model_metadata_editor(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.provider_ui.editing_metadata_model_key.as_deref() == Some(key) {
            self.provider_ui.editing_metadata_model_key = None;
            cx.notify();
            return;
        }
        let Some(model) = self
            .provider_ui
            .provider_registry
            .models
            .iter()
            .find(|m| m.key == key)
            .cloned()
        else {
            return;
        };
        self.provider_ui.editing_metadata_model_key = Some(model.key.clone());
        self.provider_ui.meta_vision_override = model.supports_vision;

        let disp = if model.display_name == model.model_id {
            String::new()
        } else {
            model.display_name.clone()
        };
        let ctx_val = model
            .context_window
            .map(|n| n.to_string())
            .unwrap_or_default();
        let out_val = model
            .max_output_tokens
            .map(|n| n.to_string())
            .unwrap_or_default();

        self.provider_ui
            .meta_display_name_input
            .update(cx, |inp, cx| inp.set_value(disp, window, cx));
        self.provider_ui
            .meta_context_window_input
            .update(cx, |inp, cx| inp.set_value(ctx_val, window, cx));
        self.provider_ui
            .meta_max_output_input
            .update(cx, |inp, cx| inp.set_value(out_val, window, cx));
        cx.notify();
    }

    pub(crate) fn commit_editing_model_metadata(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.provider_ui.editing_metadata_model_key.clone() else {
            return;
        };
        let disp_raw = self
            .provider_ui
            .meta_display_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let ctx_raw = self
            .provider_ui
            .meta_context_window_input
            .read(cx)
            .value()
            .trim()
            .replace(['_', ','], "");
        let out_raw = self
            .provider_ui
            .meta_max_output_input
            .read(cx)
            .value()
            .trim()
            .replace(['_', ','], "");

        let parsed_ctx = if ctx_raw.is_empty() {
            None
        } else {
            match ctx_raw.parse::<usize>() {
                Ok(n) if n > 0 => Some(n),
                _ => {
                    self.settings_ui.settings_error = self
                        .tr(
                            "上下文窗口需填写正整数 Token 数（留空则使用智能推荐值）。",
                            "Context window must be a positive integer (leave blank for smart default).",
                        )
                        .into();
                    cx.notify();
                    return;
                }
            }
        };
        let parsed_out = if out_raw.is_empty() {
            None
        } else {
            match out_raw.parse::<usize>() {
                Ok(n) if n > 0 => Some(n),
                _ => {
                    self.settings_ui.settings_error = self
                        .tr(
                            "最大输出需填写正整数 Token 数（留空则使用智能推荐值）。",
                            "Max output tokens must be a positive integer (leave blank for smart default).",
                        )
                        .into();
                    cx.notify();
                    return;
                }
            }
        };

        if self
            .provider_ui
            .provider_registry
            .update_model_personal_metadata(
                &key,
                Some(disp_raw),
                self.provider_ui.meta_vision_override,
                parsed_ctx,
                parsed_out,
            )
        {
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
            self.provider_ui.editing_metadata_model_key = None;
            self.settings_ui.settings_error.clear();
            self.status_message = self
                .tr("已更新模型参数配置", "Updated model metadata")
                .into();
            cx.notify();
        }
    }

    pub(crate) fn restore_editing_model_smart_defaults(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.provider_ui.editing_metadata_model_key.clone() else {
            return;
        };
        if self
            .provider_ui
            .provider_registry
            .clear_model_personal_overrides(&key)
        {
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
            self.provider_ui.meta_vision_override = None;
            self.provider_ui
                .meta_display_name_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
            self.provider_ui
                .meta_context_window_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
            self.provider_ui
                .meta_max_output_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
            self.settings_ui.settings_error.clear();
            self.status_message = self
                .tr(
                    "已恢复为智能推荐参数（清空个人覆盖）",
                    "Restored smart recommended defaults",
                )
                .into();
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
        let removed_provider = self
            .provider_ui
            .provider_registry
            .accounts
            .iter()
            .find(|a| a.id == account_id)
            .map(|a| a.provider);
        if self
            .provider_ui
            .provider_registry
            .remove_account(account_id)
        {
            let store = CredentialStore::new(CredentialStore::default_path());
            let _ = store.remove_account_token(account_id);
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
            if let Some(prov) = removed_provider {
                let still_has = self
                    .provider_ui
                    .provider_registry
                    .accounts
                    .iter()
                    .any(|a| a.provider == prov);
                if !still_has
                    && self.provider_ui.selected_node
                        == settings::ProviderNavSelection::OAuthPool(prov)
                {
                    let next = self.fallback_provider_nav_node();
                    self.select_provider_nav_node(next, window, cx);
                    return;
                }
            }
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
                let mut last_node: Option<settings::ProviderNavSelection> = None;
                for item in parsed_items {
                    match item {
                        Ok((file_label, parsed)) => {
                            if parsed.access_token.is_some() {
                                match this.provider_ui.provider_registry.upsert_codex_account(
                                    &parsed,
                                    file_label.as_deref(),
                                    &creds,
                                ) {
                                    Ok((_, true)) => {
                                        added += 1;
                                        last_node =
                                            Some(settings::ProviderNavSelection::OAuthPool(
                                                AuthProvider::ChatGpt,
                                            ));
                                    }
                                    Ok((_, false)) => {
                                        updated += 1;
                                        last_node =
                                            Some(settings::ProviderNavSelection::OAuthPool(
                                                AuthProvider::ChatGpt,
                                            ));
                                    }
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
                                last_node = Some(settings::ProviderNavSelection::Channel(ch_id));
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
                if let Some(node) = last_node {
                    this.select_provider_nav_node(node, window, cx);
                }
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
                    .provider_ui
                    .provider_registry
                    .upsert_codex_account(&parsed, None, &creds)
                {
                    Ok((_, is_new)) => {
                        this.save_provider_registry();
                        this.sync_active_target_to_fields(window, cx);
                        this.select_provider_nav_node(
                            settings::ProviderNavSelection::OAuthPool(AuthProvider::ChatGpt),
                            window,
                            cx,
                        );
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
            if self.provider_ui.loaded_channel_id.as_deref() == Some(channel_id) {
                self.provider_ui.loaded_channel_id = None;
            }
            if self.provider_ui.discovery_channel_id.as_deref() == Some(channel_id) {
                self.provider_ui.discovery_open = false;
                self.provider_ui.discovery_channel_id = None;
                self.provider_ui.discovered_models.clear();
                self.provider_ui.discovery_selected_ids.clear();
            }
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
            if self.provider_ui.selected_node
                == settings::ProviderNavSelection::Channel(channel_id.to_string())
            {
                let next = self.fallback_provider_nav_node();
                self.select_provider_nav_node(next, window, cx);
                return;
            }
            cx.notify();
        }
    }

    pub(crate) fn fetch_channel_models(
        &mut self,
        channel_id: String,
        auto_triggered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.provider_ui.channel_fetching_id.is_some() {
            return;
        }
        if self.provider_ui.loaded_channel_id.as_deref() == Some(channel_id.as_str()) {
            // Ensure latest edited Base URL / Key in input fields are persisted before probing.
            let raw_base =
                normalize_base_url(&self.provider_ui.channel_base_input.read(cx).value());
            let raw_name = self
                .provider_ui
                .channel_name_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            let raw_key = self
                .provider_ui
                .channel_key_input
                .read(cx)
                .unmask_value()
                .trim()
                .to_string();
            if desktop_state::validate_endpoint(&raw_base) {
                let effective_name = if raw_name.is_empty() {
                    self.provider_ui
                        .provider_registry
                        .channels
                        .iter()
                        .find(|c| c.id == channel_id)
                        .map(|c| c.name.clone())
                        .unwrap_or_else(|| "Custom".into())
                } else {
                    raw_name
                };
                self.provider_ui.provider_registry.update_channel(
                    &channel_id,
                    effective_name,
                    raw_base.clone(),
                    self.provider_ui.channel_wire_api,
                );
                if !raw_key.is_empty() {
                    let creds = CredentialStore::new(CredentialStore::default_path());
                    let _ = creds.save_channel_key(
                        &channel_id,
                        StoredApiKey {
                            api_key: raw_key,
                            api_base: Some(raw_base),
                        },
                    );
                }
                self.save_provider_registry();
            }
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
        if !auto_triggered {
            self.settings_ui.settings_error.clear();
        }
        cx.notify();

        let wire_api = channel.wire_api;
        let base_url = channel.base_url.clone();
        let fallback_base_url = base_url.clone();
        let worker = self.runtime.spawn(async move {
            cnx_runtime::LlmClient::new()
                .fetch_models_for_wire_api(&base_url, key.as_deref(), wire_api)
                .await
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = worker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.provider_ui.channel_fetching_id = None;
                let source = ModelSource::Channel {
                    channel_id: channel_id.clone(),
                };
                let seed_preset_fallback_if_empty = |this: &mut Self,
                                                     window: &mut Window,
                                                     cx: &mut Context<Self>|
                 -> bool {
                    let has_any = this
                        .provider_ui
                        .provider_registry
                        .models
                        .iter()
                        .any(|m| m.source == source);
                    if has_any {
                        return false;
                    }
                    let defaults = fallback_preset_models_for_base_url(&fallback_base_url);
                    if defaults.is_empty() {
                        return false;
                    }
                    let fallback_infos: Vec<cnx_runtime::FetchedModelInfo> = defaults
                        .iter()
                        .map(|(disp, id)| cnx_runtime::FetchedModelInfo {
                            id: (*id).to_string(),
                            display_name: Some((*disp).to_string()),
                            ..Default::default()
                        })
                        .collect();
                    this.provider_ui
                        .provider_registry
                        .merge_fetched_models_with_metadata(source.clone(), &fallback_infos, true);
                    this.save_provider_registry();
                    this.sync_active_target_to_fields(window, cx);
                    true
                };

                match result {
                    Ok(Ok(models)) => {
                        let total = models.len();
                        let active_models = cnx_runtime::filter_active_gateway_models(&models);
                        let active_total = active_models.len();
                        let legacy_hidden = total.saturating_sub(active_total);

                        this.provider_ui.discovery_channel_id = Some(channel_id.clone());
                        this.provider_ui.discovered_models = models.clone();
                        this.provider_ui.discovery_vendor_filter = None;
                        this.provider_ui.discovery_hide_legacy = true;
                        this.provider_ui.discovery_selected_ids.clear();

                        if active_total == 0 {
                            if !seed_preset_fallback_if_empty(this, window, cx) {
                                this.status_message = this
                                    .tr(
                                        "远端接口未返回可用模型列表，可手动输入模型 ID 添加。",
                                        "Endpoint returned 0 models; you can add model IDs manually.",
                                    )
                                    .into();
                            }
                        } else if active_total <= AUTO_IMPORT_REMOTE_MODELS_THRESHOLD {
                            let added = this
                                .provider_ui
                                .provider_registry
                                .sync_fetched_models_with_metadata(source, &active_models, true);
                            this.provider_ui.discovery_open = false;
                            this.save_provider_registry();
                            this.sync_active_target_to_fields(window, cx);
                            this.status_message = match (this.language, legacy_hidden > 0) {
                                (Language::Chinese, true) => format!(
                                    "已从网关同步 {active_total} 个当前可用模型（已自动过滤 {legacy_hidden} 个旧版模型）"
                                ),
                                (Language::Chinese, false) => {
                                    format!("已从网关同步 {active_total} 个可用模型（新增 {added} 个）")
                                }
                                (Language::English, true) => format!(
                                    "Synced {active_total} active model(s) from gateway (filtered {legacy_hidden} legacy)"
                                ),
                                (Language::English, false) => {
                                    format!("Synced {active_total} model(s) from gateway ({added} new)")
                                }
                            };
                        } else {
                            // Refresh detected metadata on any models already belonging to this channel.
                            let existing_ids: HashSet<String> = this
                                .provider_ui
                                .provider_registry
                                .models
                                .iter()
                                .filter(|m| m.source == source)
                                .map(|m| m.model_id.clone())
                                .collect();
                            let already_present: Vec<_> = models
                                .iter()
                                .filter(|m| existing_ids.contains(&m.id))
                                .cloned()
                                .collect();
                            if !already_present.is_empty() {
                                this.provider_ui
                                    .provider_registry
                                    .merge_fetched_models_with_metadata(
                                        source.clone(),
                                        &already_present,
                                        true,
                                    );
                            }
                            let unadded_count = active_models
                                .iter()
                                .filter(|m| !existing_ids.contains(&m.id))
                                .count();

                            // Large catalog (e.g. OpenRouter / NewAPI / CliRelay): open interactive picker!
                            this.provider_ui.discovery_open = true;
                            this.provider_ui.discovery_unadded_only = unadded_count > 0;
                            this.provider_ui
                                .discovery_search_input
                                .update(cx, |inp, cx| inp.set_value("", window, cx));
                            this.save_provider_registry();
                            this.sync_active_target_to_fields(window, cx);
                            this.status_message = match this.language {
                                Language::Chinese => format!(
                                    "网关返回 {active_total} 个当前模型（{unadded_count} 个未添加），请搜索并勾选需要启用的模型"
                                ),
                                Language::English => format!(
                                    "Gateway returned {active_total} active models ({unadded_count} unadded); filter and pick models below"
                                ),
                            };
                        }
                    }
                    Ok(Err(err)) => {
                        if auto_triggered {
                            let _ = seed_preset_fallback_if_empty(this, window, cx);
                        } else {
                            this.settings_ui.settings_error = format!(
                                "{}: {err:#}",
                                this.tr("自动获取模型列表失败", "Failed to fetch models")
                            );
                        }
                    }
                    Err(err) => {
                        if auto_triggered {
                            let _ = seed_preset_fallback_if_empty(this, window, cx);
                        } else {
                            this.settings_ui.settings_error =
                                format!("Model fetch task failed: {err}");
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn toggle_discovered_model_selection(
        &mut self,
        model_id: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.provider_ui.discovery_selected_ids.remove(model_id) {
            self.provider_ui
                .discovery_selected_ids
                .insert(model_id.to_string());
        }
        cx.notify();
    }

    pub(crate) fn select_all_filtered_discovered_models(
        &mut self,
        ids: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        for id in ids {
            self.provider_ui.discovery_selected_ids.insert(id);
        }
        cx.notify();
    }

    pub(crate) fn clear_discovered_model_selection(&mut self, cx: &mut Context<Self>) {
        self.provider_ui.discovery_selected_ids.clear();
        cx.notify();
    }

    pub(crate) fn import_selected_discovered_models(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(channel_id) = self.provider_ui.discovery_channel_id.clone() else {
            return;
        };
        if self.provider_ui.discovery_selected_ids.is_empty() {
            return;
        }
        let all_discovered_ids: Vec<&str> = self
            .provider_ui
            .discovered_models
            .iter()
            .map(|m| m.id.as_str())
            .collect();
        let chosen: Vec<_> = self
            .provider_ui
            .discovered_models
            .iter()
            .filter(|m| self.provider_ui.discovery_selected_ids.contains(&m.id))
            .cloned()
            .collect();
        let explicit_legacy_ids: HashSet<String> = chosen
            .iter()
            .filter(|m| cnx_runtime::is_superseded_gateway_model(&m.id, &all_discovered_ids))
            .map(|m| m.id.clone())
            .collect();
        let source = ModelSource::Channel { channel_id };
        let added = self
            .provider_ui
            .provider_registry
            .merge_fetched_models_with_metadata(source.clone(), &chosen, true);
        if !explicit_legacy_ids.is_empty() {
            for m in &mut self.provider_ui.provider_registry.models {
                if m.source == source && explicit_legacy_ids.contains(&m.model_id) {
                    m.origin = ModelOrigin::Manual;
                }
            }
        }
        self.provider_ui.discovery_selected_ids.clear();
        self.provider_ui.discovery_open = false;
        self.save_provider_registry();
        self.sync_active_target_to_fields(window, cx);
        self.status_message = match self.language {
            Language::Chinese => format!("已导入并启用 {added} 个所选模型"),
            Language::English => format!("Imported and enabled {added} selected model(s)"),
        };
        cx.notify();
    }

    pub(crate) fn probe_managed_model(
        &mut self,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.provider_ui.probing_model_key.is_some() {
            return;
        }
        // Flush any uncommitted URL/Key edits if probing a model of the currently loaded channel.
        if self.provider_ui.loaded_channel_id.is_some() {
            self.commit_selected_channel_inline(window, cx);
        }
        let creds = CredentialStore::new(CredentialStore::default_path());
        let env_fallback = self.legacy_fallback.as_ref();
        let Some(target) =
            self.provider_ui
                .provider_registry
                .resolve_target(&key, &creds, env_fallback)
        else {
            self.settings_ui.settings_error = self
                .tr(
                    "未找到该模型的有效目标渠道或账户。",
                    "Could not resolve model target.",
                )
                .into();
            cx.notify();
            return;
        };

        self.provider_ui.probing_model_key = Some(key.clone());
        self.settings_ui.settings_error.clear();
        cx.notify();

        let base_url = target.base_url;
        let wire_api = target.wire_api;
        let token = target.bearer_token;
        let model_id = target.model_id.clone();
        let source_label = target.source_label.clone();
        let extra_headers = match target.account_id_header {
            Some(acct) if !acct.trim().is_empty() => {
                vec![("chatgpt-account-id".to_string(), acct)]
            }
            _ => Vec::new(),
        };

        let probe_model_id = model_id.clone();
        let worker = self.runtime.spawn(async move {
            cnx_runtime::LlmClient::new()
                .with_extra_headers(extra_headers)
                .probe_model_connectivity(&base_url, token.as_deref(), wire_api, &probe_model_id)
                .await
        });

        cx.spawn_in(window, async move |this, cx| {
            let outcome = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.provider_ui.probing_model_key = None;
                match outcome {
                    Ok(probe) => {
                        if probe.ok {
                            this.settings_ui.settings_error.clear();
                            this.status_message = match this.language {
                                Language::Chinese => format!(
                                    "连通性测试通过：{source_label} / {model_id}（耗时 {} ms）",
                                    probe.latency_ms
                                ),
                                Language::English => format!(
                                    "Connectivity OK: {source_label} / {model_id} ({} ms)",
                                    probe.latency_ms
                                ),
                            };
                        } else {
                            this.settings_ui.settings_error = match this.language {
                                Language::Chinese => format!(
                                    "连通性测试失败（{source_label} / {model_id}）：{}",
                                    probe.message
                                ),
                                Language::English => format!(
                                    "Connectivity failed ({source_label} / {model_id}): {}",
                                    probe.message
                                ),
                            };
                        }
                        this.provider_ui.model_probe_results.insert(key, probe);
                    }
                    Err(err) => {
                        this.settings_ui.settings_error = format!("Probe task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn probe_channel_quick(
        &mut self,
        channel_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active_key = self
            .provider_ui
            .provider_registry
            .active_model()
            .filter(|m| matches!(&m.source, ModelSource::Channel { channel_id: cid } if cid == channel_id))
            .map(|m| m.key.clone())
            .or_else(|| {
                self.provider_ui
                    .provider_registry
                    .models
                    .iter()
                    .find(|m| {
                        m.enabled
                            && matches!(&m.source, ModelSource::Channel { channel_id: cid } if cid == channel_id)
                    })
                    .map(|m| m.key.clone())
            })
            .or_else(|| {
                self.provider_ui
                    .provider_registry
                    .models
                    .iter()
                    .find(|m| matches!(&m.source, ModelSource::Channel { channel_id: cid } if cid == channel_id))
                    .map(|m| m.key.clone())
            });
        if let Some(model_key) = active_key {
            self.probe_managed_model(model_key, window, cx);
        } else {
            self.fetch_channel_models(channel_id.to_string(), false, window, cx);
        }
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
        let raw_input = self
            .provider_ui
            .custom_model_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if raw_input.is_empty() {
            return;
        }
        let target = match &self.provider_ui.selected_node {
            settings::ProviderNavSelection::Channel(cid) => Some(ModelSource::Channel {
                channel_id: cid.clone(),
            }),
            settings::ProviderNavSelection::OAuthPool(provider) => {
                Some(ModelSource::ProviderPool {
                    provider: *provider,
                })
            }
            _ => self
                .provider_ui
                .provider_registry
                .channels
                .first()
                .map(|c| ModelSource::Channel {
                    channel_id: c.id.clone(),
                })
                .or_else(|| {
                    self.provider_ui
                        .provider_registry
                        .accounts
                        .first()
                        .map(|a| ModelSource::ProviderPool {
                            provider: a.provider,
                        })
                }),
        };
        let Some(source) = target else {
            self.settings_ui.settings_error = self
                .tr(
                    "请先在左侧选择或添加一个供应商，再添加模型。",
                    "Select or add a provider on the left before adding models.",
                )
                .into();
            cx.notify();
            return;
        };

        let mut last_added_key = None;
        let mut added_count = 0usize;
        for model_id in raw_input
            .split([',', '\n', '，'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(key) =
                self.provider_ui
                    .provider_registry
                    .add_custom_model(source.clone(), model_id, None)
            {
                // Check if remote discovery cache already holds metadata for this exact ID!
                if let Some(discovered) = self
                    .provider_ui
                    .discovered_models
                    .iter()
                    .find(|d| d.id.eq_ignore_ascii_case(model_id))
                {
                    if let Some(m) = self
                        .provider_ui
                        .provider_registry
                        .models
                        .iter_mut()
                        .find(|m| m.key == key)
                    {
                        m.detected_vision = discovered.supports_vision;
                        m.detected_context_window = discovered.context_window;
                        m.detected_max_output_tokens = discovered.max_output_tokens;
                    }
                }
                last_added_key = Some(key);
                added_count += 1;
            }
        }

        if let Some(key) = last_added_key {
            if added_count == 1 {
                self.provider_ui
                    .provider_registry
                    .set_active_model_by_key(&key);
            }
            self.save_provider_registry();
            self.sync_active_target_to_fields(window, cx);
            self.provider_ui
                .custom_model_input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.settings_ui.settings_error.clear();
            let _ = model_key_for;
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
            self.status_message = self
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
        let mut first_channel_id: Option<String> = None;
        for cred in &discovered {
            let Some(secret) = cred.api_key_or_token.as_deref() else {
                continue;
            };
            let (default_url, _) =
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
                let model_refs = if resolved_base.contains("YOUR-RESOURCE") {
                    cnx_runtime::provider_registry::default_models_for_provider(cred.provider)
                } else {
                    &[]
                };
                self.provider_ui.provider_registry.add_channel(
                    ChannelProfile {
                        id: String::new(),
                        name: cred.label.clone(),
                        base_url: resolved_base.clone(),
                        wire_api: cred.wire_api,
                        enabled: true,
                        source: ChannelSource::CodexConfig,
                        created_at: desktop_state::now(),
                    },
                    model_refs,
                )
            };
            let _ = store.save_channel_key(
                &ch_id,
                StoredApiKey {
                    api_key: secret.to_string(),
                    api_base: Some(resolved_base),
                },
            );
            if first_channel_id.is_none() {
                first_channel_id = Some(ch_id);
            }
            imported += 1;
        }
        self.save_provider_registry();
        self.sync_active_target_to_fields(window, cx);
        self.status_message = if self.language == Language::Chinese {
            format!("已发现并导入 {imported} 个本地 CLI/环境变量供应商")
        } else {
            format!("Discovered & imported {imported} local CLI/env provider(s)")
        };
        if let Some(cid) = first_channel_id {
            self.select_provider_nav_node(
                settings::ProviderNavSelection::Channel(cid.clone()),
                window,
                cx,
            );
            let should_probe = self
                .provider_ui
                .provider_registry
                .channels
                .iter()
                .find(|c| c.id == cid)
                .is_some_and(|c| !c.base_url.contains("YOUR-RESOURCE"));
            if should_probe {
                self.fetch_channel_models(cid, true, window, cx);
                return;
            }
        }
        cx.notify();
    }

    pub(crate) fn remove_managed_model(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.provider_ui.provider_registry.remove_model(key) {
            if self.provider_ui.editing_metadata_model_key.as_deref() == Some(key) {
                self.provider_ui.editing_metadata_model_key = None;
            }
            self.provider_ui.model_probe_results.remove(key);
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
