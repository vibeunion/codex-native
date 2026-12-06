use std::collections::HashSet;

use crate::auth::AuthProvider;

use super::{
    default_endpoint_for_provider, default_models_for_provider, model_key_for, normalize_base_url,
    random_suffix, unix_now, AccountProfile, ChannelProfile, ManagedModel, ModelOrigin,
    ModelSource, ProviderRegistry, WireApi,
};

impl ProviderRegistry {
    pub fn add_account(&mut self, mut profile: AccountProfile) -> String {
        if profile.id.trim().is_empty() {
            profile.id = format!("acct-{}-{}", profile.provider.as_str(), random_suffix());
        }
        if profile.created_at == 0 {
            profile.created_at = unix_now();
        }
        if profile.base_url.trim().is_empty() {
            let (base, wire) = default_endpoint_for_provider(profile.provider);
            profile.base_url = base.to_string();
            profile.wire_api = wire;
        } else {
            profile.base_url = normalize_base_url(&profile.base_url);
        }

        let has_default_for_provider = self
            .accounts
            .iter()
            .any(|a| a.provider == profile.provider && a.is_default);
        if !has_default_for_provider {
            profile.is_default = true;
        } else if profile.is_default {
            for existing in &mut self.accounts {
                if existing.provider == profile.provider {
                    existing.is_default = false;
                }
            }
        }

        let id = profile.id.clone();
        let provider = profile.provider;
        self.accounts.push(profile);
        self.seed_provider_pool_models(provider);
        id
    }

    pub fn seed_provider_pool_models(&mut self, provider: AuthProvider) {
        if !provider.supplies_model_credential() {
            return;
        }
        let source = ModelSource::ProviderPool { provider };
        let has_any = self.models.iter().any(|m| m.source == source);
        if has_any {
            return;
        }
        for (display, model_id) in default_models_for_provider(provider) {
            let key = model_key_for(&source, model_id);
            if !self.models.iter().any(|m| m.key == key) {
                self.models.push(ManagedModel {
                    key: key.clone(),
                    model_id: (*model_id).to_string(),
                    display_name: (*display).to_string(),
                    source: source.clone(),
                    enabled: true,
                    origin: ModelOrigin::Builtin,
                });
                if self.active_model_key.is_none() {
                    self.active_model_key = Some(key);
                }
            }
        }
    }

    pub fn set_default_account(&mut self, account_id: &str) -> bool {
        let Some(provider) = self
            .accounts
            .iter()
            .find(|a| a.id == account_id)
            .map(|a| a.provider)
        else {
            return false;
        };
        for account in &mut self.accounts {
            if account.provider == provider {
                account.is_default = account.id == account_id;
            }
        }
        true
    }

    pub fn toggle_account(&mut self, account_id: &str, enabled: bool) -> bool {
        let Some(account) = self.accounts.iter_mut().find(|a| a.id == account_id) else {
            return false;
        };
        account.enabled = enabled;
        self.ensure_active_model_valid();
        true
    }

    pub fn remove_account(&mut self, account_id: &str) -> bool {
        let Some(pos) = self.accounts.iter().position(|a| a.id == account_id) else {
            return false;
        };
        let removed = self.accounts.remove(pos);
        if removed.is_default {
            let next_idx = self
                .accounts
                .iter()
                .position(|a| a.provider == removed.provider && a.enabled)
                .or_else(|| {
                    self.accounts
                        .iter()
                        .position(|a| a.provider == removed.provider)
                });
            if let Some(idx) = next_idx {
                self.accounts[idx].is_default = true;
            }
        }
        self.models.retain(|m| match &m.source {
            ModelSource::Account { account_id: owner } => owner != account_id,
            ModelSource::ProviderPool { provider } => {
                *provider != removed.provider
                    || self.accounts.iter().any(|a| a.provider == *provider)
            }
            ModelSource::Channel { .. } => true,
        });
        self.ensure_active_model_valid();
        true
    }

