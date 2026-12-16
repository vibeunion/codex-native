//! Discovery and parsing of local Codex Desktop / CLI configuration (`config.toml` and `auth.json`).

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};
use url::Url;

const MAX_CONFIG_TOML_BYTES: usize = 1024 * 1024;
const MAX_AUTH_JSON_BYTES: usize = 256 * 1024;
const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexImportedConfig {
    pub provider_id: Option<String>,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub model: Option<String>,
    pub wire_api: Option<String>,
    pub source_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexDiscoveredProvider {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub wire_api: Option<String>,
    pub default_model: Option<String>,
    pub is_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexDiscoveredBundle {
    pub source_dir: PathBuf,
    pub active_provider: Option<String>,
    pub active_model: Option<String>,
    pub providers: Vec<CodexDiscoveredProvider>,
    pub oauth_account: Option<crate::auth::ParsedCodexAccount>,
}

impl CodexImportedConfig {
    pub fn has_importable_data(&self) -> bool {
        self.base_url.is_some() || self.api_key.is_some()
    }

    pub fn uses_responses_wire_api(&self) -> bool {
        self.wire_api
            .as_deref()
            .is_some_and(|wire| wire.eq_ignore_ascii_case("responses"))
    }

    pub fn endpoint_host(&self) -> Option<String> {
        let base = self.base_url.as_deref()?;
        let url = Url::parse(base).ok()?;
        let host = url.host_str()?;
        Some(match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        })
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CodexConfigFile {
    profile: Option<String>,
    model_provider: Option<String>,
    model: Option<String>,
    model_providers: HashMap<String, CodexProviderEntry>,
    profiles: HashMap<String, CodexProfileEntry>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CodexProfileEntry {
    model_provider: Option<String>,
    model: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CodexProviderEntry {
    name: Option<String>,
    base_url: Option<String>,
    env_key: Option<String>,
    experimental_bearer_token: Option<String>,
    requires_openai_auth: Option<bool>,
    wire_api: Option<String>,
}

pub fn default_codex_dir() -> Option<PathBuf> {
    resolve_codex_dir(
        std::env::var_os("CODEX_HOME").map(PathBuf::from),
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from),
    )
}

pub use cnx_protocol::paths::default_managed_data_dir;

fn resolve_codex_dir(codex_home: Option<PathBuf>, home_dir: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(dir) = codex_home.filter(|path| !path.as_os_str().is_empty()) {
        return Some(dir);
    }
    home_dir
        .filter(|path| !path.as_os_str().is_empty())
        .map(|home| home.join(".codex"))
}

pub fn discover_default() -> Result<Option<CodexImportedConfig>> {
    let Some(dir) = default_codex_dir() else {
        return Ok(None);
    };
    discover_in_dir(&dir)
}

pub fn discover_in_dir(dir: &Path) -> Result<Option<CodexImportedConfig>> {
    discover_in_dir_with_env(dir, |key| std::env::var(key).ok())
}

pub fn discover_in_dir_with_env<F>(dir: &Path, env_lookup: F) -> Result<Option<CodexImportedConfig>>
where
    F: Fn(&str) -> Option<String>,
{
    let config_path = dir.join("config.toml");
    let auth_path = dir.join("auth.json");
    let has_config = config_path.is_file();
    let has_auth = auth_path.is_file();
    if !has_config && !has_auth {
        return Ok(None);
    }

    let parsed_config = if has_config {
        let raw = read_capped_utf8(&config_path, MAX_CONFIG_TOML_BYTES)
            .with_context(|| format!("Failed to read {}", config_path.display()))?;
        toml::from_str::<CodexConfigFile>(&raw)
            .with_context(|| format!("Failed to parse {}", config_path.display()))?
    } else {
        CodexConfigFile::default()
    };

    let auth_object = if has_auth {
        let raw = read_capped_utf8(&auth_path, MAX_AUTH_JSON_BYTES)
            .with_context(|| format!("Failed to read {}", auth_path.display()))?;
        let parsed: Value = serde_json::from_str(&raw)
            .with_context(|| format!("Failed to parse {}", auth_path.display()))?;
        let Some(object) = parsed.as_object() else {
            bail!("{} must contain a JSON object", auth_path.display());
        };
        Some(object.clone())
    } else {
        None
    };

    let active_profile = non_empty(parsed_config.profile.as_deref())
        .and_then(|name| parsed_config.profiles.get(&name));

    let model = active_profile
        .and_then(|profile| non_empty(profile.model.as_deref()))
        .or_else(|| non_empty(parsed_config.model.as_deref()));

    let provider_id = active_profile
        .and_then(|profile| non_empty(profile.model_provider.as_deref()))
        .or_else(|| non_empty(parsed_config.model_provider.as_deref()));

    let provider_key = provider_id.as_deref().unwrap_or("openai");
    let provider_entry = parsed_config.model_providers.get(provider_key);

    let wire_api = provider_entry.and_then(|entry| non_empty(entry.wire_api.as_deref()));

    let openai_auth_key = auth_object
        .as_ref()
        .and_then(|obj| obj.get("OPENAI_API_KEY"))
        .and_then(Value::as_str)
        .and_then(|value| non_empty(Some(value)));

    let api_key = provider_entry
        .and_then(|entry| non_empty(entry.experimental_bearer_token.as_deref()))
        .or_else(|| {
            let entry = provider_entry?;
            if entry.requires_openai_auth == Some(true) {
                return None;
            }
            let env_key = non_empty(entry.env_key.as_deref())?;
            auth_object
                .as_ref()
                .and_then(|obj| obj.get(&env_key))
                .and_then(Value::as_str)
                .and_then(|value| non_empty(Some(value)))
                .or_else(|| env_lookup(&env_key).and_then(|value| non_empty(Some(&value))))
        })
        .or(openai_auth_key);

    let explicit_base_url = provider_entry.and_then(|entry| non_empty(entry.base_url.as_deref()));
    let base_url = match explicit_base_url {
        Some(raw) => {
            validate_base_url(&raw)?;
            Some(raw)
        }
        None if provider_key == "openai" && api_key.is_some() => {
            Some(DEFAULT_OPENAI_BASE_URL.to_owned())
        }
        None => None,
    };

    let imported = CodexImportedConfig {
        provider_id,
        base_url,
        api_key,
        model,
        wire_api,
        source_dir: dir.to_path_buf(),
    };
    if !imported.has_importable_data() && imported.model.is_none() {
        return Ok(None);
    }
    Ok(Some(imported))
}

pub fn discover_all_default() -> Result<Option<CodexDiscoveredBundle>> {
    let Some(dir) = default_codex_dir() else {
        return Ok(None);
    };
    discover_all_in_dir(&dir)
}

pub fn discover_all_in_dir(dir: &Path) -> Result<Option<CodexDiscoveredBundle>> {
    discover_all_in_dir_with_env(dir, |key| std::env::var(key).ok())
}

pub fn discover_all_in_dir_with_env<F>(
    dir: &Path,
    env_lookup: F,
) -> Result<Option<CodexDiscoveredBundle>>
where
    F: Fn(&str) -> Option<String>,
{
    let config_path = dir.join("config.toml");
    let auth_path = dir.join("auth.json");
    let has_config = config_path.is_file();
    let has_auth = auth_path.is_file();
    if !has_config && !has_auth {
        return Ok(None);
    }

    let parsed_config = if has_config {
        let raw = read_capped_utf8(&config_path, MAX_CONFIG_TOML_BYTES)
            .with_context(|| format!("Failed to read {}", config_path.display()))?;
        toml::from_str::<CodexConfigFile>(&raw)
            .with_context(|| format!("Failed to parse {}", config_path.display()))?
    } else {
        CodexConfigFile::default()
    };

    let (auth_object, oauth_account) = if has_auth {
        let raw = read_capped_utf8(&auth_path, MAX_AUTH_JSON_BYTES)
            .with_context(|| format!("Failed to read {}", auth_path.display()))?;
        let parsed: Value = serde_json::from_str(&raw)
            .with_context(|| format!("Failed to parse {}", auth_path.display()))?;
        let Some(object) = parsed.as_object() else {
            bail!("{} must contain a JSON object", auth_path.display());
        };
        let oauth = crate::auth::parse_codex_auth_json(&raw)
            .ok()
            .filter(|acct| acct.access_token.is_some());
        (Some(object.clone()), oauth)
    } else {
        (None, None)
    };

    let active_profile = non_empty(parsed_config.profile.as_deref())
        .and_then(|name| parsed_config.profiles.get(&name));
    let active_model = active_profile
        .and_then(|profile| non_empty(profile.model.as_deref()))
        .or_else(|| non_empty(parsed_config.model.as_deref()));
    let active_provider = active_profile
        .and_then(|profile| non_empty(profile.model_provider.as_deref()))
        .or_else(|| non_empty(parsed_config.model_provider.as_deref()));

    let mut profile_models: HashMap<String, String> = HashMap::new();
    for profile in parsed_config.profiles.values() {
        if let (Some(pid), Some(m)) = (
            non_empty(profile.model_provider.as_deref()),
            non_empty(profile.model.as_deref()),
        ) {
            profile_models.entry(pid).or_insert(m);
        }
    }
    if let (Some(pid), Some(m)) = (&active_provider, &active_model) {
        profile_models.insert(pid.clone(), m.clone());
    }

    let openai_auth_key = auth_object
        .as_ref()
        .and_then(|obj| obj.get("OPENAI_API_KEY"))
        .and_then(Value::as_str)
        .and_then(|value| non_empty(Some(value)));

    let mut providers = Vec::new();
    let mut keys: Vec<_> = parsed_config.model_providers.keys().cloned().collect();
    keys.sort();
    for key in keys {
        let Some(entry) = parsed_config.model_providers.get(&key) else {
            continue;
        };
        let explicit_base = non_empty(entry.base_url.as_deref());
        let base_url = match explicit_base {
            Some(raw) => {
                if validate_base_url(&raw).is_err() {
                    continue;
                }
                raw
            }
            None if key == "openai" => DEFAULT_OPENAI_BASE_URL.to_owned(),
            None => continue,
        };
        let resolved_key = non_empty(entry.experimental_bearer_token.as_deref())
            .or_else(|| {
                if entry.requires_openai_auth == Some(true) {
                    return None;
                }
                let env_key = non_empty(entry.env_key.as_deref())?;
                auth_object
                    .as_ref()
                    .and_then(|obj| obj.get(&env_key))
                    .and_then(Value::as_str)
                    .and_then(|value| non_empty(Some(value)))
                    .or_else(|| env_lookup(&env_key).and_then(|value| non_empty(Some(&value))))
            })
            .or_else(|| {
                if entry.requires_openai_auth == Some(true) || key == "openai" {
                    openai_auth_key.clone()
                } else {
                    None
                }
            });
        let is_active = active_provider.as_deref() == Some(key.as_str());
        let default_model = profile_models
            .get(&key)
            .cloned()
            .or_else(|| is_active.then(|| active_model.clone()).flatten());
        let name = non_empty(entry.name.as_deref()).unwrap_or_else(|| key.clone());
        providers.push(CodexDiscoveredProvider {
            id: key,
            name,
            base_url,
            api_key: resolved_key,
            wire_api: non_empty(entry.wire_api.as_deref()),
            default_model,
            is_active,
        });
    }

    if !providers.iter().any(|p| p.id == "openai") {
        if let Some(ref key) = openai_auth_key {
            let is_active = active_provider.as_deref().is_none_or(|p| p == "openai");
            providers.push(CodexDiscoveredProvider {
                id: "openai".into(),
                name: "OpenAI".into(),
                base_url: DEFAULT_OPENAI_BASE_URL.into(),
                api_key: Some(key.clone()),
                wire_api: Some("responses".into()),
                default_model: if is_active {
                    active_model.clone()
                } else {
                    None
                },
                is_active,
            });
        }
    }

    if providers.is_empty() && oauth_account.is_none() {
        return Ok(None);
    }

    Ok(Some(CodexDiscoveredBundle {
        source_dir: dir.to_path_buf(),
        active_provider,
        active_model,
        providers,
        oauth_account,
    }))
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|trimmed| !trimmed.is_empty())
        .map(str::to_owned)
}

fn read_capped_utf8(path: &Path, max_bytes: usize) -> Result<String> {
    let metadata = fs::metadata(path)?;
    if metadata.len() > max_bytes as u64 {
        bail!(
            "{} exceeds maximum allowed size ({max_bytes} bytes)",
            path.display()
        );
    }
    let file = File::open(path)?;
    let mut bytes = Vec::new();
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() > max_bytes {
        bail!(
            "{} exceeds maximum allowed size ({max_bytes} bytes)",
            path.display()
        );
    }
    String::from_utf8(bytes).with_context(|| format!("{} is not valid UTF-8", path.display()))
}

fn validate_base_url(raw: &str) -> Result<()> {
    let url = Url::parse(raw).context("Codex provider base_url is invalid")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        bail!("Codex provider base_url must be an HTTP(S) URL without credentials, query, or fragment");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_custom_provider_with_openai_auth_and_responses_wire_api() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join("config.toml"),
            r#"
model_provider = "custom"
model = "gpt-6.2-astra"

[model_providers.custom]
wire_api = "responses"
requires_openai_auth = true
base_url = "https://relay.example.com/v1"
"#,
        )
        .unwrap();
        fs::write(
            temp.path().join("auth.json"),
            r#"{"OPENAI_API_KEY": "sk-codex-custom-test"}"#,
        )
        .unwrap();

        let imported = discover_in_dir_with_env(temp.path(), |_| None)
            .unwrap()
            .expect("expected config");
        assert_eq!(imported.provider_id.as_deref(), Some("custom"));
        assert_eq!(
            imported.base_url.as_deref(),
            Some("https://relay.example.com/v1")
        );
        assert_eq!(imported.api_key.as_deref(), Some("sk-codex-custom-test"));
        assert_eq!(imported.model.as_deref(), Some("gpt-6.2-astra"));
        assert_eq!(imported.wire_api.as_deref(), Some("responses"));
        assert!(imported.uses_responses_wire_api());
        assert!(imported.has_importable_data());
        assert_eq!(
            imported.endpoint_host().as_deref(),
            Some("relay.example.com")
        );
    }

    #[test]
    fn default_openai_provider_uses_standard_base_url_when_key_present() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join("auth.json"),
            r#"{"OPENAI_API_KEY": "sk-openai-direct"}"#,
        )
        .unwrap();

        let imported = discover_in_dir_with_env(temp.path(), |_| None)
            .unwrap()
            .expect("expected default openai config");
        assert_eq!(imported.provider_id, None);
        assert_eq!(
            imported.base_url.as_deref(),
            Some("https://api.openai.com/v1")
        );
        assert_eq!(imported.api_key.as_deref(), Some("sk-openai-direct"));
        assert!(!imported.uses_responses_wire_api());
    }

    #[test]
    fn active_profile_overrides_top_level_provider_and_model() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join("config.toml"),
            r#"
