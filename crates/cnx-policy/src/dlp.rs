//! Outbound Secret & PII Data-Loss-Prevention (DLP) guard.
//!
//! Scans outbound prompts, file snippets, and tool outputs right before they leave
//! the machine to external LLM endpoints, masking API keys, JWTs, PEM private keys,
//! DB credentials, and bearer tokens while returning a structured redaction report.

use cnx_protocol::types::Message;
use regex::{Captures, Regex, RegexSet, Replacer};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DlpConfig {
    pub enabled: bool,
    pub custom_patterns: Vec<String>,
}

impl Default for DlpConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            custom_patterns: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DlpRedactionReport {
    pub count: usize,
    pub categories: Vec<String>,
}

struct CompiledRule {
    category: &'static str,
    regex: Regex,
    replacement: &'static str,
}

const BUILTIN_RULE_DEFS: &[(&str, &str, &str)] = &[
    (
        "pem_private_key",
        r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
        "<REDACTED:PEM_PRIVATE_KEY>",
    ),
    (
        "aws_access_key",
        r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
        "<REDACTED:AWS_ACCESS_KEY>",
    ),
    (
        "anthropic_key",
        r"\bsk-ant-[A-Za-z0-9_\-]{16,}\b",
        "sk-ant-<REDACTED>",
    ),
    (
        "openai_key",
        r"\bsk-(?:proj-)?[A-Za-z0-9_\-]{20,}\b",
        "sk-<REDACTED>",
    ),
    (
        "github_token",
        r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{16,}\b|\bgithub_pat_[A-Za-z0-9_]{20,}\b",
        "<REDACTED:GITHUB_TOKEN>",
    ),
    (
        "slack_token",
        r"\bxox[baprs]-[A-Za-z0-9\-]{10,}\b",
        "<REDACTED:SLACK_TOKEN>",
    ),
    (
        "stripe_key",
        r"\b(?:sk|rk)_live_[A-Za-z0-9]{16,}\b",
        "<REDACTED:STRIPE_KEY>",
    ),
    (
        "google_api_key",
        r"\bAIza[0-9A-Za-z_\-]{35}\b",
        "<REDACTED:GOOGLE_API_KEY>",
    ),
    (
        "jwt",
        r"\beyJ[A-Za-z0-9_\-]{10,}\.eyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}\b",
        "<REDACTED:JWT>",
    ),
    (
        "db_connection_password",
        r"(?i)\b((?:postgres|postgresql|mysql|mongodb|redis|amqp)(?:\+[a-z]+)?://[^:\s/@]+:)([^@\s]+)(@)",
        "${1}<REDACTED>${3}",
    ),
    (
        "bearer_token",
        r"(?i)(Bearer\s+)[A-Za-z0-9._\-]{14,}",
        "${1}<REDACTED>",
    ),
    (
        "env_secret",
        r#"(?i)\b([A-Z0-9_]*(?:API_KEY|SECRET_KEY|ACCESS_TOKEN|AUTH_TOKEN|PRIVATE_KEY|PASSWORD|SECRET)\s*[=:]\s*)['"]?([^\s'"`,;]{8,})['"]?"#,
        "${1}<REDACTED>",
    ),
];

fn builtin_rules() -> &'static [CompiledRule] {
    static RULES: OnceLock<Vec<CompiledRule>> = OnceLock::new();
    RULES.get_or_init(|| {
        BUILTIN_RULE_DEFS
            .iter()
            .map(|&(category, pattern, replacement)| CompiledRule {
                category,
                regex: Regex::new(pattern).expect("valid builtin DLP regex"),
                replacement,
            })
            .collect()
    })
}

fn builtin_rule_set() -> &'static RegexSet {
    static SET: OnceLock<RegexSet> = OnceLock::new();
    SET.get_or_init(|| {
        RegexSet::new(BUILTIN_RULE_DEFS.iter().map(|&(_, pat, _)| pat))
            .expect("valid builtin DLP regex set")
    })
}

