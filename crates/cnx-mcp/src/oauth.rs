//! OAuth 2.0 PKCE client support for remote Streamable HTTP MCP servers.

use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use cnx_providers::auth::CredentialStore;
use rand::Rng;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

const OAUTH_CALLBACK_TIMEOUT: Duration = Duration::from_secs(180);
const MAX_OAUTH_RESPONSE_BYTES: usize = 256 * 1024;

pub(crate) async fn read_bounded_http_text(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<String> {
    let cap_hint = resp
        .content_length()
        .and_then(|n| usize::try_from(n).ok())
        .map_or(4096, |n| n.min(max_bytes));
    let mut buf = Vec::with_capacity(cap_hint);
    while let Some(chunk) = resp
        .chunk()
        .await
        .context("Failed while streaming HTTP response body")?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            bail!("HTTP response body exceeded {} bytes limit", max_bytes);
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn shared_oauth_http_client() -> &'static Client {
    static CLIENT: std::sync::OnceLock<Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .pool_idle_timeout(Duration::from_secs(60))
            .build()
            .expect("failed to initialize MCP OAuth HTTP client")
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct McpOAuthConfig {
    pub client_id: String,
    pub client_secret: Option<String>,
    pub callback_port: Option<u16>,
    pub callback_url: Option<String>,
    pub authorization_url: Option<String>,
    pub token_url: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpOAuthToken {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default = "default_bearer")]
    pub token_type: String,
    #[serde(default)]
    pub expires_at_epoch_secs: Option<u64>,
}

fn default_bearer() -> String {
    "Bearer".to_string()
}

impl McpOAuthToken {
    pub fn is_expired(&self, now_secs: u64) -> bool {
        self.expires_at_epoch_secs
            .is_some_and(|exp| now_secs + 30 >= exp)
    }
}

pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs()
}

fn secret_key(server_id: &str) -> String {
    format!("mcp_oauth:{}", server_id.trim())
}

pub fn load_mcp_oauth_token_from_store(
    store: &CredentialStore,
    server_id: &str,
) -> Result<Option<McpOAuthToken>> {
    let Some(raw) = store.get_named_secret(&secret_key(server_id))? else {
        return Ok(None);
    };
    let parsed: McpOAuthToken =
        serde_json::from_str(&raw).context("Stored MCP OAuth token JSON is invalid")?;
    Ok(Some(parsed))
}

pub fn save_mcp_oauth_token_to_store(
    store: &CredentialStore,
    server_id: &str,
    token: &McpOAuthToken,
) -> Result<()> {
    let json = serde_json::to_string(token)?;
    store.save_named_secret(&secret_key(server_id), &json)
}

pub fn clear_mcp_oauth_token_in_store(store: &CredentialStore, server_id: &str) -> Result<()> {
    store.remove_named_secret(&secret_key(server_id))
}

pub fn load_mcp_oauth_token(server_id: &str) -> Result<Option<McpOAuthToken>> {
    let store = CredentialStore::new(CredentialStore::default_path());
    load_mcp_oauth_token_from_store(&store, server_id)
}

pub fn save_mcp_oauth_token(server_id: &str, token: &McpOAuthToken) -> Result<()> {
    let store = CredentialStore::new(CredentialStore::default_path());
    save_mcp_oauth_token_to_store(&store, server_id, token)
}

pub fn clear_mcp_oauth_token(server_id: &str) -> Result<()> {
    let store = CredentialStore::new(CredentialStore::default_path());
    clear_mcp_oauth_token_in_store(&store, server_id)
}

fn validate_endpoint(url: &Url) -> Result<()> {
    let is_local = matches!(url.host_str(), Some("127.0.0.1") | Some("localhost"));
    if url.scheme() != "https" && !is_local {
        bail!("MCP OAuth endpoint must use HTTPS: {}", url);
    }
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        bail!("MCP OAuth endpoint must not contain credentials or fragments");
    }
    Ok(())
}

