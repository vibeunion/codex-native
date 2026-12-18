use super::*;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::button::{Button, ButtonVariants};

extern crate gpui_kit as gpui;

gpui_kit::actions!(
    application,
    [
        NewTask,
        ToggleSidebar,
        ToggleSearch,
        Settings,
        Dismiss,
        FocusComposer,
        ToggleConversationOnly,
        ToggleReview,
        ToggleBrowserPreview,
        ToggleTerminal,
        ToggleDetachTerminal,
        ToggleDetachReview,
        FocusNextIsland,
        FocusPrevIsland,
        EmergencyStop,
        PasteImage,
        TogglePlanMode,
        FindInThread,
        ToggleShortcutsModal,
        TogglePromptHistorySearch,
        ToggleQuickAsk,
        ToggleActivityView,
        CycleModelQuick,
        OpenProjectPicker,
        EditPromptExternal,
        ZoomIn,
        ZoomOut,
        ZoomReset
    ]
);

#[cfg(target_os = "macos")]
macro_rules! primary_key {
    ($suffix:literal) => {
        concat!("cmd-", $suffix)
    };
}

#[cfg(not(target_os = "macos"))]
macro_rules! primary_key {
    ($suffix:literal) => {
        concat!("ctrl-", $suffix)
    };
}

pub(crate) use primary_key;

pub(crate) const fn default_detach_terminal_combo() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd-alt-j"
    } else {
        "ctrl-alt-j"
    }
}

pub(crate) const fn default_detach_review_combo() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd-alt-shift-d"
    } else {
        "ctrl-alt-shift-d"
    }
}

pub(crate) const fn default_focus_next_island_combo() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd-alt-]"
    } else {
        "ctrl-alt-]"
    }
}

pub(crate) const fn default_focus_prev_island_combo() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd-alt-["
    } else {
        "ctrl-alt-["
    }
}

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(primary_key!("n"), NewTask, Some("Desktop")),
        KeyBinding::new(primary_key!("b"), ToggleSidebar, Some("Desktop")),
        KeyBinding::new(
            primary_key!("shift-o"),
            ToggleConversationOnly,
            Some("Desktop"),
        ),
        KeyBinding::new("ctrl-x o", ToggleConversationOnly, Some("Desktop")),
        KeyBinding::new(primary_key!("k"), ToggleSearch, Some("Desktop")),
        KeyBinding::new(primary_key!(","), Settings, Some("Desktop")),
        KeyBinding::new(primary_key!("l"), FocusComposer, Some("Desktop")),
        KeyBinding::new("escape", Dismiss, Some("Desktop")),
        KeyBinding::new(primary_key!("shift-d"), ToggleReview, Some("Desktop")),
        KeyBinding::new(
            primary_key!("shift-b"),
            ToggleBrowserPreview,
            Some("Desktop"),
        ),
        KeyBinding::new(primary_key!("j"), ToggleTerminal, Some("Desktop")),
        KeyBinding::new("ctrl-`", ToggleTerminal, Some("Desktop")),
        KeyBinding::new(
            default_detach_terminal_combo(),
            ToggleDetachTerminal,
            Some("Desktop"),
        ),
        KeyBinding::new(
            default_detach_review_combo(),
            ToggleDetachReview,
            Some("Desktop"),
        ),
        KeyBinding::new(
            default_focus_next_island_combo(),
            FocusNextIsland,
            Some("Desktop"),
        ),
        KeyBinding::new("ctrl-f6", FocusNextIsland, Some("Desktop")),
        KeyBinding::new(
            default_focus_prev_island_combo(),
            FocusPrevIsland,
            Some("Desktop"),
        ),
        KeyBinding::new("ctrl-shift-f6", FocusPrevIsland, Some("Desktop")),
        KeyBinding::new(primary_key!("shift-v"), PasteImage, Some("Desktop")),
        KeyBinding::new(primary_key!("shift-p"), TogglePlanMode, Some("Desktop")),
        KeyBinding::new(primary_key!("f"), FindInThread, Some("Desktop")),
        KeyBinding::new(primary_key!("/"), ToggleShortcutsModal, Some("Desktop")),
        KeyBinding::new("ctrl-r", TogglePromptHistorySearch, Some("Desktop")),
        KeyBinding::new("alt-space", ToggleQuickAsk, Some("Desktop")),
        KeyBinding::new(primary_key!("shift-space"), ToggleQuickAsk, Some("Desktop")),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-alt-u"
            } else {
                "ctrl-alt-u"
            },
            ToggleActivityView,
            Some("Desktop"),
        ),
        KeyBinding::new("ctrl-shift-m", CycleModelQuick, Some("Desktop")),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-alt-shift-o"
            } else {
                "ctrl-alt-shift-o"
            },
            OpenProjectPicker,
            Some("Desktop"),
        ),
        KeyBinding::new("ctrl-g", EditPromptExternal, Some("Desktop")),
        KeyBinding::new(primary_key!("="), ZoomIn, Some("Desktop")),
        KeyBinding::new(primary_key!("-"), ZoomOut, Some("Desktop")),
        KeyBinding::new(primary_key!("0"), ZoomReset, Some("Desktop")),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-escape"
            } else {
                "ctrl-alt-escape"
            },
            EmergencyStop,
            Some("Desktop"),
        ),
    ]);
}

