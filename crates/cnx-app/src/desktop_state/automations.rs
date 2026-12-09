use super::{new_id, now};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationRunRecord {
    pub id: String,
    pub automation_id: String,
    pub automation_name: String,
    pub session_id: String,
    pub started_at: u64,
    pub finished_at: u64,
    pub duration_secs: u64,
    pub status: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: String,
    pub diff_summary: String,
    pub summary: String,
}

/// Checks whether today's / current session spend has exceeded a configured USD cap.
pub fn export_automations_json(list: &[Automation]) -> anyhow::Result<String> {
    Ok(serde_json::to_string_pretty(list)?)
}

pub fn merge_imported_automations(
    existing: &mut Vec<Automation>,
    raw_json: &str,
) -> anyhow::Result<usize> {
    let imported: Vec<Automation> = serde_json::from_str(raw_json)
        .map_err(|err| anyhow::anyhow!("Invalid automations bundle JSON: {err}"))?;
    let mut added = 0usize;
    for mut item in imported {
        if item.id.trim().is_empty() {
            item.id = new_id();
        }
        if !existing.iter().any(|cur| cur.id == item.id) {
            existing.push(item);
            added += 1;
        }
    }
    Ok(added)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationScheduleKind {
    #[default]
    Interval,
    Daily,
    Weekly,
    Cron,
}

impl AutomationScheduleKind {
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Interval => "按分钟间隔",
            Self::Daily => "每天定时",
            Self::Weekly => "每周定时",
            Self::Cron => "Cron 表达式",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Interval => "Interval (mins)",
            Self::Daily => "Daily",
            Self::Weekly => "Weekly",
            Self::Cron => "Cron expression",
        }
    }
}

