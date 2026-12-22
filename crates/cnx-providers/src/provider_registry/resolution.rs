use crate::auth::{AuthProvider, CredentialStore};

use super::{
    AccountProfile, ChannelSource, ManagedModel, ModelOrigin, ModelSource, ProviderRegistry,
    ResolvedAccountCandidate, ResolvedModelTarget, WireApi,
};

impl ProviderRegistry {
    /// Returns true when at least one enabled account or channel natively serves the OpenAI/Codex catalog.
    pub fn has_codex_catalog_compatible_source(&self) -> bool {
        if self
            .accounts
            .iter()
            .any(|a| a.enabled && a.provider == AuthProvider::ChatGpt)
        {
            return true;
        }
        let chatgpt_pool = ModelSource::ProviderPool {
            provider: AuthProvider::ChatGpt,
        };
        if self.is_source_enabled(&chatgpt_pool) {
            return true;
        }
        self.channels.iter().any(|c| {
            if !c.enabled {
                return false;
            }
            if c.wire_api == WireApi::Responses {
                return true;
            }
            let lower = c.base_url.to_ascii_lowercase();
            lower.contains("api.openai.com")
                || lower.contains("chatgpt.com")
                || lower.contains("/codex")
        })
    }

    pub fn ensure_and_activate_catalog_model(
        &mut self,
        model_id: &str,
        display_name: &str,
    ) -> Option<String> {
        let clean_id = model_id.trim();
        if clean_id.is_empty() {
            return None;
        }
        if let Some(idx) = self
            .models
            .iter()
            .position(|m| m.model_id == clean_id && self.is_source_enabled(&m.source))
        {
            self.models[idx].enabled = true;
            let key = self.models[idx].key.clone();
            self.active_model_key = Some(key.clone());
            return Some(key);
        }

        let source = self
            .accounts
            .iter()
            .filter(|a| a.enabled && a.provider == AuthProvider::ChatGpt)
            .min_by_key(|a| (!a.is_default, a.created_at))
            .map(|a| ModelSource::Account {
                account_id: a.id.clone(),
            })
            .or_else(|| {
                let pool = ModelSource::ProviderPool {
                    provider: AuthProvider::ChatGpt,
                };
                self.is_source_enabled(&pool).then_some(pool)
            })
            .or_else(|| {
                self.channels
                    .iter()
                    .find(|c| {
                        c.enabled
                            && (c.wire_api == WireApi::Responses
                                || c.base_url.to_ascii_lowercase().contains("openai")
                                || c.base_url.to_ascii_lowercase().contains("codex"))
                    })
                    .map(|c| ModelSource::Channel {
                        channel_id: c.id.clone(),
                    })
            })
            .or_else(|| self.active_model().map(|m| m.source.clone()))
            .or_else(|| {
                self.enabled_models()
                    .into_iter()
                    .next()
                    .map(|m| m.source.clone())
            })
            .or_else(|| {
                self.accounts
                    .iter()
                    .find(|a| a.enabled)
                    .map(|a| ModelSource::Account {
                        account_id: a.id.clone(),
                    })
            })
            .or_else(|| {
                self.channels
                    .iter()
                    .find(|c| c.enabled)
                    .map(|c| ModelSource::Channel {
                        channel_id: c.id.clone(),
                    })
            })?;

        let source_prefix = match &source {
            ModelSource::Account { account_id } => format!("acct:{account_id}"),
            ModelSource::Channel { channel_id } => format!("chan:{channel_id}"),
            ModelSource::ProviderPool { provider } => format!("pool:{provider:?}"),
        };
        let key = format!("codex-catalog::{source_prefix}::{clean_id}");
        if let Some(existing) = self.models.iter_mut().find(|m| m.key == key) {
            existing.enabled = true;
            self.active_model_key = Some(key.clone());
            return Some(key);
        }

        let clean_name = display_name.trim();
        self.models.push(ManagedModel::new(
            key.clone(),
            clean_id.to_string(),
            if clean_name.is_empty() {
                clean_id.to_string()
            } else {
                clean_name.to_string()
            },
            source,
            true,
            ModelOrigin::Imported,
        ));
        self.active_model_key = Some(key.clone());
        Some(key)
    }