pub(crate) fn shortcut_action_choices(chinese: bool) -> [(&'static str, &'static str); 13] {
    if chinese {
        [
            ("new_task", "新任务"),
            ("toggle_sidebar", "显示/隐藏侧栏"),
            ("toggle_search", "搜索任务"),
            ("settings", "设置"),
            ("focus_composer", "聚焦输入框"),
            ("toggle_review", "审查更改"),
            ("toggle_terminal", "命令输出"),
            ("detach_terminal", "撕离/归位终端窗口"),
            ("detach_review", "撕离/归位检视窗口"),
            ("focus_next_island", "切换至下一工作台岛屿"),
            ("focus_prev_island", "切换至上一工作台岛屿"),
            ("paste_image", "粘贴图片"),
            ("toggle_plan_mode", "切换计划模式"),
        ]
    } else {
        [
            ("new_task", "New Task"),
            ("toggle_sidebar", "Toggle Sidebar"),
            ("toggle_search", "Toggle Search"),
            ("settings", "Settings"),
            ("focus_composer", "Focus Composer"),
            ("toggle_review", "Toggle Review"),
            ("toggle_terminal", "Toggle Terminal"),
            ("detach_terminal", "Tear Off / Dock Terminal"),
            ("detach_review", "Tear Off / Dock Inspector"),
            ("focus_next_island", "Focus Next Workbench Island"),
            ("focus_prev_island", "Focus Previous Workbench Island"),
            ("paste_image", "Paste Image"),
            ("toggle_plan_mode", "Toggle Plan Mode"),
        ]
    }
}

pub(crate) fn apply_custom_keybindings(
    overrides: &std::collections::HashMap<String, String>,
    cx: &mut App,
) {
    let mut bindings = Vec::new();
    for (action_key, combo) in overrides {
        let trimmed = combo.trim();
        if trimmed.is_empty() {
            continue;
        }
        let static_combo: &'static str = Box::leak(trimmed.to_string().into_boxed_str());
        match action_key.as_str() {
            "new_task" => bindings.push(KeyBinding::new(static_combo, NewTask, Some("Desktop"))),
            "toggle_sidebar" => bindings.push(KeyBinding::new(
                static_combo,
                ToggleSidebar,
                Some("Desktop"),
            )),
            "toggle_conversation_only" => bindings.push(KeyBinding::new(
                static_combo,
                ToggleConversationOnly,
                Some("Desktop"),
            )),
            "toggle_search" => {
                bindings.push(KeyBinding::new(static_combo, ToggleSearch, Some("Desktop")))
            }
            "settings" => bindings.push(KeyBinding::new(static_combo, Settings, Some("Desktop"))),
            "focus_composer" => bindings.push(KeyBinding::new(
                static_combo,
                FocusComposer,
                Some("Desktop"),
            )),
            "toggle_review" => {
                bindings.push(KeyBinding::new(static_combo, ToggleReview, Some("Desktop")))
            }
            "toggle_terminal" => bindings.push(KeyBinding::new(
                static_combo,
                ToggleTerminal,
                Some("Desktop"),
            )),
            "detach_terminal" => bindings.push(KeyBinding::new(
                static_combo,
                ToggleDetachTerminal,
                Some("Desktop"),
            )),
            "detach_review" => bindings.push(KeyBinding::new(
                static_combo,
                ToggleDetachReview,
                Some("Desktop"),
            )),
            "focus_next_island" => bindings.push(KeyBinding::new(
                static_combo,
                FocusNextIsland,
                Some("Desktop"),
            )),
            "focus_prev_island" => bindings.push(KeyBinding::new(
                static_combo,
                FocusPrevIsland,
                Some("Desktop"),
            )),
            "paste_image" => {
                bindings.push(KeyBinding::new(static_combo, PasteImage, Some("Desktop")))
            }
            "toggle_plan_mode" => bindings.push(KeyBinding::new(
                static_combo,
                TogglePlanMode,
                Some("Desktop"),
            )),
            _ => {}
        }
    }
    if !bindings.is_empty() {
        cx.bind_keys(bindings);
    }
}

