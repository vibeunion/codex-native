//! Import a Codex provider from a CC Switch `ccswitch://` deep link.
//!
//! Links are untrusted input. This module only imports `resource=provider` links
//! targeting `app=codex`; it never executes usage scripts, downloads remote icons,
//! or fetches remote config files. Inline `config` payloads are restricted to the
//! provider connection fields needed by Codex Native.

use std::fmt;

use anyhow::Result;
use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
    Engine as _,
};
use serde_json::Value;
use url::{Host, Url};

use crate::{
    auth::{CredentialStore, StoredApiKey},
    provider_registry::{
        normalize_base_url, ChannelProfile, ChannelSource, ModelOrigin, ModelSource,
        ProviderRegistry, WireApi,
    },
};

const MAX_LINK_CHARS: usize = 64 * 1024;
const MAX_CONFIG_BYTES: usize = 128 * 1024;
const MAX_NAME_CHARS: usize = 160;
const MAX_MODEL_CHARS: usize = 256;
const MAX_API_KEY_CHARS: usize = 4096;

const REJECTED_PROVIDER_KEYS: &[&str] = &["auth", "aws", "gateway_oauth", "env_http_headers"];
const ENV_KEY_FIELDS: &[&str] = &["env_key", "env_key_instructions"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CcswitchLinkError {
    message: String,
}

impl CcswitchLinkError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for CcswitchLinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CcswitchLinkError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CcswitchWarning {
    IgnoredUsageFields,
    IgnoredIconUrl,
    MultipleEndpoints,
    InsecureHttpEndpoint,
    LocalOrPrivateEndpoint,
    MissingModel,
}

#[derive(Clone, PartialEq, Eq)]
pub struct CcswitchCodexProvider {
    pub name: String,
    pub base_url: String,
    pub wire_api: WireApi,
    pub api_key: String,
    pub models: Vec<String>,
    pub activate: bool,
    pub warnings: Vec<CcswitchWarning>,
}

impl fmt::Debug for CcswitchCodexProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CcswitchCodexProvider")
            .field("name", &self.name)
            .field("base_url", &self.base_url)
            .field("wire_api", &self.wire_api)
            .field("api_key", &"<redacted>")
            .field("models", &self.models)
            .field("activate", &self.activate)
            .field("warnings", &self.warnings)
            .finish()
    }
}