profile = "work"
model_provider = "openai"
model = "default-model"

[profiles.work]
model_provider = "relay"
model = "work-model"

[model_providers.relay]
base_url = "https://work-relay.example.com:8443/v1"
experimental_bearer_token = "bearer-from-profile"
"#,
        )
        .unwrap();
        fs::write(
            temp.path().join("auth.json"),
            r#"{"OPENAI_API_KEY": "ignored-when-bearer-present"}"#,
        )
        .unwrap();

        let imported = discover_in_dir_with_env(temp.path(), |_| None)
            .unwrap()
            .expect("expected profiled config");
        assert_eq!(imported.provider_id.as_deref(), Some("relay"));
        assert_eq!(imported.model.as_deref(), Some("work-model"));
        assert_eq!(imported.api_key.as_deref(), Some("bearer-from-profile"));
        assert_eq!(
            imported.endpoint_host().as_deref(),
            Some("work-relay.example.com:8443")
        );
    }

    #[test]
    fn env_key_resolves_from_auth_json_or_env_lookup_when_not_openai_auth() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join("config.toml"),
            r#"
model_provider = "azure"

[model_providers.azure]
base_url = "https://azure.example.com/v1"
env_key = "CUSTOM_PROVIDER_KEY"
"#,
        )
        .unwrap();

        let imported = discover_in_dir_with_env(temp.path(), |key| {
            (key == "CUSTOM_PROVIDER_KEY").then(|| "sk-from-env-closure".into())
        })
        .unwrap()
        .expect("expected env_key config");
        assert_eq!(imported.api_key.as_deref(), Some("sk-from-env-closure"));

        // auth.json entry for env_key takes precedence over env lookup.
        fs::write(
            temp.path().join("auth.json"),
            r#"{"CUSTOM_PROVIDER_KEY": "sk-from-auth-json"}"#,
        )
        .unwrap();
        let imported = discover_in_dir_with_env(temp.path(), |_| Some("sk-from-env".into()))
            .unwrap()
            .expect("expected auth.json env_key config");
        assert_eq!(imported.api_key.as_deref(), Some("sk-from-auth-json"));
    }

    #[test]
    fn chatgpt_oauth_only_auth_json_without_api_key_is_ignored() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join("auth.json"),
            r#"{"OPENAI_API_KEY": null, "tokens": {"access_token": "oauth-jwt-token"}}"#,
        )
        .unwrap();

        let imported = discover_in_dir_with_env(temp.path(), |_| None).unwrap();
        assert_eq!(imported, None);
    }

    #[test]
    fn rejects_invalid_base_url_and_oversized_files() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join("config.toml"),
            r#"
