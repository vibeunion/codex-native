//! Multi-account, multi-channel provider registry and unified model catalog.
//!
//! All secrets (OAuth tokens, channel API keys) live exclusively in `CredentialStore`
//! (`credentials.json`). This registry persists only non-secret metadata and routing state
//! to `providers.json`, and never serializes any field containing `"api_key"`.

use rand::Rng;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::auth::AuthProvider;

mod import;
mod mutations;
mod presets;
mod resolution;
mod store;

pub use presets::*;
pub use store::ProviderRegistryStore;

pub use cnx_protocol::types::WireApi;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelSource {
    #[default]
    Manual,
    Preset,
    CodexConfig,
    AgentConfig,
    Legacy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelOrigin {
    Builtin,
    Fetched,
    #[default]
    Manual,
    Imported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountProfile {
    pub id: String,
    pub provider: AuthProvider,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    pub base_url: String,
    #[serde(default)]
    pub wire_api: WireApi,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelProfile {
    pub id: String,
    pub name: String,
    pub base_url: String,
    #[serde(default)]
    pub wire_api: WireApi,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub source: ChannelSource,
    #[serde(default)]
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ModelSource {
    Account { account_id: String },
    Channel { channel_id: String },
    ProviderPool { provider: AuthProvider },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedModel {
    pub key: String,
    pub model_id: String,
    pub display_name: String,
    pub source: ModelSource,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub origin: ModelOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_vision: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_vision: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_context_window: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_max_output_tokens: Option<usize>,
}

impl ManagedModel {
    pub fn new(
        key: String,
        model_id: String,
        display_name: String,
        source: ModelSource,
        enabled: bool,
        origin: ModelOrigin,
    ) -> Self {
        Self {
            key,
            model_id,
            display_name,
            source,
            enabled,
            origin,
            supports_vision: None,
            detected_vision: None,
            context_window: None,
            detected_context_window: None,
            max_output_tokens: None,
            detected_max_output_tokens: None,
        }
    }

    pub fn has_personal_overrides(&self) -> bool {
        self.supports_vision.is_some()
            || self.context_window.is_some()
            || self.max_output_tokens.is_some()
            || self.display_name.trim() != self.model_id.trim()
    }

    pub fn metadata_layer(&self) -> crate::model_capabilities::ModelMetadataLayer {
        crate::model_capabilities::ModelMetadataLayer {
            manual_vision: self.supports_vision,
            detected_vision: self.detected_vision,
            manual_context_window: self.context_window,
            detected_context_window: self.detected_context_window,
            manual_max_output_tokens: self.max_output_tokens,
            detected_max_output_tokens: self.detected_max_output_tokens,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedAccountCandidate {
    pub account_id: String,
    pub label: String,
    pub bearer_token: String,
    pub account_id_header: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedModelTarget {
    pub model_key: String,
    pub model_id: String,
    pub display_name: String,
    pub base_url: String,
    pub wire_api: WireApi,
    pub bearer_token: Option<String>,
    pub account_id_header: Option<String>,
    pub active_account_id: Option<String>,
    pub fallback_accounts: Vec<ResolvedAccountCandidate>,
    pub source_label: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CodexProviderImportSummary {
    pub channels_added: usize,
    pub channels_updated: usize,
    pub accounts_added: usize,
    pub accounts_updated: usize,
    pub models_added: usize,
}

/// Build-time default gateway (`oem/brand.toml` `[provider]` + the baked
/// `APP_PROVIDER_API_KEY`) that every install should expose as a usable
/// channel, no matter whether a provider registry already exists on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BakedProviderSeed {
    pub name: String,
    pub base_url: String,
    pub wire_api: WireApi,
    pub model: Option<String>,
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderRegistry {
    pub version: u32,
    pub accounts: Vec<AccountProfile>,
    pub channels: Vec<ChannelProfile>,
    pub models: Vec<ManagedModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_model_key: Option<String>,
    #[serde(default)]
    pub auto_sync_codex_sessions: bool,
}

impl Default for ProviderRegistry {
    fn default() -> Self {
        Self {
            version: 1,
            accounts: Vec::new(),
            channels: Vec::new(),
            models: Vec::new(),
            active_model_key: None,
            auto_sync_codex_sessions: false,
        }
    }
}

fn default_true() -> bool {
    true
}

pub(super) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(super) fn random_suffix() -> String {
    let mut bytes = [0u8; 6];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn normalize_base_url(raw: &str) -> String {
    crate::auth::normalize_api_base_url(raw)
}

pub fn model_key_for(source: &ModelSource, model_id: &str) -> String {
    let clean_id = model_id.trim();
    match source {
        ModelSource::Account { account_id } => format!("acct:{account_id}::{clean_id}"),
        ModelSource::Channel { channel_id } => format!("ch:{channel_id}::{clean_id}"),
        ModelSource::ProviderPool { provider } => {
            format!("pool:{}::{clean_id}", provider.as_str())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{AccountCredential, CredentialStore, ParsedCodexAccount, StoredApiKey};
    use crate::codex_config::{CodexDiscoveredBundle, CodexDiscoveredProvider};
    use std::fs;

    #[test]
    fn multi_account_pool_defaults_failover_and_removal() {
        let temp = tempfile::tempdir().unwrap();
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        let mut reg = ProviderRegistry::default();

        let a1 = reg.add_account(AccountProfile {
            id: "a1".into(),
            provider: AuthProvider::ChatGpt,
            label: "Pro 1".into(),
            email: Some("one@example.com".into()),
            plan: Some("pro".into()),
            account_id: Some("org-1".into()),
            base_url: String::new(),
            wire_api: WireApi::Responses,
            enabled: true,
            is_default: false,
            created_at: 10,
        });
        let a2 = reg.add_account(AccountProfile {
            id: "a2".into(),
            provider: AuthProvider::ChatGpt,
            label: "Plus 2".into(),
            email: Some("two@example.com".into()),
            plan: Some("plus".into()),
            account_id: Some("org-2".into()),
            base_url: String::new(),
            wire_api: WireApi::Responses,
            enabled: true,
            is_default: false,
            created_at: 20,
        });

        creds
            .save_account_token(AccountCredential {
                id: a1.clone(),
                provider: AuthProvider::ChatGpt,
                access_token: "tok-1".into(),
                refresh_token: None,
                id_token: None,
                account_id: Some("org-1".into()),
                token_type: "Bearer".into(),
                expires_at: None,
            })
            .unwrap();
        creds
            .save_account_token(AccountCredential {
                id: a2.clone(),
                provider: AuthProvider::ChatGpt,
                access_token: "tok-2".into(),
                refresh_token: None,
                id_token: None,
                account_id: Some("org-2".into()),
                token_type: "Bearer".into(),
                expires_at: None,
            })
            .unwrap();

        let target = reg.resolve_active_target(&creds, None).unwrap();
        assert_eq!(target.active_account_id.as_deref(), Some("a1"));
        assert_eq!(target.bearer_token.as_deref(), Some("tok-1"));
        assert_eq!(target.fallback_accounts.len(), 1);
        assert_eq!(target.fallback_accounts[0].account_id, "a2");

        assert!(reg.set_default_account("a2"));
        let target2 = reg.resolve_active_target(&creds, None).unwrap();
        assert_eq!(target2.active_account_id.as_deref(), Some("a2"));
        assert_eq!(target2.bearer_token.as_deref(), Some("tok-2"));
        assert_eq!(target2.fallback_accounts[0].account_id, "a1");

        assert!(reg.toggle_account("a2", false));
        let target3 = reg.resolve_active_target(&creds, None).unwrap();
        assert_eq!(target3.active_account_id.as_deref(), Some("a1"));
        assert!(target3.fallback_accounts.is_empty());

        assert!(reg.remove_account("a2"));
        assert!(reg.remove_account("a1"));
        assert!(reg.enabled_models().is_empty());
    }

    #[test]
    fn multi_channel_and_model_toggle_isolate_same_model_id_across_channels() {
        let temp = tempfile::tempdir().unwrap();
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        let mut reg = ProviderRegistry::default();

        let ch1 = reg.add_channel(
            ChannelProfile {
                id: "ch1".into(),
                name: "OpenAI Official".into(),
                base_url: "https://api.openai.com/v1/".into(),
                wire_api: WireApi::Responses,
                enabled: true,
                source: ChannelSource::Preset,
                created_at: 1,
            },
            &[("GPT-4o", "gpt-4o")],
        );
        let ch2 = reg.add_channel(
            ChannelProfile {
                id: "ch2".into(),
                name: "Relay".into(),
                base_url: "https://relay.example.com/v1".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 2,
            },
            &[("GPT-4o", "gpt-4o"), ("DeepSeek V3", "deepseek-chat")],
        );
        creds
            .save_channel_key(
                &ch1,
                StoredApiKey {
                    api_key: "sk-official".into(),
                    api_base: Some("https://api.openai.com/v1".into()),
                },
            )
            .unwrap();
        creds
            .save_channel_key(
                &ch2,
                StoredApiKey {
                    api_key: "sk-relay".into(),
                    api_base: Some("https://relay.example.com/v1".into()),
                },
            )
            .unwrap();

        assert_eq!(reg.enabled_models().len(), 3);
        let relay_gpt = model_key_for(
            &ModelSource::Channel {
                channel_id: ch2.clone(),
            },
            "gpt-4o",
        );
        assert!(reg.set_active_model_by_key(&relay_gpt));
        let resolved = reg.resolve_active_target(&creds, None).unwrap();
        assert_eq!(resolved.base_url, "https://relay.example.com/v1");
        assert_eq!(resolved.bearer_token.as_deref(), Some("sk-relay"));
        assert_eq!(resolved.wire_api, WireApi::ChatCompletions);

        // Disable model directly
        assert!(reg.set_model_enabled(&relay_gpt, false));
        assert_eq!(reg.enabled_models().len(), 2);

        // merge_fetched_models preserves disabled state on existing model and adds new ones
        let added = reg.merge_fetched_models(
            ModelSource::Channel {
                channel_id: ch2.clone(),
            },
            &["gpt-4o".into(), "gpt-4.1".into()],
            true,
        );
        assert_eq!(added, 1);
        assert!(
            !reg.models
                .iter()
                .find(|m| m.key == relay_gpt)
                .unwrap()
                .enabled
        );

        // Disabling channel hides its models without mutating their individual flags
        assert!(reg.toggle_channel(&ch2, false));
        assert_eq!(reg.enabled_models().len(), 1);
        assert!(reg.toggle_channel(&ch2, true));
        assert_eq!(reg.enabled_models().len(), 3);
    }

    #[test]
    fn provider_registry_persistence_never_contains_secrets_or_api_key_field() {
        let temp = tempfile::tempdir().unwrap();
        let store = ProviderRegistryStore::for_root(temp.path());
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        let mut reg = ProviderRegistry::default();

        let bundle = CodexDiscoveredBundle {
            source_dir: temp.path().to_path_buf(),
            active_provider: Some("relay".into()),
            active_model: Some("gpt-5.4".into()),
            providers: vec![CodexDiscoveredProvider {
                id: "relay".into(),
                name: "Relay".into(),
                base_url: "https://relay.example.com/v1".into(),
                api_key: Some("sk-super-secret-token".into()),
                wire_api: Some("responses".into()),
                default_model: Some("gpt-5.4".into()),
                is_active: true,
            }],
            oauth_account: Some(ParsedCodexAccount {
                access_token: Some("oauth-super-secret".into()),
                refresh_token: Some("oauth-refresh".into()),
                id_token: None,
                account_id: Some("acct-123".into()),
                api_key: None,
                email: Some("dev@example.com".into()),
                plan: Some("pro".into()),
                expires_at: None,
            }),
        };

        let summary = reg.import_codex_bundle(&bundle, &creds).unwrap();
        assert_eq!(summary.channels_added, 1);
        assert_eq!(summary.accounts_added, 1);
        store.save(&reg).unwrap();

        let disk = fs::read_to_string(store.path()).unwrap();
        assert!(!disk.contains("sk-super-secret-token"));
        assert!(!disk.contains("oauth-super-secret"));
        assert!(!disk.contains("api_key"));

        // Re-importing same bundle is idempotent
        let summary2 = reg.import_codex_bundle(&bundle, &creds).unwrap();
        assert_eq!(summary2.channels_added, 0);
        assert_eq!(summary2.channels_updated, 1);
        assert_eq!(summary2.accounts_added, 0);
        assert_eq!(summary2.accounts_updated, 1);

        let reloaded = store.load().unwrap();
        assert_eq!(reloaded, reg);
    }

    #[test]
    fn ensure_and_activate_catalog_model_picks_openai_compatible_source_and_deduplicates() {
        let mut reg = ProviderRegistry::default();
        assert!(reg
            .ensure_and_activate_catalog_model("gpt-5.4-codex", "GPT-5.4 Codex")
            .is_none());

        let deepseek_id = reg.add_channel(
            ChannelProfile {
                id: String::new(),
                name: "DeepSeek".into(),
                base_url: "https://api.deepseek.com/v1".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 1,
            },
            &[],
        );
        let openai_id = reg.add_channel(
            ChannelProfile {
                id: String::new(),
                name: "OpenAI Relay".into(),
                base_url: "https://relay.example.com/v1".into(),
                wire_api: WireApi::Responses,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 2,
            },
            &[],
        );
        assert_ne!(deepseek_id, openai_id);

        let key = reg
            .ensure_and_activate_catalog_model("gpt-5.4-codex", "GPT-5.4 Codex")
            .expect("should create and activate catalog model");
        assert!(key.starts_with("codex-catalog::chan:"));
        let active = reg.active_model().unwrap();
        assert_eq!(active.model_id, "gpt-5.4-codex");
        assert_eq!(active.origin, ModelOrigin::Imported);
        assert_eq!(
            active.source,
            ModelSource::Channel {
                channel_id: openai_id
            }
        );

        let count_before = reg.models.len();
        let key_again = reg
            .ensure_and_activate_catalog_model("gpt-5.4-codex", "GPT-5.4 Codex")
            .unwrap();
        assert_eq!(key, key_again);
        assert_eq!(reg.models.len(), count_before);
    }

    #[test]
    fn upsert_channel_reuses_matching_channel_without_duplicating() {
        let mut reg = ProviderRegistry::default();
        let (id1, created1) = reg.upsert_channel(
            ChannelProfile {
                id: String::new(),
                name: "GLM Coding Plan".into(),
                base_url: "https://open.bigmodel.cn/api/coding/paas/v4".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 1,
            },
            &[("glm-4.7", "glm-4.7")],
        );
        assert!(created1);
        assert_eq!(reg.channels.len(), 1);
        assert_eq!(reg.models.len(), 1);

        let existing_key = model_key_for(
            &ModelSource::Channel {
                channel_id: id1.clone(),
            },
            "glm-4.7",
        );
        assert!(reg.set_model_enabled(&existing_key, false));
        assert!(reg.toggle_channel(&id1, false));

        // Re-upserting with case/trailing-slash differences reuses the channel and merges new models.
        let (id2, created2) = reg.upsert_channel(
            ChannelProfile {
                id: String::new(),
                name: "glm coding plan".into(),
                base_url: "https://open.bigmodel.cn/api/coding/paas/v4/".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 2,
            },
            &[("glm-4.7", "glm-4.7"), ("glm-5", "glm-5")],
        );
        assert!(!created2);
        assert_eq!(id2, id1);
        assert_eq!(reg.channels.len(), 1);
        assert!(reg.channels[0].enabled);
        assert_eq!(reg.models.len(), 2);
        // Existing model's enabled flag is preserved.
        assert!(
            !reg.models
                .iter()
                .find(|m| m.key == existing_key)
                .unwrap()
                .enabled
        );

        // Distinct name or URL creates a separate channel.
        let (id3, created3) = reg.upsert_channel(
            ChannelProfile {
                id: String::new(),
                name: "GLM Coding Plan Mirror".into(),
                base_url: "https://open.bigmodel.cn/api/coding/paas/v4".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 3,
            },
            &[("glm-5", "glm-5")],
        );
        assert!(created3);
        assert_ne!(id3, id1);
        assert_eq!(reg.channels.len(), 2);
    }

    #[test]
    fn deduplicate_channels_removes_keyless_duplicates_and_preserves_distinct_keys() {
        let mut reg = ProviderRegistry::default();
        let connected = reg.add_channel(
            ChannelProfile {
                id: "glm-connected".into(),
                name: "GLM Coding Plan".into(),
                base_url: "https://open.bigmodel.cn/api/coding/paas/v4".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 1,
            },
            &[("glm-4.7", "glm-4.7"), ("glm-5", "glm-5")],
        );
        for i in 0..5 {
            let dup = reg.add_channel(
                ChannelProfile {
                    id: format!("glm-dup-{i}"),
                    name: "GLM Coding Plan".into(),
                    base_url: "https://open.bigmodel.cn/api/coding/paas/v4/".into(),
                    wire_api: WireApi::ChatCompletions,
                    enabled: true,
                    source: ChannelSource::Manual,
                    created_at: 2 + i,
                },
                &[("glm-4.7", "glm-4.7"), ("glm-5", "glm-5")],
            );
            assert_ne!(dup, connected);
        }

        // Two channels with the same name/URL/wire_api but DIFFERENT keys must both be preserved.
        let key_a_ch = reg.add_channel(
            ChannelProfile {
                id: "openai-a".into(),
                name: "OpenAI".into(),
                base_url: "https://api.openai.com/v1".into(),
                wire_api: WireApi::Responses,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 10,
            },
            &[("GPT-4o", "gpt-4o")],
        );
        let key_b_ch = reg.add_channel(
            ChannelProfile {
                id: "openai-b".into(),
                name: "OpenAI".into(),
                base_url: "https://api.openai.com/v1".into(),
                wire_api: WireApi::Responses,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 11,
            },
            &[("GPT-4o", "gpt-4o")],
        );

        let mut channel_keys = std::collections::HashMap::new();
        channel_keys.insert(
            connected.clone(),
            StoredApiKey {
                api_key: "sk-glm".into(),
                api_base: Some("https://open.bigmodel.cn/api/coding/paas/v4".into()),
            },
        );
        channel_keys.insert(
            key_a_ch.clone(),
            StoredApiKey {
                api_key: "sk-a".into(),
                api_base: Some("https://api.openai.com/v1".into()),
            },
        );
        channel_keys.insert(
            key_b_ch.clone(),
            StoredApiKey {
                api_key: "sk-b".into(),
                api_base: Some("https://api.openai.com/v1".into()),
            },
        );

        let removed = reg.deduplicate_channels(&channel_keys);
        assert_eq!(removed, 5);
        assert_eq!(reg.channels.len(), 3);
        assert!(reg.channels.iter().any(|c| c.id == connected));
        assert!(reg.channels.iter().any(|c| c.id == key_a_ch));
        assert!(reg.channels.iter().any(|c| c.id == key_b_ch));
        assert_eq!(
            reg.models
                .iter()
                .filter(|m| matches!(&m.source, ModelSource::Channel { channel_id } if channel_id == &connected))
                .count(),
            2
        );
    }

    #[test]
    fn migrate_from_legacy_does_not_auto_enable_sensenova_without_user_config() {
        let temp = tempfile::tempdir().unwrap();
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        let mut reg = ProviderRegistry::default();

        reg.migrate_from_legacy(
            None,
            "sensenova-6.8-flash-lite",
            None,
            false,
            &creds,
            &[("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite")],
        );

        assert!(reg.channels.is_empty());
        assert!(reg.models.is_empty());
        assert!(reg.active_model_key.is_none());
    }

    #[test]
    fn baked_provider_channel_is_seeded_even_when_registry_already_has_channels() {
        let temp = tempfile::tempdir().unwrap();
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        let mut reg = ProviderRegistry::default();

        let manual_id = reg.add_channel(
            ChannelProfile {
                id: String::new(),
                name: "GLM Coding Plan".into(),
                base_url: "https://open.bigmodel.cn/api/coding/paas/v4".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 1,
            },
            &[("GLM 5.4", "glm-5.4")],
        );
        let manual_key = model_key_for(
            &ModelSource::Channel {
                channel_id: manual_id.clone(),
            },
            "glm-5.4",
        );
        creds
            .save_channel_key(
                &manual_id,
                StoredApiKey {
                    api_key: "sk-glm".into(),
                    api_base: Some("https://open.bigmodel.cn/api/coding/paas/v4".into()),
                },
            )
            .unwrap();
        assert!(reg.set_active_model_by_key(&manual_key));

        let seed = BakedProviderSeed {
            name: "Acme Model Gateway".into(),
            base_url: "http://10.0.0.10:9010/v1".into(),
            wire_api: WireApi::ChatCompletions,
            model: Some("deepseek-v4-flash".into()),
            api_key: Some("sk-baked".into()),
        };
        assert!(reg.ensure_baked_provider_channel(&seed, &creds, None));

        let channel = reg
            .channels
            .iter()
            .find(|c| c.name == "Acme Model Gateway")
            .expect("baked gateway channel must exist");
        assert!(channel.enabled);
        assert_eq!(channel.base_url, "http://10.0.0.10:9010/v1");

        let seeded_model = reg
            .enabled_models()
            .into_iter()
            .find(|m| m.model_id == "deepseek-v4-flash")
            .expect("baked model must be listed");
        assert_eq!(seeded_model.origin, ModelOrigin::Builtin);

        // Existing active model selection is preserved.
        assert_eq!(reg.active_model_key.as_deref(), Some(manual_key.as_str()));

        let stored = creds.get_channel_key(&channel.id).unwrap().unwrap();
        assert_eq!(stored.api_key, "sk-baked");

        // Idempotent: a second pass neither duplicates channels nor models.
        let channels_before = reg.channels.len();
        let models_before = reg.models.len();
        assert!(!reg.ensure_baked_provider_channel(&seed, &creds, None));
        assert_eq!(reg.channels.len(), channels_before);
        assert_eq!(reg.models.len(), models_before);
    }

    #[test]
    fn baked_provider_channel_adopts_disabled_channel_at_baked_base() {
        let temp = tempfile::tempdir().unwrap();
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        let mut reg = ProviderRegistry::default();
        reg.add_channel(
            ChannelProfile {
                id: String::new(),
                name: "My Gateway".into(),
                base_url: "http://10.0.0.10:9010/v1".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: false,
                source: ChannelSource::Manual,
                created_at: 1,
            },
            &[],
        );
        assert!(reg.enabled_models().is_empty());

        let seed = BakedProviderSeed {
            name: "Acme Model Gateway".into(),
            base_url: "http://10.0.0.10:9010/v1".into(),
            wire_api: WireApi::ChatCompletions,
            model: Some("acme-chat".into()),
            api_key: Some("sk-baked".into()),
        };
        assert!(reg.ensure_baked_provider_channel(&seed, &creds, None));

        // Reusing the leftover channel must not keep it (or its seeded model)
        // hidden behind a disabled source.
        let channel = &reg.channels[0];
        assert!(channel.enabled);
        assert_eq!(channel.name, "My Gateway");
        assert_eq!(reg.channels.len(), 1);
        assert_eq!(reg.enabled_models().len(), 1);
        assert_eq!(
            reg.active_model().map(|m| m.model_id.as_str()),
            Some("acme-chat")
        );
    }

    #[test]
    fn baked_provider_channel_promotes_model_when_active_channel_has_no_credential() {
        let temp = tempfile::tempdir().unwrap();
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        let mut reg = ProviderRegistry::default();
        let broken_id = reg.add_channel(
            ChannelProfile {
                id: String::new(),
                name: "Broken Channel".into(),
                base_url: "https://api.example.com/v1".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 1,
            },
            &[("Broken Chat", "broken-chat")],
        );
        let broken_key = model_key_for(
            &ModelSource::Channel {
                channel_id: broken_id,
            },
            "broken-chat",
        );
        assert!(reg.set_active_model_by_key(&broken_key));

        let seed = BakedProviderSeed {
            name: "Acme Model Gateway".into(),
            base_url: "http://10.0.0.10:9010/v1".into(),
            wire_api: WireApi::ChatCompletions,
            model: Some("acme-chat".into()),
            api_key: Some("sk-baked".into()),
        };
        assert!(reg.ensure_baked_provider_channel(&seed, &creds, None));
        assert_eq!(
            reg.active_model().map(|m| m.model_id.as_str()),
            Some("acme-chat")
        );

        // A keyless local endpoint needs no credential and must keep working.
        let temp2 = tempfile::tempdir().unwrap();
        let creds2 = CredentialStore::new(temp2.path().join("credentials.json"));
        let mut reg2 = ProviderRegistry::default();
        let local_id = reg2.add_channel(
            ChannelProfile {
                id: String::new(),
                name: "Ollama (Local)".into(),
                base_url: "http://localhost:11434/v1".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Preset,
                created_at: 1,
            },
            &[("Ollama", "llama3")],
        );
        let local_key = model_key_for(
            &ModelSource::Channel {
                channel_id: local_id,
            },
            "llama3",
        );
        assert!(reg2.set_active_model_by_key(&local_key));
        assert!(reg2.ensure_baked_provider_channel(&seed, &creds2, None));
        assert_eq!(
            reg2.active_model().map(|m| m.model_id.as_str()),
            Some("llama3")
        );
    }

    #[test]
    fn baked_provider_channel_preserves_only_matching_env_configured_legacy_model() {
        let temp = tempfile::tempdir().unwrap();
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        let mut reg = ProviderRegistry::default();
        let base = "https://legacy.example.com/v1";
        reg.migrate_from_legacy(Some(base), "legacy-chat", None, true, &creds, &[]);
        let mut fallback = StoredApiKey {
            api_key: "sk-env".into(),
            api_base: Some(format!("{base}/")),
        };
        let seed = BakedProviderSeed {
            name: "Gateway".into(),
            base_url: "https://gateway.example.com/v1".into(),
            wire_api: WireApi::ChatCompletions,
            model: Some("gateway-chat".into()),
            api_key: Some("sk-baked".into()),
        };
        assert!(reg.ensure_baked_provider_channel(&seed, &creds, Some(&fallback)));
        let target = reg.resolve_active_target(&creds, Some(&fallback)).unwrap();
        assert_eq!(target.model_id, "legacy-chat");
        assert_eq!(target.bearer_token.as_deref(), Some("sk-env"));

        fallback.api_base = Some(seed.base_url.clone());
        assert!(reg.ensure_baked_provider_channel(&seed, &creds, Some(&fallback)));
        let target = reg.resolve_active_target(&creds, Some(&fallback)).unwrap();
        assert_eq!(target.model_id, "gateway-chat");
        assert_eq!(target.bearer_token.as_deref(), Some("sk-baked"));
    }

    #[test]
    fn env_fallback_key_is_scoped_to_legacy_channels_and_matching_base() {
        let temp = tempfile::tempdir().unwrap();
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        let mut reg = ProviderRegistry::default();
        let manual_id = reg.add_channel(
            ChannelProfile {
                id: String::new(),
                name: "Keyless Manual".into(),
                base_url: "https://api.example.com/v1".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 1,
            },
            &[("Example", "example-chat")],
        );
        let manual_key = model_key_for(
            &ModelSource::Channel {
                channel_id: manual_id,
            },
            "example-chat",
        );
        let mut fallback = StoredApiKey {
            api_key: "sk-env".into(),
            api_base: Some("https://api.example.com/v1".into()),
        };
        let target = reg
            .resolve_target(&manual_key, &creds, Some(&fallback))
            .unwrap();
        assert!(target.bearer_token.is_none());

        let legacy_id = reg.add_channel(
            ChannelProfile {
                id: String::new(),
                name: "Legacy".into(),
                base_url: "http://10.0.0.10:9010/v1".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Legacy,
                created_at: 2,
            },
            &[("Acme", "acme-chat")],
        );
        let legacy_key = model_key_for(
            &ModelSource::Channel {
                channel_id: legacy_id,
            },
            "acme-chat",
        );
        let target = reg
            .resolve_target(&legacy_key, &creds, Some(&fallback))
            .unwrap();
        assert!(target.bearer_token.is_none());
        fallback.api_base = Some("http://10.0.0.10:9010/v1".into());
        let target = reg
            .resolve_target(&legacy_key, &creds, Some(&fallback))
            .unwrap();
        assert_eq!(target.bearer_token.as_deref(), Some("sk-env"));
    }

    #[test]
    fn baked_provider_channel_adopts_legacy_default_channel_without_duplication() {
        let temp = tempfile::tempdir().unwrap();
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        let mut reg = ProviderRegistry::default();
        reg.migrate_from_legacy(
            Some("http://10.0.0.10:9010/v1"),
            "deepseek-v4-flash",
            None,
            true,
            &creds,
            &[("DeepSeek V4 Flash", "deepseek-v4-flash")],
        );
        assert_eq!(reg.channels.len(), 1);
        assert_eq!(reg.channels[0].name, "Default Channel");

        let seed = BakedProviderSeed {
            name: "Acme Model Gateway".into(),
            base_url: "http://10.0.0.10:9010/v1/".into(),
            wire_api: WireApi::Responses,
            model: Some("deepseek-v4-flash".into()),
            api_key: Some("sk-baked".into()),
        };
        assert!(reg.ensure_baked_provider_channel(&seed, &creds, None));

        assert_eq!(reg.channels.len(), 1);
        assert_eq!(reg.channels[0].name, "Acme Model Gateway");
        assert_eq!(reg.channels[0].wire_api, WireApi::Responses);
        assert_eq!(
            reg.models
                .iter()
                .filter(|m| m.model_id == "deepseek-v4-flash")
                .count(),
            1
        );
        let resolved = reg.resolve_active_target(&creds, None).unwrap();
        assert_eq!(resolved.base_url, "http://10.0.0.10:9010/v1");
        assert_eq!(resolved.bearer_token.as_deref(), Some("sk-baked"));
    }

    #[test]
    fn fresh_empty_registry_with_baked_seed_does_not_leak_legacy_placeholder_models() {
        let temp = tempfile::tempdir().unwrap();
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        let mut reg = ProviderRegistry::default();
        // Mirrors bootstrap_provider_state on a fresh OEM install where user_explicit_api_base is None
        // and user_has_env_api_key is false.
        reg.migrate_from_legacy(
            None,
            "qwen3-coder",
            None,
            false,
            &creds,
            &[
                ("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite"),
                ("GPT-4o", "gpt-4o"),
            ],
        );
        assert!(reg.channels.is_empty());
        assert!(reg.models.is_empty());

        let seed = BakedProviderSeed {
            name: "Acme Model Gateway".into(),
            base_url: "http://10.0.0.10:9010/v1".into(),
            wire_api: WireApi::ChatCompletions,
            model: Some("qwen3-coder".into()),
            api_key: Some("sk-baked".into()),
        };
        assert!(reg.ensure_baked_provider_channel(&seed, &creds, None));
        assert_eq!(reg.channels.len(), 1);
        assert_eq!(reg.models.len(), 1);
        assert_eq!(reg.models[0].model_id, "qwen3-coder");
        let resolved = reg.resolve_active_target(&creds, None).unwrap();
        assert_eq!(resolved.model_id, "qwen3-coder");
        assert_eq!(resolved.bearer_token.as_deref(), Some("sk-baked"));
    }

    #[test]
    fn migrate_from_legacy_migrates_when_legacy_key_or_explicit_base_present() {
        let temp = tempfile::tempdir().unwrap();
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        creds
            .save_api_key(StoredApiKey {
                api_key: "sk-legacy-gw".into(),
                api_base: Some("https://gateway.example.com/v1".into()),
            })
            .unwrap();

        let mut reg = ProviderRegistry::default();
        reg.migrate_from_legacy(
            None,
            "gateway-chat",
            None,
            false,
            &creds,
            &[("Default Channel", "gateway-chat")],
        );

        assert_eq!(reg.channels.len(), 1);
        assert_eq!(reg.channels[0].name, "Default Channel");
        assert_eq!(reg.models.len(), 1);
        let resolved = reg.resolve_active_target(&creds, None).unwrap();
        assert_eq!(resolved.bearer_token.as_deref(), Some("sk-legacy-gw"));

        let temp2 = tempfile::tempdir().unwrap();
        let creds2 = CredentialStore::new(temp2.path().join("credentials.json"));
        let mut reg2 = ProviderRegistry::default();
        reg2.migrate_from_legacy(
            Some("https://api.deepseek.com/v1"),
            "deepseek-chat",
            None,
            false,
            &creds2,
            &[("DeepSeek Chat", "deepseek-chat")],
        );
        assert_eq!(reg2.channels.len(), 1);
        assert_eq!(reg2.channels[0].name, "DeepSeek");
    }

    #[test]
    fn migrate_from_legacy_env_key_defaults_to_openai_and_skips_foreign_sensenova_models() {
        let temp = tempfile::tempdir().unwrap();
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        let mut reg = ProviderRegistry::default();

        reg.migrate_from_legacy(
            None,
            "gpt-5.4",
            None,
            true,
            &creds,
            &[
                ("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite"),
                ("GPT-5.4 Codex", "gpt-5.4"),
            ],
        );

        assert_eq!(reg.channels.len(), 1);
        assert_eq!(reg.channels[0].name, "OpenAI");
        assert_eq!(reg.channels[0].base_url, "https://api.openai.com/v1");
        assert!(
            !reg.models
                .iter()
                .any(|m| m.model_id.starts_with("sensenova")),
            "non-SenseNova channel must not inherit sensenova builtin placeholders"
        );
        assert_eq!(reg.active_model().unwrap().model_id, "gpt-5.4");
    }

    #[test]
    fn prune_foreign_sensenova_models_heals_polluted_non_sensenova_gateways() {
        let mut reg = ProviderRegistry::default();
        let oem_id = reg.add_channel(
            ChannelProfile {
                id: "ch-oem".into(),
                name: "西谷模型网关".into(),
                base_url: "https://api.deepseek.com/v1".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Legacy,
                created_at: 1,
            },
            &[
                ("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite"),
                ("DeepSeek V4.1 Flash", "deepseek-v4.1-flash"),
            ],
        );
        let sn_id = reg.add_channel(
            ChannelProfile {
                id: "ch-sn".into(),
                name: "SenseNova".into(),
                base_url: "https://token.sensenova.cn/v1".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Preset,
                created_at: 2,
            },
            &[("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite")],
        );
        assert!(!CHANNEL_PRESETS
            .iter()
            .any(|p| p.id.contains("sensenova") || p.base_url.contains("sensenova")));
        reg.add_custom_model(
            ModelSource::Channel {
                channel_id: oem_id.clone(),
            },
            "sensenova-6.8-flash",
            None,
        );
        let oem_flash = reg
            .models
            .iter()
            .find(|m| {
                m.source
                    == ModelSource::Channel {
                        channel_id: oem_id.clone(),
                    }
                    && m.model_id == "sensenova-6.8-flash"
            })
            .unwrap();
        assert_eq!(oem_flash.origin, ModelOrigin::Manual);
        reg.add_custom_model(
            ModelSource::ProviderPool {
                provider: AuthProvider::ChatGpt,
            },
            "sensenova-6.8-flash-lite",
            None,
        );
        let polluted_key = model_key_for(
            &ModelSource::Channel {
                channel_id: oem_id.clone(),
            },
            "sensenova-6.8-flash-lite",
        );
        reg.active_model_key = Some(polluted_key);

        let removed = reg.prune_foreign_sensenova_models();
        assert_eq!(removed, 3);
        assert!(!reg.models.iter().any(|m| {
            m.source
                == ModelSource::Channel {
                    channel_id: oem_id.clone(),
                }
                && m.model_id.starts_with("sensenova")
        }));
        assert!(!reg.models.iter().any(|m| {
            m.source
                == ModelSource::ProviderPool {
                    provider: AuthProvider::ChatGpt,
                }
                && m.model_id.starts_with("sensenova")
        }));
        assert!(reg.models.iter().any(|m| {
            m.source
                == ModelSource::Channel {
                    channel_id: sn_id.clone(),
                }
                && m.model_id == "sensenova-6.8-flash-lite"
        }));
        assert_eq!(reg.active_model().unwrap().model_id, "deepseek-v4.1-flash");
    }

    #[test]
    fn prune_unconfigured_legacy_default_channel_removes_auto_seeded_sensenova_only() {
        let temp = tempfile::tempdir().unwrap();
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        let mut reg = ProviderRegistry::default();

        // Simulate prior auto-seeded Legacy SenseNova without key.
        let legacy_sn = reg.add_channel(
            ChannelProfile {
                id: "legacy-sn".into(),
                name: "SenseNova".into(),
                base_url: "https://token.sensenova.cn/v1".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Legacy,
                created_at: 1,
            },
            &[("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite")],
        );
        let glm_id = reg.add_channel(
            ChannelProfile {
                id: "glm-1".into(),
                name: "GLM Coding Plan".into(),
                base_url: "https://open.bigmodel.cn/api/coding/paas/v4".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 2,
            },
            &[("glm-4.7", "glm-4.7")],
        );

        let mut channel_keys = std::collections::HashMap::new();
        channel_keys.insert(
            glm_id.clone(),
            StoredApiKey {
                api_key: "sk-glm".into(),
                api_base: Some("https://open.bigmodel.cn/api/coding/paas/v4".into()),
            },
        );

        assert!(reg.prune_unconfigured_legacy_default_channel(&channel_keys, false));
        assert!(!reg.channels.iter().any(|c| c.id == legacy_sn));
        assert_eq!(reg.channels.len(), 1);
        assert_eq!(
            reg.active_model().unwrap().source,
            ModelSource::Channel { channel_id: glm_id }
        );

        // Manually added SenseNova (ChannelSource::Manual) must NOT be pruned.
        let manual_sn = reg.add_channel(
            ChannelProfile {
                id: "manual-sn".into(),
                name: "SenseNova".into(),
                base_url: "https://token.sensenova.cn/v1".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 3,
            },
            &[("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite")],
        );
        assert!(!reg.prune_unconfigured_legacy_default_channel(&channel_keys, false));
        assert!(reg.channels.iter().any(|c| c.id == manual_sn));

        // Legacy SenseNova WITH a saved key must NOT be pruned.
        let legacy_with_key = reg.add_channel(
            ChannelProfile {
                id: "legacy-sn-keyed".into(),
                name: "SenseNova".into(),
                base_url: "https://token.sensenova.cn/v1".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Legacy,
                created_at: 4,
            },
            &[("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite")],
        );
        channel_keys.insert(
            legacy_with_key.clone(),
            StoredApiKey {
                api_key: "sk-sn".into(),
                api_base: Some("https://token.sensenova.cn/v1".into()),
            },
        );
        assert!(!reg.prune_unconfigured_legacy_default_channel(&channel_keys, false));
        assert!(reg.channels.iter().any(|c| c.id == legacy_with_key));
        let _ = creds;
    }

    #[test]
    fn merge_fetched_models_with_metadata_preserves_manual_vision_override() {
        let mut reg = ProviderRegistry::default();
        let ch_id = reg.add_channel(
            ChannelProfile {
                id: "or-1".into(),
                name: "OpenRouter".into(),
                base_url: "https://openrouter.ai/api/v1".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 1,
            },
            &[],
        );
        let source = ModelSource::Channel { channel_id: ch_id };
        let fetched_1 = vec![
            crate::provider::FetchedModelInfo {
                id: "custom/vlm".into(),
                supports_vision: Some(true),
                context_window: Some(256_000),
                ..Default::default()
            },
            crate::provider::FetchedModelInfo {
                id: "custom/text".into(),
                supports_vision: Some(false),
                context_window: Some(64_000),
                ..Default::default()
            },
        ];
        assert_eq!(
            reg.merge_fetched_models_with_metadata(source.clone(), &fetched_1, true),
            2
        );
        let key_text = model_key_for(&source, "custom/text");
        assert!(reg.set_model_vision_override(&key_text, Some(true)));
        assert!(reg.update_model_personal_metadata(
            &key_text,
            Some("My Custom Text".into()),
            Some(true),
            Some(128_000),
            Some(16_384),
        ));

        let fetched_2 = vec![crate::provider::FetchedModelInfo {
            id: "custom/text".into(),
            supports_vision: Some(false),
            context_window: Some(64_000),
            ..Default::default()
        }];
        assert_eq!(
            reg.merge_fetched_models_with_metadata(source, &fetched_2, true),
            0
        );
        let text_model = reg.models.iter().find(|m| m.key == key_text).unwrap();
        assert_eq!(text_model.supports_vision, Some(true));
        assert_eq!(text_model.detected_vision, Some(false));
        assert_eq!(text_model.context_window, Some(128_000));
        assert_eq!(text_model.detected_context_window, Some(64_000));
        assert!(text_model.has_personal_overrides());

        assert!(reg.clear_model_personal_overrides(&key_text));
        let reset_model = reg.models.iter().find(|m| m.key == key_text).unwrap();
        assert!(!reset_model.has_personal_overrides());
        assert_eq!(reset_model.supports_vision, None);
        assert_eq!(reset_model.detected_vision, Some(false));
        assert_eq!(reset_model.detected_context_window, Some(64_000));
    }

    #[test]
    fn normalize_base_url_strips_endpoint_suffixes_and_deduplicates_channels() {
        for (raw, expected) in [
            (
                "https://gateway.example.com/v1",
                "https://gateway.example.com/v1",
            ),
            (
                "https://gateway.example.com/v1/",
                "https://gateway.example.com/v1",
            ),
            (
                "https://gateway.example.com/v1/chat/completions",
                "https://gateway.example.com/v1",
            ),
            (
                "https://gateway.example.com/v1/chat/completions/",
                "https://gateway.example.com/v1",
            ),
            (
                "https://api.openai.com/v1/responses",
                "https://api.openai.com/v1",
            ),
            (
                "https://api.anthropic.com/v1/messages",
                "https://api.anthropic.com/v1",
            ),
            (
                "https://gateway.example.com/v1/models",
                "https://gateway.example.com/v1",
            ),
        ] {
            assert_eq!(normalize_base_url(raw), expected);
        }

        let stored = StoredApiKey {
            api_key: "sk-test".into(),
            api_base: Some("https://gateway.example.com/v1/chat/completions".into()),
        };
        assert!(stored.matches_api_base("https://gateway.example.com/v1"));
        assert!(stored.matches_api_base("https://gateway.example.com/v1/chat/completions/"));

        let mut reg = ProviderRegistry::default();
        let (id1, c1) = reg.upsert_channel(
            ChannelProfile {
                id: String::new(),
                name: "CustomGateway".into(),
                base_url: "https://gateway.example.com/v1/chat/completions".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 1,
            },
            &[("Gateway Chat", "gateway-chat")],
        );
        assert!(c1);
        assert_eq!(reg.channels[0].base_url, "https://gateway.example.com/v1");

        let (id2, c2) = reg.upsert_channel(
            ChannelProfile {
                id: String::new(),
                name: "CustomGateway".into(),
                base_url: "https://gateway.example.com/v1".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 2,
            },
            &[("Gateway Fast", "gateway-fast")],
        );
        assert!(!c2);
        assert_eq!(id1, id2);
        assert_eq!(reg.channels.len(), 1);
        assert_eq!(reg.models.len(), 2);
    }

    #[test]
    fn sync_fetched_models_replaces_builtin_placeholders_and_prunes_superseded_glm_models() {
        let mut reg = ProviderRegistry::default();
        let cid = reg.add_channel(
            ChannelProfile {
                id: String::new(),
                name: "GLM Coding Plan".into(),
                base_url: "https://open.bigmodel.cn/api/coding/paas/v4".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Preset,
                created_at: 1,
            },
            &[("GLM-4.7", "glm-4.7"), ("GLM-5", "glm-5")],
        );
        let source = ModelSource::Channel {
            channel_id: cid.clone(),
        };
        let manual_key = reg
            .add_custom_model(source.clone(), "glm-custom-private", None)
            .unwrap();

        // Simulate previous 13/13 auto-fetched legacy models plus a fresh filtered gateway sync.
        reg.merge_fetched_models(
            source.clone(),
            &[
                "glm-4.5".into(),
                "glm-4.6".into(),
                "glm-5.1".into(),
                "glm-5.2".into(),
            ],
            true,
        );
        assert!(!reg.has_codex_catalog_compatible_source());

        let gateway_raw: Vec<crate::provider::FetchedModelInfo> = [
            "glm-4.5",
            "glm-4.5-air",
            "glm-4.5-flash",
            "glm-4.5v",
            "glm-4.6",
            "glm-4.7",
            "glm-5",
            "glm-5-turbo",
            "glm-5.1",
            "glm-5.2",
            "glm-5.3",
            "glm-5.3-flash",
            "glm-5.4",
        ]
        .iter()
        .map(|id| crate::provider::FetchedModelInfo {
            id: (*id).into(),
            ..Default::default()
        })
        .collect();
        let active = crate::provider::filter_active_gateway_models(&gateway_raw);
        reg.sync_fetched_models_with_metadata(source.clone(), &active, true);

        let ids: Vec<&str> = reg
            .models
            .iter()
            .filter(|m| m.source == source)
            .map(|m| m.model_id.as_str())
            .collect();
        assert_eq!(
            ids,
            vec!["glm-5.4", "glm-5.3", "glm-5.3-flash", "glm-custom-private"]
        );
        assert!(reg.models.iter().any(|m| m.key == manual_key));
        assert_eq!(reg.active_model().unwrap().model_id, "glm-5.4");
    }

    #[test]
    fn startup_prune_superseded_channel_auto_models_cleans_existing_13_of_13_glm_channel() {
        let mut reg = ProviderRegistry::default();
        let cid = reg.add_channel(
            ChannelProfile {
                id: String::new(),
                name: "GLM Coding Plan".into(),
                base_url: "https://open.bigmodel.cn/api/coding/paas/v4".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Preset,
                created_at: 1,
            },
            &[],
        );
        let source = ModelSource::Channel { channel_id: cid };
        let all_13: Vec<String> = [
            "glm-4.5",
            "glm-4.5-air",
            "glm-4.5-flash",
            "glm-4.5v",
            "glm-4.6",
            "glm-4.7",
            "glm-5",
            "glm-5-turbo",
            "glm-5.1",
            "glm-5.2",
            "glm-5.3",
            "glm-5.3-flash",
            "glm-5.4",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        reg.merge_fetched_models(source.clone(), &all_13, true);
        assert_eq!(reg.models.len(), 13);

        let removed = reg.prune_superseded_channel_auto_models();
        assert_eq!(removed, 10);
        let remaining: Vec<&str> = reg
            .models
            .iter()
            .filter(|m| m.source == source)
            .map(|m| m.model_id.as_str())
            .collect();
        assert_eq!(remaining, vec!["glm-5.3", "glm-5.3-flash", "glm-5.4"]);
    }
}