pub(crate) fn detect_shortcut_conflict(
    target_action: &str,
    combo: &str,
    overrides: &std::collections::HashMap<String, String>,
) -> Option<String> {
    let normalized = combo.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }
    let defaults: [(&str, &str); 15] = [
        ("new_task", primary_key!("n")),
        ("toggle_sidebar", primary_key!("b")),
        ("toggle_search", primary_key!("k")),
        ("settings", primary_key!(",")),
        ("focus_composer", primary_key!("l")),
        ("dismiss", "escape"),
        ("toggle_review", primary_key!("shift-d")),
        ("toggle_terminal", primary_key!("j")),
        ("detach_terminal", default_detach_terminal_combo()),
        ("detach_review", default_detach_review_combo()),
        ("focus_next_island", default_focus_next_island_combo()),
        ("focus_prev_island", default_focus_prev_island_combo()),
        ("paste_image", primary_key!("shift-v")),
        ("toggle_plan_mode", primary_key!("shift-p")),
        ("find_in_thread", primary_key!("f")),
    ];
    for (action, default_combo) in defaults {
        if action == target_action {
            continue;
        }
        let active = overrides
            .get(action)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(default_combo);
        if active.to_ascii_lowercase() == normalized {
            return Some(action.to_string());
        }
    }
    for (action, custom_combo) in overrides {
        if action == target_action {
            continue;
        }
        if custom_combo.trim().to_ascii_lowercase() == normalized {
            return Some(action.clone());
        }
    }
    None
}

pub(crate) struct AutomationTemplateSpec {
    pub id: &'static str,
    pub name_zh: &'static str,
    pub name_en: &'static str,
    pub prompt_zh: &'static str,
    pub prompt_en: &'static str,
    pub schedule_kind: desktop_state::AutomationScheduleKind,
    pub trigger_kind: desktop_state::AutomationTriggerKind,
    pub minutes: u64,
    pub cron_expr: &'static str,
    pub use_worktree: bool,
}