model_provider = "bad"
[model_providers.bad]
base_url = "https://user:pass@bad.example.com/v1"
"#,
        )
        .unwrap();
        assert!(discover_in_dir_with_env(temp.path(), |_| None).is_err());

        let oversized = "x".repeat(MAX_CONFIG_TOML_BYTES + 16);
        fs::write(temp.path().join("config.toml"), oversized).unwrap();
        assert!(discover_in_dir_with_env(temp.path(), |_| None).is_err());
    }

    #[test]
    fn missing_directory_returns_none() {
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("does-not-exist");
        assert_eq!(discover_in_dir_with_env(&missing, |_| None).unwrap(), None);
    }

    #[test]
    fn codex_dir_resolution_prefers_explicit_codex_home() {
        let temp = tempfile::tempdir().unwrap();
        let custom = temp.path().join("custom-codex");
        let home = temp.path().join("home");
        assert_eq!(
            resolve_codex_dir(Some(custom.clone()), Some(home.clone())),
            Some(custom)
        );
        assert_eq!(
            resolve_codex_dir(Some(PathBuf::new()), Some(home.clone())),
            Some(home.join(".codex"))
        );
        assert_eq!(resolve_codex_dir(None, None), None);
    }

    #[test]
    fn discovers_all_providers_and_oauth_account_from_codex_dir() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join("config.toml"),
            r#"
model_provider = "relay_a"
model = "gpt-5.4"

[model_providers.relay_a]
name = "Relay A"
base_url = "https://relay-a.example.com/v1"
wire_api = "responses"
requires_openai_auth = true

[model_providers.deepseek]
name = "DeepSeek"
base_url = "https://api.deepseek.com/v1"
env_key = "DEEPSEEK_API_KEY"
wire_api = "chat_completions"