impl CcswitchCodexProvider {
    pub fn masked_api_key(&self) -> String {
        let chars: Vec<char> = self.api_key.trim().chars().collect();
        if chars.len() <= 8 {
            return "••••••••".to_string();
        }
        let head: String = chars.iter().take(3).collect();
        let tail: String = chars[chars.len() - 2..].iter().collect();
        format!("{head}…{tail}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CcswitchImportOutcome {
    pub channel_id: String,
    pub channel_created: bool,
    pub models_added: usize,
    pub activated: bool,
}

#[derive(Default)]
struct ConfigExtract {
    base_url: Option<String>,
    wire_api: Option<WireApi>,
    model: Option<String>,
    /// Provider-specific literal token (experimental_bearer_token).
    provider_api_key: Option<String>,
    /// Generic auth.OPENAI_API_KEY fallback.
    auth_api_key: Option<String>,
    declares_env_key: bool,
}

/// Parse and validate a `ccswitch://v1/import?resource=provider&app=codex&...` link.
pub fn parse_ccswitch_codex_link(raw: &str) -> Result<CcswitchCodexProvider, CcswitchLinkError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CcswitchLinkError::new("Paste a ccswitch:// link first."));
    }
    if trimmed.chars().count() > MAX_LINK_CHARS {
        return Err(CcswitchLinkError::new(format!(
            "ccswitch link is too long (limit: {MAX_LINK_CHARS} characters)."
        )));
    }

    let url =
        Url::parse(trimmed).map_err(|err| CcswitchLinkError::new(format!("Invalid URL: {err}")))?;
    if url.scheme() != "ccswitch" {
        return Err(CcswitchLinkError::new(format!(
            "Expected a ccswitch:// link, got scheme '{}'.",
            url.scheme()
        )));
    }
    if url.host_str() != Some("v1") {
        return Err(CcswitchLinkError::new(
            "Unsupported ccswitch protocol version; expected ccswitch://v1/import.",
        ));
    }
    if url.path() != "/import" {
        return Err(CcswitchLinkError::new(format!(
            "Invalid ccswitch path '{}'; expected '/import'.",
            url.path()
        )));
    }

    let params: std::collections::HashMap<String, String> =
        url.query_pairs().into_owned().collect();

    let resource = required_param(&params, "resource")?;
    if resource != "provider" {
        return Err(CcswitchLinkError::new(format!(
            "Unsupported ccswitch resource '{resource}'; only resource=provider is supported."
        )));
    }
    let app = required_param(&params, "app")?;
    if app != "codex" {
        return Err(CcswitchLinkError::new(format!(
            "Unsupported ccswitch app '{app}'; only app=codex provider links are supported."
        )));
    }

    let name = required_param(&params, "name")?;
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(CcswitchLinkError::new(format!(
            "Provider name is too long (limit: {MAX_NAME_CHARS} characters)."
        )));
    }
    if name.chars().any(char::is_control) {
        return Err(CcswitchLinkError::new(
            "Provider name must not contain control characters.",
        ));
    }

    if params.contains_key("configUrl") {
        return Err(CcswitchLinkError::new(
            "'configUrl' is not supported; pass inline Base64 config via 'config' instead.",
        ));
    }

    let config = parse_config_param(&params)?;

    let mut warnings = Vec::new();
    if params.contains_key("usageScript")
        || params.contains_key("usageApiKey")
        || params.contains_key("usageBaseUrl")
        || params.contains_key("usageAccessToken")
        || params.contains_key("usageUserId")
        || params.contains_key("usageEnabled")
        || params.contains_key("usageAutoInterval")
    {
        warnings.push(CcswitchWarning::IgnoredUsageFields);
    }
    if params.contains_key("iconUrl") {
        warnings.push(CcswitchWarning::IgnoredIconUrl);
    }

    let raw_format = params.get("apiFormat").map(|value| value.trim());
    let wire_api = match raw_format.filter(|value| !value.is_empty()) {
        Some(format) => parse_api_format(format)?,
        None => config.wire_api.unwrap_or(WireApi::Responses),
    };

    let endpoint_value = params
        .get("endpoint")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or(config.base_url);
    let endpoint_value = endpoint_value.ok_or_else(|| {
        CcswitchLinkError::new("Missing endpoint (provide 'endpoint' or a config base_url).")
    })?;
    let mut endpoints = endpoint_value
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let primary_endpoint = endpoints
        .next()
        .ok_or_else(|| CcswitchLinkError::new("Endpoint cannot be empty."))?;
    if endpoints.next().is_some() {
        warnings.push(CcswitchWarning::MultipleEndpoints);
    }
    let base_url = validate_and_normalize_endpoint(primary_endpoint)?;
    append_endpoint_warnings(&base_url, &mut warnings);

    let api_key = params
        .get("apiKey")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or(config.provider_api_key)
        .or(config.auth_api_key);
    let api_key = match api_key {
        Some(key) => validate_api_key(key)?,
        None if config.declares_env_key => {
            return Err(CcswitchLinkError::new(
                "This link supplies its API key through 'env_key', which cannot be imported from an untrusted link.",
            ));
        }
        None => {
            return Err(CcswitchLinkError::new(
                "Missing API key (provide 'apiKey' or config auth.OPENAI_API_KEY).",
            ));
        }
    };

    let model_candidate = params
        .get("model")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or(config.model);
    let models = match model_candidate {
        Some(model) => vec![validate_model_id(model)?],
        None => {
            warnings.push(CcswitchWarning::MissingModel);
            Vec::new()
        }
    };

    let activate = params
        .get("enabled")
        .map(|value| value.trim().eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    Ok(CcswitchCodexProvider {
        name: name.to_string(),
        base_url,
        wire_api,
        api_key,
        models,
        activate,
        warnings,
    })
}

/// Build a `ccswitch://v1/import?resource=provider&app=codex` link for a Codex
/// provider. The link embeds the API key (plaintext, like CC Switch itself) and
/// an inline `config` JSON payload for interoperability with CC Switch.
pub fn build_ccswitch_codex_link(
    provider: &CcswitchCodexProvider,
) -> Result<String, CcswitchLinkError> {
    let name = provider.name.trim();
    if name.is_empty() {
        return Err(CcswitchLinkError::new("Provider name cannot be empty."));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(CcswitchLinkError::new(format!(
            "Provider name is too long (limit: {MAX_NAME_CHARS} characters)."
        )));
    }
    if name.chars().any(char::is_control) {
        return Err(CcswitchLinkError::new(
            "Provider name must not contain control characters.",
        ));
    }
    let endpoint = validate_and_normalize_endpoint(&provider.base_url)?;
    let api_key = validate_api_key(provider.api_key.clone())?;
    let model = provider
        .models
        .first()
        .map(|value| validate_model_id(value.clone()))
        .transpose()?;

    let api_format = match provider.wire_api {
        WireApi::ChatCompletions => "openai_chat",
        WireApi::Responses => "openai_responses",
        WireApi::AnthropicMessages => "anthropic",
        WireApi::GeminiNative => "gemini_native",
    };
    let codex_wire = match provider.wire_api {
        WireApi::ChatCompletions => "chat",
        WireApi::Responses => "responses",
        WireApi::AnthropicMessages => "anthropic",
        WireApi::GeminiNative => "gemini_native",
    };

    let mut provider_table = toml::Table::new();
    provider_table.insert("name".into(), toml::Value::String(name.to_string()));
    provider_table.insert("base_url".into(), toml::Value::String(endpoint.clone()));
    provider_table.insert(
        "wire_api".into(),
        toml::Value::String(codex_wire.to_string()),
    );
    let mut providers_table = toml::Table::new();
    providers_table.insert("codex_native".into(), toml::Value::Table(provider_table));
    let mut root_table = toml::Table::new();
    root_table.insert(
        "model_provider".into(),
        toml::Value::String("codex_native".into()),
    );
    if let Some(model) = model.as_deref() {
        root_table.insert("model".into(), toml::Value::String(model.to_string()));
    }
    root_table.insert(
        "model_providers".into(),
        toml::Value::Table(providers_table),
    );
    let config_toml = toml::to_string(&toml::Value::Table(root_table))
        .map_err(|err| CcswitchLinkError::new(format!("Failed to encode Codex config: {err}")))?;
    let config_json = serde_json::json!({
        "auth": { "OPENAI_API_KEY": api_key },
        "config": config_toml,
    });
    let config_b64 = STANDARD.encode(config_json.to_string().as_bytes());

    let mut url = Url::parse("ccswitch://v1/import")
        .map_err(|err| CcswitchLinkError::new(format!("Invalid ccswitch URL: {err}")))?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("resource", "provider");
        query.append_pair("app", "codex");
        query.append_pair("name", name);
        query.append_pair("homepage", &endpoint);
        query.append_pair("endpoint", &endpoint);
        query.append_pair("apiKey", &api_key);
        query.append_pair("apiFormat", api_format);
        if let Some(model) = model.as_deref() {
            query.append_pair("model", model);
        }
        query.append_pair("configFormat", "json");
        query.append_pair("config", &config_b64);
        if provider.activate {
            query.append_pair("enabled", "true");
        }
    }
    Ok(url.to_string())
}

