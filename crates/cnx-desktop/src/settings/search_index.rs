use super::*;

pub(super) struct SettingsSearchEntry {
    pub id: &'static str,
    /// Top-level left-rail section badge owner.
    pub nav_section: Section,
    /// Actual destination section opened on click.
    pub target_section: Section,
    pub extensions_tab: Option<usize>,
    pub usage_tab: Option<usize>,
    pub expand_card_id: Option<&'static str>,
    pub breadcrumb_zh: &'static str,
    pub breadcrumb_en: &'static str,
    pub title_zh: &'static str,
    pub title_en: &'static str,
    pub desc_zh: &'static str,
    pub desc_en: &'static str,
    pub keywords: &'static str,
}

pub(super) const SETTINGS_SEARCH_CATALOG: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        id: "theme-mode",
        nav_section: Section::General,
        target_section: Section::General,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "常规与外观 · 外观主题",
        breadcrumb_en: "General · Appearance",
        title_zh: "主题外观（浅色 / 深色 / 跟随系统）",
        title_en: "Theme (Light / Dark / System)",
        desc_zh: "切换浅色、深色或系统自适应配色。",
        desc_en: "Switch between Light, Dark, or System appearance.",
        keywords: "theme dark light system 主题 深色 浅色 夜间 外观配色",
    },
    SettingsSearchEntry {
        id: "language-locale",
        nav_section: Section::General,
        target_section: Section::General,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "常规与外观 · 语言与区域",
        breadcrumb_en: "General · Language",
        title_zh: "界面显示语言（中文 / English）",
        title_en: "Interface Language (Chinese / English)",
        desc_zh: "即时切换工作台、设置中心与诊断文案的显示语言。",
        desc_en: "Switch workbench and settings UI language.",
        keywords: "language locale zh en english chinese 语言 中文 英文 双语",
    },
    SettingsSearchEntry {
        id: "ui-font-size",
        nav_section: Section::General,
        target_section: Section::General,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "常规与外观 · 三轨排版字号",
        breadcrumb_en: "General · Typography",
        title_zh: "界面字号 (UI Font Size 12–20px)",
        title_en: "UI Font Size (12–20 px)",
        desc_zh: "控制导航、对话正文与控件文案的基础字号（默认 14px）。",
        desc_en: "Base interface typography scale for prose and controls (default 14px).",
        keywords: "ui font size scale zoom 界面字号 字体大小 缩放 14px",
    },
    SettingsSearchEntry {
        id: "code-diff-font-size",
        nav_section: Section::General,
        target_section: Section::General,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "常规与外观 · 三轨排版字号",
        breadcrumb_en: "General · Typography",
        title_zh: "代码与 Diff 字号 (Code & Diff Font Size 11–20px)",
        title_en: "Code & Diff Font Size (11–20 px)",
        desc_zh: "独立控制代码块、文件预览与 Git Diff 视图的等宽字号（默认 13px）。",
        desc_en: "Independent monospace font size for code blocks, file preview, and Git diffs.",
        keywords: "code diff preview monospace font size 代码字号 diff字号 等宽字体 13px",
    },
    SettingsSearchEntry {
        id: "terminal-font-size",
        nav_section: Section::General,
        target_section: Section::General,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "常规与外观 · 三轨排版字号",
        breadcrumb_en: "General · Typography",
        title_zh: "终端字号 (Terminal Font Size 11–20px)",
        title_en: "Terminal Font Size (11–20 px)",
        desc_zh: "独立控制嵌入式二叉分屏 PTY 终端与命令输出日志的等宽字号（默认 13px）。",
        desc_en: "Independent monospace font size for embedded split PTY terminals.",
        keywords: "terminal pty shell console font size 终端字号 命令行字体 等宽",
    },
    SettingsSearchEntry {
        id: "max-conversation-width",
        nav_section: Section::General,
        target_section: Section::General,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "常规与外观 · 舞台版式",
        breadcrumb_en: "General · Layout",
        title_zh: "最大对话列宽 (Max Conversation Width)",
        title_en: "Max Conversation Column Width",
        desc_zh: "设置超宽屏下的对话与输入框最大阅读列宽（自适应 / 896px / 1152px / 全宽）。",
        desc_en: "Constrain or expand the maximum conversation column width on wide displays.",
        keywords: "max conversation width column layout 最大对话宽度 列宽 宽屏 排版",
    },
    SettingsSearchEntry {
        id: "reduced-motion",
        nav_section: Section::General,
        target_section: Section::General,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "常规与外观 · 动效与交互",
        breadcrumb_en: "General · Motion",
        title_zh: "减弱界面动画 (Reduced Motion)",
        title_en: "Reduced Motion",
        desc_zh: "关闭平滑过渡与流式微动效以降低视觉干扰。",
        desc_en: "Disable non-essential UI transitions and micro-animations.",
        keywords: "reduced motion animation 动画 动效 无障碍",
    },
    SettingsSearchEntry {
        id: "performance-hud",
        nav_section: Section::General,
        target_section: Section::General,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "常规与外观 · 性能调试",
        breadcrumb_en: "General · Performance",
        title_zh: "性能调试浮层与调试信息复制 (Performance HUD & Debug Info)",
        title_en: "Performance HUD & Copy Debug Info",
        desc_zh: "显示实时 FPS、帧耗时、P95、掉帧率和 GPU/CPU/内存，并复制脱敏调试报告。",
        desc_en: "Show live FPS, frame time, P95, drops, and GPU/CPU/memory, and copy redacted debug info.",
        keywords: "debug performance fps hud frame time lag stutter gpu cpu memory diagnostic log 调试 卡顿 性能 帧率 掉帧 诊断 日志",
    },
    SettingsSearchEntry {
        id: "vim-composer",
        nav_section: Section::General,
        target_section: Section::General,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "常规与外观 · 编辑器与通知",
        breadcrumb_en: "General · Composer & Notifications",
        title_zh: "输入框 Vim 键位模式与智能预测",
        title_en: "Vim Composer Mode & Draft Predictions",
        desc_zh: "启用输入框 Normal/Insert 模态编辑、拼写检查与系统完成通知。",
        desc_en: "Enable modal Vim editing in Composer, notifications, and chimes.",
        keywords: "vim modal composer notification chime keep awake 通知 提示音 防休眠",
    },
    SettingsSearchEntry {
        id: "voice-whisper",
        nav_section: Section::General,
        target_section: Section::General,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: Some("voice-settings-card"),
        breadcrumb_zh: "常规与外观 · 本地语音输入",
        breadcrumb_en: "General · Local Voice Input",
        title_zh: "离线 Whisper 语音转写与完成播报 (TTS)",
        title_en: "Offline Whisper Voice Input & Completion TTS",
        desc_zh: "配置本地 whisper-cli 二进制、量化模型路径与 F9 静音。",
        desc_en: "Configure local whisper-cli binary, model path, and Read Aloud.",
        keywords: "voice whisper stt tts audio microphone 语音 麦克风 朗读 转写",
    },
    SettingsSearchEntry {
        id: "providers-channels",
        nav_section: Section::Providers,
        target_section: Section::Providers,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "模型与账号 · 供应商渠道",
        breadcrumb_en: "Models & Accounts · Channels",
        title_zh: "API Key 渠道与 OAuth 账号池管理",
        title_en: "API Channels & OAuth Account Pools",
        desc_zh: "添加 OpenAI / Anthropic / Gemini / DeepSeek / 自定义兼容网关并探测模型。",
        desc_en: "Configure provider endpoints, API keys, OAuth accounts, and auto-fetch models.",
        keywords: "provider api key base url oauth model channel openai claude gemini deepseek 模型 渠道 密钥 供应商",
    },
    SettingsSearchEntry {
        id: "model-routing-fallback",
        nav_section: Section::Providers,
        target_section: Section::Providers,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: Some("model-routing-card"),
        breadcrumb_zh: "模型与账号 · 智能路由",
        breadcrumb_en: "Models & Accounts · Model Routing",
        title_zh: "子代理 / 压缩摘要专用模型与故障转移链",
        title_en: "Subagent / Compaction Model Routing & Failover",
        desc_zh: "为子代理、上下文压缩与自动标题指定高性价比模型及主备回退顺序。",
        desc_en: "Assign dedicated models for subagents, compaction, summaries, and failover.",
        keywords: "routing failover fallback subagent compact model 模型路由 故障回退 子代理模型",
    },
    SettingsSearchEntry {
        id: "keyboard-shortcuts",
        nav_section: Section::Shortcuts,
        target_section: Section::Shortcuts,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "快捷键 · 全局键位",
        breadcrumb_en: "Shortcuts · Keybindings",
        title_zh: "自定义快捷键、三岛焦点切换与独立窗口撕离",
        title_en: "Custom Keybindings, 3-Island Focus & Window Tear-Off",
        desc_zh: "配置新建任务、终端分屏、检视面板撕离归位及冲突检测。",
        desc_en: "Customize shortcuts for tasks, terminal/inspector tear-off, and island focus.",
        keywords: "shortcut keybinding hotkey tear off island focus 快捷键 热键 撕离 三岛",
    },
    SettingsSearchEntry {
        id: "mcp-servers-trust",
        nav_section: Section::AgentCapabilities,
        target_section: Section::AgentCapabilities,
        extensions_tab: Some(0),
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "环境与扩展 · MCP 与插件",
        breadcrumb_en: "Environments & MCP · MCP & Plugins",
        title_zh: "MCP 服务器控制面与工作区 .mcp.json 准入信任",
        title_en: "MCP Control Plane & Workspace .mcp.json Trust",
        desc_zh: "管理 Streamable HTTP / Stdio MCP 服务器、工具缓存与工作区未信任声明。",
        desc_en: "Manage MCP servers, live tool introspection, and workspace .mcp.json trust.",
        keywords: "mcp server plugin untrusted admission stdio sse http 插件 工作区准入 .mcp.json",
    },
    SettingsSearchEntry {
        id: "skills-library",
        nav_section: Section::AgentCapabilities,
        target_section: Section::Skills,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "环境与扩展 · 技能管理",
        breadcrumb_en: "Environments & MCP · Skills",
        title_zh: "本地与 GitHub 技能包 (SKILL.md) 管理",
        title_en: "Workspace & GitHub Skills (SKILL.md)",
        desc_zh: "启用、禁用、录制或从仓库导入领域技能指令。",
        desc_en: "Enable, disable, author, or import SKILL.md packages.",
        keywords: "skill skills markdown prompt 技能 技能包 导入技能",
    },
    SettingsSearchEntry {
        id: "hooks-sha256-trust",
        nav_section: Section::AgentCapabilities,
        target_section: Section::AgentCapabilities,
        extensions_tab: Some(1),
        usage_tab: None,
        expand_card_id: Some("hooks-card"),
        breadcrumb_zh: "环境与扩展 · 审批策略与生命周期钩子",
        breadcrumb_en: "Environments & MCP · Policy & Hooks",
        title_zh: "生命周期 Hooks 与 SHA-256 指纹信任防护",
        title_en: "Lifecycle Hooks & SHA-256 Digest Trust Guard",
        desc_zh: "审核 PreToolUse / PostToolUse / Stop 钩子并在脚本篡改时自动重拦。",
        desc_en: "Audit lifecycle hooks and enforce SHA-256 hash pinning against disk tampering.",
        keywords: "hook hooks lifecycle sha256 trust pretooluse stop 钩子 信任指纹 准入审核",
    },
    SettingsSearchEntry {
        id: "approval-rules-dlp",
        nav_section: Section::AgentCapabilities,
        target_section: Section::AgentCapabilities,
        extensions_tab: Some(1),
        usage_tab: None,
        expand_card_id: Some("dlp-card"),
        breadcrumb_zh: "环境与扩展 · 安全与脱敏",
        breadcrumb_en: "Environments & MCP · Approval & DLP",
        title_zh: "命令审批规则、高危命令拦截与密钥脱敏 (DLP)",
        title_en: "Approval Rules, Destructive Command Guard & Secret DLP",
        desc_zh: "配置免审白名单、危险命令防护与自定义敏感正则过滤。",
        desc_en: "Configure tool approval prefixes, dangerous command guard, and secret redaction.",
        keywords: "approval policy rule yolo dlp secret guard 审批 权限 白名单 脱敏 安全",
    },
    SettingsSearchEntry {
        id: "sandbox-network-remote",
        nav_section: Section::AgentConfig,
        target_section: Section::AgentConfig,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: Some("advanced-remote"),
        breadcrumb_zh: "高级与同步 · 远程执行环境",
        breadcrumb_en: "Advanced & Sync · Remote Execution",
        title_zh: "SSH / 容器远程沙箱与远程执行环境",
        title_en: "SSH / Remote Container Sandbox & Remote Execution",
        desc_zh: "配置 SSH ControlMaster 直连、远程沙箱与手机远程审批控制台。",
        desc_en: "Configure SSH ControlMaster, remote sandbox and mobile remote approval console.",
        keywords: "sandbox network ssh docker container remote 沙箱 联网 远程 容器",
    },
    SettingsSearchEntry {
        id: "network-proxy",
        nav_section: Section::AgentConfig,
        target_section: Section::AgentConfig,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: Some("advanced-proxy"),
        breadcrumb_zh: "高级与同步 · 网络与 GitHub 代理",
        breadcrumb_en: "Advanced & Sync · Network & Proxy",
        title_zh: "HTTP / HTTPS / SOCKS5 代理与 GitHub 镜像加速",
        title_en: "HTTP / SOCKS5 Proxy & GitHub Clone Mirror",
        desc_zh: "配置模型请求代理与仓库克隆加速端点并执行连通性探测。",
        desc_en: "Configure HTTP, HTTPS, SOCKS5 proxies and GitHub mirror endpoints.",
        keywords: "proxy http https socks5 github mirror 代理 网络代理 镜像",
    },
    SettingsSearchEntry {
        id: "subagents-personality",
        nav_section: Section::Subagents,
        target_section: Section::Subagents,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "多代理与指令 · 人格与指令",
        breadcrumb_en: "Agents & Prompts · Personality & AGENTS.md",
        title_zh: "智能体回复风格 (Personality)、AGENTS.md 与子代理编排",
        title_en: "Agent Personality, AGENTS.md & Subagent Profiles",
        desc_zh: "统一配置回复风格、自定义全局偏好指令及并行子代理角色。",
        desc_en: "Configure response personality, AGENTS.md instructions, and subagent profiles.",
        keywords: "personality concise custom instruction agents.md subagent 人格 回复风格 子代理 指令",
    },
    SettingsSearchEntry {
        id: "usage-heatmap-dashboard",
        nav_section: Section::Activity,
        target_section: Section::Activity,
        extensions_tab: None,
        usage_tab: Some(0),
        expand_card_id: None,
        breadcrumb_zh: "用量与同步 · 用量统计看板",
        breadcrumb_en: "Usage & Sync · Usage Dashboard",
        title_zh: "52 周 Token 活跃热力图、7d/30d 趋势与模型占比圆环",
        title_en: "52-Week Token Activity Heatmap, 7d/30d Trend & Model Donut",
        desc_zh: "检视总 Token、连续活跃天数、单序列峰值趋势与模型分布结构。",
        desc_en: "Inspect 52-week Sunday-first token heatmap, daily model trends, and model ring.",
        keywords: "usage token stats heatmap trend donut chart streak 用量 统计 热力图 趋势 圆环 连续活跃",
    },
    SettingsSearchEntry {
        id: "budget-caps-otlp",
        nav_section: Section::Activity,
        target_section: Section::Activity,
        extensions_tab: None,
        usage_tab: Some(0),
        expand_card_id: Some("budget-card"),
        breadcrumb_zh: "用量与同步 · 预算与遥测",
        breadcrumb_en: "Usage & Sync · Budgets & OTLP",
        title_zh: "每日 / 月度 / 会话预算上限与 OTLP 遥测导出",
        title_en: "Daily / Monthly / Session Spend Caps & OTLP Telemetry",
        desc_zh: "配置 70%/85% 预算预警阈值与 OpenTelemetry 链路导出。",
        desc_en: "Set USD spend thresholds and optional OpenTelemetry span export.",
        keywords: "budget spend cost usd limit otlp telemetry 预算 限额 费用 花费 遥测",
    },
    SettingsSearchEntry {
        id: "gist-sync-backup-bundle",
        nav_section: Section::Activity,
        target_section: Section::Activity,
        extensions_tab: None,
        usage_tab: Some(1),
        expand_card_id: None,
        breadcrumb_zh: "用量与同步 · 同步与备份",
        breadcrumb_en: "Usage & Sync · Sync & Backup",
        title_zh: "加密 Gist 云同步、脱敏设置包导入导出与会话归档",
        title_en: "Encrypted Gist Sync, Safe Settings Bundle & Session Archive",
        desc_zh: "跨设备同步配置或导出不含明文密钥的 JSON 设置快照。",
        desc_en: "Sync encrypted state via GitHub Gist or export secret-free settings bundles.",
        keywords: "sync gist backup export import bundle archive 同步 备份 导出 导入 归档",
    },
];

