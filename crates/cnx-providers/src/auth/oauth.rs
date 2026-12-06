use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::net::TcpListener as StdTcpListener;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use url::Url;

use super::{
    default_token_type, random_hex, random_urlsafe, unix_now, validate_oauth_endpoint,
    validate_redirect_uri, AuthProvider, OAuthProviderConfig, OAuthToken,
};

#[derive(Debug, Deserialize)]
pub(super) struct OpenIdConfiguration {
    pub(super) authorization_endpoint: String,
    pub(super) token_endpoint: String,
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
        let resp = client
            .post(flow.base_url.join("oauth/cli/init")?)
            .bearer_auth(&flow.poll_token)
            .json(&json!({ "provider": provider_id }))
            .send()
            .await
            .context("Provider OAuth initialization failed")?
            .error_for_status()
            .context("Provider OAuth initialization returned an error")?;
        let raw = crate::proxy::read_response_text_bounded(resp, 512 * 1024)
            .await
            .context("Provider OAuth initialization body failed")?;
        let envelope: ProviderEnvelope<ProviderInitData> = serde_json::from_str(&raw)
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
        let resp = client
            .get(endpoint)
            .bearer_auth(&self.poll_token)
            .send()
            .await
            .context("Provider OAuth polling failed")?
            .error_for_status()
            .context("Provider OAuth polling returned an error")?;
        let raw = crate::proxy::read_response_text_bounded(resp, 512 * 1024)
            .await
            .context("Provider OAuth polling body failed")?;
        let envelope: ProviderEnvelope<serde_json::Value> =
            serde_json::from_str(&raw).context("Provider OAuth polling response was invalid")?;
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

    pub(super) fn poll_endpoint(&self) -> Result<Url> {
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
    let raw = crate::proxy::read_response_text_bounded(response, 512 * 1024)
        .await
        .context("OAuth token body read failed")?;
    let body: TokenResponse =
        serde_json::from_str(&raw).context("OAuth token response was invalid")?;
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
        listener
            .set_nonblocking(true)
            .context("failed to configure non-blocking OAuth callback listener")?;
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
        let async_listener = tokio::net::TcpListener::from_std(self.listener)
            .context("failed to convert OAuth callback listener to Tokio async socket")?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(300);

        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                bail!("OAuth login timed out waiting for browser callback");
            }
            let (mut stream, _address) = tokio::time::timeout(remaining, async_listener.accept())
                .await
                .context("OAuth login timed out waiting for browser callback")??;

            let mut request = vec![0u8; 16 * 1024];
            let length = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut request))
                .await
                .unwrap_or(Ok(0))
                .unwrap_or(0);
            if length == 0 {
                continue;
            }
            let Ok(req_text) = std::str::from_utf8(&request[..length]) else {
                let _ = stream
                    .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
                    .await;
                continue;
            };
            let Some(first_line) = req_text.lines().next() else {
                continue;
            };
            let Some(target) = first_line
                .strip_prefix("GET ")
                .and_then(|line| line.split_whitespace().next())
            else {
                let _ = stream
                    .write_all(b"HTTP/1.1 405 Method Not Allowed\r\nConnection: close\r\n\r\n")
                    .await;
                continue;
            };
            let Ok(callback) = Url::parse(&format!("http://localhost{target}")) else {
                continue;
            };
            if callback.path() != "/oauth/callback" && callback.path() != "/callback" {
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await;
                continue;
            }

            let state = callback
                .query_pairs()
                .find(|(key, _)| key == "state")
                .map(|(_, value)| value.into_owned())
                .unwrap_or_default();
            if state != expected_state {
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\nInvalid state",
                    )
                    .await;
                bail!("OAuth callback state did not match");
            }
            if let Some(error) = callback
                .query_pairs()
                .find(|(key, _)| key == "error")
                .map(|(_, value)| value.into_owned())
            {
                let _ = stream
                    .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\nAuthorization failed")
                    .await;
                bail!("OAuth authorization failed: {error}");
            }
            let code = callback
                .query_pairs()
                .find(|(key, _)| key == "code" || key == "authCode")
                .map(|(_, value)| value.into_owned())
                .context("OAuth callback did not contain a code")?;
            let response =
                b"HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nConnection: close\r\n\r\nLogin complete. You can close this window.";
            let _ = stream.write_all(response).await;
            let _ = stream.shutdown().await;
            return Ok(code);
        }
    }
}