impl ProviderRegistry {
    /// Import a parsed CC Switch provider into the registry and credential store.
    pub fn import_ccswitch_codex_provider(
        &mut self,
        provider: &CcswitchCodexProvider,
        creds: &CredentialStore,
        activate: bool,
    ) -> Result<CcswitchImportOutcome> {
        let snapshot = self.clone();
        let previous_active_key = self.active_model().map(|model| model.key.clone());
        let base_url = normalize_base_url(&provider.base_url);
        let (channel_id, channel_created) = self.upsert_channel(
            ChannelProfile {
                id: String::new(),
                name: provider.name.clone(),
                base_url: base_url.clone(),
                wire_api: provider.wire_api,
                enabled: true,
                source: ChannelSource::Manual,
                created_at: 0,
            },
            &[],
        );

        if let Err(err) = creds.save_channel_key(
            &channel_id,
            StoredApiKey {
                api_key: provider.api_key.clone(),
                api_base: Some(base_url),
            },
        ) {
            *self = snapshot;
            return Err(err);
        }

        // With activation disabled and no pre-existing active target, keep the imported
        // channel disabled so the registry's first-enabled fallback cannot silently switch.
        let keep_inactive = !activate && previous_active_key.is_none();
        if keep_inactive {
            if let Some(channel) = self.channels.iter_mut().find(|c| c.id == channel_id) {
                channel.enabled = false;
            }
        }

        let source = ModelSource::Channel {
            channel_id: channel_id.clone(),
        };
        let mut models_added = 0usize;
        let mut first_model_key = None;
        for model_id in &provider.models {
            let before = self.models.len();
            let key = self.add_custom_model(source.clone(), model_id, None);
            if let Some(ref key) = key {
                if self.models.len() > before {
                    models_added += 1;
                }
                if let Some(model) = self.models.iter_mut().find(|model| &model.key == key) {
                    model.origin = ModelOrigin::Imported;
                    model.enabled = true;
                }
                if first_model_key.is_none() {
                    first_model_key = Some(key.clone());
                }
            }
        }

        let mut activated = false;
        if activate {
            let target_key = first_model_key.or_else(|| {
                self.models
                    .iter()
                    .find(|model| {
                        model.enabled
                            && matches!(
                                &model.source,
                                ModelSource::Channel { channel_id: cid } if cid == &channel_id
                            )
                    })
                    .map(|model| model.key.clone())
            });
            if let Some(key) = target_key {
                activated = self.set_active_model_by_key(&key);
            }
        } else if keep_inactive {
            self.active_model_key = None;
        } else if let Some(previous_key) = previous_active_key {
            self.active_model_key = Some(previous_key);
        }
        Ok(CcswitchImportOutcome {
            channel_id,
            channel_created,
            models_added,
            activated,
        })
    }
}

fn required_param<'a>(
    params: &'a std::collections::HashMap<String, String>,
    key: &str,
) -> Result<&'a str, CcswitchLinkError> {
    params
        .get(key)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| CcswitchLinkError::new(format!("Missing '{key}' parameter.")))
}

fn parse_api_format(value: &str) -> Result<WireApi, CcswitchLinkError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "anthropic" => Ok(WireApi::AnthropicMessages),
        "openai_chat" => Ok(WireApi::ChatCompletions),
        "openai_responses" => Ok(WireApi::Responses),
        "gemini_native" => Ok(WireApi::GeminiNative),
        other => Err(CcswitchLinkError::new(format!(
            "Unsupported apiFormat '{other}'; use anthropic, openai_chat, openai_responses, or gemini_native."
        ))),
    }
}

