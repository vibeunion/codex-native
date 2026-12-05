mod anthropic;
mod gemini;
mod responses;
mod stream;
#[cfg(test)]
mod tests;

use anyhow::{bail, Context, Result};
use futures::StreamExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, AUTHORIZATION, CONTENT_TYPE};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::mpsc;

use crate::types::{
    AgentEvent, ImageAttachment, Message, ModelConfig, ProviderRateLimitInfo, ReasoningEffort, Role,
};
use anthropic::{anthropic_headers, anthropic_request_body, anthropic_request_url, AnthropicStream};
use gemini::{gemini_headers, gemini_request_body, gemini_request_url, GeminiStream};
use responses::{responses_request_body, responses_request_url, ResponsesStream};
use stream::ResponseStream;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    pub max_retries: usize,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 3,
            initial_backoff: Duration::from_millis(500),
            max_backoff: Duration::from_secs(16),
        }
    }
}

impl RetryPolicy {
    pub const fn disabled() -> Self {
        Self {
            max_retries: 0,
            initial_backoff: Duration::from_millis(0),
            max_backoff: Duration::from_secs(0),
        }
    }
}

#[derive(Clone, Copy)]
struct RequestTimeouts {
    total: Duration,
    headers: Duration,
    idle: Duration,
}

impl Default for RequestTimeouts {
    fn default() -> Self {
        Self {
            total: Duration::from_secs(300),
            headers: Duration::from_secs(30),
            idle: Duration::from_secs(60),
        }
    }
}

#[derive(Clone)]
pub struct LlmClient {
    client: reqwest::Client,
    timeouts: RequestTimeouts,
    retry_policy: RetryPolicy,
    extra_headers: Vec<(String, String)>,
    reasoning_effort: ReasoningEffort,
    web_search_enabled: bool,
    prompt_cache_retention: Option<String>,
    prompt_cache_key: Option<String>,
}

impl LlmClient {
    pub fn new() -> Self {
        let mut s = Self::with_timeouts(RequestTimeouts::default());
        s.retry_policy = RetryPolicy::default();
        s
    }

    fn with_timeouts(timeouts: RequestTimeouts) -> Self {
        Self {
            client: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .build()
                .expect("failed to initialize the LLM HTTP client"),
            timeouts,
            retry_policy: RetryPolicy::disabled(),
            extra_headers: Vec::new(),
            reasoning_effort: ReasoningEffort::Default,
            web_search_enabled: false,
            prompt_cache_retention: None,
            prompt_cache_key: None,
        }
    }

    pub fn with_retry_policy(mut self, policy: RetryPolicy) -> Self {
        self.retry_policy = policy;
        self
    }

    pub fn with_extra_headers(mut self, headers: Vec<(String, String)>) -> Self {
        self.extra_headers = headers;
        self
    }

    pub fn with_reasoning_effort(mut self, effort: ReasoningEffort) -> Self {
        self.reasoning_effort = effort;
        self
    }

    pub fn with_web_search(mut self, enabled: bool) -> Self {
        self.web_search_enabled = enabled;
        self
    }

    pub fn with_prompt_cache_retention(mut self, retention: Option<String>) -> Self {
        self.prompt_cache_retention = retention
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        self
    }

    pub fn with_prompt_cache_key(mut self, key: Option<String>) -> Self {
        self.prompt_cache_key = key.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        self
    }

    pub async fn fetch_models(&self, api_base: &str, api_key: Option<&str>) -> Result<Vec<String>> {
        let mut url = reqwest::Url::parse(api_base.trim()).context("Invalid provider Base URL")?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            bail!("Provider Base URL must be an HTTP(S) URL without credentials");
        }
        let path = url.path().trim_end_matches('/');
        let path = path
            .strip_suffix("/chat/completions")
            .or_else(|| path.strip_suffix("/responses"))
            .unwrap_or(path);
        url.set_path(&format!("{path}/models"));

        let mut headers = request_headers(api_key)?;
        append_extra_headers(&mut headers, &self.extra_headers)?;

