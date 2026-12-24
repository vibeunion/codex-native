use std::path::Path;
use tokio::sync::mpsc;

use crate::agent::PiAgent;
use crate::auth::{
    refresh_access_token, AccountCredential, AuthProvider, CredentialStore, OAuthProviderConfig,
    StoredApiKey,
};
use crate::provider::LlmClient;
use crate::provider_registry::{
    ProviderRegistryStore, ResolvedAccountCandidate, ResolvedModelTarget,
};
use crate::types::{AgentEvent, Message, ModelConfig, ReasoningEffort, ReasoningSummaryMode};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnClientSettings {
    pub reasoning_effort: ReasoningEffort,
    pub reasoning_summary: ReasoningSummaryMode,
    pub web_search_enabled: bool,
    pub prompt_cache_retention: Option<String>,
    pub prompt_cache_key: Option<String>,
    pub service_tier: Option<String>,
    pub proxy_config: Option<cnx_providers::proxy::ProxyConfig>,
}

impl Default for TurnClientSettings {
    fn default() -> Self {
        Self {
            reasoning_effort: ReasoningEffort::Default,
            reasoning_summary: ReasoningSummaryMode::Auto,
            web_search_enabled: false,
            prompt_cache_retention: None,
            prompt_cache_key: None,
            service_tier: None,
            proxy_config: None,
        }
    }
}

impl TurnClientSettings {
    pub fn from_client(client: &LlmClient) -> Self {
        Self {
            reasoning_effort: client.reasoning_effort(),
            reasoning_summary: client.reasoning_summary(),
            web_search_enabled: client.web_search_enabled(),
            prompt_cache_retention: client.prompt_cache_retention().map(str::to_string),
            prompt_cache_key: client.prompt_cache_key().map(str::to_string),
            service_tier: client.service_tier().map(str::to_string),
            proxy_config: client.proxy_config().cloned(),
        }
    }

    pub fn build_client(&self, extra_headers: Vec<(String, String)>) -> LlmClient {
        self.apply_to_client(LlmClient::new(), extra_headers)
    }

    /// Re-applies turn client settings and replacement headers onto an existing `LlmClient`
    /// while preserving its retry policy, output schema, and custom wire provider.
    pub fn apply_to_client(
        &self,
        base_client: LlmClient,
        extra_headers: Vec<(String, String)>,
    ) -> LlmClient {
        base_client
            .with_proxy_config(self.proxy_config.clone())
            .with_extra_headers(extra_headers)
            .with_reasoning_effort(self.reasoning_effort)
            .with_reasoning_summary(self.reasoning_summary)
            .with_web_search(self.web_search_enabled)
            .with_prompt_cache_retention(self.prompt_cache_retention.clone())
            .with_prompt_cache_key(self.prompt_cache_key.clone())
            .with_service_tier(self.service_tier.clone())
    }
}

#[derive(Clone, Debug, Default)]
pub struct TurnFailoverOptions {
    pub active_account_id: Option<String>,
    pub fallback_accounts: Vec<ResolvedAccountCandidate>,
    pub fallback_targets: Vec<(ModelConfig, Vec<(String, String)>)>,
    pub client_settings: TurnClientSettings,
}

#[derive(Clone, Debug)]
pub struct ResolvedRuntimeTarget {
    pub model_config: ModelConfig,
    pub extra_headers: Vec<(String, String)>,
    pub active_account_id: Option<String>,
    pub fallback_accounts: Vec<ResolvedAccountCandidate>,
}

impl ResolvedRuntimeTarget {
    pub fn from_model_config(model_config: ModelConfig) -> Self {
        Self {
            model_config,
            extra_headers: Vec::new(),
            active_account_id: None,
            fallback_accounts: Vec::new(),
        }
    }

    pub fn failover_options_for_client(&self, client: &LlmClient) -> TurnFailoverOptions {
        TurnFailoverOptions {
            active_account_id: self.active_account_id.clone(),
            fallback_accounts: self.fallback_accounts.clone(),
            fallback_targets: Vec::new(),
            client_settings: TurnClientSettings::from_client(client),
        }
    }
}

