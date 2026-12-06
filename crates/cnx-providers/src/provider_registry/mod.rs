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
        default_models: &[("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite")],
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
    raw.trim().trim_end_matches('/').to_string()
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
}
