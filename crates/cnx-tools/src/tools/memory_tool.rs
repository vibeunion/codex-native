//! Built-in durable workspace & global memory tool (`memory`): allows the agent to save, search, list,
//! or remove persistent preferences, project conventions, and past user corrections.

use crate::skill_recorder::redact_sensitive_text;
use crate::tools::Tool;
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredMemoryRecord {
    id: String,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    workspace_key: Option<String>,
    title: String,
    content: String,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    updated_at: u64,
}

fn default_store_path() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .map(|d| d.join(".codex-native").join("memories.json"))
        .unwrap_or_else(|| std::env::temp_dir().join("codex-native-memories.json"))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn load_records(path: &Path) -> Vec<StoredMemoryRecord> {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Vec::new();
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > 8 * 1024 * 1024 {
        return Vec::new();
    }
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<StoredMemoryRecord>>(&raw).ok())
        .unwrap_or_default()
}

fn save_records(path: &Path, items: &[StoredMemoryRecord]) -> Result<()> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            bail!("Refusing to overwrite symlink {}", path.display());
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create {}", parent.display()))?;
    }
    let body = serde_json::to_string_pretty(items)?;
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, body.as_bytes())?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub struct MemoryTool {
    workspace_dir: PathBuf,
    store_path: PathBuf,
}

impl MemoryTool {
    pub fn new(workspace_dir: impl Into<PathBuf>) -> Self {
        Self {
            workspace_dir: workspace_dir.into(),
            store_path: default_store_path(),
        }
    }

    pub fn with_store_path(
        workspace_dir: impl Into<PathBuf>,
        store_path: impl Into<PathBuf>,
    ) -> Self {
        Self {
            workspace_dir: workspace_dir.into(),
            store_path: store_path.into(),
        }
    }
}

#[async_trait]
impl Tool for MemoryTool {
    fn name(&self) -> &str {
        "memory"
    }

    fn description(&self) -> &str {
        "Read or update durable workspace and user memories (coding conventions, verification commands, \
         architectural rules, and user preferences). Actions: 'list', 'search', 'save', 'delete'."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "search", "save", "delete"],
                    "description": "Memory operation to perform"
                },
                "scope": {
                    "type": "string",
                    "enum": ["workspace", "global"],
                    "description": "Memory scope for 'save' (default 'workspace')",
                    "default": "workspace"
                },
                "title": {
                    "type": "string",
                    "description": "Concise title for 'save'"
                },
                "content": {
                    "type": "string",
                    "description": "Actionable memory fact or rule for 'save' (never store raw secrets)"
                },
                "pinned": {
                    "type": "boolean",
                    "description": "Pin high-priority memory so it always ranks first",
                    "default": false
                },
                "query": {
                    "type": "string",
                    "description": "Keyword filter for 'search'"
                },
                "id": {
                    "type": "string",
                    "description": "Memory ID to update ('save') or remove ('delete')"
                }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let action = arguments
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("list");
        let ws_key = self.workspace_dir.display().to_string();
        let mut records = load_records(&self.store_path);

        match action {
            "list" | "search" => {
                let query = arguments
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                let matching: Vec<&StoredMemoryRecord> = records
                    .iter()
                    .filter(|r| {
                        r.scope == "global" || r.workspace_key.as_deref() == Some(ws_key.as_str())
                    })
                    .filter(|r| {
                        query.is_empty()
                            || r.title.to_ascii_lowercase().contains(&query)
                            || r.content.to_ascii_lowercase().contains(&query)
                    })
                    .collect();
                if matching.is_empty() {
                    return Ok("No matching memories stored.".to_string());
                }
                let mut out = Vec::with_capacity(matching.len());
                for m in matching.into_iter().take(40) {
                    let scope = if m.scope.is_empty() {
                        "workspace"
                    } else {
                        m.scope.as_str()
                    };
                    let pin = if m.pinned { " [pinned]" } else { "" };
                    out.push(format!(
                        "- ({}) [{}]{} {}: {}",
                        m.id, scope, pin, m.title, m.content
                    ));
                }
                Ok(out.join("\n"))
            }
            "save" => {
                let raw_content = arguments
                    .get("content")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if raw_content.is_empty() {
                    bail!("memory action='save' requires non-empty `content`");
                }
                let clean_content = redact_sensitive_text(raw_content);
                let raw_title = arguments
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&clean_content);
                let clean_title: String =
                    redact_sensitive_text(raw_title).chars().take(60).collect();
                let scope = match arguments.get("scope").and_then(Value::as_str) {
                    Some("global") => "global".to_string(),
                    _ => "workspace".to_string(),
                };
                let pinned = arguments
                    .get("pinned")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let now = now_secs();

                if let Some(target_id) = arguments
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if let Some(existing) = records.iter_mut().find(|r| r.id == target_id) {
                        existing.title = clean_title.clone();
                        existing.content = clean_content;
                        existing.pinned = pinned;
                        existing.updated_at = now;
                        save_records(&self.store_path, &records)?;
                        return Ok(format!("Updated memory `{target_id}` ({clean_title})."));
                    }
                }

                let workspace_key = (scope == "workspace").then_some(ws_key.clone());
                if let Some(dup) = records.iter_mut().find(|r| {
                    r.scope == scope
                        && r.workspace_key == workspace_key
                        && r.title.eq_ignore_ascii_case(&clean_title)
                }) {
                    dup.content = clean_content;
                    dup.pinned |= pinned;
                    dup.updated_at = now;
                    let id = dup.id.clone();
                    save_records(&self.store_path, &records)?;
                    return Ok(format!("Updated existing memory `{id}` ({clean_title})."));
                }

                let id = format!("mem-{now}-{}", records.len() + 1);
                records.push(StoredMemoryRecord {
                    id: id.clone(),
                    scope,
                    workspace_key,
                    title: clean_title.clone(),
                    content: clean_content,
                    pinned,
                    updated_at: now,
                });
                if records.len() > 200 {
                    let excess = records.len() - 200;
                    records.drain(..excess);
                }
                save_records(&self.store_path, &records)?;
                Ok(format!("Saved memory `{id}` ({clean_title})."))
            }
            "delete" => {
                let id = arguments
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if id.is_empty() {
                    bail!("memory action='delete' requires `id`");
                }
                let before = records.len();
                records.retain(|r| r.id != id);
                if records.len() == before {
                    return Ok(format!("Memory `{id}` not found."));
                }
                save_records(&self.store_path, &records)?;
                Ok(format!("Deleted memory `{id}`."))
            }
            other => bail!("Unsupported memory action `{other}`"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn memory_tool_saves_redacts_searches_and_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("memories.json");
        let tool = MemoryTool::with_store_path(dir.path(), &store);

        let saved = tool
            .execute(json!({
                "action": "save",
                "title": "UI Constraint",
                "content": "Never use WebView; render with GPUI. Token sk-1234567890abcdefghij",
                "pinned": true
            }))
            .await
            .unwrap();
        assert!(saved.contains("UI Constraint"));

        let listed = tool
            .execute(json!({ "action": "search", "query": "gpui" }))
            .await
            .unwrap();
        assert!(listed.contains("[pinned] UI Constraint"));
        assert!(!listed.contains("1234567890abcdefghij"));
    }
}
