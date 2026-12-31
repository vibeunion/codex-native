//! Pure-leaf settings section navigation taxonomy, provider selection models,
//! engine/theme/auth choice formatters, responsive rail breakpoints, and local usage rollup.

use cnx_app::i18n::Language;
use cnx_desktop_kernel::theme::ThemePreference;
use cnx_runtime::{auth::AuthProvider, EngineKind, Message, Session};
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::gpui::{px, Pixels, SharedString};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum SettingsSection {
    #[default]
    General,
    Appearance,
    Providers,
    AgentConfig,
    AgentCapabilities,
    Memory,
    Subagents,
    Skills,
    Shortcuts,
    Activity,
}

impl SettingsSection {
    pub fn key(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Providers => "providers",
            Self::AgentConfig => "agentconfig",
            Self::AgentCapabilities => "agent-capabilities",
            Self::Memory => "memory",
            Self::Subagents => "subagents",
            Self::Skills => "skills",
            Self::Shortcuts => "shortcuts",
            Self::Activity => "activity",
        }
    }

    pub fn label(self, language: Language) -> &'static str {
        match (self, language) {
            (Self::General, Language::Chinese) => "常规",
            (Self::Appearance, Language::Chinese) => "外观",
            (Self::Providers, Language::Chinese) => "模型与账号",
            (Self::AgentConfig, Language::Chinese) => "高级与同步",
            (Self::AgentCapabilities, Language::Chinese) => "环境与扩展",
            (Self::Memory, Language::Chinese) => "记忆与迁移",
            (Self::Subagents, Language::Chinese) => "多代理与指令",
            (Self::Skills, Language::Chinese) => "技能",
            (Self::Shortcuts, Language::Chinese) => "快捷键",
            (Self::Activity, Language::Chinese) => "用量与统计",
            (Self::General, _) => "General",
            (Self::Appearance, _) => "Appearance",
            (Self::Providers, _) => "Models & Accounts",
            (Self::AgentConfig, _) => "Advanced & Sync",
            (Self::AgentCapabilities, _) => "Environments & MCP",
            (Self::Memory, _) => "Memory & Migration",
            (Self::Subagents, _) => "Agents & Prompts",
            (Self::Skills, _) => "Skills",
            (Self::Shortcuts, _) => "Shortcuts",
            (Self::Activity, _) => "Usage & Analytics",
        }
    }

    pub fn subtitle(self, language: Language) -> &'static str {
        match (self, language) {
            (Self::General, Language::Chinese) => {
                "管理界面语言、默认工作模式、沙箱执行边界、通知提示与本地离线语音。"
            }
            (Self::Appearance, Language::Chinese) => {
                "统一配置浅色与深色主题、界面与代码终端三轨字号、阅读列宽及动效偏好。"
            }
            (Self::Providers, Language::Chinese) => {
                "连接 API 渠道与 OAuth 账号池，管理可用模型目录、连通性探测与智能路由。"
            }
            (Self::Shortcuts, Language::Chinese) => {
                "查看与自定义全局键盘快捷键、内置终端默认 Shell 及面板焦点切换。"
            }
            (Self::AgentCapabilities, Language::Chinese) => {
                "管理 MCP 扩展服务、命令审批护栏、DLP 脱敏与工作区配置。"
            }
            (Self::Memory, Language::Chinese) => {
                "查看、搜索、编辑与删除智能体自动提炼的本地记忆，或从其他工具迁移配置与历史。"
            }
            (Self::Skills, Language::Chinese) => {
                "启用、编辑或从社区仓库安装 SKILL.md 领域技能包。"
            }
            (Self::Subagents, Language::Chinese) => {
                "配置智能体回复风格、AGENTS.md 指令规范与多角色子智能体编排。"
            }
            (Self::Activity, Language::Chinese) => {
                "查看 Token 活跃热力图、模型调用占比、预算限额预警与工具审计日志。"
            }
            (Self::AgentConfig, Language::Chinese) => {
                "配置网络与 GitHub 代理、加密 Gist 云同步、SSH/容器远程沙箱及手机协同。"
            }
            (Self::General, _) => {
                "Configure interface language, workbench defaults, sandbox boundaries, notifications, and offline voice."
            }
            (Self::Appearance, _) => {
                "Customize theme mode, UI/code/terminal font scales, conversation width, and motion preferences."
            }
            (Self::Providers, _) => {
                "Manage API channels, OAuth account pools, model catalogs, health probes, and task routing."
            }
            (Self::Shortcuts, _) => {
                "Customize global keyboard shortcuts, integrated terminal shell, and panel focus bindings."
            }
            (Self::AgentCapabilities, _) => {
                "Configure MCP servers, approval guardrails, secret DLP, and workspace configs."
            }
            (Self::Memory, _) => {
                "Inspect, search, edit, or delete local agent memories, and import configs from other tools."
            }
            (Self::Skills, _) => {
                "Enable, author, or import SKILL.md domain skill packages."
            }
            (Self::Subagents, _) => {
                "Tune assistant personality, AGENTS.md instructions, and parallel subagent profiles."
            }
            (Self::Activity, _) => {
                "Inspect token activity heatmaps, model distribution, spend caps, and tool audit logs."
            }
            (Self::AgentConfig, _) => {
                "Configure network proxies, encrypted Gist sync, remote SSH/container sandboxes, and mobile pairing."
            }
        }
    }

    pub fn icon(self) -> Glyph {
        match self {
            Self::General => Glyph::Settings2,
            Self::Appearance => Glyph::Palette,
            Self::Providers => Glyph::SlidersHorizontal,
            Self::AgentConfig => Glyph::FileKey,
            Self::AgentCapabilities => Glyph::Package,
            Self::Memory => Glyph::BookOpen,
            Self::Subagents => Glyph::Bot,
            Self::Skills => Glyph::WandSparkles,
            Self::Shortcuts => Glyph::Keyboard,
            Self::Activity => Glyph::ChartColumn,
        }
    }

    pub const fn is_essential(self) -> bool {
        matches!(
            self,
            Self::General | Self::Appearance | Self::Providers | Self::Shortcuts | Self::Skills
        )
    }
}

