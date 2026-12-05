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
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::{Read, Write},
    net::TcpListener as StdTcpListener,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use url::Url;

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
        let document: OpenIdConfiguration = Client::new()
            .get(discovery_url)
            .send()
            .await
            .context("OIDC discovery request failed")?
            .error_for_status()
            .context("OIDC discovery returned an error")?
            .json()
            .await
            .context("OIDC discovery response was invalid")?;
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

#[derive(Debug, Deserialize)]
struct OpenIdConfiguration {
    authorization_endpoint: String,
    token_endpoint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PkceAuthorization {
    pub provider: AuthProvider,
    pub state: String,
    pub code_verifier: String,
    pub redirect_uri: String,
    pub authorization_url: Url,
}

pub fn begin_pkce(
    config: &OAuthProviderConfig,
    redirect_uri: impl Into<String>,
) -> Result<PkceAuthorization> {
    let redirect_uri = redirect_uri.into();
    validate_redirect_uri(&redirect_uri)?;
    let state = random_urlsafe(32);
    let code_verifier = random_urlsafe(64);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(code_verifier.as_bytes()));
    let mut url = config.authorization_url.clone();
    {
        let mut query = url.query_pairs_mut();
        query
            .append_pair("response_type", "code")
            .append_pair("client_id", &config.client_id)
            .append_pair("redirect_uri", &redirect_uri)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &state);
        if !config.scopes.is_empty() {
            query.append_pair("scope", &config.scopes.join(" "));
        }
        for (key, value) in &config.extra_authorization_params {
            query.append_pair(key, value);
        }
    }
    Ok(PkceAuthorization {
        provider: config.provider,
        state,
        code_verifier,
        redirect_uri,
        authorization_url: url,
    })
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

/// One provider's CLI login is a short-lived browser flow completed by
/// polling the provider, rather than a localhost OAuth callback.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderOAuthFlow {
    pub provider: AuthProvider,
    pub base_url: Url,
    pub flow_id: String,
    pub poll_token: String,
    pub authorization_url: Url,
    pub expires_at: u64,
    pub poll_interval: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderPollStatus {
    Pending,
    Ready,
    Failed,
}

#[derive(Debug, Clone)]
pub struct ProviderPollResult {
    pub status: ProviderPollStatus,
    pub token: Option<OAuthToken>,
}

impl ProviderOAuthFlow {
    pub fn from_environment(provider: AuthProvider) -> Result<Self> {
        if provider != AuthProvider::Provider {
            bail!("Provider OAuth flow requires the matching provider");
        }
        let base_url = std::env::var("CODEX_NATIVE_PROVIDER_OAUTH_BASE_URL")
            .or_else(|_| std::env::var("APP_PROVIDER_OAUTH_BASE_URL"))
            .context(
                "Provider OAuth base URL is not configured; set CODEX_NATIVE_PROVIDER_OAUTH_BASE_URL",
            )?;
        let base_url = Url::parse(&format!("{}/", base_url.trim_end_matches('/')))
            .context("Provider OAuth base URL is invalid")?;
        validate_oauth_endpoint(&base_url)?;
        Ok(Self {
            provider,
            base_url: base_url.clone(),
            flow_id: String::new(),
            poll_token: String::new(),
            authorization_url: base_url,
            expires_at: 0,
            poll_interval: Duration::from_secs(2),
        })
    }

