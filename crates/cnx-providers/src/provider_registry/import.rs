use anyhow::{Context, Result};

use crate::{
    auth::{AccountCredential, AuthProvider, CredentialStore, ParsedCodexAccount, StoredApiKey},
    codex_config::CodexDiscoveredBundle,
};

use super::{
    default_endpoint_for_provider, model_key_for, normalize_base_url, unix_now, AccountProfile,
    BakedProviderSeed, ChannelProfile, ChannelSource, CodexProviderImportSummary, ManagedModel,
    ModelOrigin, ModelSource, ProviderRegistry, WireApi,
};

impl ProviderRegistry {
    pub fn upsert_codex_account(
        &mut self,
        parsed: &ParsedCodexAccount,
        label_hint: Option<&str>,
        creds: &CredentialStore,
    ) -> Result<(String, bool)> {
        let access_token = parsed
            .access_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .context("Codex account JSON does not contain an access_token")?;
        let provider = AuthProvider::ChatGpt;
        let (base_url, wire_api) = default_endpoint_for_provider(provider);

        let existing_idx = self.accounts.iter().position(|a| {
            a.provider == provider
                && ((parsed.account_id.is_some() && a.account_id == parsed.account_id)
                    || (parsed.email.is_some() && a.email == parsed.email))
        });

        let label = label_hint
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| parsed.email.clone())
            .or_else(|| {
                parsed
                    .account_id
                    .as_deref()
                    .map(|id| format!("Codex {}", id.chars().take(8).collect::<String>()))
            })
            .unwrap_or_else(|| "Codex Account".to_string());

        let (account_id, is_new) = if let Some(idx) = existing_idx {
            let existing = &mut self.accounts[idx];
            if parsed.email.is_some() {
                existing.email = parsed.email.clone();
            }
            if parsed.plan.is_some() {
                existing.plan = parsed.plan.clone();
            }
            if parsed.account_id.is_some() {
                existing.account_id = parsed.account_id.clone();
            }
            if label_hint.is_some_and(|s| !s.trim().is_empty()) {
                existing.label = label;
            }
            (existing.id.clone(), false)
        } else {
            let id = self.add_account(AccountProfile {
                id: String::new(),
                provider,
                label,
                email: parsed.email.clone(),
                plan: parsed.plan.clone(),
                account_id: parsed.account_id.clone(),
                base_url: base_url.to_string(),
                wire_api,
                enabled: true,
                is_default: self.accounts.iter().all(|a| a.provider != provider),
                created_at: unix_now(),
            });
            (id, true)
        };