pub use cnx_protocol::AutomationTriggerKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueuedPromptMode {
    #[default]
    AfterTurn,
    SteerNow,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedPromptItem {
    pub id: String,
    pub text: String,
    pub mode: QueuedPromptMode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<cnx_runtime::ImageAttachment>,
}

impl QueuedPromptItem {
    pub fn has_attachments(&self) -> bool {
        !self.skills.is_empty() || !self.files.is_empty() || !self.images.is_empty()
    }

    pub fn display_preview(&self) -> String {
        if let Some(line) = self.text.lines().map(str::trim).find(|l| !l.is_empty()) {
            return line.to_string();
        }
        if !self.images.is_empty() {
            return format!("[{} image(s)]", self.images.len());
        }
        if !self.files.is_empty() || !self.skills.is_empty() {
            return "[Attachments]".to_string();
        }
        String::new()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArenaCandidate {
    pub session_id: String,
    pub label: String,
    pub model_id: String,
    pub worktree_path: Option<PathBuf>,
    pub worktree_branch: Option<String>,
    pub base_branch: Option<String>,
    pub status: String,
    pub diff_summary: String,
    pub tokens: usize,
    pub elapsed_secs: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArenaRun {
    pub id: String,
    pub prompt: String,
    pub started_at: u64,
    pub candidates: Vec<ArenaCandidate>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Automation {
    pub id: String,
    pub name: String,
    pub prompt: String,
    pub minutes: u32,
    pub enabled: bool,
    pub next_run: u64,
    pub schedule_kind: AutomationScheduleKind,
    pub cron_expr: String,
    pub use_worktree: bool,
    pub last_run_at: Option<u64>,
    pub last_status: Option<String>,
    pub reuse_thread: bool,
    pub reuse_thread_id: Option<String>,
    pub trigger_kind: AutomationTriggerKind,
    pub trigger_filter: String,
    pub last_event_cursor: String,
}

impl Default for Automation {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            prompt: String::new(),
            minutes: 60,
            enabled: false,
            next_run: 0,
            schedule_kind: AutomationScheduleKind::Interval,
            cron_expr: "0 9 * * *".into(),
            use_worktree: true,
            last_run_at: None,
            last_status: None,
            reuse_thread: false,
            reuse_thread_id: None,
            trigger_kind: AutomationTriggerKind::Schedule,
            trigger_filter: String::new(),
            last_event_cursor: String::new(),
        }
    }
}

fn cron_field_matches(expr: &str, value: u32) -> bool {
    let trimmed = expr.trim();
    if trimmed == "*" {
        return true;
    }
    for part in trimmed.split(',') {
        let p = part.trim();
        if let Some(step_str) = p.strip_prefix("*/") {
            if let Ok(step) = step_str.parse::<u32>() {
                if step > 0 && value.is_multiple_of(step) {
                    return true;
                }
            }
        } else if let Some((a, b)) = p.split_once('-') {
            if let (Ok(start), Ok(end)) = (a.parse::<u32>(), b.parse::<u32>()) {
                if value >= start && value <= end {
                    return true;
                }
            }
        } else if let Ok(exact) = p.parse::<u32>() {
            if exact == value {
                return true;
            }
        }
    }
    false
}

/// Howard Hinnant civil-from-days UTC breakdown returning (minute, hour, day, month, weekday 0=Sun..6).
fn unix_utc_fields(unix_secs: u64) -> (u32, u32, u32, u32, u32) {
    let days = (unix_secs / 86_400) as i64;
    let rem = (unix_secs % 86_400) as u32;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let weekday = ((days + 4).rem_euclid(7)) as u32;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (minute, hour, day, month, weekday)
}

pub fn next_cron_match_after(cron_expr: &str, now_secs: u64) -> Option<u64> {
    let parts: Vec<&str> = cron_expr.split_whitespace().collect();
    if parts.len() != 5 {
        return None;
    }
    let start_min = (now_secs / 60) + 1;
    // Scan up to 14 days (20_160 minutes)
    for offset in 0..20_160u64 {
        let candidate = (start_min + offset) * 60;
        let (min, hour, dom, mon, dow) = unix_utc_fields(candidate);
        if cron_field_matches(parts[0], min)
            && cron_field_matches(parts[1], hour)
            && cron_field_matches(parts[2], dom)
            && cron_field_matches(parts[3], mon)
            && cron_field_matches(parts[4], dow)
        {
            return Some(candidate);
        }
    }
    None
}

impl Automation {
    pub fn validate_schedule_localized(
        name: &str,
        prompt: &str,
        kind: AutomationScheduleKind,
        minutes: &str,
        cron_expr: &str,
        chinese: bool,
    ) -> Result<u32, &'static str> {
        if name.trim().is_empty() || prompt.trim().is_empty() {
            return Err(if chinese {
                "名称和任务不能为空"
            } else {
                "Name and task are required"
            });
        }
        match kind {
            AutomationScheduleKind::Interval => {
                Self::validate_localized(name, prompt, minutes, chinese)
            }
            AutomationScheduleKind::Daily => Ok(1440),
            AutomationScheduleKind::Weekly => Ok(10080),
            AutomationScheduleKind::Cron => {
                if next_cron_match_after(cron_expr, now()).is_none() {
                    return Err(if chinese {
                        "Cron 表达式无效（需要 5 段，如 0 9 * * *）"
                    } else {
                        "Invalid 5-field cron (e.g. 0 9 * * *)"
                    });
                }
                Ok(60)
            }
        }
    }

    pub fn next_run_after(&self, now_secs: u64) -> u64 {
        match self.schedule_kind {
            AutomationScheduleKind::Interval => now_secs + u64::from(self.minutes.max(1)) * 60,
            AutomationScheduleKind::Daily => now_secs + 86_400,
            AutomationScheduleKind::Weekly => now_secs + 7 * 86_400,
            AutomationScheduleKind::Cron => next_cron_match_after(&self.cron_expr, now_secs)
                .unwrap_or_else(|| now_secs + u64::from(self.minutes.max(1)) * 60),
        }
    }

    pub fn validate_localized(
        name: &str,
        prompt: &str,
        minutes: &str,
        chinese: bool,
    ) -> Result<u32, &'static str> {
        if name.trim().is_empty() || prompt.trim().is_empty() {
            return Err(if chinese {
                "名称和任务不能为空"
            } else {
                "Name and task are required"
            });
        }
        let minutes = minutes.parse::<u32>().map_err(|_| {
            if chinese {
                "请输入有效的分钟数"
            } else {
                "Enter minutes"
            }
        })?;
        if !(1..=10080).contains(&minutes) {
            return Err(if chinese {
                "间隔须为 1–10080 分钟"
            } else {
                "Interval must be 1–10080 minutes"
            });
        }
        Ok(minutes)
    }

    #[cfg(test)]
    pub fn validate(name: &str, prompt: &str, minutes: &str) -> Result<u32, &'static str> {
        Self::validate_localized(name, prompt, minutes, false)
    }
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AutomationInboxItem {
    pub id: String,
    pub automation_id: String,
    pub automation_name: String,
    pub session_id: String,
    pub created_at: u64,
    pub status: String,
    pub summary: String,
    pub worktree_path: Option<String>,
    pub worktree_branch: Option<String>,
    pub base_branch: Option<String>,
    pub unread: bool,
    pub archived: bool,
}

impl Default for AutomationInboxItem {
    fn default() -> Self {
        Self {
            id: String::new(),
            automation_id: String::new(),
            automation_name: String::new(),
            session_id: String::new(),
            created_at: 0,
            status: "completed".into(),
            summary: String::new(),
            worktree_path: None,
            worktree_branch: None,
            base_branch: None,
            unread: true,
            archived: false,
        }
    }
}