    pub fn resolve_active_target(
        &self,
        creds: &CredentialStore,
        env_fallback_key: Option<&str>,
    ) -> Option<ResolvedModelTarget> {
        let active = self.active_model()?;
        self.resolve_target(&active.key, creds, env_fallback_key)
    }

    pub fn resolve_target(
        &self,
        key_or_model_id: &str,
        creds: &CredentialStore,
        env_fallback_key: Option<&str>,
    ) -> Option<ResolvedModelTarget> {
        let needle = key_or_model_id.trim();
        let model = self
            .models
            .iter()
            .find(|m| m.key == needle && m.enabled && self.is_source_enabled(&m.source))
            .or_else(|| {
                self.models.iter().find(|m| {
                    m.model_id == needle && m.enabled && self.is_source_enabled(&m.source)
                })
            })
            .or_else(|| self.models.iter().find(|m| m.key == needle))
            .or_else(|| self.models.iter().find(|m| m.model_id == needle))?;

        let account_tokens = creds.load_account_tokens().unwrap_or_default();
        let legacy_oauth = creds.load().unwrap_or_default();
        let channel_keys = creds.load_channel_keys().unwrap_or_default();
        let legacy_key = creds.load_api_key().ok().flatten();

        match &model.source {
            ModelSource::Channel { channel_id } => {
                let channel = self.channels.iter().find(|c| c.id == *channel_id)?;
                let bearer_token = channel_keys
                    .get(&channel.id)
                    .map(|k| k.api_key.clone())
                    .or_else(|| {
                        legacy_key
                            .as_ref()
                            .filter(|k| k.matches_api_base(&channel.base_url))
                            .map(|k| k.api_key.clone())
                    })
                    .or_else(|| {
                        // A fallback (env / baked) key belongs to the legacy
                        // single-endpoint setup that seeded this channel. Other
                        // channels must carry their own credential: presenting
                        // one provider's key to another host leaks it and
                        // produces misleading 401s instead of a missing-key
                        // state.
                        (channel.source == ChannelSource::Legacy)
                            .then_some(env_fallback_key)
                            .flatten()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    });
                Some(ResolvedModelTarget {
                    model_key: model.key.clone(),
                    model_id: model.model_id.clone(),
                    display_name: model.display_name.clone(),
                    base_url: channel.base_url.clone(),
                    wire_api: channel.wire_api,
                    bearer_token,
                    account_id_header: None,
                    active_account_id: None,
                    fallback_accounts: Vec::new(),
                    source_label: channel.name.clone(),
                })
            }
            ModelSource::Account { account_id } => {
                let account = self.accounts.iter().find(|a| a.id == *account_id)?;
                let cred = account_tokens.get(&account.id);
                let bearer_token = cred.map(|c| c.access_token.clone()).or_else(|| {
                    legacy_oauth
                        .get(&account.provider)
                        .map(|r| r.access_token.clone())
                });
                let account_id_header = cred
                    .and_then(|c| c.account_id.clone())
                    .or_else(|| account.account_id.clone());
                Some(ResolvedModelTarget {
                    model_key: model.key.clone(),
                    model_id: model.model_id.clone(),
                    display_name: model.display_name.clone(),
                    base_url: account.base_url.clone(),
                    wire_api: account.wire_api,
                    bearer_token,
                    account_id_header,
                    active_account_id: Some(account.id.clone()),
                    fallback_accounts: Vec::new(),
                    source_label: account.label.clone(),
                })
            }
            ModelSource::ProviderPool { provider } => {
                let mut candidates: Vec<&AccountProfile> = self
                    .accounts
                    .iter()
                    .filter(|a| a.provider == *provider && a.enabled)
                    .collect();
                if candidates.is_empty() {
                    candidates = self
                        .accounts
                        .iter()
                        .filter(|a| a.provider == *provider)
                        .collect();
                }
                candidates.sort_by_key(|a| (!a.is_default, a.created_at));
                let primary = candidates.first().copied()?;
                let mut resolved_candidates = Vec::new();
                for acct in &candidates {
                    let token = account_tokens
                        .get(&acct.id)
                        .map(|c| c.access_token.clone())
                        .or_else(|| {
                            legacy_oauth
                                .get(&acct.provider)
                                .map(|r| r.access_token.clone())
                        });
                    if let Some(tok) = token {
                        let acct_hdr = account_tokens
                            .get(&acct.id)
                            .and_then(|c| c.account_id.clone())
                            .or_else(|| acct.account_id.clone());
                        resolved_candidates.push(ResolvedAccountCandidate {
                            account_id: acct.id.clone(),
                            label: acct.label.clone(),
                            bearer_token: tok,
                            account_id_header: acct_hdr,
                        });
                    }
                }
                let first = resolved_candidates.first().cloned();
                let fallback_accounts = if resolved_candidates.len() > 1 {
                    resolved_candidates[1..].to_vec()
                } else {
                    Vec::new()
                };
                Some(ResolvedModelTarget {
                    model_key: model.key.clone(),
                    model_id: model.model_id.clone(),
                    display_name: model.display_name.clone(),
                    base_url: primary.base_url.clone(),
                    wire_api: primary.wire_api,
                    bearer_token: first.as_ref().map(|c| c.bearer_token.clone()),
                    account_id_header: first.as_ref().and_then(|c| c.account_id_header.clone()),
                    active_account_id: Some(primary.id.clone()),
                    fallback_accounts,
                    source_label: primary.label.clone(),
                })
            }
        }
    }