/// Unified ZCode-aligned 9-section desktop settings navigation groups.
pub fn settings_nav_groups() -> [(&'static str, &'static [SettingsSection]); 3] {
    [
        (
            "basics",
            &[
                SettingsSection::General,
                SettingsSection::Appearance,
                SettingsSection::Providers,
                SettingsSection::Shortcuts,
            ],
        ),
        (
            "agent-capabilities",
            &[
                SettingsSection::AgentCapabilities,
                SettingsSection::Memory,
                SettingsSection::Skills,
                SettingsSection::Subagents,
            ],
        ),
        (
            "data-and-stats",
            &[SettingsSection::Activity, SettingsSection::AgentConfig],
        ),
    ]
}

pub fn section_from_key(key: Option<&str>) -> SettingsSection {
    match key {
        Some("appearance") => SettingsSection::Appearance,
        Some("providers") => SettingsSection::Providers,
        Some("agentconfig") => SettingsSection::AgentConfig,
        Some("agent-capabilities") => SettingsSection::AgentCapabilities,
        Some("memory") => SettingsSection::Memory,
        Some("subagents") => SettingsSection::Subagents,
        Some("skills") => SettingsSection::Skills,
        // Automations is a primary workbench surface, so migrate older persisted selections
        // to the capabilities landing page.
        Some("automations") => SettingsSection::AgentCapabilities,
        Some("shortcuts") => SettingsSection::Shortcuts,
        Some("activity") => SettingsSection::Activity,
        _ => SettingsSection::General,
    }
}

pub fn settings_uses_stacked_top_rail(viewport_width: Pixels) -> bool {
    viewport_width < px(560.)
}

pub const fn settings_compact_rail_width(is_macos: bool) -> f32 {
    if is_macos {
        80.
    } else {
        68.
    }
}

