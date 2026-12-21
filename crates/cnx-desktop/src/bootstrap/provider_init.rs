use super::*;

pub(super) struct BootstrappedProviderState {
    pub(super) provider_registry_store: cnx_runtime::provider_registry::ProviderRegistryStore,
    pub(super) provider_registry: cnx_runtime::provider_registry::ProviderRegistry,
    pub(super) model_identifier: String,
    pub(super) api_base: String,
    pub(super) api_key: String,
    pub(super) need_codex_import_probe: bool,
}

pub(super) fn bootstrap_provider_state(
    preferences: &desktop_state::Preferences,
    runtime_key: Option<String>,
) -> BootstrappedProviderState {
    let baked_provider_base = cnx_runtime::AppIdentity::default_provider_base_url();
    let user_explicit_api_base = std::env::var("OPENAI_BASE_URL")
        .ok()
        .or_else(|| preferences.api_base.clone())
        .map(|s| cnx_runtime::provider_registry::normalize_base_url(&s))
        .filter(|s| !s.is_empty());
    let explicit_api_base = user_explicit_api_base.clone().or_else(|| {
        baked_provider_base
            .as_deref()
            .map(cnx_runtime::provider_registry::normalize_base_url)
            .filter(|s| !s.is_empty())
    });
    let initial_api_base = explicit_api_base
        .clone()
        .unwrap_or_else(|| "https://token.sensenova.cn/v1".into());
    let has_runtime_key = runtime_key.as_deref().is_some_and(|s| !s.trim().is_empty());
    let baked_provider_key = cnx_runtime::AppIdentity::default_provider_api_key();
    let user_has_env_api_key = has_runtime_key
        || std::env::var("SENSENOVA_API_KEY")
            .ok()
            .is_some_and(|s| !s.trim().is_empty())
        || std::env::var("OPENAI_API_KEY")
            .ok()
            .is_some_and(|s| !s.trim().is_empty());
    let credential_store = CredentialStore::new(CredentialStore::default_path());
    let oauth_token = preferences
        .auth_provider
        .filter(|provider| provider.supplies_model_credential())
        .and_then(|provider| {
            credential_store
                .load()
                .ok()
                .and_then(|records| records.get(&provider).cloned())
                .map(|record| record.access_token)
        });
    let stored_api_key = if preferences.auth_provider.is_none() {
        credential_store
            .load_api_key()
            .ok()
            .flatten()
            .filter(|record| record.matches_api_base(&initial_api_base))
            .map(|record| record.api_key)
    } else {
        None
    };
    let initial_api_key = runtime_key.unwrap_or_else(|| {
        let configured = preferences.startup_api_key(
            std::env::var("SENSENOVA_API_KEY")
                .or_else(|_| std::env::var("OPENAI_API_KEY"))
                .ok(),
        );
        if !configured.trim().is_empty() {
            configured
        } else if let Some(baked) = baked_provider_key
            .clone()
            .filter(|key| !key.trim().is_empty())
            .filter(|_| {
                baked_provider_base.as_deref().is_none_or(|base| {
                    cnx_runtime::provider_registry::normalize_base_url(base) == initial_api_base
                })
            })
        {
            baked
        } else if let Some(stored) = stored_api_key.filter(|key| !key.trim().is_empty()) {
            stored
        } else {
            oauth_token.unwrap_or_default()
        }
    });
    let mut model_identifier = preferences.model.clone();
    let default_model_from_prefs = cnx_app::DEFAULT_MODELS[0].1;
    if let Some(baked_model) =
        cnx_runtime::AppIdentity::default_provider_model().filter(|model| !model.trim().is_empty())
    {
        if model_identifier.trim().is_empty() || model_identifier == default_model_from_prefs {
            model_identifier = baked_model;
        }
    }
    let mut api_base = initial_api_base;
    let mut api_key = initial_api_key;
    let provider_registry_store = cnx_runtime::provider_registry::ProviderRegistryStore::for_root(
        desktop_state::state_root(),
    );
    let mut provider_registry = provider_registry_store.load().unwrap_or_default();
    if provider_registry.accounts.is_empty()
        && provider_registry.channels.is_empty()
        && provider_registry.models.is_empty()
    {
        // Only migrate genuine user legacy settings (`OPENAI_BASE_URL`, `preferences.api_base`,
        // user env keys, or legacy stored keys); never feed baked OEM gateway settings into
        // `migrate_from_legacy`, which would pollute the OEM gateway with `DEFAULT_MODELS`.
        provider_registry.migrate_from_legacy(
            user_explicit_api_base.as_deref(),
            &model_identifier,
            preferences.auth_provider,
            user_has_env_api_key,
            &credential_store,
            MODELS,
        );
        if !provider_registry.accounts.is_empty()
            || !provider_registry.channels.is_empty()
            || !provider_registry.models.is_empty()
        {
            let _ = provider_registry_store.save(&provider_registry);
        }
    } else {
        let channel_keys = credential_store.load_channel_keys().unwrap_or_default();
        let baked_is_sensenova = baked_provider_base.as_deref().is_some_and(|base| {
            cnx_runtime::provider_registry::normalize_base_url(base)
                == "https://token.sensenova.cn/v1"
        }) && baked_provider_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty());
        let has_legacy_sensenova_key = user_has_env_api_key
            || baked_is_sensenova
            || credential_store
                .load_api_key()
                .ok()
                .flatten()
                .is_some_and(|k| {
                    !k.api_key.trim().is_empty()
                        && k.matches_api_base("https://token.sensenova.cn/v1")
                });
        let pruned = provider_registry
            .prune_unconfigured_legacy_default_channel(&channel_keys, has_legacy_sensenova_key);
        let deduped = provider_registry.deduplicate_channels(&channel_keys);
        let pruned_superseded = provider_registry.prune_superseded_channel_auto_models();
        if pruned || deduped > 0 || pruned_superseded > 0 {
            let _ = provider_registry_store.save(&provider_registry);
        }
    }

    // The build-time baked gateway must be visible on every install, including
    // ones that already own a provider registry (upgrades, manual channels).
    let baked_seed = cnx_runtime::provider_registry::BakedProviderSeed {
        name: cnx_runtime::AppIdentity::default_provider_name().unwrap_or_default(),
        base_url: baked_provider_base.clone().unwrap_or_default(),
        wire_api: cnx_runtime::provider_registry::WireApi::from_codex_wire_api(Some(
            &cnx_runtime::AppIdentity::default_provider_wire_api(),
        )),
        model: cnx_runtime::AppIdentity::default_provider_model(),
        api_key: baked_provider_key.clone(),
    };
    if provider_registry.ensure_baked_provider_channel(&baked_seed, &credential_store) {
        let _ = provider_registry_store.save(&provider_registry);
    }
    if let Some(target) = provider_registry.resolve_active_target(
        &credential_store,
        (!api_key.trim().is_empty()).then_some(api_key.as_str()),
    ) {
        model_identifier = target.model_id;
        api_base = target.base_url;
        if let Some(token) = target.bearer_token.filter(|tok| !tok.trim().is_empty()) {
            api_key = token;
        }
    }
    let need_codex_import_probe = api_key.trim().is_empty()
        && provider_registry.accounts.is_empty()
        && !preferences.codex_import_prompt_dismissed;

    BootstrappedProviderState {
        provider_registry_store,
        provider_registry,
        model_identifier,
        api_base,
        api_key,
        need_codex_import_probe,
    }
}