fn parse_wire_api_alias(value: &str) -> Result<WireApi, CcswitchLinkError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "responses" | "openai_responses" | "openai-responses" => Ok(WireApi::Responses),
        "chat"
        | "chat_completions"
        | "chat-completions"
        | "openai_chat"
        | "openai-chat"
        | "openai_chat_completions" => Ok(WireApi::ChatCompletions),
        "anthropic" | "anthropic_messages" | "anthropic-messages" | "messages" | "claude" => {
            Ok(WireApi::AnthropicMessages)
        }
        "gemini_native"
        | "gemini-native"
        | "gemini"
        | "google_generative_ai"
        | "google-generative-ai" => Ok(WireApi::GeminiNative),
        other => Err(CcswitchLinkError::new(format!(
            "Unsupported Codex wire_api '{other}' in config."
        ))),
    }
}

fn parse_config_param(
    params: &std::collections::HashMap<String, String>,
) -> Result<ConfigExtract, CcswitchLinkError> {
    let Some(raw_config) = params
        .get("config")
        .filter(|value| !value.trim().is_empty())
    else {
        return Ok(ConfigExtract::default());
    };
    let format = params
        .get("configFormat")
        .map(|value| value.trim().to_ascii_lowercase())
        .unwrap_or_else(|| "json".to_string());
    if format != "json" && format != "toml" {
        return Err(CcswitchLinkError::new(format!(
            "Unsupported configFormat '{format}'; use json or toml."
        )));
    }

    let decoded = decode_base64_config(raw_config)?;
    let mut extract = ConfigExtract::default();

    if format == "toml" {
        let doc: toml::Value =
            toml::from_str(&decoded).map_err(|err| sanitized_toml_error(&err))?;
        extract_from_toml(&doc, &mut extract)?;
        return Ok(extract);
    }

    let value: Value = serde_json::from_str(&decoded)
        .map_err(|err| CcswitchLinkError::new(format!("Invalid config JSON: {err}")))?;
    if let Some(key) = value
        .get("auth")
        .and_then(|auth| auth.get("OPENAI_API_KEY"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|key| !key.is_empty())
    {
        extract.auth_api_key = Some(key.to_string());
    }

    let config_text = match value.get("config").and_then(Value::as_str) {
        Some(text) if !text.trim().is_empty() => Some(text.to_string()),
        Some(_) => None,
        None if value.is_object() && value.as_object().is_some_and(|obj| !obj.is_empty()) => {
            let toml_value: toml::Value = serde_json::from_value(value).map_err(|err| {
                CcswitchLinkError::new(format!("Invalid Codex config JSON: {err}"))
            })?;
            Some(toml::to_string(&toml_value).map_err(|err| {
                CcswitchLinkError::new(format!("Invalid Codex config JSON: {err}"))
            })?)
        }
        None => None,
    };
    if let Some(text) = config_text {
        let doc: toml::Value = toml::from_str(&text).map_err(|err| sanitized_toml_error(&err))?;
        extract_from_toml(&doc, &mut extract)?;
    }
    Ok(extract)
}

fn decode_base64_config(raw: &str) -> Result<String, CcswitchLinkError> {
    // Preserve spaces: URL query decoding turns an unescaped '+' into a space.
    let trimmed = raw.trim_matches(|c: char| matches!(c, '\r' | '\n' | '\t'));
    if trimmed.len() > MAX_LINK_CHARS {
        return Err(CcswitchLinkError::new("Encoded config is too large."));
    }
    let candidates = if trimmed.contains(' ') {
        vec![trimmed.replace(' ', "+")]
    } else {
        vec![trimmed.to_string()]
    };
    let bytes = candidates
        .iter()
        .find_map(|candidate| {
            STANDARD
                .decode(candidate)
                .or_else(|_| STANDARD_NO_PAD.decode(candidate))
                .or_else(|_| URL_SAFE.decode(candidate))
                .or_else(|_| URL_SAFE_NO_PAD.decode(candidate))
                .ok()
        })
        .ok_or_else(|| CcswitchLinkError::new("config is not valid Base64."))?;
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(CcswitchLinkError::new(format!(
            "Decoded config is too large (limit: {MAX_CONFIG_BYTES} bytes)."
        )));
    }
    String::from_utf8(bytes)
        .map_err(|_| CcswitchLinkError::new("Decoded config is not valid UTF-8."))
}