const MAX_CUSTOM_REGEX_CACHE: usize = 128;

fn compiled_custom_regex(pattern: &str) -> Option<Regex> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Regex>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(cached) = guard.get(pattern) {
            return cached.clone();
        }
    }
    let compiled = regex::RegexBuilder::new(pattern)
        .size_limit(1 << 20)
        .dfa_size_limit(1 << 20)
        .build()
        .ok();
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= MAX_CUSTOM_REGEX_CACHE {
            guard.clear();
        }
        guard.insert(pattern.to_string(), compiled.clone());
    }
    compiled
}

pub fn is_valid_custom_pattern(pattern: &str) -> bool {
    let trimmed = pattern.trim();
    !trimmed.is_empty() && compiled_custom_regex(trimmed).is_some()
}

struct CountingReplacer<'a> {
    replacement: &'a str,
    expand_captures: bool,
    count: &'a mut usize,
}

impl Replacer for CountingReplacer<'_> {
    fn replace_append(&mut self, caps: &Captures<'_>, dst: &mut String) {
        *self.count += 1;
        if self.expand_captures {
            caps.expand(self.replacement, dst);
        } else {
            dst.push_str(self.replacement);
        }
    }
}

fn redact_outbound_cow<'a>(
    input: &'a str,
    config: &DlpConfig,
) -> (Cow<'a, str>, DlpRedactionReport) {
    if !config.enabled || input.is_empty() {
        return (Cow::Borrowed(input), DlpRedactionReport::default());
    }

    let builtin_matches = builtin_rule_set().matches(input);
    let has_custom = config.custom_patterns.iter().any(|p| !p.trim().is_empty());
    if !builtin_matches.matched_any() && !has_custom {
        return (Cow::Borrowed(input), DlpRedactionReport::default());
    }

    let mut current: Cow<'a, str> = Cow::Borrowed(input);
    let mut total_count = 0usize;
    let mut categories = BTreeSet::new();

    if builtin_matches.matched_any() {
        let rules = builtin_rules();
        for idx in builtin_matches.iter() {
            let rule = &rules[idx];
            let mut hits = 0usize;
            let replaced = rule.regex.replace_all(
                current.as_ref(),
                CountingReplacer {
                    replacement: rule.replacement,
                    expand_captures: true,
                    count: &mut hits,
                },
            );
            if hits > 0 {
                current = Cow::Owned(replaced.into_owned());
                total_count += hits;
                categories.insert(rule.category.to_string());
            }
        }
    }

    for pattern in &config.custom_patterns {
        let trimmed = pattern.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(re) = compiled_custom_regex(trimmed) {
            let mut hits = 0usize;
            let replaced = re.replace_all(
                current.as_ref(),
                CountingReplacer {
                    replacement: "<REDACTED:CUSTOM>",
                    expand_captures: false,
                    count: &mut hits,
                },
            );
            if hits > 0 {
                current = Cow::Owned(replaced.into_owned());
                total_count += hits;
                categories.insert("custom_pattern".to_string());
            }
        }
    }

    (
        current,
        DlpRedactionReport {
            count: total_count,
            categories: categories.into_iter().collect(),
        },
    )
}

pub fn redact_outbound_text(input: &str, config: &DlpConfig) -> (String, DlpRedactionReport) {
    let (clean, report) = redact_outbound_cow(input, config);
    (clean.into_owned(), report)
}

fn redact_json_value_in_place(
    val: &mut serde_json::Value,
    config: &DlpConfig,
    total_count: &mut usize,
    categories: &mut BTreeSet<String>,
) {
    match val {
        serde_json::Value::String(s) => {
            if !s.is_empty() {
                let (clean, report) = redact_outbound_cow(s, config);
                if report.count > 0 {
                    *s = clean.into_owned();
                    *total_count += report.count;
                    categories.extend(report.categories);
                }
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                redact_json_value_in_place(item, config, total_count, categories);
            }
        }
        serde_json::Value::Object(map) => {
            for item in map.values_mut() {
                redact_json_value_in_place(item, config, total_count, categories);
            }
        }
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {}
    }
}

