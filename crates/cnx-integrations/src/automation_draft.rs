//! In-conversation automation draft detection for one-click prefilled scheduled tasks.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationDraftSuggestion {
    pub title: String,
    pub prompt: String,
    /// `"daily"` | `"weekly"` | `"interval"`
    pub schedule_kind: String,
    pub interval_minutes: u32,
    pub cron_expr: String,
    pub use_worktree: bool,
}

/// Detects recurring task intent in a user message and synthesizes a prefilled automation draft.
pub fn suggest_automation_draft_from_prompt(
    message: &str,
    default_worktree: bool,
) -> Option<AutomationDraftSuggestion> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();

    let (schedule_kind, interval_minutes, cron_expr) = if lower.contains("every hour")
        || lower.contains("hourly")
        || trimmed.contains("每小时")
    {
        ("interval", 60, "0 * * * *")
    } else if lower.contains("every week")
        || lower.contains("weekly")
        || trimmed.contains("每周")
    {
        ("weekly", 10_080, "0 9 * * 1")
    } else if lower.contains("every day")
        || lower.contains("daily")
        || lower.contains("every morning")
        || trimmed.contains("每天")
        || trimmed.contains("每日")
        || trimmed.contains("定时")
    {
        ("daily", 1_440, "0 9 * * *")
    } else {
        return None;
    };

    let title_body = trimmed
        .chars()
        .take(36)
        .collect::<String>()
        .trim_end_matches(|c: char| c.is_whitespace() || c == ',' || c == '，' || c == '.')
        .to_string();

    Some(AutomationDraftSuggestion {
        title: if title_body.is_empty() {
            "Scheduled Task".to_string()
        } else {
            title_body
        },
        prompt: trimmed.to_string(),
        schedule_kind: schedule_kind.to_string(),
        interval_minutes,
        cron_expr: cron_expr.to_string(),
        use_worktree: default_worktree,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_daily_and_weekly_recurring_intent() {
        let zh = suggest_automation_draft_from_prompt("每天早上检查失败的 CI 并总结", true)
            .expect("expected daily draft");
        assert_eq!(zh.schedule_kind, "daily");
        assert_eq!(zh.cron_expr, "0 9 * * *");
        assert!(zh.use_worktree);

        let en = suggest_automation_draft_from_prompt("Run a weekly dependency audit", false)
            .expect("expected weekly draft");
        assert_eq!(en.schedule_kind, "weekly");
        assert_eq!(en.cron_expr, "0 9 * * 1");
        assert!(!en.use_worktree);
    }

    #[test]
    fn ignores_one_shot_prompts() {
        assert!(suggest_automation_draft_from_prompt("Refactor src/lib.rs", true).is_none());
    }
}
