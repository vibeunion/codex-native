//! Multi-account, multi-channel provider registry and unified model catalog.
//!
//! All secrets (OAuth tokens, channel API keys) live exclusively in `CredentialStore`
//! (`credentials.json`). This registry persists only non-secret metadata and routing state
//! to `providers.json`, and never serializes any field containing `"api_key"`.

use anyhow::{Context, Result};
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{
    auth::{AccountCredential, AuthProvider, CredentialStore, ParsedCodexAccount, StoredApiKey},
    codex_config::CodexDiscoveredBundle,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireApi {
    #[default]
    ChatCompletions,
    Responses,
    AnthropicMessages,
    GeminiNative,
}

impl WireApi {
    pub fn as_provider_tag(self) -> &'static str {
        match self {
            Self::ChatCompletions => "openai-compatible",
            Self::Responses => "openai-responses",
            Self::AnthropicMessages => "anthropic-messages",
            Self::GeminiNative => "gemini-native",
        }
    }

    pub fn from_codex_wire_api(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("responses") => Self::Responses,
            Some("anthropic") | Some("anthropic-messages") | Some("anthropic_messages") | Some("messages") => {
                Self::AnthropicMessages
            }
            Some("gemini") | Some("gemini-native") | Some("gemini_native") => Self::GeminiNative,
            _ => Self::ChatCompletions,
        }
    }
}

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
            ("Claude Sonnet 4 (Bedrock)", "anthropic.claude-sonnet-4-20250514-v1:0"),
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

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn random_suffix() -> String {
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

pub fn default_models_for_provider(provider: AuthProvider) -> &'static [(&'static str, &'static str)] {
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

    fn ensure_active_model_valid(&mut self) {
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
            .or_else(|| self.enabled_models().into_iter().next().map(|m| m.source.clone()))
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
        self.models.push(ManagedModel {
            key: key.clone(),
            model_id: clean_id.to_string(),
            display_name: if clean_name.is_empty() {
                clean_id.to_string()
            } else {
                clean_name.to_string()
            },
            source,
            enabled: true,
            origin: ModelOrigin::Imported,
        });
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
                self.models
                    .iter()
                    .find(|m| m.model_id == needle && m.enabled && self.is_source_enabled(&m.source))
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
                        env_fallback_key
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
                let bearer_token = cred
                    .map(|c| c.access_token.clone())
                    .or_else(|| {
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
                    .map(|id| format!("Codex {}", &id[..id.len().min(8)]))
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
        legacy_api_base: &str,
        legacy_model: &str,
        legacy_auth_provider: Option<AuthProvider>,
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

        let norm_base = normalize_base_url(legacy_api_base);
        let channel_name = if norm_base.contains("sensenova") {
            "SenseNova"
        } else if norm_base.contains("deepseek") {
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
                base_url: if norm_base.is_empty() {
                    "https://token.sensenova.cn/v1".into()
                } else {
                    norm_base.clone()
                },
                wire_api: WireApi::ChatCompletions,
                enabled: true,
                source: ChannelSource::Legacy,
                created_at: unix_now(),
            },
            &[],
        );
        if let Ok(Some(stored)) = creds.load_api_key() {
            if stored.matches_api_base(&norm_base) || stored.api_base.is_none() {
                let _ = creds.save_channel_key(&channel_id, stored);
            }
        }

        let channel_source = ModelSource::Channel {
            channel_id: channel_id.clone(),
        };
        for (name, id) in builtin_models {
            let key = model_key_for(&channel_source, id);
            self.models.push(ManagedModel {
                key,
                model_id: (*id).to_string(),
                display_name: (*name).to_string(),
                source: channel_source.clone(),
                enabled: true,
                origin: ModelOrigin::Builtin,
            });
        }
        let trimmed_model = legacy_model.trim();
        if !trimmed_model.is_empty() {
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

pub struct ProviderRegistryStore {
    path: PathBuf,
}

impl ProviderRegistryStore {
    pub fn for_root(root: impl AsRef<Path>) -> Self {
        Self {
            path: root.as_ref().join("providers.json"),
        }
    }

    pub fn for_path(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<ProviderRegistry> {
        match fs::read(&self.path) {
            Ok(bytes) => Ok(serde_json::from_slice::<ProviderRegistry>(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(ProviderRegistry::default())
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, registry: &ProviderRegistry) -> Result<()> {
        let parent = self
            .path
            .parent()
            .context("provider registry has no parent directory")?;
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        }
        let payload = serde_json::to_vec_pretty(registry)?;
        let temp = parent.join(format!(".providers-{}.tmp", random_suffix()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut temp_file = options.open(&temp)?;
        let written = (|| -> Result<()> {
            temp_file.write_all(&payload)?;
            temp_file.sync_all()?;
            drop(temp_file);
            fs::rename(&temp, &self.path)?;
            Ok(())
        })();
        if written.is_err() {
            let _ = fs::remove_file(&temp);
        }
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codex_config::CodexDiscoveredProvider;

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
        let relay_gpt = model_key_for(&ModelSource::Channel { channel_id: ch2.clone() }, "gpt-4o");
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
            ModelSource::Channel { channel_id: ch2.clone() },
            &["gpt-4o".into(), "gpt-4.1".into()],
            true,
        );
        assert_eq!(added, 1);
        assert!(!reg.models.iter().find(|m| m.key == relay_gpt).unwrap().enabled);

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