pub(crate) const BUILTIN_AUTOMATION_TEMPLATES: &[AutomationTemplateSpec] = &[
    AutomationTemplateSpec {
        id: "pr-ci-watch",
        name_zh: "PR CI 红灯自动巡检",
        name_en: "PR CI Failure Triage",
        prompt_zh: "拉取当前失败 PR Check 的日志，在独立 Worktree 中定位根因并提出最小修复方案，先跑通相关单测并总结修改。",
        prompt_en: "Inspect the failed GitHub PR checks log, diagnose root cause in an isolated worktree, prepare a minimal fix, verify tests locally, and summarize.",
        schedule_kind: desktop_state::AutomationScheduleKind::Interval,
        trigger_kind: desktop_state::AutomationTriggerKind::GitHubCiFailed,
        minutes: 15,
        cron_expr: "0 9 * * *",
        use_worktree: true,
    },
    AutomationTemplateSpec {
        id: "pr-review-digest",
        name_zh: "未解决 PR 评审汇总",
        name_en: "Unresolved PR Review Digest",
        prompt_zh: "梳理当前 PR 的最新 Review Comment 与未解决讨论线程，按严重程度给出逐条修改建议和受影响文件清单。",
        prompt_en: "Summarize recent unresolved GitHub PR review comments grouped by severity with concrete action items and affected files.",
        schedule_kind: desktop_state::AutomationScheduleKind::Interval,
        trigger_kind: desktop_state::AutomationTriggerKind::GitHubPrComments,
        minutes: 20,
        cron_expr: "0 9 * * *",
        use_worktree: false,
    },
    AutomationTemplateSpec {
        id: "deps-audit",
        name_zh: "每日依赖与安全巡检",
        name_en: "Daily Dependency & Security Audit",
        prompt_zh: "检查仓库中的 Cargo.toml / package.json / pyproject.toml 过期依赖或已知高危通告，输出只读风险分级报告。",
        prompt_en: "Inspect Cargo.toml / package.json / pyproject.toml for outdated packages or known security advisories and produce a read-only risk summary.",
        schedule_kind: desktop_state::AutomationScheduleKind::Daily,
        trigger_kind: desktop_state::AutomationTriggerKind::Schedule,
        minutes: 1440,
        cron_expr: "0 9 * * *",
        use_worktree: false,
    },
    AutomationTemplateSpec {
        id: "docs-drift",
        name_zh: "每周文档与代码漂移检查",
        name_en: "Weekly Docs vs Code Drift Check",
        prompt_zh: "对比 README.md / AGENTS.md 与近期代码变更，指出过时的命令、路径或配置项，并给出更新补丁建议。",
        prompt_en: "Compare README.md and AGENTS.md against recent commits to flag stale commands, file paths, or configuration flags with suggested updates.",
        schedule_kind: desktop_state::AutomationScheduleKind::Weekly,
        trigger_kind: desktop_state::AutomationTriggerKind::Schedule,
        minutes: 10080,
        cron_expr: "0 10 * * 1",
        use_worktree: false,
    },
    AutomationTemplateSpec {
        id: "weekly-changelog",
        name_zh: "每周提交变更日志生成",
        name_en: "Weekly Commit Changelog",
        prompt_zh: "汇总过去 7 天的 git log 提交历史，按特性、修复与重构分类生成简洁清晰的发布说明草案。",
        prompt_en: "Summarize git commits from the last 7 days grouped into Features, Fixes, and Refactors as a concise release-notes draft.",
        schedule_kind: desktop_state::AutomationScheduleKind::Weekly,
        trigger_kind: desktop_state::AutomationTriggerKind::Schedule,
        minutes: 10080,
        cron_expr: "0 18 * * 5",
        use_worktree: false,
    },
];

pub(crate) fn format_pasted_snippets_block(snippets: &[PastedSnippetChip]) -> String {
    let mut out = String::new();
    for (idx, chip) in snippets.iter().enumerate() {
        if idx > 0 {
            out.push_str("\n\n");
        }
        let kind = if chip.id.starts_with("file-") {
            "Attached file"
        } else if chip.id.starts_with("context-") {
            "Context"
        } else {
            "Pasted text"
        };
        out.push_str(&format!(
            "[{kind}: {} · {} lines · {} bytes]\n```\n{}\n```",
            chip.title, chip.line_count, chip.byte_len, chip.content
        ));
    }
    out
}