    pub async fn begin(client: &Client, provider_id: &str) -> Result<Self> {
        let provider = AuthProvider::Provider;
        let mut flow = Self::from_environment(provider)?;
        flow.poll_token = random_hex(32);
        let response = client
            .post(flow.base_url.join("oauth/cli/init")?)
            .bearer_auth(&flow.poll_token)
            .json(&json!({ "provider": provider_id }))
            .send()
            .await
            .context("Provider OAuth initialization failed")?
            .error_for_status()
            .context("Provider OAuth initialization returned an error")?;
        let envelope: ProviderEnvelope<ProviderInitData> = response
            .json()
            .await
            .context("Provider OAuth initialization response was invalid")?;
        if envelope.code != 0 {
            bail!(
                "Provider OAuth initialization failed: {}",
                envelope.msg.unwrap_or_else(|| envelope.code.to_string())
            );
        }
        let data = envelope
            .data
            .context("Provider OAuth init data was missing")?;
        let authorization_url =
            Url::parse(&data.authorize_url).context("Provider authorization URL is invalid")?;
        validate_oauth_endpoint(&authorization_url)?;
        if data.flow_id.trim().is_empty() || data.expires_at == 0 {
            bail!("Provider OAuth init data was incomplete");
        }
        flow.flow_id = data.flow_id;
        flow.authorization_url = authorization_url;
        flow.expires_at = data.expires_at;
        flow.poll_interval = Duration::from_secs(data.poll_interval_sec.max(1));
        Ok(flow)
    }

    pub async fn poll(&self, client: &Client, provider_id: &str) -> Result<ProviderPollResult> {
        if self.flow_id.is_empty() || self.poll_token.is_empty() {
            bail!("Provider OAuth flow is not initialized");
        }
        let endpoint = self.poll_endpoint()?;
        let response = client
            .get(endpoint)
            .bearer_auth(&self.poll_token)
            .send()
            .await
            .context("Provider OAuth polling failed")?
            .error_for_status()
            .context("Provider OAuth polling returned an error")?;
        let envelope: ProviderEnvelope<serde_json::Value> = response
            .json()
            .await
            .context("Provider OAuth polling response was invalid")?;
        if envelope.code != 0 {
            bail!(
                "Provider OAuth polling failed: {}",
                envelope.msg.unwrap_or_else(|| envelope.code.to_string())
            );
        }
        let data = envelope
            .data
            .context("Provider OAuth poll data was missing")?;
        match data.get("status").and_then(Value::as_str) {
            Some("pending") => Ok(ProviderPollResult {
                status: ProviderPollStatus::Pending,
                token: None,
            }),
            Some("failed") => Ok(ProviderPollResult {
                status: ProviderPollStatus::Failed,
                token: None,
            }),
            Some("ready") => {
                let token = data
                    .get(provider_id)
                    .and_then(Value::as_object)
                    .and_then(|provider| {
                        provider
                            .get("access_token")
                            .or_else(|| provider.get("accessToken"))
                            .and_then(Value::as_str)
                    })
                    .context("Provider OAuth ready response did not contain an access token")?;
                let refresh_token =
                    data.get(provider_id)
                        .and_then(Value::as_object)
                        .and_then(|provider| {
                            provider
                                .get("refresh_token")
                                .or_else(|| provider.get("refreshToken"))
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        });
                Ok(ProviderPollResult {
                    status: ProviderPollStatus::Ready,
                    token: Some(OAuthToken {
                        provider: AuthProvider::Provider,
                        access_token: token.to_string(),
                        refresh_token,
                        token_type: "Bearer".into(),
                        scope: None,
                        expires_at: None,
                        raw: data,
                    }),
                })
            }
            Some(status) => bail!("Provider OAuth returned an unknown status: {status}"),
            None => bail!("Provider OAuth poll status was missing"),
        }
    }

    pub async fn wait_ready(&self, client: &Client, provider_id: &str) -> Result<OAuthToken> {
        let deadline = UNIX_EPOCH + Duration::from_secs(self.expires_at);
        loop {
            if SystemTime::now() >= deadline {
                bail!("Provider OAuth authorization expired");
            }
            match self.poll(client, provider_id).await? {
                ProviderPollResult {
                    status: ProviderPollStatus::Pending,
                    ..
                } => tokio::time::sleep(self.poll_interval).await,
                ProviderPollResult {
                    status: ProviderPollStatus::Failed,
                    ..
                } => bail!("Provider OAuth authorization failed"),
                ProviderPollResult {
                    status: ProviderPollStatus::Ready,
                    token: Some(token),
                } => return Ok(token),
                ProviderPollResult {
                    status: ProviderPollStatus::Ready,
                    token: None,
                } => bail!("Provider OAuth ready response did not contain a token"),
            }
        }
    }

