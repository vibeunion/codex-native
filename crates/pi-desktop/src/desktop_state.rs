use crate::{Language, ThemePreference};
use anyhow::Context as _;
use pi_agent_core::{auth::AuthProvider, EngineKind, PolicyProfile, Session};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Serialize)]
struct SafeWebSearchConfig<'a> {
    backend: &'a pi_agent_core::WebSearchBackend,
    searxng_url: &'a str,
}

fn serialize_web_search_config_without_secrets<S: serde::Serializer>(
    cfg: &pi_agent_core::WebSearchConfig,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    SafeWebSearchConfig {
        backend: &cfg.backend,
        searxng_url: &cfg.searxng_url,
    }
    .serialize(serializer)
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub api_base: Option<String>,
    /// Imported endpoints must not inherit process credentials after a restart.
    pub allow_environment_credentials: bool,
    pub model: String,
    pub language: Language,
    pub theme: ThemePreference,
    pub reduced_motion: bool,
    pub settings_section: Option<String>,
    /// Interface text size in px. Icons, spacing, and fixed workflow geometry stay unscaled.
    #[serde(default = "default_ui_font_size")]
    pub ui_font_size_px: u8,
    #[serde(default)]
    pub engine: EngineKind,
    #[serde(default)]
    pub policy_profile: PolicyProfile,
    #[serde(default)]
    pub auth_provider: Option<AuthProvider>,
    #[serde(default)]
    pub codex_import_prompt_dismissed: bool,
    #[serde(default)]
    pub desktop_control_enabled: bool,
    #[serde(default)]
    pub mcp_servers: Vec<pi_agent_core::mcp::McpServerConfig>,
    #[serde(default)]
    pub reasoning_effort: pi_agent_core::ReasoningEffort,
    #[serde(default = "default_true")]
    pub desktop_notifications_enabled: bool,
    #[serde(default)]
    pub sandbox_mode: pi_agent_core::SandboxMode,
    #[serde(default = "default_true")]
    pub sandbox_allow_network: bool,
    #[serde(default)]
    pub sandbox_backend: pi_agent_core::SandboxBackend,
    #[serde(default)]
    pub sandbox_container_image: String,
    #[serde(default)]
    pub sandbox_allowed_domains: Vec<String>,
    #[serde(default)]
    pub web_search_enabled: bool,
    #[serde(default = "default_true")]
    pub auto_compact_enabled: bool,
    #[serde(default)]
    pub proxy: pi_agent_core::ProxyConfig,
    #[serde(default)]
    pub gist_sync: pi_agent_core::GistSyncConfig,
    #[serde(default)]
    pub installed_plugins: Vec<pi_agent_core::InstalledPluginState>,
    #[serde(default)]
    pub remote_sandbox: pi_agent_core::RemoteSandboxConfig,
    #[serde(default)]
    pub update_repo: String,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default)]
    pub voice_cli_path: String,
    #[serde(default)]
    pub voice_model_path: String,
    #[serde(default = "default_voice_lang")]
    pub voice_language: String,
    #[serde(default)]
    pub tts_on_completion: bool,
    #[serde(default)]
    pub keybinding_overrides: HashMap<String, String>,
    #[serde(default)]
    pub direct_remote: pi_agent_core::DirectRemoteConfig,
    #[serde(default)]
    pub saved_terminal_actions: HashMap<String, Vec<SavedTerminalAction>>,
    #[serde(default)]
    pub prompt_history: Vec<String>,
    #[serde(default)]
    pub browser_cdp_url: String,
    #[serde(default)]
    pub vim_composer_mode: bool,
    #[serde(default = "default_true")]
    pub codex_auto_sync_enabled: bool,
    #[serde(default)]
    pub codex_plugin_overrides: HashMap<String, bool>,
    #[serde(default = "default_true")]
    pub codex_rules_enabled: bool,
    #[serde(default = "default_true")]
    pub codex_memories_enabled: bool,
    #[serde(default = "default_true")]
    pub use_local_memories: bool,
    #[serde(default = "default_true")]
    pub generate_local_memories: bool,
    #[serde(default)]
    pub personality: pi_agent_core::AgentPersonality,
    #[serde(default)]
    pub custom_personality_note: String,
    #[serde(default)]
    pub session_tags: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub budget: BudgetConfig,
    #[serde(default)]
    pub model_routing: ModelRoutingConfig,
    #[serde(default)]
    pub managed_shell_env_policy: Option<pi_agent_core::CodexShellEnvPolicy>,
    #[serde(default)]
    pub managed_model_catalog: Vec<pi_agent_core::CodexModelCatalogEntry>,
    #[serde(default = "default_true")]
    pub enforce_dangerous_command_guard: bool,
    #[serde(default = "default_true")]
    pub dlp_guard_enabled: bool,
    #[serde(default = "default_true")]
    pub mcp_deferred_loading: bool,
    #[serde(default)]
    pub marketplace_repo: String,
    #[serde(default = "default_true")]
    pub sound_chime_enabled: bool,
    #[serde(default)]
    pub prompt_cache_retention: String,
    #[serde(default, serialize_with = "serialize_web_search_config_without_secrets")]
    pub web_search_config: pi_agent_core::WebSearchConfig,
    #[serde(default = "default_true")]
    pub quick_ask_hotkey_enabled: bool,
    #[serde(default = "default_true")]
    pub voice_ptt_hotkey_enabled: bool,
    #[serde(default)]
    pub native_tray_enabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BudgetConfig {
    pub daily_usd_limit: f64,
    pub session_usd_limit: f64,
    pub automation_usd_limit: f64,
    pub pause_automations_on_limit: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelRoutingConfig {
    pub subagent_model: String,
    pub compact_model: String,
    pub summary_model: String,
    pub fallback_models: Vec<String>,
}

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
pub fn check_budget_status_localized(
    budget: &BudgetConfig,
    today_usd: f64,
    session_usd: f64,
    is_automation: bool,
    chinese: bool,
) -> Option<String> {
    if budget.daily_usd_limit > 0.0 && today_usd >= budget.daily_usd_limit {
        return Some(if chinese {
            format!(
                "已达到每日预算上限 (${today_usd:.4} / ${:.4})",
                budget.daily_usd_limit
            )
        } else {
            format!(
                "Daily budget cap reached (${today_usd:.4} / ${:.4})",
                budget.daily_usd_limit
            )
        });
    }
    if budget.session_usd_limit > 0.0 && session_usd >= budget.session_usd_limit {
        return Some(if chinese {
            format!(
                "已达到单会话预算上限 (${session_usd:.4} / ${:.4})",
                budget.session_usd_limit
            )
        } else {
            format!(
                "Session budget cap reached (${session_usd:.4} / ${:.4})",
                budget.session_usd_limit
            )
        });
    }
    if is_automation
        && budget.automation_usd_limit > 0.0
        && session_usd >= budget.automation_usd_limit
    {
        return Some(if chinese {
            format!(
                "已达到自动化任务预算上限 (${session_usd:.4} / ${:.4})",
                budget.automation_usd_limit
            )
        } else {
            format!(
                "Automation run budget cap reached (${session_usd:.4} / ${:.4})",
                budget.automation_usd_limit
            )
        });
    }
    None
}

/// Checks whether today's / current session spend has exceeded a configured USD cap.
#[cfg(test)]
pub fn check_budget_status(
    budget: &BudgetConfig,
    today_usd: f64,
    session_usd: f64,
    is_automation: bool,
) -> Option<String> {
    check_budget_status_localized(budget, today_usd, session_usd, is_automation, false)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedTerminalAction {
    pub id: String,
    pub label: String,
    pub command: String,
}
fn default_voice_lang() -> String {
    "auto".into()
}
fn default_true() -> bool {
    true
}
fn default_ui_font_size() -> u8 {
    14
}
pub fn commit_ui_font_size(draft: &str, current: u8) -> u8 {
    let current = current.clamp(12, 20);
    let Some(parsed) = draft.trim().parse::<f32>().ok() else {
        return current;
    };
    if !parsed.is_finite() {
        return current;
    }
    parsed.round().clamp(12., 20.) as u8
}
pub fn ui_text_px(base: f32, font_size: u8) -> f32 {
    // native desktop font tokens retain their pixel offset from the interface size.
    base + f32::from(font_size.clamp(12, 20)) - 14.
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            api_base: None,
            allow_environment_credentials: true,
            model: crate::MODELS[0].1.into(),
            language: Language::Chinese,
            theme: ThemePreference::default(),
            reduced_motion: false,
            settings_section: None,
            ui_font_size_px: default_ui_font_size(),
            engine: EngineKind::default(),
            policy_profile: PolicyProfile::default(),
            auth_provider: None,
            codex_import_prompt_dismissed: false,
            desktop_control_enabled: false,
            mcp_servers: Vec::new(),
            reasoning_effort: pi_agent_core::ReasoningEffort::Default,
            desktop_notifications_enabled: true,
            sandbox_mode: pi_agent_core::SandboxMode::default(),
            sandbox_allow_network: true,
            sandbox_backend: pi_agent_core::SandboxBackend::default(),
            sandbox_container_image: String::new(),
            sandbox_allowed_domains: Vec::new(),
            web_search_enabled: false,
            auto_compact_enabled: true,
            proxy: pi_agent_core::ProxyConfig::default(),
            gist_sync: pi_agent_core::GistSyncConfig::default(),
            installed_plugins: Vec::new(),
            remote_sandbox: pi_agent_core::RemoteSandboxConfig::default(),
            update_repo: String::new(),
            auto_check_updates: true,
            voice_cli_path: String::new(),
            voice_model_path: String::new(),
            voice_language: default_voice_lang(),
            tts_on_completion: false,
            keybinding_overrides: HashMap::new(),
            direct_remote: pi_agent_core::DirectRemoteConfig::default(),
            saved_terminal_actions: HashMap::new(),
            prompt_history: Vec::new(),
            browser_cdp_url: String::new(),
            vim_composer_mode: false,
            codex_auto_sync_enabled: true,
            codex_plugin_overrides: HashMap::new(),
            codex_rules_enabled: true,
            codex_memories_enabled: true,
            use_local_memories: true,
            generate_local_memories: true,
            personality: pi_agent_core::AgentPersonality::default(),
            custom_personality_note: String::new(),
            session_tags: HashMap::new(),
            budget: BudgetConfig::default(),
            model_routing: ModelRoutingConfig::default(),
            managed_shell_env_policy: None,
            managed_model_catalog: Vec::new(),
            enforce_dangerous_command_guard: true,
            dlp_guard_enabled: true,
            mcp_deferred_loading: true,
            marketplace_repo: String::new(),
            sound_chime_enabled: true,
            prompt_cache_retention: String::new(),
            web_search_config: pi_agent_core::WebSearchConfig::default(),
            quick_ask_hotkey_enabled: true,
            voice_ptt_hotkey_enabled: true,
            native_tray_enabled: false,
        }
    }
}
impl Preferences {
    pub fn startup_api_key(&self, environment_key: Option<String>) -> String {
        if self.allow_environment_credentials {
            environment_key.unwrap_or_default()
        } else {
            String::new()
        }
    }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationTriggerKind {
    #[default]
    Schedule,
    FileWatch,
    GitCommit,
    GitHubIssues,
    GitHubPrComments,
    GitHubCiFailed,
}

impl AutomationTriggerKind {
    pub const ALL: [Self; 6] = [
        Self::Schedule,
        Self::FileWatch,
        Self::GitCommit,
        Self::GitHubIssues,
        Self::GitHubPrComments,
        Self::GitHubCiFailed,
    ];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Schedule => "定时调度",
            Self::FileWatch => "文件变更监听",
            Self::GitCommit => "Git 提交触发",
            Self::GitHubIssues => "GitHub 新 Issue",
            Self::GitHubPrComments => "GitHub PR 评论",
            Self::GitHubCiFailed => "GitHub CI 失败",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Schedule => "Schedule",
            Self::FileWatch => "File Watch",
            Self::GitCommit => "Git Commit",
            Self::GitHubIssues => "GitHub Issue",
            Self::GitHubPrComments => "PR Comment",
            Self::GitHubCiFailed => "CI Failed",
        }
    }
}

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
            AutomationScheduleKind::Interval => Self::validate_localized(name, prompt, minutes, chinese),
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
            AutomationScheduleKind::Cron => {
                next_cron_match_after(&self.cron_expr, now_secs)
                    .unwrap_or_else(|| now_secs + u64::from(self.minutes.max(1)) * 60)
            }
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

