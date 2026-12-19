//! Structured Spend-Limit & Rate-Limit window classification (`#62329, #62356, #65091, #65168`)
//! and Managed Gateway OpenTelemetry (OTLP/HTTP JSON) turn telemetry export (`#66513`).

use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderQuotaLimitKind {
    FiveHourWindow,
    WeeklyAllowance,
    MonthlyOrgSpendCap,
    RequestsPerMinute,
    TokensPerMinute,
    GenericQuotaOrRate,
}

impl ProviderQuotaLimitKind {
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::FiveHourWindow => "5 小时滑动窗口配额 (5h Window)",
            Self::WeeklyAllowance => "周度使用配额 (Weekly Allowance)",
            Self::MonthlyOrgSpendCap => "组织/账户月度消费上限 (Monthly Spend Cap)",
            Self::RequestsPerMinute => "请求频率限制 (RPM)",
            Self::TokensPerMinute => "吞吐速率限制 (TPM)",
            Self::GenericQuotaOrRate => "API 速率或额度限制",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::FiveHourWindow => "5-Hour Rolling Window Limit",
            Self::WeeklyAllowance => "Weekly Usage Allowance Limit",
            Self::MonthlyOrgSpendCap => "Monthly Spend / Billing Hard Limit",
            Self::RequestsPerMinute => "Requests-Per-Minute (RPM) Rate Limit",
            Self::TokensPerMinute => "Tokens-Per-Minute (TPM) Rate Limit",
            Self::GenericQuotaOrRate => "Provider Rate / Quota Limit",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderQuotaDiagnosis {
    pub kind: ProviderQuotaLimitKind,
    pub reset_hint: Option<String>,
    pub summary_zh: String,
    pub summary_en: String,
}

fn extract_reset_hint(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    for marker in [
        "try again in ",
        "resets in ",
        "retry after ",
        "reset_at\":\"",
    ] {
        if let Some(pos) = lower.find(marker) {
            let start = pos + marker.len();
            let snippet: String = raw[start..]
                .chars()
                .take_while(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(*c, ' ' | '.' | ':' | '-' | 'T' | 'Z' | 's' | 'm' | 'h')
                })
                .take(36)
                .collect();
            let trimmed = snippet.trim().trim_end_matches('.');
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) {
        let err_obj = val.get("error").unwrap_or(&val);
        if let Some(secs) = err_obj
            .get("resets_in_seconds")
            .or_else(|| err_obj.get("retry_after_seconds"))
            .and_then(|v| v.as_u64())
        {
            return Some(format_seconds_duration(secs));
        }
        if let Some(at) = err_obj
            .get("resets_at")
            .or_else(|| err_obj.get("reset_at"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(at.to_string());
        }
    }
    None
}

fn format_seconds_duration(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

/// Classifies an HTTP 429 / 402 / streaming error message into the exact quota or
/// rate-limit window that was exhausted (`#62329, #62356`).
pub fn classify_provider_quota_error(raw: &str) -> Option<ProviderQuotaDiagnosis> {
    let lower = raw.to_ascii_lowercase();
    let is_quota_related = lower.contains("429")
        || lower.contains("402")
        || lower.contains("rate_limit")
        || lower.contains("rate limit")
        || lower.contains("insufficient_quota")
        || lower.contains("billing_hard_limit")
        || lower.contains("spend_limit")
        || lower.contains("spend limit")
        || lower.contains("usage_limit")
        || lower.contains("usage limit")
        || lower.contains("quota exceeded")
        || lower.contains("credit balance is too low");
    if !is_quota_related {
        return None;
    }

    let kind = if lower.contains("billing_hard_limit")
        || lower.contains("insufficient_quota")
        || lower.contains("spend_limit")
        || lower.contains("spend limit")
        || lower.contains("monthly spend")
        || lower.contains("budget_exceeded")
        || lower.contains("credit balance is too low")
        || lower.contains("402 payment required")
    {
        ProviderQuotaLimitKind::MonthlyOrgSpendCap
    } else if lower.contains("5-hour")
        || lower.contains("5 hour")
        || lower.contains("five-hour")
        || lower.contains("5h window")
        || lower.contains("primary_window")
    {
        ProviderQuotaLimitKind::FiveHourWindow
    } else if lower.contains("weekly")
        || lower.contains("7-day")
        || lower.contains("7 day")
        || lower.contains("secondary_window")
    {
        ProviderQuotaLimitKind::WeeklyAllowance
    } else if lower.contains("tokens per min")
        || lower.contains("tpm")
        || lower.contains("token_rate_limit")
        || lower.contains("tokens_limit")
    {
        ProviderQuotaLimitKind::TokensPerMinute
    } else if lower.contains("requests per min")
        || lower.contains("rpm")
        || lower.contains("request_rate_limit")
    {
        ProviderQuotaLimitKind::RequestsPerMinute
    } else {
        ProviderQuotaLimitKind::GenericQuotaOrRate
    };

    let reset_hint = extract_reset_hint(raw);
    let reset_zh = reset_hint
        .as_deref()
        .map(|r| format!("（预计重置：{r}）"))
        .unwrap_or_default();
    let reset_en = reset_hint
        .as_deref()
        .map(|r| format!(" (resets in/at: {r})"))
        .unwrap_or_default();

    Some(ProviderQuotaDiagnosis {
        kind,
        reset_hint,
        summary_zh: format!("已触发 {}{reset_zh}", kind.label_zh()),
        summary_en: format!("Hit {}{reset_en}", kind.label_en()),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaPauseSchedule {
    pub kind: ProviderQuotaLimitKind,
    pub delay_secs: u64,
    pub resume_at_epoch_ms: u64,
    pub auto_resumable: bool,
    pub summary_zh: String,
    pub summary_en: String,
}

/// Parses an explicit reset delay in seconds from upstream rate-limit error messages or JSON payloads
/// (such as `Retry-After: 90`, `resets in 42m 10s`, `2h 15m`, or `resets_in_seconds`).
pub fn parse_quota_reset_delay_secs(raw: &str) -> Option<u64> {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) {
        let err_obj = val.get("error").unwrap_or(&val);
        if let Some(secs) = err_obj
            .get("resets_in_seconds")
            .or_else(|| err_obj.get("retry_after_seconds"))
            .or_else(|| err_obj.get("retry_after"))
            .and_then(|v| v.as_u64())
        {
            if secs > 0 {
                return Some(secs);
            }
        }
    }
    let lower = raw.to_ascii_lowercase();
    for hdr in [
        "retry-after:",
        "retry_after:",
        "x-ratelimit-reset-requests:",
        "x-ratelimit-reset:",
    ] {
        if let Some(pos) = lower.find(hdr) {
            let after = lower[pos + hdr.len()..].trim_start();
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(v) = digits.parse::<u64>() {
                if v > 0 && v <= 7 * 86_400 {
                    return Some(v);
                }
            }
        }
    }
    if let Some(hint) = extract_reset_hint(raw) {
        if let Some(secs) = parse_human_duration_secs(&hint) {
            if secs > 0 {
                return Some(secs);
            }
        }
    }
    None
}

fn parse_human_duration_secs(hint: &str) -> Option<u64> {
    let lower = hint.trim().to_ascii_lowercase();
    if let Ok(plain) = lower.parse::<u64>() {
        return (plain > 0).then_some(plain);
    }
    let mut total = 0u64;
    let mut matched = false;
    let mut cur_num = String::new();
    let mut chars = lower.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch.is_ascii_digit() {
            cur_num.push(ch);
            continue;
        }
        if ch.is_whitespace() {
            continue;
        }
        if !cur_num.is_empty() {
            let val = cur_num.parse::<u64>().ok()?;
            cur_num.clear();
            match ch {
                'h' => {
                    while chars.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                        chars.next();
                    }
                    total = total.saturating_add(val.saturating_mul(3600));
                    matched = true;
                }
                'm' => {
                    if chars.peek() == Some(&'s') {
                        chars.next();
                        total = total.saturating_add((val / 1000).max(1));
                    } else {
                        while chars.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                            chars.next();
                        }
                        total = total.saturating_add(val.saturating_mul(60));
                    }
                    matched = true;
                }
                's' => {
                    while chars.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                        chars.next();
                    }
                    total = total.saturating_add(val);
                    matched = true;
                }
                _ => {}
            }
        }
    }
    (matched && total > 0).then_some(total)
}

/// Builds a structured pause & auto-resume schedule when a provider error hits a quota or rate window.
pub fn build_quota_pause_schedule(raw: &str, now_epoch_ms: u64) -> Option<QuotaPauseSchedule> {
    let diag = classify_provider_quota_error(raw)?;
    let auto_resumable = diag.kind != ProviderQuotaLimitKind::MonthlyOrgSpendCap;
    let default_delay = match diag.kind {
        ProviderQuotaLimitKind::RequestsPerMinute | ProviderQuotaLimitKind::TokensPerMinute => 60,
        ProviderQuotaLimitKind::FiveHourWindow => 1800,
        ProviderQuotaLimitKind::WeeklyAllowance => 3600,
        ProviderQuotaLimitKind::MonthlyOrgSpendCap => 0,
        ProviderQuotaLimitKind::GenericQuotaOrRate => 90,
    };
    let delay_secs = if auto_resumable {
        parse_quota_reset_delay_secs(raw)
            .unwrap_or(default_delay)
            .clamp(5, 7 * 86_400)
    } else {
        0
    };
    let resume_at_epoch_ms = if auto_resumable {
        now_epoch_ms.saturating_add(delay_secs.saturating_mul(1000))
    } else {
        0
    };
    Some(QuotaPauseSchedule {
        kind: diag.kind,
        delay_secs,
        resume_at_epoch_ms,
        auto_resumable,
        summary_zh: diag.summary_zh,
        summary_en: diag.summary_en,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtlpTurnSpan {
    pub session_id: String,
    pub model: String,
    pub provider: String,
    pub start_unix_nano: u64,
    pub end_unix_nano: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub tool_calls: u64,
    pub ok: bool,
    pub error_message: Option<String>,
}

fn derive_hex_id(seed: &str, bytes_len: usize) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(seed.as_bytes());
    let mut hex = String::with_capacity(bytes_len * 2);
    for b in digest.iter().take(bytes_len) {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

pub fn build_otlp_traces_endpoint(gateway_or_otlp_url: &str) -> Option<String> {
    let trimmed = gateway_or_otlp_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.ends_with("/v1/traces") {
        Some(trimmed.to_string())
    } else if let Some(base) = trimmed.strip_suffix("/v1") {
        Some(format!("{base}/v1/traces"))
    } else {
        Some(format!("{trimmed}/v1/traces"))
    }
}

pub fn build_otlp_json_payload(span: &OtlpTurnSpan) -> serde_json::Value {
    let trace_id = derive_hex_id(
        &format!("trace:{}:{}", span.session_id, span.start_unix_nano),
        16,
    );
    let span_id = derive_hex_id(
        &format!("span:{}:{}", span.session_id, span.end_unix_nano),
        8,
    );
    let mut attrs = vec![
        json!({"key": "gen_ai.system", "value": {"stringValue": span.provider}}),
        json!({"key": "gen_ai.request.model", "value": {"stringValue": span.model}}),
        json!({"key": "codex.session_id", "value": {"stringValue": span.session_id}}),
        json!({"key": "gen_ai.usage.input_tokens", "value": {"intValue": span.input_tokens.to_string()}}),
        json!({"key": "gen_ai.usage.output_tokens", "value": {"intValue": span.output_tokens.to_string()}}),
        json!({"key": "codex.tool_calls", "value": {"intValue": span.tool_calls.to_string()}}),
    ];
    if let Some(err) = span.error_message.as_deref().filter(|s| !s.is_empty()) {
        attrs.push(json!({"key": "error.message", "value": {"stringValue": err}}));
    }
    json!({
        "resourceSpans": [{
            "resource": {
                "attributes": [
                    {"key": "service.name", "value": {"stringValue": "codex-native"}},
                    {"key": "service.version", "value": {"stringValue": env!("CARGO_PKG_VERSION")}}
                ]
            },
            "scopeSpans": [{
                "scope": {"name": "codex.turn"},
                "spans": [{
                    "traceId": trace_id,
                    "spanId": span_id,
                    "name": "codex.agent.turn",
                    "kind": 3,
                    "startTimeUnixNano": span.start_unix_nano.to_string(),
                    "endTimeUnixNano": span.end_unix_nano.to_string(),
                    "attributes": attrs,
                    "status": {
                        "code": if span.ok { 1 } else { 2 }
                    }
                }]
            }]
        }]
    })
}

/// Exports an OpenTelemetry OTLP/HTTP JSON span through the configured managed gateway
/// or OTLP collector endpoint reusing existing Bearer credentials (`#66513`).
pub async fn export_otlp_turn_telemetry(
    endpoint_base: &str,
    bearer_token: Option<&str>,
    span: &OtlpTurnSpan,
) -> anyhow::Result<()> {
    let Some(url) = build_otlp_traces_endpoint(endpoint_base) else {
        return Ok(());
    };
    let payload = build_otlp_json_payload(span);
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()?;
    let mut req = client.post(&url).json(&payload);
    if let Some(tok) = bearer_token.map(str::trim).filter(|s| !s.is_empty()) {
        req = req.bearer_auth(tok);
    }
    let resp = req.send().await?;
    if !resp.status().is_success() {
        anyhow::bail!("OTLP gateway returned HTTP {}", resp.status());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_5h_weekly_monthly_spend_and_tpm_limits_with_reset_countdown() {
        let d_5h = classify_provider_quota_error(
            "HTTP 429: usage_limit_reached: 5-hour rolling window exhausted. Try again in 42m 10s.",
        )
        .unwrap();
        assert_eq!(d_5h.kind, ProviderQuotaLimitKind::FiveHourWindow);
        assert_eq!(d_5h.reset_hint.as_deref(), Some("42m 10s"));

        let d_spend = classify_provider_quota_error(
            r#"{"error":{"code":"billing_hard_limit_reached","message":"Monthly spend limit reached","resets_at":"2027-01-01T00:00:00Z"}}"#,
        )
        .unwrap();
        assert_eq!(d_spend.kind, ProviderQuotaLimitKind::MonthlyOrgSpendCap);
        assert_eq!(d_spend.reset_hint.as_deref(), Some("2027-01-01T00:00:00Z"));

        let d_weekly =
            classify_provider_quota_error("HTTP 429: Weekly usage limit reached, resets in 2h 15m")
                .unwrap();
        assert_eq!(d_weekly.kind, ProviderQuotaLimitKind::WeeklyAllowance);
        assert_eq!(d_weekly.reset_hint.as_deref(), Some("2h 15m"));

        let d_tpm =
            classify_provider_quota_error("HTTP 429: Rate limit reached for TPM (tokens per min)")
                .unwrap();
        assert_eq!(d_tpm.kind, ProviderQuotaLimitKind::TokensPerMinute);
    }

    #[test]
    fn builds_valid_otlp_traces_endpoint_and_json_payload() {
        assert_eq!(
            build_otlp_traces_endpoint("https://gateway.corp.internal/v1").as_deref(),
            Some("https://gateway.corp.internal/v1/traces")
        );
        let payload = build_otlp_json_payload(&OtlpTurnSpan {
            session_id: "sess-1".into(),
            model: "gpt-6.3-astra".into(),
            provider: "openai".into(),
            start_unix_nano: 1_000_000,
            end_unix_nano: 2_500_000,
            input_tokens: 1200,
            output_tokens: 340,
            tool_calls: 3,
            ok: true,
            error_message: None,
        });
        let spans = &payload["resourceSpans"][0]["scopeSpans"][0]["spans"];
        assert_eq!(spans[0]["name"], "codex.agent.turn");
        assert_eq!(spans[0]["traceId"].as_str().unwrap().len(), 32);
        assert_eq!(spans[0]["spanId"].as_str().unwrap().len(), 16);
    }
}
