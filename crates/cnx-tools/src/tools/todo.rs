use anyhow::{bail, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use super::Tool;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoItem {
    pub id: String,
    pub content: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
}

#[derive(Default)]
pub struct TodoTool {
    items: Arc<Mutex<Vec<TodoItem>>>,
}

impl TodoTool {
    pub fn new() -> Self {
        Self::default()
    }
}

fn validate_status(status: &str) -> Result<()> {
    match status {
        "pending" | "in_progress" | "completed" | "cancelled" => Ok(()),
        other => bail!(
            "Invalid todo status '{other}': expected pending, in_progress, completed, or cancelled"
        ),
    }
}

fn validate_priority(priority: &str) -> Result<()> {
    match priority {
        "high" | "medium" | "low" => Ok(()),
        other => bail!("Invalid todo priority '{other}': expected high, medium, or low"),
    }
}

fn format_summary(items: &[TodoItem]) -> String {
    if items.is_empty() {
        return "Todo list is empty (0 items).".into();
    }
    let completed = items.iter().filter(|i| i.status == "completed").count();
    let in_progress = items.iter().filter(|i| i.status == "in_progress").count();
    let pending = items.iter().filter(|i| i.status == "pending").count();
    let mut lines = vec![format!(
        "Todos: {} total ({completed} completed, {in_progress} in_progress, {pending} pending)",
        items.len()
    )];
    for item in items {
        let mark = match item.status.as_str() {
            "completed" => "[x]",
            "in_progress" => "[~]",
            "cancelled" => "[-]",
            _ => "[ ]",
        };
        let prio = item
            .priority
            .as_deref()
            .map(|p| format!(" ({p})"))
            .unwrap_or_default();
        lines.push(format!("{mark} {}: {}{prio}", item.id, item.content));
    }
    lines.join("\n")
}

#[async_trait]
impl Tool for TodoTool {
    fn name(&self) -> &str {
        "todo"
    }

    fn description(&self) -> &str {
        "Read or update a structured multi-step task checklist for the current turn/session."
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["read", "write"],
                    "description": "Whether to read the current checklist or replace it with updated items"
                },
                "items": {
                    "type": "array",
                    "description": "Full checklist when action is write",
                    "items": {
                        "type": "object",
                        "properties": {
                            "id": {"type": "string"},
                            "content": {"type": "string"},
                            "status": {
                                "type": "string",
                                "enum": ["pending", "in_progress", "completed", "cancelled"]
                            },
                            "priority": {
                                "type": "string",
                                "enum": ["high", "medium", "low"]
                            }
                        },
                        "required": ["id", "content", "status"]
                    }
                }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let action = arguments
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("Missing 'action' (expected read or write)"))?;

        match action {
            "read" => {
                let guard = self.items.lock().expect("todo lock");
                Ok(format_summary(&guard))
            }
            "write" => {
                let raw_items = arguments
                    .get("items")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow::anyhow!("action 'write' requires 'items' array"))?;
                let mut parsed: Vec<TodoItem> = Vec::with_capacity(raw_items.len());
                let mut seen_ids = HashSet::new();
                let mut seen_content_status = HashSet::new();

                for (index, entry) in raw_items.iter().enumerate() {
                    let id = entry
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| anyhow::anyhow!("todo item {index} requires non-empty id"))?
                        .to_string();
                    if !seen_ids.insert(id.clone()) {
                        bail!("Duplicate todo id '{id}'");
                    }
                    let content = entry
                        .get("content")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            anyhow::anyhow!("todo item '{id}' requires non-empty content")
                        })?
                        .to_string();
                    let status = entry
                        .get("status")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .ok_or_else(|| anyhow::anyhow!("todo item '{id}' requires status"))?
                        .to_string();
                    validate_status(&status)?;
                    let priority = entry
                        .get("priority")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    if let Some(p) = &priority {
                        validate_priority(p)?;
                    }
                    let dedup_sig = format!(
                        "{}::{}",
                        status.to_ascii_lowercase(),
                        content.to_lowercase()
                    );
                    if !seen_content_status.insert(dedup_sig) {
                        continue;
                    }
                    parsed.push(TodoItem {
                        id,
                        content,
                        status,
                        priority,
                    });
                }

                let mut guard = self.items.lock().expect("todo lock");
                *guard = parsed;
                Ok(format_summary(&guard))
            }
            other => bail!("Unsupported todo action '{other}': expected read or write"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn todo_write_validate_and_read_roundtrip() {
        let tool = TodoTool::new();
        assert_eq!(
            tool.execute(json!({"action": "read"})).await.unwrap(),
            "Todo list is empty (0 items)."
        );

        let written = tool
            .execute(json!({
                "action": "write",
                "items": [
                    {"id": "1", "content": "Inspect code", "status": "completed", "priority": "high"},
                    {"id": "2", "content": "Implement fix", "status": "in_progress"},
                    {"id": "3", "content": "Run tests", "status": "pending"}
                ]
            }))
            .await
            .unwrap();
        assert!(written.contains("3 total (1 completed, 1 in_progress, 1 pending)"));
        assert!(written.contains("[x] 1: Inspect code (high)"));
        assert!(written.contains("[~] 2: Implement fix"));
        assert!(written.contains("[ ] 3: Run tests"));

        let dup = tool
            .execute(json!({
                "action": "write",
                "items": [
                    {"id": "1", "content": "A", "status": "pending"},
                    {"id": "1", "content": "B", "status": "pending"}
                ]
            }))
            .await;
        assert!(dup.is_err());

        let bad_status = tool
            .execute(json!({
                "action": "write",
                "items": [{"id": "1", "content": "A", "status": "unknown"}]
            }))
            .await;
        assert!(bad_status.is_err());
    }
}