[profiles.coding]
model_provider = "deepseek"
model = "deepseek-chat"
"#,
        )
        .unwrap();
        fs::write(
            temp.path().join("auth.json"),
            r#"{
                "OPENAI_API_KEY": "sk-openai-shared",
                "DEEPSEEK_API_KEY": "sk-ds-secret",
                "tokens": {
                    "access_token": "oauth-access-jwt",
                    "refresh_token": "oauth-refresh",
                    "account_id": "acct-99"
                }
            }"#,
        )
        .unwrap();

        let bundle = discover_all_in_dir_with_env(temp.path(), |_| None)
            .unwrap()
            .expect("expected bundle");
        assert_eq!(bundle.active_provider.as_deref(), Some("relay_a"));
        assert_eq!(bundle.active_model.as_deref(), Some("gpt-5.4"));
        assert_eq!(bundle.providers.len(), 3);

        let ds = bundle
            .providers
            .iter()
            .find(|p| p.id == "deepseek")
            .unwrap();
        assert_eq!(ds.name, "DeepSeek");
        assert_eq!(ds.api_key.as_deref(), Some("sk-ds-secret"));
        assert_eq!(ds.default_model.as_deref(), Some("deepseek-chat"));
        assert!(!ds.is_active);

        let relay = bundle.providers.iter().find(|p| p.id == "relay_a").unwrap();
        assert_eq!(relay.api_key.as_deref(), Some("sk-openai-shared"));
        assert_eq!(relay.wire_api.as_deref(), Some("responses"));
        assert!(relay.is_active);

        let oauth = bundle.oauth_account.expect("expected oauth account");
        assert_eq!(oauth.access_token.as_deref(), Some("oauth-access-jwt"));
        assert_eq!(oauth.account_id.as_deref(), Some("acct-99"));
    }

    #[test]
    fn loads_shell_environment_policy_and_model_catalog_from_codex_dir() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("model-catalogs")).unwrap();
        fs::write(
            temp.path().join("config.toml"),
            r#"
model_catalog_json = "model-catalogs/custom.json"

[shell_environment_policy]
inherit = "all"
set = { CARGO_TARGET_DIR = "/Volumes/space/cargo-target", FOO = "bar" }
exclude = ["AWS_SECRET_ACCESS_KEY"]
"#,
        )
        .unwrap();
        fs::write(
            temp.path().join("model-catalogs/custom.json"),
            r#"{
                "models": [
                    {
                        "slug": "gpt-6.2-astra",
                        "display_name": "GPT-6.2 Astra",
                        "description": "Flagship model",
                        "context_window": 272000,
                        "max_context_window": 872000,
                        "default_reasoning_level": "high",
                        "supported_reasoning_levels": [{"effort": "low"}, {"effort": "high"}],
                        "visibility": "list",
                        "priority": 100
                    },
                    {
                        "slug": "hidden-beta",
                        "display_name": "Hidden Beta",
                        "context_window": 128000,
                        "visibility": "hide",
                        "priority": 10
                    }
                ]
            }"#,
        )
        .unwrap();

        let policy = load_shell_environment_policy(temp.path());
        assert_eq!(policy.inherit.as_deref(), Some("all"));
        assert_eq!(
            policy.set.get("CARGO_TARGET_DIR").map(String::as_str),
            Some("/Volumes/space/cargo-target")
        );
        assert_eq!(policy.exclude, vec!["AWS_SECRET_ACCESS_KEY"]);

        let catalog = load_model_catalog(temp.path());
        assert_eq!(catalog.len(), 2);
        assert_eq!(catalog[0].slug, "gpt-6.2-astra");
        assert_eq!(catalog[0].display_name, "GPT-6.2 Astra");
        assert_eq!(catalog[0].context_window, Some(272_000));
        assert_eq!(catalog[0].default_reasoning_level.as_deref(), Some("high"));
        assert_eq!(catalog[0].supported_reasoning_levels, vec!["low", "high"]);
    }

    #[test]
    fn shell_environment_policy_resolves_inherit_exclude_include_and_set() {
        let base = vec![
            ("PATH".into(), "/usr/bin".into()),
            ("HOME".into(), "/Users/dev".into()),
            ("AWS_SECRET_ACCESS_KEY".into(), "top-secret".into()),
            ("CUSTOM_TOKEN".into(), "tok-123".into()),
            ("APP_MODE".into(), "prod".into()),
        ];

        // 1. inherit = "none" keeps nothing except `set`
        let none_policy = CodexShellEnvPolicy {
            inherit: Some("none".into()),
            set: HashMap::from([("FOO".into(), "bar".into())]),
            include_only: Vec::new(),
            exclude: Vec::new(),
        };
        let resolved = none_policy.resolve_env(base.clone());
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved.get("FOO").map(String::as_str), Some("bar"));

        // 2. inherit = "core" keeps PATH/HOME, drops APP_MODE/CUSTOM_TOKEN
        let core_policy = CodexShellEnvPolicy {
            inherit: Some("core".into()),
            set: HashMap::new(),
            include_only: Vec::new(),
            exclude: Vec::new(),
        };
        let resolved_core = core_policy.resolve_env(base.clone());
        assert_eq!(
            resolved_core.get("PATH").map(String::as_str),
            Some("/usr/bin")
        );
        assert_eq!(
            resolved_core.get("HOME").map(String::as_str),
            Some("/Users/dev")
        );
        assert!(!resolved_core.contains_key("APP_MODE"));
        assert!(!resolved_core.contains_key("CUSTOM_TOKEN"));

        // 3. exclude wildcard + include_only wildcard + set override
        let filtered_policy = CodexShellEnvPolicy {
            inherit: Some("all".into()),
            set: HashMap::from([("AWS_SECRET_ACCESS_KEY".into(), "explicit-override".into())]),
            include_only: vec!["path".into(), "*_token".into(), "APP_*".into()],
            exclude: vec!["*_TOKEN".into(), "*SECRET*".into()],
        };
        let resolved_filtered = filtered_policy.resolve_env(base);
        assert_eq!(
            resolved_filtered.get("PATH").map(String::as_str),
            Some("/usr/bin")
        );
        assert_eq!(
            resolved_filtered.get("APP_MODE").map(String::as_str),
            Some("prod")
        );
        assert!(!resolved_filtered.contains_key("HOME"));
        assert!(!resolved_filtered.contains_key("CUSTOM_TOKEN"));
        // `set` is applied unconditionally even if excluded
        assert_eq!(
            resolved_filtered
                .get("AWS_SECRET_ACCESS_KEY")
                .map(String::as_str),
            Some("explicit-override")
        );
    }
}

const MAX_MODEL_CATALOG_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CodexShellEnvPolicy {
    pub inherit: Option<String>,
    pub set: HashMap<String, String>,
    pub include_only: Vec<String>,
    pub exclude: Vec<String>,
}

const CORE_SHELL_ENV_VARS: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TERM",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TMPDIR",
    "TMP",
    "TEMP",
    "SYSTEMROOT",
    "COMSPEC",
    "WINDIR",
    "PATHEXT",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "PWD",
    "SHLVL",
];