#[derive(Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ProjectOverrides {
    pub model: Option<String>,
    pub reasoning_effort: Option<pi_agent_core::ReasoningEffort>,
    pub policy_profile: Option<PolicyProfile>,
    pub sandbox_mode: Option<pi_agent_core::SandboxMode>,
    #[serde(default)]
    pub additional_workspaces: Vec<String>,
    #[serde(default)]
    pub pinned_files: Vec<String>,
    #[serde(default)]
    pub codex_source_roots: Vec<String>,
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

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UsageLedgerEntry {
    pub date: String,
    pub project: String,
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
}

impl Default for UsageLedgerEntry {
    fn default() -> Self {
        Self {
            date: String::new(),
            project: String::new(),
            model: String::new(),
            input_tokens: 0,
            output_tokens: 0,
            cost_usd: 0.0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageBucketSummary {
    pub label: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
}

pub fn today_utc_date() -> String {
    let days = (now() / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn record_usage_entry(
    ledger: &mut Vec<UsageLedgerEntry>,
    project: &str,
    model: &str,
    input_tokens: u64,
    output_tokens: u64,
    cost_usd: f64,
) {
    if input_tokens == 0 && output_tokens == 0 {
        return;
    }
    let date = today_utc_date();
    if let Some(existing) = ledger
        .iter_mut()
        .find(|e| e.date == date && e.project == project && e.model == model)
    {
        existing.input_tokens = existing.input_tokens.saturating_add(input_tokens);
        existing.output_tokens = existing.output_tokens.saturating_add(output_tokens);
        existing.cost_usd += cost_usd;
        return;
    }
    ledger.push(UsageLedgerEntry {
        date,
        project: project.to_string(),
        model: model.to_string(),
        input_tokens,
        output_tokens,
        cost_usd,
    });
    if ledger.len() > 500 {
        let excess = ledger.len() - 500;
        ledger.drain(..excess);
    }
}

fn summarize_usage_by(
    ledger: &[UsageLedgerEntry],
    key_fn: fn(&UsageLedgerEntry) -> &str,
) -> Vec<UsageBucketSummary> {
    let mut map: std::collections::BTreeMap<String, UsageBucketSummary> =
        std::collections::BTreeMap::new();
    for entry in ledger {
        let k = key_fn(entry).to_string();
        let slot = map.entry(k.clone()).or_insert_with(|| UsageBucketSummary {
            label: k,
            ..Default::default()
        });
        slot.input_tokens = slot.input_tokens.saturating_add(entry.input_tokens);
        slot.output_tokens = slot.output_tokens.saturating_add(entry.output_tokens);
        slot.cost_usd += entry.cost_usd;
    }
    let mut rows: Vec<UsageBucketSummary> = map.into_values().collect();
    rows.sort_by(|a, b| {
        b.cost_usd
            .partial_cmp(&a.cost_usd)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.label.cmp(&a.label))
    });
    rows
}

pub fn summarize_usage_by_day(ledger: &[UsageLedgerEntry]) -> Vec<UsageBucketSummary> {
    let mut rows = summarize_usage_by(ledger, |e| e.date.as_str());
    rows.sort_by(|a, b| b.label.cmp(&a.label));
    rows
}

pub fn summarize_usage_by_model(ledger: &[UsageLedgerEntry]) -> Vec<UsageBucketSummary> {
    summarize_usage_by(ledger, |e| e.model.as_str())
}

pub fn summarize_usage_by_project(ledger: &[UsageLedgerEntry]) -> Vec<UsageBucketSummary> {
    summarize_usage_by(ledger, |e| e.project.as_str())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub archived: bool,
    pub pinned: bool,
    pub message_count: usize,
    pub has_worktree: bool,
    #[serde(default)]
    pub has_changes: bool,
    #[serde(default)]
    pub has_errors: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_thread_id: Option<String>,
}

impl SessionSummary {
    pub fn from_session(s: &Session) -> Self {
        let has_changes = s.messages.iter().any(|m| {
            m.tool_calls
                .iter()
                .flatten()
                .any(|c| matches!(c.name.as_str(), "write_file" | "edit_file"))
        });
        let has_errors = s
            .messages
            .iter()
            .any(|m| m.tool_result.as_ref().is_some_and(|r| r.is_error));
        Self {
            id: s.id.clone(),
            title: s.title.clone(),
            created_at: s.created_at,
            updated_at: s.updated_at,
            archived: s.archived,
            pinned: s.pinned,
            message_count: s.messages.len(),
            has_worktree: s.worktree_branch.is_some(),
            has_changes,
            has_errors,
            worktree_branch: s.worktree_branch.clone(),
            git_branch: s.git_branch.clone(),
            model: s.model.clone(),
            cwd: s.cwd.clone(),
            codex_thread_id: s.codex_thread_id.clone(),
        }
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedDesktopMeta {
    pub preferences: Preferences,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub session_summaries: HashMap<String, SessionSummary>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub session_files: HashMap<String, String>,
    pub task_states: HashMap<String, crate::task_state::TaskState>,
    pub active_id: String,
    pub drafts: HashMap<String, String>,
    #[serde(default)]
    pub draft_skills: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub draft_files: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub draft_images: HashMap<String, Vec<pi_agent_core::ImageAttachment>>,
    #[serde(default)]
    pub plan_mode_sessions: HashSet<String>,
    pub expanded_tools: HashSet<String>,
    pub automations: Vec<Automation>,
    #[serde(default)]
    pub automation_inbox: Vec<AutomationInboxItem>,
    #[serde(default)]
    pub automation_runs: Vec<AutomationRunRecord>,
    #[serde(default)]
    pub project_overrides: ProjectOverrides,
    #[serde(default)]
    pub approval_rules: Vec<pi_agent_core::ApprovalRule>,
    #[serde(default)]
    pub project_approval_rules: Vec<pi_agent_core::ApprovalRule>,
    #[serde(default)]
    pub lifecycle_hooks: Vec<pi_agent_core::HookConfig>,
    #[serde(default)]
    pub disabled_skills: HashSet<String>,
    #[serde(default)]
    pub usage_ledger: Vec<UsageLedgerEntry>,
    pub agentconfig_configurations: Vec<crate::agentconfig_sources::Configuration>,
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedDesktop {
    pub preferences: Preferences,
    pub sessions: HashMap<String, Session>,
    pub task_states: HashMap<String, crate::task_state::TaskState>,
    pub active_id: String,
    pub drafts: HashMap<String, String>,
    #[serde(default)]
    pub draft_skills: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub draft_files: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub draft_images: HashMap<String, Vec<pi_agent_core::ImageAttachment>>,
    #[serde(default)]
    pub plan_mode_sessions: HashSet<String>,
    pub expanded_tools: HashSet<String>,
    pub automations: Vec<Automation>,
    #[serde(default)]
    pub automation_inbox: Vec<AutomationInboxItem>,
    #[serde(default)]
    pub automation_runs: Vec<AutomationRunRecord>,
    #[serde(default)]
    pub project_overrides: ProjectOverrides,
    #[serde(default)]
    pub approval_rules: Vec<pi_agent_core::ApprovalRule>,
    #[serde(default)]
    pub project_approval_rules: Vec<pi_agent_core::ApprovalRule>,
    #[serde(default)]
    pub lifecycle_hooks: Vec<pi_agent_core::HookConfig>,
    #[serde(default)]
    pub disabled_skills: HashSet<String>,
    #[serde(default)]
    pub usage_ledger: Vec<UsageLedgerEntry>,
    pub agentconfig_configurations: Vec<crate::agentconfig_sources::Configuration>,
}
impl SavedDesktop {
    pub fn skip_missed_automations(&mut self, now: u64) {
        for job in &mut self.automations {
            if job.enabled && job.next_run <= now {
                job.next_run = job.next_run_after(now);
            }
        }
    }
}
pub struct Store {
    path: PathBuf,
    observed_revision: Mutex<Option<u64>>,
}

#[derive(Deserialize)]
struct StateRevision {
    #[serde(default)]
    store_revision: u64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LoadedDesktopDoc {
    store_revision: u64,
    preferences: Preferences,
    sessions: HashMap<String, Session>,
    session_summaries: HashMap<String, SessionSummary>,
    session_files: HashMap<String, String>,
    task_states: HashMap<String, crate::task_state::TaskState>,
    active_id: String,
    drafts: HashMap<String, String>,
    draft_skills: HashMap<String, Vec<String>>,
    draft_files: HashMap<String, Vec<String>>,
    draft_images: HashMap<String, Vec<pi_agent_core::ImageAttachment>>,
    plan_mode_sessions: HashSet<String>,
    expanded_tools: HashSet<String>,
    automations: Vec<Automation>,
    automation_inbox: Vec<AutomationInboxItem>,
    automation_runs: Vec<AutomationRunRecord>,
    project_overrides: ProjectOverrides,
    approval_rules: Vec<pi_agent_core::ApprovalRule>,
    project_approval_rules: Vec<pi_agent_core::ApprovalRule>,
    lifecycle_hooks: Vec<pi_agent_core::HookConfig>,
    disabled_skills: HashSet<String>,
    usage_ledger: Vec<UsageLedgerEntry>,
    agentconfig_configurations: Vec<crate::agentconfig_sources::Configuration>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SummariesDoc {
    session_summaries: HashMap<String, SessionSummary>,
    sessions: HashMap<String, Session>,
}

#[derive(Serialize)]
struct VersionedSplitState<'a> {
    store_revision: u64,
    #[serde(flatten)]
    meta: &'a SavedDesktopMeta,
}

struct StateLock(fs::File);

impl Drop for StateLock {
    fn drop(&mut self) {
        // A spawning child can briefly inherit the descriptor; close alone can delay release.
        let _ = self.0.unlock();
    }
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn new_id() -> String {
    format!(
        "task-{:x}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}
#[derive(Serialize)]
struct CompactMessageRef<'a> {
    id: &'a str,
    role: pi_agent_core::Role,
    content: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: &'a Option<Vec<pi_agent_core::ToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_result: &'a Option<pi_agent_core::ToolResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    skills: &'a Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    files: &'a Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    images: &'a Option<Vec<pi_agent_core::ImageAttachment>>,
    timestamp: i64,
}

#[derive(Serialize)]
struct CompactSessionRef<'a> {
    id: &'a str,
    title: &'a str,
    created_at: i64,
    updated_at: i64,
    messages: Vec<CompactMessageRef<'a>>,
    engine: EngineKind,
    source: pi_agent_core::SessionSource,
    codex_thread_id: &'a Option<String>,
    parent_session_id: &'a Option<String>,
    schema_version: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    raw_events: &'a Vec<serde_json::Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    branch_points: &'a Vec<pi_agent_core::session::MessageBranchPoint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    worktree_path: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    worktree_branch: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    base_branch: &'a Option<String>,
    pinned: bool,
    archived: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    remote_sandbox_id: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remote_sandbox_endpoint: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cwd: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    git_branch: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model_provider: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    codex_project_id: &'a Option<String>,
}

#[derive(Serialize)]
struct SessionJournalEntryRef<'a> {
    seq_index: usize,
    updated_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
    message: CompactMessageRef<'a>,
}

#[derive(Deserialize)]
struct SessionJournalEntry {
    seq_index: usize,
    updated_at: i64,
    #[serde(default)]
    title: Option<String>,
    message: pi_agent_core::Message,
}

#[derive(Clone, Debug)]
pub enum SessionSaveOp {
    Full(Session),
    TailDelta {
        title: String,
        updated_at: i64,
        tail_messages: Vec<(usize, pi_agent_core::Message)>,
    },
}

fn replay_session_journal(journal_path: &Path, session: &mut Session) -> anyhow::Result<()> {
    let raw = match fs::read_to_string(journal_path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    let lines: Vec<&str> = raw.lines().collect();
    for (line_idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match serde_json::from_str::<SessionJournalEntry>(trimmed) {
            Ok(entry) => {
                session.updated_at = session.updated_at.max(entry.updated_at);
                if let Some(title) = entry.title {
                    session.title = title;
                }
                if entry.seq_index < session.messages.len() {
                    session.messages[entry.seq_index] = entry.message;
                } else {
                    session.messages.push(entry.message);
                }
            }
            Err(err) => {
                if line_idx + 1 == lines.len() {
                    tracing::warn!(
                        "Ignoring partial trailing journal line in {}: {err}",
                        journal_path.display()
                    );
                    break;
                } else {
                    tracing::warn!(
                        "Skipping malformed journal line {} in {}: {err}",
                        line_idx + 1,
                        journal_path.display()
                    );
                }
            }
        }
    }
    restore_tool_result_contents(session);
    Ok(())
}

fn compact_message_ref(m: &pi_agent_core::Message) -> CompactMessageRef<'_> {
    let dedup_content = m.role == pi_agent_core::Role::Tool
        && m.tool_result
            .as_ref()
            .is_some_and(|r| r.output == m.content);
    CompactMessageRef {
        id: &m.id,
        role: m.role.clone(),
        content: if dedup_content { "" } else { &m.content },
        reasoning: &m.reasoning,
        tool_calls: &m.tool_calls,
        tool_result: &m.tool_result,
        skills: &m.skills,
        files: &m.files,
        images: &m.images,
        timestamp: m.timestamp,
    }
}

pub fn serialize_session_compact(session: &Session) -> anyhow::Result<Vec<u8>> {
    let messages = session.messages.iter().map(compact_message_ref).collect();
    let compact = CompactSessionRef {
        id: &session.id,
        title: &session.title,
        created_at: session.created_at,
        updated_at: session.updated_at,
        messages,
        engine: session.engine,
        source: session.source,
        codex_thread_id: &session.codex_thread_id,
        parent_session_id: &session.parent_session_id,
        schema_version: session.schema_version,
        raw_events: &session.raw_events,
        branch_points: &session.branch_points,
        worktree_path: &session.worktree_path,
        worktree_branch: &session.worktree_branch,
        base_branch: &session.base_branch,
        pinned: session.pinned,
        archived: session.archived,
        remote_sandbox_id: &session.remote_sandbox_id,
        remote_sandbox_endpoint: &session.remote_sandbox_endpoint,
        cwd: &session.cwd,
        git_branch: &session.git_branch,
        model: &session.model,
        model_provider: &session.model_provider,
        codex_project_id: &session.codex_project_id,
    };
    Ok(serde_json::to_vec(&compact)?)
}

fn restore_tool_result_contents(session: &mut Session) {
    for msg in &mut session.messages {
        if msg.role == pi_agent_core::Role::Tool && msg.content.is_empty() {
            if let Some(tr) = &msg.tool_result {
                if !tr.output.is_empty() {
                    msg.content = tr.output.clone();
                }
            }
        }
    }
}

pub fn deserialize_session_compact(bytes: &[u8]) -> anyhow::Result<Session> {
    let mut session: Session = serde_json::from_slice(bytes)?;
    restore_tool_result_contents(&mut session);
    Ok(session)
}

pub type LoadedMetadataAndActive = (
    SavedDesktopMeta,
    Option<Session>,
    HashMap<String, Session>,
    HashSet<String>,
);

impl Store {
    #[cfg(test)]
    pub(crate) fn for_path(path: PathBuf) -> Self {
        Self {
            path,
            observed_revision: Mutex::new(None),
        }
    }

    pub fn for_workspace(workspace: &Path) -> Self {
        let root = state_root();
        // Fixed FNV-1a isolates workspaces without storing chat history inside Git repositories.
        let hash = workspace
            .to_string_lossy()
            .bytes()
            .fold(0xcbf29ce484222325u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            });
        Self {
            path: root.join(format!("{hash:016x}/desktop.json")),
            observed_revision: Mutex::new(None),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn state_dir(&self) -> PathBuf {
        self.path.parent().expect("state parent").to_path_buf()
    }

    pub fn session_filename(session_id: &str) -> String {
        let hash = session_id
            .bytes()
            .fold(0xcbf29ce484222325u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            });
        format!("{hash:016x}.json")
    }

    pub fn session_journal_filename(session_id: &str) -> String {
        let hash = session_id
            .bytes()
            .fold(0xcbf29ce484222325u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            });
        format!("{hash:016x}.jsonl")
    }

    fn load_external_session_by_name(
        sessions_dir: &Path,
        session_id: &str,
        filename: &str,
    ) -> anyhow::Result<Option<Session>> {
        let session_path = sessions_dir.join(filename);
        let mut session = match fs::read(&session_path) {
            Ok(bytes) => deserialize_session_compact(&bytes).with_context(|| {
                format!("Failed to parse session file {}", session_path.display())
            })?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        let journal_path = sessions_dir.join(Self::session_journal_filename(session_id));
        replay_session_journal(&journal_path, &mut session)?;
        Ok(Some(session))
    }

    fn sessions_dir(&self) -> PathBuf {
        self.path.parent().expect("state parent").join("sessions")
    }

    pub fn load(&self) -> anyhow::Result<SavedDesktop> {
        self.load_with_externalized().map(|(saved, _)| saved)
    }

    pub fn load_with_externalized(&self) -> anyhow::Result<(SavedDesktop, HashSet<String>)> {
        match fs::read(&self.path) {
            Ok(bytes) => {
                let doc: LoadedDesktopDoc = serde_json::from_slice(&bytes)?;
                *self.observed_revision.lock().unwrap() = Some(doc.store_revision);
                let mut sessions = doc.sessions;
                let mut externalized = HashSet::new();
                let sessions_dir = self.sessions_dir();
                for (id, filename) in &doc.session_files {
                    if sessions.contains_key(id) {
                        continue;
                    }
                    let is_safe_name = Path::new(filename)
                        .file_name()
                        .is_some_and(|name| name == OsStr::new(filename.as_str()));
                    if !is_safe_name {
                        tracing::warn!("Ignoring invalid session filename {filename}");
                        continue;
                    }
                    match Self::load_external_session_by_name(&sessions_dir, id, filename) {
                        Ok(Some(session)) => {
                            sessions.insert(id.clone(), session);
                            externalized.insert(id.clone());
                        }
                        Ok(None) => {
                            tracing::warn!(
                                "Missing externalized session file {}",
                                sessions_dir.join(filename).display()
                            );
                        }
                        Err(err) => return Err(err),
                    }
                }
                let saved = SavedDesktop {
                    preferences: doc.preferences,
                    sessions,
                    task_states: doc.task_states,
                    active_id: doc.active_id,
                    drafts: doc.drafts,
                    draft_skills: doc.draft_skills,
                    draft_files: doc.draft_files,
                    draft_images: doc.draft_images,
                    plan_mode_sessions: doc.plan_mode_sessions,
                    expanded_tools: doc.expanded_tools,
                    automations: doc.automations,
                    automation_inbox: doc.automation_inbox,
                    automation_runs: doc.automation_runs,
                    project_overrides: doc.project_overrides,
                    approval_rules: doc.approval_rules,
                    project_approval_rules: doc.project_approval_rules,
                    lifecycle_hooks: doc.lifecycle_hooks,
                    disabled_skills: doc.disabled_skills,
                    usage_ledger: doc.usage_ledger,
                    agentconfig_configurations: doc.agentconfig_configurations,
                };
                Ok((saved, externalized))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                *self.observed_revision.lock().unwrap() = None;
                Ok((SavedDesktop::default(), HashSet::new()))
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn load_session(&self, session_id: &str) -> anyhow::Result<Option<Session>> {
        Self::load_external_session_by_name(
            &self.sessions_dir(),
            session_id,
            &Self::session_filename(session_id),
        )
    }

    pub fn load_metadata_and_active(
        &self,
    ) -> anyhow::Result<LoadedMetadataAndActive> {
        match fs::read(&self.path) {
            Ok(bytes) => {
                let mut doc: LoadedDesktopDoc = serde_json::from_slice(&bytes)?;
                *self.observed_revision.lock().unwrap() = Some(doc.store_revision);

                if !doc.sessions.is_empty() {
                    for session in doc.sessions.values_mut() {
                        restore_tool_result_contents(session);
                    }
                    let mut summaries = doc.session_summaries;
                    let mut files = doc.session_files;
                    for (id, session) in &doc.sessions {
                        summaries
                            .entry(id.clone())
                            .or_insert_with(|| SessionSummary::from_session(session));
                        files
                            .entry(id.clone())
                            .or_insert_with(|| Self::session_filename(id));
                    }
                    let meta = SavedDesktopMeta {
                        preferences: doc.preferences,
                        session_summaries: summaries,
                        session_files: files,
                        task_states: doc.task_states,
                        active_id: doc.active_id,
                        drafts: doc.drafts,
                        draft_skills: doc.draft_skills,
                        draft_files: doc.draft_files,
                        draft_images: doc.draft_images,
                        plan_mode_sessions: doc.plan_mode_sessions,
                        expanded_tools: doc.expanded_tools,
                        automations: doc.automations,
                        automation_inbox: doc.automation_inbox,
                        automation_runs: doc.automation_runs,
                        project_overrides: doc.project_overrides,
                        approval_rules: doc.approval_rules,
                        project_approval_rules: doc.project_approval_rules,
                        lifecycle_hooks: doc.lifecycle_hooks,
                        disabled_skills: doc.disabled_skills,
                        usage_ledger: doc.usage_ledger,
                        agentconfig_configurations: doc.agentconfig_configurations,
                    };
                    return Ok((meta, None, doc.sessions, HashSet::new()));
                }

                let target_active_id = if !doc.active_id.is_empty()
                    && doc.session_files.contains_key(&doc.active_id)
                {
                    Some(doc.active_id.clone())
                } else {
                    doc.session_summaries
                        .values()
                        .filter(|s| doc.session_files.contains_key(&s.id))
                        .max_by_key(|s| s.updated_at)
                        .map(|s| s.id.clone())
                };
                let active_session = match target_active_id {
                    Some(id) => {
                        let filename = &doc.session_files[&id];
                        let is_safe_name = Path::new(filename)
                            .file_name()
                            .is_some_and(|name| name == OsStr::new(filename.as_str()));
                        if is_safe_name {
                            match Self::load_external_session_by_name(
                                &self.sessions_dir(),
                                &id,
                                filename,
                            )? {
                                Some(sess) => Some(sess),
                                None => {
                                    tracing::warn!(
                                        "Missing active session file {}",
                                        self.sessions_dir().join(filename).display()
                                    );
                                    None
                                }
                            }
                        } else {
                            None
                        }
                    }
                    None => None,
                };
                let externalized: HashSet<String> = doc.session_files.keys().cloned().collect();
                let meta = SavedDesktopMeta {
                    preferences: doc.preferences,
                    session_summaries: doc.session_summaries,
                    session_files: doc.session_files,
                    task_states: doc.task_states,
                    active_id: doc.active_id,
                    drafts: doc.drafts,
                    draft_skills: doc.draft_skills,
                    draft_files: doc.draft_files,
                    draft_images: doc.draft_images,
                    plan_mode_sessions: doc.plan_mode_sessions,
                    expanded_tools: doc.expanded_tools,
                    automations: doc.automations,
                    automation_inbox: doc.automation_inbox,
                    automation_runs: doc.automation_runs,
                    project_overrides: doc.project_overrides,
                    approval_rules: doc.approval_rules,
                    project_approval_rules: doc.project_approval_rules,
                    lifecycle_hooks: doc.lifecycle_hooks,
                    disabled_skills: doc.disabled_skills,
                    usage_ledger: doc.usage_ledger,
                    agentconfig_configurations: doc.agentconfig_configurations,
                };
                Ok((meta, active_session, HashMap::new(), externalized))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                *self.observed_revision.lock().unwrap() = None;
                Ok((
                    SavedDesktopMeta::default(),
                    None,
                    HashMap::new(),
                    HashSet::new(),
                ))
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn load_session_summaries(&self) -> anyhow::Result<Vec<SessionSummary>> {
        match fs::read(&self.path) {
            Ok(bytes) => {
                let doc: SummariesDoc = serde_json::from_slice(&bytes)?;
                if !doc.session_summaries.is_empty() {
                    Ok(doc.session_summaries.into_values().collect())
                } else {
                    Ok(doc.sessions.values().map(SessionSummary::from_session).collect())
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, state: &SavedDesktop) -> anyhow::Result<()> {
        let mut session_summaries = HashMap::with_capacity(state.sessions.len());
        let mut session_files = HashMap::with_capacity(state.sessions.len());
        let mut expected_files = HashSet::with_capacity(state.sessions.len());
        for (id, session) in &state.sessions {
            let filename = Self::session_filename(id);
            expected_files.insert(filename.clone());
            session_files.insert(id.clone(), filename);
            session_summaries.insert(id.clone(), SessionSummary::from_session(session));
        }
        let meta = SavedDesktopMeta {
            preferences: state.preferences.clone(),
            session_summaries,
            session_files,
            task_states: state.task_states.clone(),
            active_id: state.active_id.clone(),
            drafts: state.drafts.clone(),
            draft_skills: state.draft_skills.clone(),
            draft_files: state.draft_files.clone(),
            draft_images: state.draft_images.clone(),
            plan_mode_sessions: state.plan_mode_sessions.clone(),
            expanded_tools: state.expanded_tools.clone(),
            automations: state.automations.clone(),
            automation_inbox: state.automation_inbox.clone(),
            automation_runs: state.automation_runs.clone(),
            project_overrides: state.project_overrides.clone(),
            approval_rules: state.approval_rules.clone(),
            project_approval_rules: state.project_approval_rules.clone(),
            lifecycle_hooks: state.lifecycle_hooks.clone(),
            disabled_skills: state.disabled_skills.clone(),
            usage_ledger: state.usage_ledger.clone(),
            agentconfig_configurations: state.agentconfig_configurations.clone(),
        };
        self.save_delta(&meta, &state.sessions, &HashSet::new())?;
        let sessions_dir = self.sessions_dir();
        if let Ok(entries) = fs::read_dir(&sessions_dir) {
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str() {
                    if name.ends_with(".json") && !expected_files.contains(name) {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        }
        Ok(())
    }

    pub fn save_delta(
        &self,
        meta: &SavedDesktopMeta,
        dirty_sessions: &HashMap<String, Session>,
        removed_session_ids: &HashSet<String>,
    ) -> anyhow::Result<()> {
        let ops: HashMap<String, SessionSaveOp> = dirty_sessions
            .iter()
            .map(|(id, s)| (id.clone(), SessionSaveOp::Full(s.clone())))
            .collect();
        self.save_delta_ops(meta, &ops, removed_session_ids)
    }

    pub fn save_delta_ops(
        &self,
        meta: &SavedDesktopMeta,
        dirty_ops: &HashMap<String, SessionSaveOp>,
        removed_session_ids: &HashSet<String>,
    ) -> anyhow::Result<()> {
        let parent = self.path.parent().expect("state parent");
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        }
        let _lock = self.lock_state()?;
        let disk_revision = self.disk_revision()?;
        let observed = *self.observed_revision.lock().unwrap();
        if disk_revision != observed {
            anyhow::bail!("本地状态已被其他实例更新，请重新打开 / State changed in another instance; reopen before saving");
        }
        let revision = disk_revision
            .unwrap_or(0)
            .checked_add(1)
            .context("Desktop state revision exhausted")?;

        let sessions_dir = self.sessions_dir();
        if !dirty_ops.is_empty() {
            fs::create_dir_all(&sessions_dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&sessions_dir, fs::Permissions::from_mode(0o700))?;
            }
            for (id, op) in dirty_ops {
                let base_path = sessions_dir.join(Self::session_filename(id));
                let journal_path = sessions_dir.join(Self::session_journal_filename(id));
                match op {
                    SessionSaveOp::Full(session) => {
                        let session_encoded = serialize_session_compact(session)?;
                        write_atomic_file(&sessions_dir, &base_path, &session_encoded, true)?;
                        match fs::remove_file(&journal_path) {
                            Ok(()) => {}
                            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                            Err(err) => {
                                tracing::warn!(
                                    "Failed removing compacted session journal for {id}: {err}"
                                )
                            }
                        }
                    }
                    SessionSaveOp::TailDelta {
                        title,
                        updated_at,
                        tail_messages,
                    } => {
                        if !base_path.exists() {
                            tracing::warn!(
                                "Skipping tail delta for {id} because base file {} does not exist",
                                base_path.display()
                            );
                            continue;
                        }
                        if !tail_messages.is_empty() {
                            let mut buf = Vec::new();
                            for (seq_index, msg) in tail_messages {
                                let entry = SessionJournalEntryRef {
                                    seq_index: *seq_index,
                                    updated_at: *updated_at,
                                    title: Some(title.as_str()),
                                    message: compact_message_ref(msg),
                                };
                                serde_json::to_writer(&mut buf, &entry)?;
                                buf.push(b'\n');
                            }
                            let mut options = OpenOptions::new();
                            options.create(true).append(true);
                            #[cfg(unix)]
                            {
                                use std::os::unix::fs::OpenOptionsExt;
                                options.mode(0o600);
                            }
                            let mut file = options.open(&journal_path)?;
                            file.write_all(&buf)?;
                            file.flush()?;
                        }
                    }
                }
            }
        }

        for id in removed_session_ids {
            if dirty_ops.contains_key(id) {
                continue;
            }
            for target in [
                sessions_dir.join(Self::session_filename(id)),
                sessions_dir.join(Self::session_journal_filename(id)),
            ] {
                match fs::remove_file(target) {
                    Ok(()) => {}
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => tracing::warn!("Failed removing old session file for {id}: {err}"),
                }
            }
        }

        let encoded = serde_json::to_vec(&VersionedSplitState {
            store_revision: revision,
            meta,
        })?;
        write_atomic_file(parent, &self.path, &encoded, true)?;
        *self.observed_revision.lock().unwrap() = Some(revision);
        Ok(())
    }

    fn lock_state(&self) -> anyhow::Result<StateLock> {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        // The lock file remains stable while desktop.json is atomically replaced.
        let lock = options.open(self.path.with_extension("lock"))?;
        lock.try_lock()
            .context("另一个实例正在保存 / Another instance is saving")?;
        Ok(StateLock(lock))
    }

    fn disk_revision(&self) -> anyhow::Result<Option<u64>> {
        match fs::read(&self.path) {
            Ok(bytes) => {
                let revision: StateRevision = serde_json::from_slice(&bytes)?;
                Ok(Some(revision.store_revision))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}

fn write_atomic_file(
    dir: &Path,
    target: &Path,
    bytes: &[u8],
    sync: bool,
) -> anyhow::Result<()> {
    let temp = dir.join(format!("{}.tmp", new_id()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    let written = (|| -> anyhow::Result<()> {
        file.write_all(bytes)?;
        if sync {
            file.sync_all()?;
        }
        drop(file);
        fs::rename(&temp, target)?;
        Ok(())
    })();
    if written.is_err() {
        let _ = fs::remove_file(temp);
    }
    written
}

#[allow(clippy::large_enum_variant)]
enum SaveRequest {
    Delta {
        meta: SavedDesktopMeta,
        dirty_ops: HashMap<String, SessionSaveOp>,
        removed_sessions: HashSet<String>,
        reply: Option<mpsc::Sender<Result<(), String>>>,
    },
    #[allow(dead_code)]
    Flush(mpsc::Sender<()>),
}

fn merge_session_save_op(
    slot: &mut HashMap<String, SessionSaveOp>,
    id: String,
    incoming: SessionSaveOp,
) {
    match (slot.get_mut(&id), incoming) {
        (Some(SessionSaveOp::Full(existing)), SessionSaveOp::TailDelta { title, updated_at, tail_messages }) => {
            existing.title = title;
            existing.updated_at = existing.updated_at.max(updated_at);
            for (seq_index, msg) in tail_messages {
                if seq_index < existing.messages.len() {
                    existing.messages[seq_index] = msg;
                } else {
                    existing.messages.push(msg);
                }
            }
        }
        (
            Some(SessionSaveOp::TailDelta {
                title: ex_title,
                updated_at: ex_ts,
                tail_messages: ex_tail,
            }),
            SessionSaveOp::TailDelta {
                title,
                updated_at,
                tail_messages,
            },
        ) => {
            *ex_title = title;
            *ex_ts = (*ex_ts).max(updated_at);
            for (seq_index, msg) in tail_messages {
                if let Some(existing_entry) = ex_tail.iter_mut().find(|(ix, _)| *ix == seq_index) {
                    existing_entry.1 = msg;
                } else {
                    ex_tail.push((seq_index, msg));
                }
            }
        }
        (_, op) => {
            slot.insert(id, op);
        }
    }
}

pub struct SaveWorker {
    tx: Option<mpsc::Sender<SaveRequest>>,
    handle: Option<std::thread::JoinHandle<()>>,
    last_error: Arc<Mutex<Option<String>>>,
}

impl SaveWorker {
    #[allow(dead_code)]
    pub fn spawn(store: Arc<Mutex<Store>>) -> Self {
        Self::spawn_with_fts(store, None)
    }

    pub fn spawn_with_fts(
        store: Arc<Mutex<Store>>,
        fts: Option<Arc<crate::fts_index::FtsIndex>>,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<SaveRequest>();
        let last_error = Arc::new(Mutex::new(None));
        let err_slot = last_error.clone();
        let handle = std::thread::Builder::new()
            .name("desktop-state-saver".to_string())
            .spawn(move || {
                let mut retry_dirty: HashMap<String, SessionSaveOp> = HashMap::new();
                let mut retry_removed: HashSet<String> = HashSet::new();

                while let Ok(first) = rx.recv() {
                    let mut latest_meta: Option<SavedDesktopMeta> = None;
                    let mut merged_dirty = std::mem::take(&mut retry_dirty);
                    let mut merged_removed = std::mem::take(&mut retry_removed);
                    let mut replies = Vec::new();
                    let mut flush_replies = Vec::new();

                    let mut absorb = |req: SaveRequest| match req {
                        SaveRequest::Delta {
                            meta,
                            dirty_ops,
                            removed_sessions,
                            reply,
                        } => {
                            latest_meta = Some(meta);
                            for (id, op) in dirty_ops {
                                merged_removed.remove(&id);
                                merge_session_save_op(&mut merged_dirty, id, op);
                            }
                            for id in removed_sessions {
                                merged_dirty.remove(&id);
                                merged_removed.insert(id);
                            }
                            if let Some(r) = reply {
                                replies.push(r);
                            }
                        }
                        SaveRequest::Flush(r) => {
                            flush_replies.push(r);
                        }
                    };

                    absorb(first);
                    while let Ok(next) = rx.try_recv() {
                        absorb(next);
                    }

                    if let Some(meta) = latest_meta {
                        let outcome = store
                            .lock()
                            .unwrap()
                            .save_delta_ops(&meta, &merged_dirty, &merged_removed)
                            .map_err(|e| e.to_string());
                        match &outcome {
                            Ok(()) => {
                                *err_slot.lock().unwrap() = None;
                                if let Some(ref fts) = fts {
                                    for (id, op) in &merged_dirty {
                                        let res = match op {
                                            SessionSaveOp::Full(session) => {
                                                fts.upsert_session(session)
                                            }
                                            SessionSaveOp::TailDelta {
                                                title,
                                                updated_at,
                                                tail_messages,
                                            } => {
                                                let msgs: Vec<pi_agent_core::Message> =
                                                    tail_messages
                                                        .iter()
                                                        .map(|(_, m)| m.clone())
                                                        .collect();
                                                fts.upsert_session_messages(
                                                    id,
                                                    title,
                                                    *updated_at,
                                                    &msgs,
                                                )
                                            }
                                        };
                                        if let Err(err) = res {
                                            tracing::warn!(
                                                "FTS index upsert failed for {id}: {err}"
                                            );
                                        }
                                    }
                                    for id in &merged_removed {
                                        if let Err(err) = fts.remove_session(id) {
                                            tracing::warn!(
                                                "FTS index remove failed for {id}: {err}"
                                            );
                                        }
                                    }
                                }
                            }
                            Err(msg) => {
                                *err_slot.lock().unwrap() = Some(msg.clone());
                                retry_dirty = merged_dirty;
                                retry_removed = merged_removed;
                            }
                        }
                        for r in replies {
                            let _ = r.send(outcome.clone());
                        }
                    } else {
                        // Flush-only wakeup; preserve any pending retry buffers if we had no new meta.
                        retry_dirty = merged_dirty;
                        retry_removed = merged_removed;
                    }

                    for f in flush_replies {
                        let _ = f.send(());
                    }
                }
            })
            .expect("spawn desktop-state-saver");

        Self {
            tx: Some(tx),
            handle: Some(handle),
            last_error,
        }
    }

    pub fn enqueue_delta_ops(
        &self,
        meta: SavedDesktopMeta,
        dirty_ops: HashMap<String, SessionSaveOp>,
        removed_sessions: HashSet<String>,
    ) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(SaveRequest::Delta {
                meta,
                dirty_ops,
                removed_sessions,
                reply: None,
            });
        }
    }

    pub fn save_delta_ops_sync(
        &self,
        meta: SavedDesktopMeta,
        dirty_ops: HashMap<String, SessionSaveOp>,
        removed_sessions: HashSet<String>,
    ) -> Result<(), String> {
        let Some(tx) = &self.tx else {
            return Err("Save worker is shut down".into());
        };
        let (reply_tx, reply_rx) = mpsc::channel();
        if tx
            .send(SaveRequest::Delta {
                meta,
                dirty_ops,
                removed_sessions,
                reply: Some(reply_tx),
            })
            .is_err()
        {
            return Err("Save worker channel closed".into());
        }
        reply_rx
            .recv()
            .unwrap_or_else(|_| Err("Save worker terminated before replying".into()))
    }

    #[allow(dead_code)]
    pub fn flush(&self) {
        if let Some(tx) = &self.tx {
            let (done_tx, done_rx) = mpsc::channel();
            if tx.send(SaveRequest::Flush(done_tx)).is_ok() {
                let _ = done_rx.recv();
            }
        }
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().unwrap().clone()
    }
}

impl Drop for SaveWorker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
pub fn validate_endpoint(endpoint: &str) -> bool {
    reqwest::Url::parse(endpoint).is_ok_and(|url| {
        matches!(url.scheme(), "https" | "http")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

pub fn state_root() -> PathBuf {
    resolve_state_root(
        std::env::var_os("APP_STATE_DIR")
            .or_else(|| std::env::var_os("CODEX_NATIVE_STATE_DIR"))
            .map(PathBuf::from),
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from),
    )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ProjectRegistryEntry {
    pub path: PathBuf,
    pub name: Option<String>,
    pub codex_project_id: Option<String>,
    pub last_opened_at: u64,
    #[serde(default)]
    pub allow_offline: bool,
}

impl Default for ProjectRegistryEntry {
    fn default() -> Self {
        Self {
            path: PathBuf::new(),
            name: None,
            codex_project_id: None,
            last_opened_at: 0,
            allow_offline: false,
        }
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ProjectRegistry {
    pub entries: Vec<ProjectRegistryEntry>,
}

impl ProjectRegistry {
    /// Inserts or updates a project root while preserving an existing symlink alias key.
    pub fn upsert(
        &mut self,
        path: PathBuf,
        name: Option<String>,
        codex_project_id: Option<String>,
        opened_at: u64,
    ) -> PathBuf {
        self.upsert_with_offline(path, name, codex_project_id, opened_at, false)
    }

    pub fn upsert_with_offline(
        &mut self,
        path: PathBuf,
        name: Option<String>,
        codex_project_id: Option<String>,
        opened_at: u64,
        allow_offline: bool,
    ) -> PathBuf {
        let canonical = path.canonicalize().ok();
        if let Some(existing) = self.entries.iter_mut().find(|entry| {
            entry.path == path
                || (canonical.is_some() && entry.path.canonicalize().ok() == canonical)
        }) {
            if let Some(name) = name.filter(|n| !n.trim().is_empty()) {
                existing.name = Some(name);
            }
            if let Some(project_id) = codex_project_id.filter(|id| !id.trim().is_empty()) {
                existing.codex_project_id = Some(project_id);
            }
            if allow_offline {
                existing.allow_offline = true;
            }
            existing.last_opened_at = existing.last_opened_at.max(opened_at);
            return existing.path.clone();
        }
        let stored = canonical.unwrap_or(path);
        let stored_ret = stored.clone();
        self.entries.push(ProjectRegistryEntry {
            path: stored,
            name: name.filter(|n| !n.trim().is_empty()),
            codex_project_id: codex_project_id.filter(|id| !id.trim().is_empty()),
            last_opened_at: opened_at,
            allow_offline,
        });
        stored_ret
    }

    pub fn display_name(&self, path: &Path) -> Option<&str> {
        let canonical = path.canonicalize().ok();
        self.entries
            .iter()
            .find(|entry| {
                entry.path == path
                    || (canonical.is_some() && entry.path.canonicalize().ok() == canonical)
            })
            .and_then(|entry| entry.name.as_deref())
            .filter(|n| !n.trim().is_empty())
    }

    pub fn is_offline_allowed(&self, path: &Path) -> bool {
        let canonical = path.canonicalize().ok();
        self.entries
            .iter()
            .find(|entry| {
                entry.path == path
                    || (canonical.is_some() && entry.path.canonicalize().ok() == canonical)
            })
            .is_some_and(|entry| entry.allow_offline)
    }

    pub fn roots(&self) -> Vec<PathBuf> {
        let mut indexed: Vec<(usize, &ProjectRegistryEntry)> =
            self.entries.iter().enumerate().collect();
        indexed.sort_by(|(idx_a, a), (idx_b, b)| {
            b.last_opened_at
                .cmp(&a.last_opened_at)
                .then_with(|| idx_a.cmp(idx_b))
        });
        indexed
            .into_iter()
            .map(|(_, entry)| entry.path.clone())
            .collect()
    }
}

pub struct ProjectRegistryStore {
    path: PathBuf,
}

impl ProjectRegistryStore {
    pub fn default_store() -> Self {
        Self::for_root(state_root())
    }

    pub fn for_root(root: PathBuf) -> Self {
        Self {
            path: root.join("projects.json"),
        }
    }

    pub fn load(&self) -> anyhow::Result<ProjectRegistry> {
        match fs::read(&self.path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(ProjectRegistry::default())
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, registry: &ProjectRegistry) -> anyhow::Result<()> {
        let parent = self.path.parent().expect("registry parent");
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        }
        let encoded = serde_json::to_vec_pretty(registry)?;
        let temp = parent.join(format!("projects-{}.tmp", new_id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        let written = (|| -> anyhow::Result<()> {
            file.write_all(&encoded)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, &self.path)?;
            Ok(())
        })();
        if written.is_err() {
            let _ = fs::remove_file(temp);
        }
        written
    }
}

fn resolve_state_root(explicit_root: Option<PathBuf>, home_dir: Option<PathBuf>) -> PathBuf {
    if let Some(root) = explicit_root.filter(|path| !path.as_os_str().is_empty()) {
        return root;
    }
    home_dir
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_default()
        .join(".local/share/codex-native")
}

#[cfg(test)]
mod tests {
    #[test]
    fn agentconfig_credential_isolation_survives_serialization() {
        let preferences = super::Preferences {
            api_base: Some("https://imported.example/v1".into()),
            allow_environment_credentials: false,
            ..Default::default()
        };
        let restored: super::Preferences =
            serde_json::from_str(&serde_json::to_string(&preferences).unwrap()).unwrap();
        assert!(restored
            .startup_api_key(Some("synthetic-env-key".into()))
            .is_empty());
        assert_eq!(
            super::Preferences::default().startup_api_key(Some("synthetic-env-key".into())),
            "synthetic-env-key"
        );
    }

    #[test]
    fn interface_text_tokens_keep_the_reference_pixel_offsets() {
        for size in 12..=20 {
            for base in [9., 10., 11., 12., 13., 14., 16., 18., 24., 30.] {
                assert_eq!(super::ui_text_px(base, size) - f32::from(size), base - 14.);
                assert_eq!(super::ui_text_px(base, 14), base);
            }
        }
    }

    #[test]
    fn interface_text_tokens_clamp_the_preference_not_the_offset() {
        for base in [9., 10., 12., 13., 14., 24., 30.] {
            assert_eq!(super::ui_text_px(base, 0), base - 2.);
            assert_eq!(super::ui_text_px(base, 255), base + 6.);
        }
    }

    #[test]
    fn theme_defaults_to_light_and_preserves_saved_choices() {
        use super::{Preferences, SavedDesktop, ThemePreference};
        assert_eq!(Preferences::default().theme, ThemePreference::Light);
        assert_eq!(Preferences::default().ui_font_size_px, 14);
        assert_eq!(
            Preferences::default().engine,
            pi_agent_core::EngineKind::default()
        );
        assert_eq!(
            Preferences::default().policy_profile,
            pi_agent_core::PolicyProfile::default()
        );
        for json in ["{}", r#"{"preferences":{}}"#] {
            let saved: SavedDesktop = serde_json::from_str(json).unwrap();
            assert_eq!(saved.preferences.theme, ThemePreference::Light);
            assert_eq!(saved.preferences.ui_font_size_px, 14);
        }
        assert_eq!(super::commit_ui_font_size("", 16), 16);
        assert_eq!(super::commit_ui_font_size("11", 14), 12);
        assert_eq!(super::commit_ui_font_size("20.4", 14), 20);
        assert_eq!(super::commit_ui_font_size("99", 14), 20);
        assert_eq!(super::ui_text_px(14., 14), 14.);
        assert_eq!(super::ui_text_px(14., 20), 20.);
        for theme in [
            ThemePreference::Light,
            ThemePreference::Dark,
            ThemePreference::Auto,
        ] {
            let mut saved = SavedDesktop::default();
            saved.preferences.theme = theme;
            let restored: SavedDesktop =
                serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
            assert_eq!(restored.preferences.theme, theme);
        }
    }
    use super::*;
    #[test]
    fn round_trip_history_preferences_drafts() {
        let root = std::env::temp_dir().join(format!("history-roundtrip-{}", new_id()));
        let store = Store::for_path(root.join("desktop.json"));
        let mut state = SavedDesktop::default();
        let mut session = Session::new("a", "中文会话");
        session
            .messages
            .push(pi_agent_core::Message::user("draft survives"));
        state.sessions.insert("a".into(), session);
        state.active_id = "a".into();
        state.drafts.insert("a".into(), "未发送".into());
        state
            .draft_skills
            .insert("a".into(), vec!["office-table-analytics".into()]);
        state
            .draft_files
            .insert("a".into(), vec!["src/main.rs".into()]);
        state.draft_images.insert(
            "a".into(),
            vec![pi_agent_core::ImageAttachment {
                mime_type: "image/jpeg".into(),
                data_base64: "AAAA".into(),
                width: Some(100),
                height: Some(100),
            }],
        );
        state.plan_mode_sessions.insert("a".into());
        state.preferences.reasoning_effort = pi_agent_core::ReasoningEffort::High;
        state.preferences.desktop_notifications_enabled = false;
        store.save(&state).unwrap();
        store.save(&state).unwrap();
        let restored = store.load().unwrap();
        assert_eq!(restored.sessions["a"].messages[0].content, "draft survives");
        assert_eq!(restored.drafts["a"], "未发送");
        assert_eq!(
            restored.draft_skills.get("a").map(Vec::as_slice),
            Some(&["office-table-analytics".to_string()][..])
        );
        assert_eq!(
            restored.draft_files.get("a").map(Vec::as_slice),
            Some(&["src/main.rs".to_string()][..])
        );
        assert_eq!(
            restored.draft_images.get("a").map(Vec::len),
            Some(1)
        );
        assert!(restored.plan_mode_sessions.contains("a"));
        assert_eq!(
            restored.preferences.reasoning_effort,
            pi_agent_core::ReasoningEffort::High
        );
        assert!(!restored.preferences.desktop_notifications_enabled);
        let legacy_json = r#"{"sessions":{},"active_id":"a","drafts":{}}"#;
        let legacy: SavedDesktop = serde_json::from_str(legacy_json).unwrap();
        assert!(legacy.draft_skills.is_empty());
        assert!(legacy.draft_files.is_empty());
        assert!(legacy.draft_images.is_empty());
        assert!(legacy.plan_mode_sessions.is_empty());
        assert!(legacy.preferences.desktop_notifications_enabled);
        assert_eq!(
            legacy.preferences.reasoning_effort,
            pi_agent_core::ReasoningEffort::Default
        );
        assert!(!fs::read_to_string(&store.path).unwrap().contains("api_key"));
        fs::write(&store.path, "broken").unwrap();
        assert!(store.load().is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn agentconfig_sources_survive_restart_without_decrypted_credentials() {
        let model = pi_agent_core::ModelConfig {
            provider: "example".into(),
            model: "test-model".into(),
            api_base: Some("https://example.com/v1".into()),
            api_key: Some("synthetic-test-key".into()),
            ..Default::default()
        };
        let (bundle, _) = pi_agent_core::agent_config::export_bundle(
            &model,
            &[],
            pi_agent_core::agent_config::ExportOptions {
                trust: pi_agent_core::agent_config::TrustMode::Self_,
                password: Some("synthetic-test-password".into()),
                include_credentials: true,
                label: None,
            },
        )
        .unwrap();
        let root = std::env::temp_dir().join(format!("agentconfig-roundtrip-{}", new_id()));
        let store = Store::for_path(root.join("desktop.json"));
        let mut state = SavedDesktop::default();
        state
            .agentconfig_configurations
            .push(crate::agentconfig_sources::Configuration {
                id: "source".into(),
                source_url: Some("https://example.com/team.acfg".into()),
                bundle: bundle.clone(),
                imported_at: 1,
                checked_at: Some(2),
            });
        store.save(&state).unwrap();
        let disk = fs::read_to_string(&store.path).unwrap();
        assert!(!disk.contains("synthetic-test-key"));
        assert!(!disk.contains("synthetic-test-password"));
        let restored = store.load().unwrap();
        assert_eq!(restored.agentconfig_configurations[0].bundle, bundle);
        assert_eq!(restored.agentconfig_configurations[0].checked_at, Some(2));
        assert!(SavedDesktop::default()
            .agentconfig_configurations
            .is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn agentconfig_state_rejects_stale_instances_and_concurrent_writers() {
        let root = std::env::temp_dir().join(format!("agentconfig-conflict-{}", new_id()));
        let first = Store::for_path(root.join("desktop.json"));
        let second = Store::for_path(first.path.clone());
        let mut first_state = first.load().unwrap();
        let mut second_state = second.load().unwrap();
        first_state.preferences.model = "first".into();
        first.save(&first_state).unwrap();
        second_state.preferences.model = "stale".into();
        assert!(second.save(&second_state).is_err());
        assert_eq!(first.load().unwrap().preferences.model, "first");
        second_state = second.load().unwrap();
        second_state.preferences.model = "second".into();
        let lock = first.lock_state().unwrap();
        assert!(second.save(&second_state).is_err());
        drop(lock);
        second.save(&second_state).unwrap();
        assert!(first.save(&first_state).is_err());
        assert_eq!(second.load().unwrap().preferences.model, "second");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn agentconfig_state_upgrades_legacy_revision_without_overwriting_unreadable_data() {
        let root = std::env::temp_dir().join(format!("agentconfig-legacy-{}", new_id()));
        fs::create_dir_all(&root).unwrap();
        let store = Store::for_path(root.join("desktop.json"));
        fs::write(&store.path, r#"{"preferences":{"model":"legacy"}}"#).unwrap();
        let saved = store.load().unwrap();
        assert_eq!(saved.preferences.model, "legacy");
        store.save(&saved).unwrap();
        let revision: StateRevision =
            serde_json::from_slice(&fs::read(&store.path).unwrap()).unwrap();
        assert_eq!(revision.store_revision, 1);
        fs::write(&store.path, "broken").unwrap();
        assert!(store.save(&saved).is_err());
        assert_eq!(fs::read_to_string(&store.path).unwrap(), "broken");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn agentconfig_repeated_saves_release_locks_while_children_spawn() {
        let root = std::env::temp_dir().join(format!("save-stress-{}", new_id()));
        let store = Store::for_path(root.join("desktop.json"));
        let saved = store.load().unwrap();
        let children = std::thread::spawn(|| {
            for _ in 0..25 {
                assert!(std::process::Command::new(std::env::current_exe().unwrap())
                    .arg("--list")
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .unwrap()
                    .success());
            }
        });
        for _ in 0..100 {
            store.save(&saved).unwrap();
        }
        children.join().unwrap();
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn endpoints_reject_credentials_and_non_http() {
        for value in [
            "file:///tmp",
            "https://user:secret@example.com",
            "https://a?key=x",
            "broken",
        ] {
            assert!(!validate_endpoint(value));
        }
        assert!(validate_endpoint("http://localhost:11434/v1"));
    }
    #[test]
    fn reopening_skips_missed_runs_and_preserves_future_runs() {
        let mut state = SavedDesktop::default();
        for (id, next_run) in [("past", 50), ("future", 500)] {
            state.automations.push(Automation {
                id: id.into(),
                name: id.into(),
                prompt: "test".into(),
                minutes: 1,
                enabled: true,
                next_run,
                ..Automation::default()
            });
        }
        state.skip_missed_automations(100);
        assert_eq!(state.automations[0].next_run, 160);
        assert_eq!(state.automations[1].next_run, 500);
    }

    #[test]
    fn automation_validation() {
        assert!(Automation::validate("", "hello", "60").is_err());
        assert!(Automation::validate("Test", "hello", "0").is_err());
        assert_eq!(Automation::validate("Test", "hello", "60").unwrap(), 60);
    }

    #[test]
    fn state_root_uses_codex_native_and_explicit_override() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_path_buf();
        let explicit = home.join("custom-state");

        assert_eq!(
            resolve_state_root(None, Some(home.clone())),
            home.join(".local/share/codex-native")
        );
        assert_eq!(
            resolve_state_root(Some(explicit.clone()), Some(home)),
            explicit
        );
    }

    #[test]
    fn project_registry_round_trip_deduplicates_aliases_and_sorts_by_recency() {
        let temp = tempfile::tempdir().unwrap();
        let state_dir = temp.path().join("state");
        let proj_a = temp.path().join("alpha");
        let proj_b = temp.path().join("beta");
        fs::create_dir_all(&proj_a).unwrap();
        fs::create_dir_all(&proj_b).unwrap();

        let store = ProjectRegistryStore::for_root(state_dir);
        let mut reg = store.load().unwrap();
        assert!(reg.entries.is_empty());

        let stored_a = reg.upsert(proj_a.clone(), Some("Alpha".into()), Some("p-a".into()), 10);
        let stored_b = reg.upsert(proj_b.clone(), None, None, 20);
        assert_eq!(reg.roots(), vec![stored_b.clone(), stored_a.clone()]);

        #[cfg(unix)]
        {
            let alias_a = temp.path().join("alpha-link");
            std::os::unix::fs::symlink(&proj_a, &alias_a).unwrap();
            let resolved = reg.upsert(alias_a, Some("Alpha Renamed".into()), None, 30);
            assert_eq!(resolved, stored_a);
            assert_eq!(reg.entries.len(), 2);
            assert_eq!(reg.roots(), vec![stored_a.clone(), stored_b.clone()]);
        }

        store.save(&reg).unwrap();
        let reloaded = store.load().unwrap();
        assert_eq!(reloaded, reg);
    }

    #[test]
    fn codex_import_prompt_dismissed_defaults_false_and_roundtrips() {
        let legacy: super::Preferences = serde_json::from_str("{}").unwrap();
        assert!(!legacy.codex_import_prompt_dismissed);

        let updated = super::Preferences {
            codex_import_prompt_dismissed: true,
            ..Default::default()
        };
        let encoded = serde_json::to_string(&updated).unwrap();
        let decoded: super::Preferences = serde_json::from_str(&encoded).unwrap();
        assert!(decoded.codex_import_prompt_dismissed);
    }

    #[test]
    fn desktop_control_and_mcp_servers_default_safely_and_roundtrip() {
        let legacy: super::Preferences = serde_json::from_str("{}").unwrap();
        assert!(!legacy.desktop_control_enabled);
        assert!(legacy.mcp_servers.is_empty());

        let updated = super::Preferences {
            desktop_control_enabled: true,
            mcp_servers: pi_agent_core::mcp::builtin_presets(),
            ..Default::default()
        };
        let encoded = serde_json::to_string(&updated).unwrap();
        let decoded: super::Preferences = serde_json::from_str(&encoded).unwrap();
        assert!(decoded.desktop_control_enabled);
        assert_eq!(decoded.mcp_servers.len(), 4);
    }

    #[test]
    fn schedule_cron_and_project_overrides_roundtrip() {
        let now_secs = 1_700_000_000u64;
        let next = super::next_cron_match_after("*/15 * * * *", now_secs).unwrap();
        assert!(next > now_secs);
        assert_eq!((next / 60) % 15, 0);

        let mut saved = super::SavedDesktop::default();
        saved.preferences.sandbox_mode = pi_agent_core::SandboxMode::ReadOnly;
        saved.preferences.sandbox_allow_network = false;
        saved.preferences.web_search_enabled = true;
        saved.preferences.auto_compact_enabled = false;
        saved.project_overrides.model = Some("gpt-5.4".into());
        saved.project_overrides.sandbox_mode = Some(pi_agent_core::SandboxMode::FullAccess);
        saved.automation_inbox.push(super::AutomationInboxItem {
            id: "i1".into(),
            automation_id: "a1".into(),
            automation_name: "Nightly".into(),
            session_id: "s1".into(),
            created_at: 100,
            status: "completed".into(),
            summary: "ok".into(),
            worktree_path: None,
            worktree_branch: Some("codex/auto-1".into()),
            base_branch: Some("main".into()),
            unread: true,
            archived: false,
        });
        let raw = serde_json::to_string(&saved).unwrap();
        assert!(!raw.contains("api_key"));
        let dec: super::SavedDesktop = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            dec.preferences.sandbox_mode,
            pi_agent_core::SandboxMode::ReadOnly
        );
        assert!(!dec.preferences.sandbox_allow_network);
        assert!(dec.preferences.web_search_enabled);
        assert!(!dec.preferences.auto_compact_enabled);
        assert_eq!(dec.project_overrides.model.as_deref(), Some("gpt-5.4"));
        assert_eq!(dec.automation_inbox.len(), 1);
    }

    #[test]
    fn approval_rules_hooks_and_usage_ledger_roundtrip_and_summarize() {
        let mut saved = super::SavedDesktop::default();
        saved.approval_rules.push(pi_agent_core::ApprovalRule {
            id: "r1".into(),
            tool: "bash".into(),
            pattern: "cargo test *".into(),
            action: pi_agent_core::ApprovalRuleAction::Allow,
            scope: pi_agent_core::ApprovalRuleScope::Global,
            enabled: true,
            source: pi_agent_core::ApprovalRuleSource::Local,
        });
        saved.lifecycle_hooks.push(pi_agent_core::HookConfig {
            id: "h1".into(),
            name: "Verify".into(),
            event: pi_agent_core::HookEvent::Stop,
            tool_matcher: None,
            command: "cargo check".into(),
            timeout_secs: 30,
            block_on_failure: true,
            enabled: true,
            ..Default::default()
        });
        saved.disabled_skills.insert("office-slides".into());
        super::record_usage_entry(
            &mut saved.usage_ledger,
            "codex-native",
            "gpt-5.4",
            1000,
            500,
            0.01,
        );
        super::record_usage_entry(
            &mut saved.usage_ledger,
            "codex-native",
            "gpt-5.4",
            2000,
            1000,
            0.02,
        );

        let by_model = super::summarize_usage_by_model(&saved.usage_ledger);
        assert_eq!(by_model.len(), 1);
        assert_eq!(by_model[0].input_tokens, 3000);
        assert!((by_model[0].cost_usd - 0.03).abs() < 1e-9);

        let raw = serde_json::to_string(&saved).unwrap();
        assert!(!raw.contains("api_key"));
        let decoded: super::SavedDesktop = serde_json::from_str(&raw).unwrap();
        assert_eq!(decoded.approval_rules.len(), 1);
        assert_eq!(decoded.lifecycle_hooks.len(), 1);
        assert!(decoded.disabled_skills.contains("office-slides"));
    }

    #[test]
    fn proxy_gist_sync_and_plugin_preferences_roundtrip_without_secrets() {
        let mut saved = super::SavedDesktop::default();
        saved.preferences.proxy.https_proxy = "http://127.0.0.1:7890".into();
        saved.preferences.proxy.gh_clone_proxy = "https://gh-proxy.com/".into();
        saved.preferences.gist_sync.enabled = true;
        saved.preferences.gist_sync.gist_id = "abc123def".into();
        saved.preferences.installed_plugins.push(pi_agent_core::InstalledPluginState {
            id: pi_agent_core::REMOTE_SANDBOX_PLUGIN_ID.into(),
            version: "0.2.0".into(),
            enabled: true,
            installed_at: 100,
            install_dir: "/tmp/plugins".into(),
        });
        saved.preferences.remote_sandbox.endpoint_url = "https://sandbox.example.com".into();

        let raw = serde_json::to_string(&saved).unwrap();
        assert!(!raw.contains("api_key"));
        let mut decoded: super::SavedDesktop = serde_json::from_str(&raw).unwrap();
        assert_eq!(decoded.preferences.proxy.https_proxy, "http://127.0.0.1:7890");
        assert_eq!(decoded.preferences.proxy.gh_clone_proxy, "https://gh-proxy.com/");
        assert!(decoded.preferences.gist_sync.enabled);
        assert_eq!(decoded.preferences.gist_sync.gist_id, "abc123def");
        assert_eq!(decoded.preferences.installed_plugins.len(), 1);
        assert_eq!(decoded.preferences.remote_sandbox.endpoint_url, "https://sandbox.example.com");

        decoded.preferences.saved_terminal_actions.insert(
            "/repo".into(),
            vec![super::SavedTerminalAction {
                id: "act-1".into(),
                label: "Test".into(),
                command: "cargo test".into(),
            }],
        );
        decoded.preferences.prompt_history.push("fix warnings".into());
        decoded.preferences.browser_cdp_url = "http://127.0.0.1:9222".into();
        decoded.preferences.vim_composer_mode = true;
        decoded.preferences.codex_auto_sync_enabled = false;
        decoded.preferences
            .codex_plugin_overrides
            .insert("pdf@openai-primary-runtime".into(), true);
        decoded.preferences.codex_rules_enabled = false;
        decoded.preferences.codex_memories_enabled = false;
        decoded.preferences.use_local_memories = false;
        decoded.preferences.personality = pi_agent_core::AgentPersonality::Concise;
        decoded.preferences.custom_personality_note = "Prefer early returns".into();
        decoded
            .preferences
            .session_tags
            .insert("s1".into(), vec!["backend".into(), "auth".into()]);
        let raw2 = serde_json::to_string(&decoded).unwrap();
        let decoded2: super::SavedDesktop = serde_json::from_str(&raw2).unwrap();
        assert_eq!(decoded2.preferences.saved_terminal_actions["/repo"][0].command, "cargo test");
        assert_eq!(decoded2.preferences.prompt_history, vec!["fix warnings"]);
        assert_eq!(decoded2.preferences.browser_cdp_url, "http://127.0.0.1:9222");
        assert!(decoded2.preferences.vim_composer_mode);
        assert!(!decoded2.preferences.codex_auto_sync_enabled);
        assert!(!decoded2.preferences.codex_rules_enabled);
        assert!(!decoded2.preferences.codex_memories_enabled);
        assert!(!decoded2.preferences.use_local_memories);
        assert_eq!(decoded2.preferences.personality, pi_agent_core::AgentPersonality::Concise);
        assert_eq!(decoded2.preferences.session_tags["s1"], vec!["backend", "auth"]);
        assert_eq!(
            decoded2
                .preferences
                .codex_plugin_overrides
                .get("pdf@openai-primary-runtime"),
            Some(&true)
        );

        let budget = super::BudgetConfig {
            daily_usd_limit: 5.0,
            session_usd_limit: 1.5,
            automation_usd_limit: 0.5,
            pause_automations_on_limit: true,
        };
        assert!(super::check_budget_status(&budget, 1.0, 0.2, false).is_none());
        assert!(super::check_budget_status(&budget, 5.1, 0.2, false).is_some());
        assert!(super::check_budget_status(&budget, 1.0, 0.6, true).is_some());

        let mut managed_saved = super::SavedDesktop::default();
        managed_saved.approval_rules.push(pi_agent_core::ApprovalRule {
            id: "codex-imported-1".into(),
            tool: "bash".into(),
            pattern: "git status *".into(),
            action: pi_agent_core::ApprovalRuleAction::Allow,
            scope: pi_agent_core::ApprovalRuleScope::Global,
            enabled: true,
            source: pi_agent_core::ApprovalRuleSource::CodexImported,
        });
        let mut env_set = std::collections::HashMap::new();
        env_set.insert("RUST_LOG".into(), "info".into());
        managed_saved.preferences.managed_shell_env_policy = Some(pi_agent_core::CodexShellEnvPolicy {
            inherit: Some("core".into()),
            set: env_set,
            include_only: vec![],
            exclude: vec!["SECRET_*".into()],
        });
        managed_saved.preferences.managed_model_catalog.push(
            pi_agent_core::CodexModelCatalogEntry {
                slug: "gpt-5.4".into(),
                display_name: "GPT 5.4".into(),
                description: "Managed snapshot".into(),
                context_window: Some(200_000),
                max_context_window: None,
                default_reasoning_level: None,
                supported_reasoning_levels: vec![],
                visibility: None,
                priority: Some(10),
            },
        );
        let raw3 = serde_json::to_string(&managed_saved).unwrap();
        let decoded3: super::SavedDesktop = serde_json::from_str(&raw3).unwrap();
        assert_eq!(
            decoded3.approval_rules[0].source,
            pi_agent_core::ApprovalRuleSource::CodexImported
        );
        assert_eq!(
            decoded3
                .preferences
                .managed_shell_env_policy
                .as_ref()
                .and_then(|p| p.set.get("RUST_LOG"))
                .map(String::as_str),
            Some("info")
        );
        assert_eq!(decoded3.preferences.managed_model_catalog.len(), 1);
        assert_eq!(decoded3.preferences.managed_model_catalog[0].slug, "gpt-5.4");
    }

    #[test]
    fn split_session_storage_migrates_legacy_and_writes_deltas() {
        let root = std::env::temp_dir().join(format!("split-store-{}", new_id()));
        fs::create_dir_all(&root).unwrap();
        let store = Store::for_path(root.join("desktop.json"));

        let mut s1 = Session::new("s1", "First");
        s1.messages.push(pi_agent_core::Message::user("legacy message one payload"));
        let mut s2 = Session::new("s2", "Second");
        s2.messages.push(pi_agent_core::Message::user("legacy message two payload"));

        let mut legacy = SavedDesktop {
            active_id: "s1".into(),
            ..Default::default()
        };
        legacy.sessions.insert("s1".into(), s1.clone());
        legacy.sessions.insert("s2".into(), s2.clone());
        fs::write(&store.path, serde_json::to_vec(&legacy).unwrap()).unwrap();

        let (loaded, externalized) = store.load_with_externalized().unwrap();
        assert!(externalized.is_empty());
        assert_eq!(loaded.sessions.len(), 2);

        store.save(&loaded).unwrap();
        let meta_raw = fs::read_to_string(&store.path).unwrap();
        assert!(!meta_raw.contains("legacy message one payload"));
        assert!(!meta_raw.contains("legacy message two payload"));

        let summaries = store.load_session_summaries().unwrap();
        assert_eq!(summaries.len(), 2);

        let (reloaded, ext2) = store.load_with_externalized().unwrap();
        assert_eq!(ext2.len(), 2);
        assert_eq!(reloaded.sessions["s1"].messages[0].content, "legacy message one payload");
        assert_eq!(reloaded.sessions["s2"].messages[0].content, "legacy message two payload");

        let s2_file = store.sessions_dir().join(Store::session_filename("s2"));
        let s2_before = fs::read(&s2_file).unwrap();

        // Update only s1 via save_delta; s2 file must stay untouched.
        let mut s1_updated = s1.clone();
        s1_updated.messages.push(pi_agent_core::Message::assistant("delta reply"));
        let mut dirty = HashMap::new();
        dirty.insert("s1".into(), s1_updated);
        let mut meta = SavedDesktopMeta {
            active_id: "s1".into(),
            ..Default::default()
        };
        meta.session_files.insert("s1".into(), Store::session_filename("s1"));
        meta.session_files.insert("s2".into(), Store::session_filename("s2"));
        meta.session_summaries.insert("s1".into(), SessionSummary::from_session(dirty.get("s1").unwrap()));
        meta.session_summaries.insert("s2".into(), SessionSummary::from_session(&s2));
        store.save_delta(&meta, &dirty, &HashSet::new()).unwrap();

        assert_eq!(fs::read(&s2_file).unwrap(), s2_before);
        let after = store.load().unwrap();
        assert_eq!(after.sessions["s1"].messages.len(), 2);
        assert_eq!(after.sessions["s2"].messages.len(), 1);

        // Remove s2 via save_delta.
        meta.session_files.remove("s2");
        meta.session_summaries.remove("s2");
        let mut removed = HashSet::new();
        removed.insert("s2".into());
        store.save_delta(&meta, &HashMap::new(), &removed).unwrap();
        assert!(!s2_file.exists());
        assert_eq!(store.load().unwrap().sessions.len(), 1);

        let a: Automation = serde_json::from_str(r#"{"id":"a1","name":"n"}"#).unwrap();
        assert_eq!(a.trigger_kind, AutomationTriggerKind::Schedule);
        assert!(!a.reuse_thread);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn compact_tool_result_deduplicates_on_disk_and_lazy_loads_active_only() {
        let root = std::env::temp_dir().join(format!("lazy-compact-{}", new_id()));
        fs::create_dir_all(&root).unwrap();
        let store = Store::for_path(root.join("desktop.json"));

        let payload = "TOOL_OUTPUT_PAYLOAD_REPEAT_CHECK_1234567890".repeat(20);
        let mut s_active = Session::new("active-1", "Active Session");
        s_active.updated_at = 200;
        s_active
            .messages
            .push(pi_agent_core::Message::tool_result("c1", "bash", payload.clone(), false));

        let mut s_cold = Session::new("cold-2", "Cold Session");
        s_cold.updated_at = 100;
        s_cold
            .messages
            .push(pi_agent_core::Message::user("cold user msg"));

        let mut saved = SavedDesktop {
            active_id: "active-1".into(),
            ..Default::default()
        };
        saved.sessions.insert("active-1".into(), s_active);
        saved.sessions.insert("cold-2".into(), s_cold);
        store.save(&saved).unwrap();

        let active_raw = fs::read_to_string(
            store
                .sessions_dir()
                .join(Store::session_filename("active-1")),
        )
        .unwrap();
        // Payload appears once in tool_result.output and is not duplicated in message.content.
        assert_eq!(active_raw.matches(&payload).count(), 1);

        let (meta, active, legacy, externalized) = store.load_metadata_and_active().unwrap();
        assert!(legacy.is_empty());
        assert_eq!(meta.session_summaries.len(), 2);
        assert_eq!(externalized.len(), 2);
        let active_loaded = active.expect("active session loaded");
        assert_eq!(active_loaded.id, "active-1");
        assert_eq!(active_loaded.messages[0].content, payload);

        let cold_loaded = store.load_session("cold-2").unwrap().expect("cold session");
        assert_eq!(cold_loaded.messages[0].content, "cold user msg");
        assert!(store.load_session("nonexistent").unwrap().is_none());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn append_only_jsonl_journal_replays_compacts_and_recovers_truncated_tail() {
        let root = std::env::temp_dir().join(format!("jsonl-journal-{}", new_id()));
        fs::create_dir_all(&root).unwrap();
        let store = Store::for_path(root.join("desktop.json"));

        let mut s1 = Session::new("s-journal", "Initial Title");
        s1.updated_at = 100;
        let mut u0 = pi_agent_core::Message::user("hello");
        u0.id = "u0".into();
        s1.messages.push(u0);

        let mut meta = SavedDesktopMeta {
            active_id: "s-journal".into(),
            ..Default::default()
        };
        meta.session_summaries
            .insert("s-journal".into(), SessionSummary::from_session(&s1));
        meta.session_files
            .insert("s-journal".into(), Store::session_filename("s-journal"));

        let mut full_ops = HashMap::new();
        full_ops.insert("s-journal".into(), SessionSaveOp::Full(s1.clone()));
        store.save_delta_ops(&meta, &full_ops, &HashSet::new()).unwrap();

        let base_path = store
            .sessions_dir()
            .join(Store::session_filename("s-journal"));
        let journal_path = store
            .sessions_dir()
            .join(Store::session_journal_filename("s-journal"));
        assert!(base_path.exists());
        assert!(!journal_path.exists());

        // Stream append + in-place update on message index 1 via TailDelta
        let mut a1 = pi_agent_core::Message::assistant("partial");
        a1.id = "a1".into();
        let mut tail_ops = HashMap::new();
        tail_ops.insert(
            "s-journal".into(),
            SessionSaveOp::TailDelta {
                title: "Auto Titled".into(),
                updated_at: 200,
                tail_messages: vec![(1, a1.clone())],
            },
        );
        store.save_delta_ops(&meta, &tail_ops, &HashSet::new()).unwrap();
        assert!(journal_path.exists());

        a1.content = "partial + completed!".into();
        let mut tail_ops2 = HashMap::new();
        tail_ops2.insert(
            "s-journal".into(),
            SessionSaveOp::TailDelta {
                title: "Auto Titled".into(),
                updated_at: 300,
                tail_messages: vec![(1, a1.clone())],
            },
        );
        store.save_delta_ops(&meta, &tail_ops2, &HashSet::new()).unwrap();

        // Append truncated partial line to simulate abrupt crash mid-write
        use std::io::Write as _;
        let mut jf = fs::OpenOptions::new().append(true).open(&journal_path).unwrap();
        writeln!(jf, "{{\"seq_index\":2,\"broken_truncated").unwrap();
        drop(jf);

        let loaded = store.load_session("s-journal").unwrap().expect("session loads");
        assert_eq!(loaded.title, "Auto Titled");
        assert_eq!(loaded.updated_at, 300);
        assert_eq!(loaded.messages.len(), 2);
        assert_eq!(loaded.messages[0].content, "hello");
        assert_eq!(loaded.messages[1].content, "partial + completed!");

        // Compaction via Full clears .jsonl
        let mut compact_ops = HashMap::new();
        compact_ops.insert("s-journal".into(), SessionSaveOp::Full(loaded));
        store
            .save_delta_ops(&meta, &compact_ops, &HashSet::new())
            .unwrap();
        assert!(!journal_path.exists());
        assert_eq!(store.load_session("s-journal").unwrap().unwrap().messages.len(), 2);

        // Removing session deletes both .json and .jsonl
        let mut tail_again = HashMap::new();
        tail_again.insert(
            "s-journal".into(),
            SessionSaveOp::TailDelta {
                title: "Auto Titled".into(),
                updated_at: 350,
                tail_messages: vec![(1, a1)],
            },
        );
        store
            .save_delta_ops(&meta, &tail_again, &HashSet::new())
            .unwrap();
        assert!(journal_path.exists());
        let mut removed = HashSet::new();
        removed.insert("s-journal".into());
        store
            .save_delta_ops(&meta, &HashMap::new(), &removed)
            .unwrap();
        assert!(!base_path.exists());
        assert!(!journal_path.exists());

        fs::remove_dir_all(root).unwrap();
    }
}