pub(crate) fn session_change_sig(s: &Session) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.id.hash(&mut h);
    s.title.hash(&mut h);
    s.created_at.hash(&mut h);
    s.updated_at.hash(&mut h);
    s.messages.len().hash(&mut h);
    std::mem::discriminant(&s.engine).hash(&mut h);
    std::mem::discriminant(&s.source).hash(&mut h);
    s.codex_thread_id.hash(&mut h);
    s.parent_session_id.hash(&mut h);
    s.schema_version.hash(&mut h);
    s.raw_events.len().hash(&mut h);
    s.branch_points.len().hash(&mut h);
    if let Some(bp) = s.branch_points.last() {
        bp.anchor_index.hash(&mut h);
        bp.branches.len().hash(&mut h);
        bp.active_branch.hash(&mut h);
    }
    s.worktree_path.hash(&mut h);
    s.worktree_branch.hash(&mut h);
    s.base_branch.hash(&mut h);
    s.pinned.hash(&mut h);
    s.archived.hash(&mut h);
    s.remote_sandbox_id.hash(&mut h);
    s.remote_sandbox_endpoint.hash(&mut h);
    s.cwd.hash(&mut h);
    s.git_branch.hash(&mut h);
    s.model.hash(&mut h);
    s.model_provider.hash(&mut h);
    s.codex_project_id.hash(&mut h);
    s.widget_states.len().hash(&mut h);
    for idx in [
        0usize,
        s.messages.len() / 2,
        s.messages.len().saturating_sub(1),
    ] {
        if let Some(m) = s.messages.get(idx) {
            idx.hash(&mut h);
            m.id.hash(&mut h);
            m.content.len().hash(&mut h);
            m.reasoning.as_ref().map(|r| r.len()).hash(&mut h);
            m.tool_calls.as_ref().map(|c| c.len()).hash(&mut h);
            m.tool_result
                .as_ref()
                .map(|r| (&r.tool_call_id, r.output.len(), r.is_error))
                .hash(&mut h);
            m.timestamp.hash(&mut h);
        }
    }
    h.finish()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub(crate) enum SettingsSection {
    #[default]
    General,
    Appearance,
    Providers,
    AgentConfig,
    AgentCapabilities,
    Subagents,
    Skills,
    Shortcuts,
    Activity,
}

impl SettingsSection {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Providers => "providers",
            Self::AgentConfig => "agentconfig",
            Self::AgentCapabilities => "agent-capabilities",
            Self::Subagents => "subagents",
            Self::Skills => "skills",
            Self::Shortcuts => "shortcuts",
            Self::Activity => "activity",
        }
    }

    pub(crate) fn label(self, language: Language) -> &'static str {
        match (self, language) {
            (Self::General, Language::Chinese) => "常规与外观",
            (Self::Appearance, Language::Chinese) => "外观",
            (Self::Providers, Language::Chinese) => "模型与账号",
            (Self::AgentConfig, Language::Chinese) => "高级与同步",
            (Self::AgentCapabilities, Language::Chinese) => "环境与扩展",
            (Self::Subagents, Language::Chinese) => "多代理与指令",
            (Self::Skills, Language::Chinese) => "技能",
            (Self::Shortcuts, Language::Chinese) => "快捷键",
            (Self::Activity, Language::Chinese) => "用量与同步",
            (Self::General, _) => "General",
            (Self::Appearance, _) => "Appearance",
            (Self::Providers, _) => "Models & Accounts",
            (Self::AgentConfig, _) => "Advanced & Sync",
            (Self::AgentCapabilities, _) => "Environments & MCP",
            (Self::Subagents, _) => "Agents & Prompts",
            (Self::Skills, _) => "Skills",
            (Self::Shortcuts, _) => "Shortcuts",
            (Self::Activity, _) => "Usage & Sync",
        }
    }

    pub(crate) fn icon(self) -> Glyph {
        match self {
            Self::General => Glyph::Settings2,
            Self::Appearance => Glyph::Palette,
            Self::Providers => Glyph::Package,
            Self::AgentConfig => Glyph::FileKey,
            Self::AgentCapabilities => Glyph::Package,
            Self::Subagents => Glyph::Bot,
            Self::Skills => Glyph::WandSparkles,
            Self::Shortcuts => Glyph::Keyboard,
            Self::Activity => Glyph::ChartColumn,
        }
    }
}

/// Consolidated 6-item official Codex Desktop settings navigation.
pub(crate) fn settings_nav_groups() -> [(&'static str, &'static [SettingsSection]); 3] {
    [
        (
            "basics",
            &[
                SettingsSection::General,
                SettingsSection::Providers,
                SettingsSection::Shortcuts,
            ],
        ),
        (
            "agent-capabilities",
            &[
                SettingsSection::AgentCapabilities,
                SettingsSection::Subagents,
            ],
        ),
        ("data-and-stats", &[SettingsSection::Activity]),
    ]
}

pub(crate) fn section_from_key(key: Option<&str>) -> SettingsSection {
    match key {
        Some("appearance") => SettingsSection::Appearance,
        Some("providers") => SettingsSection::Providers,
        Some("agentconfig") => SettingsSection::AgentConfig,
        Some("agent-capabilities") => SettingsSection::AgentCapabilities,
        Some("subagents") => SettingsSection::Subagents,
        Some("skills") => SettingsSection::Skills,
        // Automations is a primary workbench surface in native desktop, not a settings tab.
        // Migrate older persisted selections to the capabilities landing page.
        Some("automations") => SettingsSection::AgentCapabilities,
        Some("shortcuts") => SettingsSection::Shortcuts,
        Some("activity") => SettingsSection::Activity,
        _ => SettingsSection::General,
    }
}