/// Case-insensitive glob matching supporting `*` and `?` wildcards for environment variable names.
pub fn env_pattern_matches(pattern: &str, key: &str) -> bool {
    let p: Vec<char> = pattern.trim().to_ascii_lowercase().chars().collect();
    let k: Vec<char> = key.to_ascii_lowercase().chars().collect();
    if p.is_empty() {
        return false;
    }
    let (mut pi, mut ki) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;
    while ki < k.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == k[ki]) {
            pi += 1;
            ki += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ki;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ki = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

impl CodexShellEnvPolicy {
    pub fn is_default(&self) -> bool {
        self.inherit.is_none()
            && self.set.is_empty()
            && self.include_only.is_empty()
            && self.exclude.is_empty()
    }

    pub fn resolve_env<I>(&self, base_env: I) -> HashMap<String, String>
    where
        I: IntoIterator<Item = (String, String)>,
    {
        let inherit_mode = self
            .inherit
            .as_deref()
            .map(str::trim)
            .unwrap_or("all")
            .to_ascii_lowercase();

        let mut env: HashMap<String, String> = match inherit_mode.as_str() {
            "none" => HashMap::new(),
            "core" => base_env
                .into_iter()
                .filter(|(k, _)| {
                    CORE_SHELL_ENV_VARS
                        .iter()
                        .any(|core| core.eq_ignore_ascii_case(k))
                })
                .collect(),
            _ => base_env.into_iter().collect(),
        };

        if !self.exclude.is_empty() {
            env.retain(|k, _| !self.exclude.iter().any(|pat| env_pattern_matches(pat, k)));
        }

        if !self.include_only.is_empty() {
            env.retain(|k, _| {
                self.include_only
                    .iter()
                    .any(|pat| env_pattern_matches(pat, k))
            });
        }

        for (k, v) in &self.set {
            env.insert(k.clone(), v.clone());
        }

        env
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CodexModelCatalogEntry {
    pub slug: String,
    pub display_name: String,
    pub description: String,
    pub context_window: Option<usize>,
    pub max_context_window: Option<usize>,
    pub default_reasoning_level: Option<String>,
    pub supported_reasoning_levels: Vec<String>,
    pub visibility: Option<String>,
    pub priority: Option<i64>,
    #[serde(default)]
    pub input_modalities: Vec<String>,
    #[serde(default)]
    pub supports_vision: Option<bool>,
}

pub fn load_shell_environment_policy(codex_home: &Path) -> CodexShellEnvPolicy {
    let Ok(raw) = read_capped_utf8(&codex_home.join("config.toml"), MAX_CONFIG_TOML_BYTES) else {
        return CodexShellEnvPolicy::default();
    };
    let Ok(doc) = toml::from_str::<toml::Value>(&raw) else {
        return CodexShellEnvPolicy::default();
    };
    let Some(tbl) = doc
        .get("shell_environment_policy")
        .and_then(|v| v.as_table())
    else {
        return CodexShellEnvPolicy::default();
    };

    let string_vec = |key: &str| -> Vec<String> {
        tbl.get(key)
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };

    let mut set = HashMap::new();
    if let Some(set_tbl) = tbl.get("set").and_then(|v| v.as_table()) {
        for (k, v) in set_tbl {
            if let Some(s) = v.as_str() {
                set.insert(k.clone(), s.to_string());
            }
        }
    }

    CodexShellEnvPolicy {
        inherit: tbl
            .get("inherit")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        set,
        include_only: string_vec("include_only"),
        exclude: string_vec("exclude"),
    }
}

pub fn load_default_shell_environment_policy() -> CodexShellEnvPolicy {
    let Some(dir) = default_codex_dir() else {
        return CodexShellEnvPolicy::default();
    };
    load_shell_environment_policy(&dir)
}

pub fn load_model_catalog(codex_home: &Path) -> Vec<CodexModelCatalogEntry> {
    let Ok(raw_cfg) = read_capped_utf8(&codex_home.join("config.toml"), MAX_CONFIG_TOML_BYTES)
    else {
        return Vec::new();
    };
    let Ok(doc) = toml::from_str::<toml::Value>(&raw_cfg) else {
        return Vec::new();
    };
    let Some(rel_or_abs) = doc
        .get("model_catalog_json")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Vec::new();
    };

    let catalog_path = {
        let p = PathBuf::from(rel_or_abs);
        if p.is_relative() {
            codex_home.join(p)
        } else {
            p
        }
    };
    let Ok(raw_json) = read_capped_utf8(&catalog_path, MAX_MODEL_CATALOG_BYTES) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&raw_json) else {
        return Vec::new();
    };
    let Some(models_arr) = parsed.get("models").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in models_arr {
        let Some(slug) = item
            .get("slug")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            continue;
        };
        let display_name = item
            .get("display_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| slug.clone());
        let description = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let context_window = item
            .get("context_window")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok());
        let max_context_window = item
            .get("max_context_window")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok());
        let default_reasoning_level = item
            .get("default_reasoning_level")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let supported_reasoning_levels = item
            .get("supported_reasoning_levels")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|lvl| {
                        lvl.get("effort")
                            .and_then(Value::as_str)
                            .or_else(|| lvl.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let visibility = item
            .get("visibility")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let priority = item.get("priority").and_then(Value::as_i64);
        let input_modalities: Vec<String> = item
            .get("input_modalities")
            .or_else(|| item.get("modalities"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let supports_vision = item
            .get("supports_vision")
            .and_then(Value::as_bool)
            .or_else(|| {
                item.get("capabilities")
                    .and_then(|c| c.get("vision"))
                    .and_then(Value::as_bool)
            })
            .or_else(|| {
                (!input_modalities.is_empty()).then(|| {
                    input_modalities.iter().any(|m| {
                        matches!(
                            m.to_ascii_lowercase().as_str(),
                            "image" | "images" | "vision" | "multimodal"
                        )
                    })
                })
            });

        out.push(CodexModelCatalogEntry {
            slug,
            display_name,
            description,
            context_window,
            max_context_window,
            default_reasoning_level,
            supported_reasoning_levels,
            visibility,
            priority,
            input_modalities,
            supports_vision,
        });
    }

    out.sort_by(|a, b| {
        b.priority
            .unwrap_or(0)
            .cmp(&a.priority.unwrap_or(0))
            .then_with(|| a.slug.cmp(&b.slug))
    });
    out
}

pub fn load_default_model_catalog() -> Vec<CodexModelCatalogEntry> {
    let Some(dir) = default_codex_dir() else {
        return Vec::new();
    };
    load_model_catalog(&dir)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodexProfileSpec {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_policy: Option<String>,
    #[serde(default)]
    pub is_active: bool,
}

pub fn list_codex_profiles(codex_home: &Path) -> Vec<CodexProfileSpec> {
    let Ok(raw_cfg) = read_capped_utf8(&codex_home.join("config.toml"), MAX_CONFIG_TOML_BYTES)
    else {
        return Vec::new();
    };
    let Ok(doc) = toml::from_str::<toml::Value>(&raw_cfg) else {
        return Vec::new();
    };
    let active_name = doc
        .get("profile")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let Some(profiles_table) = doc.get("profiles").and_then(|v| v.as_table()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (name, val) in profiles_table {
        let Some(tbl) = val.as_table() else {
            continue;
        };
        let opt_str = |k: &str| {
            tbl.get(k)
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let reasoning_effort =
            opt_str("model_reasoning_effort").or_else(|| opt_str("reasoning_effort"));
        out.push(CodexProfileSpec {
            name: name.clone(),
            model: opt_str("model"),
            model_provider: opt_str("model_provider"),
            reasoning_effort,
            sandbox_mode: opt_str("sandbox_mode"),
            approval_policy: opt_str("approval_policy"),
            is_active: active_name.as_deref() == Some(name.as_str()),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn list_default_codex_profiles() -> Vec<CodexProfileSpec> {
    let Some(dir) = default_codex_dir() else {
        return Vec::new();
    };
    list_codex_profiles(&dir)
}

/// Upserts `[profiles.<name>]` in `<codex_home>/config.toml` while preserving existing
/// unrelated settings, providers, MCP servers, and feature flags.
pub fn write_codex_profile(
    codex_home: &Path,
    spec: &CodexProfileSpec,
    set_active: bool,
) -> Result<PathBuf> {
    let name = spec.name.trim();
    anyhow::ensure!(!name.is_empty(), "Codex profile name cannot be empty");
    std::fs::create_dir_all(codex_home)?;
    let cfg_path = codex_home.join("config.toml");

    let mut root: toml::map::Map<String, toml::Value> = if cfg_path.exists() {
        let raw = std::fs::read_to_string(&cfg_path)?;
        toml::from_str::<toml::Value>(&raw)
            .context("Existing config.toml contains invalid TOML; refusing to overwrite")?
            .as_table()
            .cloned()
            .context("Existing config.toml root must be a TOML table")?
    } else {
        toml::map::Map::new()
    };

    if set_active {
        root.insert("profile".to_string(), toml::Value::String(name.to_string()));
    }

    let profiles_entry = root
        .entry("profiles".to_string())
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
    if !profiles_entry.is_table() {
        *profiles_entry = toml::Value::Table(toml::map::Map::new());
    }
    if let Some(profiles_tbl) = profiles_entry.as_table_mut() {
        let mut entry = profiles_tbl
            .get(name)
            .and_then(|v| v.as_table().cloned())
            .unwrap_or_default();
        if let Some(m) = spec
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            entry.insert("model".into(), toml::Value::String(m.to_string()));
        }
        if let Some(p) = spec
            .model_provider
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            entry.insert("model_provider".into(), toml::Value::String(p.to_string()));
        }
        if let Some(r) = spec
            .reasoning_effort
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            entry.insert(
                "model_reasoning_effort".into(),
                toml::Value::String(r.to_string()),
            );
        }
        if let Some(s) = spec
            .sandbox_mode
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            entry.insert("sandbox_mode".into(), toml::Value::String(s.to_string()));
        }
        if let Some(a) = spec
            .approval_policy
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            entry.insert("approval_policy".into(), toml::Value::String(a.to_string()));
        }
        profiles_tbl.insert(name.to_string(), toml::Value::Table(entry));
    }

    let serialized = toml::to_string_pretty(&toml::Value::Table(root))
        .context("Failed to serialize updated config.toml")?;
    {
        use std::io::Write as _;
        let mut tmp = tempfile::NamedTempFile::new_in(codex_home)?;
        tmp.write_all(serialized.as_bytes())?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o600))?;
        }
        tmp.persist(&cfg_path).map_err(|e| e.error)?;
    }
    Ok(cfg_path)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectCodexConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_policy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<String>,
}

/// Loads project-local overrides from `<workspace>/.codex/config.toml` (only applied when trusted).
pub fn load_project_codex_config(workspace: &Path) -> Option<ProjectCodexConfig> {
    let raw = read_capped_utf8(
        &workspace.join(".codex").join("config.toml"),
        MAX_CONFIG_TOML_BYTES,
    )
    .ok()?;
    let doc = toml::from_str::<toml::Value>(&raw).ok()?;
    let tbl = doc.as_table()?;
    let pick = |key: &str| -> Option<String> {
        tbl.get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let cfg = ProjectCodexConfig {
        model: pick("model"),
        reasoning_effort: pick("model_reasoning_effort").or_else(|| pick("reasoning_effort")),
        sandbox_mode: pick("sandbox_mode"),
        approval_policy: pick("approval_policy"),
        service_tier: pick("service_tier"),
    };
    if cfg.model.is_none()
        && cfg.reasoning_effort.is_none()
        && cfg.sandbox_mode.is_none()
        && cfg.approval_policy.is_none()
        && cfg.service_tier.is_none()
    {
        None
    } else {
        Some(cfg)
    }
}

pub fn default_project_codex_config_template() -> &'static str {
    "# Project-scoped Codex overrides (loaded only when workspace is trusted)\n# model = \"gpt-5.4\"\n# reasoning_effort = \"high\"\n# sandbox_mode = \"workspace-write\"\n# approval_policy = \"untrusted\"\n# service_tier = \"flex\"\n"
}

pub fn read_project_codex_config_raw(workspace: &Path) -> Option<String> {
    read_capped_utf8(
        &workspace.join(".codex").join("config.toml"),
        MAX_CONFIG_TOML_BYTES,
    )
    .ok()
}

pub fn save_project_codex_config_toml(workspace: &Path, raw: &str) -> Result<PathBuf> {
    toml::from_str::<toml::Value>(raw).context("Invalid TOML syntax in .codex/config.toml")?;
    let dir = workspace.join(".codex");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("config.toml");
    std::fs::write(&path, raw)?;
    Ok(path)
}

/// Checks whether `<codex_home>/config.toml` declares `[projects."<workspace>"].trust_level = "trusted"`.
pub fn is_project_trusted_in_codex_config(codex_home: &Path, workspace: &Path) -> bool {
    let Ok(raw) = read_capped_utf8(&codex_home.join("config.toml"), MAX_CONFIG_TOML_BYTES) else {
        return false;
    };
    let Ok(doc) = toml::from_str::<toml::Value>(&raw) else {
        return false;
    };
    let Some(projects) = doc.get("projects").and_then(|p| p.as_table()) else {
        return false;
    };
    let canon_key = cnx_protocol::paths::canonicalize_clean(workspace)
        .unwrap_or_else(|_| workspace.to_path_buf())
        .display()
        .to_string();
    let raw_key = workspace.display().to_string();
    for (k, entry) in projects {
        let matches_key = k == &canon_key
            || k == &raw_key
            || cnx_protocol::paths::canonicalize_clean(Path::new(k))
                .ok()
                .is_some_and(|ck| ck.display().to_string() == canon_key);
        if matches_key
            && entry
                .get("trust_level")
                .and_then(|t| t.as_str())
                .is_some_and(|lvl| lvl.eq_ignore_ascii_case("trusted"))
        {
            return true;
        }
    }
    false
}

/// Upserts or clears top-level `personality = "..."` in `<codex_home>/config.toml` while preserving
/// existing profiles, providers, MCP servers, and trust tables.
pub fn write_codex_personality(codex_home: &Path, personality: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(codex_home)?;
    let cfg_path = codex_home.join("config.toml");

    let mut root: toml::map::Map<String, toml::Value> = if cfg_path.exists() {
        let raw = std::fs::read_to_string(&cfg_path)?;
        toml::from_str::<toml::Value>(&raw)
            .context("Existing config.toml contains invalid TOML; refusing to overwrite")?
            .as_table()
            .cloned()
            .context("Existing config.toml root must be a TOML table")?
    } else {
        toml::map::Map::new()
    };

    let trimmed = personality.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        root.remove("personality");
    } else {
        root.insert(
            "personality".to_string(),
            toml::Value::String(trimmed.to_string()),
        );
    }

    let serialized = toml::to_string_pretty(&toml::Value::Table(root))
        .context("Failed to serialize updated config.toml")?;
    {
        use std::io::Write as _;
        let mut tmp = tempfile::NamedTempFile::new_in(codex_home)?;
        tmp.write_all(serialized.as_bytes())?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o600))?;
        }
        tmp.persist(&cfg_path).map_err(|e| e.error)?;
    }
    Ok(cfg_path)
}

