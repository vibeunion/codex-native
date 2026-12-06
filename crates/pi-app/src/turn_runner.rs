use pi_agent_core::{
    auth::{refresh_access_token, AccountCredential, CredentialStore, OAuthProviderConfig},
    provider_registry::ResolvedAccountCandidate,
    AgentEvent, LlmClient, Message, ModelConfig, PiAgent, ReasoningEffort,
};
use tokio::sync::mpsc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnClientSettings {
    pub reasoning_effort: ReasoningEffort,
    pub web_search_enabled: bool,
    pub prompt_cache_retention: Option<String>,
    pub prompt_cache_key: Option<String>,
    pub service_tier: Option<String>,
}

impl TurnClientSettings {
    pub fn build_client(&self, extra_headers: Vec<(String, String)>) -> LlmClient {
        LlmClient::new()
            .with_extra_headers(extra_headers)
            .with_reasoning_effort(self.reasoning_effort)
            .with_web_search(self.web_search_enabled)
            .with_prompt_cache_retention(self.prompt_cache_retention.clone())
            .with_prompt_cache_key(self.prompt_cache_key.clone())
            .with_service_tier(self.service_tier.clone())
    }
}

#[derive(Clone, Debug)]
pub struct TurnFailoverOptions {
    pub active_account_id: Option<String>,
    pub fallback_accounts: Vec<ResolvedAccountCandidate>,
    pub fallback_targets: Vec<(ModelConfig, Vec<(String, String)>)>,
    pub client_settings: TurnClientSettings,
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
    contains_http_status(&err_str, "401")
        || contains_http_status(&err_str, "403")
        || contains_http_status(&err_str, "429")
}

pub fn is_model_failover_error(err: &anyhow::Error) -> bool {
    let err_str = err.to_string().to_ascii_lowercase();
    ["429", "500", "502", "503", "504", "529"]
        .iter()
        .any(|code| contains_http_status(&err_str, code))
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
    let new_tok = refresh_access_token(
        &pi_agent_core::auth::shared_auth_http_client(),
        &cfg,
        refresh_tok,
    )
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

    let initial_len = messages.len();
    let mut outcome = agent.run_turn(&mut messages, event_tx.clone()).await;

    if let Err(ref err) = outcome {
        if is_retryable_auth_or_limit_error(err)
            && messages.len() == initial_len
            && !failover.fallback_accounts.is_empty()
        {
            for candidate in failover.fallback_accounts {
                let mut retry_headers = Vec::new();
                if let Some(hdr) = candidate.account_id_header {
                    retry_headers.push(("chatgpt-account-id".to_string(), hdr));
                }
                agent.model_config.api_key = Some(candidate.bearer_token);
                agent.client = failover.client_settings.build_client(retry_headers);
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
            && messages.len() == initial_len
            && !failover.fallback_targets.is_empty()
        {
            for (idx, (fb_model, fb_headers)) in failover.fallback_targets.into_iter().enumerate() {
                let _ = event_tx.try_send(AgentEvent::ProviderRetry {
                    attempt: idx + 1,
                    max_retries: 1,
                    delay_ms: 0,
                    reason: format!("Failover -> {}", fb_model.model),
                });
                agent.model_config = fb_model;
                agent.client = failover.client_settings.build_client(fb_headers);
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
    fn client_settings_configures_reasoning_and_service_tier() {
        let settings = TurnClientSettings {
            reasoning_effort: ReasoningEffort::High,
            web_search_enabled: true,
            prompt_cache_retention: Some("24h".into()),
            prompt_cache_key: Some("sess-1".into()),
            service_tier: Some("flex".into()),
        };
        let client = settings.build_client(vec![("x-test".into(), "1".into())]);
        assert_eq!(client.reasoning_effort(), ReasoningEffort::High);
        assert_eq!(client.service_tier(), Some("flex"));
    }
}