        creds.save_account_token(AccountCredential {
            id: account_id.clone(),
            provider,
            access_token: access_token.to_string(),
            refresh_token: parsed.refresh_token.clone(),
            id_token: parsed.id_token.clone(),
            account_id: parsed.account_id.clone(),
            token_type: "Bearer".into(),
            expires_at: parsed.expires_at,
        })?;
        self.seed_provider_pool_models(provider);
        Ok((account_id, is_new))
    }

    pub fn import_codex_bundle(
        &mut self,
        bundle: &CodexDiscoveredBundle,
        creds: &CredentialStore,
    ) -> Result<CodexProviderImportSummary> {
        let mut summary = CodexProviderImportSummary::default();
        let mut first_active_model_key: Option<String> = None;

        for provider in &bundle.providers {
            let norm_url = normalize_base_url(&provider.base_url);
            let wire_api = WireApi::from_codex_wire_api(provider.wire_api.as_deref());
            let existing_idx = self.channels.iter().position(|c| {
                normalize_base_url(&c.base_url) == norm_url
                    && c.name.eq_ignore_ascii_case(&provider.name)
            });
            let channel_id = if let Some(idx) = existing_idx {
                self.channels[idx].wire_api = wire_api;
                self.channels[idx].enabled = true;
                summary.channels_updated += 1;
                self.channels[idx].id.clone()
            } else {
                summary.channels_added += 1;
                self.add_channel(
                    ChannelProfile {
                        id: String::new(),
                        name: provider.name.clone(),
                        base_url: norm_url.clone(),
                        wire_api,
                        enabled: true,
                        source: ChannelSource::CodexConfig,
                        created_at: unix_now(),
                    },
                    &[],
                )
            };

            if let Some(ref key) = provider.api_key {
                if !key.trim().is_empty() {
                    creds.save_channel_key(
                        &channel_id,
                        StoredApiKey {
                            api_key: key.clone(),
                            api_base: Some(norm_url.clone()),
                        },
                    )?;
                }
            }

            if let Some(ref model_id) = provider.default_model {
                let source = ModelSource::Channel {
                    channel_id: channel_id.clone(),
                };
                let before = self.models.len();
                if let Some(key) = self.add_custom_model(source, model_id, None) {
                    if self.models.len() > before {
                        if let Some(m) = self.models.iter_mut().find(|m| m.key == key) {
                            m.origin = ModelOrigin::Imported;
                        }
                        summary.models_added += 1;
                    }
                    if provider.is_active {
                        first_active_model_key = Some(key);
                    }
                }
            }
        }

        if let Some(ref oauth) = bundle.oauth_account {
            if oauth.access_token.is_some() {
                let before_models = self.models.len();
                let (_, is_new) = self.upsert_codex_account(oauth, None, creds)?;
                if is_new {
                    summary.accounts_added += 1;
                } else {
                    summary.accounts_updated += 1;
                }
                summary.models_added += self.models.len().saturating_sub(before_models);
                if first_active_model_key.is_none() {
                    if let Some(ref active_model) = bundle.active_model {
                        let pool = ModelSource::ProviderPool {
                            provider: AuthProvider::ChatGpt,
                        };
                        let key = self.add_custom_model(pool, active_model, None);
                        first_active_model_key = key;
                    }
                }
            }
        }

        if let Some(key) = first_active_model_key {
            self.active_model_key = Some(key);
        }
        self.ensure_active_model_valid();
        Ok(summary)
    }

    pub fn migrate_from_legacy(
        &mut self,
        legacy_api_base: Option<&str>,
        legacy_model: &str,
        legacy_auth_provider: Option<AuthProvider>,
        has_env_api_key: bool,
        creds: &CredentialStore,
        builtin_models: &[(&str, &str)],
    ) {
        if !self.accounts.is_empty() || !self.channels.is_empty() || !self.models.is_empty() {
            return;
        }

        if let Ok(records) = creds.load() {
            let mut providers: Vec<_> = records.keys().copied().collect();
            providers.sort_by_key(|p| p.as_str());
            for provider in providers {
                if let Some(rec) = records.get(&provider) {
                    let (base, wire) = default_endpoint_for_provider(provider);
                    let acct_id = self.add_account(AccountProfile {
                        id: String::new(),
                        provider,
                        label: format!("{} (Migrated)", provider.as_str()),
                        email: None,
                        plan: None,
                        account_id: None,
                        base_url: base.to_string(),
                        wire_api: wire,
                        enabled: true,
                        is_default: true,
                        created_at: unix_now(),
                    });
                    let _ = creds.save_account_token(AccountCredential {
                        id: acct_id,
                        provider,
                        access_token: rec.access_token.clone(),
                        refresh_token: rec.refresh_token.clone(),
                        id_token: None,
                        account_id: None,
                        token_type: rec.token_type.clone(),
                        expires_at: rec.expires_at,
                    });
                }
            }
        }

        let stored_api_key = creds
            .load_api_key()
            .ok()
            .flatten()
            .filter(|k| !k.api_key.trim().is_empty());
        let explicit_base = legacy_api_base
            .map(normalize_base_url)
            .filter(|s| !s.is_empty())
            .filter(|b| {
                !b.to_ascii_lowercase().contains("sensenova")
                    || stored_api_key
                        .as_ref()
                        .is_some_and(|k| k.matches_api_base(b))
            });
        let trimmed_model = legacy_model.trim();

        if stored_api_key.is_none() && explicit_base.is_none() && !has_env_api_key {
            if !trimmed_model.is_empty()
                && !trimmed_model.to_ascii_lowercase().starts_with("sensenova")
            {
                if let Some(provider) =
                    legacy_auth_provider.filter(|p| p.supplies_model_credential())
                {
                    let pool_source = ModelSource::ProviderPool { provider };
                    if let Some(existing) = self
                        .models
                        .iter()
                        .find(|m| m.source == pool_source && m.model_id == trimmed_model)
                    {
                        self.active_model_key = Some(existing.key.clone());
                    } else if let Some(key) =
                        self.add_custom_model(pool_source, trimmed_model, None)
                    {
                        self.active_model_key = Some(key);
                    }
                }
            }
            self.ensure_active_model_valid();
            return;
        }

        let norm_base = explicit_base
            .or_else(|| {
                stored_api_key
                    .as_ref()
                    .and_then(|k| k.api_base.as_deref())
                    .map(normalize_base_url)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| "https://api.openai.com/v1".into());
        let is_sensenova_base = norm_base.to_ascii_lowercase().contains("sensenova");
        let channel_name = if norm_base.contains("deepseek") {
            "DeepSeek"
        } else if norm_base.contains("openai") {
            "OpenAI"
        } else {
            "Default Channel"
        };
        let channel_id = self.add_channel(
            ChannelProfile {
                id: String::new(),
                name: channel_name.into(),
                base_url: norm_base.clone(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Legacy,
                created_at: unix_now(),
            },
            &[],
        );
        if let Some(stored) = stored_api_key {
            if stored.matches_api_base(&norm_base) || stored.api_base.is_none() {
                let _ = creds.save_channel_key(&channel_id, stored);
            }
        }

        let channel_source = ModelSource::Channel {
            channel_id: channel_id.clone(),
        };
        for (name, id) in builtin_models {
            if !is_sensenova_base && id.trim().to_ascii_lowercase().starts_with("sensenova") {
                continue;
            }
            let key = model_key_for(&channel_source, id);
            self.models.push(ManagedModel::new(
                key,
                (*id).to_string(),
                (*name).to_string(),
                channel_source.clone(),
                true,
                ModelOrigin::Builtin,
            ));
        }
        let skip_foreign_sensenova_model =
            !is_sensenova_base && trimmed_model.to_ascii_lowercase().starts_with("sensenova");
        if !trimmed_model.is_empty() && !skip_foreign_sensenova_model {
            if let Some(provider) = legacy_auth_provider.filter(|p| p.supplies_model_credential()) {
                let pool_source = ModelSource::ProviderPool { provider };
                if let Some(existing) = self
                    .models
                    .iter()
                    .find(|m| m.source == pool_source && m.model_id == trimmed_model)
                {
                    self.active_model_key = Some(existing.key.clone());
                } else if let Some(key) = self.add_custom_model(pool_source, trimmed_model, None) {
                    self.active_model_key = Some(key);
                }
            } else if let Some(key) = self.add_custom_model(channel_source, trimmed_model, None) {
                self.active_model_key = Some(key);
            }
        }
        self.ensure_active_model_valid();
    }

    /// Ensure the build-time baked gateway is present as an enabled channel with
    /// its default model, and store its credential when the channel has none.
    ///
    /// This runs on every start (unlike `migrate_from_legacy`, which only fires
    /// on an empty registry), so installs that already own channels/models still
    /// see the built-in gateway in the provider and model lists.
    ///
    /// Returns true when the registry changed and must be persisted.
    pub fn ensure_baked_provider_channel(
        &mut self,
        seed: &BakedProviderSeed,
        creds: &CredentialStore,
        env_fallback_key: Option<&StoredApiKey>,
    ) -> bool {
        let norm_base = normalize_base_url(&seed.base_url);
        if norm_base.is_empty() {
            return false;
        }
        let channel_name = {
            let trimmed = seed.name.trim();
            if trimmed.is_empty() {
                format!("Built-in Gateway ({})", host_of(&norm_base))
            } else {
                trimmed.to_string()
            }
        };
        let wire_api = seed.wire_api;
        let mut changed = false;

        let channel_id = match self.find_channel_id_by_base_url(&norm_base) {
            Some(existing_id) => {
                if let Some(channel) = self.channels.iter_mut().find(|c| c.id == existing_id) {
                    // Only relabel a channel that clearly came from a default
                    // seed; never rewrite a channel the user configured by hand.
                    if channel.source == ChannelSource::Legacy {
                        if channel.name != channel_name {
                            channel.name = channel_name;
                            changed = true;
                        }
                        if channel.wire_api != wire_api {
                            channel.wire_api = wire_api;
                            changed = true;
                        }
                        if !channel.enabled {
                            channel.enabled = true;
                            changed = true;
                        }
                    }
                }
                existing_id
            }
            None => {
                changed = true;
                self.add_channel(
                    ChannelProfile {
                        id: String::new(),
                        name: channel_name,
                        base_url: norm_base.clone(),
                        wire_api,
                        enabled: true,
                        source: ChannelSource::Legacy,
                        created_at: unix_now(),
                    },
                    &[],
                )
            }
        };

        let source = ModelSource::Channel {
            channel_id: channel_id.clone(),
        };

        // Resolve the credential first: a channel that already exists at the
        // baked base URL without a key (a half-finished manual attempt, or a
        // leftover from a failed save) must be adopted and enabled, otherwise
        // `enabled_models()` keeps hiding the seeded model because its source
        // stays disabled.
        let mut baked_credential_ready = false;
        if let Some(api_key) = seed
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
        {
            let has_key = creds
                .get_channel_key(&channel_id)
                .ok()
                .flatten()
                .is_some_and(|stored| !stored.api_key.trim().is_empty());
            baked_credential_ready = has_key
                || creds
                    .save_channel_key(
                        &channel_id,
                        StoredApiKey {
                            api_key: api_key.to_string(),
                            api_base: Some(norm_base.clone()),
                        },
                    )
                    .is_ok();
        }
        if baked_credential_ready {
            if let Some(channel) = self.channels.iter_mut().find(|c| c.id == channel_id) {
                if !channel.enabled {
                    channel.enabled = true;
                    changed = true;
                }
            }
        }

        if let Some(model_id) = seed
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
        {
            let key = model_key_for(&source, model_id);
            let already_enabled = self.models.iter().any(|m| m.key == key && m.enabled);
            let known = self.models.iter().any(|m| m.key == key);
            if let Some(key) = self.add_custom_model(source.clone(), model_id, None) {
                if !known {
                    if let Some(model) = self.models.iter_mut().find(|m| m.key == key) {
                        model.origin = ModelOrigin::Builtin;
                    }
                }
                if !already_enabled {
                    changed = true;
                }
                if self.active_model_key.is_none() {
                    self.active_model_key = Some(key);
                    changed = true;
                }
            }
        }
        self.ensure_active_model_valid();

        // A selection that resolves without any credential (for example a
        // channel whose key never got saved) cannot work, while the baked
        // gateway can. Promote the seeded model instead of leaving the user on
        // a dead channel. Local endpoints need no key and are left untouched.
        if baked_credential_ready && !is_local_endpoint(&norm_base) {
            if let Some(model_id) = seed
                .model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
            {
                let active_lacks_credential = self
                    .resolve_active_target(creds, env_fallback_key)
                    .is_none_or(|target| {
                        target.bearer_token.is_none() && !is_local_endpoint(&target.base_url)
                    });
                let baked_key = model_key_for(&source, model_id);
                if active_lacks_credential
                    && self.models.iter().any(|m| m.key == baked_key && m.enabled)
                    && self.active_model_key.as_deref() != Some(baked_key.as_str())
                {
                    self.active_model_key = Some(baked_key);
                    changed = true;
                }
            }
        }

        changed
    }
}

fn is_local_endpoint(base_url: &str) -> bool {
    let Ok(url) = url::Url::parse(base_url) else {
        return false;
    };
    match url.host() {
        Some(url::Host::Domain(host)) => {
            let host = host.trim_end_matches('.').to_ascii_lowercase();
            host == "localhost" || host.ends_with(".localhost")
        }
        Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unspecified(),
        None => false,
    }
}

fn host_of(normalized_base: &str) -> String {
    url::Url::parse(normalized_base)
        .ok()
        .and_then(|url| {
            url.host_str().map(|host| match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_string(),
            })
        })
        .unwrap_or_else(|| normalized_base.to_string())
}