    pub fn add_channel(
        &mut self,
        mut profile: ChannelProfile,
        initial_models: &[(&str, &str)],
    ) -> String {
        if profile.id.trim().is_empty() {
            profile.id = format!("ch-{}", random_suffix());
        }
        if profile.created_at == 0 {
            profile.created_at = unix_now();
        }
        profile.base_url = normalize_base_url(&profile.base_url);
        let id = profile.id.clone();
        self.channels.push(profile);

        let source = ModelSource::Channel {
            channel_id: id.clone(),
        };
        for (display, model_id) in initial_models {
            let clean_id = model_id.trim();
            if clean_id.is_empty() {
                continue;
            }
            let key = model_key_for(&source, clean_id);
            if !self.models.iter().any(|m| m.key == key) {
                let display_name = if display.trim().is_empty() {
                    clean_id.to_string()
                } else {
                    display.trim().to_string()
                };
                self.models.push(ManagedModel {
                    key: key.clone(),
                    model_id: clean_id.to_string(),
                    display_name,
                    source: source.clone(),
                    enabled: true,
                    origin: ModelOrigin::Builtin,
                });
                if self.active_model_key.is_none() {
                    self.active_model_key = Some(key);
                }
            }
        }
        id
    }

    pub fn update_channel(
        &mut self,
        channel_id: &str,
        name: String,
        base_url: String,
        wire_api: WireApi,
    ) -> bool {
        let Some(channel) = self.channels.iter_mut().find(|c| c.id == channel_id) else {
            return false;
        };
        channel.name = name.trim().to_string();
        channel.base_url = normalize_base_url(&base_url);
        channel.wire_api = wire_api;
        true
    }

    pub fn toggle_channel(&mut self, channel_id: &str, enabled: bool) -> bool {
        let Some(channel) = self.channels.iter_mut().find(|c| c.id == channel_id) else {
            return false;
        };
        channel.enabled = enabled;
        self.ensure_active_model_valid();
        true
    }

    pub fn remove_channel(&mut self, channel_id: &str) -> bool {
        let before = self.channels.len();
        self.channels.retain(|c| c.id != channel_id);
        if self.channels.len() == before {
            return false;
        }
        self.models.retain(|m| {
            !matches!(&m.source, ModelSource::Channel { channel_id: owner } if owner == channel_id)
        });
        self.ensure_active_model_valid();
        true
    }

    pub fn merge_fetched_models(
        &mut self,
        source: ModelSource,
        model_ids: &[String],
        enable_new: bool,
    ) -> usize {
        let mut existing_keys: HashSet<String> =
            self.models.iter().map(|m| m.key.clone()).collect();
        let mut added = 0usize;
        for raw_id in model_ids {
            let clean_id = raw_id.trim();
            if clean_id.is_empty() {
                continue;
            }
            let key = model_key_for(&source, clean_id);
            if existing_keys.contains(&key) {
                continue;
            }
            existing_keys.insert(key.clone());
            self.models.push(ManagedModel {
                key: key.clone(),
                model_id: clean_id.to_string(),
                display_name: clean_id.to_string(),
                source: source.clone(),
                enabled: enable_new,
                origin: ModelOrigin::Fetched,
            });
            if enable_new && self.active_model_key.is_none() {
                self.active_model_key = Some(key);
            }
            added += 1;
        }
        added
    }

    pub fn add_custom_model(
        &mut self,
        source: ModelSource,
        model_id: &str,
        display_name: Option<&str>,
    ) -> Option<String> {
        let clean_id = model_id.trim();
        if clean_id.is_empty() {
            return None;
        }
        let key = model_key_for(&source, clean_id);
        if let Some(existing) = self.models.iter_mut().find(|m| m.key == key) {
            existing.enabled = true;
            if let Some(name) = display_name.map(str::trim).filter(|s| !s.is_empty()) {
                existing.display_name = name.to_string();
            }
            return Some(key);
        }
        let name = display_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(clean_id)
            .to_string();
        self.models.push(ManagedModel {
            key: key.clone(),
            model_id: clean_id.to_string(),
            display_name: name,
            source,
            enabled: true,
            origin: ModelOrigin::Manual,
        });
        if self.active_model_key.is_none() {
            self.active_model_key = Some(key.clone());
        }
        Some(key)
    }

    pub fn set_model_enabled(&mut self, key: &str, enabled: bool) -> bool {
        let Some(model) = self.models.iter_mut().find(|m| m.key == key) else {
            return false;
        };
        model.enabled = enabled;
        self.ensure_active_model_valid();
        true
    }

    pub fn set_models_enabled_by_keys(&mut self, keys: &[String], enabled: bool) -> usize {
        let targets: HashSet<&str> = keys.iter().map(String::as_str).collect();
        let mut changed = 0usize;
        for model in &mut self.models {
            if targets.contains(model.key.as_str()) && model.enabled != enabled {
                model.enabled = enabled;
                changed += 1;
            }
        }
        self.ensure_active_model_valid();
        changed
    }