        let response = tokio::time::timeout(
            Duration::from_secs(15),
            self.client.get(url).headers(headers).send(),
        )
        .await
        .context("Fetching models timed out")?
        .map_err(reqwest::Error::without_url)
        .context("Failed to connect to provider /models endpoint")?;

        if !response.status().is_success() {
            let status = response.status();
            let details = self
                .error_details(response)
                .await
                .unwrap_or_else(|_| String::new());
            let redacted = redact_credential(&details, api_key);
            bail!("Provider /models returned {status}: {redacted}");
        }

        let payload: Value = response
            .json()
            .await
            .context("Provider /models returned invalid JSON")?;
        let mut ids = Vec::new();
        if let Some(items) = payload.get("data").and_then(Value::as_array) {
            for item in items {
                if let Some(id) = item.get("id").and_then(Value::as_str) {
                    let trimmed = id.trim();
                    if !trimmed.is_empty() {
                        ids.push(trimmed.to_string());
                    }
                }
            }
        } else if let Some(items) = payload.as_array() {
            for item in items {
                if let Some(id) = item
                    .as_str()
                    .or_else(|| item.get("id").and_then(Value::as_str))
                {
                    let trimmed = id.trim();
                    if !trimmed.is_empty() {
                        ids.push(trimmed.to_string());
                    }
                }
            }
        }
        ids.sort();
        ids.dedup();
        Ok(ids)
    }

    pub async fn stream_chat(
        &self,
        config: &ModelConfig,
        messages: &[Message],
        tools: Option<Value>,
        tx: mpsc::Sender<AgentEvent>,
    ) -> Result<Message> {
        let completed = self.stream_chat_inner(config, messages, tools, tx).await;
        completed.map_err(|error| {
            anyhow::anyhow!(redact_credential(
                &format!("{error:#}"),
                config.api_key.as_deref()
            ))
        })
    }

    async fn stream_chat_inner(
        &self,
        config: &ModelConfig,
        messages: &[Message],
        tools: Option<Value>,
        tx: mpsc::Sender<AgentEvent>,
    ) -> Result<Message> {
        let deadline = tokio::time::Instant::now() + self.timeouts.total;
        let use_anthropic = config.uses_anthropic_api();
        let use_gemini = !use_anthropic && config.uses_gemini_api();
        let use_responses = !use_anthropic && !use_gemini && config.uses_responses_api();

        let url = if use_anthropic {
            anthropic_request_url(config.api_base.as_deref())?
        } else if use_gemini {
            gemini_request_url(config.api_base.as_deref(), &config.model)?
        } else if use_responses {
            responses_request_url(config.api_base.as_deref())?
        } else {
            request_url(config.api_base.as_deref())?
        };
        let body = if use_anthropic {
            anthropic_request_body(
                config,
                messages,
                tools,
                self.reasoning_effort,
                self.prompt_cache_retention.is_some(),
            )?
        } else if use_gemini {
            gemini_request_body(config, messages, tools, self.reasoning_effort)?
        } else if use_responses {
            let mut req = responses_request_body(
                config,
                messages,
                tools,
                self.reasoning_effort,
                self.web_search_enabled,
            )?;
            if let Some(retention) = &self.prompt_cache_retention {
                req["prompt_cache_retention"] = json!(retention);
            }
            if let Some(cache_key) = &self.prompt_cache_key {
                req["prompt_cache_key"] = json!(cache_key);
            }
            req
        } else {
            request_body(config, messages, tools, self.reasoning_effort)?
        };
        let mut headers = if use_anthropic {
            anthropic_headers(config.api_key.as_deref(), self.prompt_cache_retention.is_some())?
        } else if use_gemini {
            gemini_headers(config.api_key.as_deref())?
        } else {
            request_headers(config.api_key.as_deref())?
        };
        append_extra_headers(&mut headers, &self.extra_headers)?;

        let max_attempts = self.retry_policy.max_retries.saturating_add(1);
        let mut attempt = 0usize;
        let response = loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                bail!("LLM request exceeded its deadline before completing retries");
            }
            let request = self
                .client
                .post(url.clone())
                .headers(headers.clone())
                .json(&body);
            let header_deadline = deadline.min(tokio::time::Instant::now() + self.timeouts.headers);
            let send_res = tokio::time::timeout_at(header_deadline, request.send()).await;

            match send_res {
                Ok(Ok(resp)) if resp.status().is_success() => break resp,
                Ok(Ok(resp)) => {
                    let status = resp.status();
                    let retry_after = parse_retry_after(resp.headers(), self.retry_policy.max_backoff);
                    let message = self.http_error(resp, deadline).await;
                    let message = redact_credential(&message, config.api_key.as_deref());
                    if is_retryable_status(status) && attempt + 1 < max_attempts {
                        let delay = compute_retry_delay(self.retry_policy, attempt, retry_after);
                        attempt += 1;
                        let _ = tx.try_send(AgentEvent::ProviderRetry {
                            attempt,
                            max_retries: self.retry_policy.max_retries,
                            delay_ms: delay.as_millis() as u64,
                            reason: format!("HTTP {status}"),
                        });
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                    let _ = tx.try_send(AgentEvent::Error(message.clone()));
                    bail!(message);
                }
                Ok(Err(err)) => {
                    let err_no_url = err.without_url();
                    if attempt + 1 < max_attempts {
                        let delay = compute_retry_delay(self.retry_policy, attempt, None);
                        attempt += 1;
                        let err_text =
                            redact_credential(&format!("{err_no_url:#}"), config.api_key.as_deref());
                        let _ = tx.try_send(AgentEvent::ProviderRetry {
                            attempt,
                            max_retries: self.retry_policy.max_retries,
                            delay_ms: delay.as_millis() as u64,
                            reason: format!("Transient connection error: {err_text}"),
                        });
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                    return Err(err_no_url).context("Failed to receive LLM response");
                }
                Err(_) => {
                    if attempt + 1 < max_attempts {
                        let delay = compute_retry_delay(self.retry_policy, attempt, None);
                        attempt += 1;
                        let _ = tx.try_send(AgentEvent::ProviderRetry {
                            attempt,
                            max_retries: self.retry_policy.max_retries,
                            delay_ms: delay.as_millis() as u64,
                            reason: "Response headers timed out".into(),
                        });
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                    bail!("LLM response headers timed out");
                }
            }
        };
        if let Some(rate_info) = parse_rate_limit_headers(response.headers()) {
            let _ = tx.try_send(AgentEvent::ProviderTelemetry(rate_info));
        }
        if use_anthropic {
            tokio::time::timeout_at(deadline, self.read_anthropic_stream(response, tx))
                .await
                .with_context(|| {
                    format!(
                        "LLM request exceeded its {} second deadline; output may be incomplete",
                        self.timeouts.total.as_secs()
                    )
                })?
        } else if use_gemini {
            tokio::time::timeout_at(deadline, self.read_gemini_stream(response, tx))
                .await
                .with_context(|| {
                    format!(
                        "LLM request exceeded its {} second deadline; output may be incomplete",
                        self.timeouts.total.as_secs()
                    )
                })?
        } else if use_responses {
            tokio::time::timeout_at(deadline, self.read_responses_stream(response, tx))
                .await
                .with_context(|| {
                    format!(
                        "LLM request exceeded its {} second deadline; output may be incomplete",
                        self.timeouts.total.as_secs()
                    )
                })?
        } else {
            tokio::time::timeout_at(deadline, self.read_stream(response, tx))
                .await
                .with_context(|| {
                    format!(
                        "LLM request exceeded its {} second deadline; output may be incomplete",
                        self.timeouts.total.as_secs()
                    )
                })?
        }
    }

    async fn http_error(
        &self,
        response: reqwest::Response,
        deadline: tokio::time::Instant,
    ) -> String {
        let status = response.status();
        // Diagnostic reads must never replace an already known HTTP failure with a timeout.
        let details = match tokio::time::timeout_at(deadline, self.error_details(response)).await {
            Ok(Ok(details)) => details,
            Ok(Err(error)) => format!("error details unavailable: {error:#}"),
            Err(_) => "error details exceeded the request deadline".to_owned(),
        };
        format!("LLM API returned error {status}: {details}")
    }

    async fn read_stream(
        &self,
        response: reqwest::Response,
        tx: mpsc::Sender<AgentEvent>,
    ) -> Result<Message> {
        let mut bytes = response.bytes_stream();
        let mut decoded = ResponseStream::default();
        while let Some(chunk) = tokio::time::timeout(self.timeouts.idle, bytes.next())
            .await
            .context("LLM stream stalled; output may be incomplete")?
        {
            let chunk = chunk
                .map_err(reqwest::Error::without_url)
                .context("Failed to read LLM stream")?;
            let parsed = decoded.push(&chunk);
            for event in decoded.take_events() {
                let _ = tx.send(event).await;
            }
            parsed?;
            if decoded.is_done() {
                break;
            }
        }
        let (message, total_tokens) = decoded.finish()?;
        let _ = tx.send(AgentEvent::Completed { total_tokens }).await;
        Ok(message)
    }

    async fn read_responses_stream(
        &self,
        response: reqwest::Response,
        tx: mpsc::Sender<AgentEvent>,
    ) -> Result<Message> {
        let mut bytes = response.bytes_stream();
        let mut decoded = ResponsesStream::default();
        while let Some(chunk) = tokio::time::timeout(self.timeouts.idle, bytes.next())
            .await
            .context("LLM stream stalled; output may be incomplete")?
        {
            let chunk = chunk
                .map_err(reqwest::Error::without_url)
                .context("Failed to read LLM stream")?;
            let parsed = decoded.push(&chunk);
            for event in decoded.take_events() {
                let _ = tx.send(event).await;
            }
            parsed?;
            if decoded.is_done() {
                break;
            }
        }
        let (message, total_tokens) = decoded.finish()?;
        let _ = tx.send(AgentEvent::Completed { total_tokens }).await;
        Ok(message)
    }

    async fn read_anthropic_stream(
        &self,
        response: reqwest::Response,
        tx: mpsc::Sender<AgentEvent>,
    ) -> Result<Message> {
        let mut bytes = response.bytes_stream();
        let mut decoded = AnthropicStream::default();
        while let Some(chunk) = tokio::time::timeout(self.timeouts.idle, bytes.next())
            .await
            .context("Anthropic stream stalled; output may be incomplete")?
        {
            let chunk = chunk
                .map_err(reqwest::Error::without_url)
                .context("Failed to read Anthropic stream")?;
            let parsed = decoded.push(&chunk);
            for event in decoded.take_events() {
                let _ = tx.send(event).await;
            }
            parsed?;
            if decoded.is_done() {
                break;
            }
        }
        let (message, total_tokens) = decoded.finish()?;
        let _ = tx.send(AgentEvent::Completed { total_tokens }).await;
        Ok(message)
    }

    async fn read_gemini_stream(
        &self,
        response: reqwest::Response,
        tx: mpsc::Sender<AgentEvent>,
    ) -> Result<Message> {
        let mut bytes = response.bytes_stream();
        let mut decoded = GeminiStream::default();
        while let Some(chunk) = tokio::time::timeout(self.timeouts.idle, bytes.next())
            .await
            .context("Gemini stream stalled; output may be incomplete")?
        {
            let chunk = chunk
                .map_err(reqwest::Error::without_url)
                .context("Failed to read Gemini stream")?;
            let parsed = decoded.push(&chunk);
            for event in decoded.take_events() {
                let _ = tx.send(event).await;
            }
            parsed?;
            if decoded.is_done() {
                break;
            }
        }
        let (message, total_tokens) = decoded.finish()?;
        let _ = tx.send(AgentEvent::Completed { total_tokens }).await;
        Ok(message)
    }

    async fn error_details(&self, response: reqwest::Response) -> Result<String> {
        const MAX_ERROR_BYTES: usize = 8 * 1024;
        let mut bytes = response.bytes_stream();
        let mut body = Vec::new();
        while let Some(chunk) = tokio::time::timeout(self.timeouts.idle, bytes.next())
            .await
            .context("error response stalled")?
        {
            let chunk = chunk.map_err(reqwest::Error::without_url)?;
            if body.len().saturating_add(chunk.len()) > MAX_ERROR_BYTES {
                bail!("error response exceeds 8 KiB");
            }
            body.extend_from_slice(&chunk);
        }
        Ok(String::from_utf8_lossy(&body).into_owned())
    }
}

