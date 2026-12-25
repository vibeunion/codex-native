use super::*;

pub(super) struct BootstrappedProviderState {
    pub(super) provider_registry_store: cnx_runtime::provider_registry::ProviderRegistryStore,
    pub(super) provider_registry: cnx_runtime::provider_registry::ProviderRegistry,
    pub(super) model_identifier: String,
    pub(super) api_base: String,
    pub(super) api_key: String,
    pub(super) legacy_fallback: Option<cnx_runtime::auth::StoredApiKey>,
    pub(super) need_codex_import_probe: bool,
}

pub(super) fn should_heal_model_to_baked_default(
    current_model: &str,
    default_pref_model: &str,
    baked_base_url: Option<&str>,
) -> bool {
    let trimmed = current_model.trim();
    if trimmed.is_empty() || trimmed == default_pref_model {
        return true;
    }
    let baked_is_sensenova =
        baked_base_url.is_some_and(|b| b.to_ascii_lowercase().contains("sensenova"));
    !baked_is_sensenova && trimmed.eq_ignore_ascii_case("sensenova-6.8-flash-lite")
}

pub(super) fn sanitize_foreign_sensenova_session_fields(
    session: &mut cnx_runtime::Session,
    has_sensenova_channel: bool,
    active_model_key: Option<&str>,
) -> bool {
    if has_sensenova_channel {
        return false;
    }
    let mut changed = false;
    if session
        .model
        .as_deref()
        .is_some_and(|m| m.trim().eq_ignore_ascii_case("sensenova-6.8-flash-lite"))
    {
        session.model = None;
        changed = true;
    }
    if session.model_provider.as_deref().is_some_and(|p| {
        let lower = p.trim().to_ascii_lowercase();
        lower == "sensenova-6.8-flash-lite" || lower.ends_with("::sensenova-6.8-flash-lite")
    }) {
        session.model_provider = active_model_key.map(str::to_string);
        changed = true;
    }
    changed
}

