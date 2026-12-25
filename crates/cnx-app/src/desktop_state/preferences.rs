use super::automations::Automation;
use super::new_id;
use crate::{Language, ThemePreference};
use cnx_runtime::{auth::AuthProvider, EngineKind, PolicyProfile};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize)]
struct SafeWebSearchConfig<'a> {
    backend: &'a cnx_runtime::WebSearchBackend,
    searxng_url: &'a str,
}

fn serialize_web_search_config_without_secrets<S: serde::Serializer>(
    cfg: &cnx_runtime::WebSearchConfig,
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
    /// Optional live performance HUD (FPS, frame time, dropped frames, CPU/GPU/memory).
    #[serde(default)]
    pub performance_hud_enabled: bool,
    pub settings_section: Option<String>,
    /// Interface text size in px. Icons, spacing, and fixed workflow geometry stay unscaled.
    #[serde(default = "default_ui_font_size")]
    pub ui_font_size_px: u8,
    /// Independent monospace font size in px (`11..=20`, default `13`) for code blocks, file preview, and Git diff.
    #[serde(default = "default_code_font_size")]
    pub code_font_size_px: u8,
    /// Independent monospace font size in px (`11..=20`, default `13`) for embedded PTY terminals and bash logs.
    #[serde(default = "default_terminal_font_size")]
    pub terminal_font_size_px: u8,
    #[serde(default)]
    pub engine: EngineKind,
    #[serde(default = "default_policy_profile")]
    pub policy_profile: PolicyProfile,
    #[serde(default)]
    pub auth_provider: Option<AuthProvider>,
    #[serde(default)]
    pub codex_import_prompt_dismissed: bool,
    #[serde(default)]
    pub codex_engine_prompt_dismissed: bool,
    #[serde(default = "default_true")]
    pub desktop_control_enabled: bool,
    #[serde(default)]
    pub mcp_servers: Vec<cnx_runtime::mcp::McpServerConfig>,
    #[serde(default)]
    pub reasoning_effort: cnx_runtime::ReasoningEffort,
    #[serde(default)]
    pub reasoning_summary: cnx_runtime::ReasoningSummaryMode,
    #[serde(default)]
    pub model_reasoning_efforts: HashMap<String, cnx_runtime::ReasoningEffort>,
    #[serde(default = "default_true")]
    pub desktop_notifications_enabled: bool,
    #[serde(default)]
    pub sandbox_mode: cnx_runtime::SandboxMode,
    #[serde(default = "default_true")]
    pub sandbox_allow_network: bool,
    #[serde(default)]
    pub sandbox_backend: cnx_runtime::SandboxBackend,
    #[serde(default)]
    pub sandbox_container_image: String,
    #[serde(default)]
    pub sandbox_allowed_domains: Vec<String>,
    #[serde(default)]
    pub web_search_enabled: bool,
    #[serde(default = "default_true")]
    pub auto_compact_enabled: bool,
    #[serde(default)]
    pub proxy: cnx_runtime::ProxyConfig,
    #[serde(default)]
    pub gist_sync: cnx_runtime::GistSyncConfig,
    #[serde(default)]
    pub installed_plugins: Vec<cnx_runtime::InstalledPluginState>,
    #[serde(default)]
    pub remote_sandbox: cnx_runtime::RemoteSandboxConfig,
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
    pub direct_remote: cnx_runtime::DirectRemoteConfig,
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
    pub personality: cnx_runtime::AgentPersonality,
    #[serde(default)]
    pub custom_personality_note: String,
    #[serde(default)]
    pub session_tags: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub budget: BudgetConfig,
    #[serde(default)]
    pub model_routing: ModelRoutingConfig,
    #[serde(default)]
    pub managed_shell_env_policy: Option<cnx_runtime::CodexShellEnvPolicy>,
    #[serde(default)]
    pub managed_model_catalog: Vec<cnx_runtime::CodexModelCatalogEntry>,
    #[serde(default = "default_true")]
    pub enforce_dangerous_command_guard: bool,
    #[serde(default = "default_true")]
    pub dlp_guard_enabled: bool,
    #[serde(default = "default_true")]
    pub mcp_deferred_loading: bool,
    #[serde(default)]
    pub session_budget_usd: Option<f64>,
    #[serde(
        default = "default_max_iterations",
        deserialize_with = "deserialize_max_iterations"
    )]
    pub max_agent_iterations: usize,
    #[serde(default)]
    pub marketplace_repo: String,
    #[serde(default = "default_true")]
    pub sound_chime_enabled: bool,
    #[serde(default)]
    pub prompt_cache_retention: String,
    #[serde(
        default,
        serialize_with = "serialize_web_search_config_without_secrets"
    )]
    pub web_search_config: cnx_runtime::WebSearchConfig,
    #[serde(default = "default_true")]
    pub quick_ask_hotkey_enabled: bool,
    #[serde(default = "default_true")]
    pub voice_ptt_hotkey_enabled: bool,
    #[serde(default)]
    pub native_tray_enabled: bool,
    #[serde(default)]
    pub service_tier: String,
    #[serde(default)]
    pub trusted_workspaces: HashSet<String>,
    #[serde(default)]
    pub workspace_trust_initialized: bool,
    #[serde(default = "default_true")]
    pub auto_title_sessions: bool,
    #[serde(default)]
    pub automations_paused_all: bool,
    #[serde(default)]
    pub automation_quiet_hours: Option<(u8, u8)>,
    #[serde(default)]
    pub dlp_custom_patterns: Vec<String>,
    #[serde(default)]
    pub pinned_message_ids: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub preferred_terminal_shell: String,
    #[serde(default)]
    pub diff_word_wrap: bool,
    #[serde(default = "default_true")]
    pub collapse_test_files_by_default: bool,
    #[serde(default)]
    pub thread_notes: HashMap<String, String>,
    #[serde(default)]
    pub sidebar_sort_mode: SidebarSortMode,
    #[serde(default)]
    pub clone_parent_dir: Option<String>,
    #[serde(default)]
    pub recent_reviewed_prs: Vec<RecentReviewedPr>,
    #[serde(default)]
    pub keep_awake_enabled: bool,
    #[serde(default)]
    pub remote_control: cnx_runtime::RemoteControlConfig,
    #[serde(default)]
    pub preferred_open_target: Option<String>,
    #[serde(default = "default_max_managed_worktrees")]
    pub max_managed_worktrees: usize,
    #[serde(default = "default_sidebar_width_px")]
    pub sidebar_width_px: u16,
    #[serde(default = "default_right_panel_width_px")]
    pub right_panel_width_px: u16,
    #[serde(default = "default_terminal_height_px")]
    pub terminal_height_px: u16,
    #[serde(default = "default_true")]
    pub composer_predictions_enabled: bool,
    #[serde(default = "default_true")]
    pub draft_spellcheck_enabled: bool,
    #[serde(default)]
    pub browser_download_dir: Option<String>,
    #[serde(default = "default_pinned_nav_items")]
    pub pinned_nav_items: Vec<String>,
    #[serde(default)]
    pub pinned_prs: Vec<RecentReviewedPr>,
    #[serde(default)]
    pub viewed_pr_files: HashSet<String>,
    #[serde(default)]
    pub summary_comment_drafts: HashMap<String, String>,
    #[serde(default)]
    pub browser_site_download_policies: HashMap<String, cnx_runtime::BrowserSiteDownloadPolicy>,
    #[serde(default)]
    pub pr_comment_drafts: HashMap<String, String>,
    #[serde(default)]
    pub preferred_markdown_raw_mode: bool,
    #[serde(default)]
    pub preferred_tabular_raw_mode: bool,
    #[serde(default)]
    pub activity_hide_scheduled: bool,
    #[serde(default)]
    pub nav_number_shortcut_target: NavNumberShortcutTarget,
    #[serde(default)]
    pub update_app_when_idle: bool,
    #[serde(default)]
    pub side_chat_threads: Vec<SideChatThread>,
    #[serde(default)]
    pub browser_url_history: Vec<String>,
    #[serde(default)]
    pub mcp_cached_tools: HashMap<String, Vec<cnx_runtime::mcp::McpToolDescriptor>>,
    #[serde(default = "default_true")]
    pub browser_full_cdp_enabled: bool,
    #[serde(default)]
    pub desktop_always_allowed_apps: Vec<String>,
    #[serde(default)]
    pub trusted_hook_hashes: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub trusted_workspace_mcp_hashes: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub plugin_user_configs: HashMap<String, HashMap<String, String>>,
    #[serde(default = "default_true")]
    pub enforce_hook_hash_trust: bool,
    #[serde(default = "default_prompt_presets")]
    pub prompt_presets: Vec<PromptPresetSlot>,
    #[serde(default)]
    pub rollout_token_budget: usize,
    #[serde(default)]
    pub otlp_gateway_export_enabled: bool,
    #[serde(default)]
    pub otlp_endpoint_override: String,
    #[serde(default)]
    pub voice_muted: bool,
    #[serde(default)]
    pub max_conversation_width_px: u16,
    #[serde(default)]
    pub statusline_mode: String,
    #[serde(default)]
    pub window_capture_destination: WindowCaptureDestination,
    #[serde(default)]
    pub review_delivery_detached: bool,
    #[serde(default)]
    pub workspace_workbench_layouts: HashMap<String, PersistedWorkspaceWorkbenchLayout>,
    #[serde(default)]
    pub onboarding_completed: bool,
    #[serde(default)]
    pub settings_expert_mode: bool,
    #[serde(default)]
    pub bg_automation_daemon_enabled: bool,
    #[serde(default)]
    pub im_bots: cnx_runtime::im_bot::ImBotGatewayConfig,
    #[serde(default = "default_true")]
    pub auto_resume_on_quota_reset: bool,
    #[serde(default)]
    pub approvals_reviewer: cnx_runtime::ApprovalsReviewerMode,
    #[serde(default)]
    pub workbench_mode: cnx_runtime::WorkbenchMode,
    #[serde(default)]
    pub reply_language: cnx_runtime::ReplyLanguage,
    #[serde(default)]
    pub model_prompt_profile_enabled: bool,
    #[serde(default)]
    pub install_updates_on_quit: bool,
    #[serde(default)]
    pub background_close_notice_shown: bool,
    #[serde(default = "default_true")]
    pub memory_disable_on_external_context: bool,
    #[serde(default)]
    pub memory_confirm_before_write: bool,
    #[serde(default = "default_min_memory_quota_pct")]
    pub memory_min_quota_remaining_pct: u8,
    #[serde(default)]
    pub pr_review_noise_preset: cnx_workspace::github::ReviewNoisePreset,
    #[serde(default)]
    pub pr_viewed_ledger: cnx_workspace::github::PrViewedLedger,
}