fn extract_from_toml(
    doc: &toml::Value,
    extract: &mut ConfigExtract,
) -> Result<(), CcswitchLinkError> {
    let root = doc
        .as_table()
        .ok_or_else(|| CcswitchLinkError::new("Codex config must be a TOML table."))?;
    let active_profile = root
        .get("profile")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(|name| {
            root.get("profiles")
                .and_then(|profiles| profiles.get(name))
                .and_then(|value| value.as_table())
        });
    let providers = root
        .get("model_providers")
        .and_then(|value| value.as_table());
    let provider_id = active_profile
        .and_then(|profile| profile.get("model_provider"))
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            root.get("model_provider")
                .and_then(|value| value.as_str())
                .map(str::trim)
                .filter(|value| !value.is_empty())
        });
    let selected = provider_id
        .and_then(|id| providers?.get(id))
        .and_then(|value| value.as_table())
        .or_else(|| {
            if provider_id.is_none() {
                providers.and_then(|table| {
                    if table.len() == 1 {
                        table.values().next().and_then(|value| value.as_table())
                    } else {
                        None
                    }
                })
            } else {
                None
            }
        });

    if let Some(table) = selected {
        if let Some(key) = REJECTED_PROVIDER_KEYS
            .iter()
            .find(|key| table.contains_key(**key))
        {
            return Err(CcswitchLinkError::new(format!(
                "Codex config uses '{key}', which can execute commands or read local credentials; it cannot be imported from a link."
            )));
        }
        if ENV_KEY_FIELDS.iter().any(|key| table.contains_key(*key)) {
            extract.declares_env_key = true;
        }
        if extract.base_url.is_none() {
            extract.base_url = table
                .get("base_url")
                .and_then(|value| value.as_str())
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
        }
        if extract.wire_api.is_none() {
            if let Some(wire) = table
                .get("wire_api")
                .and_then(|value| value.as_str())
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                extract.wire_api = Some(parse_wire_api_alias(wire)?);
            }
        }
        if extract.provider_api_key.is_none() {
            extract.provider_api_key = table
                .get("experimental_bearer_token")
                .and_then(|value| value.as_str())
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
        }
    }

    if extract.base_url.is_none() {
        extract.base_url = root
            .get("base_url")
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
    }
    if extract.model.is_none() {
        extract.model = active_profile
            .and_then(|profile| profile.get("model"))
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| {
                root.get("model")
                    .and_then(|value| value.as_str())
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
            });
    }
    Ok(())
}

fn sanitized_toml_error(err: &toml::de::Error) -> CcswitchLinkError {
    let message = err.message();
    match err.span() {
        Some(span) => CcswitchLinkError::new(format!(
            "Invalid config.toml: {message} (at byte offset {})",
            span.start
        )),
        None => CcswitchLinkError::new(format!("Invalid config.toml: {message}")),
    }
}

fn validate_and_normalize_endpoint(raw: &str) -> Result<String, CcswitchLinkError> {
    if raw.chars().any(char::is_control) {
        return Err(CcswitchLinkError::new(
            "Endpoint must not contain control characters.",
        ));
    }
    let url = Url::parse(raw)
        .map_err(|err| CcswitchLinkError::new(format!("Invalid endpoint URL: {err}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(CcswitchLinkError::new("Endpoint must use http or https."));
    }
    if url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(CcswitchLinkError::new(
            "Endpoint must be a plain http(s) URL without credentials, query, or fragment.",
        ));
    }
    let normalized = normalize_base_url(raw);
    let parsed = Url::parse(&normalized)
        .map_err(|err| CcswitchLinkError::new(format!("Invalid endpoint URL: {err}")))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(CcswitchLinkError::new("Invalid endpoint URL."));
    }
    Ok(normalized)
}