    pub fn has_any_credential(&self, creds: &CredentialStore, runtime_key: &str) -> bool {
        if !runtime_key.trim().is_empty() {
            return true;
        }
        let account_tokens = creds.load_account_tokens().unwrap_or_default();
        if self
            .accounts
            .iter()
            .any(|a| a.enabled && account_tokens.contains_key(&a.id))
        {
            return true;
        }
        let channel_keys = creds.load_channel_keys().unwrap_or_default();
        self.channels
            .iter()
            .any(|c| c.enabled && channel_keys.contains_key(&c.id))
    }

    pub fn resolve_endpoint_and_model(&self, key_or_model_id: &str) -> Option<(String, String)> {
        let needle = key_or_model_id.trim();
        let model = self
            .models
            .iter()
            .find(|m| m.key == needle && m.enabled && self.is_source_enabled(&m.source))
            .or_else(|| {
                self.models.iter().find(|m| {
                    m.model_id == needle && m.enabled && self.is_source_enabled(&m.source)
                })
            })
            .or_else(|| self.models.iter().find(|m| m.key == needle))
            .or_else(|| self.models.iter().find(|m| m.model_id == needle))?;

        match &model.source {
            ModelSource::Channel { channel_id } => {
                let channel = self.channels.iter().find(|c| c.id == *channel_id)?;
                Some((channel.base_url.clone(), model.model_id.clone()))
            }
            ModelSource::Account { account_id } => {
                let account = self.accounts.iter().find(|a| a.id == *account_id)?;
                Some((account.base_url.clone(), model.model_id.clone()))
            }
            ModelSource::ProviderPool { provider } => {
                let primary = self
                    .accounts
                    .iter()
                    .filter(|a| a.provider == *provider && a.enabled)
                    .min_by_key(|a| (!a.is_default, a.created_at))
                    .or_else(|| {
                        self.accounts
                            .iter()
                            .filter(|a| a.provider == *provider)
                            .min_by_key(|a| (!a.is_default, a.created_at))
                    })?;
                Some((primary.base_url.clone(), model.model_id.clone()))
            }
        }
    }

    pub fn enabled_counts(&self) -> (usize, usize, usize, usize, usize, usize) {
        let enabled_accounts = self.accounts.iter().filter(|a| a.enabled).count();
        let total_accounts = self.accounts.len();
        let enabled_channels = self.channels.iter().filter(|c| c.enabled).count();
        let total_channels = self.channels.len();
        let enabled_models = self.enabled_models().len();
        let total_models = self.models.len();
        (
            enabled_accounts,
            total_accounts,
            enabled_channels,
            total_channels,
            enabled_models,
            total_models,
        )
    }
}