fn default_min_memory_quota_pct() -> u8 {
    15
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowCaptureDestination {
    #[default]
    Automatic,
    CurrentThread,
    NewThread,
}

impl WindowCaptureDestination {
    pub const ALL: [Self; 3] = [Self::Automatic, Self::CurrentThread, Self::NewThread];

    pub const fn next(self) -> Self {
        match self {
            Self::Automatic => Self::CurrentThread,
            Self::CurrentThread => Self::NewThread,
            Self::NewThread => Self::Automatic,
        }
    }

    pub const fn label_zh_en(self) -> (&'static str, &'static str) {
        match self {
            Self::Automatic => (
                "自动路由（60 秒内活跃留当前会话，否则新建）",
                "Automatic (current thread if active <= 60s, else new)",
            ),
            Self::CurrentThread => ("始终附加到当前会话", "Always Current Thread"),
            Self::NewThread => ("始终新建独立会话", "Always New Thread"),
        }
    }

    /// Resolves whether a global window capture should open a fresh thread.
    /// Under `Automatic`, attaches to the active thread if the user interacted with it
    /// within the past 60 seconds (`Some(secs) if secs <= 60`), otherwise starts a new thread.
    pub const fn resolve_to_new_thread(
        self,
        elapsed_since_last_interaction_secs: Option<u64>,
    ) -> bool {
        match self {
            Self::CurrentThread => false,
            Self::NewThread => true,
            Self::Automatic => match elapsed_since_last_interaction_secs {
                Some(secs) => secs > 60,
                None => true,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersistedSplitAxis {
    #[default]
    Horizontal,
    Vertical,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PersistedTerminalSplitLayout {
    Pane {
        #[serde(default)]
        cwd: Option<String>,
    },
    Split {
        axis: PersistedSplitAxis,
        ratio: f32,
        first: Box<PersistedTerminalSplitLayout>,
        second: Box<PersistedTerminalSplitLayout>,
    },
}

impl Default for PersistedTerminalSplitLayout {
    fn default() -> Self {
        Self::Pane { cwd: None }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedTerminalWorkspaceLayout {
    pub root: PersistedTerminalSplitLayout,
    pub focused_leaf_index: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PersistedPinnedInspectorTarget {
    File {
        rel_path: String,
        #[serde(default)]
        line: Option<usize>,
    },
    DiffFile {
        #[serde(default)]
        rel_path: Option<String>,
        #[serde(default)]
        mode_key: String,
    },
    Trajectory {
        #[serde(default)]
        role_filter: u8,
    },
    Problems,
    Logs,
    Artifact {
        id: String,
        title: String,
        artifact_kind: String,
        content: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedPinnedInspectorTab {
    pub id: String,
    pub label: String,
    pub target: PersistedPinnedInspectorTarget,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedWorkspaceWorkbenchLayout {
    pub review_visible: bool,
    pub side_pane_detached: bool,
    pub right_panel_tab_key: String,
    pub terminal_visible: bool,
    pub terminal_detached: bool,
    pub terminal_tools_drawer_open: bool,
    pub active_terminal_workspace_index: usize,
    pub terminal_workspaces: Vec<PersistedTerminalWorkspaceLayout>,
    pub pinned_inspector_tabs: Vec<PersistedPinnedInspectorTab>,
    pub active_pinned_tab_id: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PromptPresetSlot {
    pub slot: u8,
    pub label: String,
    pub prompt: String,
}

pub fn default_prompt_presets() -> Vec<PromptPresetSlot> {
    vec![
        PromptPresetSlot {
            slot: 1,
            label: "代码安全与回归审查 / Security & Regression Review".into(),
            prompt: "/review security".into(),
        },
        PromptPresetSlot {
            slot: 2,
            label: "运行测试并修复失败用例 / Run Tests & Fix Failures".into(),
            prompt: "Run the test suite, diagnose any failing tests or lints, and fix the root cause with minimal changes.".into(),
        },
        PromptPresetSlot {
            slot: 3,
            label: "独立 Worktree 分叉探索 / Fork into Worktree".into(),
            prompt: "/fork worktree".into(),
        },
        PromptPresetSlot {
            slot: 4,
            label: "查看运行状态与限额 / Status & Rate Limits".into(),
            prompt: "/status".into(),
        },
        PromptPresetSlot {
            slot: 5,
            label: "审查生命周期钩子哈希 / Review Lifecycle Hooks".into(),
            prompt: "/hooks".into(),
        },
        PromptPresetSlot {
            slot: 6,
            label: "检视并行子智能体轨迹 / Subagent Transcripts".into(),
            prompt: "/subagents".into(),
        },
        PromptPresetSlot {
            slot: 7,
            label: "梳理架构与技术债热点 / Architecture Hotspots".into(),
            prompt: "Audit the modified modules for cyclic dependencies, hotspots, and missing edge-case tests.".into(),
        },
        PromptPresetSlot {
            slot: 8,
            label: "压缩上下文保留核心结论 / Compact Context".into(),
            prompt: "/compact".into(),
        },
        PromptPresetSlot {
            slot: 9,
            label: "重载 MCP 工具目录 / Reload MCP Catalog".into(),
            prompt: "/mcp reload".into(),
        },
        PromptPresetSlot {
            slot: 0,
            label: "生成精炼提交说明 / Draft Clean Commit Message".into(),
            prompt: "Inspect git status and git diff, then propose a concise conventional commit message and verification summary.".into(),
        },
    ]
}

const fn default_max_managed_worktrees() -> usize {
    15
}

const fn default_sidebar_width_px() -> u16 {
    268
}

const fn default_right_panel_width_px() -> u16 {
    420
}

const fn default_terminal_height_px() -> u16 {
    240
}

fn default_pinned_nav_items() -> Vec<String> {
    Vec::new()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavNumberShortcutTarget {
    #[default]
    Threads,
    RightPanelTabs,
    Disabled,
}

impl NavNumberShortcutTarget {
    pub const ALL: [Self; 3] = [Self::Threads, Self::RightPanelTabs, Self::Disabled];

    pub const fn next(self) -> Self {
        match self {
            Self::Threads => Self::RightPanelTabs,
            Self::RightPanelTabs => Self::Disabled,
            Self::Disabled => Self::Threads,
        }
    }

    pub fn label_zh_en(self) -> (&'static str, &'static str) {
        match self {
            Self::Threads => {
                if cfg!(target_os = "macos") {
                    ("切换会话线程 (⌘1..9)", "Recent Threads (⌘1..9)")
                } else {
                    ("切换会话线程 (Ctrl+1..9)", "Recent Threads (Ctrl+1..9)")
                }
            }
            Self::RightPanelTabs => {
                if cfg!(target_os = "macos") {
                    ("切换右侧面板标签 (⌘1..9)", "Right Panel Tabs (⌘1..9)")
                } else {
                    (
                        "切换右侧面板标签 (Ctrl+1..9)",
                        "Right Panel Tabs (Ctrl+1..9)",
                    )
                }
            }
            Self::Disabled => ("禁用数字快捷键", "Disabled"),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SideChatThread {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub parent_session_id: Option<String>,
    #[serde(default)]
    pub messages: Vec<cnx_runtime::Message>,
    #[serde(default)]
    pub draft: String,
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SidebarSortMode {
    #[default]
    Recent,
    Created,
    Title,
}

impl SidebarSortMode {
    pub fn next(self) -> Self {
        match self {
            Self::Recent => Self::Created,
            Self::Created => Self::Title,
            Self::Title => Self::Recent,
        }
    }

    pub fn label_zh_en(self) -> (&'static str, &'static str) {
        match self {
            Self::Recent => ("最近活跃", "Recent"),
            Self::Created => ("创建时间", "Created"),
            Self::Title => ("按标题", "Title"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BudgetConfig {
    pub daily_usd_limit: f64,
    pub monthly_usd_limit: f64,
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
    pub review_model: String,
    pub fallback_models: Vec<String>,
}

/// Evaluates 70% and 85% early spending warnings across session, daily, and monthly limits (`#66752, #66772, #66783`).
pub fn check_budget_threshold_warning_localized(
    budget: &BudgetConfig,
    month_usd: f64,
    today_usd: f64,
    session_usd: f64,
    session_cap_override: Option<f64>,
    chinese: bool,
) -> Option<String> {
    let eff_session_cap = session_cap_override
        .filter(|v| *v > 0.0)
        .unwrap_or(budget.session_usd_limit);
    let checks = [
        (
            if chinese { "本月" } else { "Monthly" },
            month_usd,
            budget.monthly_usd_limit,
        ),
        (
            if chinese { "今日" } else { "Daily" },
            today_usd,
            budget.daily_usd_limit,
        ),
        (
            if chinese { "本会话" } else { "Session" },
            session_usd,
            eff_session_cap,
        ),
    ];
    for (scope_lbl, spent, cap) in checks {
        if cap > 0.0 && spent < cap {
            let ratio = spent / cap;
            if ratio >= 0.85 {
                let pct = (ratio * 100.0).round() as u32;
                return Some(if chinese {
                    format!("⚠ {scope_lbl}花费已达预算 {pct}% (${spent:.4} / ${cap:.2}，85% 预警)")
                } else {
                    format!(
                        "⚠ {scope_lbl} spend at {pct}% of limit (${spent:.4} / ${cap:.2}, 85% alert)"
                    )
                });
            }
            if ratio >= 0.70 {
                let pct = (ratio * 100.0).round() as u32;
                return Some(if chinese {
                    format!(
                        "提示：{scope_lbl}花费已达预算 {pct}% (${spent:.4} / ${cap:.2}，70% 提醒)"
                    )
                } else {
                    format!(
                        "Notice: {scope_lbl} spend at {pct}% of limit (${spent:.4} / ${cap:.2}, 70% warning)"
                    )
                });
            }
        }
    }
    None
}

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
fn default_policy_profile() -> PolicyProfile {
    PolicyProfile::PiUnrestricted
}

fn default_max_iterations() -> usize {
    0
}

fn deserialize_max_iterations<'de, D>(deserializer: D) -> Result<usize, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize as _;
    let raw = usize::deserialize(deserializer)?;
    // `0` represents "Unlimited" (desktop default); migrate legacy `15` default to `0`.
    if raw == 0 || raw == 15 {
        Ok(0)
    } else {
        Ok(raw.clamp(5, 500))
    }
}
fn default_ui_font_size() -> u8 {
    14
}
fn default_code_font_size() -> u8 {
    13
}
fn default_terminal_font_size() -> u8 {
    13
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
pub fn commit_code_font_size(draft: &str, current: u8) -> u8 {
    let current = current.clamp(11, 20);
    let Some(parsed) = draft.trim().parse::<f32>().ok() else {
        return current;
    };
    if !parsed.is_finite() {
        return current;
    }
    parsed.round().clamp(11., 20.) as u8
}
pub fn commit_terminal_font_size(draft: &str, current: u8) -> u8 {
    let current = current.clamp(11, 20);
    let Some(parsed) = draft.trim().parse::<f32>().ok() else {
        return current;
    };
    if !parsed.is_finite() {
        return current;
    }
    parsed.round().clamp(11., 20.) as u8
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
            model: cnx_protocol::AppIdentity::default_provider_model()
                .map(|m| m.trim().to_string())
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| crate::DEFAULT_MODELS[0].1.into()),
            language: Language::Chinese,
            theme: ThemePreference::default(),
            reduced_motion: false,
            performance_hud_enabled: false,
            settings_section: None,
            ui_font_size_px: default_ui_font_size(),
            code_font_size_px: default_code_font_size(),
            terminal_font_size_px: default_terminal_font_size(),
            engine: EngineKind::default(),
            policy_profile: default_policy_profile(),
            auth_provider: None,
            codex_import_prompt_dismissed: false,
            codex_engine_prompt_dismissed: false,
            desktop_control_enabled: true,
            mcp_servers: Vec::new(),
            reasoning_effort: cnx_runtime::ReasoningEffort::Default,
            reasoning_summary: cnx_runtime::ReasoningSummaryMode::default(),
            model_reasoning_efforts: HashMap::new(),
            desktop_notifications_enabled: true,
            sandbox_mode: cnx_runtime::SandboxMode::default(),
            sandbox_allow_network: true,
            sandbox_backend: cnx_runtime::SandboxBackend::default(),
            sandbox_container_image: String::new(),
            sandbox_allowed_domains: Vec::new(),
            web_search_enabled: false,
            auto_compact_enabled: true,
            proxy: cnx_runtime::ProxyConfig::default(),
            gist_sync: cnx_runtime::GistSyncConfig::default(),
            installed_plugins: Vec::new(),
            remote_sandbox: cnx_runtime::RemoteSandboxConfig::default(),
            update_repo: String::new(),
            auto_check_updates: true,
            voice_cli_path: String::new(),
            voice_model_path: String::new(),
            voice_language: default_voice_lang(),
            tts_on_completion: false,
            keybinding_overrides: HashMap::new(),
            direct_remote: cnx_runtime::DirectRemoteConfig::default(),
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
            personality: cnx_runtime::AgentPersonality::default(),
            custom_personality_note: String::new(),
            session_tags: HashMap::new(),
            budget: BudgetConfig::default(),
            model_routing: ModelRoutingConfig::default(),
            managed_shell_env_policy: None,
            managed_model_catalog: Vec::new(),
            enforce_dangerous_command_guard: true,
            dlp_guard_enabled: true,
            mcp_deferred_loading: true,
            session_budget_usd: None,
            max_agent_iterations: 0,
            marketplace_repo: String::new(),
            sound_chime_enabled: true,
            prompt_cache_retention: String::new(),
            web_search_config: cnx_runtime::WebSearchConfig::default(),
            quick_ask_hotkey_enabled: true,
            voice_ptt_hotkey_enabled: true,
            native_tray_enabled: false,
            service_tier: String::new(),
            trusted_workspaces: HashSet::new(),
            workspace_trust_initialized: false,
            auto_title_sessions: true,
            automations_paused_all: false,
            automation_quiet_hours: None,
            dlp_custom_patterns: Vec::new(),
            pinned_message_ids: HashMap::new(),
            preferred_terminal_shell: String::new(),
            diff_word_wrap: false,
            collapse_test_files_by_default: true,
            thread_notes: HashMap::new(),
            sidebar_sort_mode: SidebarSortMode::Recent,
            clone_parent_dir: None,
            recent_reviewed_prs: Vec::new(),
            keep_awake_enabled: false,
            remote_control: cnx_runtime::RemoteControlConfig::default(),
            preferred_open_target: None,
            max_managed_worktrees: default_max_managed_worktrees(),
            sidebar_width_px: default_sidebar_width_px(),
            right_panel_width_px: default_right_panel_width_px(),
            terminal_height_px: default_terminal_height_px(),
            composer_predictions_enabled: true,
            draft_spellcheck_enabled: true,
            browser_download_dir: None,
            pinned_nav_items: default_pinned_nav_items(),
            pinned_prs: Vec::new(),
            viewed_pr_files: HashSet::new(),
            summary_comment_drafts: HashMap::new(),
            browser_site_download_policies: HashMap::new(),
            pr_comment_drafts: HashMap::new(),
            preferred_markdown_raw_mode: false,
            preferred_tabular_raw_mode: false,
            activity_hide_scheduled: false,
            nav_number_shortcut_target: NavNumberShortcutTarget::default(),
            update_app_when_idle: false,
            side_chat_threads: Vec::new(),
            browser_url_history: Vec::new(),
            mcp_cached_tools: HashMap::new(),
            browser_full_cdp_enabled: true,
            desktop_always_allowed_apps: Vec::new(),
            trusted_hook_hashes: std::collections::BTreeMap::new(),
            trusted_workspace_mcp_hashes: std::collections::BTreeMap::new(),
            plugin_user_configs: HashMap::new(),
            enforce_hook_hash_trust: true,
            prompt_presets: default_prompt_presets(),
            rollout_token_budget: 0,
            otlp_gateway_export_enabled: false,
            otlp_endpoint_override: String::new(),
            voice_muted: false,
            max_conversation_width_px: 0,
            statusline_mode: String::new(),
            window_capture_destination: WindowCaptureDestination::Automatic,
            review_delivery_detached: false,
            workspace_workbench_layouts: HashMap::new(),
            onboarding_completed: false,
            settings_expert_mode: false,
            bg_automation_daemon_enabled: false,
            im_bots: cnx_runtime::im_bot::ImBotGatewayConfig::default(),
            auto_resume_on_quota_reset: true,
            approvals_reviewer: cnx_runtime::ApprovalsReviewerMode::User,
            workbench_mode: cnx_runtime::WorkbenchMode::Coding,
            reply_language: cnx_runtime::ReplyLanguage::FollowUi,
            model_prompt_profile_enabled: false,
            install_updates_on_quit: false,
            background_close_notice_shown: false,
            memory_disable_on_external_context: true,
            memory_confirm_before_write: false,
            memory_min_quota_remaining_pct: 15,
            pr_review_noise_preset: cnx_workspace::github::ReviewNoisePreset::BlockerP0P1Only,
            pr_viewed_ledger: cnx_workspace::github::PrViewedLedger::default(),
        }
    }
}

pub fn current_local_hour() -> u8 {
    #[cfg(unix)]
    unsafe {
        let now_t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if !libc::localtime_r(&now_t, &mut tm).is_null() {
            return (tm.tm_hour.clamp(0, 23)) as u8;
        }
    }
    ((SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 3600)
        % 24) as u8
}

/// Returns `true` if local hour `hour` (0..=23) falls within `quiet` (`[start_hour, end_hour)`).
pub fn is_in_quiet_hours(hour: u8, quiet: Option<(u8, u8)>) -> bool {
    let Some((start, end)) = quiet else {
        return false;
    };
    let h = hour % 24;
    let s = start % 24;
    let e = end % 24;
    if s == e {
        return true;
    }
    if s < e {
        h >= s && h < e
    } else {
        h >= s || h < e
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopSettingsBundle {
    pub schema_version: u32,
    pub language: Language,
    pub theme: ThemePreference,
    pub ui_font_size_px: u8,
    pub code_font_size_px: u8,
    pub terminal_font_size_px: u8,
    pub max_conversation_width_px: u16,
    pub diff_word_wrap: bool,
    pub collapse_test_files_by_default: Option<bool>,
    pub sidebar_sort_mode: SidebarSortMode,
    pub vim_composer_mode: bool,
    pub auto_compact_enabled: bool,
    pub desktop_notifications_enabled: bool,
    pub sound_chime_enabled: bool,
    pub enforce_dangerous_command_guard: bool,
    pub dlp_guard_enabled: bool,
    pub dlp_custom_patterns: Vec<String>,
    pub keybinding_overrides: HashMap<String, String>,
    pub personality: cnx_runtime::AgentPersonality,
    pub custom_personality_note: String,
    pub max_agent_iterations: usize,
    #[serde(default)]
    pub window_capture_destination: Option<WindowCaptureDestination>,
    #[serde(default)]
    pub review_delivery_detached: Option<bool>,
    pub approval_rules: Vec<cnx_runtime::ApprovalRule>,
    pub automations: Vec<Automation>,
}

pub fn export_safe_settings_bundle_json(
    prefs: &Preferences,
    automations: &[Automation],
    approval_rules: &[cnx_runtime::ApprovalRule],
) -> anyhow::Result<String> {
    let bundle = DesktopSettingsBundle {
        schema_version: 1,
        language: prefs.language,
        theme: prefs.theme,
        ui_font_size_px: prefs.ui_font_size_px,
        code_font_size_px: prefs.code_font_size_px,
        terminal_font_size_px: prefs.terminal_font_size_px,
        max_conversation_width_px: prefs.max_conversation_width_px,
        diff_word_wrap: prefs.diff_word_wrap,
        collapse_test_files_by_default: Some(prefs.collapse_test_files_by_default),
        sidebar_sort_mode: prefs.sidebar_sort_mode,
        vim_composer_mode: prefs.vim_composer_mode,
        auto_compact_enabled: prefs.auto_compact_enabled,
        desktop_notifications_enabled: prefs.desktop_notifications_enabled,
        sound_chime_enabled: prefs.sound_chime_enabled,
        enforce_dangerous_command_guard: prefs.enforce_dangerous_command_guard,
        dlp_guard_enabled: prefs.dlp_guard_enabled,
        dlp_custom_patterns: prefs.dlp_custom_patterns.clone(),
        keybinding_overrides: prefs.keybinding_overrides.clone(),
        personality: prefs.personality,
        custom_personality_note: prefs.custom_personality_note.clone(),
        max_agent_iterations: prefs.max_agent_iterations,
        window_capture_destination: Some(prefs.window_capture_destination),
        review_delivery_detached: Some(prefs.review_delivery_detached),
        approval_rules: approval_rules.to_vec(),
        automations: automations.to_vec(),
    };
    Ok(serde_json::to_string_pretty(&bundle)?)
}

pub fn apply_safe_settings_bundle_json(
    raw_json: &str,
    prefs: &mut Preferences,
    automations: &mut Vec<Automation>,
    approval_rules: &mut Vec<cnx_runtime::ApprovalRule>,
) -> anyhow::Result<usize> {
    let bundle: DesktopSettingsBundle = serde_json::from_str(raw_json)
        .map_err(|err| anyhow::anyhow!("Invalid settings bundle JSON: {err}"))?;
    if let Some(dest) = bundle.window_capture_destination {
        prefs.window_capture_destination = dest;
    }
    if let Some(detached) = bundle.review_delivery_detached {
        prefs.review_delivery_detached = detached;
    }
    prefs.language = bundle.language;
    prefs.theme = bundle.theme;
    if bundle.ui_font_size_px > 0 {
        prefs.ui_font_size_px = bundle.ui_font_size_px.clamp(12, 20);
    }
    if bundle.code_font_size_px > 0 {
        prefs.code_font_size_px = bundle.code_font_size_px.clamp(11, 20);
    }
    if bundle.terminal_font_size_px > 0 {
        prefs.terminal_font_size_px = bundle.terminal_font_size_px.clamp(11, 20);
    }
    prefs.max_conversation_width_px = bundle.max_conversation_width_px;
    prefs.diff_word_wrap = bundle.diff_word_wrap;
    if let Some(collapse_tests) = bundle.collapse_test_files_by_default {
        prefs.collapse_test_files_by_default = collapse_tests;
    }
    prefs.sidebar_sort_mode = bundle.sidebar_sort_mode;
    prefs.vim_composer_mode = bundle.vim_composer_mode;
    prefs.auto_compact_enabled = bundle.auto_compact_enabled;
    prefs.desktop_notifications_enabled = bundle.desktop_notifications_enabled;
    prefs.sound_chime_enabled = bundle.sound_chime_enabled;
    prefs.enforce_dangerous_command_guard = bundle.enforce_dangerous_command_guard;
    prefs.dlp_guard_enabled = bundle.dlp_guard_enabled;
    prefs.dlp_custom_patterns = bundle.dlp_custom_patterns;
    prefs.keybinding_overrides = bundle.keybinding_overrides;
    prefs.personality = bundle.personality;
    prefs.custom_personality_note = bundle.custom_personality_note;
    prefs.max_agent_iterations = if bundle.max_agent_iterations == 0 {
        0
    } else {
        bundle.max_agent_iterations.clamp(5, 500)
    };
    let mut imported_items = 0usize;
    for mut auto in bundle.automations {
        if auto.id.trim().is_empty() {
            auto.id = new_id();
        }
        if !automations.iter().any(|cur| cur.id == auto.id) {
            automations.push(auto);
            imported_items += 1;
        }
    }
    for rule in bundle.approval_rules {
        if !approval_rules.contains(&rule) {
            approval_rules.push(rule);
            imported_items += 1;
        }
    }
    Ok(imported_items)
}

pub fn toggle_pinned_message_id(
    map: &mut HashMap<String, Vec<String>>,
    session_id: &str,
    message_id: &str,
) -> bool {
    let entry = map.entry(session_id.to_string()).or_default();
    if let Some(pos) = entry.iter().position(|id| id == message_id) {
        entry.remove(pos);
        if entry.is_empty() {
            map.remove(session_id);
        }
        false
    } else {
        entry.push(message_id.to_string());
        true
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
#[derive(Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ProjectOverrides {
    pub model: Option<String>,
    pub reasoning_effort: Option<cnx_runtime::ReasoningEffort>,
    pub policy_profile: Option<PolicyProfile>,
    pub sandbox_mode: Option<cnx_runtime::SandboxMode>,
    #[serde(default)]
    pub direct_remote_override: Option<cnx_runtime::DirectRemoteConfig>,
    #[serde(default)]
    pub additional_workspaces: Vec<String>,
    #[serde(default)]
    pub pinned_files: Vec<String>,
    #[serde(default)]
    pub codex_source_roots: Vec<String>,
}

#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RecentReviewedPr {
    pub workspace_key: String,
    pub number: u64,
    pub title: String,
    pub head_ref: String,
    pub base_ref: String,
    pub url: String,
    pub visited_at: u64,
}

pub fn record_recent_reviewed_pr(list: &mut Vec<RecentReviewedPr>, entry: RecentReviewedPr) {
    if entry.number == 0 || entry.workspace_key.trim().is_empty() {
        return;
    }
    list.retain(|existing| {
        !(existing.number == entry.number && existing.workspace_key == entry.workspace_key)
    });
    list.insert(0, entry);
    if list.len() > 24 {
        list.truncate(24);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_reviewed_prs_deduplicates_mru_and_caps_len() {
        let mut list = Vec::new();
        for idx in 1..=26u64 {
            record_recent_reviewed_pr(
                &mut list,
                RecentReviewedPr {
                    workspace_key: "/repo/a".into(),
                    number: idx,
                    title: format!("PR #{idx}"),
                    head_ref: format!("feat/{idx}"),
                    base_ref: "main".into(),
                    url: String::new(),
                    visited_at: idx,
                },
            );
        }
        assert_eq!(list.len(), 24);
        assert_eq!(list[0].number, 26);

        record_recent_reviewed_pr(
            &mut list,
            RecentReviewedPr {
                workspace_key: "/repo/a".into(),
                number: 10,
                title: "PR #10 updated".into(),
                head_ref: "feat/10".into(),
                base_ref: "main".into(),
                url: String::new(),
                visited_at: 99,
            },
        );
        assert_eq!(list.len(), 24);
        assert_eq!(list[0].number, 10);
        assert_eq!(list[0].title, "PR #10 updated");
    }

    #[test]
    fn max_agent_iterations_defaults_to_unlimited_and_migrates_legacy_fifteen() {
        assert_eq!(Preferences::default().max_agent_iterations, 0);

        let empty: Preferences = serde_json::from_str("{}").expect("empty json");
        assert_eq!(empty.max_agent_iterations, 0);

        let legacy: Preferences =
            serde_json::from_str(r#"{"max_agent_iterations": 15}"#).expect("legacy 15");
        assert_eq!(legacy.max_agent_iterations, 0);

        let unlimited: Preferences =
            serde_json::from_str(r#"{"max_agent_iterations": 0}"#).expect("explicit 0");
        assert_eq!(unlimited.max_agent_iterations, 0);

        let explicit_cap: Preferences =
            serde_json::from_str(r#"{"max_agent_iterations": 50}"#).expect("explicit 50");
        assert_eq!(explicit_cap.max_agent_iterations, 50);
    }

    #[test]
    fn persisted_workspace_workbench_layout_roundtrips_splits_pins_and_detach_flags() {
        let layout = PersistedWorkspaceWorkbenchLayout {
            review_visible: true,
            side_pane_detached: true,
            right_panel_tab_key: "files".into(),
            terminal_visible: true,
            terminal_detached: false,
            terminal_tools_drawer_open: false,
            active_terminal_workspace_index: 0,
            terminal_workspaces: vec![PersistedTerminalWorkspaceLayout {
                root: PersistedTerminalSplitLayout::Split {
                    axis: PersistedSplitAxis::Horizontal,
                    ratio: 0.38,
                    first: Box::new(PersistedTerminalSplitLayout::Pane {
                        cwd: Some("/repo/crates".into()),
                    }),
                    second: Box::new(PersistedTerminalSplitLayout::Split {
                        axis: PersistedSplitAxis::Vertical,
                        ratio: 0.62,
                        first: Box::new(PersistedTerminalSplitLayout::Pane { cwd: None }),
                        second: Box::new(PersistedTerminalSplitLayout::Pane { cwd: None }),
                    }),
                },
                focused_leaf_index: 2,
            }],
            pinned_inspector_tabs: vec![
                PersistedPinnedInspectorTab {
                    id: "pin-1".into(),
                    label: "workbench.rs:42".into(),
                    target: PersistedPinnedInspectorTarget::File {
                        rel_path: "src/workbench.rs".into(),
                        line: Some(42),
                    },
                },
                PersistedPinnedInspectorTab {
                    id: "pin-2".into(),
                    label: "Trajectory".into(),
                    target: PersistedPinnedInspectorTarget::Trajectory { role_filter: 3 },
                },
            ],
            active_pinned_tab_id: Some("pin-1".into()),
        };
        let mut prefs = Preferences::default();
        prefs
            .workspace_workbench_layouts
            .insert("/repo".into(), layout.clone());
        let encoded = serde_json::to_string(&prefs).expect("encode prefs");
        let decoded: Preferences = serde_json::from_str(&encoded).expect("decode prefs");
        assert_eq!(
            decoded.workspace_workbench_layouts.get("/repo"),
            Some(&layout)
        );
    }

    #[test]
    fn window_capture_destination_sixty_second_rule_and_review_routing_roundtrip() {
        assert!(!WindowCaptureDestination::Automatic.resolve_to_new_thread(Some(0)));
        assert!(!WindowCaptureDestination::Automatic.resolve_to_new_thread(Some(60)));
        assert!(WindowCaptureDestination::Automatic.resolve_to_new_thread(Some(61)));
        assert!(WindowCaptureDestination::Automatic.resolve_to_new_thread(None));
        assert!(!WindowCaptureDestination::CurrentThread.resolve_to_new_thread(Some(999)));
        assert!(WindowCaptureDestination::NewThread.resolve_to_new_thread(Some(5)));

        let mut prefs = Preferences {
            window_capture_destination: WindowCaptureDestination::NewThread,
            review_delivery_detached: true,
            ..Preferences::default()
        };
        prefs.model_routing.review_model = "review-specialist-v1".into();
        let bundle_json = export_safe_settings_bundle_json(&prefs, &[], &[]).unwrap();
        let mut imported = Preferences::default();
        apply_safe_settings_bundle_json(
            &bundle_json,
            &mut imported,
            &mut Vec::new(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(
            imported.window_capture_destination,
            WindowCaptureDestination::NewThread
        );
        assert!(imported.review_delivery_detached);

        let encoded = serde_json::to_string(&prefs).unwrap();
        let decoded: Preferences = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.model_routing.review_model, "review-specialist-v1");
        assert!(decoded.review_delivery_detached);
    }

    #[test]
    fn default_preferences_do_not_seed_sensenova_placeholder_model() {
        assert!(
            !crate::DEFAULT_MODELS
                .iter()
                .any(|(_, id)| id.starts_with("sensenova")),
            "DEFAULT_MODELS must remain vendor-neutral without SenseNova placeholders"
        );
        let prefs = Preferences::default();
        assert!(!prefs.model.starts_with("sensenova"));
    }

    #[test]
    fn onboarding_expert_mode_and_im_bot_preferences_roundtrip() {
        let defaults = Preferences::default();
        assert!(!defaults.onboarding_completed);
        assert!(!defaults.settings_expert_mode);
        assert!(!defaults.bg_automation_daemon_enabled);
        assert!(!defaults.im_bots.enabled);

        let mut prefs = Preferences {
            onboarding_completed: true,
            settings_expert_mode: true,
            bg_automation_daemon_enabled: true,
            ..Preferences::default()
        };
        prefs.im_bots.enabled = true;
        prefs.im_bots.telegram.enabled = true;
        prefs.im_bots.telegram.bot_token = "12345:test-token".into();
        prefs.im_bots.allowed_workspaces = vec!["/repo/alpha".into()];

        let raw = serde_json::to_string(&prefs).unwrap();
        let restored: Preferences = serde_json::from_str(&raw).unwrap();
        assert!(restored.onboarding_completed);
        assert!(restored.settings_expert_mode);
        assert!(restored.bg_automation_daemon_enabled);
        assert!(restored.im_bots.enabled);
        assert_eq!(restored.im_bots.telegram.bot_token, "12345:test-token");
        assert_eq!(
            restored.im_bots.allowed_workspaces,
            vec!["/repo/alpha".to_string()]
        );
    }
}
