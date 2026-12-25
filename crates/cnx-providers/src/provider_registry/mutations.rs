use std::collections::{HashMap, HashSet};

use crate::auth::{AuthProvider, StoredApiKey};

use super::{
    default_endpoint_for_provider, default_models_for_provider, model_key_for, normalize_base_url,
    random_suffix, unix_now, AccountProfile, ChannelProfile, ChannelSource, ManagedModel,
    ModelOrigin, ModelSource, ProviderRegistry, WireApi,
};

fn has_explicit_capability_overrides(m: &ManagedModel) -> bool {
    m.supports_vision.is_some() || m.context_window.is_some() || m.max_output_tokens.is_some()
}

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
                self.models.push(ManagedModel::new(
                    key.clone(),
                    (*model_id).to_string(),
                    (*display).to_string(),
                    source.clone(),
                    true,
                    ModelOrigin::Builtin,
                ));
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
                self.models.push(ManagedModel::new(
                    key.clone(),
                    clean_id.to_string(),
                    display_name,
                    source.clone(),
                    true,
                    ModelOrigin::Builtin,
                ));
                if self.active_model_key.is_none() {
                    self.active_model_key = Some(key);
                }
            }
        }
        id
    }

    pub fn find_matching_channel_id(
        &self,
        name: &str,
        base_url: &str,
        wire_api: WireApi,
    ) -> Option<String> {
        let clean_name = name.trim();
        let clean_base = normalize_base_url(base_url);
        self.channels
            .iter()
            .find(|c| {
                c.name.trim().eq_ignore_ascii_case(clean_name)
                    && normalize_base_url(&c.base_url) == clean_base
                    && c.wire_api == wire_api
            })
            .map(|c| c.id.clone())
    }

    /// Find an existing channel that points at the same normalized base URL.
    /// Used to keep build-time default channels deduplicated across restarts.
    pub fn find_channel_id_by_base_url(&self, base_url: &str) -> Option<String> {
        let clean_base = normalize_base_url(base_url);
        if clean_base.is_empty() {
            return None;
        }
        self.channels
            .iter()
            .find(|c| normalize_base_url(&c.base_url) == clean_base)
            .map(|c| c.id.clone())
    }

    pub fn upsert_channel(
        &mut self,
        profile: ChannelProfile,
        initial_models: &[(&str, &str)],
    ) -> (String, bool) {
        if let Some(existing_id) =
            self.find_matching_channel_id(&profile.name, &profile.base_url, profile.wire_api)
        {
            if let Some(existing) = self.channels.iter_mut().find(|c| c.id == existing_id) {
                existing.enabled = true;
            }
            let source = ModelSource::Channel {
                channel_id: existing_id.clone(),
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
                    self.models.push(ManagedModel::new(
                        key.clone(),
                        clean_id.to_string(),
                        display_name,
                        source.clone(),
                        true,
                        ModelOrigin::Builtin,
                    ));
                    if self.active_model_key.is_none() {
                        self.active_model_key = Some(key);
                    }
                }
            }
            return (existing_id, false);
        }
        let id = self.add_channel(profile, initial_models);
        (id, true)
    }

    pub fn deduplicate_channels(&mut self, channel_keys: &HashMap<String, StoredApiKey>) -> usize {
        let mut groups: HashMap<(String, String, WireApi), Vec<usize>> = HashMap::new();
        for (idx, channel) in self.channels.iter().enumerate() {
            let sig = (
                channel.name.trim().to_ascii_lowercase(),
                normalize_base_url(&channel.base_url),
                channel.wire_api,
            );
            groups.entry(sig).or_default().push(idx);
        }

        let mut dup_to_primary: HashMap<String, String> = HashMap::new();
        for indices in groups.into_values() {
            if indices.len() <= 1 {
                continue;
            }
            let has_key = |idx: usize| {
                channel_keys
                    .get(&self.channels[idx].id)
                    .is_some_and(|k| !k.api_key.trim().is_empty())
            };
            let primary_idx = indices
                .iter()
                .copied()
                .find(|&idx| has_key(idx) && self.channels[idx].enabled)
                .or_else(|| indices.iter().copied().find(|&idx| has_key(idx)))
                .or_else(|| {
                    indices
                        .iter()
                        .copied()
                        .find(|&idx| self.channels[idx].enabled)
                })
                .unwrap_or(indices[0]);
            let primary_id = self.channels[primary_idx].id.clone();
            let primary_secret = channel_keys
                .get(&primary_id)
                .map(|k| k.api_key.trim())
                .filter(|s| !s.is_empty());

            for &idx in &indices {
                if idx == primary_idx {
                    continue;
                }
                let dup_id = &self.channels[idx].id;
                let dup_secret = channel_keys
                    .get(dup_id)
                    .map(|k| k.api_key.trim())
                    .filter(|s| !s.is_empty());
                if dup_secret.is_none() || dup_secret == primary_secret {
                    dup_to_primary.insert(dup_id.clone(), primary_id.clone());
                }
            }
        }

        if dup_to_primary.is_empty() {
            return 0;
        }

        let mut existing_keys: HashSet<String> =
            self.models.iter().map(|m| m.key.clone()).collect();
        let old_models = std::mem::take(&mut self.models);
        let mut migrated = Vec::with_capacity(old_models.len());
        for mut model in old_models {
            if let ModelSource::Channel { channel_id } = &model.source {
                if let Some(primary_id) = dup_to_primary.get(channel_id) {
                    let new_source = ModelSource::Channel {
                        channel_id: primary_id.clone(),
                    };
                    let new_key = model_key_for(&new_source, &model.model_id);
                    if self.active_model_key.as_deref() == Some(model.key.as_str()) {
                        self.active_model_key = Some(new_key.clone());
                    }
                    if existing_keys.insert(new_key.clone()) {
                        model.key = new_key;
                        model.source = new_source;
                        migrated.push(model);
                    }
                    continue;
                }
            }
            migrated.push(model);
        }
        self.models = migrated;

        let removed = dup_to_primary.len();
        self.channels
            .retain(|c| !dup_to_primary.contains_key(&c.id));
        self.ensure_active_model_valid();
        removed
    }

    /// Removes stale SenseNova placeholder models (`sensenova-*`) that were seeded into
    /// non-SenseNova channels by legacy migrations, while preserving genuine SenseNova channels
    /// and explicit user-added models on non-Legacy channels.
    pub fn prune_foreign_sensenova_models(&mut self) -> usize {
        let channel_meta: HashMap<&str, (bool, ChannelSource)> = self
            .channels
            .iter()
            .map(|c| {
                (
                    c.id.as_str(),
                    (
                        c.base_url.to_ascii_lowercase().contains("sensenova"),
                        c.source,
                    ),
                )
            })
            .collect();
        let before = self.models.len();
        self.models.retain(|m| {
            let ModelSource::Channel { channel_id } = &m.source else {
                return true;
            };
            let Some(&(is_sensenova_channel, source_kind)) = channel_meta.get(channel_id.as_str())
            else {
                return true;
            };
            if is_sensenova_channel {
                return true;
            }
            let lower_id = m.model_id.trim().to_ascii_lowercase();
            if !lower_id.starts_with("sensenova") {
                return true;
            }
            if m.origin == ModelOrigin::Builtin {
                return false;
            }
            if source_kind == ChannelSource::Legacy && lower_id == "sensenova-6.8-flash-lite" {
                return false;
            }
            true
        });
        let removed = before.saturating_sub(self.models.len());
        if removed > 0 {
            self.ensure_active_model_valid();
        }
        removed
    }

    pub fn prune_unconfigured_legacy_default_channel(
        &mut self,
        channel_keys: &HashMap<String, StoredApiKey>,
        has_legacy_or_env_sensenova_key: bool,
    ) -> bool {
        if has_legacy_or_env_sensenova_key {
            return false;
        }
        let to_remove: Vec<String> = self
            .channels
            .iter()
            .filter(|c| {
                c.source == ChannelSource::Legacy
                    && c.name == "SenseNova"
                    && normalize_base_url(&c.base_url) == "https://token.sensenova.cn/v1"
                    && !channel_keys
                        .get(&c.id)
                        .is_some_and(|k| !k.api_key.trim().is_empty())
                    && self
                        .models
                        .iter()
                        .filter(|m| {
                            matches!(&m.source, ModelSource::Channel { channel_id } if channel_id == &c.id)
                        })
                        .all(|m| m.origin == ModelOrigin::Builtin)
            })
            .map(|c| c.id.clone())
            .collect();
        if to_remove.is_empty() {
            return false;
        }
        let mut removed_any = false;
        for id in to_remove {
            removed_any |= self.remove_channel(&id);
        }
        removed_any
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
        let fetched: Vec<crate::provider::FetchedModelInfo> = model_ids
            .iter()
            .map(|id| crate::provider::FetchedModelInfo {
                id: id.clone(),
                ..Default::default()
            })
            .collect();
        self.merge_fetched_models_with_metadata(source, &fetched, enable_new)
    }

    pub fn merge_fetched_models_with_metadata(
        &mut self,
        source: ModelSource,
        fetched: &[crate::provider::FetchedModelInfo],
        enable_new: bool,
    ) -> usize {
        let mut key_to_idx: HashMap<String, usize> = self
            .models
            .iter()
            .enumerate()
            .map(|(i, m)| (m.key.clone(), i))
            .collect();
        let mut added = 0usize;
        for info in fetched {
            let clean_id = info.id.trim();
            if clean_id.is_empty() {
                continue;
            }
            let key = model_key_for(&source, clean_id);
            if let Some(&idx) = key_to_idx.get(&key) {
                let existing = &mut self.models[idx];
                if let Some(detected) = info.supports_vision {
                    existing.detected_vision = Some(detected);
                }
                if let Some(ctx) = info.context_window.filter(|&n| n > 0) {
                    existing.detected_context_window = Some(ctx);
                }
                if let Some(out) = info.max_output_tokens.filter(|&n| n > 0) {
                    existing.detected_max_output_tokens = Some(out);
                }
                if existing.display_name == existing.model_id {
                    if let Some(ref disp) = info.display_name {
                        let clean_disp = disp.trim();
                        if !clean_disp.is_empty() {
                            existing.display_name = clean_disp.to_string();
                        }
                    }
                }
                continue;
            }
            let new_idx = self.models.len();
            key_to_idx.insert(key.clone(), new_idx);
            let display_name = info
                .display_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(clean_id)
                .to_string();
            let mut created = ManagedModel::new(
                key.clone(),
                clean_id.to_string(),
                display_name,
                source.clone(),
                enable_new,
                ModelOrigin::Fetched,
            );
            created.detected_vision = info.supports_vision;
            created.detected_context_window = info.context_window.filter(|&n| n > 0);
            created.detected_max_output_tokens = info.max_output_tokens.filter(|&n| n > 0);
            self.models.push(created);
            if enable_new && self.active_model_key.is_none() {
                self.active_model_key = Some(key);
            }
            added += 1;
        }
        added
    }

    /// Reconciles a source's model list with the active chat/coding models returned by its gateway.
    /// Replaces static `Builtin` placeholders and prunes stale or superseded `Fetched` entries,
    /// while preserving `Manual` models, personal overrides, and existing enabled/disabled toggles.
    pub fn sync_fetched_models_with_metadata(
        &mut self,
        source: ModelSource,
        active_fetched: &[crate::provider::FetchedModelInfo],
        enable_new: bool,
    ) -> usize {
        let valid_fetched: Vec<&crate::provider::FetchedModelInfo> = active_fetched
            .iter()
            .filter(|info| !info.id.trim().is_empty())
            .collect();
        if valid_fetched.is_empty() {
            return 0;
        }

        let active_ids: HashSet<&str> = valid_fetched.iter().map(|info| info.id.trim()).collect();
        let active_was_on_source = self
            .active_model_key
            .as_deref()
            .and_then(|k| self.models.iter().find(|m| m.key == k))
            .is_some_and(|m| m.source == source);

        self.models.retain(|m| {
            if m.source != source {
                return true;
            }
            if m.origin == ModelOrigin::Manual || has_explicit_capability_overrides(m) {
                return true;
            }
            match m.origin {
                ModelOrigin::Builtin | ModelOrigin::Fetched => {
                    active_ids.contains(m.model_id.trim())
                }
                ModelOrigin::Manual | ModelOrigin::Imported => true,
            }
        });

        for m in &mut self.models {
            if m.source == source
                && m.origin == ModelOrigin::Builtin
                && active_ids.contains(m.model_id.trim())
            {
                m.origin = ModelOrigin::Fetched;
            }
        }

        let owned_fetched: Vec<crate::provider::FetchedModelInfo> =
            valid_fetched.into_iter().cloned().collect();
        let added =
            self.merge_fetched_models_with_metadata(source.clone(), &owned_fetched, enable_new);

        // Order auto-managed models on this source to match the gateway's flagship-first ranking.
        let rank_by_id: HashMap<&str, usize> = owned_fetched
            .iter()
            .enumerate()
            .map(|(idx, info)| (info.id.trim(), idx))
            .collect();
        let indices: Vec<usize> = self
            .models
            .iter()
            .enumerate()
            .filter_map(|(i, m)| (m.source == source).then_some(i))
            .collect();
        if indices.len() > 1 {
            let mut extracted: Vec<ManagedModel> = Vec::with_capacity(indices.len());
            for &idx in indices.iter().rev() {
                extracted.push(self.models.remove(idx));
            }
            extracted.reverse();
            extracted.sort_by_key(|m| {
                rank_by_id
                    .get(m.model_id.trim())
                    .copied()
                    .unwrap_or(usize::MAX)
            });
            let insert_at = indices[0].min(self.models.len());
            for (offset, m) in extracted.into_iter().enumerate() {
                self.models.insert(insert_at + offset, m);
            }
        }

        let active_still_valid = self.active_model_key.as_deref().is_some_and(|k| {
            self.models
                .iter()
                .any(|m| m.key == k && m.enabled && self.is_source_enabled(&m.source))
        });
        if !active_still_valid && active_was_on_source {
            if let Some(first_on_source) = self
                .models
                .iter()
                .find(|m| m.source == source && m.enabled && self.is_source_enabled(&m.source))
                .map(|m| m.key.clone())
            {
                self.active_model_key = Some(first_on_source);
            }
        }
        self.ensure_active_model_valid();
        added
    }

    /// Clears non-manual models without personal overrides on a channel (e.g. when Base URL changes).
    pub fn clear_channel_auto_models(&mut self, channel_id: &str) -> usize {
        let before = self.models.len();
        self.models.retain(|m| {
            if !matches!(&m.source, ModelSource::Channel { channel_id: owner } if owner == channel_id)
            {
                return true;
            }
            m.origin == ModelOrigin::Manual || has_explicit_capability_overrides(m)
        });
        let removed = before.saturating_sub(self.models.len());
        if removed > 0 {
            self.ensure_active_model_valid();
        }
        removed
    }

    /// Prunes superseded legacy generations from auto-populated (`Builtin` / `Fetched`) channel
    /// model lists during startup self-healing, preserving manual additions and overrides.
    pub fn prune_superseded_channel_auto_models(&mut self) -> usize {
        let channel_ids: Vec<String> = self.channels.iter().map(|c| c.id.clone()).collect();
        let mut total_removed = 0usize;

        for cid in channel_ids {
            let source = ModelSource::Channel {
                channel_id: cid.clone(),
            };
            let peer_ids: Vec<String> = self
                .models
                .iter()
                .filter(|m| m.source == source)
                .map(|m| m.model_id.clone())
                .collect();
            if peer_ids.len() <= 1 {
                continue;
            }
            let peer_refs: Vec<&str> = peer_ids.iter().map(String::as_str).collect();
            let surviving_count = self
                .models
                .iter()
                .filter(|m| {
                    m.source == source
                        && (m.origin == ModelOrigin::Manual
                            || has_explicit_capability_overrides(m)
                            || !crate::provider::is_superseded_gateway_model(
                                &m.model_id,
                                &peer_refs,
                            ))
                })
                .count();
            if surviving_count == 0 {
                continue;
            }

            let before = self.models.len();
            self.models.retain(|m| {
                if m.source != source {
                    return true;
                }
                if m.origin == ModelOrigin::Manual || has_explicit_capability_overrides(m) {
                    return true;
                }
                !crate::provider::is_superseded_gateway_model(&m.model_id, &peer_refs)
            });
            total_removed += before.saturating_sub(self.models.len());
        }

        if total_removed > 0 {
            self.ensure_active_model_valid();
        }
        total_removed
    }

    pub fn set_model_vision_override(&mut self, key: &str, supports_vision: Option<bool>) -> bool {
        let Some(model) = self.models.iter_mut().find(|m| m.key == key) else {
            return false;
        };
        model.supports_vision = supports_vision;
        true
    }

    pub fn update_model_personal_metadata(
        &mut self,
        key: &str,
        display_name: Option<String>,
        supports_vision: Option<bool>,
        context_window: Option<usize>,
        max_output_tokens: Option<usize>,
    ) -> bool {
        let Some(model) = self.models.iter_mut().find(|m| m.key == key) else {
            return false;
        };
        if let Some(name) = display_name {
            let trimmed = name.trim();
            model.display_name = if trimmed.is_empty() {
                model.model_id.clone()
            } else {
                trimmed.to_string()
            };
        }
        model.supports_vision = supports_vision;
        model.context_window = context_window.filter(|&n| n > 0);
        model.max_output_tokens = max_output_tokens.filter(|&n| n > 0);
        true
    }

    pub fn clear_model_personal_overrides(&mut self, key: &str) -> bool {
        let Some(model) = self.models.iter_mut().find(|m| m.key == key) else {
            return false;
        };
        model.display_name = model.model_id.clone();
        model.supports_vision = None;
        model.context_window = None;
        model.max_output_tokens = None;
        true
    }

    pub fn move_channel(&mut self, channel_id: &str, delta: isize) -> bool {
        let Some(idx) = self.channels.iter().position(|c| c.id == channel_id) else {
            return false;
        };
        let next = idx as isize + delta;
        if next < 0 || next >= self.channels.len() as isize || next == idx as isize {
            return false;
        }
        self.channels.swap(idx, next as usize);
        true
    }

    pub fn move_model_within_source(&mut self, key: &str, delta: isize) -> bool {
        let Some(cur_idx) = self.models.iter().position(|m| m.key == key) else {
            return false;
        };
        let target_source = self.models[cur_idx].source.clone();
        let peer_positions: Vec<usize> = self
            .models
            .iter()
            .enumerate()
            .filter_map(|(i, m)| (m.source == target_source).then_some(i))
            .collect();
        let Some(pos_in_peers) = peer_positions.iter().position(|&i| i == cur_idx) else {
            return false;
        };
        let next_peer = pos_in_peers as isize + delta;
        if next_peer < 0
            || next_peer >= peer_positions.len() as isize
            || next_peer == pos_in_peers as isize
        {
            return false;
        }
        self.models
            .swap(cur_idx, peer_positions[next_peer as usize]);
        true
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
        self.models.push(ManagedModel::new(
            key.clone(),
            clean_id.to_string(),
            name,
            source,
            true,
            ModelOrigin::Manual,
        ));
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