fn text_needs_redaction(input: &str, config: &DlpConfig) -> bool {
    if !config.enabled || input.is_empty() {
        return false;
    }
    if builtin_rule_set().is_match(input) {
        return true;
    }
    for pattern in &config.custom_patterns {
        let trimmed = pattern.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(re) = compiled_custom_regex(trimmed) {
            if re.is_match(input) {
                return true;
            }
        }
    }
    false
}

fn json_value_needs_redaction(val: &serde_json::Value, config: &DlpConfig) -> bool {
    match val {
        serde_json::Value::String(s) => text_needs_redaction(s, config),
        serde_json::Value::Array(arr) => arr
            .iter()
            .any(|item| json_value_needs_redaction(item, config)),
        serde_json::Value::Object(map) => map
            .values()
            .any(|item| json_value_needs_redaction(item, config)),
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {
            false
        }
    }
}

/// Read-only zero-allocation predicate returning `true` when any outbound message field contains
/// a secret or custom DLP match and therefore requires mutable redaction before LLM transmission.
pub fn messages_need_redaction(messages: &[Message], config: &DlpConfig) -> bool {
    if !config.enabled || messages.is_empty() {
        return false;
    }
    for msg in messages {
        if text_needs_redaction(&msg.content, config) {
            return true;
        }
        if let Some(reasoning) = msg.reasoning.as_deref() {
            if text_needs_redaction(reasoning, config) {
                return true;
            }
        }
        if let Some(tr) = msg.tool_result.as_ref() {
            if text_needs_redaction(&tr.output, config) {
                return true;
            }
        }
        if let Some(calls) = msg.tool_calls.as_ref() {
            for call in calls {
                if json_value_needs_redaction(&call.arguments, config) {
                    return true;
                }
            }
        }
    }
    false
}

/// Scans and redacts outbound messages in place right before an LLM request so credentials
/// in prompts or tool outputs never leave the device without extra `Vec<Message>` clones.
pub fn redact_messages_for_llm_in_place(
    messages: &mut [Message],
    config: &DlpConfig,
) -> DlpRedactionReport {
    if !config.enabled || messages.is_empty() {
        return DlpRedactionReport::default();
    }

    let mut total_count = 0usize;
    let mut categories = BTreeSet::new();

    for msg in messages.iter_mut() {
        if !msg.content.is_empty() {
            let (clean, report) = redact_outbound_cow(&msg.content, config);
            if report.count > 0 {
                msg.content = clean.into_owned();
                total_count += report.count;
                categories.extend(report.categories);
            }
        }
        if let Some(reasoning) = msg.reasoning.as_mut() {
            if !reasoning.is_empty() {
                let (clean, report) = redact_outbound_cow(reasoning, config);
                if report.count > 0 {
                    *reasoning = clean.into_owned();
                    total_count += report.count;
                    categories.extend(report.categories);
                }
            }
        }
        if let Some(tr) = msg.tool_result.as_mut() {
            if !tr.output.is_empty() {
                let (clean, report) = redact_outbound_cow(&tr.output, config);
                if report.count > 0 {
                    tr.output = clean.into_owned();
                    total_count += report.count;
                    categories.extend(report.categories);
                }
            }
        }
        if let Some(calls) = msg.tool_calls.as_mut() {
            for call in calls {
                redact_json_value_in_place(
                    &mut call.arguments,
                    config,
                    &mut total_count,
                    &mut categories,
                );
            }
        }
    }

    DlpRedactionReport {
        count: total_count,
        categories: categories.into_iter().collect(),
    }
}