    pub fn remove_model(&mut self, key: &str) -> bool {
        let before = self.models.len();
        self.models.retain(|m| m.key != key);
        if self.models.len() == before {
            return false;
        }
        self.ensure_active_model_valid();
        true
    }

    pub fn is_source_enabled(&self, source: &ModelSource) -> bool {
        match source {
            ModelSource::Channel { channel_id } => self
                .channels
                .iter()
                .find(|c| c.id == *channel_id)
                .is_some_and(|c| c.enabled),
            ModelSource::Account { account_id } => self
                .accounts
                .iter()
                .find(|a| a.id == *account_id)
                .is_some_and(|a| a.enabled),
            ModelSource::ProviderPool { provider } => self
                .accounts
                .iter()
                .any(|a| a.provider == *provider && a.enabled),
        }
    }

    pub fn source_label(&self, source: &ModelSource) -> String {
        match source {
            ModelSource::Channel { channel_id } => self
                .channels
                .iter()
                .find(|c| c.id == *channel_id)
                .map(|c| c.name.clone())
                .unwrap_or_else(|| channel_id.clone()),
            ModelSource::Account { account_id } => self
                .accounts
                .iter()
                .find(|a| a.id == *account_id)
                .map(|a| a.label.clone())
                .unwrap_or_else(|| account_id.clone()),
            ModelSource::ProviderPool { provider } => match provider {
                AuthProvider::ChatGpt => "ChatGPT Pool".into(),
                AuthProvider::DeepSeek => "DeepSeek Pool".into(),
                AuthProvider::Anthropic => "Anthropic".into(),
                AuthProvider::Gemini => "Google Gemini".into(),
                AuthProvider::AzureOpenAi => "Azure OpenAI".into(),
                AuthProvider::AwsBedrock => "AWS Bedrock".into(),
                AuthProvider::Provider => "Provider".into(),
                AuthProvider::Pi => "Native OAuth".into(),
                AuthProvider::Custom => "Custom OAuth".into(),
            },
        }
    }

    pub fn source_wire_api(&self, source: &ModelSource) -> WireApi {
        match source {
            ModelSource::Channel { channel_id } => self
                .channels
                .iter()
                .find(|c| c.id == *channel_id)
                .map(|c| c.wire_api)
                .unwrap_or(WireApi::ChatCompletions),
            ModelSource::Account { account_id } => self
                .accounts
                .iter()
                .find(|a| a.id == *account_id)
                .map(|a| a.wire_api)
                .unwrap_or(WireApi::ChatCompletions),
            ModelSource::ProviderPool { provider } => self
                .accounts
                .iter()
                .find(|a| a.provider == *provider && a.is_default)
                .or_else(|| self.accounts.iter().find(|a| a.provider == *provider))
                .map(|a| a.wire_api)
                .unwrap_or_else(|| default_endpoint_for_provider(*provider).1),
        }
    }

    pub fn enabled_models(&self) -> Vec<&ManagedModel> {
        self.models
            .iter()
            .filter(|m| m.enabled && self.is_source_enabled(&m.source))
            .collect()
    }

    pub fn active_model(&self) -> Option<&ManagedModel> {
        if let Some(ref key) = self.active_model_key {
            if let Some(found) = self
                .models
                .iter()
                .find(|m| m.key == *key && m.enabled && self.is_source_enabled(&m.source))
            {
                return Some(found);
            }
        }
        self.enabled_models().into_iter().next()
    }

    pub(super) fn ensure_active_model_valid(&mut self) {
        let valid = self.active_model_key.as_ref().is_some_and(|key| {
            self.models
                .iter()
                .any(|m| m.key == *key && m.enabled && self.is_source_enabled(&m.source))
        });
        if !valid {
            self.active_model_key = self
                .enabled_models()
                .into_iter()
                .next()
                .map(|m| m.key.clone());
        }
    }

    pub fn set_active_model_by_key(&mut self, key: &str) -> bool {
        let Some(model) = self.models.iter().find(|m| m.key == key) else {
            return false;
        };
        if !model.enabled || !self.is_source_enabled(&model.source) {
            return false;
        }
        self.active_model_key = Some(key.to_string());
        true
    }
}