#[cfg(test)]
mod project_config_tests {
    use super::*;

    #[test]
    fn writes_personality_into_codex_config_preserving_existing_tables() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(
            home.path().join("config.toml"),
            "model = \"gpt-5.4\"\n\n[profiles.fast]\nmodel = \"gpt-5.4-mini\"\n",
        )
        .unwrap();
        let saved = write_codex_personality(home.path(), "pragmatic").unwrap();
        let updated = std::fs::read_to_string(&saved).unwrap();
        assert!(updated.contains("personality = \"pragmatic\""));
        assert!(updated.contains("[profiles.fast]"));

        write_codex_personality(home.path(), "none").unwrap();
        let cleared = std::fs::read_to_string(&saved).unwrap();
        assert!(!cleared.contains("personality ="));
        assert!(cleared.contains("model = \"gpt-5.4\""));
    }

    #[test]
    fn loads_project_codex_config_overrides_when_present() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_project_codex_config(dir.path()).is_none());
        std::fs::create_dir_all(dir.path().join(".codex")).unwrap();
        std::fs::write(
            dir.path().join(".codex/config.toml"),
            "model = \"gpt-5.4\"\nsandbox_mode = \"read-only\"\napproval_policy = \"untrusted\"\n",
        )
        .unwrap();
        let cfg = load_project_codex_config(dir.path()).unwrap();
        assert_eq!(cfg.model.as_deref(), Some("gpt-5.4"));
        assert_eq!(cfg.sandbox_mode.as_deref(), Some("read-only"));
        assert_eq!(cfg.approval_policy.as_deref(), Some("untrusted"));

        assert!(save_project_codex_config_toml(dir.path(), "model = [unclosed").is_err());
        let saved_path = save_project_codex_config_toml(
            dir.path(),
            "model = \"o3\"\nreasoning_effort = \"medium\"\n",
        )
        .unwrap();
        assert!(saved_path.ends_with(".codex/config.toml"));
        assert!(read_project_codex_config_raw(dir.path())
            .unwrap()
            .contains("o3"));

        // Invalid existing config.toml must refuse to overwrite.
        let home = tempfile::tempdir().unwrap();
        let bad_toml = "model = [broken";
        std::fs::write(home.path().join("config.toml"), bad_toml).unwrap();
        let spec = CodexProfileSpec {
            name: "work".into(),
            model: Some("gpt-5.4".into()),
            model_provider: None,
            reasoning_effort: None,
            sandbox_mode: None,
            approval_policy: None,
            is_active: true,
        };
        assert!(write_codex_profile(home.path(), &spec, true).is_err());
        assert_eq!(
            std::fs::read_to_string(home.path().join("config.toml")).unwrap(),
            bad_toml
        );
    }

    #[test]
    fn loads_model_catalog_vision_and_input_modalities() {
        let home = tempfile::tempdir().unwrap();
        let catalog_json = r#"{
            "models": [
                {
                    "slug": "gpt-5.3-codex",
                    "display_name": "GPT 5.3 Codex",
                    "input_modalities": ["text", "image"],
                    "default_reasoning_level": "medium",
                    "supported_reasoning_levels": [{"effort": "low"}, {"effort": "high"}]
                },
                {
                    "slug": "text-only-model",
                    "display_name": "Text Only",
                    "input_modalities": ["text"]
                }
            ]
        }"#;
        std::fs::write(home.path().join("models_catalog.json"), catalog_json).unwrap();
        std::fs::write(
            home.path().join("config.toml"),
            "model_catalog_json = \"models_catalog.json\"\n",
        )
        .unwrap();

        let entries = load_model_catalog(home.path());
        assert_eq!(entries.len(), 2);
        let codex = entries.iter().find(|e| e.slug == "gpt-5.3-codex").unwrap();
        assert_eq!(codex.supports_vision, Some(true));
        assert_eq!(codex.input_modalities, vec!["text", "image"]);
        let text_only = entries
            .iter()
            .find(|e| e.slug == "text-only-model")
            .unwrap();
        assert_eq!(text_only.supports_vision, Some(false));
    }

    #[test]
    fn loads_and_appends_codex_computer_use_and_requirements_config() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(
            home.path().join("config.toml"),
            r#"
model = "gpt-5.4"

[computer_use]
always_allowed_app_ids = ["com.apple.Notes", "Figma"]

[computer_use.windows]
always_allowed_app_ids = ["pwsh.exe", "Figma"]
"#,
        )
        .unwrap();
        std::fs::write(
            home.path().join("requirements.toml"),
            r#"
[features]
computer_use = true
browser_use_full_cdp_access = false
"#,
        )
        .unwrap();

        let cfg = load_codex_computer_use_config(home.path());
        assert_eq!(
            cfg.always_allowed_app_ids,
            vec!["com.apple.Notes", "Figma", "pwsh.exe"]
        );
        assert_eq!(cfg.requirements_computer_use_enabled, Some(true));
        assert_eq!(cfg.requirements_browser_full_cdp_enabled, Some(false));

        let saved = append_codex_always_allowed_app(home.path(), "Google Chrome").unwrap();
        let reloaded = load_codex_computer_use_config(home.path());
        assert!(reloaded
            .always_allowed_app_ids
            .iter()
            .any(|a| a == "Google Chrome"));
        let raw = std::fs::read_to_string(&saved).unwrap();
        assert!(raw.contains("model = \"gpt-5.4\""));
    }
}