    fn poll_endpoint(&self) -> Result<Url> {
        let mut endpoint = self.base_url.join("oauth/cli/poll")?;
        endpoint
            .path_segments_mut()
            .map_err(|_| anyhow::anyhow!("Provider OAuth base URL cannot accept path segments"))?
            .push(&self.flow_id);
        Ok(endpoint)
    }
}

#[derive(Debug, Deserialize)]
struct ProviderEnvelope<T> {
    code: i64,
    data: Option<T>,
    msg: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ProviderInitData {
    authorize_url: String,
    expires_at: u64,
    flow_id: String,
    poll_interval_sec: u64,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default = "default_token_type")]
    token_type: String,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    scope: Option<String>,
    #[serde(flatten)]
    raw: serde_json::Map<String, serde_json::Value>,
}

pub async fn exchange_code(
    client: &Client,
    config: &OAuthProviderConfig,
    flow: &PkceAuthorization,
    code: &str,
) -> Result<OAuthToken> {
    if code.trim().is_empty() {
        bail!("OAuth authorization code is empty");
    }
    let response = client
        .post(config.token_url.clone())
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", flow.redirect_uri.as_str()),
            ("client_id", config.client_id.as_str()),
            ("code_verifier", flow.code_verifier.as_str()),
        ])
        .send()
        .await
        .context("OAuth token exchange failed")?
        .error_for_status()
        .context("OAuth token endpoint returned an error")?;
    token_from_response(config.provider, response).await
}

pub async fn refresh_access_token(
    client: &Client,
    config: &OAuthProviderConfig,
    refresh_token: &str,
) -> Result<OAuthToken> {
    if refresh_token.trim().is_empty() {
        bail!("OAuth refresh token is empty");
    }
    let response = client
        .post(config.token_url.clone())
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("client_id", config.client_id.as_str()),
        ])
        .send()
        .await
        .context("OAuth token refresh failed")?
        .error_for_status()
        .context("OAuth refresh endpoint returned an error")?;
    token_from_response(config.provider, response).await
}

async fn token_from_response(
    provider: AuthProvider,
    response: reqwest::Response,
) -> Result<OAuthToken> {
    let body: TokenResponse = response
        .json()
        .await
        .context("OAuth token response was invalid")?;
    if body.access_token.trim().is_empty() {
        bail!("OAuth token response did not contain an access token");
    }
    let expires_at = body
        .expires_in
        .map(|seconds| unix_now().saturating_add(seconds));
    Ok(OAuthToken {
        provider,
        access_token: body.access_token,
        refresh_token: body.refresh_token,
        token_type: body.token_type,
        scope: body.scope,
        expires_at,
        raw: serde_json::Value::Object(body.raw),
    })
}

#[derive(Debug)]
pub struct OAuthCallbackListener {
    listener: StdTcpListener,
    redirect_uri: String,
}

impl OAuthCallbackListener {
    pub fn bind_sync() -> Result<Self> {
        let listener = StdTcpListener::bind(("127.0.0.1", 0))
            .context("failed to bind local OAuth callback")?;
        let address = listener.local_addr()?;
        Ok(Self {
            listener,
            redirect_uri: format!("http://{address}/oauth/callback"),
        })
    }

