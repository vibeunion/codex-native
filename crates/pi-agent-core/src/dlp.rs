//! Outbound Secret & PII Data-Loss-Prevention (DLP) guard.
//!
//! Scans outbound prompts, file snippets, and tool outputs right before they leave
//! the machine to external LLM endpoints, masking API keys, JWTs, PEM private keys,
//! DB credentials, and bearer tokens while returning a structured redaction report.

use crate::types::Message;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::OnceLock;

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

fn builtin_rules() -> &'static [CompiledRule] {
    static RULES: OnceLock<Vec<CompiledRule>> = OnceLock::new();
    RULES.get_or_init(|| {
        vec![
            CompiledRule {
                category: "pem_private_key",
                regex: Regex::new(
                    r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
                )
                .expect("valid pem regex"),
                replacement: "<REDACTED:PEM_PRIVATE_KEY>",
            },
            CompiledRule {
                category: "aws_access_key",
                regex: Regex::new(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b").expect("valid aws regex"),
                replacement: "<REDACTED:AWS_ACCESS_KEY>",
            },
            CompiledRule {
                category: "anthropic_key",
                regex: Regex::new(r"\bsk-ant-[A-Za-z0-9_\-]{16,}\b")
                    .expect("valid anthropic key regex"),
                replacement: "sk-ant-<REDACTED>",
            },
            CompiledRule {
                category: "openai_key",
                regex: Regex::new(r"\bsk-(?:proj-)?[A-Za-z0-9_\-]{20,}\b")
                    .expect("valid openai key regex"),
                replacement: "sk-<REDACTED>",
            },
            CompiledRule {
                category: "github_token",
                regex: Regex::new(
                    r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{16,}\b|\bgithub_pat_[A-Za-z0-9_]{20,}\b",
                )
                .expect("valid github token regex"),
                replacement: "<REDACTED:GITHUB_TOKEN>",
            },
            CompiledRule {
                category: "slack_token",
                regex: Regex::new(r"\bxox[baprs]-[A-Za-z0-9\-]{10,}\b")
                    .expect("valid slack token regex"),
                replacement: "<REDACTED:SLACK_TOKEN>",
            },
            CompiledRule {
                category: "stripe_key",
                regex: Regex::new(r"\b(?:sk|rk)_live_[A-Za-z0-9]{16,}\b")
                    .expect("valid stripe key regex"),
                replacement: "<REDACTED:STRIPE_KEY>",
            },
            CompiledRule {
                category: "google_api_key",
                regex: Regex::new(r"\bAIza[0-9A-Za-z_\-]{35}\b")
                    .expect("valid google key regex"),
                replacement: "<REDACTED:GOOGLE_API_KEY>",
            },
            CompiledRule {
                category: "jwt",
                regex: Regex::new(
                    r"\beyJ[A-Za-z0-9_\-]{10,}\.eyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}\b",
                )
                .expect("valid jwt regex"),
                replacement: "<REDACTED:JWT>",
            },
            CompiledRule {
                category: "db_connection_password",
                regex: Regex::new(
                    r"(?i)\b((?:postgres|postgresql|mysql|mongodb|redis|amqp)(?:\+[a-z]+)?://[^:\s/@]+:)([^@\s]+)(@)",
                )
                .expect("valid db uri regex"),
                replacement: "${1}<REDACTED>${3}",
            },
            CompiledRule {
                category: "bearer_token",
                regex: Regex::new(r"(?i)(Bearer\s+)[A-Za-z0-9._\-]{14,}")
                    .expect("valid bearer regex"),
                replacement: "${1}<REDACTED>",
            },
            CompiledRule {
                category: "env_secret",
                regex: Regex::new(
                    r#"(?i)\b([A-Z0-9_]*(?:API_KEY|SECRET_KEY|ACCESS_TOKEN|AUTH_TOKEN|PRIVATE_KEY|PASSWORD|SECRET)\s*[=:]\s*)['"]?([^\s'"`,;]{8,})['"]?"#,
                )
                .expect("valid env secret regex"),
                replacement: "${1}<REDACTED>",
            },
        ]
    })
}

pub fn redact_outbound_text(input: &str, config: &DlpConfig) -> (String, DlpRedactionReport) {
    if !config.enabled || input.is_empty() {
        return (input.to_string(), DlpRedactionReport::default());
    }

    let mut current = input.to_string();
    let mut total_count = 0usize;
    let mut categories = BTreeSet::new();

    for rule in builtin_rules() {
        let matches = rule.regex.find_iter(&current).count();
        if matches > 0 {
            total_count += matches;
            categories.insert(rule.category.to_string());
            current = rule
                .regex
                .replace_all(&current, rule.replacement)
                .into_owned();
        }
    }

    for pattern in &config.custom_patterns {
        let trimmed = pattern.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(re) = Regex::new(trimmed) {
            let matches = re.find_iter(&current).count();
            if matches > 0 {
                total_count += matches;
                categories.insert("custom_pattern".to_string());
                current = re.replace_all(&current, "<REDACTED:CUSTOM>").into_owned();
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
    let mut total_count = 0usize;
    let mut categories = BTreeSet::new();

    for msg in &mut cloned {
        if !msg.content.is_empty() {
            let (clean, report) = redact_outbound_text(&msg.content, config);
            if report.count > 0 {
                msg.content = clean;
                total_count += report.count;
                categories.extend(report.categories);
            }
        }
        if let Some(tr) = msg.tool_result.as_mut() {
            if !tr.output.is_empty() {
                let (clean, report) = redact_outbound_text(&tr.output, config);
                if report.count > 0 {
                    tr.output = clean;
                    total_count += report.count;
                    categories.extend(report.categories);
                }
            }
        }
        if let Some(calls) = msg.tool_calls.as_mut() {
            for call in calls {
                let raw_json = call.arguments.to_string();
                let (clean_json, report) = redact_outbound_text(&raw_json, config);
                if report.count > 0 {
                    if let Ok(parsed) = serde_json::from_str(&clean_json) {
                        call.arguments = parsed;
                        total_count += report.count;
                        categories.extend(report.categories);
                    }
                }
            }
        }
    }

    (
        cloned,
        DlpRedactionReport {
            count: total_count,
            categories: categories.into_iter().collect(),
        },
    )
}