pub(super) fn filter_settings_search(query: &str) -> Vec<&'static SettingsSearchEntry> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let terms: Vec<String> = trimmed
        .split_whitespace()
        .map(|t| t.to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    if terms.is_empty() {
        return Vec::new();
    }

    SETTINGS_SEARCH_CATALOG
        .iter()
        .filter(|entry| {
            terms.iter().all(|term| {
                cnx_protocol::util::contains_ignore_case(entry.title_zh, term)
                    || cnx_protocol::util::contains_ignore_case(entry.title_en, term)
                    || cnx_protocol::util::contains_ignore_case(entry.desc_zh, term)
                    || cnx_protocol::util::contains_ignore_case(entry.desc_en, term)
                    || cnx_protocol::util::contains_ignore_case(entry.breadcrumb_zh, term)
                    || cnx_protocol::util::contains_ignore_case(entry.breadcrumb_en, term)
                    || cnx_protocol::util::contains_ignore_case(entry.keywords, term)
            })
        })
        .collect()
}

pub(super) fn section_search_match_counts(
    hits: &[&'static SettingsSearchEntry],
) -> HashMap<Section, usize> {
    let mut counts = HashMap::new();
    for hit in hits {
        *counts.entry(hit.nav_section).or_insert(0) += 1;
    }
    counts
}

impl PiDesktopApp {
    pub(crate) fn active_settings_search_hit_count(&self, cx: &App) -> usize {
        let query = self.settings_ui.settings_search_input.read(cx).value();
        filter_settings_search(query.as_ref()).len()
    }

    pub(crate) fn visible_settings_nav_section_keys(&self, cx: &App) -> Vec<&'static str> {
        let query = self.settings_ui.settings_search_input.read(cx).value();
        let search_active = !query.trim().is_empty();
        let mut visible = Vec::new();
        for (_, sections) in settings_nav_groups() {
            for &section in sections {
                let is_essential = matches!(
                    section,
                    Section::General
                        | Section::Appearance
                        | Section::Providers
                        | Section::Shortcuts
                        | Section::Skills
                );
                let currently_active = self.settings_ui.settings_section == section;
                if !self.preferences.settings_expert_mode
                    && !search_active
                    && !is_essential
                    && !currently_active
                {
                    continue;
                }
                visible.push(section.key());
            }
        }
        visible
    }

    pub(super) fn jump_to_settings_search_entry(
        &mut self,
        entry: &'static SettingsSearchEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.settings_section = entry.target_section;
        self.preferences.settings_section = Some(entry.target_section.key().into());
        if let Some(ext_tab) = entry.extensions_tab {
            self.settings_ui.extensions_tab = ext_tab;
        }
        if let Some(u_tab) = entry.usage_tab {
            self.settings_ui.usage_tab = u_tab;
        }
        if let Some(card_id) = entry.expand_card_id {
            self.settings_ui.settings_expanded_cards.insert(card_id);
        }
        self.settings_ui
            .settings_search_input
            .update(cx, |inp, cx| {
                inp.set_value(String::new(), window, cx);
            });
        self.settings_ui.settings_error.clear();
        self.persist_active_session();
        cx.notify();
    }

    pub(super) fn render_settings_search_results(
        &self,
        query: &str,
        hits: &[&'static SettingsSearchEntry],
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let font_size = self.ui_text(14.);
        let small_size = self.ui_text(12.);

        let header_text = if is_zh {
            format!("找到 {} 项与 “{}” 匹配的设置", hits.len(), query.trim())
        } else {
            format!("{} setting(s) matching \"{}\"", hits.len(), query.trim())
        };

        let mut container = div().v_flex().w_full().gap(px(16.)).child(
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(small_size)
                        .text_color(rgba(c.muted_foreground))
                        .child(header_text),
                )
                .child(
                    Button::new("settings-search-clear-btn")
                        .ghost()
                        .small()
                        .h(px(28.))
                        .rounded(px(6.))
                        .child(self.tr("清除搜索", "Clear search"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.settings_ui
                                .settings_search_input
                                .update(cx, |inp, cx| {
                                    inp.set_value(String::new(), window, cx);
                                });
                            cx.notify();
                        })),
                ),
        );

        if hits.is_empty() {
            return container
                .child(
                    card(c).child(
                        div()
                            .px(px(20.))
                            .py(px(28.))
                            .v_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Icon::new(Glyph::Search)
                                    .size(px(20.))
                                    .text_color(rgba(c.foreground_subtlest)),
                            )
                            .child(
                                div()
                                    .text_size(font_size)
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "未找到匹配的设置项",
                                        "No matching settings found",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(small_size)
                                    .text_color(rgba(c.muted_foreground))
                                    .child(self.tr(
                                        "试试输入“字号”、“终端”、“热力图”、“MCP”、“Hook”或“代理”。",
                                        "Try keywords like \"font\", \"terminal\", \"heatmap\", \"MCP\", \"hook\", or \"proxy\".",
                                    )),
                            ),
                    ),
                )
                .into_any_element();
        }

        let ordered_sections = [
            Section::General,
            Section::Providers,
            Section::Shortcuts,
            Section::AgentCapabilities,
            Section::Subagents,
            Section::Activity,
        ];

        for sec in ordered_sections {
            let group_hits: Vec<&'static SettingsSearchEntry> = hits
                .iter()
                .copied()
                .filter(|e| e.nav_section == sec)
                .collect();
            if group_hits.is_empty() {
                continue;
            }

            let mut group_card = card(c);
            for (idx, entry) in group_hits.into_iter().enumerate() {
                let title = if is_zh {
                    entry.title_zh
                } else {
                    entry.title_en
                };
                let desc = if is_zh { entry.desc_zh } else { entry.desc_en };
                let crumb = if is_zh {
                    entry.breadcrumb_zh
                } else {
                    entry.breadcrumb_en
                };
                if idx > 0 {
                    group_card =
                        group_card.child(div().h(px(1.)).w_full().bg(rgba(c.settings_border)));
                }
                group_card = group_card.child(
                    div()
                        .id(SharedString::from(format!(
                            "settings-search-hit-{}",
                            entry.id
                        )))
                        .w_full()
                        .px(px(16.))
                        .py(px(12.))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(c.hover)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.jump_to_settings_search_entry(entry, window, cx);
                        }))
                        .child(
                            div()
                                .v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(5.))
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(crumb),
                                        )
                                        .child(
                                            div()
                                                .text_size(font_size)
                                                .font_medium()
                                                .text_color(rgb(c.text_primary))
                                                .child(title),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(small_size)
                                        .text_color(rgba(c.muted_foreground))
                                        .child(desc),
                                ),
                        )
                        .child(
                            Icon::new(Glyph::ChevronRight)
                                .size(px(15.))
                                .flex_shrink_0()
                                .text_color(rgba(c.foreground_subtlest)),
                        ),
                );
            }

            container = container.child(
                div()
                    .v_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .px(px(4.))
                            .text_size(small_size)
                            .font_semibold()
                            .text_color(rgba(c.foreground_subtle))
                            .child(sec.label(self.language)),
                    )
                    .child(group_card),
            );
        }

        container.into_any_element()
    }
}

#[cfg(test)]
mod search_tests {
    use super::{filter_settings_search, section_search_match_counts, Section};

    #[test]
    fn bilingual_multi_term_settings_search_finds_exact_destinations() {
        let term_font = filter_settings_search("terminal font");
        assert!(term_font.iter().any(|e| e.id == "terminal-font-size"));

        let zh_heatmap = filter_settings_search("热力图 token");
        assert_eq!(zh_heatmap.len(), 1);
        assert_eq!(zh_heatmap[0].target_section, Section::Activity);
        assert_eq!(zh_heatmap[0].usage_tab, Some(0));

        let mcp_hits = filter_settings_search(".mcp.json");
        assert!(
            mcp_hits
                .iter()
                .any(|e| e.target_section == Section::AgentCapabilities
                    && e.extensions_tab == Some(0))
        );
        let counts = section_search_match_counts(&mcp_hits);
        assert_eq!(counts.get(&Section::AgentCapabilities).copied(), Some(1));
    }
}
