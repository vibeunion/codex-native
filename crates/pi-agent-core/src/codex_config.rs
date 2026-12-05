//! Discovery and parsing of local Codex Desktop / CLI configuration (`config.toml` and `auth.json`).

use anyhow::{bail, Context, Result};
use serde::Deserialize;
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
}
