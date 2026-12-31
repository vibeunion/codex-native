//! Bilingual settings global search catalog, multi-term matcher, section hit counters,
//! and progressive Essential / Expert navigation visibility filter.

use crate::navigation::{settings_nav_groups, SettingsSection};
use std::collections::HashMap;

pub struct SettingsSearchEntry {
    pub id: &'static str,
    /// Top-level left-rail section badge owner.
    pub nav_section: SettingsSection,
    /// Actual destination section opened on click.
    pub target_section: SettingsSection,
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

pub const SETTINGS_SEARCH_CATALOG: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        id: "theme-mode",
        nav_section: SettingsSection::Appearance,
        target_section: SettingsSection::Appearance,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "外观 · 外观主题",
        breadcrumb_en: "Appearance · Theme",
        title_zh: "主题外观（浅色 / 深色 / 跟随系统）",
        title_en: "Theme (Light / Dark / System)",
        desc_zh: "切换浅色、深色或系统自适应配色。",
        desc_en: "Switch between Light, Dark, or System appearance.",
        keywords: "theme dark light system 主题 深色 浅色 夜间 外观配色",
    },
    SettingsSearchEntry {
        id: "language-locale",
        nav_section: SettingsSection::General,
        target_section: SettingsSection::General,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "常规 · 语言与区域",
        breadcrumb_en: "General · Language",
        title_zh: "界面显示语言（中文 / English）",
        title_en: "Interface Language (Chinese / English)",
        desc_zh: "即时切换工作台、设置中心与诊断文案的显示语言。",
        desc_en: "Switch workbench and settings UI language.",
        keywords: "language locale zh en english chinese 语言 中文 英文 双语",
    },
    SettingsSearchEntry {
        id: "agent-engine-mode",
        nav_section: SettingsSection::General,
        target_section: SettingsSection::General,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "常规 · 运行引擎",
        breadcrumb_en: "General · Runtime Engine",
        title_zh: "运行引擎切换（Codex 双擎主备 / Pi 原生内核）",
        title_en: "Agent Runtime Engine (Codex Dual-Engine / Pi Native)",
        desc_zh: "一键切换官方 Codex App-Server 双擎主备模式与纯内置 Pi 原生自由模式，查看或管理 Codex 内核组件状态。",
        desc_en: "Switch between Codex Dual-Engine (official app-server + built-in fallback) and 100% in-process Pi Native runtime.",
        keywords: "engine codex pi native runtime app-server dual kernel harness 运行引擎 内核 切换 双擎 原生 自由模式",
    },
    SettingsSearchEntry {
        id: "ui-font-size",
        nav_section: SettingsSection::Appearance,
        target_section: SettingsSection::Appearance,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "外观 · 三轨排版字号",
        breadcrumb_en: "Appearance · Typography",
        title_zh: "界面字号 (UI Font Size 12–20px)",
        title_en: "UI Font Size (12–20 px)",
        desc_zh: "控制导航、对话正文与控件文案的基础字号（默认 14px）。",
        desc_en: "Base interface typography scale for prose and controls (default 14px).",
        keywords: "ui font size scale zoom 界面字号 字体大小 缩放 14px",
    },
    SettingsSearchEntry {
        id: "code-diff-font-size",
        nav_section: SettingsSection::Appearance,
        target_section: SettingsSection::Appearance,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "外观 · 三轨排版字号",
        breadcrumb_en: "Appearance · Typography",
        title_zh: "代码与 Diff 字号 (Code & Diff Font Size 11–20px)",
        title_en: "Code & Diff Font Size (11–20 px)",
        desc_zh: "独立控制代码块、文件预览与 Git Diff 视图的等宽字号（默认 13px）。",
        desc_en: "Independent monospace font size for code blocks, file preview, and Git diffs.",
        keywords: "code diff preview monospace font size 代码字号 diff字号 等宽字体 13px",
    },
    SettingsSearchEntry {
        id: "terminal-font-size",
        nav_section: SettingsSection::Appearance,
        target_section: SettingsSection::Appearance,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "外观 · 三轨排版字号",
        breadcrumb_en: "Appearance · Typography",
        title_zh: "终端字号 (Terminal Font Size 11–20px)",
        title_en: "Terminal Font Size (11–20 px)",
        desc_zh: "独立控制嵌入式二叉分屏 PTY 终端与命令输出日志的等宽字号（默认 13px）。",
        desc_en: "Independent monospace font size for embedded split PTY terminals.",
        keywords: "terminal pty shell console font size 终端字号 命令行字体 等宽",
    },
    SettingsSearchEntry {
        id: "max-conversation-width",
        nav_section: SettingsSection::Appearance,
        target_section: SettingsSection::Appearance,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "外观 · 舞台版式",
        breadcrumb_en: "Appearance · Layout",
        title_zh: "最大对话列宽 (Max Conversation Width)",
        title_en: "Max Conversation Column Width",
        desc_zh: "设置超宽屏下的对话与输入框最大阅读列宽（自适应 / 896px / 1152px / 全宽）。",
        desc_en: "Constrain or expand the maximum conversation column width on wide displays.",
        keywords: "max conversation width column layout 最大对话宽度 列宽 宽屏 排版",
    },
    SettingsSearchEntry {
        id: "reduced-motion",
        nav_section: SettingsSection::Appearance,
        target_section: SettingsSection::Appearance,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "外观 · 动效与交互",
        breadcrumb_en: "Appearance · Motion",
        title_zh: "减弱界面动画 (Reduced Motion)",
        title_en: "Reduced Motion",
        desc_zh: "关闭平滑过渡与流式微动效以降低视觉干扰。",
        desc_en: "Disable non-essential UI transitions and micro-animations.",
        keywords: "reduced motion animation 动画 动效 无障碍",
    },
    SettingsSearchEntry {
        id: "performance-hud",
        nav_section: SettingsSection::General,
        target_section: SettingsSection::General,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "常规 · 性能调试",
        breadcrumb_en: "General · Performance",
        title_zh: "性能调试浮层与调试信息复制 (Performance HUD & Debug Info)",
        title_en: "Performance HUD & Copy Debug Info",
        desc_zh: "显示实时 FPS、帧耗时、P95、掉帧率和 GPU/CPU/内存，并复制脱敏调试报告。",
        desc_en: "Show live FPS, frame time, P95, drops, and GPU/CPU/memory, and copy redacted debug info.",
        keywords: "debug performance fps hud frame time lag stutter gpu cpu memory diagnostic log 调试 卡顿 性能 帧率 掉帧 诊断 日志",
    },
    SettingsSearchEntry {
        id: "crash-diagnostics",
        nav_section: SettingsSection::General,
        target_section: SettingsSection::General,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "常规 · 崩溃与异常退出诊断",
        breadcrumb_en: "General · Crash Diagnostics",
        title_zh: "崩溃与异常退出诊断报告（CrashDump / Panic 日志）",
        title_en: "Crash & Abnormal Exit Diagnostics (CrashDump / Panic Log)",
        desc_zh: "检测近期异常退出日志与系统 CrashDumps 转储，一键复制脱敏崩溃诊断报告。",
        desc_en: "Inspect recent panic logs and OS CrashDumps and copy a redacted crash report.",
        keywords: "crash dump dmp panic exit abnormal 崩溃 闪退 异常退出 转储 诊断报告",
    },
    SettingsSearchEntry {
        id: "vim-composer",
        nav_section: SettingsSection::General,
        target_section: SettingsSection::General,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: None,
        breadcrumb_zh: "常规 · 编辑器与通知",
        breadcrumb_en: "General · Composer & Notifications",
        title_zh: "输入框 Vim 键位模式与智能预测",
        title_en: "Vim Composer Mode & Draft Predictions",
        desc_zh: "启用输入框 Normal/Insert 模态编辑、拼写检查与系统完成通知。",
        desc_en: "Enable modal Vim editing in Composer, notifications, and chimes.",
        keywords: "vim modal composer notification chime keep awake 通知 提示音 防休眠",
    },
    SettingsSearchEntry {
        id: "voice-whisper",
        nav_section: SettingsSection::General,
        target_section: SettingsSection::General,
        extensions_tab: None,
        usage_tab: None,
        expand_card_id: Some("voice-settings-card"),
        breadcrumb_zh: "常规 · 本地语音输入",
        breadcrumb_en: "General · Local Voice Input",
        title_zh: "离线 Whisper 语音转写与完成播报 (TTS)",
        title_en: "Offline Whisper Voice Input & Completion TTS",
        desc_zh: "配置本地 whisper-cli 二进制、量化模型路径与 F9 静音。",
        desc_en: "Configure local whisper-cli binary, model path, and Read Aloud.",
        keywords: "voice whisper stt tts audio microphone 语音 麦克风 朗读 转写",
    },
    SettingsSearchEntry {
        id: "providers-channels",
        nav_section: SettingsSection::Providers,
        target_section: SettingsSection::Providers,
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
        nav_section: SettingsSection::Providers,
        target_section: SettingsSection::Providers,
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
        nav_section: SettingsSection::Shortcuts,
        target_section: SettingsSection::Shortcuts,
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
        nav_section: SettingsSection::AgentCapabilities,
        target_section: SettingsSection::AgentCapabilities,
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
        nav_section: SettingsSection::Skills,
        target_section: SettingsSection::Skills,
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
        nav_section: SettingsSection::AgentCapabilities,
        target_section: SettingsSection::AgentCapabilities,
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
        nav_section: SettingsSection::AgentCapabilities,
        target_section: SettingsSection::AgentCapabilities,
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
        nav_section: SettingsSection::AgentConfig,
        target_section: SettingsSection::AgentConfig,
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
        nav_section: SettingsSection::AgentConfig,
        target_section: SettingsSection::AgentConfig,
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
        nav_section: SettingsSection::Subagents,
        target_section: SettingsSection::Subagents,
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
        nav_section: SettingsSection::Activity,
        target_section: SettingsSection::Activity,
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
        nav_section: SettingsSection::Activity,
        target_section: SettingsSection::Activity,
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
        nav_section: SettingsSection::AgentConfig,
        target_section: SettingsSection::AgentConfig,
        extensions_tab: None,
        usage_tab: None,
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

pub fn filter_settings_search(query: &str) -> Vec<&'static SettingsSearchEntry> {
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

pub fn section_search_match_counts(
    hits: &[&'static SettingsSearchEntry],
) -> HashMap<SettingsSection, usize> {
    let mut counts = HashMap::new();
    for hit in hits {
        *counts.entry(hit.nav_section).or_insert(0) += 1;
    }
    counts
}

pub fn visible_settings_nav_sections(
    _active_section: SettingsSection,
    _expert_mode: bool,
    _search_active: bool,
) -> Vec<SettingsSection> {
    let mut visible = Vec::with_capacity(9);
    for (_, sections) in settings_nav_groups() {
        visible.extend_from_slice(sections);
    }
    visible
}

pub fn visible_settings_nav_section_keys(
    active_section: SettingsSection,
    expert_mode: bool,
    search_active: bool,
) -> Vec<&'static str> {
    visible_settings_nav_sections(active_section, expert_mode, search_active)
        .into_iter()
        .map(SettingsSection::key)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        filter_settings_search, section_search_match_counts, visible_settings_nav_section_keys,
    };
    use crate::navigation::SettingsSection;

    #[test]
    fn bilingual_multi_term_settings_search_finds_exact_destinations() {
        let engine_zh = filter_settings_search("运行引擎");
        assert!(engine_zh.iter().any(|e| {
            e.id == "agent-engine-mode" && e.target_section == SettingsSection::General
        }));
        let engine_en = filter_settings_search("codex pi");
        assert!(engine_en.iter().any(|e| {
            e.id == "agent-engine-mode" && e.target_section == SettingsSection::General
        }));

        let term_font = filter_settings_search("terminal font");
        assert!(term_font.iter().any(|e| e.id == "terminal-font-size"));

        let zh_heatmap = filter_settings_search("热力图 token");
        assert_eq!(zh_heatmap.len(), 1);
        assert_eq!(zh_heatmap[0].target_section, SettingsSection::Activity);
        assert_eq!(zh_heatmap[0].usage_tab, Some(0));

        let mcp_hits = filter_settings_search(".mcp.json");
        assert!(mcp_hits.iter().any(|e| {
            e.target_section == SettingsSection::AgentCapabilities && e.extensions_tab == Some(0)
        }));
        let counts = section_search_match_counts(&mcp_hits);
        assert_eq!(
            counts.get(&SettingsSection::AgentCapabilities).copied(),
            Some(1)
        );
    }

    #[test]
    fn unified_zcode_nav_exposes_all_nine_sections_directly() {
        let expected = vec![
            "general",
            "appearance",
            "providers",
            "shortcuts",
            "agent-capabilities",
            "memory",
            "skills",
            "subagents",
            "activity",
            "agentconfig",
        ];
        assert_eq!(
            visible_settings_nav_section_keys(SettingsSection::General, false, false),
            expected
        );
        assert_eq!(
            visible_settings_nav_section_keys(SettingsSection::General, true, false),
            expected
        );

        let font_hits = filter_settings_search("ui font size");
        assert!(font_hits
            .iter()
            .any(|e| e.target_section == SettingsSection::Appearance));

        let proxy_hits = filter_settings_search("proxy");
        assert!(proxy_hits
            .iter()
            .any(|e| e.target_section == SettingsSection::AgentConfig));
    }
}
