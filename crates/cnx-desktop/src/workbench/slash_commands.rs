#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlashCommandSpec {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub usage: &'static str,
    pub summary_zh: &'static str,
    pub summary_en: &'static str,
}

pub const BUILTIN_SLASH_COMMANDS: &[SlashCommandSpec] = &[
    SlashCommandSpec {
        name: "help",
        aliases: &["?"],
        usage: "/help [command]",
        summary_zh: "显示本地斜杠命令帮助，不发送模型请求",
        summary_en: "Show slash command help locally without calling the model",
    },
    SlashCommandSpec {
        name: "compact",
        aliases: &["compress"],
        usage: "/compact [instructions]",
        summary_zh: "压缩旧轮次与冗余工具输出，释放上下文空间",
        summary_en: "Compact earlier turns and verbose tool outputs to free context",
    },
    SlashCommandSpec {
        name: "goal",
        aliases: &["target"],
        usage: "/goal [objective|resume|clear]",
        summary_zh: "设定、恢复或清除持续目标（单独运行 /goal 可进入目标预备态，下一条消息自动绑定为目标）",
        summary_en: "Set, arm, resume, or clear the active session goal (run `/goal` alone to arm your next prompt)",
    },
    SlashCommandSpec {
        name: "persistent",
        aliases: &["persist"],
        usage: "/persistent [on|off]",
        summary_zh: "开启或关闭持续目标推进模式（Persistent Mode，在回合结束后自动驱动未完成目标的后续步骤）",
        summary_en: "Toggle Persistent Mode for autonomous multi-turn goal follow-through",
    },
    SlashCommandSpec {
        name: "new",
        aliases: &["clear"],
        usage: "/new",
        summary_zh: "开启一个新任务会话",
        summary_en: "Start a fresh conversation task",
    },
    SlashCommandSpec {
        name: "fork",
        aliases: &[],
        usage: "/fork [worktree]",
        summary_zh: "基于当前会话历史分叉出一个新分支会话（传入 worktree 可直接分叉至独立 Git Worktree）",
        summary_en: "Fork a new conversation branch (pass `worktree` to fork directly into an isolated Git worktree)",
    },
    SlashCommandSpec {
        name: "mode",
        aliases: &[],
        usage: "/mode [strict|balanced|yolo]",
        summary_zh: "查看或切换工具执行策略（严格/均衡/自动放行）",
        summary_en: "Show or switch execution policy (strict, balanced, or yolo)",
    },
    SlashCommandSpec {
        name: "model",
        aliases: &[],
        usage: "/model [list|try <model-id>|reset|<model-id>]",
        summary_zh: "查看或切换模型（使用 `try <id>` 仅在当前会话临时试用而不改动全局默认，`reset` 恢复默认）",
        summary_en: "Show or switch model (`try <id>` overrides in this thread only without changing saved default; `reset` clears override)",
    },
    SlashCommandSpec {
        name: "review",
        aliases: &[],
        usage: "/review [ai|security]",
        summary_zh: "打开右侧 Git 变更审查面板，或执行 /review ai（结构化评审）/ /review security（纯 Rust 安全影响扫描）",
        summary_en: "Toggle Git review pane, or run `/review ai` / `/review security` static impact audit",
    },
    SlashCommandSpec {
        name: "import",
        aliases: &[],
        usage: "/import [all|codex|claude|cursor]",
        summary_zh: "一键从本地 Codex / Claude Code / Cursor 导入会话、自定义命令、技能、MCP 与规则",
        summary_en: "Import local Codex, Claude Code, and Cursor sessions, commands, skills, MCP servers, and rules",
    },
    SlashCommandSpec {
        name: "settings",
        aliases: &[],
        usage: "/settings [section]",
        summary_zh: "打开设置页（可选跳转到 general/appearance/providers/shortcuts 等）",
        summary_en: "Open Settings (optionally jump to general, appearance, providers, shortcuts)",
    },
    SlashCommandSpec {
        name: "init",
        aliases: &[],
        usage: "/init [notes]",
        summary_zh: "分析当前工作区并创建或更新根目录 AGENTS.md 指南",
        summary_en: "Inspect the workspace and create or update root AGENTS.md",
    },
    SlashCommandSpec {
        name: "rewind",
        aliases: &[],
        usage: "/rewind",
        summary_zh: "撤销最近一轮的文件修改并恢复快照",
        summary_en: "Rewind file changes from the latest snapshotted turn",
    },
    SlashCommandSpec {
        name: "plan",
        aliases: &[],
        usage: "/plan [on|off]",
        summary_zh: "开启或关闭只读计划模式（先分析方案再批准执行）",
        summary_en: "Toggle read-only Plan Mode (analyze and propose plan before editing)",
    },
    SlashCommandSpec {
        name: "worktree",
        aliases: &["wt"],
        usage: "/worktree [apply|clean]",
        summary_zh: "新建 Git Worktree 隔离线程，或应用/清理当前 Worktree",
        summary_en: "Create an isolated Git Worktree thread, or apply/clean the active worktree",
    },
    SlashCommandSpec {
        name: "bisect",
        aliases: &[],
        usage: "/bisect <good_ref> <test_cmd>",
        summary_zh: "启动 AI 自动 git bisect 二分排查并定位引入回归的提交",
        summary_en:
            "Run AI-driven `git bisect` to pinpoint the commit that introduced a regression",
    },
    SlashCommandSpec {
        name: "status",
        aliases: &[],
        usage: "/status",
        summary_zh: "显示当前模型、沙箱后端、MCP、Git 分支与上下文预算摘要",
        summary_en:
            "Show active model, sandbox backend, MCP, Git branch, and Context X-Ray summary",
    },
    SlashCommandSpec {
        name: "export",
        aliases: &[],
        usage: "/export [md|json|html]",
        summary_zh: "导出当前会话为 Markdown、JSON 或独立 HTML 文件",
        summary_en: "Export the active conversation to Markdown, JSON, or HTML",
    },
    SlashCommandSpec {
        name: "mcp",
        aliases: &[],
        usage: "/mcp [list|reload|login <id>]",
        summary_zh: "查看 MCP 服务状态、热重载连接（reload）或跳转 OAuth 登录配置（login）",
        summary_en: "Inspect MCP server status, hot-reload servers (`reload`), or open OAuth login (`login`)",
    },
    SlashCommandSpec {
        name: "clean",
        aliases: &[],
        usage: "/clean",
        summary_zh: "清理当前仓库中已合并或超过 7 天未动且干净的 Git Worktree",
        summary_en: "Prune merged or clean stale (7d+) Git worktrees in this repository",
    },
    SlashCommandSpec {
        name: "profile",
        aliases: &[],
        usage: "/profile [name]",
        summary_zh: "查看或一键切换 `~/.codex/config.toml` 中定义的命名 Profile",
        summary_en: "List or switch named profiles from `~/.codex/config.toml`",
    },
    SlashCommandSpec {
        name: "fast",
        aliases: &["tier"],
        usage: "/tier [ultrafast|fast|flex|auto]",
        summary_zh: "切换推理速度档位 (`service_tier`: ultrafast / priority / flex / auto)",
        summary_en: "Switch inference speed tier (`service_tier`: ultrafast / priority / flex / auto)",
    },
    SlashCommandSpec {
        name: "doctor",
        aliases: &["health"],
        usage: "/doctor",
        summary_zh: "诊断本机 Git / gh / Sandbox / Keychain / 缓存体积并给出修复建议",
        summary_en: "Inspect local Git, gh, sandbox, keychain, and cache health diagnostics",
    },
    SlashCommandSpec {
        name: "automate",
        aliases: &["schedule"],
        usage: "/automate [list | <daily|weekly|30m|cron> | <prompt>]",
        summary_zh: "直接从对话创建定时自动化任务（默认启用 Worktree 隔离），或打开自动化面板",
        summary_en:
            "Create a scheduled background automation (with worktree isolation) or list/open automations",
    },
    SlashCommandSpec {
        name: "cua",
        aliases: &["cua-flow", "desktop-flow"],
        usage: "/cua [list | install | bridge | form-fill | menu-flow | sync-check] [key=val ...]",
        summary_zh: "运行或导出 Cua 2.0 跨应用零抢焦点桌面自动化斜杠模板 (get_window_state → set_value → invoke_menu → verify_state)",
        summary_en:
            "Run or export Cua 2.0 cross-app zero-focus desktop automation slash templates (get_window_state -> set_value -> invoke_menu -> verify_state)",
    },
    SlashCommandSpec {
        name: "diff",
        aliases: &[],
        usage: "/diff [last]",
        summary_zh: "打开右侧变更审查面板（传入 last 可直接聚焦本轮改动范围）",
        summary_en: "Open the Review diff pane (pass `last` to filter strictly to Last turn changes)",
    },
    SlashCommandSpec {
        name: "skill-save",
        aliases: &["crystallize"],
        usage: "/skill-save [workspace|global] [name]",
        summary_zh: "将当前已打通的会话轨迹一键提炼为脱敏可复用 SKILL.md（支持写入项目共享或个人全局技能库）",
        summary_en: "Crystallize the active session trajectory into a DLP-redacted reusable SKILL.md (workspace or global)",
    },
    SlashCommandSpec {
        name: "skills",
        aliases: &[],
        usage: "/skills",
        summary_zh: "打开技能中心查看已安装与推荐技能",
        summary_en: "Open the Skills view to browse installed and recommended skills",
    },
    SlashCommandSpec {
        name: "plugins",
        aliases: &[],
        usage: "/plugins",
        summary_zh: "打开插件与 MCP 生态视图（输入 @plugin/<id> 可在提示词中引用插件）",
        summary_en: "Open the Plugins & MCP view (mention `@plugin/<id>` in prompts to invoke a plugin)",
    },
    SlashCommandSpec {
        name: "side",
        aliases: &["btw"],
        usage: "/side [quote]",
        summary_zh: "基于当前主线程只读上下文弹出临时旁路侧聊浮窗（关闭即销毁，不污染主线历史）",
        summary_en: "Open a read-only context-inheriting ephemeral side chat without polluting the main thread",
    },
    SlashCommandSpec {
        name: "ps",
        aliases: &[],
        usage: "/ps",
        summary_zh: "查看当前运行中的后台会话、托管终端与本地环境进程",
        summary_en: "List active background runs, warm daemon status, and integrated terminal jobs",
    },
    SlashCommandSpec {
        name: "stop",
        aliases: &["interrupt"],
        usage: "/stop",
        summary_zh: "向当前运行发送优雅中断信号 (`turn/interrupt`) 并停止执行",
        summary_en: "Gracefully interrupt (`turn/interrupt`) and stop the active session run",
    },
    SlashCommandSpec {
        name: "personality",
        aliases: &[],
        usage: "/personality [pragmatic|friendly|concise|detailed|none]",
        summary_zh: "查看或切换智能体回复风格（自动同步 `~/.codex/config.toml`）",
        summary_en: "Show or switch agent personality (`pragmatic`, `friendly`, `concise`, `detailed`, `none`)",
    },
    SlashCommandSpec {
        name: "vim",
        aliases: &[],
        usage: "/vim [on|off]",
        summary_zh: "切换输入框 Vim 键位模式",
        summary_en: "Toggle Vim keybindings in the prompt composer",
    },
    SlashCommandSpec {
        name: "hooks",
        aliases: &[],
        usage: "/hooks [trust-all]",
        summary_zh: "打开生命周期钩子 SHA-256 信任审查器，查看或批准新增与磁盘已修改的 Hook",
        summary_en: "Open the Lifecycle Hooks SHA-256 trust browser to inspect or approve new/modified hooks",
    },
    SlashCommandSpec {
        name: "presets",
        aliases: &["preset"],
        usage: "/presets [1..0]",
        summary_zh: "打开 10 槽位快捷提示词与命令菜单，或直接载入指定数字槽位 (1..0)",
        summary_en: "Open the 10-slot reusable prompt/command menu or load a numbered slot (1..0)",
    },
    SlashCommandSpec {
        name: "subagents",
        aliases: &["agents"],
        usage: "/subagents",
        summary_zh: "在主对话旁打开子智能体并排轨迹检视器（支持 .codex/agents/*.toml）",
        summary_en: "Open the side-by-side Subagent Transcripts inspector (supports `.codex/agents/*.toml`)",
    },
    SlashCommandSpec {
        name: "keymap",
        aliases: &["shortcuts", "keys"],
        usage: "/keymap",
        summary_zh: "打开全局快捷键速查与自定义映射面板",
        summary_en: "Open the keyboard shortcuts & keymap cheat sheet",
    },
    SlashCommandSpec {
        name: "wiki",
        aliases: &["kb"],
        usage: "/wiki [list|refresh|<topic>]",
        summary_zh: "查看或生成当前仓库的 Repo Wiki 架构知识卡片 (.codex/wiki/*.md，可通过 @doc:repo-wiki 共享)",
        summary_en: "List, refresh, or synthesize Repo Wiki architecture cards (.codex/wiki/*.md, indexed as @doc:repo-wiki)",
    },
    SlashCommandSpec {
        name: "docs",
        aliases: &[],
        usage: "/docs",
        summary_zh: "打开本地参考资料库管理面板（支持 llms.txt 网页抓取、PDF/Office 导入与项目绑定）",
        summary_en: "Open Reference Docs settings (llms.txt crawling, PDF/Office import, workspace scoping)",
    },
    SlashCommandSpec {
        name: "memory",
        aliases: &[],
        usage: "/memory [list|distill|consolidate|export]",
        summary_zh: "管理跨会话记忆：查看列表、启发式提炼（distill）、双阶段 LLM 语义归并去重（consolidate）或导出 MEMORY.md",
        summary_en: "Manage cross-session memories: list, heuristic distill, 2-phase LLM consolidation, or export MEMORY.md",
    },
    SlashCommandSpec {
        name: "statusline",
        aliases: &[],
        usage: "/statusline [default|mcp|compact|full|off]",
        summary_zh: "即时切换输入框底部自定义状态栏（展示 MCP 连接、月度花费、推理档位与 Git/目标状态，无需重启）",
        summary_en: "Customize the live footer statusline (MCP, monthly spend, tier, Git & goal status) without restarting",
    },
    SlashCommandSpec {
        name: "trajectory",
        aliases: &["trace"],
        usage: "/trajectory",
        summary_zh: "打开 6 色模型轨迹时间轴检视器（按系统/用户/思考/工具调用/结果/助手逐跳检索与定位）",
        summary_en: "Open the 6-color Model Trajectory Timeline inspector (System/User/Reasoning/ToolCall/ToolResult/Assistant)",
    },
    SlashCommandSpec {
        name: "detach",
        aliases: &["popout"],
        usage: "/detach [side|terminal|trajectory|diff|thread|dock]",
        summary_zh: "将右侧检视面板、二叉分屏终端、6 色轨迹、Git Diff 或当前会话撕离为原生零轮询独立子窗口（或 dock 归位）",
        summary_en: "Tear off Side Pane, Binary-Split Terminal, 6-color Trajectory, Diff, or Thread into a zero-polling native sub-window (or dock back)",
    },
    SlashCommandSpec {
        name: "design-check",
        aliases: &["ui-audit"],
        usage: "/design-check [fix]",
        summary_zh: "扫描工作区 UI 代码与实时画布中的硬编码颜色、间距脱网、对比度与无障碍缺失（传入 fix 自动填入修复提示词）",
        summary_en: "Audit UI files for hardcoded colors, off-grid spacing, WCAG contrast, and missing a11y labels (`fix` prefills remediation prompt)",
    },
    SlashCommandSpec {
        name: "workbench",
        aliases: &["wb-mode"],
        usage: "/workbench [coding|office]",
        summary_zh: "一键切换研发模式 (Coding) 与办公研究模式 (Office & Research)",
        summary_en: "Switch workbench between Coding mode and Office & Research mode",
    },
    SlashCommandSpec {
        name: "reply-lang",
        aliases: &[],
        usage: "/reply-lang [auto|zh|en|ja]",
        summary_zh: "独立设置代理回复语言（与界面语言解耦）",
        summary_en: "Set assistant reply language independently of UI chrome language",
    },
    SlashCommandSpec {
        name: "reviewer",
        aliases: &["auto-review"],
        usage: "/reviewer [user|auto_review]",
        summary_zh: "切换本会话审批复核器（默认人工确认 user，或开启低风险自动复核 auto_review）",
        summary_en: "Switch approvals reviewer (`user` manual confirmation or `auto_review` low-risk auto-approver)",
    },
    SlashCommandSpec {
        name: "reload",
        aliases: &["refresh-context"],
        usage: "/reload",
        summary_zh: "在当前会话内无损热重载磁盘规则文件 (AGENTS.md)、技能、本地记忆与 MCP 服务",
        summary_en: "Hot-reload workspace rules (AGENTS.md), skills, memories, and MCP servers in place",
    },
    SlashCommandSpec {
        name: "debug-config",
        aliases: &["cfg-layers"],
        usage: "/debug-config",
        summary_zh: "按优先级顺序诊断当前生效配置层与规则合并链路",
        summary_en: "Inspect effective configuration layers and merged instruction precedence",
    },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlashCommand {
    Compact,
    CompactWithInstructions { instructions: String },
    SendGoal { objective: String },
    ResumeGoal,
    ClearGoal,
    EmptyGoal,
    Help { topic: Option<String> },
    NewSession,
    ForkSession,
    ForkWorktreeSession,
    SwitchMode { mode: Option<String> },
    SwitchModel { model: Option<String> },
    ToggleReview,
    RunAiReview,
    RunSecurityReview,
    ImportExternal { source: Option<String> },
    OpenSettings { section: Option<String> },
    InitWorkspace { notes: Option<String> },
    RewindLatest,
    TogglePlanMode { enabled: Option<bool> },
    Worktree { action: Option<String> },
    Bisect { args: String },
    ShowStatus,
    ExportSession { format: Option<String> },
    McpStatus,
    McpReload,
    McpLogin { server: Option<String> },
    CleanWorktrees,
    SwitchProfile { name: Option<String> },
    SwitchFast { mode: Option<String> },
    RunDoctor,
    Automate { spec: Option<String> },
    OpenDiff { scope: Option<String> },
    OpenSkills,
    OpenPlugins,
    OpenSideChat { quote: Option<String> },
    ShowBackgroundPs,
    StopActiveRun,
    ToggleVim { enabled: Option<bool> },
    OpenHooks { trust_all: bool },
    OpenPresets { slot: Option<u8> },
    OpenSubagents,
    OpenKeymap,
    ManageWiki { arg: Option<String> },
    OpenDocsSettings,
    ManageMemory { action: Option<String> },
    TogglePersistent { enabled: Option<bool> },
    ConfigureStatusline { mode: Option<String> },
    OpenTrajectory,
    RunDesignCheck { auto_fix: bool },
    SetWorkbenchMode { mode: Option<String> },
    SetReplyLanguage { lang: Option<String> },
    SetApprovalsReviewer { mode: Option<String> },
    ReloadWorkspace,
    DebugConfig,
    DetachWindow { target: Option<String> },
    SaveSessionSkill { arg: Option<String> },
    CuaFlow { arg: Option<String> },
}

pub(crate) fn parse_slash_command(input: &str) -> Option<SlashCommand> {
    let trimmed = input.trim();
    if !trimmed.starts_with('/') {
        return None;
    }
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let cmd = parts.next()?.trim_start_matches('/').to_lowercase();
    let rest = parts.next().map(str::trim).unwrap_or("");
    let opt_rest = (!rest.is_empty()).then(|| rest.to_string());

    match cmd.as_str() {
        "compact" | "compress" => {
            if rest.is_empty() {
                Some(SlashCommand::Compact)
            } else {
                Some(SlashCommand::CompactWithInstructions {
                    instructions: rest.to_string(),
                })
            }
        }
        "goal" | "target" => {
            if rest.is_empty() {
                Some(SlashCommand::EmptyGoal)
            } else if rest.eq_ignore_ascii_case("resume") {
                Some(SlashCommand::ResumeGoal)
            } else if rest.eq_ignore_ascii_case("clear") || rest.eq_ignore_ascii_case("pause") {
                Some(SlashCommand::ClearGoal)
            } else {
                let objective = if let Some(stripped) = rest.strip_prefix("replace ") {
                    stripped.trim()
                } else {
                    rest
                };
                if objective.is_empty() {
                    Some(SlashCommand::EmptyGoal)
                } else {
                    Some(SlashCommand::SendGoal {
                        objective: objective.to_string(),
                    })
                }
            }
        }
        "help" | "?" => Some(SlashCommand::Help { topic: opt_rest }),
        "new" | "clear" => Some(SlashCommand::NewSession),
        "fork" => {
            if rest.eq_ignore_ascii_case("worktree") || rest.eq_ignore_ascii_case("wt") {
                Some(SlashCommand::ForkWorktreeSession)
            } else {
                Some(SlashCommand::ForkSession)
            }
        }
        "mode" => Some(SlashCommand::SwitchMode { mode: opt_rest }),
        "model" => Some(SlashCommand::SwitchModel { model: opt_rest }),
        "review" => {
            if rest.eq_ignore_ascii_case("ai") || rest.eq_ignore_ascii_case("run") {
                Some(SlashCommand::RunAiReview)
            } else if rest.eq_ignore_ascii_case("security") || rest.eq_ignore_ascii_case("sec") {
                Some(SlashCommand::RunSecurityReview)
            } else {
                Some(SlashCommand::ToggleReview)
            }
        }
        "import" => Some(SlashCommand::ImportExternal { source: opt_rest }),
        "settings" => Some(SlashCommand::OpenSettings { section: opt_rest }),
        "init" => Some(SlashCommand::InitWorkspace { notes: opt_rest }),
        "rewind" => Some(SlashCommand::RewindLatest),
        "plan" => {
            let enabled = match rest.to_lowercase().as_str() {
                "on" | "1" | "true" | "enable" => Some(true),
                "off" | "0" | "false" | "disable" => Some(false),
                _ => None,
            };
            Some(SlashCommand::TogglePlanMode { enabled })
        }
        "worktree" | "wt" => Some(SlashCommand::Worktree { action: opt_rest }),
        "bisect" => Some(SlashCommand::Bisect {
            args: rest.to_string(),
        }),
        "status" => Some(SlashCommand::ShowStatus),
        "export" => Some(SlashCommand::ExportSession { format: opt_rest }),
        "mcp" => {
            let lower_rest = rest.to_ascii_lowercase();
            if lower_rest == "reload" || lower_rest == "refresh" {
                Some(SlashCommand::McpReload)
            } else if lower_rest == "login" || lower_rest.starts_with("login ") {
                let srv = rest
                    .get(5..)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                Some(SlashCommand::McpLogin { server: srv })
            } else {
                Some(SlashCommand::McpStatus)
            }
        }
        "clean" => Some(SlashCommand::CleanWorktrees),
        "profile" => Some(SlashCommand::SwitchProfile { name: opt_rest }),
        "fast" | "tier" => Some(SlashCommand::SwitchFast { mode: opt_rest }),
        "doctor" | "health" => Some(SlashCommand::RunDoctor),
        "automate" | "schedule" => Some(SlashCommand::Automate { spec: opt_rest }),
        "diff" => Some(SlashCommand::OpenDiff { scope: opt_rest }),
        "skills" => Some(SlashCommand::OpenSkills),
        "plugins" => Some(SlashCommand::OpenPlugins),
        "side" | "btw" => Some(SlashCommand::OpenSideChat { quote: opt_rest }),
        "ps" => Some(SlashCommand::ShowBackgroundPs),
        "stop" | "interrupt" => Some(SlashCommand::StopActiveRun),
        "vim" => {
            let enabled = match rest.to_ascii_lowercase().as_str() {
                "on" | "1" | "true" | "enable" => Some(true),
                "off" | "0" | "false" | "disable" => Some(false),
                _ => None,
            };
            Some(SlashCommand::ToggleVim { enabled })
        }
        "hooks" | "hook" => {
            let trust_all = matches!(
                rest.to_ascii_lowercase().as_str(),
                "trust-all" | "trust_all" | "approve-all"
            );
            Some(SlashCommand::OpenHooks { trust_all })
        }
        "presets" | "preset" => {
            let slot = rest.parse::<u8>().ok().filter(|&n| n <= 9);
            Some(SlashCommand::OpenPresets { slot })
        }
        "subagents" | "agents" => Some(SlashCommand::OpenSubagents),
        "keymap" | "shortcuts" | "keys" => Some(SlashCommand::OpenKeymap),
        "wiki" | "kb" => Some(SlashCommand::ManageWiki { arg: opt_rest }),
        "docs" => Some(SlashCommand::OpenDocsSettings),
        "memory" => Some(SlashCommand::ManageMemory { action: opt_rest }),
        "persistent" | "persist" => {
            let enabled = match rest.to_ascii_lowercase().as_str() {
                "on" | "1" | "true" | "enable" => Some(true),
                "off" | "0" | "false" | "disable" => Some(false),
                _ => None,
            };
            Some(SlashCommand::TogglePersistent { enabled })
        }
        "statusline" => Some(SlashCommand::ConfigureStatusline { mode: opt_rest }),
        "trajectory" | "trace" => Some(SlashCommand::OpenTrajectory),
        "detach" | "popout" => Some(SlashCommand::DetachWindow { target: opt_rest }),
        "skill-save" | "crystallize" => Some(SlashCommand::SaveSessionSkill { arg: opt_rest }),
        "design-check" | "ui-audit" => {
            let auto_fix = matches!(
                rest.to_ascii_lowercase().as_str(),
                "fix" | "autofix" | "apply"
            );
            Some(SlashCommand::RunDesignCheck { auto_fix })
        }
        "workbench" | "wb-mode" => Some(SlashCommand::SetWorkbenchMode { mode: opt_rest }),
        "reply-lang" => Some(SlashCommand::SetReplyLanguage { lang: opt_rest }),
        "reviewer" | "auto-review" => Some(SlashCommand::SetApprovalsReviewer { mode: opt_rest }),
        "reload" | "refresh-context" => Some(SlashCommand::ReloadWorkspace),
        "debug-config" | "cfg-layers" => Some(SlashCommand::DebugConfig),
        "cua" | "cua-flow" | "desktop-flow" => Some(SlashCommand::CuaFlow { arg: opt_rest }),
        _ => None,
    }
}

pub(crate) fn extract_active_slash_query(input: &str) -> Option<&str> {
    let line = input.rsplit('\n').next().unwrap_or(input);
    let query = line.strip_prefix('/')?;
    if query.chars().any(char::is_whitespace) {
        return None;
    }
    Some(query)
}

pub(crate) fn filter_slash_commands(query: &str) -> Vec<&'static SlashCommandSpec> {
    let normalized = query.trim().to_lowercase();
    if normalized.is_empty() {
        return BUILTIN_SLASH_COMMANDS.iter().collect();
    }
    let mut scored: Vec<(usize, &'static SlashCommandSpec)> = BUILTIN_SLASH_COMMANDS
        .iter()
        .filter_map(|spec| {
            let best = std::iter::once(spec.name)
                .chain(spec.aliases.iter().copied())
                .filter_map(|candidate| {
                    super::mentions::score_fuzzy_match_lower(candidate, &normalized)
                })
                .min()?;
            Some((best, spec))
        })
        .collect();
    scored.sort_by(|(a_score, a), (b_score, b)| {
        a_score
            .cmp(b_score)
            .then_with(|| a.name.len().cmp(&b.name.len()))
            .then_with(|| a.name.cmp(b.name))
    });
    scored.into_iter().map(|(_, spec)| spec).collect()
}

pub(crate) fn format_slash_help(topic: Option<&str>, chinese: bool) -> String {
    if let Some(topic) = topic.map(str::trim).filter(|t| !t.is_empty()) {
        let needle = topic.trim_start_matches('/').to_lowercase();
        if let Some(spec) = BUILTIN_SLASH_COMMANDS
            .iter()
            .find(|s| s.name == needle || s.aliases.iter().any(|a| *a == needle))
        {
            let summary = if chinese {
                spec.summary_zh
            } else {
                spec.summary_en
            };
            let aliases = if spec.aliases.is_empty() {
                String::new()
            } else {
                format!(
                    "\nAliases: {}",
                    spec.aliases
                        .iter()
                        .map(|a| format!("/{a}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            return format!(
                "**/{}** — {summary}\nUsage: `{}`{aliases}",
                spec.name, spec.usage
            );
        }
        return if chinese {
            format!("未找到命令 `/{needle}`。输入 `/help` 查看全部命令。")
        } else {
            format!("Unknown command `/{needle}`. Run `/help` for all commands.")
        };
    }

    let mut lines = vec![if chinese {
        "### 可用斜杠命令".to_string()
    } else {
        "### Available Slash Commands".to_string()
    }];
    for spec in BUILTIN_SLASH_COMMANDS {
        let summary = if chinese {
            spec.summary_zh
        } else {
            spec.summary_en
        };
        lines.push(format!("- `{}` — {}", spec.usage, summary));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_query_extraction_matches_contract() {
        assert_eq!(extract_active_slash_query("/"), Some(""));
        assert_eq!(extract_active_slash_query("/com"), Some("com"));
        assert_eq!(extract_active_slash_query("hello\n/mo"), Some("mo"));
        assert_eq!(extract_active_slash_query("/goal test"), None);
        assert_eq!(extract_active_slash_query("normal prompt"), None);
    }

    #[test]
    fn fuzzy_filtering_orders_prefix_before_substring_and_subsequence() {
        let m = filter_slash_commands("mo");
        assert_eq!(m[0].name, "mode");
        assert_eq!(m[1].name, "model");

        let c = filter_slash_commands("cmp");
        assert!(c.iter().any(|s| s.name == "compact"));
    }

    #[test]
    fn parses_new_slash_commands_and_preserves_existing_contracts() {
        assert_eq!(parse_slash_command("/compact"), Some(SlashCommand::Compact));
        assert_eq!(
            parse_slash_command("/compact keep file paths"),
            Some(SlashCommand::CompactWithInstructions {
                instructions: "keep file paths".into()
            })
        );
        assert_eq!(
            parse_slash_command("/help"),
            Some(SlashCommand::Help { topic: None })
        );
        assert_eq!(
            parse_slash_command("/help fork"),
            Some(SlashCommand::Help {
                topic: Some("fork".into())
            })
        );
        assert_eq!(parse_slash_command("/new"), Some(SlashCommand::NewSession));
        assert_eq!(
            parse_slash_command("/clear"),
            Some(SlashCommand::NewSession)
        );
        assert_eq!(
            parse_slash_command("/fork"),
            Some(SlashCommand::ForkSession)
        );
        assert_eq!(
            parse_slash_command("/mode balanced"),
            Some(SlashCommand::SwitchMode {
                mode: Some("balanced".into())
            })
        );
        assert_eq!(
            parse_slash_command("/model gpt-4o"),
            Some(SlashCommand::SwitchModel {
                model: Some("gpt-4o".into())
            })
        );
        assert_eq!(
            parse_slash_command("/review"),
            Some(SlashCommand::ToggleReview)
        );
        assert_eq!(
            parse_slash_command("/settings shortcuts"),
            Some(SlashCommand::OpenSettings {
                section: Some("shortcuts".into())
            })
        );
        assert_eq!(
            parse_slash_command("/init focus on tests"),
            Some(SlashCommand::InitWorkspace {
                notes: Some("focus on tests".into())
            })
        );
        assert_eq!(
            parse_slash_command("/rewind"),
            Some(SlashCommand::RewindLatest)
        );
        assert_eq!(
            parse_slash_command("/plan"),
            Some(SlashCommand::TogglePlanMode { enabled: None })
        );
        assert_eq!(
            parse_slash_command("/plan on"),
            Some(SlashCommand::TogglePlanMode {
                enabled: Some(true)
            })
        );
        assert_eq!(
            parse_slash_command("/plan off"),
            Some(SlashCommand::TogglePlanMode {
                enabled: Some(false)
            })
        );
        assert_eq!(
            parse_slash_command("/worktree apply"),
            Some(SlashCommand::Worktree {
                action: Some("apply".into())
            })
        );
        assert_eq!(
            parse_slash_command("/wt"),
            Some(SlashCommand::Worktree { action: None })
        );
        assert_eq!(
            parse_slash_command("/review ai"),
            Some(SlashCommand::RunAiReview)
        );
        assert_eq!(
            parse_slash_command("/import"),
            Some(SlashCommand::ImportExternal { source: None })
        );
        assert_eq!(
            parse_slash_command("/import claude"),
            Some(SlashCommand::ImportExternal {
                source: Some("claude".into())
            })
        );
        assert_eq!(
            parse_slash_command("/automate"),
            Some(SlashCommand::Automate { spec: None })
        );
        assert_eq!(
            parse_slash_command("/schedule daily | Run cargo test"),
            Some(SlashCommand::Automate {
                spec: Some("daily | Run cargo test".into())
            })
        );
        assert_eq!(
            parse_slash_command("/diff last"),
            Some(SlashCommand::OpenDiff {
                scope: Some("last".into())
            })
        );
        assert_eq!(
            parse_slash_command("/skills"),
            Some(SlashCommand::OpenSkills)
        );
        assert_eq!(
            parse_slash_command("/plugins"),
            Some(SlashCommand::OpenPlugins)
        );
        assert_eq!(
            parse_slash_command("/side"),
            Some(SlashCommand::OpenSideChat { quote: None })
        );
        assert_eq!(
            parse_slash_command("/reload"),
            Some(SlashCommand::ReloadWorkspace)
        );
        assert_eq!(
            parse_slash_command("/debug-config"),
            Some(SlashCommand::DebugConfig)
        );
        assert_eq!(
            parse_slash_command("/ps"),
            Some(SlashCommand::ShowBackgroundPs)
        );
        assert_eq!(
            parse_slash_command("/stop"),
            Some(SlashCommand::StopActiveRun)
        );
        assert_eq!(
            parse_slash_command("/vim on"),
            Some(SlashCommand::ToggleVim {
                enabled: Some(true)
            })
        );
        assert_eq!(
            parse_slash_command("/fork worktree"),
            Some(SlashCommand::ForkWorktreeSession)
        );
        assert_eq!(
            parse_slash_command("/review security"),
            Some(SlashCommand::RunSecurityReview)
        );
        assert_eq!(
            parse_slash_command("/mcp reload"),
            Some(SlashCommand::McpReload)
        );
        assert_eq!(
            parse_slash_command("/mcp login github"),
            Some(SlashCommand::McpLogin {
                server: Some("github".into())
            })
        );
        assert_eq!(
            parse_slash_command("/wiki refresh"),
            Some(SlashCommand::ManageWiki {
                arg: Some("refresh".into())
            })
        );
        assert_eq!(
            parse_slash_command("/kb auth flow"),
            Some(SlashCommand::ManageWiki {
                arg: Some("auth flow".into())
            })
        );
        assert_eq!(
            parse_slash_command("/docs"),
            Some(SlashCommand::OpenDocsSettings)
        );
        assert_eq!(
            parse_slash_command("/memory consolidate"),
            Some(SlashCommand::ManageMemory {
                action: Some("consolidate".into())
            })
        );
        assert_eq!(
            parse_slash_command("/persistent on"),
            Some(SlashCommand::TogglePersistent {
                enabled: Some(true)
            })
        );
        assert_eq!(
            parse_slash_command("/statusline mcp"),
            Some(SlashCommand::ConfigureStatusline {
                mode: Some("mcp".into())
            })
        );
        assert_eq!(
            parse_slash_command("/model try gpt-6.3-astra"),
            Some(SlashCommand::SwitchModel {
                model: Some("try gpt-6.3-astra".into())
            })
        );
        assert_eq!(
            parse_slash_command("/trajectory"),
            Some(SlashCommand::OpenTrajectory)
        );
        assert_eq!(
            parse_slash_command("/trace"),
            Some(SlashCommand::OpenTrajectory)
        );
        assert_eq!(
            parse_slash_command("/detach terminal"),
            Some(SlashCommand::DetachWindow {
                target: Some("terminal".into())
            })
        );
        assert_eq!(
            parse_slash_command("/popout trajectory"),
            Some(SlashCommand::DetachWindow {
                target: Some("trajectory".into())
            })
        );
        assert_eq!(
            parse_slash_command("/cua"),
            Some(SlashCommand::CuaFlow { arg: None })
        );
        assert_eq!(
            parse_slash_command("/cua install"),
            Some(SlashCommand::CuaFlow {
                arg: Some("install".into())
            })
        );
        assert_eq!(
            parse_slash_command("/desktop-flow bridge source_app=Notes target_app=Slack"),
            Some(SlashCommand::CuaFlow {
                arg: Some("bridge source_app=Notes target_app=Slack".into())
            })
        );
        // Direct template invocations like `/cua-bridge ...` pass through to CustomPromptTemplate expansion
        assert_eq!(parse_slash_command("/cua-bridge source_app=Notes"), None);
    }

    #[test]
    fn help_formatter_covers_overview_and_specific_topics() {
        let all_en = format_slash_help(None, false);
        assert!(all_en.contains("/compact"));
        assert!(all_en.contains("/rewind"));
        let topic_zh = format_slash_help(Some("compact"), true);
        assert!(topic_zh.contains("/compress"));
    }
}