pub fn normalize_provider_tag(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "responses" | "openai-responses" | "openai_responses" | "chatgpt" => {
            "openai-responses".into()
        }
        "anthropic" | "anthropic-messages" | "anthropic_messages" => "anthropic-messages".into(),
        "gemini" | "gemini-native" | "gemini_native" => "gemini-native".into(),
        "openai" | "openai-compatible" | "openai_compatible" | "chat_completions" => {
            "openai-compatible".into()
        }
        _ => raw.trim().to_string(),
    }
}

fn target_from_resolved_model(
    resolved: ResolvedModelTarget,
    base_config: &ModelConfig,
    clean_provider: Option<&str>,
) -> ResolvedRuntimeTarget {
    let mut extra_headers = Vec::new();
    if let Some(acct_hdr) = resolved.account_id_header {
        extra_headers.push(("chatgpt-account-id".to_string(), acct_hdr));
    }
    let mut cfg = ModelConfig {
        provider: resolved.wire_api.as_provider_tag().into(),
        model: resolved.model_id,
        api_base: Some(resolved.base_url),
        api_key: resolved.bearer_token,
        temperature: base_config.temperature,
        max_tokens: base_config.max_tokens,
    };
    if let Some(prov) = clean_provider {
        cfg.provider = normalize_provider_tag(prov);
    }
    ResolvedRuntimeTarget {
        model_config: cfg,
        extra_headers,
        active_account_id: resolved.active_account_id,
        fallback_accounts: resolved.fallback_accounts,
    }
}

/// Resolves a turn's `ModelConfig`, `chatgpt-account-id` header, active OAuth account ID,
/// and multi-account failover pool against `ProviderRegistryStore` and `CredentialStore`.
pub fn resolve_runtime_target(
    base_config: &ModelConfig,
    selected_model: Option<&str>,
    selected_provider: Option<&str>,
    provider_registry_path: Option<&Path>,
    credential_store_path: &Path,
) -> ResolvedRuntimeTarget {
    let clean_model = selected_model.map(str::trim).filter(|s| !s.is_empty());
    let clean_provider = selected_provider.map(str::trim).filter(|s| !s.is_empty());
    let env_key = base_config
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let creds = CredentialStore::new(credential_store_path.to_path_buf());

    if let Some(reg_path) = provider_registry_path.filter(|p| p.is_file()) {
        if let Ok(registry) = ProviderRegistryStore::for_path(reg_path.to_path_buf()).load() {
            if let Some(target_model) = clean_model {
                let fallback = env_key.map(|key| StoredApiKey {
                    api_key: key.to_string(),
                    api_base: base_config.api_base.clone(),
                });
                if let Some(resolved) =
                    registry.resolve_target(target_model, &creds, fallback.as_ref())
                {
                    return target_from_resolved_model(resolved, base_config, clean_provider);
                }
            } else if clean_provider.is_none() && env_key.is_none() {
                let candidate = registry
                    .resolve_active_target(&creds, None)
                    .or_else(|| registry.resolve_target(&base_config.model, &creds, None));
                if let Some(resolved) =
                    candidate.filter(|r| r.bearer_token.is_some() || r.active_account_id.is_some())
                {
                    return target_from_resolved_model(resolved, base_config, None);
                }
            }
        }
    }

    if clean_model.is_none() && clean_provider.is_none() {
        return ResolvedRuntimeTarget::from_model_config(base_config.clone());
    }

    let mut cfg = base_config.clone();
    let mut extra_headers = Vec::new();
    let mut active_account_id = None;
    if let Some(m) = clean_model {
        cfg.model = m.to_string();
    }
    if let Some(prov) = clean_provider {
        cfg.provider = normalize_provider_tag(prov);
        if let Some(auth_prov) = AuthProvider::parse(prov) {
            if cfg.api_key.as_deref().unwrap_or("").trim().is_empty() {
                if let Ok(acct_tokens) = creds.load_account_tokens() {
                    let mut matching: Vec<_> = acct_tokens
                        .into_values()
                        .filter(|c| c.provider == auth_prov && !c.access_token.trim().is_empty())
                        .collect();
                    matching.sort_by(|a, b| a.id.cmp(&b.id));
                    if let Some(primary) = matching.into_iter().next() {
                        if let Some(hdr) = primary.account_id {
                            extra_headers.push(("chatgpt-account-id".to_string(), hdr));
                        }
                        active_account_id = Some(primary.id);
                        cfg.api_key = Some(primary.access_token);
                    }
                }
                if cfg.api_key.as_deref().unwrap_or("").trim().is_empty() {
                    if let Ok(records) = creds.load() {
                        if let Some(record) = records.get(&auth_prov) {
                            cfg.api_key = Some(record.access_token.clone());
                        }
                    }
                }
            }
        }
    }

    ResolvedRuntimeTarget {
        model_config: cfg,
        extra_headers,
        active_account_id,
        fallback_accounts: Vec::new(),
    }
}

