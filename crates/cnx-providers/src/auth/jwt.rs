use anyhow::{Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;

use super::AuthProvider;

#[derive(Debug, Clone, Default)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredCliCredential {
    pub provider: AuthProvider,
    pub source: String,
    pub label: String,
    pub api_key_or_token: Option<String>,
    pub base_url: Option<String>,
    pub wire_api: cnx_protocol::types::WireApi,
}

/// Probes standard local CLI credential locations and environment variables for Anthropic,
/// Gemini, Azure OpenAI, AWS Bedrock, OpenAI, and DeepSeek without mutating any external files.
pub fn discover_external_cli_credentials() -> Vec<DiscoveredCliCredential> {
    let mut found = Vec::new();
    let home = cnx_protocol::paths::user_home_dir();

    if let Ok(key) = std::env::var("ANTHROPIC_API_KEY") {
        let trimmed = key.trim().to_string();
        if !trimmed.is_empty() {
            found.push(DiscoveredCliCredential {
                provider: AuthProvider::Anthropic,
                source: "env:ANTHROPIC_API_KEY".into(),
                label: "Anthropic (Env)".into(),
                api_key_or_token: Some(trimmed),
                base_url: Some("https://api.anthropic.com/v1".into()),
                wire_api: cnx_protocol::types::WireApi::AnthropicMessages,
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
                wire_api: cnx_protocol::types::WireApi::GeminiNative,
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
                wire_api: cnx_protocol::types::WireApi::ChatCompletions,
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
                wire_api: cnx_protocol::types::WireApi::ChatCompletions,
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
                        wire_api: cnx_protocol::types::WireApi::AnthropicMessages,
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
                        wire_api: cnx_protocol::types::WireApi::GeminiNative,
                    });
                }
            }
        }
    }

    found
}
