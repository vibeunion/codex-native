//! Provider-agnostic API-key and OAuth authentication.
//!
//! Generic OAuth endpoints are supplied by provider metadata or environment
//! configuration. ChatGPT uses the public Codex client defaults, while one
//! provider has its own device/polling flow.

use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rand::Rng;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use url::Url;

mod jwt;
mod oauth;
mod store;

use oauth::OpenIdConfiguration;

pub use jwt::{
    discover_external_cli_credentials, extract_jwt_exp, extract_jwt_profile, parse_codex_auth_json,
    DiscoveredCliCredential, JwtAccountInfo, ParsedCodexAccount,
};
pub use oauth::{
    begin_pkce, exchange_code, refresh_access_token, OAuthCallbackListener, PkceAuthorization,
    ProviderOAuthFlow, ProviderPollResult, ProviderPollStatus,
};
pub use store::{
    normalize_api_base_url, AccountCredential, CredentialRecord, CredentialStore, StoredApiKey,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthProvider {
    ChatGpt,
    DeepSeek,
    Anthropic,
    Gemini,
    AzureOpenAi,
    AwsBedrock,
    #[serde(rename = "provider")]
    Provider,
    /// Kept for compatibility with older local preference files.
    Pi,
    Custom,
}

impl AuthProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ChatGpt => "chatgpt",
            Self::DeepSeek => "deepseek",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::AzureOpenAi => "azure_openai",
            Self::AwsBedrock => "aws_bedrock",
            Self::Provider => "provider",
            Self::Pi => "pi",
            Self::Custom => "custom",
        }
    }

    fn env_prefix(self) -> &'static str {
        match self {
            Self::ChatGpt => "CHATGPT",
            Self::DeepSeek => "DEEPSEEK",
            Self::Anthropic => "ANTHROPIC",
            Self::Gemini => "GEMINI",
            Self::AzureOpenAi => "AZURE_OPENAI",
            Self::AwsBedrock => "AWS_BEDROCK",
            Self::Provider => "PROVIDER",
            Self::Pi => "PI",
            Self::Custom => "CUSTOM",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "chatgpt" | "chatgpt_oauth" => Some(Self::ChatGpt),
            "deepseek" | "deepseek_oauth" => Some(Self::DeepSeek),
            "anthropic" | "claude" | "anthropic_oauth" => Some(Self::Anthropic),
            "gemini" | "google" | "gemini_oauth" => Some(Self::Gemini),
            "azure" | "azure_openai" | "azure-openai" => Some(Self::AzureOpenAi),
            "bedrock" | "aws_bedrock" | "aws-bedrock" => Some(Self::AwsBedrock),
            "provider" | "provider_oauth" | "native" | "native_oauth" | "native" | "native" => {
                Some(Self::Provider)
            }
            "pi" | "pi_oauth" => Some(Self::Pi),
            "custom" | "custom_oauth" => Some(Self::Custom),
            _ => None,
        }
    }

    pub fn supplies_model_credential(self) -> bool {
        // Browser-poll login returns an account token, not a Coding Plan model credential.
        self != Self::Provider
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthProviderConfig {
    pub provider: AuthProvider,
    pub authorization_url: Url,
    pub token_url: Url,
    pub client_id: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub extra_authorization_params: HashMap<String, String>,
}

impl OAuthProviderConfig {
    /// Read official provider metadata from explicit environment variables.
    ///
    /// Example for a provider whose public OAuth documentation supplies the
    /// endpoints:
    ///
    /// `CODEX_NATIVE_CHATGPT_OAUTH_AUTH_URL`, `CODEX_NATIVE_CHATGPT_OAUTH_TOKEN_URL`,
    /// `CODEX_NATIVE_CHATGPT_OAUTH_CLIENT_ID`, and `CODEX_NATIVE_CHATGPT_OAUTH_SCOPES`.
    pub fn from_environment(provider: AuthProvider) -> Result<Self> {
        let provider_prefix = provider.env_prefix();
        let oauth_var = |suffix: &str| oauth_env_var(provider_prefix, suffix);
        let required = |suffix: &str| {
            oauth_var(suffix)
                .with_context(|| format!("missing CODEX_NATIVE_{provider_prefix}_OAUTH_{suffix}"))
        };
        let (authorization_url, token_url, client_id) = if provider == AuthProvider::ChatGpt
            && oauth_var("AUTH_URL").is_none()
            && oauth_var("TOKEN_URL").is_none()
            && oauth_var("CLIENT_ID").is_none()
        {
            (
                Url::parse("https://auth.openai.com/oauth/authorize")?,
                Url::parse("https://auth.openai.com/oauth/token")?,
                "app_EMoamEEZ73f0CkXaXp7hrann".to_string(),
            )
        } else {
            (
                Url::parse(&required("AUTH_URL")?).context("OAuth authorization URL is invalid")?,
                Url::parse(&required("TOKEN_URL")?).context("OAuth token URL is invalid")?,
                required("CLIENT_ID")?,
            )
        };
        validate_oauth_endpoint(&authorization_url)?;
        validate_oauth_endpoint(&token_url)?;
        let scopes = oauth_var("SCOPES")
            .unwrap_or_else(|| {
                if provider == AuthProvider::ChatGpt {
                    "openid profile email offline_access api.connectors.read api.connectors.invoke"
                        .into()
                } else {
                    String::new()
                }
            })
            .split_whitespace()
            .filter(|scope| !scope.is_empty())
            .map(str::to_string)
            .collect();
        let mut extra_authorization_params = if provider == AuthProvider::ChatGpt {
            HashMap::from([
                ("id_token_add_organizations".into(), "true".into()),
                ("codex_cli_simplified_flow".into(), "true".into()),
                ("originator".into(), "codex_cli_rs".into()),
            ])
        } else {
            HashMap::new()
        };
        if let Some(configured) = oauth_var("EXTRA_PARAMS")
            .map(|raw| {
                serde_json::from_str::<HashMap<String, String>>(&raw)
                    .context("OAuth extra authorization parameters are invalid")
            })
            .transpose()?
        {
            extra_authorization_params.extend(configured);
        }
        Ok(Self {
            provider,
            authorization_url,
            token_url,
            client_id,
            scopes,
            extra_authorization_params,
        })
    }

    pub async fn from_openid_configuration(
        provider: AuthProvider,
        discovery_url: &str,
        client_id: impl Into<String>,
        scopes: Vec<String>,
    ) -> Result<Self> {
        let discovery_url = Url::parse(discovery_url).context("OIDC discovery URL is invalid")?;
        validate_oauth_endpoint(&discovery_url)?;
        let resp = Client::builder()
            .timeout(Duration::from_secs(15))
            .build()?
            .get(discovery_url)
            .send()
            .await
            .context("OIDC discovery request failed")?
            .error_for_status()
            .context("OIDC discovery returned an error")?;
        let raw = crate::proxy::read_response_text_bounded(resp, 512 * 1024)
            .await
            .context("OIDC discovery body read failed")?;
        let document: OpenIdConfiguration =
            serde_json::from_str(&raw).context("OIDC discovery response was invalid")?;
        let authorization_url = Url::parse(&document.authorization_endpoint)
            .context("authorization endpoint invalid")?;
        let token_url = Url::parse(&document.token_endpoint).context("token endpoint invalid")?;
        validate_oauth_endpoint(&authorization_url)?;
        validate_oauth_endpoint(&token_url)?;
        Ok(Self {
            provider,
            authorization_url,
            token_url,
            client_id: client_id.into(),
            scopes,
            extra_authorization_params: HashMap::new(),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthToken {
    pub provider: AuthProvider,
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub token_type: String,
    pub scope: Option<String>,
    pub expires_at: Option<u64>,
    #[serde(default)]
    pub raw: serde_json::Value,
}

impl OAuthToken {
    pub fn is_expired(&self, now: u64) -> bool {
        self.expires_at
            .is_some_and(|expires_at| now + 30 >= expires_at)
    }
}

pub(super) fn validate_oauth_endpoint(url: &Url) -> Result<()> {
    if url.scheme() != "https" && url.host_str() != Some("127.0.0.1") {
        bail!("OAuth endpoints must use HTTPS");
    }
    if url.username() != "" || url.password().is_some() || url.fragment().is_some() {
        bail!("OAuth endpoints must not contain credentials or fragments");
    }
    Ok(())
}

pub(super) fn validate_redirect_uri(uri: &str) -> Result<()> {
    let parsed = Url::parse(uri).context("OAuth redirect URI is invalid")?;
    if parsed.scheme() != "http"
        || parsed.host_str() != Some("127.0.0.1")
        || parsed.path() != "/oauth/callback"
    {
        bail!("OAuth redirect URI must be a local 127.0.0.1 callback");
    }
    Ok(())
}

pub(super) fn random_urlsafe(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    rand::rng().fill_bytes(&mut buffer);
    URL_SAFE_NO_PAD.encode(buffer)
}

pub(super) fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    rand::rng().fill_bytes(&mut buffer);
    buffer.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn random_id_for_tests() -> String {
    random_urlsafe(12)
}

pub(super) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs()
}

pub(super) fn default_token_type() -> String {
    "Bearer".into()
}

pub(super) fn oauth_env_var(provider_prefix: &str, suffix: &str) -> Option<String> {
    ["CODEX_NATIVE", "APP"].into_iter().find_map(|namespace| {
        std::env::var(format!("{namespace}_{provider_prefix}_OAUTH_{suffix}")).ok()
    })
}

pub fn shared_auth_http_client() -> Client {
    static CLIENT: std::sync::OnceLock<Client> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            crate::proxy::apply_system_pem_roots(
                Client::builder()
                    .connect_timeout(Duration::from_secs(10))
                    .timeout(Duration::from_secs(30))
                    .pool_idle_timeout(Duration::from_secs(90))
                    .tcp_keepalive(Duration::from_secs(30)),
            )
            .build()
            .unwrap_or_else(|_| Client::new())
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::store::resolve_default_credentials_path;
    use super::*;
    use serde_json::{json, Value};
    use std::fs;

    #[test]
    fn pkce_url_contains_state_and_challenge() {
        let config = OAuthProviderConfig {
            provider: AuthProvider::Custom,
            authorization_url: Url::parse("https://example.com/authorize").unwrap(),
            token_url: Url::parse("https://example.com/token").unwrap(),
            client_id: "client".into(),
            scopes: vec!["openid".into(), "profile".into()],
            extra_authorization_params: HashMap::new(),
        };
        let flow = begin_pkce(&config, "http://127.0.0.1:4567/oauth/callback").unwrap();
        let query: HashMap<_, _> = flow.authorization_url.query_pairs().into_owned().collect();
        assert_eq!(query.get("client_id"), Some(&"client".to_string()));
        assert_eq!(
            query.get("code_challenge_method"),
            Some(&"S256".to_string())
        );
        assert_eq!(query.get("state"), Some(&flow.state));
        assert!(query
            .get("code_challenge")
            .is_some_and(|value| !value.is_empty()));
    }

    #[test]
    fn credential_store_does_not_use_desktop_state_file() {
        let temp = tempfile::tempdir().unwrap();
        let store = CredentialStore::new(temp.path().join("credentials.json"));
        store
            .save(CredentialRecord {
                provider: AuthProvider::DeepSeek,
                access_token: "access".into(),
                refresh_token: Some("refresh".into()),
                token_type: "Bearer".into(),
                expires_at: None,
            })
            .unwrap();
        let records = store.load().unwrap();
        assert_eq!(records[&AuthProvider::DeepSeek].access_token, "access");
        assert!(!temp.path().join("desktop.json").exists());
    }

    #[test]
    fn provider_names_are_explicit_and_case_insensitive() {
        assert_eq!(AuthProvider::parse("ChatGPT OAuth"), None);
        assert_eq!(
            AuthProvider::parse("chatgpt_oauth"),
            Some(AuthProvider::ChatGpt)
        );
        assert_eq!(
            AuthProvider::parse("deepseek"),
            Some(AuthProvider::DeepSeek)
        );
        assert_eq!(AuthProvider::parse("provider"), Some(AuthProvider::Provider));
        assert_eq!(AuthProvider::parse("pi"), Some(AuthProvider::Pi));
    }

    #[test]
    fn account_oauth_keeps_the_wire_id_but_is_not_a_model_credential() {
        let provider = AuthProvider::Provider;
        assert_eq!(provider.as_str(), "provider");
        assert_eq!(serde_json::to_value(provider).unwrap(), json!("provider"));
        assert!(!provider.supplies_model_credential());
        assert!(AuthProvider::Custom.supplies_model_credential());
    }

    #[test]
    fn account_oauth_poll_encodes_the_flow_as_one_path_segment() {
        let flow = ProviderOAuthFlow {
            provider: AuthProvider::Provider,
            base_url: Url::parse("https://example.org/api/v1/").unwrap(),
            flow_id: "flow/id".into(),
            poll_token: String::new(),
            authorization_url: Url::parse("https://example.org/").unwrap(),
            expires_at: 0,
            poll_interval: Duration::from_secs(2),
        };
        assert_eq!(
            flow.poll_endpoint().unwrap().path(),
            "/api/v1/oauth/cli/poll/flow%2Fid"
        );
    }

    #[test]
    fn chatgpt_uses_the_public_codex_oauth_defaults() {
        let config = OAuthProviderConfig::from_environment(AuthProvider::ChatGpt).unwrap();
        assert_eq!(
            config.authorization_url.as_str(),
            "https://auth.openai.com/oauth/authorize"
        );
        assert_eq!(
            config.token_url.as_str(),
            "https://auth.openai.com/oauth/token"
        );
        assert_eq!(config.client_id, "app_EMoamEEZ73f0CkXaXp7hrann");
        assert!(config.scopes.iter().any(|scope| scope == "offline_access"));
    }

    #[test]
    fn credential_default_path_uses_codex_native_and_explicit_override() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_path_buf();
        let explicit = home.join("custom/credentials.json");

        assert_eq!(
            resolve_default_credentials_path(None, Some(home.clone())),
            home.join(".local/share/codex-native/credentials.json")
        );
        assert_eq!(
            resolve_default_credentials_path(Some(explicit.clone()), Some(home)),
            explicit
        );
    }

    #[test]
    fn stored_api_key_roundtrips_and_coexists_with_oauth_records() {
        let temp = tempfile::tempdir().unwrap();
        let store = CredentialStore::new(temp.path().join("credentials.json"));

        store
            .save(CredentialRecord {
                provider: AuthProvider::DeepSeek,
                access_token: "oauth-access".into(),
                refresh_token: None,
                token_type: "Bearer".into(),
                expires_at: None,
            })
            .unwrap();
        store
            .save_api_key(StoredApiKey {
                api_key: "sk-imported".into(),
                api_base: Some("https://relay.example.com/v1/".into()),
            })
            .unwrap();

        assert_eq!(
            store.load().unwrap()[&AuthProvider::DeepSeek].access_token,
            "oauth-access"
        );
        let loaded_key = store.load_api_key().unwrap().expect("expected stored key");
        assert_eq!(loaded_key.api_key, "sk-imported");
        assert!(loaded_key.matches_api_base("https://relay.example.com/v1"));
        assert!(loaded_key.matches_api_base("https://relay.example.com/v1/"));
        assert!(!loaded_key.matches_api_base("https://other.example.com/v1"));

        store.remove(AuthProvider::DeepSeek).unwrap();
        assert!(store.load().unwrap().is_empty());
        assert_eq!(
            store.load_api_key().unwrap().unwrap().api_key,
            "sk-imported"
        );

        store.remove_api_key().unwrap();
        assert!(store.load_api_key().unwrap().is_none());
        assert!(!temp.path().join("credentials.json").exists());
    }

    #[test]
    fn stored_api_key_matches_api_base_requires_non_empty_saved_base() {
        let without_base = StoredApiKey {
            api_key: "sk-test".into(),
            api_base: None,
        };
        assert!(!without_base.matches_api_base("https://api.openai.com/v1"));

        let blank_base = StoredApiKey {
            api_key: "sk-test".into(),
            api_base: Some("   ".into()),
        };
        assert!(!blank_base.matches_api_base(""));
    }

    #[test]
    fn legacy_credentials_file_without_api_key_deserializes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("credentials.json");
        fs::write(&path, r#"{"version":1,"records":{}}"#).unwrap();
        let store = CredentialStore::new(path);
        assert!(store.load().unwrap().is_empty());
        assert!(store.load_api_key().unwrap().is_none());
        assert!(store.load_account_tokens().unwrap().is_empty());
        assert!(store.load_channel_keys().unwrap().is_empty());
    }

    fn make_jwt(payload: &Value) -> String {
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"none","typ":"JWT"}"#);
        let body = URL_SAFE_NO_PAD.encode(serde_json::to_vec(payload).unwrap());
        format!("{header}.{body}.sig")
    }

    #[test]
    fn multi_account_and_channel_credentials_roundtrip_and_cleanup() {
        let temp = tempfile::tempdir().unwrap();
        let cred_path = temp.path().join("credentials.json");
        let store = CredentialStore::new(&cred_path);

        store
            .save_account_token(AccountCredential {
                id: "acct-1".into(),
                provider: AuthProvider::ChatGpt,
                access_token: "tok-1".into(),
                refresh_token: Some("ref-1".into()),
                id_token: None,
                account_id: Some("org-1".into()),
                token_type: "Bearer".into(),
                expires_at: Some(1_900_000_000),
            })
            .unwrap();
        store
            .save_account_token(AccountCredential {
                id: "acct-2".into(),
                provider: AuthProvider::ChatGpt,
                access_token: "tok-2".into(),
                refresh_token: None,
                id_token: None,
                account_id: Some("org-2".into()),
                token_type: "Bearer".into(),
                expires_at: None,
            })
            .unwrap();
        store
            .save_channel_key(
                "ch-deepseek",
                StoredApiKey {
                    api_key: "sk-ds-1".into(),
                    api_base: Some("https://api.deepseek.com/v1".into()),
                },
            )
            .unwrap();
        store
            .save_channel_key(
                "ch-relay",
                StoredApiKey {
                    api_key: "sk-relay-2".into(),
                    api_base: Some("https://relay.example.com/v1".into()),
                },
            )
            .unwrap();

        assert_eq!(store.load_account_tokens().unwrap().len(), 2);
        assert_eq!(
            store
                .get_account_token("acct-1")
                .unwrap()
                .unwrap()
                .account_id
                .as_deref(),
            Some("org-1")
        );
        assert_eq!(store.load_channel_keys().unwrap().len(), 2);
        assert_eq!(
            store.get_channel_key("ch-relay").unwrap().unwrap().api_key,
            "sk-relay-2"
        );

        store.remove_account_token("acct-1").unwrap();
        assert!(cred_path.exists());
        store.remove_account_token("acct-2").unwrap();
        assert!(cred_path.exists());
        store.remove_channel_key("ch-deepseek").unwrap();
        assert!(cred_path.exists());
        store.remove_channel_key("ch-relay").unwrap();
        assert!(!cred_path.exists());
    }

    #[test]
    fn jwt_profile_and_codex_auth_json_extract_email_plan_and_account_id() {
        let id_jwt = make_jwt(&json!({
            "email": "user@example.com",
            "exp": 1999999999u64,
            "https://api.openai.com/auth": {
                "chatgpt_plan_type": "pro",
                "chatgpt_account_id": "acct-uuid-123"
            }
        }));
        let raw_nested = json!({
            "OPENAI_API_KEY": "sk-direct",
            "tokens": {
                "access_token": "acc-tok",
                "refresh_token": "ref-tok",
                "id_token": id_jwt,
            }
        })
        .to_string();
        let parsed = parse_codex_auth_json(&raw_nested).unwrap();
        assert_eq!(parsed.access_token.as_deref(), Some("acc-tok"));
        assert_eq!(parsed.refresh_token.as_deref(), Some("ref-tok"));
        assert_eq!(parsed.api_key.as_deref(), Some("sk-direct"));
        assert_eq!(parsed.email.as_deref(), Some("user@example.com"));
        assert_eq!(parsed.plan.as_deref(), Some("pro"));
        assert_eq!(parsed.account_id.as_deref(), Some("acct-uuid-123"));
        assert_eq!(parsed.expires_at, Some(1999999999));

        let raw_flat = json!({
            "access_token": "flat-acc",
            "account_id": "flat-id",
            "email": "flat@example.com",
            "plan": "plus"
        })
        .to_string();
        let flat = parse_codex_auth_json(&raw_flat).unwrap();
        assert_eq!(flat.access_token.as_deref(), Some("flat-acc"));
        assert_eq!(flat.account_id.as_deref(), Some("flat-id"));
        assert_eq!(flat.email.as_deref(), Some("flat@example.com"));
        assert_eq!(flat.plan.as_deref(), Some("plus"));
    }

    #[test]
    fn named_secrets_roundtrip_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let store = CredentialStore::new(dir.path().join("creds.json"));
        store
            .save_named_secret("gist_sync_passphrase", "s3cr3t")
            .unwrap();
        assert_eq!(
            store
                .get_named_secret("gist_sync_passphrase")
                .unwrap()
                .as_deref(),
            Some("s3cr3t")
        );
        store.remove_named_secret("gist_sync_passphrase").unwrap();
        assert_eq!(
            store.get_named_secret("gist_sync_passphrase").unwrap(),
            None
        );
    }
}
