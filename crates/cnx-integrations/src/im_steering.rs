//! Platform-neutral remote steering command parser and interactive card payload builder.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SteeringAction {
    Approve,
    Deny,
    Pause,
    Resume,
    Status,
    SteerText(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteeringCardPayload {
    pub task_id: String,
    pub title: String,
    pub status_label: String,
    pub summary: String,
    pub awaiting_approval: bool,
}

/// Parses slash commands arriving from an external messaging bot channel.
pub fn parse_steering_command(input: &str) -> Option<SteeringAction> {
    let trimmed = input.trim();
    if !trimmed.starts_with('/') {
        return None;
    }
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let cmd = parts.next()?.to_ascii_lowercase();
    let rest = parts.next().map(str::trim).unwrap_or("");
    match cmd.as_str() {
        "/approve" => Some(SteeringAction::Approve),
        "/deny" => Some(SteeringAction::Deny),
        "/pause" => Some(SteeringAction::Pause),
        "/resume" => Some(SteeringAction::Resume),
        "/status" => Some(SteeringAction::Status),
        "/steer" if !rest.is_empty() => Some(SteeringAction::SteerText(rest.to_string())),
        _ => None,
    }
}

/// Builds a platform-neutral interactive steering card envelope suitable for messaging gateways.
pub fn build_steering_card_json(payload: &SteeringCardPayload) -> Value {
    let mut actions = vec![
        json!({ "id": "status", "label": "Status", "command": "/status" }),
        json!({ "id": "pause", "label": "Pause", "command": "/pause" }),
        json!({ "id": "resume", "label": "Resume", "command": "/resume" }),
    ];
    if payload.awaiting_approval {
        actions.insert(
            0,
            json!({ "id": "deny", "label": "Deny", "command": "/deny", "style": "danger" }),
        );
        actions.insert(
            0,
            json!({ "id": "approve", "label": "Approve", "command": "/approve", "style": "primary" }),
        );
    }
    json!({
        "schema": "steering_card.v1",
        "task_id": payload.task_id,
        "title": payload.title,
        "status": payload.status_label,
        "summary": payload.summary,
        "actions": actions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_steering_commands_and_rejects_empty_steer() {
        assert_eq!(
            parse_steering_command("/approve"),
            Some(SteeringAction::Approve)
        );
        assert_eq!(parse_steering_command("/DENY"), Some(SteeringAction::Deny));
        assert_eq!(
            parse_steering_command("/steer focus on unit tests"),
            Some(SteeringAction::SteerText("focus on unit tests".into()))
        );
        assert_eq!(parse_steering_command("/steer   "), None);
        assert_eq!(parse_steering_command("plain text"), None);
    }

    #[test]
    fn builds_card_with_approval_buttons_when_awaiting() {
        let card = build_steering_card_json(&SteeringCardPayload {
            task_id: "t-1".into(),
            title: "Deploy check".into(),
            status_label: "waiting".into(),
            summary: "Needs confirmation".into(),
            awaiting_approval: true,
        });
        assert_eq!(card["schema"], "steering_card.v1");
        let actions = card["actions"].as_array().expect("actions array");
        assert_eq!(actions[0]["command"], "/approve");
        assert_eq!(actions[1]["command"], "/deny");
    }
}