impl Default for LlmClient {
    fn default() -> Self {
        Self::new()
    }
}

fn request_url(base: Option<&str>) -> Result<reqwest::Url> {
    let mut url = reqwest::Url::parse(base.unwrap_or("https://api.openai.com/v1"))
        .context("Invalid LLM endpoint")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        bail!("LLM endpoint must be an HTTP(S) URL without credentials, query or fragment");
    }
    let path = url.path().trim_end_matches('/').to_owned();
    if !path.ends_with("/chat/completions") {
        url.set_path(&format!("{path}/chat/completions"));
    } else {
        url.set_path(&path);
    }
    Ok(url)
}

fn request_headers(key: Option<&str>) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if let Some(key) = key {
        if key.trim().is_empty() {
            bail!("API credential is empty");
        }
        let mut authorization = HeaderValue::from_str(&format!("Bearer {}", key.trim()))
            .context("Invalid API credential header")?;
        authorization.set_sensitive(true);
        headers.insert(AUTHORIZATION, authorization);
    }
    Ok(headers)
}

fn append_extra_headers(headers: &mut HeaderMap, extra: &[(String, String)]) -> Result<()> {
    for (name, value) in extra {
        let trimmed_name = name.trim();
        let trimmed_val = value.trim();
        if trimmed_name.is_empty() || trimmed_val.is_empty() {
            continue;
        }
        let header_name = HeaderName::from_bytes(trimmed_name.as_bytes())
            .context("Invalid custom header name")?;
        let header_val = HeaderValue::from_str(trimmed_val).context("Invalid custom header value")?;
        headers.insert(header_name, header_val);
    }
    Ok(())
}

