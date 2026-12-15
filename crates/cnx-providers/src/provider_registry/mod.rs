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
mod resolution;
mod store;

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
}

pub struct ChannelPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub base_url: &'static str,
    pub wire_api: WireApi,
    pub default_models: &'static [(&'static str, &'static str)],
}

pub const CHANNEL_PRESETS: &[ChannelPreset] = &[
    ChannelPreset {
        id: "openai",
        name: "OpenAI",
        base_url: "https://api.openai.com/v1",
        wire_api: WireApi::Responses,
        default_models: &[
            ("GPT-6.3 Astra", "gpt-6.3-astra"),
            ("GPT-6.2 Sol", "gpt-6.2-sol"),
            ("GPT-6.2 Astra", "gpt-6.2-astra"),
            ("GPT-5.4", "gpt-5.4"),
            ("GPT-5.3 Codex", "gpt-5.3-codex"),
            ("GPT-4o", "gpt-4o"),
            ("o3", "o3"),
        ],
    },
    ChannelPreset {
        id: "deepseek",
        name: "DeepSeek",
        base_url: "https://api.deepseek.com/v1",
        wire_api: WireApi::ChatCompletions,
        default_models: &[
            ("DeepSeek Chat", "deepseek-chat"),
            ("DeepSeek Reasoner", "deepseek-reasoner"),
        ],
    },
    ChannelPreset {
        id: "sensenova",
        name: "SenseNova",
        base_url: "https://token.sensenova.cn/v1",
        wire_api: WireApi::ChatCompletions,
        default_models: &[
            ("SenseNova 6.8 Flash", "sensenova-6.8-flash"),
            ("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite"),
        ],
    },
    ChannelPreset {
        id: "kimi",
        name: "Kimi (Moonshot)",
        base_url: "https://api.moonshot.cn/v1",
        wire_api: WireApi::ChatCompletions,
        default_models: &[
            ("Kimi K2.5", "kimi-k2.5"),
            ("Moonshot v1 32k", "moonshot-v1-32k"),
        ],
    },
    ChannelPreset {
        id: "glm",
        name: "GLM Coding Plan",
        base_url: "https://open.bigmodel.cn/api/coding/paas/v4",
        wire_api: WireApi::ChatCompletions,
        default_models: &[("GLM-4.7", "glm-4.7"), ("GLM-5", "glm-5")],
    },
    ChannelPreset {
        id: "openrouter",
        name: "OpenRouter",
        base_url: "https://openrouter.ai/api/v1",
        wire_api: WireApi::ChatCompletions,
        default_models: &[
            ("Claude Sonnet 4", "anthropic/claude-sonnet-4"),
            ("GPT-4o", "openai/gpt-4o"),
        ],
    },
    ChannelPreset {
        id: "anthropic",
        name: "Anthropic (Claude)",
        base_url: "https://api.anthropic.com/v1",
        wire_api: WireApi::AnthropicMessages,
        default_models: &[
            ("Claude Sonnet 4.5", "claude-sonnet-4-5"),
            ("Claude Opus 4.1", "claude-opus-4-1"),
            ("Claude Haiku 4.5", "claude-haiku-4-5"),
        ],
    },
    ChannelPreset {
        id: "gemini",
        name: "Google Gemini",
        base_url: "https://generativelanguage.googleapis.com/v1beta",
        wire_api: WireApi::GeminiNative,
        default_models: &[
            ("Gemini 2.5 Pro", "gemini-2.5-pro"),
            ("Gemini 2.5 Flash", "gemini-2.5-flash"),
        ],
    },
    ChannelPreset {
        id: "azure_openai",
        name: "Azure OpenAI",
        base_url: "https://YOUR-RESOURCE.openai.azure.com/openai/v1",
        wire_api: WireApi::ChatCompletions,
        default_models: &[("GPT-4o (Azure)", "gpt-4o"), ("o3-mini (Azure)", "o3-mini")],
    },
    ChannelPreset {
        id: "aws_bedrock",
        name: "AWS Bedrock",
        base_url: "https://bedrock-runtime.us-east-1.amazonaws.com/openai/v1",
        wire_api: WireApi::ChatCompletions,
        default_models: &[
            (
                "Claude Sonnet 4 (Bedrock)",
                "anthropic.claude-sonnet-4-20250514-v1:0",
            ),
            ("DeepSeek R1 (Bedrock)", "deepseek.r1-v1:0"),
        ],
    },
    ChannelPreset {
        id: "ollama",
        name: "Ollama (Local)",
        base_url: "http://localhost:11434/v1",
        wire_api: WireApi::ChatCompletions,
        default_models: &[("Qwen 2.5 Coder 32B", "qwen2.5-coder:32b")],
    },
];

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