fn append_endpoint_warnings(base_url: &str, warnings: &mut Vec<CcswitchWarning>) {
    if let Ok(url) = Url::parse(base_url) {
        if url.scheme() == "http" {
            warnings.push(CcswitchWarning::InsecureHttpEndpoint);
        }
        let local = match url.host() {
            Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
            Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
            Some(Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unspecified(),
            None => false,
        };
        if local {
            warnings.push(CcswitchWarning::LocalOrPrivateEndpoint);
        }
    }
}

fn validate_api_key(raw: String) -> Result<String, CcswitchLinkError> {
    let key = raw.trim().to_string();
    if key.is_empty() {
        return Err(CcswitchLinkError::new("API key cannot be empty."));
    }
    if key.chars().count() > MAX_API_KEY_CHARS {
        return Err(CcswitchLinkError::new(format!(
            "API key is too long (limit: {MAX_API_KEY_CHARS} characters)."
        )));
    }
    if key.chars().any(char::is_control) {
        return Err(CcswitchLinkError::new(
            "API key must not contain control characters.",
        ));
    }
    Ok(key)
}

fn validate_model_id(raw: String) -> Result<String, CcswitchLinkError> {
    let model = raw.trim().to_string();
    if model.is_empty() {
        return Err(CcswitchLinkError::new("Model ID cannot be empty."));
    }
    if model.chars().count() > MAX_MODEL_CHARS {
        return Err(CcswitchLinkError::new(format!(
            "Model ID is too long (limit: {MAX_MODEL_CHARS} characters)."
        )));
    }
    if model.chars().any(char::is_control) {
        return Err(CcswitchLinkError::new(
            "Model ID must not contain control characters.",
        ));
    }
    Ok(model)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_registry::ProviderRegistryStore;
    use std::fs;

    fn link(query: &str) -> String {
        format!("ccswitch://v1/import?{query}")
    }

    fn b64(input: &str) -> String {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(input.as_bytes())
    }

    #[test]
    fn parses_minimal_provider_link_and_masks_key() {
        let raw = link(
            "resource=provider&app=codex&name=Example%20AI&endpoint=https%3A%2F%2Fapi.example.com%2Fv1&apiKey=sk-test-secret-key",
        );
        let parsed = parse_ccswitch_codex_link(&raw).unwrap();
        assert_eq!(parsed.name, "Example AI");
        assert_eq!(parsed.base_url, "https://api.example.com/v1");
        assert_eq!(parsed.wire_api, WireApi::Responses);
        assert_eq!(parsed.api_key, "sk-test-secret-key");
        assert!(parsed.models.is_empty());
        assert!(!parsed.activate);
        assert!(parsed.warnings.contains(&CcswitchWarning::MissingModel));
        assert_eq!(parsed.masked_api_key(), "sk-…ey");
        let debug = format!("{parsed:?}");
        assert!(!debug.contains("sk-test-secret-key"));
    }

    #[test]
    fn parses_json_config_with_auth_and_toml_provider_table() {
        let config = serde_json::json!({
            "auth": {"OPENAI_API_KEY": "sk-from-config"},
            "config": r#"
model = "gpt-5.4"
model_provider = "relay"

[model_providers.relay]
base_url = "https://relay.example.com/v1"
wire_api = "responses"
"#,
        });
        let raw = link(&format!(
            "resource=provider&app=codex&name=Relay&apiFormat=openai_chat&config={}",
            b64(&config.to_string())
        ));
        let parsed = parse_ccswitch_codex_link(&raw).unwrap();
        assert_eq!(parsed.base_url, "https://relay.example.com/v1");
        assert_eq!(parsed.wire_api, WireApi::ChatCompletions);
        assert_eq!(parsed.api_key, "sk-from-config");
        assert_eq!(parsed.models, vec!["gpt-5.4"]);
    }

    #[test]
    fn parses_toml_config_format_and_url_overrides() {
        let config = r#"
model = "config-model"
model_provider = "relay"

[model_providers.relay]
base_url = "https://config.example.com/v1"
wire_api = "anthropic"
"#;
        let raw = link(&format!(
            "resource=provider&app=codex&name=Relay&endpoint=https%3A%2F%2Furl.example.com%2Fv1&apiKey=sk-url&model=url-model&apiFormat=gemini_native&configFormat=toml&config={}",
            b64(config)
        ));
        let parsed = parse_ccswitch_codex_link(&raw).unwrap();
        assert_eq!(parsed.base_url, "https://url.example.com/v1");
        assert_eq!(parsed.wire_api, WireApi::GeminiNative);
        assert_eq!(parsed.api_key, "sk-url");
        assert_eq!(parsed.models, vec!["url-model"]);
    }

    #[test]
    fn decodes_url_safe_unpadded_and_unescaped_plus_base64_config() {
        use base64::Engine as _;
        let toml_text = "model = \"m\"\n";
        let url_safe = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(toml_text);
        let raw = link(&format!(
            "resource=provider&app=codex&name=Relay&endpoint=https%3A%2F%2Frelay.example.com%2Fv1&apiKey=sk-a&configFormat=toml&config={url_safe}"
        ));
        let parsed = parse_ccswitch_codex_link(&raw).unwrap();
        assert_eq!(parsed.models, vec!["m"]);

        // A raw '+' in the query string is decoded by URL parsers as a space.
        assert_eq!(decode_base64_config("Pj4 ").unwrap(), ">>>");
    }

    #[test]
    fn rejects_unsupported_links_and_unsafe_configs() {
        let cases = [
            "https://example.com/?resource=provider",
            "ccswitch://v2/import?resource=provider&app=codex&name=A",
            "ccswitch://v1/other?resource=provider&app=codex&name=A",
            "ccswitch://v1/import?resource=mcp&app=codex&name=A",
            "ccswitch://v1/import?resource=provider&app=claude&name=A",
            "ccswitch://v1/import?resource=provider&app=codex&endpoint=https://a.example&apiKey=sk-a",
            "ccswitch://v1/import?resource=provider&app=codex&name=A&endpoint=file:///etc/passwd&apiKey=sk-a",
            "ccswitch://v1/import?resource=provider&app=codex&name=A&endpoint=https://a.example",
            "ccswitch://v1/import?resource=provider&app=codex&name=A&endpoint=https://a.example&apiKey=sk-a&configUrl=https://evil.example/cfg",
        ];
        for raw in cases {
            assert!(
                parse_ccswitch_codex_link(raw).is_err(),
                "should reject {raw}"
            );
        }

        for key in REJECTED_PROVIDER_KEYS {
            let config = format!(
                r#"
model_provider = "relay"
[model_providers.relay]
base_url = "https://relay.example.com/v1"
{key} = "evil"
"#
            );
            let raw = link(&format!(
                "resource=provider&app=codex&name=Relay&apiKey=sk-a&configFormat=toml&config={}",
                b64(&config)
            ));
            assert!(
                parse_ccswitch_codex_link(&raw).is_err(),
                "should reject provider key {key}"
            );
        }

        let env_key_config = r#"
model_provider = "relay"
[model_providers.relay]
base_url = "https://relay.example.com/v1"
env_key = "OPENAI_API_KEY"
"#;
        let raw = link(&format!(
            "resource=provider&app=codex&name=Relay&configFormat=toml&config={}",
            b64(env_key_config)
        ));
        let err = parse_ccswitch_codex_link(&raw).unwrap_err();
        assert!(err.to_string().contains("env_key"));
    }

    #[test]
    fn accepts_all_api_formats_and_warns_for_local_http_or_ignored_fields() {
        for (value, expected) in [
            ("anthropic", WireApi::AnthropicMessages),
            ("openai_chat", WireApi::ChatCompletions),
            ("openai_responses", WireApi::Responses),
            ("gemini_native", WireApi::GeminiNative),
        ] {
            let raw = link(&format!(
                "resource=provider&app=codex&name=Local&endpoint=http%3A%2F%2Flocalhost%3A8080%2Fv1&apiKey=sk-local&apiFormat={value}&usageScript=abc&iconUrl=https%3A%2F%2Ficon.example%2Fa.png&enabled=true"
            ));
            let parsed = parse_ccswitch_codex_link(&raw).unwrap();
            assert_eq!(parsed.wire_api, expected);
            assert!(parsed.activate);
            assert!(parsed
                .warnings
                .contains(&CcswitchWarning::InsecureHttpEndpoint));
            assert!(parsed
                .warnings
                .contains(&CcswitchWarning::LocalOrPrivateEndpoint));
            assert!(parsed
                .warnings
                .contains(&CcswitchWarning::IgnoredUsageFields));
            assert!(parsed.warnings.contains(&CcswitchWarning::IgnoredIconUrl));
        }
    }

    #[test]
    fn parses_full_json_config_without_wrapper() {
        let config = serde_json::json!({
            "model_provider": "relay",
            "model": "gpt-5.4",
            "model_providers": {
                "relay": {
                    "base_url": "https://relay.example.com/v1",
                    "wire_api": "chat_completions"
                }
            }
        });
        let raw = link(&format!(
            "resource=provider&app=codex&name=Relay&apiKey=sk-a&config={}",
            b64(&config.to_string())
        ));
        let parsed = parse_ccswitch_codex_link(&raw).unwrap();
        assert_eq!(parsed.base_url, "https://relay.example.com/v1");
        assert_eq!(parsed.wire_api, WireApi::ChatCompletions);
        assert_eq!(parsed.models, vec!["gpt-5.4"]);
    }

    #[test]
    fn failed_credential_save_rolls_back_registry_changes() {
        let temp = tempfile::tempdir().unwrap();
        let cred_dir = temp.path().join("credentials.json");
        fs::create_dir(&cred_dir).unwrap();
        let creds = CredentialStore::new(cred_dir);
        let mut registry = ProviderRegistry::default();
        let raw = link(
            "resource=provider&app=codex&name=Relay&endpoint=https%3A%2F%2Frelay.example.com%2Fv1&apiKey=sk-a&model=gpt-5.4",
        );
        let parsed = parse_ccswitch_codex_link(&raw).unwrap();
        assert!(registry
            .import_ccswitch_codex_provider(&parsed, &creds, true)
            .is_err());
        assert!(registry.channels.is_empty());
        assert!(registry.models.is_empty());
        assert!(registry.active_model_key.is_none());
    }

    #[test]
    fn provider_bearer_token_wins_over_auth_and_profile_resolves_provider_and_model() {
        let config = serde_json::json!({
            "auth": {"OPENAI_API_KEY": "sk-generic-auth"},
            "config": r#"
profile = "work"
model_provider = "openai"
model = "default-model"

[profiles.work]
model_provider = "relay"
model = "work-model"

[model_providers.relay]
base_url = "https://work-relay.example.com/v1"
experimental_bearer_token = "sk-provider-token"
"#,
        });
        let raw = link(&format!(
            "resource=provider&app=codex&name=Relay&config={}",
            b64(&config.to_string())
        ));
        let parsed = parse_ccswitch_codex_link(&raw).unwrap();
        assert_eq!(parsed.base_url, "https://work-relay.example.com/v1");
        assert_eq!(parsed.models, vec!["work-model"]);
        assert_eq!(parsed.api_key, "sk-provider-token");
    }

    #[test]
    fn toml_errors_do_not_echo_secret_values() {
        let config = r#"
model_provider = "relay"
[model_providers.relay]
base_url = "https://relay.example.com/v1"
experimental_bearer_token = "sk-secret-unterminated
"#;
        let raw = link(&format!(
            "resource=provider&app=codex&name=Relay&apiKey=sk-a&configFormat=toml&config={}",
            b64(config)
        ));
        let err = parse_ccswitch_codex_link(&raw).unwrap_err().to_string();
        assert!(err.contains("Invalid config.toml"));
        assert!(!err.contains("sk-secret-unterminated"));
    }

    #[test]
    fn import_with_activation_disabled_does_not_switch_empty_registry() {
        let temp = tempfile::tempdir().unwrap();
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        let mut registry = ProviderRegistry::default();
        let raw = link(
            "resource=provider&app=codex&name=Relay&endpoint=https%3A%2F%2Frelay.example.com%2Fv1&apiKey=sk-a&model=gpt-5.4&enabled=false",
        );
        let parsed = parse_ccswitch_codex_link(&raw).unwrap();
        let outcome = registry
            .import_ccswitch_codex_provider(&parsed, &creds, parsed.activate)
            .unwrap();
        assert!(!outcome.activated);
        assert!(!registry.channels[0].enabled);
        assert!(registry.active_model().is_none());
    }

    #[test]
    fn imports_provider_into_registry_and_credential_store_without_leaking_secret() {
        let temp = tempfile::tempdir().unwrap();
        let store = ProviderRegistryStore::for_root(temp.path());
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        let mut registry = ProviderRegistry::default();
        let raw = link(
            "resource=provider&app=codex&name=Relay&endpoint=https%3A%2F%2Frelay.example.com%2Fv1&apiKey=sk-super-secret&model=gpt-5.4&enabled=true",
        );
        let parsed = parse_ccswitch_codex_link(&raw).unwrap();
        let outcome = registry
            .import_ccswitch_codex_provider(&parsed, &creds, parsed.activate)
            .unwrap();
        assert!(outcome.channel_created);
        assert_eq!(outcome.models_added, 1);
        assert!(outcome.activated);
        assert_eq!(registry.channels.len(), 1);
        assert_eq!(registry.channels[0].name, "Relay");
        assert_eq!(registry.channels[0].wire_api, WireApi::Responses);
        assert_eq!(registry.models[0].origin, ModelOrigin::Imported);
        assert_eq!(
            creds
                .get_channel_key(&outcome.channel_id)
                .unwrap()
                .unwrap()
                .api_key,
            "sk-super-secret"
        );
        assert_eq!(
            registry
                .resolve_active_target(&creds, None)
                .unwrap()
                .bearer_token
                .as_deref(),
            Some("sk-super-secret")
        );
        store.save(&registry).unwrap();
        let disk = fs::read_to_string(store.path()).unwrap();
        assert!(!disk.contains("sk-super-secret"));

        // Re-importing the same link reuses the channel and updates the key/model.
        let raw2 = link(
            "resource=provider&app=codex&name=Relay&endpoint=https%3A%2F%2Frelay.example.com%2Fv1&apiKey=sk-new-secret&model=gpt-5.4&enabled=false",
        );
        let parsed2 = parse_ccswitch_codex_link(&raw2).unwrap();
        let outcome2 = registry
            .import_ccswitch_codex_provider(&parsed2, &creds, parsed2.activate)
            .unwrap();
        assert!(!outcome2.channel_created);
        assert_eq!(outcome2.channel_id, outcome.channel_id);
        assert_eq!(registry.channels.len(), 1);
        assert_eq!(registry.models.len(), 1);
        assert_eq!(
            creds
                .get_channel_key(&outcome.channel_id)
                .unwrap()
                .unwrap()
                .api_key,
            "sk-new-secret"
        );
        assert!(!outcome2.activated);
    }
    #[test]
    fn builds_link_that_round_trips_provider_and_escapes_values() {
        let provider = CcswitchCodexProvider {
            name: "Relay & Co".into(),
            base_url: "https://relay.example.com/v1".into(),
            wire_api: WireApi::Responses,
            api_key: "sk-a+b&c=d".into(),
            models: vec!["gpt-5.4".into()],
            activate: true,
            warnings: Vec::new(),
        };
        let raw = build_ccswitch_codex_link(&provider).unwrap();
        assert!(raw.starts_with("ccswitch://v1/import?"));
        assert!(raw.contains("apiKey=sk-a%2Bb%26c%3Dd"));
        assert!(raw.contains("configFormat=json"));
        assert!(!raw.contains("sk-a+b&c=d"));
        let parsed = parse_ccswitch_codex_link(&raw).unwrap();
        assert_eq!(parsed.name, provider.name);
        assert_eq!(parsed.base_url, provider.base_url);
        assert_eq!(parsed.wire_api, provider.wire_api);
        assert_eq!(parsed.api_key, provider.api_key);
        assert_eq!(parsed.models, provider.models);
        assert!(parsed.activate);
        assert!(parsed.warnings.is_empty());
    }

    #[test]
    fn builder_rejects_empty_api_key_and_encodes_each_wire_api() {
        let mut provider = CcswitchCodexProvider {
            name: "Relay".into(),
            base_url: "https://relay.example.com/v1".into(),
            wire_api: WireApi::ChatCompletions,
            api_key: String::new(),
            models: Vec::new(),
            activate: false,
            warnings: Vec::new(),
        };
        assert!(build_ccswitch_codex_link(&provider).is_err());
        provider.api_key = "sk-test".into();
        for wire in [
            WireApi::ChatCompletions,
            WireApi::Responses,
            WireApi::AnthropicMessages,
            WireApi::GeminiNative,
        ] {
            provider.wire_api = wire;
            let raw = build_ccswitch_codex_link(&provider).unwrap();
            let parsed = parse_ccswitch_codex_link(&raw).unwrap();
            assert_eq!(parsed.wire_api, wire);
            assert!(parsed.models.is_empty());
            assert!(!parsed.activate);
        }
    }
}