fn contains_http_status(msg: &str, code: &str) -> bool {
    let bytes = msg.as_bytes();
    let code_bytes = code.as_bytes();
    let mut start = 0usize;
    while let Some(rel) = msg[start..].find(code) {
        let idx = start + rel;
        let end = idx + code_bytes.len();
        let left_ok = idx == 0 || !bytes[idx - 1].is_ascii_digit();
        let right_ok = end >= bytes.len() || !bytes[end].is_ascii_digit();
        if left_ok && right_ok {
            return true;
        }
        start = end;
    }
    false
}

pub fn is_retryable_auth_or_limit_error(err: &anyhow::Error) -> bool {
    let err_str = err.to_string();
    let lower = err_str.to_ascii_lowercase();
    if lower.contains("model_not_found")
        || (lower.contains("model") && lower.contains("does not exist"))
    {
        return false;
    }
    contains_http_status(&err_str, "401")
        || contains_http_status(&err_str, "403")
        || contains_http_status(&err_str, "429")
}

pub fn is_model_failover_error(err: &anyhow::Error) -> bool {
    let err_str = err.to_string().to_ascii_lowercase();
    ["429", "500", "502", "503", "504", "529"]
        .iter()
        .any(|code| contains_http_status(&err_str, code))
        || err_str.contains("model_not_found")
        || (err_str.contains("model") && err_str.contains("does not exist"))
        || err_str.contains("overloaded")
        || err_str.contains("timed out")
        || err_str.contains("rate limit")
        || err_str.contains("rate-limit")
}

pub async fn refresh_expired_account_token(
    creds: &CredentialStore,
    active_account_id: &str,
) -> Option<String> {
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let cred = creds.get_account_token(active_account_id).ok().flatten()?;
    if !cred.is_expired(now_secs) {
        return None;
    }
    let refresh_tok = cred.refresh_token.as_deref()?;
    let cfg = OAuthProviderConfig::from_environment(cred.provider).ok()?;
    let new_tok = refresh_access_token(&crate::auth::shared_auth_http_client(), &cfg, refresh_tok)
        .await
        .ok()?;
    let updated = AccountCredential::from_oauth_token(active_account_id.to_string(), new_tok);
    let access_token = updated.access_token.clone();
    if let Err(err) = creds.save_account_token(updated) {
        tracing::warn!(
            "Failed to persist refreshed OAuth token for account {active_account_id}: {err}"
        );
    }
    Some(access_token)
}