pub fn theme_labels(language: Language) -> Vec<SharedString> {
    let text = language.text();
    vec![
        text.theme_light.into(),
        text.theme_dark.into(),
        text.theme_auto.into(),
    ]
}

pub fn theme_index(theme: ThemePreference) -> usize {
    match theme {
        ThemePreference::Light => 0,
        ThemePreference::Dark => 1,
        ThemePreference::Auto => 2,
    }
}

#[allow(clippy::vec_init_then_push)]
pub fn engine_labels(language: Language) -> Vec<SharedString> {
    let mut labels = Vec::with_capacity(2);
    #[cfg(feature = "codex-harness")]
    labels.push(match language {
        Language::Chinese => "Codex 双擎主备（默认）".into(),
        Language::English => "Codex Dual-Engine (Default)".into(),
    });
    #[cfg(feature = "cnx-native")]
    labels.push(match language {
        Language::Chinese => "Pi 自由模式（内置内核）".into(),
        Language::English => "Pi Native (Built-in)".into(),
    });
    labels
}

pub fn engine_switch_available() -> bool {
    cfg!(all(feature = "codex-harness", feature = "cnx-native"))
}

pub fn engine_index(engine: EngineKind) -> usize {
    match engine {
        EngineKind::CodexCompatible => 0,
        EngineKind::PiNative => {
            usize::from(cfg!(all(feature = "codex-harness", feature = "cnx-native")))
        }
    }
}

pub const ACCOUNT_OAUTH_LABEL: &str = "Provider OAuth";

pub fn auth_provider_labels(language: Language) -> Vec<SharedString> {
    match language {
        Language::Chinese => vec![
            "API Key".into(),
            "ChatGPT OAuth".into(),
            "DeepSeek OAuth".into(),
            ACCOUNT_OAUTH_LABEL.into(),
            "Native OAuth".into(),
            "自定义 OAuth".into(),
        ],
        Language::English => vec![
            "API key".into(),
            "ChatGPT OAuth".into(),
            "DeepSeek OAuth".into(),
            ACCOUNT_OAUTH_LABEL.into(),
            "Native OAuth".into(),
            "Custom OAuth".into(),
        ],
    }
}

