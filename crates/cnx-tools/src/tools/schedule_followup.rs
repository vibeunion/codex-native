//! Agent self-scheduling tool (`schedule_followup`): lets Codex schedule a future wakeup or recurring check
//! on the active thread (thread-reusing automation) or into the Review Queue.

use crate::tools::Tool;
use anyhow::{bail, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledFollowupRequest {
    pub title: String,
    pub prompt: String,
    pub delay_minutes: u32,
    pub cron_expr: Option<String>,
    pub recurring: bool,
    pub reuse_current_thread: bool,
    pub use_worktree: bool,
}

fn followup_queue() -> &'static Mutex<Vec<ScheduledFollowupRequest>> {
    static QUEUE: OnceLock<Mutex<Vec<ScheduledFollowupRequest>>> = OnceLock::new();
    QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn enqueue_scheduled_followup(req: ScheduledFollowupRequest) {
    if let Ok(mut guard) = followup_queue().lock() {
        if guard.len() < 64 {
            guard.push(req);
        }
    }
}

pub fn drain_scheduled_followups() -> Vec<ScheduledFollowupRequest> {
    followup_queue()
        .lock()
        .map(|mut g| std::mem::take(&mut *g))
        .unwrap_or_default()
}

pub struct ScheduleFollowupTool;

impl Default for ScheduleFollowupTool {
    fn default() -> Self {
        Self::new()
    }
}

impl ScheduleFollowupTool {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Tool for ScheduleFollowupTool {
    fn name(&self) -> &str {
        "schedule_followup"
    }

    fn description(&self) -> &str {
        "Schedule a future follow-up wakeup or recurring check for yourself (e.g. re-checking CI/deployment in 15 minutes, \
         polling a long job, or running a daily audit). Supports continuing the current conversation thread (`reuse_current_thread: true`) \
         or landing results in the Automations Review Queue."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "title": {
                    "type": "string",
                    "description": "Short human-readable title for the scheduled wakeup"
                },
                "prompt": {
                    "type": "string",
                    "description": "Self-contained instructions to execute when woken up"
                },
                "delay_minutes": {
                    "type": "integer",
                    "description": "Minutes until next wakeup (1..=10080, default 15)",
                    "default": 15
                },
                "cron_expr": {
                    "type": "string",
                    "description": "Optional 5-field UTC cron expression (e.g. '0 9 * * 1-5') instead of fixed minutes"
                },
                "recurring": {
                    "type": "boolean",
                    "description": "Whether the schedule repeats periodically (default false = one-shot wakeup)",
                    "default": false
                },
                "reuse_current_thread": {
                    "type": "boolean",
                    "description": "Continue in the current thread history when triggered (default true)",
                    "default": true
                },
                "use_worktree": {
                    "type": "boolean",
                    "description": "Isolate execution in a dedicated Git worktree when creating a new thread (default false when reusing thread)",
                    "default": false
                }
            },
            "required": ["title", "prompt"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let title = arguments
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let prompt = arguments
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if title.is_empty() || prompt.is_empty() {
            bail!("schedule_followup requires non-empty `title` and `prompt`");
        }
        let delay_minutes = arguments
            .get("delay_minutes")
            .and_then(Value::as_u64)
            .unwrap_or(15)
            .clamp(1, 10_080) as u32;
        let cron_expr = arguments
            .get("cron_expr")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if let Some(ref cron) = cron_expr {
            if cron.split_whitespace().count() != 5 {
                bail!("Invalid `cron_expr`: expected 5 whitespace-separated cron fields");
            }
        }
        let recurring = arguments
            .get("recurring")
            .and_then(Value::as_bool)
            .unwrap_or(cron_expr.is_some());
        let reuse_current_thread = arguments
            .get("reuse_current_thread")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let use_worktree = arguments
            .get("use_worktree")
            .and_then(Value::as_bool)
            .unwrap_or(!reuse_current_thread);

        let req = ScheduledFollowupRequest {
            title: title.chars().take(64).collect(),
            prompt: prompt.to_string(),
            delay_minutes,
            cron_expr: cron_expr.clone(),
            recurring,
            reuse_current_thread,
            use_worktree,
        };
        enqueue_scheduled_followup(req);

        let cadence = match cron_expr {
            Some(c) => format!("cron `{c}`"),
            None if recurring => format!("every {delay_minutes} minute(s)"),
            None => format!("in {delay_minutes} minute(s) (one-shot)"),
        };
        Ok(format!(
            "Scheduled follow-up '{}' ({cadence}, reuse_current_thread={reuse_current_thread}).",
            title
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn schedules_and_drains_followup_requests() {
        let _ = drain_scheduled_followups();
        let tool = ScheduleFollowupTool::new();
        let out = tool
            .execute(json!({
                "title": "Verify CI run",
                "prompt": "Check `gh pr checks` and summarize status.",
                "delay_minutes": 10,
                "reuse_current_thread": true
            }))
            .await
            .unwrap();
        assert!(out.contains("Verify CI run"));
        let drained = drain_scheduled_followups();
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].delay_minutes, 10);
        assert!(drained[0].reuse_current_thread);
        assert!(!drained[0].recurring);
    }
}