pub async fn run_turn_with_failover(
    mut agent: PiAgent,
    mut messages: Vec<Message>,
    event_tx: mpsc::Sender<AgentEvent>,
    creds: CredentialStore,
    failover: TurnFailoverOptions,
) -> (anyhow::Result<()>, Vec<Message>) {
    if let Some(ref acct_id) = failover.active_account_id {
        if let Some(refreshed_token) = refresh_expired_account_token(&creds, acct_id).await {
            agent.model_config.api_key = Some(refreshed_token);
        }
    }

    let non_system_count = |msgs: &[Message]| -> usize {
        msgs.iter()
            .filter(|m| m.role != crate::types::Role::System)
            .count()
    };
    let initial_non_system_len = non_system_count(&messages);
    let mut outcome = agent.run_turn(&mut messages, event_tx.clone()).await;

    if let Err(ref err) = outcome {
        if is_retryable_auth_or_limit_error(err)
            && non_system_count(&messages) == initial_non_system_len
            && !failover.fallback_accounts.is_empty()
        {
            let total_fallbacks = failover.fallback_accounts.len();
            for (idx, candidate) in failover.fallback_accounts.into_iter().enumerate() {
                let token = refresh_expired_account_token(&creds, &candidate.account_id)
                    .await
                    .unwrap_or(candidate.bearer_token);
                let mut retry_headers = Vec::new();
                if let Some(hdr) = candidate.account_id_header {
                    retry_headers.push(("chatgpt-account-id".to_string(), hdr));
                }
                let _ = event_tx.try_send(AgentEvent::provider_retry(
                    idx + 1,
                    total_fallbacks,
                    0,
                    format!("Account failover -> {}", candidate.label),
                ));
                agent.model_config.api_key = Some(token);
                agent.client = failover
                    .client_settings
                    .apply_to_client(agent.client.clone(), retry_headers);
                let retry_outcome = agent.run_turn(&mut messages, event_tx.clone()).await;
                if retry_outcome.is_ok() {
                    outcome = retry_outcome;
                    break;
                }
                outcome = retry_outcome;
            }
        }
    }

    if let Err(ref err) = outcome {
        if is_model_failover_error(err)
            && non_system_count(&messages) == initial_non_system_len
            && !failover.fallback_targets.is_empty()
        {
            let total_fallbacks = failover.fallback_targets.len();
            for (idx, (fb_model, fb_headers)) in failover.fallback_targets.into_iter().enumerate() {
                let _ = event_tx.try_send(AgentEvent::provider_retry(
                    idx + 1,
                    total_fallbacks,
                    0,
                    format!("Failover -> {}", fb_model.model),
                ));
                agent.model_config = fb_model;
                agent.client = failover
                    .client_settings
                    .apply_to_client(agent.client.clone(), fb_headers);
                let fb_outcome = agent.run_turn(&mut messages, event_tx.clone()).await;
                if fb_outcome.is_ok() {
                    outcome = fb_outcome;
                    break;
                }
                outcome = fb_outcome;
            }
        }
    }

    (outcome, messages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::RetryPolicy;
    use serde_json::Value;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Reads one HTTP/1.1 request through `Content-Length` before the caller replies.
    ///
    /// `PiAgent` posts the system prompt and every tool schema. That body is larger
    /// than one 4096-byte read. Answering early makes Windows reset the socket
    /// (os error 10054) while the client is still sending, so the failure is a
    /// transport error rather than HTTP 401 and account failover never runs.
    async fn read_full_http_request(socket: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
        let mut buf = Vec::new();
        loop {
            let mut chunk = [0u8; 8192];
            let n = socket.read(&mut chunk).await.expect("read HTTP request");
            assert!(n > 0, "EOF before the HTTP request was complete");
            buf.extend_from_slice(&chunk[..n]);
            if let Some(end) = buf.windows(4).position(|b| b == b"\r\n\r\n") {
                let header_end = end + 4;
                let headers = String::from_utf8_lossy(&buf[..end]).into_owned();
                let len = headers
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .expect("Content-Length");
                if buf.len() >= header_end + len {
                    return (headers, buf[header_end..header_end + len].to_vec());
                }
            }
            assert!(buf.len() <= 8 * 1024 * 1024, "HTTP request exceeded 8 MiB");
        }
    }

    fn http_header_value<'a>(headers: &'a str, name: &str) -> &'a str {
        headers
            .lines()
            .find(|line| {
                line.len() > name.len()
                    && line.as_bytes().get(name.len()) == Some(&b':')
                    && line[..name.len()].eq_ignore_ascii_case(name)
            })
            .map(|line| line[name.len() + 1..].trim())
            .unwrap_or("")
    }

    #[test]
    fn failover_error_predicates_classify_auth_and_transient_errors() {
        assert!(is_retryable_auth_or_limit_error(&anyhow::anyhow!(
            "HTTP 401 unauthorized"
        )));
        assert!(is_retryable_auth_or_limit_error(&anyhow::anyhow!(
            "HTTP 429 rate limited"
        )));
        assert!(!is_retryable_auth_or_limit_error(&anyhow::anyhow!(
            "HTTP 500 internal error"
        )));

        assert!(is_model_failover_error(&anyhow::anyhow!(
            "HTTP 503 service overloaded"
        )));
        assert!(is_model_failover_error(&anyhow::anyhow!(
            "request timed out waiting for headers"
        )));
        assert!(!is_model_failover_error(&anyhow::anyhow!(
            "HTTP 400 invalid schema"
        )));
        assert!(!is_retryable_auth_or_limit_error(&anyhow::anyhow!(
            "connection to port 14290 failed"
        )));
        assert!(!is_model_failover_error(&anyhow::anyhow!(
            "5000 tokens exceeded"
        )));
        assert!(is_model_failover_error(&anyhow::anyhow!(
            "status 503 upstream overloaded"
        )));
    }

    #[test]
    fn client_settings_configures_reasoning_and_service_tier_and_roundtrips() {
        let settings = TurnClientSettings {
            reasoning_effort: ReasoningEffort::High,
            reasoning_summary: ReasoningSummaryMode::Detailed,
            web_search_enabled: true,
            prompt_cache_retention: Some("24h".into()),
            prompt_cache_key: Some("sess-1".into()),
            service_tier: Some("flex".into()),
            proxy_config: None,
        };
        let client = settings.build_client(vec![("x-test".into(), "1".into())]);
        assert_eq!(client.reasoning_effort(), ReasoningEffort::High);
        assert_eq!(client.reasoning_summary(), ReasoningSummaryMode::Detailed);
        assert_eq!(client.service_tier(), Some("flex"));
        assert_eq!(TurnClientSettings::from_client(&client), settings);
    }

    #[tokio::test]
    async fn run_turn_with_failover_rotates_accounts_on_401_and_forwards_account_header() {
        let tmp = tempfile::tempdir().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_base = format!("http://{}/v1", listener.local_addr().unwrap());

        let (seen_hdrs_tx, seen_hdrs_rx) =
            tokio::sync::oneshot::channel::<(String, String, String)>();
        let server = tokio::spawn(async move {
            // Request 1 (primary account): returns 401 only after the body is consumed.
            let (mut s1, _) = listener.accept().await.unwrap();
            let (headers1, body1) = read_full_http_request(&mut s1).await;
            let auth1 = http_header_value(&headers1, "authorization").to_string();
            let primary_body_len = body1.len();
            s1.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: 27\r\nConnection: close\r\n\r\n{\"error\":\"token_revoked\"}\n\n",
            )
            .await
            .unwrap();
            let _ = s1.shutdown().await;
            assert!(
                primary_body_len > 4096,
                "agent chat body is {primary_body_len} bytes; one 4096-byte read cannot finish it"
            );

            // Request 2 (fallback account): succeeds with SSE reply and carries chatgpt-account-id.
            let (mut s2, _) = listener.accept().await.unwrap();
            let (headers2, _body2) = read_full_http_request(&mut s2).await;
            let auth2 = http_header_value(&headers2, "authorization").to_string();
            let acct2 = http_header_value(&headers2, "chatgpt-account-id").to_string();
            let _ = seen_hdrs_tx.send((auth1, auth2, acct2));
            let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"recovered on backup\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                sse.len(),
                sse
            );
            s2.write_all(resp.as_bytes()).await.unwrap();
            let _ = s2.shutdown().await;
        });

        let mut agent = PiAgent::new(
            tmp.path(),
            ModelConfig {
                provider: "openai-compatible".into(),
                model: "gpt-5.4".into(),
                api_base: Some(api_base),
                api_key: Some("tok-primary-bad".into()),
                temperature: 0.0,
                max_tokens: Some(64),
            },
        );
        agent.client = LlmClient::new()
            .with_retry_policy(RetryPolicy::disabled())
            .with_extra_headers(vec![("chatgpt-account-id".into(), "org-primary".into())]);

        let settings = TurnClientSettings::from_client(&agent.client);
        let failover = TurnFailoverOptions {
            active_account_id: Some("acct-1".into()),
            fallback_accounts: vec![ResolvedAccountCandidate {
                account_id: "acct-2".into(),
                label: "Backup Plus".into(),
                bearer_token: "tok-backup-good".into(),
                account_id_header: Some("org-backup-2".into()),
            }],
            fallback_targets: Vec::new(),
            client_settings: settings,
        };

        let creds = CredentialStore::new(tmp.path().join("creds.json"));
        let (tx, _rx) = mpsc::channel(32);
        let (res, msgs) =
            run_turn_with_failover(agent, vec![Message::user("hi")], tx, creds, failover).await;
        res.expect("failover to backup account should succeed");
        assert!(msgs
            .iter()
            .any(|m| m.content.contains("recovered on backup")));

        let (auth1, auth2, acct2) = seen_hdrs_rx.await.unwrap();
        assert!(auth1.contains("tok-primary-bad"));
        assert!(auth2.contains("tok-backup-good"));
        assert!(acct2.contains("org-backup-2"));
        let _ = Value::Null;
        server.await.unwrap();
    }
}
