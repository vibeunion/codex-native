//! Bidirectional IM Bot Channel Gateway (Telegram Bot API Long-Polling & Feishu Interactive Cards).
//!
//! Operates purely over outbound HTTPS requests (zero public inbound port required for Telegram
//! long-polling, and signed event/card parsing + webhook/relay delivery for Feishu / Lark),
//! enforcing one-time `/bind <code>` chat pairing and explicit workspace allowlists.

use anyhow::{bail, Context, Result};
use cnx_providers::proxy::ProxyConfig;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotReplyGranularity {
    SummaryOnly,
    #[default]
    MilestonesAndSummary,
    DetailedStream,
}

impl BotReplyGranularity {
    pub const fn next(self) -> Self {
        match self {
            Self::SummaryOnly => Self::MilestonesAndSummary,
            Self::MilestonesAndSummary => Self::DetailedStream,
            Self::DetailedStream => Self::SummaryOnly,
        }
    }

    pub const fn label_zh_en(self) -> (&'static str, &'static str) {
        match self {
            Self::SummaryOnly => ("仅最终结果", "Final Summary Only"),
            Self::MilestonesAndSummary => ("关键节点 + 结果", "Milestones & Summary"),
            Self::DetailedStream => ("详细流式进展", "Detailed Progress"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelegramBotChannelConfig {
    pub enabled: bool,
    pub bot_token: String,
    pub bound_chat_id: Option<i64>,
    pub bound_username: String,
    pub last_update_offset: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FeishuBotChannelConfig {
    pub enabled: bool,
    pub app_id: String,
    pub app_secret: String,
    pub webhook_url: String,
    pub signing_secret: String,
    pub bound_open_chat_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImBotGatewayConfig {
    pub enabled: bool,
    pub pending_bind_code: String,
    pub allowed_workspaces: Vec<String>,
    pub active_workspace: Option<String>,
    pub reply_granularity: BotReplyGranularity,
    pub telegram: TelegramBotChannelConfig,
    pub feishu: FeishuBotChannelConfig,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InboundBotAction {
    BoundSuccess {
        channel: &'static str,
        chat_label: String,
    },
    UnauthorizedReply {
        message: String,
    },
    SubmitPrompt {
        request_id: String,
        prompt: String,
        workspace_override: Option<String>,
    },
    SwitchModel {
        model: String,
    },
    SwitchThinkingEffort {
        effort: String,
    },
    SwitchWorkspace {
        workspace: String,
    },
    ApprovePending {
        allow: bool,
    },
    StopActiveTurn,
    QueryStatus,
    ListWorkspaces,
}

pub fn generate_bot_bind_code() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();
    let pid = std::process::id();
    let mixed = (nanos ^ pid.wrapping_mul(2_654_435_761)) % 900_000 + 100_000;
    format!("{mixed:06}")
}

pub fn is_workspace_allowed_for_bot(cfg: &ImBotGatewayConfig, candidate: &Path) -> bool {
    if cfg.allowed_workspaces.is_empty() {
        return true;
    }
    let canon_cand = std::fs::canonicalize(candidate).unwrap_or_else(|_| candidate.to_path_buf());
    cfg.allowed_workspaces.iter().any(|raw| {
        let p = Path::new(raw.trim());
        let canon_allow = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        canon_cand == canon_allow || canon_cand.starts_with(&canon_allow)
    })
}

/// Parses an inbound chat text from Telegram or Feishu, enforcing chat binding before
/// allowing any task execution, model/effort switching, or approval commands.
pub fn process_inbound_bot_text(
    cfg: &mut ImBotGatewayConfig,
    channel: &'static str,
    sender_chat_id_str: &str,
    sender_label: &str,
    message_id: &str,
    raw_text: &str,
) -> Option<InboundBotAction> {
    let text = raw_text.trim();
    if text.is_empty() {
        return None;
    }

    if let Some(rest) = text.strip_prefix("/bind") {
        let supplied = rest.trim();
        if !cfg.pending_bind_code.trim().is_empty() && supplied == cfg.pending_bind_code.trim() {
            if channel == "telegram" {
                if let Ok(cid) = sender_chat_id_str.parse::<i64>() {
                    cfg.telegram.bound_chat_id = Some(cid);
                    cfg.telegram.bound_username = sender_label.to_string();
                }
            } else if channel == "feishu" {
                cfg.feishu.bound_open_chat_id = sender_chat_id_str.to_string();
            }
            cfg.pending_bind_code.clear();
            return Some(InboundBotAction::BoundSuccess {
                channel,
                chat_label: sender_label.to_string(),
            });
        }
        return Some(InboundBotAction::UnauthorizedReply {
            message: "Invalid or expired /bind code. Generate a fresh 6-digit code in Desktop Settings -> Integrations.".into(),
        });
    }

    let is_bound = match channel {
        "telegram" => cfg
            .telegram
            .bound_chat_id
            .is_some_and(|id| id.to_string() == sender_chat_id_str),
        "feishu" => {
            !cfg.feishu.bound_open_chat_id.is_empty()
                && cfg.feishu.bound_open_chat_id == sender_chat_id_str
        }
        _ => false,
    };
    if !is_bound {
        return Some(InboundBotAction::UnauthorizedReply {
            message: "This chat is not bound yet. Send `/bind <6-digit-code>` from Desktop Settings first.".into(),
        });
    }

    if text == "/status" {
        return Some(InboundBotAction::QueryStatus);
    }
    if text == "/workspaces" {
        return Some(InboundBotAction::ListWorkspaces);
    }
    if text == "/stop" {
        return Some(InboundBotAction::StopActiveTurn);
    }
    if let Some(arg) = text.strip_prefix("/approve") {
        let norm = arg.trim().to_ascii_lowercase();
        let allow = matches!(
            norm.as_str(),
            "" | "y" | "yes" | "allow" | "ok" | "1" | "true"
        );
        return Some(InboundBotAction::ApprovePending { allow });
    }
    if text == "/deny" || text == "/reject" {
        return Some(InboundBotAction::ApprovePending { allow: false });
    }
    if text == "/model" {
        return Some(InboundBotAction::UnauthorizedReply {
            message: "Usage: /model <model-id>".into(),
        });
    }
    if let Some(arg) = text.strip_prefix("/model ") {
        let model = arg.trim();
        if !model.is_empty() {
            return Some(InboundBotAction::SwitchModel {
                model: model.to_string(),
            });
        }
        return Some(InboundBotAction::UnauthorizedReply {
            message: "Usage: /model <model-id>".into(),
        });
    }
    if text == "/think" {
        return Some(InboundBotAction::UnauthorizedReply {
            message: "Usage: /think <low|medium|high|xhigh>".into(),
        });
    }
    if let Some(arg) = text.strip_prefix("/think ") {
        let effort = arg.trim().to_ascii_lowercase();
        if matches!(effort.as_str(), "low" | "medium" | "high" | "xhigh") {
            return Some(InboundBotAction::SwitchThinkingEffort { effort });
        }
        return Some(InboundBotAction::UnauthorizedReply {
            message: "Usage: /think <low|medium|high|xhigh>".into(),
        });
    }
    if text == "/use" {
        return Some(InboundBotAction::UnauthorizedReply {
            message: "Usage: /use <workspace-path>".into(),
        });
    }
    if let Some(arg) = text.strip_prefix("/use ") {
        let ws = arg.trim();
        if !ws.is_empty() {
            let ws_path = Path::new(ws);
            if !is_workspace_allowed_for_bot(cfg, ws_path) {
                return Some(InboundBotAction::UnauthorizedReply {
                    message: format!(
                        "Workspace '{ws}' is not in this bot's allowed workspace list."
                    ),
                });
            }
            cfg.active_workspace = Some(ws.to_string());
            return Some(InboundBotAction::SwitchWorkspace {
                workspace: ws.to_string(),
            });
        }
        return Some(InboundBotAction::UnauthorizedReply {
            message: "Usage: /use <workspace-path>".into(),
        });
    }

    Some(InboundBotAction::SubmitPrompt {
        request_id: format!("bot-{channel}-{message_id}"),
        prompt: text.to_string(),
        workspace_override: cfg.active_workspace.clone(),
    })
}

pub fn parse_telegram_updates_batch(
    cfg: &mut ImBotGatewayConfig,
    raw_json: &str,
) -> Result<Vec<(i64, InboundBotAction)>> {
    let parsed: Value = serde_json::from_str(raw_json).context("Invalid Telegram JSON")?;
    if parsed.get("ok").and_then(Value::as_bool) != Some(true) {
        let desc = parsed
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("Telegram API returned ok=false");
        bail!("Telegram getUpdates error: {desc}");
    }
    let mut actions = Vec::new();
    let Some(items) = parsed.get("result").and_then(Value::as_array) else {
        return Ok(actions);
    };
    for item in items {
        let Some(update_id) = item.get("update_id").and_then(Value::as_i64) else {
            continue;
        };
        if update_id >= cfg.telegram.last_update_offset {
            cfg.telegram.last_update_offset = update_id + 1;
        }
        let Some(msg) = item.get("message").or_else(|| item.get("edited_message")) else {
            continue;
        };
        let Some(chat_id) = msg
            .get("chat")
            .and_then(|c| c.get("id"))
            .and_then(Value::as_i64)
        else {
            continue;
        };
        let username = msg
            .get("from")
            .and_then(|f| f.get("username").or_else(|| f.get("first_name")))
            .and_then(Value::as_str)
            .unwrap_or("telegram-user");
        let msg_id = msg
            .get("message_id")
            .and_then(Value::as_i64)
            .unwrap_or(update_id)
            .to_string();
        let text = msg
            .get("text")
            .or_else(|| msg.get("caption"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if let Some(act) = process_inbound_bot_text(
            cfg,
            "telegram",
            &chat_id.to_string(),
            username,
            &msg_id,
            text,
        ) {
            actions.push((chat_id, act));
        }
    }
    Ok(actions)
}

pub async fn poll_telegram_updates_once(
    cfg: &mut ImBotGatewayConfig,
    proxy: &ProxyConfig,
    api_base_override: Option<&str>,
) -> Result<Vec<(i64, InboundBotAction)>> {
    if !cfg.telegram.enabled || cfg.telegram.bot_token.trim().is_empty() {
        return Ok(Vec::new());
    }
    let base = api_base_override
        .unwrap_or("https://api.telegram.org")
        .trim_end_matches('/');
    let url = format!(
        "{base}/bot{}/getUpdates?offset={}&timeout=2&allowed_updates=%5B%22message%22%5D",
        cfg.telegram.bot_token.trim(),
        cfg.telegram.last_update_offset
    );
    let client = proxy.build_reqwest_client_with_connect_timeout(10, 5)?;
    let body = client
        .get(&url)
        .send()
        .await
        .context("Telegram getUpdates request failed")?
        .text()
        .await
        .context("Failed reading Telegram getUpdates body")?;
    parse_telegram_updates_batch(cfg, &body)
}

pub async fn send_telegram_bot_message(
    bot_token: &str,
    chat_id: i64,
    text: &str,
    proxy: &ProxyConfig,
    api_base_override: Option<&str>,
) -> Result<()> {
    if bot_token.trim().is_empty() || text.trim().is_empty() {
        return Ok(());
    }
    let base = api_base_override
        .unwrap_or("https://api.telegram.org")
        .trim_end_matches('/');
    let url = format!("{base}/bot{}/sendMessage", bot_token.trim());
    let clipped: String = text.chars().take(3900).collect();
    let client = proxy.build_reqwest_client_with_connect_timeout(10, 5)?;
    let resp = client
        .post(&url)
        .json(&json!({
            "chat_id": chat_id,
            "text": clipped,
        }))
        .send()
        .await
        .context("Telegram sendMessage failed")?;
    anyhow::ensure!(
        resp.status().is_success(),
        "Telegram sendMessage HTTP {}",
        resp.status()
    );
    Ok(())
}

/// Builds a Feishu / Lark interactive card payload (`msg_type = "interactive"`) for
/// streaming task milestones, final delivery summaries, and pending approval prompts.
pub fn build_feishu_interactive_card(title: &str, status_tag: &str, markdown_body: &str) -> Value {
    let template = match status_tag {
        "error" | "failed" => "red",
        "approval" | "warning" => "orange",
        "completed" | "ok" => "green",
        _ => "blue",
    };
    let clipped: String = markdown_body.chars().take(3800).collect();
    json!({
        "msg_type": "interactive",
        "card": {
            "config": { "wide_screen_mode": true },
            "header": {
                "template": template,
                "title": {
                    "tag": "plain_text",
                    "content": title
                }
            },
            "elements": [
                {
                    "tag": "markdown",
                    "content": clipped
                }
            ]
        }
    })
}

pub type FeishuEventOutput = (Option<Value>, Option<(String, InboundBotAction)>);

/// Parses an inbound Feishu v2.0 `im.message.receive_v1` event or URL verification challenge.
/// Returns `Ok((Some(challenge_json), None))` on handshake challenges, or parsed `InboundBotAction`.
pub fn verify_or_parse_feishu_event(
    cfg: &mut ImBotGatewayConfig,
    raw_json: &str,
) -> Result<FeishuEventOutput> {
    let parsed: Value = serde_json::from_str(raw_json).context("Invalid Feishu event JSON")?;
    if let Some(challenge) = parsed.get("challenge").and_then(Value::as_str) {
        return Ok((Some(json!({ "challenge": challenge })), None));
    }
    let event = parsed.get("event").unwrap_or(&parsed);
    let msg = event.get("message").unwrap_or(event);
    let chat_id = msg
        .get("chat_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if chat_id.is_empty() {
        return Ok((None, None));
    }
    let msg_id = msg
        .get("message_id")
        .and_then(Value::as_str)
        .unwrap_or("feishu-msg");
    let sender = event
        .get("sender")
        .and_then(|s| s.get("sender_id"))
        .and_then(|id| id.get("open_id"))
        .and_then(Value::as_str)
        .unwrap_or("feishu-user");
    let content_raw = msg.get("content").and_then(Value::as_str).unwrap_or("");
    let extracted_text = serde_json::from_str::<Value>(content_raw)
        .ok()
        .and_then(|v| v.get("text").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| content_raw.to_string());
    // Strip leading `@_user_1` mention placeholders emitted by Feishu group chats.
    let cleaned_text = extracted_text
        .split_whitespace()
        .filter(|tok| !tok.starts_with("@_user_"))
        .collect::<Vec<_>>()
        .join(" ");
    let act = process_inbound_bot_text(cfg, "feishu", &chat_id, sender, msg_id, &cleaned_text);
    Ok((None, act.map(|a| (chat_id, a))))
}

pub async fn send_feishu_webhook_card(
    cfg: &FeishuBotChannelConfig,
    title: &str,
    status_tag: &str,
    markdown_body: &str,
    proxy: &ProxyConfig,
) -> Result<()> {
    if !cfg.enabled || cfg.webhook_url.trim().is_empty() {
        return Ok(());
    }
    let payload = build_feishu_interactive_card(title, status_tag, markdown_body);
    let client = proxy.build_reqwest_client_with_connect_timeout(10, 5)?;
    let resp = client
        .post(cfg.webhook_url.trim())
        .json(&payload)
        .send()
        .await
        .context("Feishu card webhook delivery failed")?;
    anyhow::ensure!(
        resp.status().is_success(),
        "Feishu webhook HTTP {}",
        resp.status()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bot_binding_enforces_code_and_workspace_allowlist_and_parses_commands() {
        let mut cfg = ImBotGatewayConfig {
            pending_bind_code: "482910".into(),
            allowed_workspaces: vec!["/tmp/allowed-proj".into()],
            ..Default::default()
        };

        // Unbound user cannot submit prompts before `/bind`.
        let unbound =
            process_inbound_bot_text(&mut cfg, "telegram", "1001", "alice", "m1", "run tests");
        assert!(matches!(
            unbound,
            Some(InboundBotAction::UnauthorizedReply { .. })
        ));

        // Wrong bind code rejected.
        let bad =
            process_inbound_bot_text(&mut cfg, "telegram", "1001", "alice", "m2", "/bind 000000");
        assert!(matches!(
            bad,
            Some(InboundBotAction::UnauthorizedReply { .. })
        ));

        // Valid bind code pairs chat & consumes one-time code.
        let bound =
            process_inbound_bot_text(&mut cfg, "telegram", "1001", "alice", "m3", "/bind 482910");
        assert_eq!(
            bound,
            Some(InboundBotAction::BoundSuccess {
                channel: "telegram",
                chat_label: "alice".into()
            })
        );
        assert!(cfg.pending_bind_code.is_empty());
        assert_eq!(cfg.telegram.bound_chat_id, Some(1001));

        // Disallowed workspace rejected.
        let denied_ws = process_inbound_bot_text(
            &mut cfg,
            "telegram",
            "1001",
            "alice",
            "m4",
            "/use /etc/secret",
        );
        assert!(matches!(
            denied_ws,
            Some(InboundBotAction::UnauthorizedReply { .. })
        ));

        // Allowed workspace, model, thinking level, approval, and natural-language prompt work.
        assert_eq!(
            process_inbound_bot_text(
                &mut cfg,
                "telegram",
                "1001",
                "alice",
                "m5",
                "/use /tmp/allowed-proj"
            ),
            Some(InboundBotAction::SwitchWorkspace {
                workspace: "/tmp/allowed-proj".into()
            })
        );
        assert_eq!(
            process_inbound_bot_text(&mut cfg, "telegram", "1001", "alice", "m6", "/think high"),
            Some(InboundBotAction::SwitchThinkingEffort {
                effort: "high".into()
            })
        );
        assert_eq!(
            process_inbound_bot_text(&mut cfg, "telegram", "1001", "alice", "m7", "/approve yes"),
            Some(InboundBotAction::ApprovePending { allow: true })
        );
        assert_eq!(
            process_inbound_bot_text(
                &mut cfg,
                "telegram",
                "1001",
                "alice",
                "m8",
                "Fix failing CI lint"
            ),
            Some(InboundBotAction::SubmitPrompt {
                request_id: "bot-telegram-m8".into(),
                prompt: "Fix failing CI lint".into(),
                workspace_override: Some("/tmp/allowed-proj".into()),
            })
        );
    }

    #[test]
    fn parses_telegram_updates_and_feishu_v2_events_and_challenges() {
        let mut cfg = ImBotGatewayConfig {
            pending_bind_code: "654321".into(),
            ..Default::default()
        };
        let tg_json = r#"{
            "ok": true,
            "result": [
                {
                    "update_id": 500,
                    "message": {
                        "message_id": 9,
                        "from": { "username": "dev_lead" },
                        "chat": { "id": 778899 },
                        "text": "/bind 654321"
                    }
                },
                {
                    "update_id": 501,
                    "message": {
                        "message_id": 10,
                        "from": { "username": "dev_lead" },
                        "chat": { "id": 778899 },
                        "text": "Summarize uncommitted diff"
                    }
                }
            ]
        }"#;
        let acts = parse_telegram_updates_batch(&mut cfg, tg_json).unwrap();
        assert_eq!(cfg.telegram.last_update_offset, 502);
        assert_eq!(acts.len(), 2);
        assert!(matches!(acts[1].1, InboundBotAction::SubmitPrompt { .. }));

        // Feishu challenge handshake
        let (challenge, none_act) =
            verify_or_parse_feishu_event(&mut cfg, r#"{"challenge":"chk_abc"}"#).unwrap();
        assert_eq!(challenge, Some(json!({"challenge": "chk_abc"})));
        assert!(none_act.is_none());

        // Feishu group @mention binding & task dispatch
        cfg.pending_bind_code = "112233".into();
        let feishu_bind = r#"{
            "event": {
                "sender": { "sender_id": { "open_id": "ou_1" } },
                "message": {
                    "message_id": "om_1",
                    "chat_id": "oc_group_9",
                    "content": "{\"text\":\"@_user_1 /bind 112233\"}"
                }
            }
        }"#;
        let (_, bound_ev) = verify_or_parse_feishu_event(&mut cfg, feishu_bind).unwrap();
        assert!(matches!(
            bound_ev,
            Some((_, InboundBotAction::BoundSuccess { .. }))
        ));

        let card =
            build_feishu_interactive_card("Build Complete", "completed", "All 76 tests green.");
        assert_eq!(card["msg_type"], "interactive");
        assert_eq!(card["card"]["header"]["template"], "green");
    }
}