pub(super) fn bootstrap_provider_state(
    preferences: &desktop_state::Preferences,
    runtime_key: Option<String>,
) -> BootstrappedProviderState {
    let baked_provider_base = cnx_runtime::AppIdentity::default_provider_base_url()
        .as_deref()
        .map(cnx_runtime::provider_registry::normalize_base_url)
        .filter(|s| !s.is_empty());
    let user_explicit_api_base = std::env::var("OPENAI_BASE_URL")
        .ok()
        .or_else(|| preferences.api_base.clone())
        .map(|s| cnx_runtime::provider_registry::normalize_base_url(&s))
        .filter(|s| !s.is_empty());
    let sensenova_env_key = std::env::var("SENSENOVA_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let openai_env_key = std::env::var("OPENAI_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let env_key_is_sensenova = runtime_key.is_none() && sensenova_env_key.is_some();
    let configured_key = runtime_key
        .unwrap_or_else(|| preferences.startup_api_key(sensenova_env_key.or(openai_env_key)));
    let user_has_env_api_key = !configured_key.trim().is_empty();
    let env_default_base = if env_key_is_sensenova {
        "https://token.sensenova.cn/v1"
    } else {
        "https://api.openai.com/v1"
    };
    // A key without an explicit endpoint belongs to its matching vendor default,
    // never to a different OEM gateway.
    let initial_api_base = user_explicit_api_base
        .as_deref()
        .or(baked_provider_base
            .as_deref()
            .filter(|_| !user_has_env_api_key))
        .unwrap_or(env_default_base)
        .to_owned();
    let baked_provider_key =
        cnx_runtime::AppIdentity::default_provider_api_key().filter(|key| !key.trim().is_empty());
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
    let stored_api_key_record = credential_store
        .load_api_key()
        .ok()
        .flatten()
        .filter(|record| !record.api_key.trim().is_empty());
    let stored_api_key = if preferences.auth_provider.is_none() {
        stored_api_key_record
            .as_ref()
            .filter(|record| record.matches_api_base(&initial_api_base))
            .map(|record| record.api_key.clone())
    } else {
        None
    };
    let legacy_fallback = user_has_env_api_key
        .then_some(configured_key)
        .or_else(|| {
            baked_provider_key
                .as_ref()
                .filter(|_| baked_provider_base.as_ref() == Some(&initial_api_base))
                .cloned()
        })
        .map(|api_key| cnx_runtime::auth::StoredApiKey {
            api_key,
            api_base: Some(initial_api_base.clone()),
        });
    let initial_api_key = legacy_fallback
        .as_ref()
        .map(|key| key.api_key.clone())
        .or_else(|| stored_api_key.filter(|key| !key.trim().is_empty()))
        .or(oauth_token)
        .unwrap_or_default();
    let mut model_identifier = preferences.model.clone();
    let default_model_from_prefs = cnx_app::DEFAULT_MODELS[0].1;
    if let Some(baked_model) =
        cnx_runtime::AppIdentity::default_provider_model().filter(|model| !model.trim().is_empty())
    {
        if should_heal_model_to_baked_default(
            &model_identifier,
            default_model_from_prefs,
            baked_provider_base.as_deref(),
        ) {
            model_identifier = baked_model;
        }
    }
    let mut api_base = initial_api_base;
    let mut api_key = initial_api_key;
    let provider_registry_store = cnx_runtime::provider_registry::ProviderRegistryStore::for_root(
        desktop_state::state_root(),
    );
    let mut provider_registry = provider_registry_store.load().unwrap_or_default();
    let baked_seed = cnx_runtime::provider_registry::BakedProviderSeed {
        name: cnx_runtime::AppIdentity::default_provider_name().unwrap_or_default(),
        base_url: baked_provider_base.clone().unwrap_or_default(),
        wire_api: cnx_runtime::provider_registry::WireApi::from_codex_wire_api(Some(
            &cnx_runtime::AppIdentity::default_provider_wire_api(),
        )),
        model: cnx_runtime::AppIdentity::default_provider_model(),
        api_key: baked_provider_key.clone(),
    };

    if provider_registry.accounts.is_empty()
        && provider_registry.channels.is_empty()
        && provider_registry.models.is_empty()
    {
        let has_saved_legacy_oauth = credential_store
            .load()
            .ok()
            .is_some_and(|records| !records.is_empty());
        // On OEM builds with a baked gateway, do not let an ambient OS OPENAI_API_KEY
        // without OPENAI_BASE_URL hijack first-boot seeding into a generic static channel.
        let should_run_legacy_migration = user_explicit_api_base.is_some()
            || stored_api_key_record.is_some()
            || has_saved_legacy_oauth
            || (baked_provider_base.is_none() && user_has_env_api_key);
        if should_run_legacy_migration {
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
        }
    } else {
        let channel_keys = credential_store.load_channel_keys().unwrap_or_default();
        let baked_is_sensenova = baked_provider_base.as_deref()
            == Some("https://token.sensenova.cn/v1")
            && baked_provider_key.is_some();
        let has_legacy_sensenova_key = (env_key_is_sensenova
            && api_base == "https://token.sensenova.cn/v1")
            || baked_is_sensenova
            || stored_api_key_record
                .as_ref()
                .is_some_and(|k| k.matches_api_base("https://token.sensenova.cn/v1"));
        let pruned = provider_registry
            .prune_unconfigured_legacy_default_channel(&channel_keys, has_legacy_sensenova_key);
        let pruned_foreign_sn = provider_registry.prune_foreign_sensenova_models();
        let deduped = provider_registry.deduplicate_channels(&channel_keys);
        let pruned_superseded = provider_registry.prune_superseded_channel_auto_models();
        if pruned || pruned_foreign_sn > 0 || deduped > 0 || pruned_superseded > 0 {
            let _ = provider_registry_store.save(&provider_registry);
        }
    }

    // The build-time baked gateway must be visible on every install, including
    // ones that already own a provider registry (upgrades, manual channels).
    let mut post_baked_dirty = provider_registry.ensure_baked_provider_channel(
        &baked_seed,
        &credential_store,
        legacy_fallback.as_ref(),
    );
    if provider_registry.prune_foreign_sensenova_models() > 0 {
        post_baked_dirty = true;
    }
    if post_baked_dirty {
        let _ = provider_registry_store.save(&provider_registry);
    }
    if let Some(target) =
        provider_registry.resolve_active_target(&credential_store, legacy_fallback.as_ref())
    {
        model_identifier = target.model_id;
        api_base = target.base_url;
        api_key = target.bearer_token.unwrap_or_default();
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
        legacy_fallback,
        need_codex_import_probe,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[std::prelude::v1::test]
    fn heals_stale_sensenova_preference_and_session_on_non_sensenova_oem_gateway() {
        assert!(should_heal_model_to_baked_default(
            "sensenova-6.8-flash-lite",
            "gpt-5.4",
            Some("https://api.deepseek.com/v1"),
        ));
        assert!(!should_heal_model_to_baked_default(
            "deepseek-v4.1-flash",
            "gpt-5.4",
            Some("https://api.deepseek.com/v1"),
        ));
        assert!(!should_heal_model_to_baked_default(
            "sensenova-6.8-flash-lite",
            "gpt-5.4",
            Some("https://token.sensenova.cn/v1"),
        ));

        let mut sess = cnx_runtime::Session::new("s-1", "Test");
        sess.model = Some("sensenova-6.8-flash-lite".into());
        sess.model_provider = Some("chan:ch-oem::sensenova-6.8-flash-lite".into());
        assert!(sanitize_foreign_sensenova_session_fields(
            &mut sess,
            false,
            Some("chan:ch-oem::deepseek-v4.1-flash"),
        ));
        assert_eq!(sess.model, None);
        assert_eq!(
            sess.model_provider.as_deref(),
            Some("chan:ch-oem::deepseek-v4.1-flash")
        );
    }
}