/// Computer-use and browser policy settings parsed from `$CODEX_HOME/config.toml` and
/// optional enterprise `requirements.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CodexComputerUseConfig {
    pub always_allowed_app_ids: Vec<String>,
    pub requirements_computer_use_enabled: Option<bool>,
    pub requirements_browser_full_cdp_enabled: Option<bool>,
}

pub fn load_codex_computer_use_config(codex_home: &Path) -> CodexComputerUseConfig {
    let mut out = CodexComputerUseConfig::default();

    if let Ok(raw) = read_capped_utf8(&codex_home.join("config.toml"), MAX_CONFIG_TOML_BYTES) {
        if let Ok(doc) = toml::from_str::<toml::Value>(&raw) {
            let mut push_apps = |arr_val: Option<&toml::Value>| {
                if let Some(arr) = arr_val.and_then(|v| v.as_array()) {
                    for item in arr {
                        if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                            if !out
                                .always_allowed_app_ids
                                .iter()
                                .any(|existing| existing.eq_ignore_ascii_case(s))
                            {
                                out.always_allowed_app_ids.push(s.to_string());
                            }
                        }
                    }
                }
            };
            if let Some(cu) = doc.get("computer_use").and_then(|v| v.as_table()) {
                push_apps(cu.get("always_allowed_app_ids"));
                if let Some(win) = cu.get("windows").and_then(|v| v.as_table()) {
                    push_apps(win.get("always_allowed_app_ids"));
                }
            }
        }
    }

    let mut apply_requirements = |req_path: &Path| {
        let Ok(raw) = read_capped_utf8(req_path, MAX_CONFIG_TOML_BYTES) else {
            return;
        };
        let Ok(doc) = toml::from_str::<toml::Value>(&raw) else {
            return;
        };
        if let Some(features) = doc.get("features").and_then(|v| v.as_table()) {
            if let Some(cu_enabled) = features.get("computer_use").and_then(|v| v.as_bool()) {
                out.requirements_computer_use_enabled = Some(cu_enabled);
            }
            if let Some(cdp_enabled) = features
                .get("browser_use_full_cdp_access")
                .and_then(|v| v.as_bool())
            {
                out.requirements_browser_full_cdp_enabled = Some(cdp_enabled);
            }
        }
    };

    #[cfg(unix)]
    {
        let system_req = Path::new("/etc/codex/requirements.toml");
        if system_req.is_file() {
            apply_requirements(system_req);
        }
    }
    let user_req = codex_home.join("requirements.toml");
    if user_req.is_file() {
        apply_requirements(&user_req);
    }

    out
}