fn request_body(
    config: &ModelConfig,
    messages: &[Message],
    tools: Option<Value>,
    reasoning_effort: ReasoningEffort,
) -> Result<Value> {
    if config.model.trim().is_empty()
        || !config.temperature.is_finite()
        || config.max_tokens == Some(0)
    {
        bail!("Invalid model, temperature or token limit");
    }
    let mut body = json!({
        "model": config.model,
        "messages": messages.iter().map(api_message).collect::<Vec<_>>(),
        "stream": true,
        "temperature": config.temperature,
    });
    if let Some(max_tokens) = config.max_tokens {
        body["max_tokens"] = json!(max_tokens);
    }
    if let Some(effort) = reasoning_effort.as_api_str() {
        body["reasoning_effort"] = json!(effort);
    }
    if let Some(tools) =
        tools.filter(|tools| tools.as_array().is_some_and(|tools| !tools.is_empty()))
    {
        body["tools"] = tools;
    }
    Ok(body)
}

fn multimodal_chat_content(text: &str, images: &[ImageAttachment]) -> Value {
    let mut parts = vec![json!({"type": "text", "text": text})];
    for image in images {
        parts.push(json!({
            "type": "image_url",
            "image_url": {
                "url": format!("data:{};base64,{}", image.mime_type, image.data_base64)
            }
        }));
    }
    Value::Array(parts)
}