    pub async fn bind() -> Result<Self> {
        Self::bind_sync()
    }

    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }

    pub async fn wait(self, expected_state: &str) -> Result<String> {
        let expected_state = expected_state.to_string();
        tokio::task::spawn_blocking(move || {
            let (mut stream, _address) = self.listener.accept()?;
            let mut request = vec![0u8; 16 * 1024];
            let length = stream.read(&mut request)?;
            let first_line = std::str::from_utf8(&request[..length])
                .context("OAuth callback was not valid UTF-8")?
                .lines()
                .next()
                .context("OAuth callback request was empty")?;
            let target = first_line
                .strip_prefix("GET ")
                .and_then(|line| line.split_whitespace().next())
                .context("OAuth callback was not an HTTP GET")?;
            let callback = Url::parse(&format!("http://localhost{target}"))
                .context("OAuth callback URL was invalid")?;
            let state = callback
                .query_pairs()
                .find(|(key, _)| key == "state")
                .map(|(_, value)| value.into_owned())
                .unwrap_or_default();
            if state != expected_state {
                bail!("OAuth callback state did not match");
            }
            if let Some(error) = callback
                .query_pairs()
                .find(|(key, _)| key == "error")
                .map(|(_, value)| value.into_owned())
            {
                bail!("OAuth authorization failed: {error}");
            }
            let code = callback
                .query_pairs()
                .find(|(key, _)| key == "code" || key == "authCode")
                .map(|(_, value)| value.into_owned())
                .context("OAuth callback did not contain a code")?;
            let response =
                b"HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nConnection: close\r\n\r\nLogin complete. You can close this window.";
            let _ = stream.write_all(response);
            Ok(code)
        })
        .await
        .context("OAuth callback worker failed")?
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountCredential {
    pub id: String,
    pub provider: AuthProvider,
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    pub token_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
}

impl AccountCredential {
    pub fn is_expired(&self, now: u64) -> bool {
        self.expires_at
            .is_some_and(|expires_at| now + 30 >= expires_at)
    }

    pub fn from_oauth_token(id: impl Into<String>, token: OAuthToken) -> Self {
        let id_token = token
            .raw
            .get("id_token")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let profile = id_token
            .as_deref()
            .map(extract_jwt_profile)
            .unwrap_or_else(|| extract_jwt_profile(&token.access_token));
        let expires_at = token
            .expires_at
            .or_else(|| extract_jwt_exp(&token.access_token));
        Self {
            id: id.into(),
            provider: token.provider,
            access_token: token.access_token,
            refresh_token: token.refresh_token,
            id_token,
            account_id: profile.account_id,
            token_type: token.token_type,
            expires_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JwtAccountInfo {
    pub email: Option<String>,
    pub plan: Option<String>,
    pub account_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedCodexAccount {
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub id_token: Option<String>,
    pub account_id: Option<String>,
    pub api_key: Option<String>,
    pub email: Option<String>,
    pub plan: Option<String>,
    pub expires_at: Option<u64>,
}

fn decode_jwt_payload(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let trimmed = payload.trim().trim_end_matches('=');
    if trimmed.is_empty() {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(trimmed).ok()?;
    serde_json::from_slice::<Value>(&bytes).ok()
}

pub fn extract_jwt_profile(token: &str) -> JwtAccountInfo {
    let Some(claims) = decode_jwt_payload(token) else {
        return JwtAccountInfo::default();
    };
    let auth_obj = claims
        .get("https://api.openai.com/auth")
        .and_then(Value::as_object);
    let profile_obj = claims
        .get("https://api.openai.com/profile")
        .and_then(Value::as_object);
    let non_empty_str = |v: Option<&Value>| -> Option<String> {
        v.and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let email = non_empty_str(claims.get("email"))
        .or_else(|| profile_obj.and_then(|m| non_empty_str(m.get("email"))));
    let plan = auth_obj
        .and_then(|m| {
            non_empty_str(m.get("chatgpt_plan_type"))
                .or_else(|| non_empty_str(m.get("plan_type")))
                .or_else(|| non_empty_str(m.get("plan")))
        })
        .or_else(|| non_empty_str(claims.get("plan_type")))
        .or_else(|| non_empty_str(claims.get("plan")));
    let account_id = auth_obj
        .and_then(|m| {
            non_empty_str(m.get("chatgpt_account_id"))
                .or_else(|| non_empty_str(m.get("account_id")))
        })
        .or_else(|| non_empty_str(claims.get("account_id")))
        .or_else(|| non_empty_str(claims.get("sub")));
    JwtAccountInfo {
        email,
        plan,
        account_id,
    }
}

pub fn extract_jwt_exp(token: &str) -> Option<u64> {
    let claims = decode_jwt_payload(token)?;
    claims.get("exp").and_then(Value::as_u64)
}

pub fn parse_codex_auth_json(raw: &str) -> Result<ParsedCodexAccount> {
    let root: Value = serde_json::from_str(raw).context("Codex auth JSON is invalid")?;
    let obj = root
        .as_object()
        .context("Codex auth JSON must be a JSON object")?;
    let tokens_obj = obj.get("tokens").and_then(Value::as_object);

    let pick_str = |key: &str| -> Option<String> {
        tokens_obj
            .and_then(|t| t.get(key))
            .or_else(|| obj.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };

    let access_token = pick_str("access_token").or_else(|| pick_str("accessToken"));
    let refresh_token = pick_str("refresh_token").or_else(|| pick_str("refreshToken"));
    let id_token = pick_str("id_token").or_else(|| pick_str("idToken"));
    let mut account_id = pick_str("account_id").or_else(|| pick_str("accountId"));
    let mut email = pick_str("email");
    let mut plan = pick_str("plan").or_else(|| pick_str("plan_type"));
    let api_key = obj
        .get("OPENAI_API_KEY")
        .or_else(|| obj.get("api_key"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut expires_at = tokens_obj
        .and_then(|t| t.get("expires_at"))
        .or_else(|| obj.get("expires_at"))
        .and_then(Value::as_u64);

    if let Some(ref id_tok) = id_token {
        let info = extract_jwt_profile(id_tok);
        if email.is_none() {
            email = info.email;
        }
        if plan.is_none() {
            plan = info.plan;
        }
        if account_id.is_none() {
            account_id = info.account_id;
        }
        if expires_at.is_none() {
            expires_at = extract_jwt_exp(id_tok);
        }
    }

    if let Some(ref acc_tok) = access_token {
        let info = extract_jwt_profile(acc_tok);
        if email.is_none() {
            email = info.email;
        }
        if plan.is_none() {
            plan = info.plan;
        }
        if account_id.is_none() {
            account_id = info.account_id;
        }
        if expires_at.is_none() {
            expires_at = extract_jwt_exp(acc_tok);
        }
    }

    Ok(ParsedCodexAccount {
        access_token,
        refresh_token,
        id_token,
        account_id,
        api_key,
        email,
        plan,
        expires_at,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CredentialRecord {
    pub provider: AuthProvider,
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub token_type: String,
    pub expires_at: Option<u64>,
}

impl From<OAuthToken> for CredentialRecord {
    fn from(token: OAuthToken) -> Self {
        Self {
            provider: token.provider,
            access_token: token.access_token,
            refresh_token: token.refresh_token,
            token_type: token.token_type,
            expires_at: token.expires_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredApiKey {
    pub api_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_base: Option<String>,
}

impl StoredApiKey {
    pub fn matches_api_base(&self, api_base: &str) -> bool {
        let Some(saved) = self.api_base.as_deref() else {
            return false;
        };
        let saved = saved.trim().trim_end_matches('/');
        let current = api_base.trim().trim_end_matches('/');
        !saved.is_empty() && saved == current
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct CredentialFile {
    version: u32,
    #[serde(default)]
    records: HashMap<AuthProvider, CredentialRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    api_key: Option<StoredApiKey>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    account_tokens: HashMap<String, AccountCredential>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    channel_keys: HashMap<String, StoredApiKey>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    named_secrets: HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct CredentialStore {
    path: PathBuf,
}

impl CredentialStore {
    pub fn default_path() -> PathBuf {
        resolve_default_credentials_path(
            std::env::var_os("CODEX_NATIVE_CREDENTIALS_FILE")
                .or_else(|| std::env::var_os("APP_CREDENTIALS_FILE"))
                .map(PathBuf::from),
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from),
        )
    }

    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    fn load_file(&self) -> Result<CredentialFile> {
        match fs::read(&self.path) {
            Ok(bytes) => Ok(serde_json::from_slice::<CredentialFile>(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(CredentialFile::default())
            }
            Err(error) => Err(error.into()),
        }
    }

    fn write_file(&self, file: &CredentialFile) -> Result<()> {
        if file.records.is_empty()
            && file.api_key.is_none()
            && file.account_tokens.is_empty()
            && file.channel_keys.is_empty()
            && file.named_secrets.is_empty()
        {
            match fs::remove_file(&self.path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            return Ok(());
        }
        let parent = self
            .path
            .parent()
            .context("credential store has no parent directory")?;
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        }
        let payload = serde_json::to_vec_pretty(&CredentialFile {
            version: 1,
            records: file.records.clone(),
            api_key: file.api_key.clone(),
            account_tokens: file.account_tokens.clone(),
            channel_keys: file.channel_keys.clone(),
            named_secrets: file.named_secrets.clone(),
        })?;
        let temp = parent.join(format!(".credentials-{}.tmp", random_urlsafe(12)));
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

    pub fn load(&self) -> Result<HashMap<AuthProvider, CredentialRecord>> {
        Ok(self.load_file()?.records)
    }

    pub fn save(&self, record: CredentialRecord) -> Result<()> {
        let mut file = self.load_file()?;
        file.records.insert(record.provider, record);
        self.write_file(&file)
    }

    pub fn remove(&self, provider: AuthProvider) -> Result<()> {
        let mut file = self.load_file()?;
        file.records.remove(&provider);
        self.write_file(&file)
    }

    pub fn load_api_key(&self) -> Result<Option<StoredApiKey>> {
        Ok(self.load_file()?.api_key)
    }

    pub fn save_api_key(&self, record: StoredApiKey) -> Result<()> {
        if record.api_key.trim().is_empty() {
            bail!("API key must not be empty");
        }
        let mut file = self.load_file()?;
        file.api_key = Some(record);
        self.write_file(&file)
    }

    pub fn remove_api_key(&self) -> Result<()> {
        let mut file = self.load_file()?;
        file.api_key = None;
        self.write_file(&file)
    }

    pub fn load_account_tokens(&self) -> Result<HashMap<String, AccountCredential>> {
        Ok(self.load_file()?.account_tokens)
    }

    pub fn get_account_token(&self, id: &str) -> Result<Option<AccountCredential>> {
        Ok(self.load_file()?.account_tokens.remove(id))
    }

    pub fn save_account_token(&self, cred: AccountCredential) -> Result<()> {
        if cred.id.trim().is_empty() || cred.access_token.trim().is_empty() {
            bail!("Account credential id and access token must not be empty");
        }
        let mut file = self.load_file()?;
        file.account_tokens.insert(cred.id.clone(), cred);
        self.write_file(&file)
    }

    pub fn remove_account_token(&self, id: &str) -> Result<()> {
        let mut file = self.load_file()?;
        file.account_tokens.remove(id);
        self.write_file(&file)
    }

    pub fn load_channel_keys(&self) -> Result<HashMap<String, StoredApiKey>> {
        Ok(self.load_file()?.channel_keys)
    }

    pub fn get_channel_key(&self, channel_id: &str) -> Result<Option<StoredApiKey>> {
        Ok(self.load_file()?.channel_keys.remove(channel_id))
    }

    pub fn save_channel_key(&self, channel_id: impl Into<String>, record: StoredApiKey) -> Result<()> {
        let channel_id = channel_id.into();
        if channel_id.trim().is_empty() || record.api_key.trim().is_empty() {
            bail!("Channel id and API key must not be empty");
        }
        let mut file = self.load_file()?;
        file.channel_keys.insert(channel_id, record);
        self.write_file(&file)
    }

    pub fn remove_channel_key(&self, channel_id: &str) -> Result<()> {
        let mut file = self.load_file()?;
        file.channel_keys.remove(channel_id);
        self.write_file(&file)
    }

    pub fn get_named_secret(&self, name: &str) -> Result<Option<String>> {
        Ok(self.load_file()?.named_secrets.remove(name.trim()))
    }

    pub fn save_named_secret(&self, name: &str, value: &str) -> Result<()> {
        let key = name.trim();
        anyhow::ensure!(!key.is_empty(), "Secret name must not be empty");
        let mut file = self.load_file()?;
        if value.trim().is_empty() {
            file.named_secrets.remove(key);
        } else {
            file.named_secrets.insert(key.to_string(), value.trim().to_string());
        }
        self.write_file(&file)
    }

    pub fn remove_named_secret(&self, name: &str) -> Result<()> {
        let mut file = self.load_file()?;
        file.named_secrets.remove(name.trim());
        self.write_file(&file)
    }
}

fn validate_oauth_endpoint(url: &Url) -> Result<()> {
    if url.scheme() != "https" && url.host_str() != Some("127.0.0.1") {
        bail!("OAuth endpoints must use HTTPS");
    }
    if url.username() != "" || url.password().is_some() || url.fragment().is_some() {
        bail!("OAuth endpoints must not contain credentials or fragments");
    }
    Ok(())
}

fn validate_redirect_uri(uri: &str) -> Result<()> {
    let parsed = Url::parse(uri).context("OAuth redirect URI is invalid")?;
    if parsed.scheme() != "http"
        || parsed.host_str() != Some("127.0.0.1")
        || parsed.path() != "/oauth/callback"
    {
        bail!("OAuth redirect URI must be a local 127.0.0.1 callback");
    }
    Ok(())
}

fn random_urlsafe(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    rand::rng().fill_bytes(&mut buffer);
    URL_SAFE_NO_PAD.encode(buffer)
}

fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    rand::rng().fill_bytes(&mut buffer);
    buffer.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn random_id_for_tests() -> String {
    random_urlsafe(12)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs()
}

fn default_token_type() -> String {
    "Bearer".into()
}

fn oauth_env_var(provider_prefix: &str, suffix: &str) -> Option<String> {
    ["CODEX_NATIVE", "APP"].into_iter().find_map(|namespace| {
        std::env::var(format!("{namespace}_{provider_prefix}_OAUTH_{suffix}")).ok()
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredCliCredential {
    pub provider: AuthProvider,
    pub source: String,
    pub label: String,
    pub api_key_or_token: Option<String>,
    pub base_url: Option<String>,
    pub wire_api: crate::provider_registry::WireApi,
}

/// Probes standard local CLI credential locations and environment variables for Anthropic,
/// Gemini, Azure OpenAI, AWS Bedrock, OpenAI, and DeepSeek without mutating any external files.
pub fn discover_external_cli_credentials() -> Vec<DiscoveredCliCredential> {
    let mut found = Vec::new();
    let home = crate::workspace_context::user_home_dir();

    if let Ok(key) = std::env::var("ANTHROPIC_API_KEY") {
        let trimmed = key.trim().to_string();
        if !trimmed.is_empty() {
            found.push(DiscoveredCliCredential {
                provider: AuthProvider::Anthropic,
                source: "env:ANTHROPIC_API_KEY".into(),
                label: "Anthropic (Env)".into(),
                api_key_or_token: Some(trimmed),
                base_url: Some("https://api.anthropic.com/v1".into()),
                wire_api: crate::provider_registry::WireApi::AnthropicMessages,
            });
        }
    }
    if let Ok(key) = std::env::var("GEMINI_API_KEY").or_else(|_| std::env::var("GOOGLE_API_KEY")) {
        let trimmed = key.trim().to_string();
        if !trimmed.is_empty() {
            found.push(DiscoveredCliCredential {
                provider: AuthProvider::Gemini,
                source: "env:GEMINI_API_KEY".into(),
                label: "Google Gemini (Env)".into(),
                api_key_or_token: Some(trimmed),
                base_url: Some("https://generativelanguage.googleapis.com/v1beta".into()),
                wire_api: crate::provider_registry::WireApi::GeminiNative,
            });
        }
    }
    if let Ok(key) = std::env::var("AZURE_OPENAI_API_KEY") {
        let trimmed = key.trim().to_string();
        if !trimmed.is_empty() {
            let base_url = std::env::var("AZURE_OPENAI_ENDPOINT")
                .ok()
                .map(|s| s.trim().trim_end_matches('/').to_string())
                .filter(|s| !s.is_empty());
            found.push(DiscoveredCliCredential {
                provider: AuthProvider::AzureOpenAi,
                source: "env:AZURE_OPENAI_API_KEY".into(),
                label: "Azure OpenAI (Env)".into(),
                api_key_or_token: Some(trimmed),
                base_url,
                wire_api: crate::provider_registry::WireApi::ChatCompletions,
            });
        }
    }
    if let Ok(tok) = std::env::var("AWS_BEARER_TOKEN_BEDROCK") {
        let trimmed = tok.trim().to_string();
        if !trimmed.is_empty() {
            let region = std::env::var("AWS_REGION")
                .or_else(|_| std::env::var("AWS_DEFAULT_REGION"))
                .unwrap_or_else(|_| "us-east-1".into());
            found.push(DiscoveredCliCredential {
                provider: AuthProvider::AwsBedrock,
                source: "env:AWS_BEARER_TOKEN_BEDROCK".into(),
                label: format!("AWS Bedrock ({})", region.trim()),
                api_key_or_token: Some(trimmed),
                base_url: Some(format!(
                    "https://bedrock-runtime.{}.amazonaws.com/openai/v1",
                    region.trim()
                )),
                wire_api: crate::provider_registry::WireApi::ChatCompletions,
            });
        }
    }

    if let Some(home_dir) = home {
        let claude_creds = home_dir.join(".claude").join(".credentials.json");
        if let Ok(raw) = fs::read_to_string(&claude_creds) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                let tok = val
                    .get("claudeAiOauth")
                    .and_then(|o| o.get("accessToken"))
                    .and_then(Value::as_str)
                    .or_else(|| val.get("apiKey").and_then(Value::as_str))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                if tok.is_some() {
                    found.push(DiscoveredCliCredential {
                        provider: AuthProvider::Anthropic,
                        source: claude_creds.display().to_string(),
                        label: "Claude Code Local Creds".into(),
                        api_key_or_token: tok,
                        base_url: Some("https://api.anthropic.com/v1".into()),
                        wire_api: crate::provider_registry::WireApi::AnthropicMessages,
                    });
                }
            }
        }
        let gemini_creds = home_dir.join(".gemini").join("oauth_creds.json");
        if let Ok(raw) = fs::read_to_string(&gemini_creds) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                let tok = val
                    .get("access_token")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                if tok.is_some() {
                    found.push(DiscoveredCliCredential {
                        provider: AuthProvider::Gemini,
                        source: gemini_creds.display().to_string(),
                        label: "Gemini CLI OAuth".into(),
                        api_key_or_token: tok,
                        base_url: Some("https://generativelanguage.googleapis.com/v1beta".into()),
                        wire_api: crate::provider_registry::WireApi::GeminiNative,
                    });
                }
            }
        }
    }

    found
}

fn resolve_default_credentials_path(
    explicit_file: Option<PathBuf>,
    home_dir: Option<PathBuf>,
) -> PathBuf {
    if let Some(file) = explicit_file.filter(|path| !path.as_os_str().is_empty()) {
        return file;
    }
    home_dir
        .filter(|path| !path.as_os_str().is_empty())
        .map(|home| home.join(".local/share/codex-native/credentials.json"))
        .unwrap_or_else(|| PathBuf::from("credentials.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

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
            store.get_account_token("acct-1").unwrap().unwrap().account_id.as_deref(),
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
        store.save_named_secret("gist_sync_passphrase", "s3cr3t").unwrap();
        assert_eq!(
            store.get_named_secret("gist_sync_passphrase").unwrap().as_deref(),
            Some("s3cr3t")
        );
        store.remove_named_secret("gist_sync_passphrase").unwrap();
        assert_eq!(store.get_named_secret("gist_sync_passphrase").unwrap(), None);
    }
}