#[allow(dead_code)]
pub(crate) const REVIEW_SIDE_PANE_WIDTH: Pixels = px(420.);
pub(crate) const SIDE_CHAT_DRAWER_WIDTH: Pixels = px(340.);
pub(crate) const REVIEW_SINGLE_COLUMN_BREAKPOINT: Pixels = px(960.);
#[allow(dead_code)]
pub(crate) const DEFAULT_TERMINAL_HEIGHT_PX: u16 = 240;

/// Below this width Review replaces the conversation instead of sharing the row.
pub(crate) fn review_uses_single_column(width: Pixels) -> bool {
    width < REVIEW_SINGLE_COLUMN_BREAKPOINT
}

pub(crate) fn effective_sidebar_width_px(pref_px: u16) -> Pixels {
    px(f32::from(pref_px.clamp(220, 420)))
}

pub(crate) fn effective_right_panel_width(viewport_width: Pixels, pref_px: u16) -> Pixels {
    let max_px = (f32::from(viewport_width) * 0.70).max(360.0);
    px(f32::from(pref_px).clamp(360.0, max_px))
}

pub(crate) fn effective_terminal_drawer_height(viewport_height: Pixels, pref_px: u16) -> Pixels {
    let max_px = (f32::from(viewport_height) * 0.65).max(160.0);
    px(f32::from(pref_px).clamp(160.0, max_px))
}

#[allow(dead_code)]
pub(crate) fn command_drawer_height(viewport_height: Pixels) -> Pixels {
    effective_terminal_drawer_height(viewport_height, DEFAULT_TERMINAL_HEIGHT_PX)
}

/// native desktop conversation content column: `calc(100% - 6rem)`, max 4xl at the
/// 864px breakpoint, then `calc(100% - 24rem)`, max 6xl at 1280px.
pub(crate) fn conversation_composer_width(width: Pixels) -> Pixels {
    if width >= px(1280.) {
        (width - px(384.)).clamp(px(0.), px(1152.))
    } else if width >= px(864.) {
        (width - px(96.)).clamp(px(0.), px(896.))
    } else {
        width
    }
}

/// Applies optional `max_conversation_width_px` (`#65216`, `0` = responsive default).
pub(crate) fn conversation_composer_width_with_max(width: Pixels, max_pref_px: u16) -> Pixels {
    let base = conversation_composer_width(width);
    if max_pref_px == 0 {
        base
    } else {
        let cap = px(f32::from(max_pref_px.clamp(640, 2400)));
        if cap <= px(1152.) {
            base.min(cap)
        } else if width >= px(864.) {
            (width - px(96.)).clamp(px(0.), cap).min(width)
        } else {
            width.min(cap)
        }
    }
}

/// Keep large usage counts from widening the narrow composer toolbar.
pub(crate) fn compact_token_count(tokens: usize) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}m tok", tokens as f64 / 1_000_000.)
    } else if tokens >= 1_000 {
        format!("{:.1}k tok", tokens as f64 / 1_000.)
    } else {
        format!("{tokens} tok")
    }
}

pub(crate) fn action(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Glyph,
) -> Button {
    let label = label.into();
    Button::new(id)
        .ghost()
        .small()
        .h(px(28.))
        .rounded(px(8.))
        .justify_start()
        .child(
            div()
                .w_full()
                .h_flex()
                .items_center()
                .gap_2()
                .child(Icon::new(icon).size(px(16.)))
                .child(div().min_w_0().truncate().child(label.clone())),
        )
        .accessibility_label(label)
}

pub(crate) fn icon_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Glyph,
) -> Button {
    let label = label.into();
    Button::new(id)
        .ghost()
        .small()
        .h(px(28.))
        .w(px(28.))
        .rounded(px(8.))
        .icon(icon)
        .tooltip(label.clone())
        .accessibility_label(label)
}