/// Scans cloned outbound messages right before an LLM request so local UI transcripts
/// stay readable while credentials in prompts/tool outputs never leave the device.
pub fn redact_messages_for_llm(
    messages: &[Message],
    config: &DlpConfig,
) -> (Vec<Message>, DlpRedactionReport) {
    if !config.enabled || messages.is_empty() {
        return (messages.to_vec(), DlpRedactionReport::default());
    }

    let mut cloned = messages.to_vec();
    let report = redact_messages_for_llm_in_place(&mut cloned, config);
    (cloned, report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_path_skips_clean_text_without_allocating_replacements() {
        let cfg = DlpConfig::default();
        let (cow, report) = redact_outbound_cow("normal code without secrets", &cfg);
        assert!(matches!(cow, Cow::Borrowed(_)));
        assert_eq!(report.count, 0);
        assert!(report.categories.is_empty());
    }

    #[test]
    fn redacts_builtin_capture_rules_and_custom_patterns() {
        let cfg = DlpConfig {
            enabled: true,
            custom_patterns: vec![r"INTERNAL-[0-9]{4}".into()],
        };
        let input =
            "postgres://admin:supersecret@db.local:5432/app Bearer abcdef1234567890 INTERNAL-9988";
        let (clean, report) = redact_outbound_text(input, &cfg);
        assert_eq!(
            clean,
            "postgres://admin:<REDACTED>@db.local:5432/app Bearer <REDACTED> <REDACTED:CUSTOM>"
        );
        assert_eq!(report.count, 3);
        assert_eq!(
            report.categories,
            vec!["bearer_token", "custom_pattern", "db_connection_password"]
        );
    }

    #[test]
    fn redact_messages_in_place_matches_cloning_variant() {
        let cfg = DlpConfig::default();
        let msgs = vec![
            Message::user("Authorization: Bearer abcdef1234567890"),
            Message::tool_result("t1", "bash", "ok clean output", false),
        ];
        let (cloned, expected_report) = redact_messages_for_llm(&msgs, &cfg);
        let mut inplace = msgs;
        let report = redact_messages_for_llm_in_place(&mut inplace, &cfg);
        assert_eq!(report, expected_report);
        assert_eq!(
            serde_json::to_value(&inplace).unwrap(),
            serde_json::to_value(&cloned).unwrap()
        );
        assert!(is_valid_custom_pattern(r"INTERNAL-[0-9]{4}"));
        assert!(!is_valid_custom_pattern("[unclosed"));
        assert!(!is_valid_custom_pattern("   "));
    }

    #[test]
    fn redacts_json_tool_argument_leaves_and_reasoning_without_corrupting_json() {
        let cfg = DlpConfig::default();
        let mut msg = Message::assistant("checking");
        msg.reasoning = Some("using API_KEY=sk-secretvalue1234".into());
        msg.tool_calls = Some(vec![cnx_protocol::ToolCall {
            id: "c1".into(),
            name: "bash".into(),
            arguments: serde_json::json!({
                "command": "API_KEY=sk-secretvalue1234",
                "nested": ["Bearer abcdef1234567890"]
            }),
        }]);
        let report = redact_messages_for_llm_in_place(std::slice::from_mut(&mut msg), &cfg);
        assert_eq!(report.count, 3);
        assert!(!msg
            .reasoning
            .as_deref()
            .unwrap()
            .contains("sk-secretvalue1234"));
        let args = &msg.tool_calls.as_ref().unwrap()[0].arguments;
        assert_eq!(args["command"], "API_KEY=<REDACTED>");
        assert_eq!(args["nested"][0], "Bearer <REDACTED>");
    }

    #[test]
    fn messages_need_redaction_fast_predicate_detects_all_secret_fields() {
        let cfg = DlpConfig::default();
        let clean = vec![Message::user("hello workspace"), Message::assistant("done")];
        assert!(!messages_need_redaction(&clean, &cfg));

        let mut with_arg = vec![Message::assistant("run")];
        with_arg[0].tool_calls = Some(vec![cnx_protocol::ToolCall {
            id: "c1".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "curl -H 'Authorization: Bearer abcdef1234567890'"}),
        }]);
        assert!(messages_need_redaction(&with_arg, &cfg));

        let disabled = DlpConfig {
            enabled: false,
            ..Default::default()
        };
        assert!(!messages_need_redaction(&with_arg, &disabled));
    }
}