pub fn auth_provider_index(provider: Option<AuthProvider>) -> usize {
    match provider {
        None => 0,
        Some(AuthProvider::ChatGpt) => 1,
        Some(AuthProvider::DeepSeek) => 2,
        Some(AuthProvider::Provider) => 3,
        Some(AuthProvider::Pi) => 4,
        Some(AuthProvider::Custom) => 5,
        Some(
            AuthProvider::Anthropic
            | AuthProvider::Gemini
            | AuthProvider::AzureOpenAi
            | AuthProvider::AwsBedrock,
        ) => 0,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum ProviderNavSelection {
    #[default]
    AddTemplatePicker,
    Channel(String),
    OAuthPool(AuthProvider),
    LocalDiscovery,
    CodexSync,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ModelStatusFilter {
    #[default]
    All,
    EnabledOnly,
    DisabledOnly,
}

pub fn oauth_only_provider_labels(language: Language) -> Vec<SharedString> {
    match language {
        Language::Chinese => vec![
            "ChatGPT OAuth".into(),
            "DeepSeek OAuth".into(),
            ACCOUNT_OAUTH_LABEL.into(),
            "Native OAuth".into(),
            "自定义 OAuth".into(),
        ],
        Language::English => vec![
            "ChatGPT OAuth".into(),
            "DeepSeek OAuth".into(),
            ACCOUNT_OAUTH_LABEL.into(),
            "Native OAuth".into(),
            "Custom OAuth".into(),
        ],
    }
}

pub fn provider_display_name(provider: AuthProvider) -> &'static str {
    match provider {
        AuthProvider::ChatGpt => "ChatGPT",
        AuthProvider::DeepSeek => "DeepSeek",
        AuthProvider::Anthropic => "Anthropic",
        AuthProvider::Gemini => "Gemini",
        AuthProvider::AzureOpenAi => "Azure OpenAI",
        AuthProvider::AwsBedrock => "AWS Bedrock",
        AuthProvider::Provider => "Provider",
        AuthProvider::Pi => "Native OAuth",
        AuthProvider::Custom => "Custom OAuth",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    Primary(&'static str),
    PrimaryShift(&'static str),
    PrimaryAlt(&'static str),
    PrimaryAltShift(&'static str),
    EmergencyAbort,
    Escape,
}

impl Shortcut {
    pub fn parts(self, apple: bool) -> Vec<&'static str> {
        match (self, apple) {
            (Self::Primary(key), true) => vec!["⌘", key],
            (Self::Primary(key), false) => vec!["Ctrl", key],
            (Self::PrimaryShift(key), true) => vec!["⇧", "⌘", key],
            (Self::PrimaryShift(key), false) => vec!["Ctrl", "Shift", key],
            (Self::PrimaryAlt(key), true) => vec!["⌥", "⌘", key],
            (Self::PrimaryAlt(key), false) => vec!["Ctrl", "Alt", key],
            (Self::PrimaryAltShift(key), true) => vec!["⌥", "⇧", "⌘", key],
            (Self::PrimaryAltShift(key), false) => vec!["Ctrl", "Alt", "Shift", key],
            (Self::EmergencyAbort, true) => vec!["⇧", "⌘", "Esc"],
            (Self::EmergencyAbort, false) => vec!["Ctrl", "Alt", "Esc"],
            (Self::Escape, _) => vec!["Esc"],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalUsage {
    pub tokens: usize,
    pub tool_calls: usize,
    pub sessions: usize,
}

pub fn session_tool_calls(messages: &[Message]) -> usize {
    let mut finished = HashSet::new();
    let mut count = 0usize;
    for message in messages {
        if let Some(result) = &message.tool_result {
            finished.insert(result.tool_call_id.clone());
            count += 1;
        }
    }
    for message in messages {
        if let Some(calls) = &message.tool_calls {
            count += calls
                .iter()
                .filter(|call| !finished.contains(&call.id))
                .count();
        }
    }
    count
}

pub fn local_usage<'a>(
    sessions: &HashMap<String, Session>,
    active: &Session,
    stored_tokens: impl IntoIterator<Item = (&'a str, usize)>,
    active_tokens: usize,
) -> LocalUsage {
    let mut tokens = active_tokens;
    for (id, count) in stored_tokens {
        if id != active.id {
            tokens = tokens.saturating_add(count);
        }
    }
    let mut tool_calls = session_tool_calls(&active.messages);
    let mut session_count = 1usize;
    for (id, session) in sessions {
        if id == &active.id {
            continue;
        }
        session_count += 1;
        tool_calls += session_tool_calls(&session.messages);
    }
    LocalUsage {
        tokens,
        tool_calls,
        sessions: session_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_options_keep_light_dark_auto_order() {
        assert_eq!(
            theme_labels(Language::English),
            vec![
                SharedString::from("Light"),
                SharedString::from("Dark"),
                SharedString::from("System"),
            ]
        );
        assert_eq!(theme_index(ThemePreference::Light), 0);
        assert_eq!(theme_index(ThemePreference::Dark), 1);
        assert_eq!(theme_index(ThemePreference::Auto), 2);
    }

    #[test]
    fn engine_options_follow_the_compiled_runtime_set() {
        let labels = engine_labels(Language::English);
        let expected = usize::from(cfg!(feature = "codex-harness"))
            + usize::from(cfg!(feature = "cnx-native"));
        assert_eq!(labels.len(), expected);
        assert_eq!(
            engine_switch_available(),
            cfg!(all(feature = "codex-harness", feature = "cnx-native"))
        );
        assert_eq!(engine_index(EngineKind::CodexCompatible), 0);
        assert_eq!(
            engine_index(EngineKind::PiNative),
            usize::from(cfg!(all(feature = "codex-harness", feature = "cnx-native")))
        );
    }

    #[test]
    fn settings_navigation_follows_the_reference_group_order() {
        let groups = settings_nav_groups();
        assert_eq!(
            groups[0],
            (
                "basics",
                &[
                    SettingsSection::General,
                    SettingsSection::Appearance,
                    SettingsSection::Providers,
                    SettingsSection::Shortcuts
                ][..]
            )
        );
        assert_eq!(
            groups[1],
            (
                "agent-capabilities",
                &[
                    SettingsSection::AgentCapabilities,
                    SettingsSection::Memory,
                    SettingsSection::Skills,
                    SettingsSection::Subagents
                ][..]
            )
        );
        assert_eq!(
            groups[2],
            (
                "data-and-stats",
                &[SettingsSection::Activity, SettingsSection::AgentConfig][..]
            )
        );
        let total_nav_items: usize = groups.iter().map(|(_, s)| s.len()).sum();
        assert_eq!(total_nav_items, 10);
        assert!(groups
            .iter()
            .any(|(_, sections)| sections.contains(&SettingsSection::AgentCapabilities)));
    }

    #[test]
    fn settings_sections_round_trip_and_unknown_values_fall_back() {
        let sections = [
            SettingsSection::General,
            SettingsSection::Appearance,
            SettingsSection::Providers,
            SettingsSection::AgentConfig,
            SettingsSection::AgentCapabilities,
            SettingsSection::Memory,
            SettingsSection::Subagents,
            SettingsSection::Skills,
            SettingsSection::Shortcuts,
            SettingsSection::Activity,
        ];
        for section in sections {
            assert_eq!(section_from_key(Some(section.key())), section);
        }
        assert_eq!(section_from_key(None), SettingsSection::General);
        assert_eq!(
            section_from_key(Some("removed-section")),
            SettingsSection::General
        );
        assert_eq!(
            section_from_key(Some("automations")),
            SettingsSection::AgentCapabilities
        );
    }

    #[test]
    fn settings_responsive_rail_clamps_down_to_480x600_and_clears_macos_traffic_lights() {
        assert!(settings_uses_stacked_top_rail(px(480.)));
        assert!(settings_uses_stacked_top_rail(px(559.)));
        assert!(!settings_uses_stacked_top_rail(px(560.)));
        assert!(settings_compact_rail_width(true) >= 78.0);
        assert_eq!(settings_compact_rail_width(false), 68.0);
    }

    #[test]
    fn local_usage_uses_live_tokens_and_does_not_double_count_finished_tools() {
        let mut active = Session::new("active", "Active");
        let mut finished = Message::assistant("run");
        finished.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: "call-1".into(),
            name: "bash".into(),
            arguments: serde_json::Value::Null,
        }]);
        active.messages.push(finished);
        active
            .messages
            .push(Message::tool_result("call-1", "bash", "ok", false));
        let mut pending = Message::assistant("pending");
        pending.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: "call-2".into(),
            name: "read".into(),
            arguments: serde_json::Value::Null,
        }]);
        active.messages.push(pending);

        let mut other = Session::new("other", "Other");
        other
            .messages
            .push(Message::tool_result("call-9", "bash", "done", false));

        let mut sessions = HashMap::new();
        sessions.insert(other.id.clone(), other);
        let mut stored = HashMap::new();
        stored.insert("active".to_string(), 10usize);
        stored.insert("other".to_string(), 5usize);

        let usage = local_usage(
            &sessions,
            &active,
            stored.iter().map(|(id, tokens)| (id.as_str(), *tokens)),
            40,
        );
        assert_eq!(usage.tokens, 45);
        assert_eq!(usage.sessions, 2);
        assert_eq!(usage.tool_calls, 3);
        assert_eq!(session_tool_calls(&active.messages), 2);

        let only_active = local_usage(&HashMap::new(), &active, std::iter::empty(), 0);
        assert_eq!(only_active.sessions, 1);
        assert_eq!(only_active.tokens, 0);
        assert_eq!(only_active.tool_calls, 2);
    }
}