pub(crate) fn heading(title: impl Into<SharedString>) -> Div {
    div().text_size(px(18.)).font_semibold().child(title.into())
}

/// Transparent spacer that drags the native window (Windows hit-tests this region).
pub(crate) fn window_drag_spacer() -> Div {
    div()
        .h_full()
        .flex_1()
        .min_w(px(0.))
        .window_control_area(gpui::WindowControlArea::Drag)
}

#[cfg(test)]
mod keymap_and_layout_persistence_tests {
    use super::{
        default_detach_review_combo, default_detach_terminal_combo,
        default_focus_next_island_combo, default_focus_prev_island_combo, detect_shortcut_conflict,
        shortcut_action_choices,
    };
    use crate::ui_state::{
        right_panel_tab_from_key, right_panel_tab_to_key, PinnedInspectorTab, PinnedInspectorTarget,
    };
    use crate::RightPanelTab;
    use std::collections::HashMap;

    #[test]
    fn shortcut_choices_and_conflict_detection_cover_detach_and_island_focus_actions() {
        let zh_keys: Vec<&str> = shortcut_action_choices(true)
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        let en_keys: Vec<&str> = shortcut_action_choices(false)
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        assert_eq!(zh_keys, en_keys);
        for required in [
            "detach_terminal",
            "detach_review",
            "focus_next_island",
            "focus_prev_island",
        ] {
            assert!(zh_keys.contains(&required), "missing {required}");
        }

        let overrides = HashMap::new();
        assert_eq!(
            detect_shortcut_conflict("new_task", default_detach_terminal_combo(), &overrides),
            Some("detach_terminal".to_string())
        );
        assert_eq!(
            detect_shortcut_conflict("new_task", default_detach_review_combo(), &overrides),
            Some("detach_review".to_string())
        );
        assert_eq!(
            detect_shortcut_conflict("new_task", default_focus_next_island_combo(), &overrides),
            Some("focus_next_island".to_string())
        );
        assert_eq!(
            detect_shortcut_conflict("new_task", default_focus_prev_island_combo(), &overrides),
            Some("focus_prev_island".to_string())
        );
        assert_eq!(
            detect_shortcut_conflict(
                "detach_terminal",
                default_detach_terminal_combo(),
                &overrides
            ),
            None
        );
    }

    #[test]
    fn pinned_inspector_tabs_and_right_panel_keys_roundtrip_cleanly() {
        for tab in [
            RightPanelTab::Summary,
            RightPanelTab::Diff,
            RightPanelTab::Files,
            RightPanelTab::Search,
            RightPanelTab::Preview,
            RightPanelTab::GitHub,
            RightPanelTab::Worktrees,
            RightPanelTab::Checkpoints,
            RightPanelTab::Problems,
            RightPanelTab::Logs,
        ] {
            assert_eq!(right_panel_tab_from_key(right_panel_tab_to_key(tab)), tab);
        }

        let samples = vec![
            PinnedInspectorTab {
                id: "pin-file".into(),
                label: "workbench.rs:128".into(),
                target: PinnedInspectorTarget::File {
                    rel_path: "crates/cnx-desktop/src/workbench.rs".into(),
                    line: Some(128),
                },
            },
            PinnedInspectorTab {
                id: "pin-diff".into(),
                label: "Δ splitters.rs".into(),
                target: PinnedInspectorTarget::DiffFile {
                    rel_path: Some("crates/cnx-desktop/src/workbench/splitters.rs".into()),
                    mode: cnx_app::review::ReviewMode::Staged,
                },
            },
            PinnedInspectorTab {
                id: "pin-traj".into(),
                label: "Trajectory".into(),
                target: PinnedInspectorTarget::Trajectory { role_filter: 4 },
            },
            PinnedInspectorTab {
                id: "pin-prob".into(),
                label: "Problems".into(),
                target: PinnedInspectorTarget::Problems,
            },
            PinnedInspectorTab {
                id: "pin-logs".into(),
                label: "Logs".into(),
                target: PinnedInspectorTarget::Logs,
            },
        ];

        for orig in samples {
            let persisted = orig.to_persisted();
            let restored = PinnedInspectorTab::from_persisted(&persisted);
            assert_eq!(restored, orig);
        }
    }
}
