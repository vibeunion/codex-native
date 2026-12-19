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
    #[serde(default)]
    pub dry_run: bool,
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

pub use crate::task_state::{QueuedPromptItem, QueuedPromptMode};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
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
    pub files_changed: usize,
    pub additions: usize,
    pub deletions: usize,
    pub verification_passed: Option<bool>,
    pub verification_badge: Option<String>,
}

impl ArenaCandidate {
    pub fn scorecard_summary(&self) -> String {
        let diff_part = if self.files_changed > 0 || self.additions > 0 || self.deletions > 0 {
            format!(
                "{}f +{}/-{}",
                self.files_changed, self.additions, self.deletions
            )
        } else if !self.diff_summary.trim().is_empty() {
            self.diff_summary.trim().to_string()
        } else {
            "0f".to_string()
        };
        match (&self.verification_passed, &self.verification_badge) {
            (_, Some(badge)) if !badge.trim().is_empty() => format!("{diff_part} · {badge}"),
            (Some(true), _) => format!("{diff_part} · Verify PASS"),
            (Some(false), _) => format!("{diff_part} · Verify FAIL"),
            (None, _) => diff_part,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArenaRun {
    pub id: String,
    pub prompt: String,
    pub started_at: u64,
    pub candidates: Vec<ArenaCandidate>,
    pub keep_runner_ups: bool,
    pub conflict_files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub memory_note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_memory_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_mode: Option<cnx_runtime::SandboxMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_network: Option<bool>,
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
            workspace_dir: None,
            model: None,
            reasoning_effort: None,
            memory_note: String::new(),
            codex_memory_path: None,
            sandbox_mode: None,
            allow_network: None,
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

    /// Reads the latest automation memory (preferring live `codex_memory_path` on disk when set)
    /// and appends it to `self.prompt` so recurring runs maintain continuity.
    pub fn effective_prompt_with_memory(&self) -> String {
        let disk_mem = self
            .codex_memory_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let active_mem = disk_mem.unwrap_or_else(|| self.memory_note.trim().to_string());
        if active_mem.is_empty() {
            self.prompt.clone()
        } else {
            format!(
                "{}\n\n[Automation Memory — Persistent Context Across Runs]:\n{}",
                self.prompt.trim_end(),
                active_mem
            )
        }
    }

    /// Appends a bounded run summary entry to `memory_note` and syncs back to `codex_memory_path`
    /// if the external automation directory exists on disk.
    pub fn record_run_memory_entry(&mut self, finished_at: u64, status: &str, summary: &str) {
        const MAX_MEMORY_LINES: usize = 24;
        const MAX_MEMORY_CHARS: usize = 4_000;

        let base = self
            .codex_memory_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_else(|| self.memory_note.clone());

        let (min, hour, day, month, _) = unix_utc_fields(finished_at);
        let single_line: String = summary
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(180)
            .collect();
        let entry = format!(
            "- [{month:02}-{day:02} {hour:02}:{min:02} UTC] ({status}) {}",
            if single_line.is_empty() {
                status
            } else {
                single_line.as_str()
            }
        );

        let mut lines: Vec<String> = base
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.trim().is_empty())
            .map(str::to_string)
            .collect();
        lines.push(entry);
        if lines.len() > MAX_MEMORY_LINES {
            let drain_cnt = lines.len() - MAX_MEMORY_LINES;
            lines.drain(..drain_cnt);
        }
        let mut combined = lines.join("\n");
        if combined.chars().count() > MAX_MEMORY_CHARS {
            let total = combined.chars().count();
            combined = combined.chars().skip(total - MAX_MEMORY_CHARS).collect();
        }
        self.memory_note = combined.clone();

        if let Some(mem_path) = self
            .codex_memory_path
            .as_deref()
            .map(std::path::Path::new)
            .filter(|p| p.parent().is_some_and(|dir| dir.is_dir()))
        {
            let _ = std::fs::write(mem_path, format!("{combined}\n"));
        }
    }

    /// Parses a quick chat automation spec such as `daily | Run cargo test`.
    pub fn parse_quick_automate_spec(
        raw: &str,
        chinese: bool,
    ) -> Result<(AutomationScheduleKind, u32, String, String, String), &'static str> {
        let trimmed = raw.trim();
        let (sched_raw, prompt_raw) = if let Some((lhs, rhs)) = trimmed.split_once('|') {
            (lhs.trim(), rhs.trim())
        } else {
            let mut parts = trimmed.splitn(2, char::is_whitespace);
            let first = parts.next().unwrap_or("").trim();
            let rest = parts.next().unwrap_or("").trim();
            (first, rest)
        };
        if sched_raw.is_empty() || prompt_raw.is_empty() {
            return Err(if chinese {
                "用法：/automate <daily|weekly|30m|2h|cron> | <任务指令>"
            } else {
                "Usage: /automate <daily|weekly|30m|2h|cron> | <task prompt>"
            });
        }

        let lower = sched_raw.to_ascii_lowercase();
        let (kind, minutes, cron_expr) = if lower == "daily"
            || lower == "day"
            || sched_raw == "每天"
        {
            (AutomationScheduleKind::Daily, 1440, "0 9 * * *".to_string())
        } else if lower == "weekly" || lower == "week" || sched_raw == "每周" {
            (
                AutomationScheduleKind::Weekly,
                10080,
                "0 9 * * 1".to_string(),
            )
        } else if lower == "hourly" || lower == "hour" || sched_raw == "每小时" {
            (
                AutomationScheduleKind::Interval,
                60,
                "0 * * * *".to_string(),
            )
        } else if sched_raw.split_whitespace().count() == 5 {
            if next_cron_match_after(sched_raw, now()).is_none() {
                return Err(if chinese {
                    "Cron 表达式无效（需要 5 段，如 0 9 * * *）"
                } else {
                    "Invalid 5-field cron expression (e.g. 0 9 * * *)"
                });
            }
            (AutomationScheduleKind::Cron, 60, sched_raw.to_string())
        } else {
            let mins = if let Some(num) = lower
                .strip_suffix("min")
                .or_else(|| lower.strip_suffix('m'))
            {
                num.trim().parse::<u32>().ok()
            } else if let Some(num) = lower.strip_suffix("hr").or_else(|| lower.strip_suffix('h')) {
                num.trim()
                    .parse::<u32>()
                    .ok()
                    .and_then(|h| h.checked_mul(60))
            } else {
                lower.parse::<u32>().ok()
            };
            let Some(valid_mins) = mins.filter(|m| (1..=10080).contains(m)) else {
                return Err(if chinese {
                    "无效周期：支持 daily、weekly、hourly、30m、2h 或 5 段 Cron（用 `|` 分隔指令）"
                } else {
                    "Invalid schedule: use daily, weekly, hourly, 30m, 2h, or 5-field cron (separated by `|`)"
                });
            };
            (
                AutomationScheduleKind::Interval,
                valid_mins,
                "0 9 * * *".to_string(),
            )
        };

        let title: String = prompt_raw
            .lines()
            .next()
            .unwrap_or(prompt_raw)
            .trim()
            .chars()
            .take(36)
            .collect();
        Ok((kind, minutes, cron_expr, title, prompt_raw.to_string()))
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutomationSandboxPreflight {
    pub warning_zh: String,
    pub warning_en: String,
    pub recommended_mode: cnx_runtime::SandboxMode,
    pub recommended_allow_network: bool,
}

impl Automation {
    pub fn effective_sandbox_mode(
        &self,
        fallback: cnx_runtime::SandboxMode,
    ) -> cnx_runtime::SandboxMode {
        self.sandbox_mode.unwrap_or(fallback)
    }

    pub fn effective_allow_network(&self, fallback: bool) -> bool {
        self.allow_network.unwrap_or(fallback)
    }

    /// Static preflight checking whether an unattended automation prompt requires
    /// workspace-write or network permissions that its effective sandbox currently blocks.
    pub fn diagnose_automation_sandbox_preflight(
        &self,
        fallback_mode: cnx_runtime::SandboxMode,
        fallback_allow_network: bool,
    ) -> Option<AutomationSandboxPreflight> {
        let mode = self.effective_sandbox_mode(fallback_mode);
        let allow_net = self.effective_allow_network(fallback_allow_network)
            || mode == cnx_runtime::SandboxMode::FullAccess;
        let lower = self.prompt.to_ascii_lowercase();

        let needs_write = [
            "git commit",
            "git push",
            "git apply",
            "cargo fix",
            "npm run lint -- --fix",
            "write ",
            "fix ",
            "update ",
            "refactor ",
            "format ",
            "patch ",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
            || ["修复", "修改", "写入", "提交", "更新", "重构", "自动格式化"]
                .iter()
                .any(|kw| self.prompt.contains(kw));

        let needs_network = [
            "http://",
            "https://",
            "curl ",
            "wget ",
            "gh pr",
            "gh issue",
            "git fetch",
            "git pull",
            "git push",
            "npm install",
            "pnpm install",
            "cargo update",
            "webhook",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
            || ["联网", "拉取", "推送", "下载", "巡检线上"]
                .iter()
                .any(|kw| self.prompt.contains(kw));

        let blocked_write = needs_write && mode == cnx_runtime::SandboxMode::ReadOnly;
        let blocked_net = needs_network && !allow_net;
        if !blocked_write && !blocked_net {
            return None;
        }

        let recommended_mode = if blocked_write {
            cnx_runtime::SandboxMode::WorkspaceWrite
        } else {
            mode
        };
        let recommended_allow_network = if blocked_net {
            true
        } else {
            self.effective_allow_network(fallback_allow_network)
        };

        let (warning_zh, warning_en) = match (blocked_write, blocked_net) {
            (true, true) => (
                "沙盒预检：该后台任务包含文件修改与联网操作，但当前为只读且禁网，无人值守执行可能失败。".into(),
                "Sandbox preflight: prompt mutates files and uses network, but current policy is Read-Only without network.".into(),
            ),
            (true, false) => (
                "沙盒预检：该后台任务包含文件写入/修复指令，但当前沙盒为只读模式。".into(),
                "Sandbox preflight: prompt mutates workspace files, but current sandbox is Read-Only.".into(),
            ),
            (false, true) => (
                "沙盒预检：该后台任务包含远程拉取或 HTTP 请求，但当前沙盒未开启网络访问。".into(),
                "Sandbox preflight: prompt requires network access, which is currently disabled.".into(),
            ),
            (false, false) => unreachable!(),
        };

        Some(AutomationSandboxPreflight {
            warning_zh,
            warning_en,
            recommended_mode,
            recommended_allow_network,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automation_memory_syncs_with_codex_memory_file_and_caps_entries() {
        let dir = tempfile::tempdir().unwrap();
        let mem_path = dir.path().join("memory.md");
        std::fs::write(&mem_path, "- [seed] initial triage state\n").unwrap();

        let mut job = Automation {
            id: "auto-1".into(),
            name: "Nightly CI".into(),
            prompt: "Audit failing tests".into(),
            codex_memory_path: Some(mem_path.to_string_lossy().into_owned()),
            ..Default::default()
        };

        let prompt_before = job.effective_prompt_with_memory();
        assert!(prompt_before.contains("Audit failing tests"));
        assert!(prompt_before.contains("initial triage state"));

        for idx in 0..28u64 {
            job.record_run_memory_entry(
                1_712_000_000 + idx * 60,
                "completed",
                &format!("run #{idx} fixed flake"),
            );
        }

        let on_disk = std::fs::read_to_string(&mem_path).unwrap();
        let line_count = on_disk.lines().filter(|l| !l.trim().is_empty()).count();
        assert_eq!(line_count, 24);
        assert!(on_disk.contains("run #27 fixed flake"));
        assert!(!on_disk.contains("initial triage state"));
        assert!(job
            .effective_prompt_with_memory()
            .contains("run #27 fixed flake"));
    }

    #[test]
    fn parse_quick_automate_spec_supports_daily_interval_and_cron() {
        let (kind, mins, _, title, prompt) =
            Automation::parse_quick_automate_spec("daily | Run cargo test --workspace", false)
                .unwrap();
        assert_eq!(kind, AutomationScheduleKind::Daily);
        assert_eq!(mins, 1440);
        assert_eq!(title, "Run cargo test --workspace");
        assert_eq!(prompt, "Run cargo test --workspace");

        let (kind2, mins2, _, _, prompt2) =
            Automation::parse_quick_automate_spec("30m | Check PR CI status", false).unwrap();
        assert_eq!(kind2, AutomationScheduleKind::Interval);
        assert_eq!(mins2, 30);
        assert_eq!(prompt2, "Check PR CI status");

        let (kind3, mins3, _, _, _) =
            Automation::parse_quick_automate_spec("2h Refresh docs", false).unwrap();
        assert_eq!(kind3, AutomationScheduleKind::Interval);
        assert_eq!(mins3, 120);

        let (kind4, _, cron4, _, prompt4) =
            Automation::parse_quick_automate_spec("0 9 * * 1-5 | Weekday morning brief", true)
                .unwrap();
        assert_eq!(kind4, AutomationScheduleKind::Cron);
        assert_eq!(cron4, "0 9 * * 1-5");
        assert_eq!(prompt4, "Weekday morning brief");

        assert!(Automation::parse_quick_automate_spec("badcron | test", false).is_err());
        assert!(Automation::parse_quick_automate_spec("daily", false).is_err());
    }

    #[test]
    fn automation_sandbox_preflight_flags_readonly_write_and_disabled_network() {
        let mut job = Automation {
            id: "auto-sb".into(),
            name: "Auto Fix & Push".into(),
            prompt: "Fix failing lint and git push https://example.com/repo.git".into(),
            ..Default::default()
        };
        let diag = job
            .diagnose_automation_sandbox_preflight(cnx_runtime::SandboxMode::ReadOnly, false)
            .expect("should warn");
        assert_eq!(
            diag.recommended_mode,
            cnx_runtime::SandboxMode::WorkspaceWrite
        );
        assert!(diag.recommended_allow_network);

        job.sandbox_mode = Some(diag.recommended_mode);
        job.allow_network = Some(diag.recommended_allow_network);
        assert!(job
            .diagnose_automation_sandbox_preflight(cnx_runtime::SandboxMode::ReadOnly, false)
            .is_none());
    }
}