pub fn load_default_codex_computer_use_config() -> CodexComputerUseConfig {
    let Some(dir) = default_codex_dir() else {
        return CodexComputerUseConfig::default();
    };
    load_codex_computer_use_config(&dir)
}

/// Appends `app_id` to `[computer_use].always_allowed_app_ids` in `<codex_home>/config.toml`
/// (and `[computer_use.windows].always_allowed_app_ids` on Windows) while preserving all
/// existing TOML tables.
pub fn append_codex_always_allowed_app(codex_home: &Path, app_id: &str) -> Result<PathBuf> {
    let trimmed = app_id.trim();
    anyhow::ensure!(!trimmed.is_empty(), "app_id cannot be empty");
    std::fs::create_dir_all(codex_home)?;
    let cfg_path = codex_home.join("config.toml");

    let mut root: toml::map::Map<String, toml::Value> = if cfg_path.exists() {
        let raw = std::fs::read_to_string(&cfg_path)?;
        toml::from_str::<toml::Value>(&raw)
            .context("Existing config.toml contains invalid TOML; refusing to overwrite")?
            .as_table()
            .cloned()
            .context("Existing config.toml root must be a TOML table")?
    } else {
        toml::map::Map::new()
    };

    let cu_entry = root
        .entry("computer_use".to_string())
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
    if !cu_entry.is_table() {
        *cu_entry = toml::Value::Table(toml::map::Map::new());
    }
    if let Some(cu_tbl) = cu_entry.as_table_mut() {
        let upsert_into_table = |tbl: &mut toml::map::Map<String, toml::Value>| {
            let arr_entry = tbl
                .entry("always_allowed_app_ids".to_string())
                .or_insert_with(|| toml::Value::Array(Vec::new()));
            if !arr_entry.is_array() {
                *arr_entry = toml::Value::Array(Vec::new());
            }
            if let Some(arr) = arr_entry.as_array_mut() {
                let exists = arr.iter().any(|v| {
                    v.as_str()
                        .is_some_and(|existing| existing.eq_ignore_ascii_case(trimmed))
                });
                if !exists {
                    arr.push(toml::Value::String(trimmed.to_string()));
                }
            }
        };
        upsert_into_table(cu_tbl);

        #[cfg(target_os = "windows")]
        {
            let win_entry = cu_tbl
                .entry("windows".to_string())
                .or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
            if !win_entry.is_table() {
                *win_entry = toml::Value::Table(toml::map::Map::new());
            }
            if let Some(win_tbl) = win_entry.as_table_mut() {
                upsert_into_table(win_tbl);
            }
        }
    }

    let serialized = toml::to_string_pretty(&toml::Value::Table(root))
        .context("Failed to serialize updated config.toml")?;
    {
        use std::io::Write as _;
        let mut tmp = tempfile::NamedTempFile::new_in(codex_home)?;
        tmp.write_all(serialized.as_bytes())?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o600))?;
        }
        tmp.persist(&cfg_path).map_err(|e| e.error)?;
    }
    Ok(cfg_path)
}