fn random_urlsafe(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

#[derive(Debug, Deserialize)]
struct ProtectedResourceMetadata {
    #[serde(default)]
    authorization_servers: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct AuthServerMetadata {
    authorization_endpoint: Option<String>,
    token_endpoint: Option<String>,
    registration_endpoint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredOAuthMetadata {
    pub authorization_url: Url,
    pub token_url: Url,
    pub registration_endpoint: Option<Url>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct StoredDcrClient {
    client_id: String,
    client_secret: Option<String>,
}

fn dcr_secret_key(server_id: &str) -> String {
    format!("mcp_oauth_dcr:{}", server_id.trim())
}

pub fn load_dcr_client_from_store(
    store: &CredentialStore,
    server_id: &str,
) -> Result<Option<(String, Option<String>)>> {
    let Some(raw) = store.get_named_secret(&dcr_secret_key(server_id))? else {
        return Ok(None);
    };
    let parsed: StoredDcrClient =
        serde_json::from_str(&raw).context("Stored MCP OAuth DCR client JSON is invalid")?;
    if parsed.client_id.trim().is_empty() {
        return Ok(None);
    }
    Ok(Some((parsed.client_id, parsed.client_secret)))
}

pub fn save_dcr_client_to_store(
    store: &CredentialStore,
    server_id: &str,
    client_id: &str,
    client_secret: Option<&str>,
) -> Result<()> {
    let json = serde_json::to_string(&StoredDcrClient {
        client_id: client_id.to_string(),
        client_secret: client_secret.map(str::to_string),
    })?;
    store.save_named_secret(&dcr_secret_key(server_id), &json)
}

pub async fn register_dynamic_oauth_client(
    registration_endpoint: &Url,
    redirect_uri: &str,
) -> Result<(String, Option<String>)> {
    validate_endpoint(registration_endpoint)?;
    let http = shared_oauth_http_client();
    let resp = http
        .post(registration_endpoint.clone())
        .timeout(Duration::from_secs(15))
        .header("Accept", "application/json")
        .json(&serde_json::json!({
            "client_name": "Codex Native",
            "redirect_uris": [redirect_uri],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none"
        }))
        .send()
        .await
        .context("OAuth dynamic client registration request failed")?;
    let status = resp.status();
    let body = read_bounded_http_text(resp, MAX_OAUTH_RESPONSE_BYTES)
        .await
        .unwrap_or_default();
    if !status.is_success() {
        bail!(
            "OAuth dynamic client registration returned HTTP {status}: {}",
            body.chars().take(240).collect::<String>()
        );
    }
    let val: Value = serde_json::from_str(&body)
        .context("Invalid JSON from OAuth dynamic client registration")?;
    let client_id = val
        .get("client_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("DCR response missing 'client_id'"))?
        .to_string();
    let client_secret = val
        .get("client_secret")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok((client_id, client_secret))
}

fn parse_resource_metadata_from_www_auth(header: &str) -> Option<String> {
    for part in header.split(',') {
        let trimmed = part.trim();
        if let Some(rest) = trimmed
            .strip_prefix("resource_metadata=")
            .or_else(|| trimmed.strip_prefix("Bearer resource_metadata="))
        {
            let unquoted = rest.trim().trim_matches('"').trim_matches('\'');
            if !unquoted.is_empty() {
                return Some(unquoted.to_string());
            }
        }
    }
    None
}

async fn fetch_auth_server_metadata(
    http: &Client,
    issuer_or_meta: &str,
) -> Option<DiscoveredOAuthMetadata> {
    let base = Url::parse(issuer_or_meta).ok()?;
    let origin = format!(
        "{}://{}{}",
        base.scheme(),
        base.host_str()?,
        base.port().map(|p| format!(":{p}")).unwrap_or_default()
    );
    let candidates = [
        format!("{origin}/.well-known/oauth-authorization-server"),
        format!("{origin}/.well-known/openid-configuration"),
    ];
    for url in candidates {
        if cnx_providers::proxy::validate_public_http_url(&url).is_err() {
            continue;
        }
        let Ok(resp) = http.get(&url).timeout(Duration::from_secs(10)).send().await else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(body) = read_bounded_http_text(resp, MAX_OAUTH_RESPONSE_BYTES).await else {
            continue;
        };
        let Ok(meta) = serde_json::from_str::<AuthServerMetadata>(&body) else {
            continue;
        };
        if let (Some(a), Some(t)) = (meta.authorization_endpoint, meta.token_endpoint) {
            if let (Ok(au), Ok(tu)) = (Url::parse(&a), Url::parse(&t)) {
                if validate_endpoint(&au).is_ok() && validate_endpoint(&tu).is_ok() {
                    let registration_endpoint = meta
                        .registration_endpoint
                        .as_deref()
                        .and_then(|r| Url::parse(r).ok())
                        .filter(|u| validate_endpoint(u).is_ok());
                    return Some(DiscoveredOAuthMetadata {
                        authorization_url: au,
                        token_url: tu,
                        registration_endpoint,
                    });
                }
            }
        }
    }
    None
}

pub async fn discover_mcp_oauth_endpoints(
    server_url: &str,
    cfg: &McpOAuthConfig,
) -> Result<(Url, Url)> {
    let meta = discover_mcp_oauth_metadata(server_url, cfg).await?;
    Ok((meta.authorization_url, meta.token_url))
}

pub async fn discover_mcp_oauth_metadata(
    server_url: &str,
    cfg: &McpOAuthConfig,
) -> Result<DiscoveredOAuthMetadata> {
    if let (Some(a), Some(t)) = (
        cfg.authorization_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        cfg.token_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        let auth_url = Url::parse(a).context("Invalid MCP OAuth authorization_url")?;
        let token_url = Url::parse(t).context("Invalid MCP OAuth token_url")?;
        validate_endpoint(&auth_url)?;
        validate_endpoint(&token_url)?;
        return Ok(DiscoveredOAuthMetadata {
            authorization_url: auth_url,
            token_url,
            registration_endpoint: None,
        });
    }

    let parsed_server = Url::parse(server_url).context("Invalid MCP server URL")?;
    let host = parsed_server.host_str().unwrap_or("");
    let origin = format!(
        "{}://{}{}",
        parsed_server.scheme(),
        host,
        parsed_server
            .port()
            .map(|p| format!(":{p}"))
            .unwrap_or_default()
    );

    let http = shared_oauth_http_client();

    // 1. Check WWW-Authenticate header on unauthenticated request for RFC 9728 resource_metadata
    let mut prm_candidates = vec![format!("{origin}/.well-known/oauth-protected-resource")];
    if let Ok(resp) = http
        .get(server_url)
        .timeout(Duration::from_secs(10))
        .send()
        .await
    {
        if let Some(www) = resp
            .headers()
            .get("www-authenticate")
            .and_then(|v| v.to_str().ok())
        {
            if let Some(meta_url) = parse_resource_metadata_from_www_auth(www) {
                prm_candidates.insert(0, meta_url);
            }
        }
    }

    for prm_url in prm_candidates {
        if let Ok(resp) = http
            .get(&prm_url)
            .timeout(Duration::from_secs(10))
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(body) = read_bounded_http_text(resp, MAX_OAUTH_RESPONSE_BYTES).await {
                    if let Ok(prm) = serde_json::from_str::<ProtectedResourceMetadata>(&body) {
                        for issuer in prm.authorization_servers {
                            if let Some(meta) = fetch_auth_server_metadata(http, &issuer).await {
                                return Ok(meta);
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. Direct authorization-server discovery on server origin
    if let Some(meta) = fetch_auth_server_metadata(http, &origin).await {
        return Ok(meta);
    }

    // 3. Well-known fallback for GitHub Copilot MCP
    if host.eq_ignore_ascii_case("api.githubcopilot.com") || host.ends_with(".githubcopilot.com") {
        return Ok(DiscoveredOAuthMetadata {
            authorization_url: Url::parse("https://github.com/login/oauth/authorize")?,
            token_url: Url::parse("https://github.com/login/oauth/access_token")?,
            registration_endpoint: None,
        });
    }

    bail!("Unable to discover OAuth endpoints for MCP server '{server_url}'")
}

pub struct PendingMcpOAuthFlow {
    pub server_id: String,
    pub authorization_url: Url,
    pub token_url: Url,
    pub redirect_uri: String,
    pub expected_path: String,
    pub state: String,
    pub code_verifier: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    listener: TcpListener,
}

fn resolve_callback_bind(cfg: &McpOAuthConfig) -> Result<(u16, String, Option<String>)> {
    if let Some(raw_cb) = cfg
        .callback_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let parsed =
            Url::parse(raw_cb).with_context(|| format!("Invalid OAuth callback_url '{raw_cb}'"))?;
        anyhow::ensure!(
            parsed.scheme() == "http",
            "OAuth callback_url must use http:// loopback redirect (got '{}')",
            parsed.scheme()
        );
        anyhow::ensure!(
            parsed.username().is_empty()
                && parsed.password().is_none()
                && parsed.fragment().is_none(),
            "OAuth callback_url must not contain credentials or fragments"
        );
        let host = parsed
            .host_str()
            .map(|h| h.trim_matches(['[', ']']).to_ascii_lowercase())
            .unwrap_or_default();
        anyhow::ensure!(
            matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1"),
            "OAuth callback_url host must be loopback (127.0.0.1, localhost, or ::1), got '{host}'"
        );
        let port = cfg.callback_port.or_else(|| parsed.port()).unwrap_or(0);
        let path = if parsed.path().is_empty() {
            "/callback".to_string()
        } else {
            parsed.path().to_string()
        };
        return Ok((port, path, Some(raw_cb.to_string())));
    }
    Ok((
        cfg.callback_port.unwrap_or(0),
        "/callback".to_string(),
        None,
    ))
}

pub async fn begin_mcp_oauth(
    server_id: &str,
    server_url: &str,
    cfg: &McpOAuthConfig,
) -> Result<(Url, PendingMcpOAuthFlow)> {
    let meta = discover_mcp_oauth_metadata(server_url, cfg).await?;

    let (requested_port, expected_path, explicit_redirect) = resolve_callback_bind(cfg)?;
    let listener = match TcpListener::bind(("127.0.0.1", requested_port)).await {
        Ok(l) => l,
        Err(_) if requested_port != 0 => TcpListener::bind(("127.0.0.1", 0))
            .await
            .context("Failed to bind local OAuth callback listener")?,
        Err(err) => return Err(err).context("Failed to bind local OAuth callback listener"),
    };
    let actual_port = listener.local_addr()?.port();
    let redirect_uri = if requested_port != 0 && actual_port == requested_port {
        explicit_redirect
            .unwrap_or_else(|| format!("http://127.0.0.1:{actual_port}{expected_path}"))
    } else {
        format!("http://127.0.0.1:{actual_port}{expected_path}")
    };

    let (client_id, client_secret) = if !cfg.client_id.trim().is_empty() {
        (cfg.client_id.trim().to_string(), cfg.client_secret.clone())
    } else {
        let store = CredentialStore::new(CredentialStore::default_path());
        if let Ok(Some((cached_id, cached_secret))) = load_dcr_client_from_store(&store, server_id)
        {
            (cached_id, cached_secret)
        } else if let Some(ref reg_url) = meta.registration_endpoint {
            let (reg_id, reg_secret) =
                register_dynamic_oauth_client(reg_url, &redirect_uri).await?;
            let _ = save_dcr_client_to_store(&store, server_id, &reg_id, reg_secret.as_deref());
            (reg_id, reg_secret)
        } else {
            bail!(
                "MCP OAuth requires client_id or an authorization server supporting RFC 7591 Dynamic Client Registration"
            );
        }
    };

    let state = random_urlsafe(24);
    let code_verifier = random_urlsafe(48);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(code_verifier.as_bytes()));

    let mut authorization_url = meta.authorization_url;
    {
        let mut q = authorization_url.query_pairs_mut();
        q.append_pair("response_type", "code")
            .append_pair("client_id", &client_id)
            .append_pair("redirect_uri", &redirect_uri)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &state);
        if !cfg.scopes.is_empty() {
            q.append_pair("scope", &cfg.scopes.join(" "));
        }
    }

    let flow = PendingMcpOAuthFlow {
        server_id: server_id.to_string(),
        authorization_url: authorization_url.clone(),
        token_url: meta.token_url,
        redirect_uri,
        expected_path,
        state,
        code_verifier,
        client_id,
        client_secret,
        listener,
    };
    Ok((authorization_url, flow))
}

fn parse_http_request_target(raw: &str) -> Option<String> {
    let first_line = raw.lines().next()?;
    let mut parts = first_line.split_whitespace();
    let _method = parts.next()?;
    let target = parts.next()?;
    Some(target.to_string())
}

fn parse_token_response(body: &str) -> Result<McpOAuthToken> {
    let val: Value = serde_json::from_str(body).context("Invalid OAuth token JSON response")?;
    if let Some(err) = val.get("error").and_then(Value::as_str) {
        let desc = val
            .get("error_description")
            .and_then(Value::as_str)
            .unwrap_or("");
        bail!("OAuth token exchange failed ({err}): {desc}");
    }
    let access_token = val
        .get("access_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("OAuth token response missing access_token"))?
        .to_string();
    let refresh_token = val
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let token_type = val
        .get("token_type")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Bearer")
        .to_string();
    let expires_at_epoch_secs = val
        .get("expires_in")
        .and_then(Value::as_u64)
        .map(|secs| unix_now_secs().saturating_add(secs));

    Ok(McpOAuthToken {
        access_token,
        refresh_token,
        token_type,
        expires_at_epoch_secs,
    })
}

pub async fn wait_for_callback_and_exchange(flow: PendingMcpOAuthFlow) -> Result<McpOAuthToken> {
    let deadline = tokio::time::Instant::now() + OAUTH_CALLBACK_TIMEOUT;
    let code = loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            bail!("MCP OAuth login timed out waiting for browser callback");
        }
        let (mut stream, _) = tokio::time::timeout(remaining, flow.listener.accept())
            .await
            .context("MCP OAuth callback wait timed out")??;
        let mut buf = [0u8; 8192];
        let n = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut buf))
            .await
            .unwrap_or(Ok(0))
            .unwrap_or(0);
        let req_str = String::from_utf8_lossy(&buf[..n]);
        let Some(target) = parse_http_request_target(&req_str) else {
            continue;
        };
        let Ok(parsed) = Url::parse(&format!("http://127.0.0.1{target}")) else {
            continue;
        };
        if parsed.path() != flow.expected_path && parsed.path() != "/callback" {
            let _ = stream
                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                .await;
            continue;
        }
        let params: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
        if let Some(err) = params.get("error") {
            let escaped_err = err
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
                .replace('\'', "&#39;");
            let html = format!("<html><body><h3>OAuth failed: {escaped_err}</h3><p>You can close this window.</p></body></html>");
            let resp = format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n{}",
                html.len(),
                html
            );
            let _ = stream.write_all(resp.as_bytes()).await;
            bail!("MCP OAuth authorization denied: {err}");
        }
        if params.get("state").map(String::as_str) != Some(flow.state.as_str()) {
            let _ = stream
                .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 13\r\n\r\nInvalid state")
                .await;
            bail!("MCP OAuth callback state mismatch");
        }
        let Some(code) = params.get("code").cloned().filter(|c| !c.is_empty()) else {
            let _ = stream
                .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 12\r\n\r\nMissing code")
                .await;
            bail!("MCP OAuth callback missing authorization code");
        };
        let html = "<html><body><h3>Authorization successful</h3><p>You may close this tab and return to Codex Native.</p></body></html>";
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n{}",
            html.len(),
            html
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        let _ = stream.shutdown().await;
        break code;
    };

    let http = shared_oauth_http_client();
    let mut form: Vec<(&str, &str)> = vec![
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("redirect_uri", &flow.redirect_uri),
        ("client_id", &flow.client_id),
        ("code_verifier", &flow.code_verifier),
    ];
    if let Some(secret) = flow
        .client_secret
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        form.push(("client_secret", secret));
    }

    let resp = http
        .post(flow.token_url)
        .timeout(Duration::from_secs(20))
        .header("Accept", "application/json")
        .form(&form)
        .send()
        .await
        .context("MCP OAuth token exchange request failed")?;
    let status = resp.status();
    let body = read_bounded_http_text(resp, MAX_OAUTH_RESPONSE_BYTES)
        .await
        .unwrap_or_default();
    if !status.is_success() {
        bail!(
            "MCP OAuth token endpoint returned HTTP {status}: {}",
            body.chars().take(240).collect::<String>()
        );
    }
    parse_token_response(&body)
}

pub async fn refresh_mcp_oauth_token_if_needed(
    server_id: &str,
    server_url: &str,
    cfg: &McpOAuthConfig,
) -> Result<Option<McpOAuthToken>> {
    let store = CredentialStore::new(CredentialStore::default_path());
    refresh_mcp_oauth_token_if_needed_with_store(&store, server_id, server_url, cfg).await
}

pub async fn refresh_mcp_oauth_token_if_needed_with_store(
    store: &CredentialStore,
    server_id: &str,
    server_url: &str,
    cfg: &McpOAuthConfig,
) -> Result<Option<McpOAuthToken>> {
    let Some(existing) = load_mcp_oauth_token_from_store(store, server_id)? else {
        return Ok(None);
    };
    if !existing.is_expired(unix_now_secs()) {
        return Ok(Some(existing));
    }
    let Some(refresh_token) = existing.refresh_token.as_deref().filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let (_, token_url) = discover_mcp_oauth_endpoints(server_url, cfg).await?;
    let resolved_client = if !cfg.client_id.trim().is_empty() {
        (cfg.client_id.trim().to_string(), cfg.client_secret.clone())
    } else {
        load_dcr_client_from_store(store, server_id)?
            .ok_or_else(|| anyhow::anyhow!("Missing OAuth client_id for refresh"))?
    };
    let http = shared_oauth_http_client();
    let mut form: Vec<(&str, &str)> = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
        ("client_id", resolved_client.0.as_str()),
    ];
    if let Some(secret) = resolved_client
        .1
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        form.push(("client_secret", secret));
    }
    let resp = http
        .post(token_url)
        .timeout(Duration::from_secs(20))
        .header("Accept", "application/json")
        .form(&form)
        .send()
        .await?;
    if !resp.status().is_success() {
        return Ok(None);
    }
    let body = read_bounded_http_text(resp, MAX_OAUTH_RESPONSE_BYTES).await?;
    let mut refreshed = parse_token_response(&body)?;
    if refreshed.refresh_token.is_none() {
        refreshed.refresh_token = existing.refresh_token;
    }
    save_mcp_oauth_token_to_store(store, server_id, &refreshed)?;
    Ok(Some(refreshed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn discovers_explicit_or_github_copilot_oauth_endpoints() {
        let explicit = McpOAuthConfig {
            client_id: "cid".into(),
            authorization_url: Some("https://auth.example.com/authorize".into()),
            token_url: Some("https://auth.example.com/token".into()),
            ..Default::default()
        };
        let (a, t) = discover_mcp_oauth_endpoints("https://mcp.example.com/mcp", &explicit)
            .await
            .unwrap();
        assert_eq!(a.as_str(), "https://auth.example.com/authorize");
        assert_eq!(t.as_str(), "https://auth.example.com/token");

        let gh = McpOAuthConfig {
            client_id: "Iv23liTest".into(),
            ..Default::default()
        };
        let (ga, gt) = discover_mcp_oauth_endpoints("https://api.githubcopilot.com/mcp/", &gh)
            .await
            .unwrap();
        assert_eq!(ga.as_str(), "https://github.com/login/oauth/authorize");
        assert_eq!(gt.as_str(), "https://github.com/login/oauth/access_token");
    }

    #[test]
    fn mcp_oauth_token_roundtrips_in_credential_store() {
        let dir = tempfile::tempdir().unwrap();
        let store = CredentialStore::new(dir.path().join("creds.json"));
        assert!(load_mcp_oauth_token_from_store(&store, "codex-github")
            .unwrap()
            .is_none());

        let tok = McpOAuthToken {
            access_token: "gho_secret_123".into(),
            refresh_token: Some("ghr_refresh_456".into()),
            token_type: "Bearer".into(),
            expires_at_epoch_secs: Some(9_999_999_999),
        };
        save_mcp_oauth_token_to_store(&store, "codex-github", &tok).unwrap();
        let loaded = load_mcp_oauth_token_from_store(&store, "codex-github")
            .unwrap()
            .unwrap();
        assert_eq!(loaded, tok);

        clear_mcp_oauth_token_in_store(&store, "codex-github").unwrap();
        assert!(load_mcp_oauth_token_from_store(&store, "codex-github")
            .unwrap()
            .is_none());
    }

    #[test]
    fn dcr_client_roundtrips_in_credential_store() {
        let dir = tempfile::tempdir().unwrap();
        let store = CredentialStore::new(dir.path().join("creds.json"));
        save_dcr_client_to_store(&store, "linear-mcp", "dyn-cid-99", Some("dyn-sec")).unwrap();
        let loaded = load_dcr_client_from_store(&store, "linear-mcp")
            .unwrap()
            .unwrap();
        assert_eq!(loaded.0, "dyn-cid-99");
        assert_eq!(loaded.1.as_deref(), Some("dyn-sec"));
    }

    #[test]
    fn resolve_callback_bind_rejects_non_loopback_urls() {
        let bad = McpOAuthConfig {
            callback_url: Some("https://evil.example/cb".into()),
            ..Default::default()
        };
        assert!(resolve_callback_bind(&bad).is_err());

        let good = McpOAuthConfig {
            callback_url: Some("http://127.0.0.1:8765/oauth/cb".into()),
            ..Default::default()
        };
        let (port, path, explicit) = resolve_callback_bind(&good).unwrap();
        assert_eq!(port, 8765);
        assert_eq!(path, "/oauth/cb");
        assert_eq!(explicit.as_deref(), Some("http://127.0.0.1:8765/oauth/cb"));
    }
}