fn api_message(message: &Message) -> Value {
    let role = match message.role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    };
    let content = if message.role == Role::Tool {
        match &message.tool_result {
            Some(receipt) if !receipt.images.is_empty() => {
                multimodal_chat_content(&message.content, &receipt.images)
            }
            _ => json!(message.content),
        }
    } else if message.role == Role::User {
        match &message.images {
            Some(images) if !images.is_empty() => {
                multimodal_chat_content(&message.content, images)
            }
            _ => json!(message.content),
        }
    } else {
        json!(message.content)
    };
    let mut encoded = json!({"role": role, "content": content});
    if let Some(calls) = &message.tool_calls {
        encoded["tool_calls"] = json!(calls
            .iter()
            .map(|call| json!({
                "id": call.id,
                "type": "function",
                "function": {"name": call.name, "arguments": call.arguments.to_string()},
            }))
            .collect::<Vec<_>>());
    }
    if let Some(receipt) = &message.tool_result {
        encoded["tool_call_id"] = json!(receipt.tool_call_id);
    }
    encoded
}

fn header_u64(headers: &HeaderMap, names: &[&str]) -> Option<u64> {
    names.iter().find_map(|name| {
        headers
            .get(*name)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
    })
}

fn header_string(headers: &HeaderMap, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| {
        headers
            .get(*name)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    })
}