pub fn default_endpoint_for_provider(provider: AuthProvider) -> (&'static str, WireApi) {
    match provider {
        AuthProvider::ChatGpt => ("https://chatgpt.com/backend-api/codex", WireApi::Responses),
        AuthProvider::DeepSeek => ("https://api.deepseek.com/v1", WireApi::ChatCompletions),
        AuthProvider::Anthropic => ("https://api.anthropic.com/v1", WireApi::AnthropicMessages),
        AuthProvider::Gemini => (
            "https://generativelanguage.googleapis.com/v1beta",
            WireApi::GeminiNative,
        ),
        AuthProvider::AzureOpenAi => (
            "https://YOUR-RESOURCE.openai.azure.com/openai/v1",
            WireApi::ChatCompletions,
        ),
        AuthProvider::AwsBedrock => (
            "https://bedrock-runtime.us-east-1.amazonaws.com/openai/v1",
            WireApi::ChatCompletions,
        ),
        AuthProvider::Provider => (
            "https://open.bigmodel.cn/api/coding/paas/v4",
            WireApi::ChatCompletions,
        ),
        AuthProvider::Pi | AuthProvider::Custom => {
            ("https://api.openai.com/v1", WireApi::ChatCompletions)
        }
    }
}

pub fn default_models_for_provider(
    provider: AuthProvider,
) -> &'static [(&'static str, &'static str)] {
    match provider {
        AuthProvider::ChatGpt => &[
            ("GPT-6.3 Astra", "gpt-6.3-astra"),
            ("GPT-6.2 Sol", "gpt-6.2-sol"),
            ("GPT-6.2 Astra", "gpt-6.2-astra"),
            ("GPT-5.4", "gpt-5.4"),
            ("GPT-5.3 Codex", "gpt-5.3-codex"),
            ("GPT-5.2 Codex", "gpt-5.2-codex"),
            ("o3", "o3"),
        ],
        AuthProvider::DeepSeek => &[
            ("DeepSeek Chat", "deepseek-chat"),
            ("DeepSeek Reasoner", "deepseek-reasoner"),
        ],
        AuthProvider::Anthropic => &[
            ("Claude Sonnet 4.5", "claude-sonnet-4-5"),
            ("Claude Opus 4.1", "claude-opus-4-1"),
        ],
        AuthProvider::Gemini => &[
            ("Gemini 2.5 Pro", "gemini-2.5-pro"),
            ("Gemini 2.5 Flash", "gemini-2.5-flash"),
        ],
        AuthProvider::AzureOpenAi => &[("GPT-4o (Azure)", "gpt-4o")],
        AuthProvider::AwsBedrock => &[(
            "Claude Sonnet 4 (Bedrock)",
            "anthropic.claude-sonnet-4-20250514-v1:0",
        )],
        AuthProvider::Provider => &[("GLM-4.7", "glm-4.7"), ("GLM-5", "glm-5")],
        AuthProvider::Pi | AuthProvider::Custom => &[("GPT-4o", "gpt-4o")],
    }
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
    fn migrate_from_legacy_migrates_when_legacy_key_or_explicit_base_present() {
        let temp = tempfile::tempdir().unwrap();
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        creds
            .save_api_key(StoredApiKey {
                api_key: "sk-legacy-sn".into(),
                api_base: Some("https://token.sensenova.cn/v1".into()),
            })
            .unwrap();

        let mut reg = ProviderRegistry::default();
        reg.migrate_from_legacy(
            None,
            "sensenova-6.8-flash-lite",
            None,
            false,
            &creds,
            &[("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite")],
        );

        assert_eq!(reg.channels.len(), 1);
        assert_eq!(reg.channels[0].name, "SenseNova");
        assert_eq!(reg.models.len(), 1);
        let resolved = reg.resolve_active_target(&creds, None).unwrap();
        assert_eq!(resolved.bearer_token.as_deref(), Some("sk-legacy-sn"));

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
                context_window: None,
            },
            crate::provider::FetchedModelInfo {
                id: "custom/text".into(),
                supports_vision: Some(false),
                context_window: None,
            },
        ];
        assert_eq!(
            reg.merge_fetched_models_with_metadata(source.clone(), &fetched_1, true),
            2
        );
        let key_text = model_key_for(&source, "custom/text");
        assert!(reg.set_model_vision_override(&key_text, Some(true)));

        let fetched_2 = vec![crate::provider::FetchedModelInfo {
            id: "custom/text".into(),
            supports_vision: Some(false),
            context_window: None,
        }];
        assert_eq!(
            reg.merge_fetched_models_with_metadata(source, &fetched_2, true),
            0
        );
        let text_model = reg.models.iter().find(|m| m.key == key_text).unwrap();
        assert_eq!(text_model.supports_vision, Some(true));
        assert_eq!(text_model.detected_vision, Some(false));
    }

    #[test]
    fn normalize_base_url_strips_endpoint_suffixes_and_deduplicates_channels() {
        for (raw, expected) in [
            (
                "https://token.sensenova.cn/v1",
                "https://token.sensenova.cn/v1",
            ),
            (
                "https://token.sensenova.cn/v1/",
                "https://token.sensenova.cn/v1",
            ),
            (
                "https://token.sensenova.cn/v1/chat/completions",
                "https://token.sensenova.cn/v1",
            ),
            (
                "https://token.sensenova.cn/v1/chat/completions/",
                "https://token.sensenova.cn/v1",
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
                "https://token.sensenova.cn/v1/models",
                "https://token.sensenova.cn/v1",
            ),
        ] {
            assert_eq!(normalize_base_url(raw), expected);
        }

        let stored = StoredApiKey {
            api_key: "sk-test".into(),
            api_base: Some("https://token.sensenova.cn/v1/chat/completions".into()),
        };
        assert!(stored.matches_api_base("https://token.sensenova.cn/v1"));
        assert!(stored.matches_api_base("https://token.sensenova.cn/v1/chat/completions/"));

        let mut reg = ProviderRegistry::default();
        let (id1, c1) = reg.upsert_channel(
            ChannelProfile {
                id: String::new(),
                name: "SenseNova".into(),
                base_url: "https://token.sensenova.cn/v1/chat/completions".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 1,
            },
            &[("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite")],
        );
        assert!(c1);
        assert_eq!(reg.channels[0].base_url, "https://token.sensenova.cn/v1");

        let (id2, c2) = reg.upsert_channel(
            ChannelProfile {
                id: String::new(),
                name: "SenseNova".into(),
                base_url: "https://token.sensenova.cn/v1".into(),
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 2,
            },
            &[("SenseNova 6.8 Flash", "sensenova-6.8-flash")],
        );
        assert!(!c2);
        assert_eq!(id1, id2);
        assert_eq!(reg.channels.len(), 1);
        assert_eq!(reg.models.len(), 2);
    }
}