pub fn parse_rate_limit_headers(headers: &HeaderMap) -> Option<ProviderRateLimitInfo> {
    let info = ProviderRateLimitInfo {
        requests_limit: header_u64(
            headers,
            &[
                "x-ratelimit-limit-requests",
                "anthropic-ratelimit-requests-limit",
                "x-codex-primary-limit",
            ],
        ),
        requests_remaining: header_u64(
            headers,
            &[
                "x-ratelimit-remaining-requests",
                "anthropic-ratelimit-requests-remaining",
                "x-codex-primary-remaining",
            ],
        ),
        requests_reset: header_string(
            headers,
            &[
                "x-ratelimit-reset-requests",
                "anthropic-ratelimit-requests-reset",
                "x-codex-primary-reset-at",
            ],
        ),
        tokens_limit: header_u64(
            headers,
            &[
                "x-ratelimit-limit-tokens",
                "anthropic-ratelimit-tokens-limit",
                "x-codex-secondary-limit",
            ],
        ),
        tokens_remaining: header_u64(
            headers,
            &[
                "x-ratelimit-remaining-tokens",
                "anthropic-ratelimit-tokens-remaining",
                "x-codex-secondary-remaining",
            ],
        ),
        tokens_reset: header_string(
            headers,
            &[
                "x-ratelimit-reset-tokens",
                "anthropic-ratelimit-tokens-reset",
                "x-codex-secondary-reset-at",
            ],
        ),
        ..Default::default()
    };
    (info.requests_limit.is_some()
        || info.requests_remaining.is_some()
        || info.tokens_limit.is_some()
        || info.tokens_remaining.is_some())
    .then_some(info)
}

fn is_retryable_status(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 408 | 429 | 500 | 502 | 503 | 504 | 529)
}

fn parse_retry_after(headers: &HeaderMap, max_backoff: Duration) -> Option<Duration> {
    if let Some(ms_val) = headers
        .get("retry-after-ms")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
    {
        return Some(Duration::from_millis(ms_val).min(max_backoff));
    }
    headers
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|secs| secs.is_finite() && *secs >= 0.0)
        .map(|secs| Duration::from_secs_f64(secs).min(max_backoff))
}

fn compute_retry_delay(policy: RetryPolicy, attempt: usize, retry_after: Option<Duration>) -> Duration {
    if let Some(ra) = retry_after {
        return ra;
    }
    let exp = 1u32.checked_shl(attempt.min(10) as u32).unwrap_or(1024);
    let base = policy.initial_backoff.saturating_mul(exp).min(policy.max_backoff);
    // Deterministic sub-250ms jitter derived from current subsecond nanos so concurrent retries spread out.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos() as u64;
    let jitter = Duration::from_millis(nanos % 250);
    base.saturating_add(jitter).min(policy.max_backoff)
}

fn redact_credential(text: &str, key: Option<&str>) -> String {
    match key.map(str::trim).filter(|key| !key.is_empty()) {
        Some(key) => text.replace(key, "[REDACTED_SECRET]"),
        None => text.to_owned(),
    }
}
